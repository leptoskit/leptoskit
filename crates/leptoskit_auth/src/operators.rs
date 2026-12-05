//! Operators: the people an app lets act on other people's accounts, such
//! as its support staff in the admin. They look accounts up, see what the
//! owner's own account pages show, and disable, enable, unlock, reset
//! two-step verification, delete, or sign in as the account to see what
//! its owner sees. Every change needs the operator to have proved who they
//! are within the last five minutes, names them on the audit trail, and
//! never touches another operator's account.

use std::time::Duration;

use chrono::TimeDelta;
use leptoskit_db::Id;
use leptoskit_db::Timestamp;

use crate::Aal;
use crate::Account;
use crate::AccountOverview;
use crate::AccountSummary;
use crate::Activity;
use crate::Auth;
use crate::AuthError;
use crate::Challenge;
use crate::Disabled;
use crate::EmailAddress;
use crate::Event;
use crate::EventKind;
use crate::ImpersonationLink;
use crate::NewChallenge;
use crate::Purpose;
use crate::RequestInfo;
use crate::Result;
use crate::Session;
use crate::SessionToken;
use crate::SignIn;
use crate::SignedIn;
use crate::auth::finish;
use crate::events::record;

/// How recently an operator must have proved who they are to change
/// someone's account: five minutes.
pub const OPERATOR_WINDOW: Duration = Duration::from_mins(5);

/// The most accounts one search lists.
const SEARCH_LIMIT: u64 = 50;

/// The longest reason kept for disabling an account, in characters.
const REASON_LENGTH: usize = 500;

/// How long a session signed in as someone else lasts: an hour, however
/// it's used.
pub const IMPERSONATION_LIFETIME: Duration = Duration::from_hours(1);

/// How long a link to sign in as someone else works: a minute.
const LINK_LIFETIME: TimeDelta = TimeDelta::minutes(1);

/// What a session signed in as someone else is refused.
pub(crate) const IMPERSONATING: &str =
	"you're signed in as someone else, so you can't change how they sign in";

/// How an operator proved who they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Proof {
	/// With this site's own session, which steps up.
	Session,
	/// With an access token another app of the site's sends for them, such
	/// as the admin's. The token's `auth_time` is when they last signed in
	/// at this site, second step included.
	Delegated,
}

/// Someone who may act on other people's accounts: one of the app's
/// [`operator_roles`](crate::AuthBuilder::operator_roles) holders, from
/// [`Auth::operator`].
///
/// ```ignore
/// let operator = auth.operator(&me).await?;
/// let found = operator.search("ada@").await?;
/// operator
/// 	.disable(found[0].id, "chargeback fraud", None, &request)
/// 	.await?;
/// ```
///
/// Reading needs only the role. Each change also needs the operator to
/// have stepped up within [`OPERATOR_WINDOW`] (or, with no second factor,
/// signed in that recently), refuses an operator's account, their own
/// included, and records the operator as the event's actor.
#[derive(Clone, Debug)]
pub struct Operator {
	auth: Auth,
	me: SignedIn,
	proof: Proof,
}

impl Auth {
	/// Whether `account` holds one of the
	/// [`operator_roles`](crate::AuthBuilder::operator_roles), as the app's
	/// [`Roles`](crate::Roles) hook reads them. Without a hook, no one does.
	///
	/// # Errors
	///
	/// As the hook and the database fail.
	pub async fn is_operator(&self, account: Id<Account>) -> Result<bool> {
		if !self.has_operators() {
			return Ok(false);
		}

		let roles = self.roles(account).await?;
		Ok(roles
			.iter()
			.any(|role| self.inner.operator_roles.contains(role)))
	}

	/// Whether anyone can be an operator here: the app named operator roles
	/// and reads roles with a [`Roles`](crate::Roles) hook.
	pub fn has_operators(&self) -> bool {
		self.has_roles() && !self.inner.operator_roles.is_empty()
	}

	/// `me`, as an operator.
	///
	/// # Errors
	///
	/// [`AuthError::NotAllowed`] when `me` holds none of the operator roles;
	/// as the [`Roles`](crate::Roles) hook and the database fail.
	pub async fn operator(&self, me: &SignedIn) -> Result<Operator> {
		self.operator_by(me, Proof::Session).await
	}

	/// `me`, as an operator, through an access token another app of the
	/// site's sent for them: changes need them to have signed in at this
	/// site within [`OPERATOR_WINDOW`].
	pub(crate) async fn delegated_operator(&self, me: &SignedIn) -> Result<Operator> {
		self.operator_by(me, Proof::Delegated).await
	}

	async fn operator_by(&self, me: &SignedIn, proof: Proof) -> Result<Operator> {
		if !self.is_operator(me.account).await? {
			return Err(AuthError::NotAllowed);
		}

		Ok(Operator {
			auth: self.clone(),
			me: me.clone(),
			proof,
		})
	}
}

