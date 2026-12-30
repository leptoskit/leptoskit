//! The audit trail.

use leptoskit_db::Connection;
use leptoskit_db::Id;

use crate::Account;
use crate::Activity;
use crate::Auth;
use crate::Event;
use crate::EventKind;
use crate::NewEvent;
use crate::Place;
use crate::RequestInfo;
use crate::Result;
use crate::user_agent::Agent;

/// The longest `detail` kept, in characters.
const DETAIL_LENGTH: usize = 200;

/// The most entries one page of [`Auth::activity`] holds.
const ACTIVITY_PAGE: u64 = 50;

/// Records that `kind` happened to `account`, from `request`.
pub(crate) async fn record(
	connection: &impl Connection,
	account: Option<Id<Account>>,
	kind: EventKind,
	request: &RequestInfo,
) -> Result<()> {
	record_with(connection, account, kind, None, request).await
}

pub(crate) async fn record_with(
	connection: &impl Connection,
	account: Option<Id<Account>>,
	kind: EventKind,
	detail: Option<&str>,
	request: &RequestInfo,
) -> Result<()> {
	NewEvent {
		account_id: account,
		actor_id: request.actor,
		actor_name: request.actor_name.clone(),
		kind,
		detail: detail.map(|detail| detail.chars().take(DETAIL_LENGTH).collect()),
		ip: request.ip_text(),
		user_agent: request.user_agent_text(),
		city: request.place.as_ref().and_then(|place| place.city.clone()),
		country: request
			.place
			.as_ref()
			.and_then(|place| place.country.clone()),
	}
	.insert(connection)
	.await?;
	Ok(())
}

impl Auth {
	/// Adds to the audit trail: `kind` happened to `account`, from
	/// `request`, concerning `detail`, such as the name of the app that was
	/// connected. For crates that build on sign-in, such as `leptoskit_idp`,
	/// to record their own events in `auth.events` next to sign-in's.
	///
	/// Pass the transaction that made the change, so the event and the
	/// change land together. `detail` is cut to 200 characters; never put a
	/// credential in it.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn record(
		&self,
		connection: &impl Connection,
		account: Option<Id<Account>>,
		kind: EventKind,
		detail: Option<&str>,
		request: &RequestInfo,
	) -> Result<()> {
		record_with(connection, account, kind, detail, request).await
	}

	/// What happened to `account` lately, newest first, as its owner's
	/// "recent activity" lists it: 50 entries at most, from before `before`
	/// when it's given, the last entry of the page before.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`](crate::AuthError::NotFound) when `before`
	/// isn't one of the account's entries; when the database fails.
	pub async fn activity(
		&self,
		account: Id<Account>,
		before: Option<Id<Event>>,
	) -> Result<Vec<Activity>> {
		self.activity_page(account, before, activity).await
	}

	/// [`Auth::activity`], as an operator sees it: with who acted for the
	/// platform hosting the app.
	pub(crate) async fn operator_activity(
		&self,
		account: Id<Account>,
		before: Option<Id<Event>>,
	) -> Result<Vec<Activity>> {
		self.activity_page(account, before, operator_activity).await
	}

	async fn activity_page(
		&self,
		account: Id<Account>,
		before: Option<Id<Event>>,
		view: fn(Event) -> Activity,
	) -> Result<Vec<Activity>> {
		let db = &self.inner.db;
		let mut query = Event::query().filter(|event| event.account_id.eq(account));

		if let Some(before) = before {
			let last = Event::query()
				.filter(|event| event.id.eq(before) & event.account_id.eq(account))
				.first(db)
				.await?
				.ok_or(crate::AuthError::NotFound)?;
			query = query.filter(|event| {
				event.created_at.lt(last.created_at)
					| (event.created_at.eq(last.created_at) & event.id.lt(last.id))
			});
		}

		let events = query
			.order_by(|event| event.created_at.desc())
			.order_by(|event| event.id.desc())
			.limit(ACTIVITY_PAGE)
			.all(db)
			.await?;

		Ok(events.into_iter().map(view).collect())
	}

	/// Counts an attempt at `action` from `source` against `limit`, through
	/// the same rate limiter sign-in uses, for crates that build on it, such
	/// as `leptoskit_idp` counting guesses at device codes. The two are
	/// hashed together, apart from sign-in's own counters, so neither is
	/// stored.
	///
	/// # Errors
	///
	/// [`AuthError::RateLimited`](crate::AuthError::RateLimited) when the
	/// limit is used up, or when the limiter fails.
	pub async fn limit_attempts(
		&self,
		action: &str,
		source: &str,
		limit: crate::Limit,
	) -> Result<()> {
		let key = crate::secrets::digest(&[b"extension", action.as_bytes(), source.as_bytes()]);
		self.inner.limiter.hit(&key, limit).await
	}
}

/// `event` as its account's owner sees it. What an operator did says
/// nothing of the operator's device or whereabouts, or, for the platform
/// hosting the app, who they are.
pub(crate) fn activity(event: Event) -> Activity {
	Activity {
		actor_name: None,
		..seen(event)
	}
}

/// `event` as an operator sees it: as its owner does, and who acted for the
/// platform hosting the app.
pub(crate) fn operator_activity(event: Event) -> Activity {
	let actor_name = event.actor_name.clone();
	Activity {
		actor_name,
		..seen(event)
	}
}

fn seen(mut event: Event) -> Activity {
	let by_operator = event.actor_name.is_some()
		|| event
			.actor_id
			.is_some_and(|actor| Some(actor) != event.account_id);

	if by_operator {
		event.user_agent = None;
		event.ip = None;
		event.city = None;
		event.country = None;
	}

	let agent = Agent::parse(event.user_agent.as_deref().unwrap_or_default());
	let place = (event.city.is_some() || event.country.is_some()).then_some(Place {
		city: event.city,
		country: event.country,
	});

	Activity {
		id: event.id,
		kind: event.kind,
		by_operator,
		detail: event.detail,
		at: event.created_at,
		browser: agent.browser.map(str::to_owned),
		browser_version: agent.version,
		os: agent.os.map(str::to_owned),
		ip_address: event.ip,
		place,
		actor_name: event.actor_name,
	}
}
