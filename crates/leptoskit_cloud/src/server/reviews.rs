//! The bodies of [`crate::reviews`]'s operations, and the check a relay makes.

use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use leptoskit_auth::Account;
use leptoskit_db::Context;
use leptoskit_db::Id;
use leptoskit_idp::Idp;
use leptoskit_rpc as rpc;
use serde::Serialize;
use serde_json::Value;
use tokio::sync::Mutex;

use super::Services;
use super::authorize;
use super::identity::Caller;
use super::identity::caller;
use super::services;
use crate::access::Permission;
use crate::reviews::ENTRY_LIFETIME;
use crate::reviews::ENTRY_PATH;
use crate::reviews::ENTRY_TYPE;
use crate::reviews::EntryClaims;
use crate::reviews::RelayTicket;
use crate::reviews::ReviewEntry;
use crate::reviews::Reviewer;
use crate::reviews::TICKET_LIFETIME;
use crate::reviews::TICKET_TYPE;
use crate::reviews::TicketClaims;
use crate::reviews::is_review_label;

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

/// `Forbidden` for a token that can't deploy. Whoever shares a review puts an
/// app on the internet, as a deployment does.
fn may_share(caller: &Caller) -> rpc::Result<()> {
	let is_allowed = caller.token().is_none_or(|token| {
		token.environment.is_none()
			&& token
				.scopes
				.iter()
				.any(|scope| scope.allows(Permission::Deploy))
	});

	if is_allowed {
		Ok(())
	} else {
		Err(rpc::Error::forbidden(
			"insufficient_scope: sharing a review puts an app on the internet, so a token needs \
			 the `deploy` scope for it",
		))
	}
}

/// The relay's origin, and what signs for it.
fn relay(services: &Services) -> rpc::Result<(&str, &Idp)> {
	services
		.shipping()
		.relay
		.as_deref()
		.zip(services.app_bridge().map(|(idp, _)| idp))
		.ok_or_else(|| {
			rpc::Error::conflict(
				"reviews_unavailable: this cloud has no relay to share reviews with",
			)
		})
}

async fn sign(idp: &Idp, typ: &str, claims: &impl Serialize) -> rpc::Result<String> {
	let failed = |error: String| rpc::Error::server(error);
	let claims = serde_json::to_value(claims).map_err(|error| failed(error.to_string()))?;
	idp.sign_jwt(typ, &claims)
		.await
		.map_err(|error| failed(error.to_string()))
}

pub(crate) async fn share_review(cx: &rpc::ActionCx) -> rpc::Result<RelayTicket> {
	let caller = caller(cx.context())?;
	may_share(caller)?;
	let (relay, idp) = relay(services(cx.context())?)?;
	let now = leptoskit_db::now();
	let expires_at = now + TICKET_LIFETIME;
	let ticket = sign(
		idp,
		TICKET_TYPE,
		&TicketClaims {
			iss: idp.issuer().to_owned(),
			aud: relay.to_owned(),
			sub: caller.account().uuid().to_string(),
			iat: now.timestamp(),
			exp: expires_at.timestamp(),
		},
	)
	.await?;

	Ok(RelayTicket {
		relay: relay.to_owned(),
		ticket,
		expires_at,
	})
}

/// `review`, when it is the address of one.
fn known(review: &str) -> rpc::Result<&str> {
	if is_review_label(review) {
		Ok(review)
	} else {
		Err(rpc::Error::invalid(
			"review_unknown: that isn't the address of a review",
		))
	}
}

/// The ID of the project the caller may deploy, or why not.
async fn deployable(
	context: &Context,
	organization: Option<&str>,
	project: Option<&str>,
) -> rpc::Result<Option<String>> {
	let Some((organization, project)) = organization.zip(project) else {
		return Ok(None);
	};
	let db = services(context)?.db();
	let (_, project) =
		authorize::project(db, context, organization, project, Permission::Deploy).await?;
	Ok(Some(project.id.uuid().to_string()))
}

