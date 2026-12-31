//! Sessions: starting them, recognizing their tokens, and ending them.

use std::net::IpAddr;

use chrono::TimeDelta;
use leptoskit_db::Connection;
use leptoskit_db::Id;
use leptoskit_db::Timestamp;
use leptoskit_db::Tx;
use leptoskit_db::Update;

use crate::Aal;
use crate::Account;
use crate::Auth;
use crate::AuthError;
use crate::Device;
use crate::DeviceKind;
use crate::Event;
use crate::EventKind;
use crate::NewSession;
use crate::Place;
use crate::PublicSession;
use crate::RequestInfo;
use crate::Result;
use crate::Session;
use crate::SessionToken;
use crate::SignInAttempt;
use crate::SignedIn;
use crate::Tokens;
use crate::Transport;
use crate::auth::finish;
use crate::events::record;
use crate::user_agent::Agent;

/// How stale `last_seen_at` may get before a request refreshes it, so that
/// a busy session isn't a write on every request.
const SEEN_PRECISION: TimeDelta = TimeDelta::minutes(1);

/// How long a refresh token still works after it was traded, for an app
/// whose refresh response was lost on the way back. Presented again after
/// this, it means someone else holds a copy, and the session ends.
const REFRESH_GRACE: TimeDelta = TimeDelta::seconds(30);

/// How many of an account's latest sessions, and of its latest sign-ins,
/// say which devices and networks it knows.
const FAMILIAR_SESSIONS: u64 = 200;

/// A live session, as [`Auth::resolve_session`] found it.
pub(crate) struct Resolved {
	/// Who it signs in.
	pub signed_in: SignedIn,
	/// Whether its account must have a second factor, and the session
	/// hasn't used one, so it may only set one up.
	pub enrolling: bool,
	/// The operator signed in as the account, when one is.
	#[cfg(feature = "axum")]
	pub impersonator: Option<Id<Account>>,
	/// Who for the platform hosting the app is signed in as the account,
	/// when its token made the session.
	#[cfg(feature = "axum")]
	pub impersonator_name: Option<String>,
}

/// A session that just started: the token for the device, and its row.
#[derive(Debug)]
pub struct SignIn {
	/// The token the device sends back: the cookie, or a native app's
	/// access token.
	pub token: SessionToken,
	/// A native app's refresh token.
	pub refresh: Option<SessionToken>,
	/// The session.
	pub session: Session,
	/// Whether the account was created by this sign-in.
	pub signed_up: bool,
	/// The device's key: a browser's, to keep in its device cookie, the
	/// one it sent or a new one for a browser signing in here for the
	/// first time; a native app's only when it's new, to keep beside its
	/// refresh token.
	pub device_key: Option<SessionToken>,
}

impl SignIn {
	/// Who the new session signs in, as policies see them.
	pub fn signed_in(&self) -> SignedIn {
		signed_in(&self.session)
	}

	/// A native app's tokens, to send it; `None` for a browser's cookie.
	pub fn tokens(&self) -> Option<Tokens> {
		let refresh = self.refresh.as_ref()?;
		let expires_at = self.session.access_expires_at?;
		let left = (expires_at - leptoskit_db::now()).num_seconds();
		Some(Tokens {
			access_token: self.token.expose().to_owned(),
			refresh_token: refresh.expose().to_owned(),
			expires_in: u64::try_from(left).unwrap_or_default(),
			device_key: self.device_key.as_ref().map(|key| key.expose().to_owned()),
		})
	}
}

impl Auth {
	/// Who `token` signs in, if its session is live: not revoked, not
	/// expired, and its account isn't disabled. A native app's access token
	/// also stops working after its own short lifetime. Each use extends the
	/// session's idle lifetime, up to the absolute one.
	///
	/// A session of an account that must have two-step verification, which
	/// hasn't used it, signs no one in here: it may only set it up.
	///
	/// # Errors
	///
	/// When the database fails. An unknown or dead token is `Ok(None)`.
	pub async fn resolve(&self, token: &SessionToken) -> Result<Option<SignedIn>> {
		Ok(self
			.resolve_session(token, None)
			.await?
			.filter(|resolved| !resolved.enrolling)
			.map(|resolved| resolved.signed_in))
	}

	/// The live session `token` belongs to, and whether it may only set up
	/// a second factor. With the `request` it came in, a session used from
	/// a new address notes it, along with the rest of its use, at most once
	/// a minute.
	pub(crate) async fn resolve_session(
		&self,
		token: &SessionToken,
		request: Option<&RequestInfo>,
	) -> Result<Option<Resolved>> {
		let db = &self.inner.db;
		let now = leptoskit_db::now();
		let session = Session::query()
			.filter(|session| {
				session.token_hash.eq(token.hash())
					& session.revoked_at.is_null()
					& session.expires_at.gt(now)
					& session.idle_expires_at.gt(now)
					& (session.access_expires_at.is_null() | session.access_expires_at.gt(now))
			})
			.first(db)
			.await?;
		let Some(session) = session else {
			return Ok(None);
		};

		if !usable(db, session.account_id).await? {
			return Ok(None);
		}

		if now - session.last_seen_at >= SEEN_PRECISION {
			let idle_expires_at = (now + self.idle()?).min(session.expires_at);
			let mut update = Session::update()
				.filter(|row| row.id.eq(session.id))
				.set(|row| row.last_seen_at, now)
				.set(|row| row.idle_expires_at, idle_expires_at);

			if let Some(request) = request {
				update = seen_from(update, &session, request);
			}

			update.run(db).await?;
		}

		let enrolling = session.aal == Aal::One
			&& !self.inner.mfa.optional()
			&& self.mfa_required(db, session.account_id).await?;
		Ok(Some(Resolved {
			signed_in: signed_in(&session),
			enrolling,
			#[cfg(feature = "axum")]
			impersonator: session.impersonator_id,
			#[cfg(feature = "axum")]
			impersonator_name: session.impersonator_name,
		}))
	}

