//! Opt-in MCP Events (`[mcp].events = true`): Standard Webhooks HMAC-SHA256
//! signing and caller-scoped SSE subscriptions (`GET <path>/events`).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chrono::Utc;
use hmac::Hmac;
use hmac::Mac as _;
use parking_lot::Mutex;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use sha2::Sha256;
use subtle::ConstantTimeEq as _;
use tokio::sync::broadcast;

use crate::error::McpError;
use crate::error::Result;

type HmacSha256 = Hmac<Sha256>;

/// Compile-time metadata emitted by `#[mcp::event]` for typed server events.
pub trait McpEvent: Serialize + Send + Sync + 'static {
	/// Dot-separated topic name (e.g. `"budget.transaction.created"`).
	const TOPIC: &'static str;
	/// Human-readable description of when this event fires.
	const DESCRIPTION: &'static str;
}

/// One published MCP event envelope delivered over SSE or Standard Webhooks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EventEnvelope {
	/// Unique Standard Webhooks message ID (`msg_...`).
	pub id: String,
	/// Dot-separated event topic.
	pub topic: String,
	/// Caller identity key owning this event (`None` = broadcast to subscribed
	/// callers matching `topic`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub owner_key: Option<String>,
	/// Publication timestamp (RFC 3339).
	pub timestamp: String,
	/// Structured event payload.
	pub data: Value,
}

/// A registered outbound webhook subscription owned by one authenticated
/// caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WebhookSubscription {
	/// Unique subscription identifier (`sub_...`).
	pub id: String,
	/// HTTPS callback URL.
	pub url: String,
	/// Subscribed topics (`["*"]` subscribes to all topics).
	pub topics: Vec<String>,
	/// Creation timestamp (RFC 3339).
	pub created_at: String,
}

#[derive(Debug, Clone)]
struct StoredSubscription {
	owner_key: String,
	subscription: WebhookSubscription,
	signing_secret: String,
}

/// Signed Standard Webhooks delivery headers (`webhook-id`,
/// `webhook-timestamp`, `webhook-signature`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedWebhookHeaders {
	/// Unique message ID (`msg_...`).
	pub webhook_id: String,
	/// Unix timestamp seconds string.
	pub webhook_timestamp: String,
	/// `v1,<base64(HMAC-SHA256(secret, "{id}.{ts}.{body}"))>`.
	pub webhook_signature: String,
}

/// Signs a webhook JSON payload per the Standard Webhooks specification.
///
/// # Errors
///
/// Returns [`McpError::Internal`] if HMAC initialization fails.
pub fn sign_standard_webhook(
	secret: &[u8],
	webhook_id: &str,
	timestamp_secs: u64,
	payload: &str,
) -> Result<SignedWebhookHeaders> {
	let signed_content = format!("{webhook_id}.{timestamp_secs}.{payload}");
	let mut mac = HmacSha256::new_from_slice(secret)
		.map_err(|err| McpError::internal(format!("webhook HMAC error: {err}")))?;
	mac.update(signed_content.as_bytes());
	let digest = mac.finalize().into_bytes();
	Ok(SignedWebhookHeaders {
		webhook_id: webhook_id.to_owned(),
		webhook_timestamp: timestamp_secs.to_string(),
		webhook_signature: format!("v1,{}", STANDARD.encode(digest)),
	})
}

/// Verifies a Standard Webhooks `webhook-signature` header in constant time.
#[must_use]
pub fn verify_standard_webhook(
	secret: &[u8],
	webhook_id: &str,
	timestamp_secs: u64,
	payload: &str,
	signature_header: &str,
) -> bool {
	let Ok(expected) = sign_standard_webhook(secret, webhook_id, timestamp_secs, payload) else {
		return false;
	};
	signature_header.split_whitespace().any(|candidate| {
		candidate.len() == expected.webhook_signature.len()
			&& bool::from(
				candidate
					.as_bytes()
					.ct_eq(expected.webhook_signature.as_bytes()),
			)
	})
}

/// Opt-in event hub managing caller-scoped SSE subscriptions and Standard
/// Webhooks registrations.
#[derive(Clone)]
pub struct EventHub {
	sender: broadcast::Sender<EventEnvelope>,
	subscriptions: Arc<Mutex<HashMap<String, StoredSubscription>>>,
}

impl Default for EventHub {
	fn default() -> Self {
		Self::new()
	}
}

impl EventHub {
	/// Creates a new [`EventHub`] with a bounded broadcast buffer.
	#[must_use]
	pub fn new() -> Self {
		let (sender, _) = broadcast::channel(256);
		Self {
			sender,
			subscriptions: Arc::new(Mutex::new(HashMap::new())),
		}
	}

	/// Publishes a typed [`McpEvent`] for `owner_key` (or broadcast if `None`).
	///
	/// # Errors
	///
	/// Returns [`McpError::Internal`] if event serialization fails.
	pub fn publish<E: McpEvent>(
		&self,
		owner_key: Option<String>,
		event: &E,
	) -> Result<EventEnvelope> {
		let data =
			serde_json::to_value(event).map_err(|err| McpError::internal(err.to_string()))?;
		Ok(self.publish_raw(E::TOPIC, owner_key, data))
	}