impl Operator {
	/// The operator's own account.
	pub const fn account(&self) -> Id<Account> {
		self.me.account
	}

	/// Accounts whose address contains `query`, ignoring case, or the
	/// account whose ID it is; the newest accounts when it's empty. 50 at
	/// most, newest first.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn search(&self, query: &str) -> Result<Vec<AccountSummary>> {
		let db = &self.auth.inner.db;
		let query = query.trim();

		let accounts = if let Ok(id) = Id::<Account>::parse(query) {
			Account::find(db, id).await?.into_iter().collect()
		} else if query.is_empty() {
			Account::query()
				.order_by(|account| account.created_at.desc())
				.limit(SEARCH_LIMIT)
				.all(db)
				.await?
		} else {
			// `%` and `\` would change what the pattern means; `_` only
			// widens it.
			let needle: String = query
				.chars()
				.filter(|character| !matches!(character, '%' | '\\'))
				.collect();
			let pattern = format!("%{needle}%");
			let ids: Vec<Id<Account>> = EmailAddress::query()
				.filter(|email| email.address.ilike(&pattern))
				.limit(SEARCH_LIMIT * 4)
				.all(db)
				.await?
				.into_iter()
				.map(|email| email.account_id)
				.collect();
			Account::query()
				.filter(|account| account.id.in_list(ids))
				.order_by(|account| account.created_at.desc())
				.limit(SEARCH_LIMIT)
				.all(db)
				.await?
		};

		let ids: Vec<Id<Account>> = accounts.iter().map(|account| account.id).collect();
		let primary = EmailAddress::query()
			.filter(|email| email.account_id.in_list(ids) & email.is_primary.eq(true))
			.all(db)
			.await?;
		let now = leptoskit_db::now();

