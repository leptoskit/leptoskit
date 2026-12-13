//! Stateless HMAC-SHA256-sealed Multi-Round-Trip (MRTR) elicitations and
//! destructive-action confirmations for MCP `2026-07-28`.
//!
//! Because continuation tokens carry an HMAC-SHA256 signature bound to the
//! caller's identity key, the tool name, a SHA-256 digest of the canonical
//! arguments, and a short expiry timestamp, any replica behind a load balancer
//! can verify round-trip 2 without sticky sessions or shared server state.

use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::Hmac;
use hmac::Mac as _;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use sha2::Digest as _;
use sha2::Sha256;
use subtle::ConstantTimeEq as _;

use crate::error::McpError;
use crate::error::Result;
use crate::protocol::CallToolResult;
use crate::protocol::Content;
use crate::protocol::ResultType;

type HmacSha256 = Hmac<Sha256>;

/// `_meta` key carrying the client's MRTR elicitation response on round-trip 2.
pub const META_ELICITATION_RESPONSE: &str = "io.modelcontextprotocol/elicitationResponse";

/// Default continuation token lifetime: 5 minutes.
pub const DEFAULT_ELICITATION_TTL: Duration = Duration::from_secs(300);

/// Specification of user input requested during a `2026-07-28` MRTR tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ElicitationRequest {
	/// Logical step identifier within the tool (e.g. `"confirm"` or `"choose_account"`).
	pub prompt_id: String,
	/// Human-readable message displayed to the user by the MCP client.
	pub message: String,
	/// JSON Schema describing the expected form fields.
	pub requested_schema: Value,
}

impl ElicitationRequest {
	/// Builds a boolean confirmation elicitation.
	#[must_use]
	pub fn confirm(prompt_id: impl Into<String>, message: impl Into<String>) -> Self {
		Self {
			prompt_id: prompt_id.into(),
			message: message.into(),
			requested_schema: json!({
				"type": "object",
				"properties": {
					"confirmed": {
						"type": "boolean",
						"title": "Confirm action",
						"description": "Set to true to proceed with this action."
					}
				},
				"required": ["confirmed"]
			}),
		}
	}

	/// Builds a structured form elicitation with an arbitrary JSON Schema.
	#[must_use]
	pub fn form(
		prompt_id: impl Into<String>,
		message: impl Into<String>,
		requested_schema: Value,
	) -> Self {
		Self {
			prompt_id: prompt_id.into(),
			message: message.into(),
			requested_schema,
		}
	}
}

/// User action returned by the MCP client on round-trip 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ElicitationAction {
	/// User approved and submitted form data.
	Accept,
	/// User explicitly declined the prompt.
	Decline,
	/// User dismissed or cancelled the dialog.
	Cancel,
}

/// Inbound MRTR elicitation response extracted from
/// `params._meta["io.modelcontextprotocol/elicitationResponse"]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ElicitationResponse {
	/// Sealed continuation token issued by the server on round-trip 1.
	pub continuation_token: String,
	/// User decision (`accept`, `decline`, or `cancel`).
	pub action: ElicitationAction,
	/// Structured form values submitted by the user when `action == Accept`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub content: Option<Value>,
}

impl ElicitationResponse {
	/// Extracts an [`ElicitationResponse`] from `tools/call` `params._meta` if
	/// present.
	///
	/// # Errors
	///
	/// Returns [`McpError::InvalidParams`] if the `_meta` entry is present but
	/// malformed.
	pub fn from_params(params: Option<&Value>) -> Result<Option<Self>> {
		let Some(raw) = params
			.and_then(|value| value.get("_meta"))
			.and_then(|meta| meta.get(META_ELICITATION_RESPONSE))
		else {
			return Ok(None);
		};
		serde_json::from_value(raw.clone())
			.map(Some)
			.map_err(|err| McpError::invalid_params(format!("invalid elicitationResponse: {err}")))
	}
}

/// Verified continuation payload produced after checking HMAC signature,
/// caller identity, argument digest, and expiry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedElicitation {
	/// Prompt identifier that was satisfied.
	pub prompt_id: String,
	/// User's decision (`accept`, `decline`, or `cancel`).
	pub action: ElicitationAction,
	/// Submitted form data when `action == Accept`.
	pub content: Option<Value>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SealedClaims {
	tool: String,
	caller: String,
	prompt_id: String,
	args_sha256: String,
	exp: u64,
}

/// Stateless HMAC-SHA256 continuation sealer and verifier.
#[derive(Clone)]
pub struct ElicitationSealer {
	secret: Vec<u8>,
	ttl: Duration,
}

impl ElicitationSealer {
	/// Creates a sealer with an explicit shared secret (recommended for
	/// multi-replica deployments).
	#[must_use]
	pub fn new(secret: impl Into<Vec<u8>>) -> Self {
		Self {
			secret: secret.into(),
			ttl: DEFAULT_ELICITATION_TTL,
		}
	}

	/// Creates a sealer with a fresh cryptographically random 32-byte key.
	#[must_use]
	pub fn ephemeral() -> Self {
		let mut key = [0_u8; 32];
		let _ = getrandom::fill(&mut key);
		Self::new(key.to_vec())
	}

	/// Overrides the continuation token TTL.
	#[must_use]
	pub const fn with_ttl(mut self, ttl: Duration) -> Self {
		self.ttl = ttl;
		self
	}