	/// Trades a native app's refresh token for new tokens. Each refresh token
	/// works once: the old access token stops working, and the refresh token
	/// becomes the session's previous one.
	///
	/// The previous refresh token still works for a few seconds, in case the
	/// app never got the response. After that, presenting it again means
	/// someone copied it, so the session ends and the event is recorded.
	/// Apps must refresh one request at a time; the second of two at once
	/// is refused.
	///
	/// # Errors
	///
	/// [`AuthError::SignedOut`] when the token is unknown, already used, or
	/// its session has ended.
	pub async fn refresh(&self, refresh: &SessionToken, request: &RequestInfo) -> Result<SignIn> {
		let tx = self.inner.db.begin().await?;
		let result = self.trade(&tx, &refresh.hash(), request).await;

		// A reused token's session ends whatever the caller hears, so commit
		// before refusing it.
		finish(tx, result).await?.ok_or(AuthError::SignedOut)
	}

	/// The inside of [`Auth::refresh`]: `Ok(None)` when the token was reused
	/// and its session has just ended.
	async fn trade(
		&self,
		tx: &Tx,
		presented: &[u8],
		request: &RequestInfo,
	) -> Result<Option<SignIn>> {
		let now = leptoskit_db::now();
		let session = Session::query()
			.filter(|session| {
				(session.refresh_hash.eq(presented.to_vec())
					| session.previous_refresh_hash.eq(presented.to_vec()))
					& session.revoked_at.is_null()
					& session.expires_at.gt(now)
					& session.idle_expires_at.gt(now)
			})
			.first(tx)
			.await?;
		let Some(session) = session else {
			return Err(AuthError::SignedOut);
		};

		if !usable(tx, session.account_id).await? {
			return Err(AuthError::SignedOut);
		}

		let current = session.refresh_hash.as_deref() == Some(presented);
		let within_grace = session
			.refreshed_at
			.is_some_and(|at| now - at < REFRESH_GRACE);

		if !current && !within_grace {
			end(tx, session.id).await?;
			record(
				tx,
				Some(session.account_id),
				EventKind::RefreshReused,
				request,
			)
			.await?;

			return Ok(None);
		}

		let access = SessionToken::generate()?;
		let refresh = SessionToken::generate()?;
		let mut update = Session::update()
			// Only if no other refresh got here first.
			.filter(|row| row.id.eq(session.id) & row.refresh_hash.eq(session.refresh_hash.clone()))
			.set(|row| row.token_hash, access.hash())
			.set(
				|row| row.access_expires_at,
				Some((now + self.access()?).min(session.expires_at)),
			)
			.set(|row| row.refresh_hash, Some(refresh.hash()))
			.set(|row| row.last_seen_at, now)
			.set(
				|row| row.idle_expires_at,
				(now + self.idle()?).min(session.expires_at),
			);

		update = seen_from(update, &session, request);

		// Within the grace, the token presented stays the previous one, so the
		// grace doesn't stretch; the replacement the app never got stops
		// working.
		if current {
			update = update
				.set(|row| row.previous_refresh_hash, Some(presented.to_vec()))
				.set(|row| row.refreshed_at, Some(now));
		} else {
			// A retry within the grace works once: the presented token stops
			// working, and the replacement it overtakes becomes the previous
			// token with no grace left, so whoever holds that (the app, when
			// the retry was a thief's) ends the session by using it.
			update = update
				.set(
					|row| row.previous_refresh_hash,
					session.refresh_hash.clone(),
				)
				.set(|row| row.refreshed_at, None);
		}

		if update.run(tx).await? == 0 {
			return Err(AuthError::SignedOut);
		}

		Ok(Some(SignIn {
			token: access,
			refresh: Some(refresh),
			session: Session::get(tx, session.id).await?,
			signed_up: false,
			device_key: None,
		}))
	}

	/// Ends the session `token` belongs to, from its own device.
	///
	/// # Errors
	///
	/// When the database fails. An unknown token is already signed out.
	pub async fn sign_out(&self, token: &SessionToken, request: &RequestInfo) -> Result<()> {
		let db = &self.inner.db;
		let session = Session::query()
			.filter(|session| session.token_hash.eq(token.hash()) & session.revoked_at.is_null())
			.first(db)
			.await?;

		if let Some(session) = session {
			let tx = db.begin().await?;
			let result = async {
				end(&tx, session.id).await?;
				record(&tx, Some(session.account_id), EventKind::SignedOut, request).await
			}
			.await;
			finish(tx, result).await?;
		}

		Ok(())
	}