		Ok(accounts
			.into_iter()
			.map(|account| AccountSummary {
				id: account.id,
				email: primary
					.iter()
					.find(|email| email.account_id == account.id)
					.map(|email| email.address.clone()),
				created_at: account.created_at,
				disabled: crate::email::disabled(&account),
				locked: account.locked_until.is_some_and(|until| until > now),
			})
			.collect())
	}

	/// Everything about `account` an operator sees: its state, what its
	/// owner's account pages show, and its latest activity.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when there's no such account; as the
	/// [`Roles`](crate::Roles) hook and the database fail.
	pub async fn overview(&self, account: Id<Account>) -> Result<AccountOverview> {
		let auth = &self.auth;
		let row = Account::find(&auth.inner.db, account)
			.await?
			.ok_or(AuthError::NotFound)?;
		let disabled = crate::email::disabled(&row).then(|| Disabled {
			at: row.disabled_at.unwrap_or(row.created_at),
			reason: row.disabled_reason.clone(),
			until: row.disabled_until,
		});
		let now = leptoskit_db::now();

		Ok(AccountOverview {
			id: row.id,
			created_at: row.created_at,
			disabled,
			locked_until: row.locked_until.filter(|until| *until > now),
			operator: auth.is_operator(account).await?,
			emails: auth.emails(account).await?,
			mfa: auth.mfa_status(account).await?,
			passkeys: auth.passkeys(account).await?,
			identities: auth.identities(account).await?,
			wallets: auth.wallets(account).await?,
			devices: auth.devices_of(account, None).await?,
			activity: auth.activity(account, None).await?,
		})
	}

	/// What happened to `account`, newest first, a page at a time, as
	/// [`Auth::activity`] lists it.
	///
	/// # Errors
	///
	/// As [`Auth::activity`].
	pub async fn activity(
		&self,
		account: Id<Account>,
		before: Option<Id<Event>>,
	) -> Result<Vec<Activity>> {
		self.auth.activity(account, before).await
	}

	/// Disables `account`, saying why: it can't sign in, and its sessions
	/// end now. Its owner is told it's disabled, but not why. With `until`,
	/// it may sign in again by itself from then.
	///
	/// # Errors
	///
	/// [`AuthError::OperatorRefused`] without a reason, with an `until`
	/// that has passed, or for an operator's account;
	/// [`AuthError::StepUpRequired`] or [`AuthError::Reauthenticate`] until
	/// the operator proves who they are again; [`AuthError::NotFound`] when
	/// there's no such account; when the database fails.
	pub async fn disable(
		&self,
		account: Id<Account>,
		reason: &str,
		until: Option<Timestamp>,
		request: &RequestInfo,
	) -> Result<()> {
		let reason: String = reason.trim().chars().take(REASON_LENGTH).collect();

		if reason.is_empty() {
			return Err(AuthError::OperatorRefused(
				"say why, so other operators know",
			));
		}

		if until.is_some_and(|until| until <= leptoskit_db::now()) {
			return Err(AuthError::OperatorRefused(
				"a disabled account's end has to be in the future",
			));
		}

		let request = self.may_change(account, request).await?;
		self.auth
			.disable_for(account, &reason, until, &request)
			.await
	}

	/// Lets a disabled `account` sign in again now.
	///
	/// # Errors
	///
	/// As [`Operator::disable`].
	pub async fn enable(&self, account: Id<Account>, request: &RequestInfo) -> Result<()> {
		let request = self.may_change(account, request).await?;
		let db = &self.auth.inner.db;
		let tx = db.begin().await?;
		let result = async {
			let enabled = Account::update()
				.filter(|row| row.id.eq(account) & row.disabled_at.is_not_null())
				.set(|row| row.disabled_at, None)
				.set(|row| row.disabled_reason, None)
				.set(|row| row.disabled_until, None)
				.run(&tx)
				.await?;

			if enabled > 0 {
				record(&tx, Some(account), EventKind::Enabled, &request).await?;
			}

			Ok(())
		}
		.await;
		finish(tx, result).await
	}

	/// Lets `account`, locked by too many failed attempts, sign in again
	/// now.
	///
	/// # Errors
	///
	/// As [`Operator::disable`].
	pub async fn unlock(&self, account: Id<Account>, request: &RequestInfo) -> Result<()> {
		let request = self.may_change(account, request).await?;
		self.auth.unlock(account, &request).await
	}

	/// Resets `account`'s two-step verification, for its owner locked out
	/// of it, as [`Auth::reset_mfa`] does. Check who's asking another way
	/// first.
	///
	/// # Errors
	///
	/// As [`Operator::disable`].
	pub async fn reset_two_step(&self, account: Id<Account>, request: &RequestInfo) -> Result<()> {
		let request = self.may_change(account, request).await?;
		self.auth.reset_mfa(account, &request).await
	}

	/// Deletes `account` for good, as [`Auth::delete_account`] does: the
	/// app's [`OnDeleteAccount`](crate::OnDeleteAccount) still decides
	/// what goes with it, and may refuse.
	///
	/// # Errors
	///
	/// As [`Operator::disable`], and [`Auth::delete_account`].
	pub async fn delete(&self, account: Id<Account>, request: &RequestInfo) -> Result<()> {
		let request = self.may_change(account, request).await?;
		self.auth.delete_account(account, &request).await
	}

	/// A link that signs the operator in as `account`, to see what its owner
	/// sees: it works once, within a minute, in a browser already signed in
	/// here as the operator. The session it starts ends that browser's own
	/// one, lasts [`IMPERSONATION_LIFETIME`], names the operator on every
	/// event it causes, and can't change how the account signs in, its
	/// addresses, or delete it. Signing out ends it.
	///
	/// # Errors
	///
	/// As [`Operator::disable`].
	pub async fn impersonate(
		&self,
		account: Id<Account>,
		request: &RequestInfo,
	) -> Result<ImpersonationLink> {
		self.may_change(account, request).await?;
		let token = SessionToken::generate()?;
		let expires_at = leptoskit_db::now() + LINK_LIFETIME;
		NewChallenge {
			purpose: Purpose::Impersonation,
			subject: format!("{account}:{}", self.me.account),
			secret_hash: token.hash(),
			state: None,
			attempts: 0,
			expires_at,
			used_at: None,
		}
		.insert(&self.auth.inner.db)
		.await?;

		let path = format!("/auth/impersonate?token={}", token.expose());
		let url = match &self.auth.inner.origin {
			Some(origin) => format!("{}{path}", origin.trim_end_matches('/')),
			None => path,
		};
		Ok(ImpersonationLink { url, expires_at })
	}

	/// Checks the operator may change `account` now, and returns `request`
	/// with them as its actor.
	async fn may_change(&self, account: Id<Account>, request: &RequestInfo) -> Result<RequestInfo> {
		self.fresh().await?;

		if Account::find(&self.auth.inner.db, account).await?.is_none() {
			return Err(AuthError::NotFound);
		}

		if account == self.me.account || self.auth.is_operator(account).await? {
			return Err(AuthError::OperatorRefused(
				"operators can't change an operator's account, their own included",
			));
		}

		Ok(RequestInfo {
			actor: Some(self.me.account),
			..request.clone()
		})
	}

	/// Whether the operator proved who they are recently enough to change
	/// someone's account: stepped up within [`OPERATOR_WINDOW`], or, with
	/// no second factor to step up with, signed in that recently.
	async fn fresh(&self) -> Result<()> {
		if self.me.authenticated_within(OPERATOR_WINDOW) {
			return Ok(());
		}

		match self.proof {
			Proof::Delegated => Err(AuthError::Reauthenticate),
			Proof::Session => {
				let factors = self
					.auth
					.factors(&self.auth.inner.db, self.me.account)
					.await?;

				if factors.is_empty() {
					Err(AuthError::Reauthenticate)
				} else {
					self.me.require_step_up(OPERATOR_WINDOW)
				}
			}
		}
	}
}