	/// Publishes a raw topic + JSON event payload.
	#[must_use]
	pub fn publish_raw(
		&self,
		topic: impl Into<String>,
		owner_key: Option<String>,
		data: Value,
	) -> EventEnvelope {
		let envelope = EventEnvelope {
			id: random_prefixed_id("msg"),
			topic: topic.into(),
			owner_key,
			timestamp: Utc::now().to_rfc3339(),
			data,
		};
		let _ = self.sender.send(envelope.clone());
		envelope
	}

	/// Subscribes to live [`EventEnvelope`] broadcasts (filtered per-caller by
	/// the SSE route).
	#[must_use]
	pub fn subscribe_stream(&self) -> broadcast::Receiver<EventEnvelope> {
		self.sender.subscribe()
	}

	/// Registers a webhook subscription owned by `caller_key` and returns both
	/// the public [`WebhookSubscription`] and its generated signing secret.
	///
	/// # Errors
	///
	/// Returns [`McpError::InvalidParams`] if `url` is not a valid `https://`
	/// (or loopback `http://`) URL or `topics` is empty.
	pub fn create_subscription(
		&self,
		caller_key: &str,
		url: String,
		topics: Vec<String>,
	) -> Result<(WebhookSubscription, String)> {
		validate_webhook_url(&url)?;

		if topics.is_empty() {
			return Err(McpError::invalid_params(
				"subscriptions/create requires at least one topic",
			));
		}

		let mut secret_bytes = [0_u8; 24];
		let _ = getrandom::fill(&mut secret_bytes);
		let signing_secret = format!("whsec_{}", STANDARD.encode(secret_bytes));

		let subscription = WebhookSubscription {
			id: random_prefixed_id("sub"),
			url,
			topics,
			created_at: Utc::now().to_rfc3339(),
		};
		self.subscriptions.lock().insert(
			subscription.id.clone(),
			StoredSubscription {
				owner_key: caller_key.to_owned(),
				subscription: subscription.clone(),
				signing_secret: signing_secret.clone(),
			},
		);
		Ok((subscription, signing_secret))
	}

	/// Lists webhook subscriptions owned by `caller_key`.
	#[must_use]
	pub fn list_subscriptions(&self, caller_key: &str) -> Vec<WebhookSubscription> {
		self.subscriptions
			.lock()
			.values()
			.filter(|entry| entry.owner_key == caller_key)
			.map(|entry| entry.subscription.clone())
			.collect()
	}

	/// Deletes a webhook subscription owned by `caller_key`.
	#[must_use]
	pub fn delete_subscription(&self, caller_key: &str, id: &str) -> bool {
		let mut guard = self.subscriptions.lock();

		if guard
			.get(id)
			.is_some_and(|entry| entry.owner_key == caller_key)
		{
			guard.remove(id);

			return true;
		}
		false
	}

	/// Prepares signed Standard Webhooks delivery payloads for every matching
	/// subscription of `envelope`.
	///
	/// # Errors
	///
	/// Returns [`McpError::Internal`] if JSON serialization or HMAC signing fails.
	pub fn prepare_webhook_deliveries(
		&self,
		envelope: &EventEnvelope,
	) -> Result<Vec<(String, SignedWebhookHeaders, String)>> {
		let body =
			serde_json::to_string(envelope).map_err(|err| McpError::internal(err.to_string()))?;
		let now = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map_or(0, |dur| dur.as_secs());

		let matched: Vec<(String, String)> = self
			.subscriptions
			.lock()
			.values()
			.filter(|entry| {
				let owner_ok = envelope
					.owner_key
					.as_deref()
					.is_none_or(|owner| owner == entry.owner_key);
				let topic_ok = entry
					.subscription
					.topics
					.iter()
					.any(|topic| topic == "*" || topic == &envelope.topic);
				owner_ok && topic_ok
			})
			.map(|entry| (entry.subscription.url.clone(), entry.signing_secret.clone()))
			.collect();

		let mut out = Vec::with_capacity(matched.len());

		for (url, secret) in matched {
			let headers = sign_standard_webhook(secret.as_bytes(), &envelope.id, now, &body)?;
			out.push((url, headers, body.clone()));
		}

		Ok(out)
	}
}

fn validate_webhook_url(raw: &str) -> Result<()> {
	let parsed = url::Url::parse(raw)
		.map_err(|err| McpError::invalid_params(format!("invalid webhook URL: {err}")))?;

	match parsed.scheme() {
		"https" => Ok(()),
		"http" if matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "::1")) => Ok(()),
		_ => Err(McpError::invalid_params(
			"webhook URL must use https:// (or loopback http:// for local development)",
		)),
	}
}

fn random_prefixed_id(prefix: &str) -> String {
	let mut raw = [0_u8; 16];
	let _ = getrandom::fill(&mut raw);
	format!("{prefix}_{}", hex::encode(raw))
}