	/// The signed-in person's live sessions, one per device, most recently
	/// used first, with the one `me` came from marked current.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn devices(&self, me: &SignedIn) -> Result<Vec<Device>> {
		self.devices_of(me.account, Some(me.session)).await
	}

	/// `account`'s live sessions, most recently used first, with `current`
	/// marked.
	pub(crate) async fn devices_of(
		&self,
		account: Id<Account>,
		current: Option<Id<Session>>,
	) -> Result<Vec<Device>> {
		let now = leptoskit_db::now();
		let sessions = Session::query()
			.filter(|session| {
				session.account_id.eq(account)
					& session.revoked_at.is_null()
					& session.expires_at.gt(now)
					& session.idle_expires_at.gt(now)
			})
			.order_by(|session| session.last_seen_at.desc())
			.all(&self.inner.db)
			.await?;

		Ok(sessions
			.into_iter()
			.map(|session| device(session, current))
			.collect())
	}

	/// Ends one of the signed-in person's sessions, such as a lost phone's.
	/// Returns whether it was theirs and still live.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn revoke(
		&self,
		me: &SignedIn,
		session: Id<Session>,
		request: &RequestInfo,
	) -> Result<bool> {
		let tx = self.inner.db.begin().await?;
		let result = async {
			let ended = Session::update()
				.filter(|row| {
					row.id.eq(session) & row.account_id.eq(me.account) & row.revoked_at.is_null()
				})
				.set(|row| row.revoked_at, Some(leptoskit_db::now()))
				.run(&tx)
				.await?;

			if ended > 0 {
				record(&tx, Some(me.account), EventKind::SessionRevoked, request).await?;
			}

			Ok(ended > 0)
		}
		.await;

		finish(tx, result).await
	}

	/// Ends every session of the signed-in person's except the current one,
	/// and returns how many ended.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn revoke_others(&self, me: &SignedIn, request: &RequestInfo) -> Result<u64> {
		let tx = self.inner.db.begin().await?;
		let result = async {
			let ended = Session::update()
				.filter(|row| {
					row.account_id.eq(me.account) & row.id.ne(me.session) & row.revoked_at.is_null()
				})
				.set(|row| row.revoked_at, Some(leptoskit_db::now()))
				.run(&tx)
				.await?;

			if ended > 0 {
				record(&tx, Some(me.account), EventKind::SessionRevoked, request).await?;
			}

			Ok(ended)
		}
		.await;

		finish(tx, result).await
	}

	/// Replaces the current session's token with a new one, as every
	/// change in privilege should, so a token captured earlier stops
	/// working. The new session keeps when its owner signed in.
	///
	/// # Errors
	///
	/// [`AuthError::SignedOut`] when the session already ended.
	pub async fn rotate(&self, me: &SignedIn, request: &RequestInfo) -> Result<SignIn> {
		if request.actor.is_some() || request.actor_name.is_some() {
			return Err(AuthError::OperatorRefused(crate::operators::IMPERSONATING));
		}

		let tx = self.inner.db.begin().await?;
		let result = async {
			let ended = Session::update()
				.filter(|row| row.id.eq(me.session) & row.revoked_at.is_null())
				.set(|row| row.revoked_at, Some(leptoskit_db::now()))
				.run(&tx)
				.await?;

			if ended == 0 {
				return Err(AuthError::SignedOut);
			}

			self.open_session(
				&tx,
				me.account,
				me.aal,
				me.authenticated_at,
				me.mfa_at,
				request,
			)
			.await
		}
		.await;

		finish(tx, result).await
	}

	/// Runs the app's sign-in gate, when it registered one: a refusal ends
	/// the whole sign-in, on its own transaction, before anything it would
	/// have made.
	pub(crate) async fn check_gate(&self, tx: &Tx, attempt: &SignInAttempt<'_>) -> Result<()> {
		if let Some(gate) = &self.inner.gate {
			gate.check(tx, attempt).await?;
		}

		Ok(())
	}

	/// Starts a session for `account`, inside the transaction that signed
	/// it in. A device signing in here for the first time gets its device
	/// key, and a sign-in from a new device on a new network emails the
	/// account.
	pub(crate) async fn start_session(
		&self,
		connection: &impl Connection,
		account: Id<Account>,
		aal: Aal,
		authenticated_at: Timestamp,
		mfa_at: Option<Timestamp>,
		request: &RequestInfo,
	) -> Result<SignIn> {
		let unfamiliar =
			self.inner.new_sign_in_notices && self.unfamiliar(connection, account, request).await?;
		let keyed;
		let new_device = request.device_key.is_none();
		let request = if new_device {
			keyed = RequestInfo {
				device_key: Some(SessionToken::generate()?),
				..request.clone()
			};
			&keyed
		} else {
			request
		};
		let mut sign_in = self
			.open_session(connection, account, aal, authenticated_at, mfa_at, request)
			.await?;

		// A browser's cookie is set again with each sign-in; a native app
		// keeps its key once it has one.
		if request.transport == Transport::Cookie || new_device {
			sign_in.device_key.clone_from(&request.device_key);
		}

		if unfamiliar {
			self.notice_new_sign_in(connection, account, request)
				.await?;
		}

		Ok(sign_in)
	}

	/// Whether `request` comes from a device that has signed in to
	/// `account` before: one of its sessions, ended or not, has the
	/// device's key. A device without a key, such as a browser that cleared
	/// its cookies or a private window, is new each time.
	pub(crate) async fn known_device(
		&self,
		connection: &impl Connection,
		account: Id<Account>,
		request: &RequestInfo,
	) -> Result<bool> {
		let Some(key) = &request.device_key else {
			return Ok(false);
		};
		let hash = key.hash();
		let known = Session::query()
			.filter(|session| session.account_id.eq(account) & session.device_hash.eq(hash))
			.first(connection)
			.await?;
		Ok(known.is_some())
	}

	/// Whether `request` comes from a device `account` hasn't signed in
	/// from, on a network it hasn't used: no earlier session has its device
	/// key (or, for a native app that sends none, its name and
	/// `User-Agent`), and none was used from the same network or city. An
	/// account's first sign-in, and one whose sessions all predate the
	/// noting of addresses, is never unfamiliar, nor is a request whose
	/// address isn't known.
	async fn unfamiliar(
		&self,
		connection: &impl Connection,
		account: Id<Account>,
		request: &RequestInfo,
	) -> Result<bool> {
		let Some(ip) = request.ip else {
			return Ok(false);
		};
		let earlier = Session::query()
			.filter(|session| session.account_id.eq(account))
			.order_by(|session| session.created_at.desc())
			.limit(FAMILIAR_SESSIONS)
			.all(connection)
			.await?;

		if earlier.iter().all(|session| session.ip_address.is_none()) {
			return Ok(false);
		}

		let device_hash = request.device_key.as_ref().map(SessionToken::hash);
		let agent = request.user_agent_text();
		let label = request.device();
		let known_device = earlier.iter().any(|session| match &device_hash {
			Some(hash) => session.device_hash.as_ref() == Some(hash),
			// A native app that keeps no key yet is known by its name and
			// agent; a browser without its cookie is new.
			None => {
				request.transport == Transport::Bearer
					&& session.user_agent == agent
					&& session.device == label
			}
		});

		if known_device {
			return Ok(false);
		}

		// Sessions note only the address they were last used from, so the
		// sign-ins' own addresses fill in the rest.
		let signed_in_from = Event::query()
			.filter(|event| event.account_id.eq(account) & event.kind.eq(EventKind::SignedIn))
			.order_by(|event| event.created_at.desc())
			.limit(FAMILIAR_SESSIONS)
			.all(connection)
			.await?;
		let addresses = earlier
			.iter()
			.filter_map(|session| session.ip_address.as_deref())
			.chain(
				signed_in_from
					.iter()
					.filter_map(|event| event.ip.as_deref()),
			)
			.filter_map(|address| address.parse::<IpAddr>().ok());
		let known_network = addresses
			.into_iter()
			.any(|address| same_network(address, ip))
			|| request.place.as_ref().is_some_and(|place| {
				place.city.is_some()
					&& earlier.iter().any(|session| {
						session.city == place.city && session.country == place.country
					})
			});

		Ok(!known_network)
	}

	/// Emails `account` about a sign-in from a device and network it hasn't
	/// used. Best effort, like the other notices.
	async fn notice_new_sign_in(
		&self,
		connection: &impl Connection,
		account: Id<Account>,
		request: &RequestInfo,
	) -> Result<()> {
		let Some(to) = crate::mfa::primary_email(connection, account).await? else {
			return Ok(());
		};
		let (title, text) = new_sign_in_words(self.name_in_emails(), request, leptoskit_db::now());
		self.notify_address(to, &title, &text).await;
		Ok(())
	}

	/// Opens a session for `account`: the row, and the tokens the device
	/// keeps.
	pub(crate) async fn open_session(
		&self,
		connection: &impl Connection,
		account: Id<Account>,
		aal: Aal,
		authenticated_at: Timestamp,
		mfa_at: Option<Timestamp>,
		request: &RequestInfo,
	) -> Result<SignIn> {
		let now = leptoskit_db::now();
		let token = SessionToken::generate()?;
		let expires_at = now + self.absolute()?;

		let (refresh, access_expires_at) = match request.transport {
			Transport::Cookie => (None, None),
			Transport::Bearer => (
				Some(SessionToken::generate()?),
				Some((now + self.access()?).min(expires_at)),
			),
		};

		#[cfg(feature = "organizations")]
		let organization_id = self.starting_organization(connection, account).await?;
		#[cfg(not(feature = "organizations"))]
		let organization_id = None;
		let session = NewSession {
			account_id: account,
			token_hash: token.hash(),
			access_expires_at,
			refresh_hash: refresh.as_ref().map(SessionToken::hash),
			previous_refresh_hash: None,
			refreshed_at: None,
			aal,
			authenticated_at,
			mfa_at,
			last_seen_at: now,
			idle_expires_at: (now + self.idle()?).min(expires_at),
			expires_at,
			device: request.device(),
			user_agent: request.user_agent_text(),
			ip_address: request.ip_text(),
			city: request.place.as_ref().and_then(|place| place.city.clone()),
			country: request
				.place
				.as_ref()
				.and_then(|place| place.country.clone()),
			device_hash: request.device_key.as_ref().map(SessionToken::hash),
			revoked_at: None,
			impersonator_id: request.actor,
			impersonator_name: request.actor_name.clone(),
			organization_id,
			sso_organization_id: None,
		}
		.insert(connection)
		.await?;

		Ok(SignIn {
			token,
			refresh,
			session,
			signed_up: false,
			device_key: None,
		})
	}

	/// Opens a strictly time-bounded session for a synthetic test account.
	///
	/// Unlike operator impersonation on real customer accounts, a synthetic
	/// test session has no `impersonator_name` so normal app flows (including
	/// first-party RPC mutations) behave identically to a real user during UAT,
	/// while attribution is recorded in `auth.test_accounts` and `auth.events`.
	pub(crate) async fn open_bounded_session(
		&self,
		connection: &impl Connection,
		account: Id<Account>,
		aal: Aal,
		authenticated_at: Timestamp,
		expires_at: Timestamp,
		request: &RequestInfo,
	) -> Result<SignIn> {
		let now = leptoskit_db::now();
		let token = SessionToken::generate()?;
		let access_expires_at = (request.transport == Transport::Bearer).then_some(expires_at);

		#[cfg(feature = "organizations")]
		let organization_id = self.starting_organization(connection, account).await?;
		#[cfg(not(feature = "organizations"))]
		let organization_id = None;
		let session = NewSession {
			account_id: account,
			token_hash: token.hash(),
			access_expires_at,
			refresh_hash: None,
			previous_refresh_hash: None,
			refreshed_at: None,
			aal,
			authenticated_at,
			mfa_at: None,
			last_seen_at: now,
			idle_expires_at: (now + self.idle()?).min(expires_at),
			expires_at,
			device: request.device(),
			user_agent: request.user_agent_text(),
			ip_address: request.ip_text(),
			city: request.place.as_ref().and_then(|place| place.city.clone()),
			country: request
				.place
				.as_ref()
				.and_then(|place| place.country.clone()),
			device_hash: request.device_key.as_ref().map(SessionToken::hash),
			revoked_at: None,
			impersonator_id: None,
			impersonator_name: None,
			organization_id,
			sso_organization_id: None,
		}
		.insert(connection)
		.await?;

		Ok(SignIn {
			token,
			refresh: None,
			session,
			signed_up: false,
			device_key: None,
		})
	}

	/// Disables `account`: it can't sign in, and every session it has ends
	/// now. For the app's own code, such as a moderation rule; check that
	/// the caller may. People disable accounts through
	/// [`Operator::disable`](crate::Operator::disable), which records who
	/// and why.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn disable(&self, account: Id<Account>, request: &RequestInfo) -> Result<()> {
		let tx = self.inner.db.begin().await?;
		let result = async {
			let now = leptoskit_db::now();
			let disabled = Account::update()
				.filter(|row| row.id.eq(account) & row.disabled_at.is_null())
				.set(|row| row.disabled_at, Some(now))
				.run(&tx)
				.await?;

			if disabled > 0 {
				// The app's own rows for the account go in the same
				// transaction, so what it holds dies with the disable.
				(self.inner.on_disable)(&tx, account).await?;
				record(&tx, Some(account), EventKind::Disabled, request).await?;
			}

			end_all(&tx, account, request).await?;
			Ok(())
		}
		.await;

		finish(tx, result).await
	}

	/// Ends every session `account` has, the current device's included, and
	/// returns how many ended: "sign out everywhere", or an administrator's
	/// answer to a stolen account.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn sign_out_everywhere(
		&self,
		account: Id<Account>,
		request: &RequestInfo,
	) -> Result<u64> {
		let tx = self.inner.db.begin().await?;
		let result = end_all(&tx, account, request).await;
		finish(tx, result).await
	}

	/// Lets a disabled `account` sign in again. Its old sessions stay ended.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn enable(&self, account: Id<Account>) -> Result<()> {
		Account::update()
			.filter(|row| row.id.eq(account))
			.set(|row| row.disabled_at, None)
			.set(|row| row.disabled_reason, None)
			.set(|row| row.disabled_until, None)
			.run(&self.inner.db)
			.await?;
		Ok(())
	}

	fn idle(&self) -> Result<TimeDelta> {
		lifetime(self.inner.sessions.idle)
	}

	fn absolute(&self) -> Result<TimeDelta> {
		lifetime(self.inner.sessions.absolute)
	}

	pub(crate) fn access(&self) -> Result<TimeDelta> {
		lifetime(self.inner.sessions.access)
	}
}