pub(crate) async fn open_review(
	cx: &rpc::ActionCx,
	review: String,
	organization: Option<String>,
	project: Option<String>,
	version: Option<String>,
) -> rpc::Result<ReviewEntry> {
	let Caller::Person { account, .. } = caller(cx.context())? else {
		return Err(authorize::person_required("open a review"));
	};
	let services = services(cx.context())?;
	let (relay, idp) = relay(services)?;
	let review = known(&review)?;
	let project = match deployable(cx.context(), organization.as_deref(), project.as_deref()).await
	{
		Ok(project) => project,
		// It may still be their own review. Anything else is theirs to sort
		// out first, such as the single sign-on their organisation asks for.
		Err(error)
			if [
				"insufficient_role:",
				"project_not_found:",
				"organization_not_found:",
			]
			.iter()
			.any(|code| error.message().starts_with(code)) =>
		{
			None
		}
		Err(error) => return Err(error),
	};
	let now = leptoskit_db::now();
	let entry = sign(
		idp,
		ENTRY_TYPE,
		&EntryClaims {
			iss: idp.issuer().to_owned(),
			aud: review.to_owned(),
			sub: account.uuid().to_string(),
			project,
			iat: now.timestamp(),
			exp: (now + ENTRY_LIFETIME).timestamp(),
		},
	)
	.await?;
	let failed = |error: &dyn std::fmt::Display| rpc::Error::server(error.to_string());
	let mut url = url::Url::parse(relay).map_err(|error| failed(&error))?;
	url.set_host(Some(&format!(
		"{review}.{}",
		services.shipping().apps_domain
	)))
	.map_err(|error| failed(&error))?;
	url.set_path(&format!("{ENTRY_PATH}/{entry}"));

	match version.as_deref() {
		None => {}
		Some(version @ ("before" | "after")) => {
			url.query_pairs_mut().append_pair("version", version);
		}
		Some(_) => {
			return Err(rpc::Error::invalid(
				"invalid_version: a review has the versions `before` and `after`",
			));
		}
	}

	Ok(ReviewEntry { url: url.into() })
}

pub(crate) async fn admit_reviewer(
	cx: &rpc::ActionCx,
	review: String,
	organization: Option<String>,
	project: Option<String>,
	entry: String,
) -> rpc::Result<Reviewer> {
	let caller = caller(cx.context())?;
	may_share(caller)?;
	let services = services(cx.context())?;
	let (_, idp) = relay(services)?;
	let review = known(&review)?;
	let old = || {
		rpc::Error::forbidden("not_invited: that link was for another review, or its time is over")
	};

	// Whoever reaches the review can send anything as an entry.
	if entry.len() > 4096 {
		return Err(old());
	}

	let keys = idp
		.jwks()
		.await
		.map_err(|error| rpc::Error::server(error.to_string()))?;
	let claims = leptoskit_idp::verify_jwt(&keys, ENTRY_TYPE, &entry)
		.and_then(|claims| serde_json::from_value::<EntryClaims>(claims).ok())
		.filter(|claims| {
			claims.iss == idp.issuer()
				&& claims.aud == review
				&& claims.exp > leptoskit_db::now().timestamp()
		})
		.ok_or_else(old)?;
	let visitor = claims
		.sub
		.parse::<uuid::Uuid>()
		.map(Id::<Account>::from_uuid)
		.map_err(|_| old())?;

	if visitor != caller.account() {
		let project = deployable(cx.context(), organization.as_deref(), project.as_deref()).await?;

		if project.is_none() || project != claims.project {
			return Err(rpc::Error::forbidden(
				"not_invited: this review is open to the person who shares it, and to everyone \
				 who may deploy its project",
			));
		}
	}

	Ok(Reviewer {
		email: super::primary_email(services.db(), visitor).await?,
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