	/// Seals an elicitation continuation bound to `tool_name`, `caller_key`,
	/// `prompt_id`, and `arguments`.
	///
	/// # Errors
	///
	/// Returns [`McpError::Internal`] if JSON encoding fails.
	pub fn seal(
		&self,
		tool_name: &str,
		caller_key: &str,
		prompt_id: &str,
		arguments: &Value,
	) -> Result<String> {
		let claims = SealedClaims {
			tool: tool_name.to_owned(),
			caller: caller_key.to_owned(),
			prompt_id: prompt_id.to_owned(),
			args_sha256: digest_arguments(arguments),
			exp: unix_now().saturating_add(self.ttl.as_secs()),
		};
		let payload =
			serde_json::to_vec(&claims).map_err(|err| McpError::internal(err.to_string()))?;
		let mac = self.sign(&payload)?;
		Ok(format!(
			"{}.{}",
			URL_SAFE_NO_PAD.encode(&payload),
			URL_SAFE_NO_PAD.encode(&mac)
		))
	}

	/// Verifies an inbound [`ElicitationResponse`] against `tool_name`,
	/// `caller_key`, and `arguments` in constant time.
	///
	/// # Errors
	///
	/// Returns [`McpError::InvalidParams`] if the token is malformed, expired,
	/// tampered with, or bound to a different caller, tool, or argument set.
	pub fn verify(
		&self,
		response: &ElicitationResponse,
		tool_name: &str,
		caller_key: &str,
		arguments: &Value,
	) -> Result<VerifiedElicitation> {
		let Some((payload_b64, sig_b64)) = response.continuation_token.split_once('.') else {
			return Err(McpError::invalid_params("malformed continuation token"));
		};
		let payload = URL_SAFE_NO_PAD
			.decode(payload_b64)
			.map_err(|_| McpError::invalid_params("invalid continuation token encoding"))?;
		let sig = URL_SAFE_NO_PAD
			.decode(sig_b64)
			.map_err(|_| McpError::invalid_params("invalid continuation signature encoding"))?;

		let expected = self.sign(&payload)?;

		if expected.len() != sig.len() || !bool::from(expected.ct_eq(&sig)) {
			return Err(McpError::invalid_params(
				"continuation token signature verification failed",
			));
		}

		let claims: SealedClaims = serde_json::from_slice(&payload)
			.map_err(|_| McpError::invalid_params("invalid continuation token payload"))?;

		if claims.exp < unix_now() {
			return Err(McpError::invalid_params("continuation token has expired"));
		}

		if claims.tool != tool_name {
			return Err(McpError::invalid_params(
				"continuation token does not match tool name",
			));
		}

		if claims.caller != caller_key {
			return Err(McpError::invalid_params(
				"continuation token does not belong to this caller",
			));
		}

		if claims.args_sha256 != digest_arguments(arguments) {
			return Err(McpError::invalid_params(
				"tool arguments changed after confirmation was requested",
			));
		}

		Ok(VerifiedElicitation {
			prompt_id: claims.prompt_id,
			action: response.action,
			content: response.content.clone(),
		})
	}

	fn sign(&self, payload: &[u8]) -> Result<Vec<u8>> {
		let mut mac = HmacSha256::new_from_slice(&self.secret)
			.map_err(|err| McpError::internal(format!("HMAC key error: {err}")))?;
		mac.update(payload);
		Ok(mac.finalize().into_bytes().to_vec())
	}
}

/// Builds the `2026-07-28` `resultType: "input_required"` wire payload for an
/// elicitation request and its sealed continuation token.
#[must_use]
pub fn build_input_required_result(
	request: &ElicitationRequest,
	continuation_token: &str,
) -> Value {
	json!({
		"resultType": ResultType::InputRequired,
		"content": [Content::text(request.message.clone())],
		"inputRequired": {
			"mode": "form",
			"promptId": request.prompt_id,
			"message": request.message,
			"continuationToken": continuation_token,
			"requestedSchema": request.requested_schema,
		}
	})
}

/// Builds a clean non-error result when a user declines or cancels an
/// elicitation.
#[must_use]
pub fn cancelled_tool_result(message: impl Into<String>) -> CallToolResult {
	CallToolResult::structured_with_text(message, json!({ "cancelled": true }))
}

/// Interpolates `{field}` placeholders in a `confirm = "..."` template using
/// scalar values from `arguments`.
#[must_use]
pub fn render_confirm_template(template: &str, arguments: &Value) -> String {
	let Some(map) = arguments.as_object() else {
		return template.to_owned();
	};
	let mut rendered = template.to_owned();

	for (key, value) in map {
		let replacement = match value {
			Value::String(text) => text.clone(),
			Value::Number(num) => num.to_string(),
			Value::Bool(flag) => flag.to_string(),
			_ => continue,
		};

		rendered = rendered.replace(&format!("{{{key}}}"), &replacement);
	}

	rendered
}

fn digest_arguments(arguments: &Value) -> String {
	let canonical = canonical_json(arguments);
	let hash = Sha256::digest(canonical.as_bytes());
	hex::encode(hash)
}

fn canonical_json(value: &Value) -> String {
	match value {
		Value::Object(map) => {
			let mut keys: Vec<&String> = map.keys().collect();
			keys.sort();
			let parts: Vec<String> = keys
				.into_iter()
				.map(|key| {
					let k = serde_json::to_string(key).unwrap_or_default();
					let v = canonical_json(&map[key]);
					format!("{k}:{v}")
				})
				.collect();
			format!("{{{}}}", parts.join(","))
		}
		Value::Array(items) => {
			let parts: Vec<String> = items.iter().map(canonical_json).collect();
			format!("[{}]", parts.join(","))
		}
		other => serde_json::to_string(other).unwrap_or_default(),
	}
}

fn unix_now() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |dur| dur.as_secs())
}