/// Whether `a` and `b` are on the same network, as far as an address
/// says: the same /24 for IPv4, and the same /48, a site's usual
/// allocation, for IPv6.
fn same_network(a: IpAddr, b: IpAddr) -> bool {
	match (a.to_canonical(), b.to_canonical()) {
		(IpAddr::V4(a), IpAddr::V4(b)) => a.octets()[..3] == b.octets()[..3],
		(IpAddr::V6(a), IpAddr::V6(b)) => a.segments()[..3] == b.segments()[..3],
		_ => false,
	}
}

/// How an email names the device `request` came from, such as "Firefox
/// 133 on macOS" or a native app's name for it, and roughly where it was,
/// such as "Lagos, Nigeria", when the server knew.
pub(crate) fn device_words(request: &RequestInfo) -> (String, Option<String>) {
	let agent = Agent::parse(request.user_agent.as_deref().unwrap_or_default());
	let device = match (agent.browser, agent.version.as_deref(), agent.os) {
		_ if request.transport == Transport::Bearer => request.device(),
		(Some(browser), Some(version), Some(os)) => {
			let major = version.split('.').next().unwrap_or(version);
			format!("{browser} {major} on {os}")
		}
		_ => request.device(),
	};
	let place = request
		.place
		.as_ref()
		.map(|place| {
			[place.city.as_deref(), place.country.as_deref()]
				.into_iter()
				.flatten()
				.collect::<Vec<_>>()
				.join(", ")
		})
		.filter(|place| !place.is_empty());

	(device, place)
}