impl Auth {
	/// Disables `account` for `reason`, until `until`, and ends its
	/// sessions.
	async fn disable_for(
		&self,
		account: Id<Account>,
		reason: &str,
		until: Option<Timestamp>,
		request: &RequestInfo,
	) -> Result<()> {
		let tx = self.inner.db.begin().await?;
		let result = async {
			let disabled = Account::update()
				.filter(|row| row.id.eq(account))
				.set(|row| row.disabled_at, Some(leptoskit_db::now()))
				.set(|row| row.disabled_reason, Some(reason.to_owned()))
				.set(|row| row.disabled_until, until)
				.run(&tx)
				.await?;

			if disabled > 0 {
				// The app's own rows for the account go in the same
				// transaction, so what it holds dies with the disable.
				(self.inner.on_disable)(&tx, account).await?;
			}

			record(&tx, Some(account), EventKind::Disabled, request).await?;
			crate::sessions::end_all(&tx, account, request).await?;
			Ok(())
		}
		.await;
		finish(tx, result).await
	}
}

impl Auth {
	/// Follows an operator's link from [`Operator::impersonate`]: in the
	/// browser `me` signed in as the operator, ends that session and starts
	/// one as the account, for [`IMPERSONATION_LIFETIME`].
	///
	/// # Errors
	///
	/// [`AuthError::SignInExpired`] when the link is unknown, used, or more
	/// than a minute old; [`AuthError::NotAllowed`] when `me` isn't the
	/// operator who made it, or is no longer an operator;
	/// [`AuthError::OperatorRefused`] when the account has become an
	/// operator's; [`AuthError::NotFound`] when it's gone; when the database
	/// fails.
	pub async fn impersonate_with(
		&self,
		token: &SessionToken,
		me: &SignedIn,
		request: &RequestInfo,
	) -> Result<SignIn> {
		let db = &self.inner.db;
		let now = leptoskit_db::now();
		let challenge = Challenge::query()
			.filter(|row| {
				row.purpose.eq(Purpose::Impersonation)
					& row.secret_hash.eq(token.hash())
					& row.used_at.is_null()
					& row.expires_at.gt(now)
			})
			.first(db)
			.await?
			.ok_or(AuthError::SignInExpired)?;
		let (account, operator) = challenge
			.subject
			.split_once(':')
			.and_then(|(account, operator)| {
				Some((
					Id::<Account>::parse(account).ok()?,
					Id::<Account>::parse(operator).ok()?,
				))
			})
			.ok_or(AuthError::SignInExpired)?;

		if operator != me.account || !self.is_operator(operator).await? {
			return Err(AuthError::NotAllowed);
		}

		if self.is_operator(account).await? {
			return Err(AuthError::OperatorRefused(
				"operators can't change an operator's account, their own included",
			));
		}

		if Account::find(db, account).await?.is_none() {
			return Err(AuthError::NotFound);
		}

		let request = RequestInfo {
			actor: Some(operator),
			..request.clone()
		};
		let tx = db.begin().await?;
		let result = async {
			let claimed = Challenge::update()
				.filter(|row| row.id.eq(challenge.id) & row.used_at.is_null())
				.set(|row| row.used_at, Some(now))
				.run(&tx)
				.await?;

			if claimed == 0 {
				return Err(AuthError::SignInExpired);
			}

			Session::update()
				.filter(|row| row.id.eq(me.session) & row.revoked_at.is_null())
				.set(|row| row.revoked_at, Some(now))
				.run(&tx)
				.await?;

			// Never a fresh sign-in, and never a second factor just used,
			// so nothing that asks for one lets it through.
			let mut sign_in = self
				.open_session(
					&tx,
					account,
					Aal::Two,
					Timestamp::UNIX_EPOCH,
					None,
					&request,
				)
				.await?;
			let ends = now + TimeDelta::from_std(IMPERSONATION_LIFETIME).unwrap_or_default();
			Session::update()
				.filter(|row| row.id.eq(sign_in.session.id))
				.set(|row| row.expires_at, ends)
				.set(|row| row.idle_expires_at, ends)
				.run(&tx)
				.await?;
			sign_in.session = Session::get(&tx, sign_in.session.id).await?;
			sign_in.device_key = None;
			record(&tx, Some(account), EventKind::Impersonated, &request).await?;
			Ok(sign_in)
		}
		.await;
		finish(tx, result).await
	}
}
