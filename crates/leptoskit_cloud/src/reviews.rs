//! Public addresses for guided reviews: `leptoskit review --share`.
//!
//! The computer that runs a review calls a relay, which gives the review an
//! address that opens anywhere (`leptoskit_relay`). The cloud runs one.
//! [`share_review`] gives a signed-in computer a ticket for it: a short-lived
//! JWT of the type [`TICKET_TYPE`] that the relay checks with the control
//! plane's published keys. So the relay needs no database and no secret, and
//! never sees what the computer signs in to the cloud with.

use std::time::Duration;

use leptoskit_db::Timestamp;
use leptoskit_rpc as rpc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// The type a ticket's header names, so that no other token of the cloud's
/// passes for one.
pub const TICKET_TYPE: &str = "lk-relay+jwt";

/// How long a ticket lets a computer in. The connection it opens outlives it,
/// and a new connection takes a new ticket.
pub const TICKET_LIFETIME: Duration = Duration::from_mins(2);

/// How many computers one account can share from at a time. A review is one.
pub const SHARED_AT_ONCE: usize = 10;

/// What a ticket says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketClaims {
	/// The cloud's origin.
	pub iss: String,
	/// The relay's origin.
	pub aud: String,
	/// The account the review is shared by. The addresses are made from it.
	pub sub: String,
	/// When it was made, in seconds since the epoch.
	pub iat: i64,
	/// When it stops letting anyone in, in seconds since the epoch.
	pub exp: i64,
}

/// Which relay to call, and what lets this computer in there.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RelayTicket {
	/// The relay's origin, such as `https://relay.apps.example.com`.
	pub relay: String,
	/// What it asks for.
	pub ticket: String,
	/// When the ticket stops working.
	pub expires_at: Timestamp,
}

impl std::fmt::Debug for RelayTicket {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("RelayTicket")
			.field("relay", &self.relay)
			.field("ticket", &"[redacted]")
			.field("expires_at", &self.expires_at)
			.finish()
	}
}

/// Whether an environment's hostname label is one the relay gives out:
/// `r-`, the twenty letters of an address, and what a review's versions end
/// with. No environment gets such a label.
#[must_use]
pub fn is_relay_label(label: &str) -> bool {
	let Some(rest) = label.strip_prefix("r-") else {
		return false;
	};
	let id = rest
		.strip_suffix("-before")
		.or_else(|| rest.strip_suffix("-after"))
		.unwrap_or(rest);
	id.len() == 20
		&& id
			.bytes()
			.all(|byte| matches!(byte, b'a'..=b'z' | b'2'..=b'7'))
}

/// A ticket to share a review with, for the person who calls or the one a
/// token acts for.
///
/// It is an action, so the ticket is never kept anywhere.
///
/// # Errors
///
/// `Forbidden` (`insufficient_scope`) for a token that can't deploy, or that
/// is bound to one environment; `Conflict` (`reviews_unavailable`) when this
/// cloud has no relay.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "reviews")]
#[rpc::action]
pub async fn share_review(cx: &rpc::ActionCx) -> rpc::Result<RelayTicket> {
	crate::server::reviews::share_review(cx).await
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_relays_labels_are_told_from_the_apps() {
		let id = "abcdefghij234567klmn";

		for own in [
			format!("r-{id}"),
			format!("r-{id}-before"),
			format!("r-{id}-after"),
		] {
			assert!(is_relay_label(&own), "{own}");
		}

		for other in [
			"r-acme".to_owned(),
			"relay-acme".to_owned(),
			format!("r-{id}-other"),
			format!("r-{id}a"),
			format!("r-{}-after", &id[1..]),
			format!("r-{}1", &id[1..]),
			format!("shop-r-{id}"),
			id.to_owned(),
		] {
			assert!(!is_relay_label(&other), "{other}");
		}
	}

	#[test]
	fn a_ticket_stays_out_of_logs() {
		let ticket = RelayTicket {
			relay: "https://relay.example.com".to_owned(),
			ticket: "eyJ.secret".to_owned(),
			expires_at: leptoskit_db::now(),
		};
		assert!(!format!("{ticket:?}").contains("secret"));
	}
}