/// The title and text of the email about a sign-in from a new device, at
/// `at`.
pub(crate) fn new_sign_in_words(
	app: &str,
	request: &RequestInfo,
	at: Timestamp,
) -> (String, String) {
	let (device, place) = device_words(request);
	let from = match (place, request.ip_text()) {
		(Some(place), Some(ip)) => format!(" near {place} ({ip})"),
		(Some(place), None) => format!(" near {place}"),
		(None, Some(ip)) => format!(" at IP address {ip}"),
		(None, None) => String::new(),
	};
	let title = format!("New sign-in from {device}");
	let text = format!(
		"Your {app} account was just signed in to from {device}{from}, on {} UTC. If this was \
		 you, there's nothing to do. If it wasn't, sign that device out from your list of \
		 devices, and check that only you can read your email.",
		at.format("%-d %B %Y at %H:%M")
	);

	(title, text)
}

/// `update`, noting whatever about `request` differs from what `session`
/// noted last: a new address, with its place, and a new `User-Agent`, as a
/// browser has after it updates. A place the new address has none for
/// clears the old one, so a city never names an address it wasn't seen at.
fn seen_from(
	mut update: Update<Session>,
	session: &Session,
	request: &RequestInfo,
) -> Update<Session> {
	let address = request.ip_text();

	if address.is_some() && address != session.ip_address {
		let place = request.place.clone().unwrap_or_default();
		update = update
			.set(|row| row.ip_address, address)
			.set(|row| row.city, place.city)
			.set(|row| row.country, place.country);
	}

	let agent = request.user_agent_text();

	if agent.is_some() && agent != session.user_agent {
		update = update.set(|row| row.user_agent, agent);
	}

	update
}

