//! Public addresses for guided reviews: `leptoskit review --share`.
//!
//! The computer that runs a review calls a relay, which gives the review an
//! address that opens anywhere (`leptoskit_relay`). The cloud runs one.
//! [`share_review`] gives a signed-in computer a ticket for it: a short-lived
//! JWT of the type [`TICKET_TYPE`] that the relay checks with the control
//! plane's published keys. So the relay needs no database and no secret, and
//! never sees what the computer signs in to the cloud with.
//!
//! The address by itself lets nobody in, so it can stand on a pull request
//! that anyone reads. Whoever opens it is sent to the console, where
//! [`open_review`] gives them an entry: a JWT of the type [`ENTRY_TYPE`] that
//! is good for that one review, for a minute. The computer that shares the
//! review hands it to [`admit_reviewer`], which says whether to let them in.
//! That is the person who shares it, and whoever may deploy the project it is
//! about.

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

/// The type of what lets a person in at one review.
pub const ENTRY_TYPE: &str = "lk-review+jwt";

/// Where a review takes an entry, before the entry itself.
pub const ENTRY_PATH: &str = "/r/enter";

/// How long an entry can be used.
pub const ENTRY_LIFETIME: Duration = Duration::from_mins(1);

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

/// What an entry says. The review sees it, so it has no name and no address
/// in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryClaims {
	/// The cloud's origin.
	pub iss: String,
	/// The review's label, such as `r-…`.
	pub aud: String,
	/// The account of who wants in.
	pub sub: String,
	/// The project the review said it is about, when they may deploy it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub project: Option<String>,
	/// When it was made, in seconds since the epoch.
	pub iat: i64,
	/// When it stops working, in seconds since the epoch.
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

/// Where to go to get in at a review.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewEntry {
	/// The review's address, with the entry in it.
	pub url: String,
}

impl std::fmt::Debug for ReviewEntry {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("ReviewEntry")
			.field("url", &"[redacted]")
			.finish()
	}
}

/// Someone to let in at a review.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Reviewer {
	/// Their email address, when they have one.
	pub email: Option<String>,
}

/// Whether a label is the address of a review's page: `r-` and its twenty
/// letters.
#[must_use]
pub fn is_review_label(label: &str) -> bool {
	is_relay_label(label) && label.len() == "r-".len() + 20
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

/// Gives a signed-in person an entry to the review at `review`, and says where
/// to go with it.
///
/// `review` is its label, such as `r-…`, and `version` is `before` or `after`
/// for someone who goes to that version by itself. `organization` and
/// `project` are the slugs of what the review says it is about. Whether
/// the person may deploy that is checked here, with the session they have now
/// and what the organisation asks of it. Someone who may not still gets an
/// entry, since it may be their own review.
///
/// # Errors
///
/// `Forbidden` (`person_required`) for a token; `BadRequest`
/// (`review_unknown`) when `review` isn't the address of one; `Conflict`
/// (`reviews_unavailable`) when this cloud has no relay.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "reviews")]
#[rpc::action]
pub async fn open_review(
	cx: &rpc::ActionCx,
	review: String,
	organization: Option<String>,
	project: Option<String>,
	version: Option<String>,
) -> rpc::Result<ReviewEntry> {
	crate::server::reviews::open_review(cx, review, organization, project, version).await
}

/// Says who an entry is from, when they may come in at the caller's review:
/// the caller, or someone who may deploy the project it is about. `entry` is
/// what [`open_review`] put in the address they came with.
///
/// # Errors
///
/// `Forbidden` (`not_invited`) for anyone else, and for an entry that is too
/// old, or for another review; `Forbidden` or `NotFound` when the caller can't
/// deploy the project themselves.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "reviews")]
#[rpc::action]
pub async fn admit_reviewer(
	cx: &rpc::ActionCx,
	review: String,
	organization: Option<String>,
	project: Option<String>,
	entry: String,
) -> rpc::Result<Reviewer> {
	crate::server::reviews::admit_reviewer(cx, review, organization, project, entry).await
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
			assert_eq!(is_review_label(&own), own.len() == 22, "{own}");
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
