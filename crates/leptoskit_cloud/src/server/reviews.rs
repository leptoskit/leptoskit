//! The body of [`crate::reviews`]'s operation, and the check a relay makes.

use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use leptoskit_rpc as rpc;
use serde_json::Value;
use tokio::sync::Mutex;

use super::identity::caller;
use super::services;
use crate::access::Permission;
use crate::reviews::RelayTicket;
use crate::reviews::TICKET_LIFETIME;
use crate::reviews::TICKET_TYPE;
use crate::reviews::TicketClaims;

/// How far a relay's clock may be from the control plane's, in seconds.
const SKEW: i64 = 30;

/// How long the published keys are used before they are read again.
const KEYS_LAST: Duration = Duration::from_mins(10);

/// The shortest time between two reads of the keys, so that made-up tickets
/// can't have the relay ask the control plane over and over.
const KEYS_REST: Duration = Duration::from_secs(5);

/// How long the control plane has to answer with its keys.
const KEYS_TIMEOUT: Duration = Duration::from_secs(10);

/// The most a document of keys can weigh.
const KEYS_LIMIT: usize = 64 * 1024;

pub(crate) async fn share_review(cx: &rpc::ActionCx) -> rpc::Result<RelayTicket> {
	let caller = caller(cx.context())?;
	let services = services(cx.context())?;

	if let Some(token) = caller.token()
		&& (token.environment.is_some()
			|| !token
				.scopes
				.iter()
				.any(|scope| scope.allows(Permission::Deploy)))
	{
		return Err(rpc::Error::forbidden(
			"insufficient_scope: sharing a review puts an app on the internet, so a token needs \
			 the `deploy` scope for it",
		));
	}

	let (Some(relay), Some((idp, _))) = (&services.shipping().relay, services.app_bridge()) else {
		return Err(rpc::Error::conflict(
			"reviews_unavailable: this cloud has no relay to share reviews with",
		));
	};
	let expires_at = leptoskit_db::now() + TICKET_LIFETIME;
	let claims = TicketClaims {
		iss: idp.issuer().to_owned(),
		aud: relay.clone(),
		sub: caller.account().uuid().to_string(),
		iat: leptoskit_db::now().timestamp(),
		exp: expires_at.timestamp(),
	};
	let claims =
		serde_json::to_value(&claims).map_err(|error| rpc::Error::server(error.to_string()))?;
	let ticket = idp
		.sign_jwt(TICKET_TYPE, &claims)
		.await
		.map_err(|error| rpc::Error::server(error.to_string()))?;

	Ok(RelayTicket {
		relay: relay.clone(),
		ticket,
		expires_at,
	})
}

/// Checks the tickets [`share_review`](crate::reviews::share_review) gives
/// out, with nothing but the control plane's published keys.
#[derive(Clone)]
pub struct Tickets {
	issuer: String,
	relay: String,
	jwks: String,
	client: reqwest::Client,
	keys: Arc<Mutex<Keys>>,
}

/// The keys as they were last read.
#[derive(Default)]
struct Keys {
	document: Value,
	asked: Option<Instant>,
	read: Option<Instant>,
}

impl std::fmt::Debug for Tickets {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Tickets")
			.field("issuer", &self.issuer)
			.field("relay", &self.relay)
			.field("jwks", &self.jwks)
			.finish_non_exhaustive()
	}
}

impl Tickets {
	/// Takes tickets for the relay at the origin `relay`, from the control
	/// plane at the origin `issuer`, whose keys are at `jwks`.
	///
	/// # Errors
	///
	/// When there can't be an HTTP client.
	pub fn new(issuer: &str, relay: &str, jwks: &str) -> Result<Self, String> {
		Ok(Self {
			issuer: issuer.trim_end_matches('/').to_owned(),
			relay: relay.trim_end_matches('/').to_owned(),
			jwks: jwks.to_owned(),
			client: reqwest::Client::builder()
				.timeout(KEYS_TIMEOUT)
				.redirect(reqwest::redirect::Policy::none())
				.build()
				.map_err(|error| error.to_string())?,
			keys: Arc::default(),
		})
	}

	/// The account `ticket` lets in, or why it lets nobody in, in words for
	/// the person who runs the command.
	///
	/// # Errors
	///
	/// When the ticket isn't one the control plane made for this relay, is too
	/// old, or can't be checked right now.
	pub async fn account(&self, ticket: &str) -> Result<String, String> {
		let refused = || "that isn't a ticket for this relay".to_owned();
		let claims = match self.signed(ticket).await? {
			Some(claims) => {
				serde_json::from_value::<TicketClaims>(claims).map_err(|_| refused())?
			}
			None => return Err(refused()),
		};

		if claims.iss != self.issuer || claims.aud != self.relay || claims.sub.is_empty() {
			return Err(refused());
		}

		let now = leptoskit_db::now().timestamp();
		let longest = i64::try_from(TICKET_LIFETIME.as_secs()).unwrap_or(i64::MAX);

		if claims.exp <= now - SKEW || claims.iat > now + SKEW || claims.exp - claims.iat > longest
		{
			return Err(
				"the ticket's time is over. Check this computer's clock if it happens again"
					.to_owned(),
			);
		}

		Ok(claims.sub)
	}

	/// What a ticket says, when the control plane signed it.
	async fn signed(&self, ticket: &str) -> Result<Option<Value>, String> {
		// Anything a stranger sends comes here, so nothing is asked of the
		// control plane before it looks like a ticket.
		if ticket.len() > 4096 || ticket.split('.').count() != 3 {
			return Ok(None);
		}

		let mut keys = self.keys.lock().await;
		let check = |keys: &Keys| leptoskit_idp::verify_jwt(&keys.document, TICKET_TYPE, ticket);

		if keys.read.is_some_and(|read| read.elapsed() < KEYS_LAST)
			&& let Some(claims) = check(&keys)
		{
			return Ok(Some(claims));
		}

		// The control plane may sign with a newer key by now.
		if keys.asked.is_none_or(|asked| asked.elapsed() >= KEYS_REST) {
			keys.asked = Some(Instant::now());

			match self.read_keys().await {
				Ok(document) => {
					keys.document = document;
					keys.read = Some(Instant::now());
				}
				Err(error) => {
					eprintln!("couldn't read the control plane's keys: {error}");
				}
			}
		}

		if keys.read.is_none() {
			return Err("tickets can't be checked right now".to_owned());
		}

		Ok(check(&keys))
	}

	async fn read_keys(&self) -> Result<Value, String> {
		let mut response = self
			.client
			.get(&self.jwks)
			.send()
			.await
			.and_then(reqwest::Response::error_for_status)
			.map_err(|error| error.to_string())?;
		let mut document = Vec::new();

		while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
			document.extend_from_slice(&chunk);

			if document.len() > KEYS_LIMIT {
				return Err("the document of keys is too large".to_owned());
			}
		}

		serde_json::from_slice(&document).map_err(|error| error.to_string())
	}
}