/// `session` for the list of devices, marked current when it's `current`.
fn device(session: Session, current: Option<Id<Session>>) -> Device {
	let agent = Agent::parse(session.user_agent.as_deref().unwrap_or_default());
	// A native app signs in with tokens: it has a refresh token, and a
	// browser's cookie doesn't.
	let app = session.refresh_hash.is_some();
	let place = (session.city.is_some() || session.country.is_some()).then(|| Place {
		city: session.city.clone(),
		country: session.country.clone(),
	});

	Device {
		current: Some(session.id) == current,
		browser: agent.browser.filter(|_| !app).map(str::to_owned),
		browser_version: agent.version.filter(|_| !app),
		os: agent.os.map(str::to_owned),
		kind: if app { DeviceKind::App } else { agent.kind },
		ip_address: session.ip_address.clone(),
		place,
		session: PublicSession::from(session),
	}
}

/// Whether `account` may still be signed in: it exists, isn't disabled, and
/// if it is a synthetic test account, hasn't passed its `expires_at`.
async fn usable(connection: &impl Connection, account: Id<Account>) -> Result<bool> {
	let found = Account::find(connection, account).await?;
	if found.is_none_or(|row| crate::email::disabled(&row)) {
		return Ok(false);
	}
	let expired_test = crate::TestAccount::query()
		.filter(|row| row.account_id.eq(account) & row.expires_at.lte(leptoskit_db::now()))
		.first(connection)
		.await?
		.is_some();
	Ok(!expired_test)
}

/// Ends every live session of `account`'s, and records it if there were
/// any.
pub(crate) async fn end_all(tx: &Tx, account: Id<Account>, request: &RequestInfo) -> Result<u64> {
	let ended = Session::update()
		.filter(|row| row.account_id.eq(account) & row.revoked_at.is_null())
		.set(|row| row.revoked_at, Some(leptoskit_db::now()))
		.run(tx)
		.await?;

	if ended > 0 {
		record(tx, Some(account), EventKind::SessionRevoked, request).await?;
	}

	Ok(ended)
}

/// Revokes a session.
async fn end(connection: &impl Connection, session: Id<Session>) -> Result<()> {
	Session::update()
		.filter(|row| row.id.eq(session))
		.set(|row| row.revoked_at, Some(leptoskit_db::now()))
		.run(connection)
		.await?;
	Ok(())
}

fn signed_in(session: &Session) -> SignedIn {
	SignedIn {
		account: session.account_id,
		session: session.id,
		aal: session.aal,
		authenticated_at: session.authenticated_at,
		mfa_at: session.mfa_at,
	}
}

pub(crate) fn lifetime(duration: std::time::Duration) -> Result<TimeDelta> {
	TimeDelta::from_std(duration).map_err(|_| AuthError::Config("a lifetime is too long".into()))
}

#[cfg(all(test, feature = "sqlite"))]
mod tests {
	use super::*;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	use crate::Keys;
	use crate::Mailbox;
	use crate::NewAccount;

	#[test]
	fn networks_are_a_v4_slash_24_or_a_v6_slash_48() {
		let ip = |text: &str| text.parse::<IpAddr>().unwrap();

		assert!(same_network(ip("203.0.113.9"), ip("203.0.113.200")));
		assert!(!same_network(ip("203.0.113.9"), ip("203.0.114.9")));
		assert!(same_network(ip("2001:db8:1::1"), ip("2001:db8:1:ff::2")));
		assert!(!same_network(ip("2001:db8:1::1"), ip("2001:db8:2::1")));
		// An IPv4 address written as IPv6 is still IPv4.
		assert!(same_network(ip("::ffff:203.0.113.9"), ip("203.0.113.10")));
		assert!(!same_network(ip("203.0.113.9"), ip("2001:db8:1::1")));
	}

	#[test]
	fn the_new_sign_in_email_says_what_and_where() {
		let at = Timestamp::from_timestamp(1_796_373_060, 0).unwrap();
		let browser = RequestInfo {
			ip: Some("203.0.113.9".parse().unwrap()),
			user_agent: Some(
				"Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
				 Chrome/131.0.0.0 Safari/537.36 Edg/131.0.2903.86"
					.into(),
			),
			place: Place::new(Some("Lagos"), Some("NG")),
			..RequestInfo::default()
		};
		let (title, text) = new_sign_in_words("Notes", &browser, at);
		assert_eq!(title, "New sign-in from Edge 131 on Windows");
		assert!(
			text.starts_with(
				"Your Notes account was just signed in to from Edge 131 on Windows near Lagos, \
				 NG (203.0.113.9), on 4 December 2026 at 08:31 UTC."
			),
			"{text}"
		);

		let app = RequestInfo {
			ip: Some("203.0.113.9".parse().unwrap()),
			user_agent: Some("Notes/1.0 (iPhone; iOS 18.0)".into()),
			transport: Transport::Bearer,
			device_name: Some("Ada's iPhone".into()),
			..RequestInfo::default()
		};
		let (title, text) = new_sign_in_words("Notes", &app, at);
		assert_eq!(title, "New sign-in from Ada's iPhone");
		assert!(
			text.contains("from Ada's iPhone at IP address 203.0.113.9,"),
			"{text}"
		);
	}

	#[tokio::test]
	async fn using_a_session_extends_it_at_most_once_a_minute() {
		let db = leptoskit_db::testing::sqlite().await;
		let auth = Auth::builder(&db, Keys::single("test", [1; 32]))
			.mailer(Mailbox::new())
			.build()
			.unwrap();
		let system = db.system("test");
		let account = NewAccount {
			disabled_at: None,
			disabled_reason: None,
			disabled_until: None,
			locked_until: None,
			default_factor: None,
		}
		.insert(&system)
		.await
		.unwrap();
		let now = leptoskit_db::now();
		let sign_in = auth
			.start_session(
				&system,
				account.id,
				Aal::One,
				now,
				None,
				&RequestInfo::default(),
			)
			.await
			.unwrap();
		let an_hour_ago = now - TimeDelta::hours(1);
		Session::update()
			.filter(|row| row.id.eq(sign_in.session.id))
			.set(|row| row.last_seen_at, an_hour_ago)
			.set(|row| row.idle_expires_at, now + TimeDelta::minutes(5))
			.run(&system)
			.await
			.unwrap();

		auth.resolve(&sign_in.token).await.unwrap().unwrap();
		let seen = Session::get(&system, sign_in.session.id).await.unwrap();
		assert!(seen.last_seen_at >= now);
		assert!(seen.idle_expires_at > now + TimeDelta::days(13));

		// A minute hasn't passed, so the next use writes nothing.
		auth.resolve(&sign_in.token).await.unwrap().unwrap();
		let again = Session::get(&system, sign_in.session.id).await.unwrap();
		assert_eq!(again.last_seen_at, seen.last_seen_at);
	}

	/// A native app signed in to a fresh account, and its service.
	async fn native() -> (Auth, leptoskit_db::Db, SignIn) {
		let db = leptoskit_db::testing::sqlite().await;
		let auth = Auth::builder(&db, Keys::single("test", [1; 32]))
			.mailer(Mailbox::new())
			.build()
			.unwrap();
		let system = db.system("test");
		let account = NewAccount {
			disabled_at: None,
			disabled_reason: None,
			disabled_until: None,
			locked_until: None,
			default_factor: None,
		}
		.insert(&system)
		.await
		.unwrap();
		let request = RequestInfo {
			transport: Transport::Bearer,
			..RequestInfo::default()
		};
		let sign_in = auth
			.start_session(
				&system,
				account.id,
				Aal::One,
				leptoskit_db::now(),
				None,
				&request,
			)
			.await
			.unwrap();
		(auth, db, sign_in)
	}

	fn refresh_token(sign_in: &SignIn) -> &SessionToken {
		sign_in.refresh.as_ref().unwrap()
	}

	#[tokio::test]
	async fn an_expired_access_token_stops_working_until_the_app_refreshes() {
		let (auth, db, sign_in) = native().await;
		Session::update()
			.filter(|row| row.id.eq(sign_in.session.id))
			.set(
				|row| row.access_expires_at,
				Some(leptoskit_db::now() - TimeDelta::seconds(1)),
			)
			.run(&db.system("test"))
			.await
			.unwrap();

		assert_eq!(auth.resolve(&sign_in.token).await.unwrap(), None);
		let refreshed = auth
			.refresh(refresh_token(&sign_in), &RequestInfo::default())
			.await
			.unwrap();
		assert!(auth.resolve(&refreshed.token).await.unwrap().is_some());
		assert_eq!(refreshed.session.id, sign_in.session.id);
	}

	#[tokio::test]
	async fn a_refresh_token_reused_after_the_grace_ends_the_session() {
		let (auth, db, sign_in) = native().await;
		let request = RequestInfo::default();
		let stolen = refresh_token(&sign_in);
		let thief = auth.refresh(stolen, &request).await.unwrap();
		Session::update()
			.filter(|row| row.id.eq(sign_in.session.id))
			.set(
				|row| row.refreshed_at,
				Some(leptoskit_db::now() - REFRESH_GRACE),
			)
			.run(&db.system("test"))
			.await
			.unwrap();

		assert!(matches!(
			auth.refresh(stolen, &request).await,
			Err(AuthError::SignedOut)
		));
		assert_eq!(auth.resolve(&thief.token).await.unwrap(), None);
		assert!(matches!(
			auth.refresh(refresh_token(&thief), &request).await,
			Err(AuthError::SignedOut)
		));
		let session = Session::get(&db.system("test"), sign_in.session.id)
			.await
			.unwrap();
		assert!(session.revoked_at.is_some());
		let events = Event::query().all(&db.system("test")).await.unwrap();
		assert_eq!(
			events.last().map(|event| event.kind),
			Some(EventKind::RefreshReused)
		);
	}

	/// The grace lets an app retry a refresh whose answer it lost, once. A
	/// thief who trades the old token inside the grace doesn't get away with
	/// it: the app's token, which the trade overtook, ends the session when
	/// the app uses it.
	#[tokio::test]
	async fn a_refresh_token_reused_within_the_grace_ends_the_session_when_the_app_returns() {
		let (auth, db, sign_in) = native().await;
		let request = RequestInfo::default();
		let first = refresh_token(&sign_in);
		let app = auth.refresh(first, &request).await.unwrap();
		let thief = auth.refresh(first, &request).await.unwrap();

		assert!(matches!(
			auth.refresh(refresh_token(&app), &request).await,
			Err(AuthError::SignedOut)
		));
		assert_eq!(auth.resolve(&thief.token).await.unwrap(), None);
		let session = Session::get(&db.system("test"), sign_in.session.id)
			.await
			.unwrap();
		assert!(session.revoked_at.is_some());
		let events = Event::query().all(&db.system("test")).await.unwrap();
		assert_eq!(
			events.last().map(|event| event.kind),
			Some(EventKind::RefreshReused)
		);
	}

	/// A retry within the grace works once, and the session carries on.
	#[tokio::test]
	async fn the_grace_trades_the_old_token_once() {
		let (auth, _db, sign_in) = native().await;
		let request = RequestInfo::default();
		let first = refresh_token(&sign_in);
		let _lost = auth.refresh(first, &request).await.unwrap();
		let retried = auth.refresh(first, &request).await.unwrap();

		assert!(matches!(
			auth.refresh(first, &request).await,
			Err(AuthError::SignedOut)
		));
		assert!(auth.resolve(&retried.token).await.unwrap().is_some());
		auth.refresh(refresh_token(&retried), &request)
			.await
			.unwrap();
	}

	#[tokio::test]
	async fn a_disabled_account_cant_refresh() {
		let (auth, db, sign_in) = native().await;
		// Disabled behind the service's back, so its sessions weren't ended.
		Account::update()
			.filter(|row| row.id.eq(sign_in.session.account_id))
			.set(|row| row.disabled_at, Some(leptoskit_db::now()))
			.run(&db.system("test"))
			.await
			.unwrap();

		assert!(matches!(
			auth.refresh(refresh_token(&sign_in), &RequestInfo::default())
				.await,
			Err(AuthError::SignedOut)
		));
	}

	/// The app's hook for a disabled account, counted so a test can see
	/// when it ran. nextest runs each test in its own process.
	struct Hook;

	static HOOK_RAN: AtomicUsize = AtomicUsize::new(0);

	impl crate::auth::OnDisableAccount for Hook {
		async fn on_disable_account(tx: &Tx, account: Id<Account>) -> Result<()> {
			HOOK_RAN.fetch_add(1, Ordering::SeqCst);
			// The disable that ran the hook is visible in its transaction.
			let marked = Account::query()
				.filter(|row| row.id.eq(account) & row.disabled_at.is_not_null())
				.first(tx)
				.await?
				.is_some();
			assert!(marked, "the disable is visible to the hook");
			Ok(())
		}
	}

	/// Disabling an account runs the app's hook, in the disable's
	/// transaction, and only when the disable happened: disabling again,
	/// which changes nothing, runs nothing.
	#[tokio::test]
	async fn disabling_an_account_runs_the_apps_hook_once() {
		let db = leptoskit_db::testing::sqlite().await;
		let auth = Auth::builder(&db, Keys::single("test", [1; 32]))
			.mailer(Mailbox::new())
			.on_disable_account::<Hook>()
			.build()
			.unwrap();
		let system = db.system("test");
		let account = NewAccount {
			disabled_at: None,
			disabled_reason: None,
			disabled_until: None,
			locked_until: None,
			default_factor: None,
		}
		.insert(&system)
		.await
		.unwrap();

		assert_eq!(HOOK_RAN.load(Ordering::SeqCst), 0);
		auth.disable(account.id, &RequestInfo::default())
			.await
			.unwrap();
		assert_eq!(HOOK_RAN.load(Ordering::SeqCst), 1);
		auth.disable(account.id, &RequestInfo::default())
			.await
			.unwrap();
		assert_eq!(HOOK_RAN.load(Ordering::SeqCst), 1);
	}

	#[tokio::test]
	async fn a_browser_session_has_no_tokens_to_refresh() {
		let (auth, db, native) = native().await;
		let browser = auth
			.start_session(
				&db.system("test"),
				native.session.account_id,
				Aal::One,
				leptoskit_db::now(),
				None,
				&RequestInfo::default(),
			)
			.await
			.unwrap();

		assert!(native.tokens().is_some());
		assert_eq!(browser.tokens(), None);
		assert_eq!(browser.session.access_expires_at, None);
		assert!(matches!(
			auth.refresh(&browser.token, &RequestInfo::default()).await,
			Err(AuthError::SignedOut)
		));
	}
}
