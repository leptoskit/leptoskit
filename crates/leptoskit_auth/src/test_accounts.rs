//! Synthetic test accounts for user acceptance testing, staging, preview, and
//! bounded production canary verification.
//!
//! Every test account is recorded in `auth.test_accounts` with a `run_id`,
//! `created_by`, optional `reason`, and mandatory `expires_at`. All test
//! operations verify membership in `auth.test_accounts` before signing in,
//! reading the captured synthetic inbox, invoking RPCs/fixtures, or deleting an
//! account—ensuring a test agent can never touch a real customer account.

use std::collections::HashMap;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use chrono::TimeDelta;
use leptoskit_db::Email;
use leptoskit_db::Id;
use leptoskit_db::Timestamp;
use leptoskit_db::Tx;

use crate::Aal;
use crate::Account;
use crate::Auth;
use crate::AuthError;
use crate::Challenge;
use crate::CleanupRunResult;
use crate::CreateTestAccountRequest;
use crate::CreatedTestAccount;
use crate::EmailAddress;
use crate::EventKind;
use crate::Mail;
use crate::MailFuture;
use crate::Mailer;
use crate::NewAccount;
use crate::NewChallenge;
use crate::NewEmailAddress;
use crate::NewPassword;
use crate::NewTestAccount;
use crate::PlatformTestPolicy;
use crate::Profile;
use crate::Purpose;
use crate::RequestInfo;
use crate::Result;
use crate::Session;
use crate::SessionToken;
use crate::SignIn;
use crate::SignInTestAccountRequest;
use crate::SignedIn;
use crate::TestAccount;
use crate::TestAccountInfo;
use crate::TestAuthCapabilities;
use crate::TestEnvironmentKind;
use crate::TestInboxMessage;
use crate::TestSignInMode;
use crate::TestSignInResult;
use crate::Transport;
use crate::auth::finish;
use crate::events::record_with;

/// Environment variable naming this deployment's authoritative environment
/// classification (`"production"`, `"staging"`, `"preview"`, `"development"`).
pub const ENVIRONMENT_KIND_ENV: &str = "LEPTOSKIT_ENVIRONMENT_KIND";

/// Environment variable naming this deployment's environment slug (for example
/// `"staging"`, `"uat"`, or `"production"`).
pub const ENVIRONMENT_NAME_ENV: &str = "LEPTOSKIT_ENVIRONMENT";

/// Maximum lifetime of a synthetic test session (1 hour, further capped by the
/// test account's own `expires_at`).
pub const TEST_SESSION_LIFETIME: Duration = Duration::from_hours(1);

/// How long a one-time test sign-in link stays valid: 1 minute.
const TEST_LINK_LIFETIME: TimeDelta = TimeDelta::minutes(1);

/// Domain separation label for sealed `Purpose::TestSignIn` challenge payloads.
const TEST_SIGN_IN_LINK: &[u8] = b"auth: synthetic test account sign-in link";

/// Maximum distinct synthetic email addresses retained in [`TestMailbox`].
const TEST_MAILBOX_MAX_ADDRESSES: usize = 500;

/// Maximum captured messages retained per synthetic email address.
const TEST_MAILBOX_MAX_PER_ADDRESS: usize = 5;

/// How long captured synthetic emails remain readable in memory.
const TEST_MAILBOX_TTL: TimeDelta = TimeDelta::minutes(10);

/// Maximum character length of stored subject/body in [`TestMailbox`].
const TEST_MAILBOX_MAX_TEXT_LEN: usize = 4_096;

/// Hard upper bound on active synthetic accounts in a production environment.
pub const PRODUCTION_MAX_ACTIVE_USERS_CAP: u32 = 50;

/// Hard upper bound on synthetic account TTL in production (24 hours).
pub const PRODUCTION_MAX_TTL_MINUTES_CAP: u32 = 24 * 60;

/// Hard upper bound on active synthetic accounts in a non-production environment.
pub const NON_PROD_MAX_ACTIVE_USERS_CAP: u32 = 1_000;

/// Hard upper bound on synthetic account TTL in non-production (7 days).
pub const NON_PROD_MAX_TTL_MINUTES_CAP: u32 = 7 * 24 * 60;

/// App-side configuration for synthetic test accounts (`[cloud.test_mcp]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestAccountOptions {
	/// Allowed email domains in non-production environments (default `["test.invalid"]`).
	pub allowed_domains: Vec<String>,
	/// Maximum active synthetic accounts in non-production (default `200`).
	pub max_active_users: u32,
	/// Maximum TTL in minutes in non-production (default `4320` = 72h).
	pub max_ttl_minutes: u32,
	/// Explicit opt-in and hard bounds for protected/production environments.
	pub production: ProductionTestOptions,
}

impl Default for TestAccountOptions {
	fn default() -> Self {
		Self {
			allowed_domains: vec!["test.invalid".to_owned()],
			max_active_users: 200,
			max_ttl_minutes: 72 * 60,
			production: ProductionTestOptions::default(),
		}
	}
}

/// App-side opt-in and hard bounds for synthetic canary accounts in
/// `production`-kind / protected environments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProductionTestOptions {
	/// Must be explicitly `true` for the app to accept Cloud-signed synthetic
	/// canary operations in a `production`-kind environment (default `false`).
	pub allow_canary: bool,
	/// Allowed email domains in production (default `["canary.invalid", "test.invalid"]`).
	pub allowed_domains: Vec<String>,
	/// Non-operator roles allowed on synthetic accounts in production (default empty).
	/// Roles in `AuthBuilder::operator_roles` are always refused regardless.
	pub allowed_roles: Vec<String>,
	/// Maximum active synthetic accounts in production (default `10`, cap `50`).
	pub max_active_users: u32,
	/// Maximum TTL in minutes in production (default `60`, cap `1440`).
	pub max_ttl_minutes: u32,
}

impl Default for ProductionTestOptions {
	fn default() -> Self {
		Self {
			allow_canary: false,
			allowed_domains: vec!["canary.invalid".to_owned(), "test.invalid".to_owned()],
			allowed_roles: Vec::new(),
			max_active_users: 10,
			max_ttl_minutes: 60,
		}
	}
}

impl TestAccountOptions {
	/// Builds [`TestAccountOptions`] from `[cloud.test_mcp]` in `leptoskit.toml`.
	#[must_use]
	pub fn from_cloud_config(cfg: &leptoskit_config::cloud::CloudTestMcp) -> Self {
		Self {
			allowed_domains: cfg.allowed_domains.clone(),
			max_active_users: cfg.max_active_users,
			max_ttl_minutes: cfg.max_ttl_minutes,
			production: ProductionTestOptions {
				allow_canary: cfg.production.allow_canary,
				allowed_domains: cfg.production.allowed_domains.clone(),
				allowed_roles: cfg.production.allowed_roles.clone(),
				max_active_users: cfg.production.max_active_users,
				max_ttl_minutes: cfg.production.max_ttl_minutes,
			},
		}
	}
}

/// Optional app hook assigning non-operator roles to newly created synthetic
/// test accounts inside the creation transaction.
///
/// `leptoskit_auth` refuses any role in [`AuthBuilder::operator_roles`] (and in
/// production, any role outside [`ProductionTestOptions::allowed_roles`]) before
/// calling this hook.
pub trait TestRoles: Send + Sync {
	/// Assigns `roles` to `account` in the same transaction that created it.
	fn assign_test_roles<'a>(
		tx: &'a Tx,
		account: Id<Account>,
		roles: &'a [String],
	) -> impl Future<Output = Result<()>> + Send + 'a;
}

pub(crate) type TestRolesHook = for<'a> fn(
	&'a Tx,
	Id<Account>,
	&'a [String],
)
	-> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

/// Bounded in-memory mailbox capturing emails sent to active synthetic
/// `*.invalid` test accounts so real SMTP/webhooks are never contacted and UAT
/// agents can read OTP codes via `test_inbox`.
#[derive(Clone, Default)]
pub(crate) struct TestMailbox {
	inner: Arc<Mutex<TestMailboxState>>,
}

#[derive(Default)]
struct TestMailboxState {
	order: VecDeque<String>,
	by_address: HashMap<String, VecDeque<TestInboxMessage>>,
}

impl std::fmt::Debug for TestMailbox {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let addresses = self
			.inner
			.lock()
			.map(|state| state.by_address.len())
			.unwrap_or_default();
		f.debug_struct("TestMailbox")
			.field("addresses", &addresses)
			.finish()
	}
}

impl TestMailbox {
	pub(crate) fn new() -> Self {
		Self::default()
	}

	pub(crate) fn push(&self, mail: &Mail) {
		let key = mail.to.trim().to_ascii_lowercase();
		let now = leptoskit_db::now();
		let Ok(mut state) = self.inner.lock() else {
			return;
		};
		prune_state(&mut state, now);

		if !state.by_address.contains_key(&key) {
			while state.by_address.len() >= TEST_MAILBOX_MAX_ADDRESSES {
				let Some(oldest) = state.order.pop_front() else {
					break;
				};
				state.by_address.remove(&oldest);
			}
			state.order.push_back(key.clone());
		}

		let queue = state.by_address.entry(key).or_default();
		while queue.len() >= TEST_MAILBOX_MAX_PER_ADDRESS {
			let _ = queue.pop_front();
		}
		queue.push_back(TestInboxMessage {
			to: mail.to.clone(),
			subject: truncate_chars(&mail.subject, 256),
			text: truncate_chars(&mail.text, TEST_MAILBOX_MAX_TEXT_LEN),
			sent_at: now,
		});
	}

	pub(crate) fn read(&self, address: &str) -> Vec<TestInboxMessage> {
		let key = address.trim().to_ascii_lowercase();
		let now = leptoskit_db::now();
		let Ok(mut state) = self.inner.lock() else {
			return Vec::new();
		};
		prune_state(&mut state, now);
		state
			.by_address
			.get(&key)
			.map(|queue| queue.iter().cloned().collect())
			.unwrap_or_default()
	}

	pub(crate) fn remove(&self, address: &str) {
		let key = address.trim().to_ascii_lowercase();
		if let Ok(mut state) = self.inner.lock() {
			state.by_address.remove(&key);
			state.order.retain(|existing| existing != &key);
		}
	}
}

fn prune_state(state: &mut TestMailboxState, now: Timestamp) {
	let cutoff = now - TEST_MAILBOX_TTL;
	state.by_address.retain(|_, messages| {
		while messages
			.front()
			.is_some_and(|message| message.sent_at < cutoff)
		{
			let _ = messages.pop_front();
		}
		!messages.is_empty()
	});
	let remaining = &state.by_address;
	state
		.order
		.retain(|address| remaining.contains_key(address));
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
	text.chars().take(max_chars).collect()
}

/// Wraps the app's configured [`Mailer`] so emails addressed to active
/// synthetic `*.invalid` accounts in `auth.test_accounts` are captured in
/// [`TestMailbox`] and never sent to external email providers.
pub(crate) struct TestInterceptMailer {
	inner: Arc<dyn Mailer>,
	db: leptoskit_db::Db,
	mailbox: TestMailbox,
}

impl TestInterceptMailer {
	pub(crate) fn new(inner: Arc<dyn Mailer>, db: leptoskit_db::Db, mailbox: TestMailbox) -> Self {
		Self { inner, db, mailbox }
	}
}

impl Mailer for TestInterceptMailer {
	fn send(&self, mail: Mail) -> MailFuture<'_> {
		Box::pin(async move {
			if is_invalid_tld_email(&mail.to)
				&& let Ok(address) = Email::parse(&mail.to)
				&& is_active_test_email(&self.db, &address).await
			{
				self.mailbox.push(&mail);
				return Ok(());
			}
			self.inner.send(mail).await
		})
	}
}

fn is_invalid_tld_email(address: &str) -> bool {
	let Some((_, domain)) = address.trim().rsplit_once('@') else {
		return false;
	};
	let domain = domain.to_ascii_lowercase();
	domain == "invalid" || domain.ends_with(".invalid")
}

async fn is_active_test_email(db: &leptoskit_db::Db, address: &Email) -> bool {
	let Ok(Some(email)) = EmailAddress::query()
		.filter(|row| row.address.eq(address.clone()))
		.first(db)
		.await
	else {
		return false;
	};
	let now = leptoskit_db::now();
	TestAccount::query()
		.filter(|row| row.account_id.eq(email.account_id) & row.expires_at.gt(now))
		.first(db)
		.await
		.ok()
		.flatten()
		.is_some()
}

/// Sealed payload stored inside a `Purpose::TestSignIn` challenge.
#[derive(serde::Serialize, serde::Deserialize)]
struct SealedTestSignIn {
	actor_name: String,
	reason: Option<String>,
}

/// Effective policy bounds after intersecting app config and optional Cloud
/// token bounds.
#[derive(Clone, Debug)]
pub(crate) struct EffectiveTestBounds {
	pub allowed_domains: Vec<String>,
	pub max_active_users: u32,
	pub max_ttl_minutes: u32,
	pub requires_reason: bool,
	pub allowed_roles: Option<Vec<String>>,
}

impl Auth {
	/// The authoritative environment kind for this running process.
	///
	/// Uses the explicit builder override if set, otherwise reads
	/// `LEPTOSKIT_ENVIRONMENT_KIND` and fails closed to
	/// [`TestEnvironmentKind::Production`] in release builds.
	#[must_use]
	pub fn effective_environment_kind(&self) -> TestEnvironmentKind {
		self.inner
			.environment_kind_override
			.unwrap_or_else(TestEnvironmentKind::from_env)
	}

	/// The environment slug for this running process (e.g., `"staging"`,
	/// `"uat"`, `"production"`), when known.
	#[must_use]
	pub fn effective_environment_name(&self) -> Option<String> {
		if let Some(name) = &self.inner.environment_name_override {
			return Some(name.clone());
		}
		std::env::var(ENVIRONMENT_NAME_ENV)
			.ok()
			.map(|value| value.trim().to_owned())
			.filter(|value| !value.is_empty())
	}

	/// Whether `account` is currently an active (non-expired) synthetic test
	/// account in `auth.test_accounts`.
	///
	/// # Errors
	///
	/// When the database query fails.
	pub async fn active_test_account(&self, account: Id<Account>) -> Result<Option<TestAccount>> {
		let now = leptoskit_db::now();
		Ok(TestAccount::query()
			.filter(|row| row.account_id.eq(account) & row.expires_at.gt(now))
			.first(&self.inner.db)
			.await?)
	}

	/// App-side synthetic test account options configured via
	/// `[cloud.test_mcp]` or [`AuthBuilder::test_accounts`].
	#[must_use]
	pub fn test_account_options(&self) -> &TestAccountOptions {
		&self.inner.test_accounts
	}

	/// Opens a system-privileged database handle tagged with `reason`, for use
	/// by `leptoskit_mcp::TestHarness` historical seeders.
	#[must_use]
	pub fn test_system_db(&self, reason: &'static str) -> leptoskit_db::Db {
		self.inner.db.system(reason)
	}

	/// Asserts that `account` is an active (non-expired) synthetic test account
	/// and not an operator, returning its `auth.test_accounts` record.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] if the account does not exist, or
	/// [`AuthError::TestRefused`] if the account is a real user, expired, or an
	/// operator.
	pub async fn require_synthetic_account(&self, account: Id<Account>) -> Result<TestAccount> {
		let row = self.require_active_test_account(account).await?;
		if self.is_operator(account).await? {
			return Err(AuthError::TestRefused(
				"test operations cannot act on an operator account".into(),
			));
		}
		Ok(row)
	}

	/// Opens a row-level-security-enforced [`Db`](leptoskit_db::Db) scoped to a
	/// verified active synthetic test account, returning both the scoped `Db`
	/// and the corresponding [`SignedIn`] identity. Refuses real accounts.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] or [`AuthError::TestRefused`], or database errors.
	pub async fn db_as_test_account(
		&self,
		account: Id<Account>,
	) -> Result<(leptoskit_db::Db, SignedIn)> {
		let _ = self.require_synthetic_account(account).await?;
		let signed_in = SignedIn {
			account,
			session: Id::parse("00000000-0000-0000-0000-000000000000")
				.expect("nil UUID is always valid"),
			aal: Aal::One,
			authenticated_at: leptoskit_db::now(),
			mfa_at: None,
		};
		let context = self
			.request_context(Some(signed_in.clone()))
			.await?
			.with(leptoskit_db::Actor::of(account));
		Ok((self.inner.db.with_context(context), signed_in))
	}

	/// Verifies a platform-signed `TestRead` token for read-only capability and
	/// manifest discovery probes without requiring `allow_canary = true`, so
	/// Cloud can inspect whether a production app has opted in.
	///
	/// # Errors
	///
	/// [`AuthError::PlatformToken`] on invalid, replayed, or env-kind-mismatched
	/// tokens.
	#[cfg(feature = "platform")]
	pub async fn verify_test_probe_token(&self, token: &str) -> Result<crate::PlatformActor> {
		let actor = self
			.verify_platform_token(token, crate::PlatformOperation::TestRead)
			.await?;
		let local_kind = self.effective_environment_kind();
		if local_kind.is_production()
			&& actor
				.env_kind
				.is_some_and(|claimed| !claimed.is_production())
		{
			return Err(AuthError::PlatformToken(
				"the platform token's environment kind does not match this protected deployment",
			));
		}
		Ok(actor)
	}

	/// Verifies a platform-signed token for a synthetic test operation and
	/// enforces container-side environment-kind consistency and production
	/// opt-in.
	///
	/// # Errors
	///
	/// [`AuthError::PlatformToken`] on invalid/replayed/mismatched tokens, or
	/// [`AuthError::TestRefused`] when production canary opt-in or reason is missing.
	#[cfg(feature = "platform")]
	pub async fn verify_test_platform_token(
		&self,
		token: &str,
		expected_op: crate::PlatformOperation,
	) -> Result<crate::PlatformActor> {
		let actor = self.verify_platform_token(token, expected_op).await?;
		let local_kind = self.effective_environment_kind();

		// Container-side environment kind is authoritative: never allow a
		// non-production token to run against a protected/production container.
		if local_kind.is_production()
			&& actor
				.env_kind
				.is_some_and(|claimed| !claimed.is_production())
		{
			return Err(AuthError::PlatformToken(
				"the platform token's environment kind does not match this protected deployment",
			));
		}

		if local_kind.is_production() && !self.inner.test_accounts.production.allow_canary {
			return Err(AuthError::TestRefused(
				"production synthetic canary testing is disabled in this app; opt in with \
				 `[cloud.test_mcp.production] allow_canary = true`"
					.into(),
			));
		}

		if local_kind.is_production()
			&& expected_op != crate::PlatformOperation::TestRead
			&& actor
				.reason
				.as_deref()
				.is_none_or(|reason| reason.trim().is_empty())
		{
			return Err(AuthError::TestRefused(
				"a non-empty reason is required for synthetic test mutations on a protected \
				 environment"
					.into(),
			));
		}

		Ok(actor)
	}

	/// Computes effective test bounds for the current environment kind,
	/// intersecting the app's own policy with Cloud's optional token policy.
	pub(crate) fn effective_test_bounds(
		&self,
		cloud_policy: Option<&PlatformTestPolicy>,
	) -> Result<EffectiveTestBounds> {
		let kind = self.effective_environment_kind();
		let opts = &self.inner.test_accounts;

		if kind.is_production() {
			if !opts.production.allow_canary {
				return Err(AuthError::TestRefused(
					"production synthetic canary testing is disabled in this app; opt in with \
					 `[cloud.test_mcp.production] allow_canary = true`"
						.into(),
				));
			}

			let allowed_domains = intersect_domains(
				&opts.production.allowed_domains,
				cloud_policy.map(|policy| policy.allowed_domains.as_slice()),
			)?;
			let max_active_users = opts
				.production
				.max_active_users
				.min(
					cloud_policy
						.and_then(|policy| policy.max_active_users)
						.unwrap_or(PRODUCTION_MAX_ACTIVE_USERS_CAP),
				)
				.clamp(1, PRODUCTION_MAX_ACTIVE_USERS_CAP);
			let max_ttl_minutes = opts
				.production
				.max_ttl_minutes
				.min(
					cloud_policy
						.and_then(|policy| policy.max_ttl_minutes)
						.unwrap_or(PRODUCTION_MAX_TTL_MINUTES_CAP),
				)
				.clamp(1, PRODUCTION_MAX_TTL_MINUTES_CAP);

			Ok(EffectiveTestBounds {
				allowed_domains,
				max_active_users,
				max_ttl_minutes,
				requires_reason: true,
				allowed_roles: Some(opts.production.allowed_roles.clone()),
			})
		} else {
			let allowed_domains = intersect_domains(
				&opts.allowed_domains,
				cloud_policy.map(|policy| policy.allowed_domains.as_slice()),
			)?;
			let max_active_users = opts
				.max_active_users
				.min(
					cloud_policy
						.and_then(|policy| policy.max_active_users)
						.unwrap_or(NON_PROD_MAX_ACTIVE_USERS_CAP),
				)
				.clamp(1, NON_PROD_MAX_ACTIVE_USERS_CAP);
			let max_ttl_minutes = opts
				.max_ttl_minutes
				.min(
					cloud_policy
						.and_then(|policy| policy.max_ttl_minutes)
						.unwrap_or(NON_PROD_MAX_TTL_MINUTES_CAP),
				)
				.clamp(1, NON_PROD_MAX_TTL_MINUTES_CAP);

			Ok(EffectiveTestBounds {
				allowed_domains,
				max_active_users,
				max_ttl_minutes,
				requires_reason: false,
				allowed_roles: None,
			})
		}
	}

	/// Auth capabilities and synthetic test-account limits for this deployment.
	///
	/// # Errors
	///
	/// When the database query fails.
	pub async fn test_capabilities(&self) -> Result<TestAuthCapabilities> {
		let kind = self.effective_environment_kind();
		let opts = &self.inner.test_accounts;
		let now = leptoskit_db::now();
		let active_test_users = TestAccount::query()
			.filter(|row| row.expires_at.gt(now))
			.count(&self.inner.db)
			.await?;
		let methods = [
			("email", self.allows_method("email")),
			("password", self.password_settings().enabled),
			("passkey", self.allows_method("passkey")),
			("wallet", self.wallet_settings().sign_in),
		]
		.into_iter()
		.filter(|(_, on)| *on)
		.map(|(method, _)| method.to_owned())
		.collect();

		let (enabled, allowed_domains, max_active_users, max_ttl_minutes) = if kind.is_production()
		{
			(
				opts.production.allow_canary,
				opts.production.allowed_domains.clone(),
				opts.production
					.max_active_users
					.clamp(1, PRODUCTION_MAX_ACTIVE_USERS_CAP),
				opts.production
					.max_ttl_minutes
					.clamp(1, PRODUCTION_MAX_TTL_MINUTES_CAP),
			)
		} else {
			(
				true,
				opts.allowed_domains.clone(),
				opts.max_active_users
					.clamp(1, NON_PROD_MAX_ACTIVE_USERS_CAP),
				opts.max_ttl_minutes.clamp(1, NON_PROD_MAX_TTL_MINUTES_CAP),
			)
		};

		Ok(TestAuthCapabilities {
			enabled,
			environment_kind: kind,
			environment_name: self.effective_environment_name(),
			methods,
			passwords_enabled: self.password_settings().enabled,
			roles_hook: self.has_roles(),
			test_roles_hook: self.inner.test_roles.is_some(),
			organizations_enabled: cfg!(feature = "organizations")
				&& self.inner.organizations.is_some(),
			production_canary_allowed: opts.production.allow_canary,
			allowed_domains,
			allowed_production_roles: opts.production.allowed_roles.clone(),
			max_active_users,
			max_ttl_minutes,
			active_test_users,
		})
	}

	/// Lists active synthetic test accounts, optionally filtered by `run_id`.
	/// Real customer accounts are never returned.
	///
	/// # Errors
	///
	/// When the database query fails.
	pub async fn list_test_accounts(&self, run_id: Option<&str>) -> Result<Vec<TestAccountInfo>> {
		let db = &self.inner.db;
		let now = leptoskit_db::now();
		let mut query = TestAccount::query().filter(|row| row.expires_at.gt(now));
		if let Some(run_id) = run_id.map(str::trim).filter(|value| !value.is_empty()) {
			query = query.filter(|row| row.run_id.eq(run_id));
		}
		let rows = query
			.order_by(|row| row.created_at.desc())
			.limit(200)
			.all(db)
			.await?;
		let ids: Vec<Id<Account>> = rows.iter().map(|row| row.account_id).collect();
		let emails = if ids.is_empty() {
			Vec::new()
		} else {
			EmailAddress::query()
				.filter(|row| row.account_id.in_list(ids) & row.is_primary.eq(true))
				.all(db)
				.await?
		};

		let mut out = Vec::with_capacity(rows.len());
		for row in rows {
			let email = emails
				.iter()
				.find(|e| e.account_id == row.account_id)
				.map(|e| e.address.to_string())
				.unwrap_or_default();
			let roles = if self.has_roles() {
				self.roles(row.account_id).await.unwrap_or_default()
			} else {
				Vec::new()
			};
			out.push(TestAccountInfo {
				account_id: row.account_id,
				email,
				name: None,
				run_id: row.run_id,
				tag: row.tag,
				created_by: row.created_by,
				reason: row.reason,
				expires_at: row.expires_at,
				created_at: row.created_at,
				roles,
			});
		}
		Ok(out)
	}

	/// Creates a synthetic test account, runs `OnSignUp` and optional
	/// `TestRoles` inside the same transaction, enforces domain/role/cap/TTL
	/// bounds, and optionally mints a sign-in link and/or bearer session token.
	///
	/// # Errors
	///
	/// [`AuthError::TestRefused`], [`AuthError::TestAccountConflict`],
	/// [`AuthError::InvalidEmail`], [`AuthError::EmailInUse`],
	/// [`AuthError::WeakPassword`], or [`AuthError::SignUp`].
	#[expect(
		clippy::too_many_lines,
		reason = "validates bounds, email/roles, password, and commits synthetic account creation atomically"
	)]
	pub async fn create_test_account(
		&self,
		req: CreateTestAccountRequest,
		actor_name: &str,
		cloud_policy: Option<&PlatformTestPolicy>,
		request: &RequestInfo,
	) -> Result<CreatedTestAccount> {
		let bounds = self.effective_test_bounds(cloud_policy)?;
		let reason = req
			.reason
			.as_deref()
			.map(str::trim)
			.filter(|value| !value.is_empty())
			.map(|value| truncate_chars(value, 200));
		if bounds.requires_reason && reason.is_none() {
			return Err(AuthError::TestRefused(
				"a non-empty reason is required when creating synthetic users on a protected \
				 environment"
					.into(),
			));
		}

		let run_id = match req
			.run_id
			.as_deref()
			.map(str::trim)
			.filter(|s| !s.is_empty())
		{
			Some(id) => {
				validate_run_id(id)?;
				id.to_owned()
			}
			None => format!("run-{}", random_hex(6)?),
		};
		let tag = req
			.tag
			.as_deref()
			.map(str::trim)
			.filter(|value| !value.is_empty())
			.map(|value| truncate_chars(value, 100));
		let name = req
			.name
			.as_deref()
			.map(str::trim)
			.filter(|value| !value.is_empty())
			.map(|value| truncate_chars(value, 100));

		let ttl_minutes = req
			.ttl_minutes
			.unwrap_or_else(|| bounds.max_ttl_minutes.min(60))
			.clamp(1, bounds.max_ttl_minutes);
		let now = leptoskit_db::now();
		let expires_at = now + TimeDelta::minutes(i64::from(ttl_minutes));

		let address = if let Some(raw) = req
			.email
			.as_deref()
			.map(str::trim)
			.filter(|s| !s.is_empty())
		{
			Email::parse(raw).map_err(|_| AuthError::InvalidEmail)?
		} else {
			let domain = bounds.allowed_domains.first().ok_or_else(|| {
				AuthError::TestRefused("no allowed synthetic email domains".into())
			})?;
			let prefix = tag
				.as_deref()
				.map(sanitize_local_prefix)
				.filter(|s| !s.is_empty())
				.unwrap_or_else(|| "uat".to_owned());
			let raw = format!("{prefix}-{}@{domain}", random_hex(6)?);
			Email::parse(&raw).map_err(|_| AuthError::InvalidEmail)?
		};

		let email_domain = address
			.as_str()
			.rsplit_once('@')
			.map(|(_, domain)| domain.to_ascii_lowercase())
			.ok_or(AuthError::InvalidEmail)?;
		if !bounds
			.allowed_domains
			.iter()
			.any(|allowed| allowed.eq_ignore_ascii_case(&email_domain))
		{
			return Err(AuthError::TestRefused(
				format!(
					"email domain `{email_domain}` is not permitted for synthetic users; allowed \
					 domains: {}",
					bounds.allowed_domains.join(", ")
				)
				.into(),
			));
		}

		// Validate requested roles before touching the database.
		let mut requested_roles: Vec<String> = req
			.roles
			.into_iter()
			.map(|role| role.trim().to_owned())
			.filter(|role| !role.is_empty())
			.collect();
		requested_roles.sort();
		requested_roles.dedup();

		if !requested_roles.is_empty() {
			for role in &requested_roles {
				if self
					.inner
					.operator_roles
					.iter()
					.any(|op| op.eq_ignore_ascii_case(role))
				{
					return Err(AuthError::TestRefused(
						format!(
							"role `{role}` is an operator role and cannot be assigned to a \
							 synthetic test account"
						)
						.into(),
					));
				}
				if let Some(allowed) = &bounds.allowed_roles
					&& !allowed.iter().any(|item| item.eq_ignore_ascii_case(role))
				{
					return Err(AuthError::TestRefused(
						format!(
							"role `{role}` is not in `[cloud.test_mcp.production].allowed_roles`"
						)
						.into(),
					));
				}
			}

			if self.inner.test_roles.is_none() {
				return Err(AuthError::TestRefused(
					"this app has no `AuthBuilder::on_test_roles` hook registered to assign test \
					 roles"
						.into(),
				));
			}
		}

		let password_hash = match req.password.as_deref() {
			Some(password) => Some(self.hash_for_test_account(password, &address).await?),
			None => None,
		};

		// Opportunistically clear already-expired synthetic accounts before checking the cap.
		let _ = self.sweep_expired_test_accounts(request).await;

		let db = &self.inner.db;
		let active = TestAccount::query()
			.filter(|row| row.expires_at.gt(now))
			.count(db)
			.await?;
		if active >= u64::from(bounds.max_active_users) {
			return Err(AuthError::TestRefused(
				format!(
					"active synthetic test user cap ({}) reached; call `test_cleanup_run` or \
					 `test_delete_user` first",
					bounds.max_active_users
				)
				.into(),
			));
		}

		// Refuse colliding with any existing account, distinguishing real vs synthetic clearly.
		if let Some(existing) = EmailAddress::query()
			.filter(|row| row.address.eq(address.clone()))
			.first(db)
			.await?
		{
			let is_test = TestAccount::query()
				.filter(|row| row.account_id.eq(existing.account_id))
				.first(db)
				.await?
				.is_some();
			if !is_test {
				return Err(AuthError::TestAccountConflict(
					"a real non-synthetic account already owns that email address".into(),
				));
			}
			return Err(AuthError::EmailInUse);
		}

		let created_by = truncate_chars(actor_name.trim(), 200);
		let created_by = if created_by.is_empty() {
			"test-harness".to_owned()
		} else {
			created_by
		};
		let audit_request = RequestInfo {
			actor: None,
			actor_name: Some(created_by.clone()),
			..request.clone()
		};

		let mut profile = Profile::from_email(address.clone());
		profile.name.clone_from(&name);

		let detail = match &reason {
			Some(reason) => format!("run={run_id}; reason={reason}"),
			None => format!("run={run_id}"),
		};

		let tx = db.begin().await?;
		let created = async {
			let account = NewAccount {
				disabled_at: None,
				disabled_reason: None,
				disabled_until: None,
				locked_until: None,
				default_factor: None,
			}
			.insert(&tx)
			.await?;

			NewEmailAddress {
				account_id: account.id,
				address: address.clone(),
				verified_at: Some(now),
				is_primary: true,
			}
			.insert(&tx)
			.await?;

			let test_row = NewTestAccount {
				account_id: account.id,
				run_id: run_id.clone(),
				tag: tag.clone(),
				created_by: created_by.clone(),
				reason: reason.clone(),
				expires_at,
			}
			.insert(&tx)
			.await?;

			if let Some(hash) = password_hash {
				NewPassword {
					account_id: account.id,
					hash,
					changed_at: now,
				}
				.insert(&tx)
				.await?;
			}

			(self.inner.sign_up)(&tx, account.id, &profile).await?;

			if !requested_roles.is_empty()
				&& let Some(assign) = self.inner.test_roles
			{
				assign(&tx, account.id, &requested_roles).await?;
			}

			record_with(
				&tx,
				Some(account.id),
				EventKind::TestAccountCreated,
				Some(detail.as_str()),
				&audit_request,
			)
			.await?;

			Ok(TestAccountInfo {
				account_id: account.id,
				email: address.to_string(),
				name,
				run_id: test_row.run_id,
				tag: test_row.tag,
				created_by: test_row.created_by,
				reason: test_row.reason,
				expires_at: test_row.expires_at,
				created_at: test_row.created_at,
				roles: requested_roles,
			})
		}
		.await;
		let account_info = finish(tx, created).await?;

		let sign_in = if req.sign_in == TestSignInMode::None {
			None
		} else {
			Some(
				self.sign_in_test_account(
					account_info.account_id,
					SignInTestAccountRequest {
						mode: req.sign_in,
						reason: account_info.reason.clone(),
					},
					&account_info.created_by,
					request,
				)
				.await?,
			)
		};

		Ok(CreatedTestAccount {
			account: account_info,
			sign_in,
		})
	}

	/// Mints a one-time browser sign-in link and/or short-lived bearer session
	/// token for an active synthetic test account. Refuses real accounts.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] if the account does not exist, or
	/// [`AuthError::TestRefused`] if the account is a real user, expired, or an
	/// operator.
	pub async fn sign_in_test_account(
		&self,
		account: Id<Account>,
		req: SignInTestAccountRequest,
		actor_name: &str,
		request: &RequestInfo,
	) -> Result<TestSignInResult> {
		let test_row = self.require_active_test_account(account).await?;
		if self.is_operator(account).await? {
			return Err(AuthError::TestRefused(
				"test sign-in cannot act on an operator account".into(),
			));
		}

		let now = leptoskit_db::now();
		let actor = truncate_chars(actor_name.trim(), 200);
		let actor = if actor.is_empty() {
			"test-harness".to_owned()
		} else {
			actor
		};
		let reason = req
			.reason
			.as_deref()
			.map(str::trim)
			.filter(|value| !value.is_empty())
			.map(|value| truncate_chars(value, 200));

		if self.effective_environment_kind().is_production() && reason.is_none() {
			return Err(AuthError::TestRefused(
				"a non-empty reason is required to sign into a synthetic canary account in a \
				 protected environment"
					.into(),
			));
		}

		let audit_request = RequestInfo {
			actor: None,
			actor_name: Some(actor.clone()),
			..request.clone()
		};

		let mut result = TestSignInResult {
			account_id: account,
			sign_in_url: None,
			sign_in_url_expires_at: None,
			bearer_token: None,
			session_expires_at: None,
		};

		if matches!(req.mode, TestSignInMode::Link | TestSignInMode::Both) {
			let token = SessionToken::generate()?;
			let expires_at = (now + TEST_LINK_LIFETIME).min(test_row.expires_at);
			let subject = account.to_string();
			let sealed_payload = SealedTestSignIn {
				actor_name: actor.clone(),
				reason: reason.clone(),
			};
			let plaintext = serde_json::to_vec(&sealed_payload)
				.map_err(|error| AuthError::Config(error.to_string()))?;
			let sealed = self
				.inner
				.keys
				.seal(&[TEST_SIGN_IN_LINK, subject.as_bytes()], &plaintext)?;

			NewChallenge {
				purpose: Purpose::TestSignIn,
				subject,
				secret_hash: token.hash(),
				state: Some(sealed),
				attempts: 0,
				expires_at,
				used_at: None,
			}
			.insert(&self.inner.db)
			.await?;

			let path = format!("/auth/test-sign-in?token={}", token.expose());
			let url = match &self.inner.origin {
				Some(origin) => format!("{}{path}", origin.trim_end_matches('/')),
				None => path,
			};
			result.sign_in_url = Some(url);
			result.sign_in_url_expires_at = Some(expires_at);
		}

		if matches!(req.mode, TestSignInMode::Bearer | TestSignInMode::Both) {
			let session_end = (now
				+ TimeDelta::from_std(TEST_SESSION_LIFETIME).unwrap_or_default())
			.min(test_row.expires_at);
			let bearer_request = RequestInfo {
				transport: Transport::Bearer,
				device_name: Some(format!("Synthetic test ({})", test_row.run_id)),
				..audit_request.clone()
			};
			let tx = self.inner.db.begin().await?;
			let minted = async {
				let sign_in = self
					.open_bounded_session(&tx, account, Aal::One, now, session_end, &bearer_request)
					.await?;
				record_with(
					&tx,
					Some(account),
					EventKind::TestAccountSignedIn,
					reason.as_deref(),
					&audit_request,
				)
				.await?;
				Ok(sign_in)
			}
			.await;
			let sign_in = finish(tx, minted).await?;
			result.bearer_token = Some(sign_in.token.expose().to_owned());
			result.session_expires_at = Some(sign_in.session.expires_at);
		}

		Ok(result)
	}

	/// Redeems a one-time `Purpose::TestSignIn` browser link created by
	/// [`Auth::sign_in_test_account`].
	///
	/// # Errors
	///
	/// [`AuthError::SignInExpired`] when unknown, used, or expired;
	/// [`AuthError::TestRefused`] if the target account is no longer an active
	/// synthetic test account or became an operator.
	pub async fn redeem_test_sign_in(
		&self,
		token: &SessionToken,
		current: Option<&SignedIn>,
		request: &RequestInfo,
	) -> Result<SignIn> {
		let db = &self.inner.db;
		let now = leptoskit_db::now();
		let challenge = Challenge::query()
			.filter(|row| {
				row.purpose.eq(Purpose::TestSignIn)
					& row.secret_hash.eq(token.hash())
					& row.used_at.is_null()
					& row.expires_at.gt(now)
			})
			.first(db)
			.await?
			.ok_or(AuthError::SignInExpired)?;

		let account =
			Id::<Account>::parse(&challenge.subject).map_err(|_| AuthError::SignInExpired)?;
		let sealed = challenge.state.as_deref().ok_or(AuthError::SignInExpired)?;
		let plaintext = self
			.inner
			.keys
			.open(&[TEST_SIGN_IN_LINK, challenge.subject.as_bytes()], sealed)?;
		let link: SealedTestSignIn =
			serde_json::from_slice(&plaintext).map_err(|_| AuthError::SignInExpired)?;

		let test_row = self.require_active_test_account(account).await?;
		if self.is_operator(account).await? {
			return Err(AuthError::TestRefused(
				"test sign-in cannot act on an operator account".into(),
			));
		}

		let session_end = (now + TimeDelta::from_std(TEST_SESSION_LIFETIME).unwrap_or_default())
			.min(test_row.expires_at);
		let cookie_request = RequestInfo {
			transport: Transport::Cookie,
			actor: None,
			actor_name: Some(link.actor_name),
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

			if let Some(me) = current {
				Session::update()
					.filter(|row| row.id.eq(me.session) & row.revoked_at.is_null())
					.set(|row| row.revoked_at, Some(now))
					.run(&tx)
					.await?;
			}

			let mut sign_in = self
				.open_bounded_session(&tx, account, Aal::One, now, session_end, &cookie_request)
				.await?;
			sign_in.device_key = None;
			record_with(
				&tx,
				Some(account),
				EventKind::TestAccountSignedIn,
				link.reason.as_deref(),
				&cookie_request,
			)
			.await?;
			Ok(sign_in)
		}
		.await;
		finish(tx, result).await
	}

	/// Reads captured in-memory emails for an active synthetic `*.invalid`
	/// test account. Refuses real accounts.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] or [`AuthError::TestRefused`].
	pub async fn read_test_inbox(&self, account: Id<Account>) -> Result<Vec<TestInboxMessage>> {
		let _ = self.require_active_test_account(account).await?;
		let emails = EmailAddress::query()
			.filter(|row| row.account_id.eq(account))
			.all(&self.inner.db)
			.await?;
		let mut messages = Vec::new();
		for email in emails {
			messages.extend(self.inner.test_mailbox.read(email.address.as_str()));
		}
		messages.sort_by_key(|msg| msg.sent_at);
		Ok(messages)
	}

	/// Deletes one synthetic test account, running `OnDeleteAccount` and
	/// cascading domain rows. Refuses real accounts.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] or [`AuthError::TestRefused`].
	pub async fn delete_test_account(
		&self,
		account: Id<Account>,
		actor_name: &str,
		reason: Option<&str>,
		request: &RequestInfo,
	) -> Result<()> {
		let test_row = self.require_any_test_account(account).await?;
		if self.is_operator(account).await? {
			return Err(AuthError::TestRefused(
				"test cleanup cannot delete an operator account".into(),
			));
		}

		let emails = EmailAddress::query()
			.filter(|row| row.account_id.eq(account))
			.all(&self.inner.db)
			.await?;
		for email in &emails {
			self.inner.test_mailbox.remove(email.address.as_str());
		}

		let audit_request = RequestInfo {
			actor: None,
			actor_name: Some(truncate_chars(actor_name.trim(), 200)),
			..request.clone()
		};
		let detail = match reason.map(str::trim).filter(|s| !s.is_empty()) {
			Some(why) => format!("account={account}; run={}; reason={why}", test_row.run_id),
			None => format!("account={account}; run={}", test_row.run_id),
		};

		self.delete_account(account, &audit_request).await?;
		let _ = record_with(
			&self.inner.db,
			None,
			EventKind::TestAccountDeleted,
			Some(detail.as_str()),
			&audit_request,
		)
		.await;
		Ok(())
	}

	/// Deletes every synthetic test account tagged with `run_id`. Real accounts
	/// are never touched.
	///
	/// # Errors
	///
	/// [`AuthError::TestRefused`] if `run_id` is invalid, or database errors.
	pub async fn cleanup_test_run(
		&self,
		run_id: &str,
		actor_name: &str,
		reason: Option<&str>,
		request: &RequestInfo,
	) -> Result<CleanupRunResult> {
		let run_id = run_id.trim();
		validate_run_id(run_id)?;

		let rows = TestAccount::query()
			.filter(|row| row.run_id.eq(run_id))
			.all(&self.inner.db)
			.await?;
		let mut deleted_accounts = Vec::new();
		let mut failed_accounts = Vec::new();

		for row in rows {
			match self
				.delete_test_account(row.account_id, actor_name, reason, request)
				.await
			{
				Ok(()) => deleted_accounts.push(row.account_id),
				Err(error) => failed_accounts.push(format!("{}: {error}", row.account_id)),
			}
		}

		Ok(CleanupRunResult {
			run_id: run_id.to_owned(),
			deleted_accounts,
			failed_accounts,
		})
	}

	/// Sweeps expired synthetic test accounts (best-effort bounded batch of 50).
	pub async fn sweep_expired_test_accounts(&self, request: &RequestInfo) -> Result<u64> {
		let now = leptoskit_db::now();
		let expired = TestAccount::query()
			.filter(|row| row.expires_at.lte(now))
			.limit(50)
			.all(&self.inner.db)
			.await?;
		let mut count = 0_u64;
		for row in expired {
			if self
				.delete_test_account(
					row.account_id,
					"system: expired test account sweep",
					Some("TTL expired"),
					request,
				)
				.await
				.is_ok()
			{
				count += 1;
			}
		}
		Ok(count)
	}

	/// Verifies `account` exists and is an **active** synthetic test account.
	async fn require_active_test_account(&self, account: Id<Account>) -> Result<TestAccount> {
		let row = self.require_any_test_account(account).await?;
		if row.expires_at <= leptoskit_db::now() {
			return Err(AuthError::TestRefused(
				"that synthetic test account has expired".into(),
			));
		}
		Ok(row)
	}

	/// Verifies `account` exists and belongs to `auth.test_accounts`.
	async fn require_any_test_account(&self, account: Id<Account>) -> Result<TestAccount> {
		if Account::find(&self.inner.db, account).await?.is_none() {
			return Err(AuthError::NotFound);
		}
		TestAccount::query()
			.filter(|row| row.account_id.eq(account))
			.first(&self.inner.db)
			.await?
			.ok_or_else(|| {
				AuthError::TestRefused(
					"not_synthetic_account: that account is a real user and cannot be accessed by \
					 test tools"
						.into(),
				)
			})
	}
}

fn intersect_domains(
	app_domains: &[String],
	cloud_domains: Option<&[String]>,
) -> Result<Vec<String>> {
	let normalize = |domains: &[String]| -> Vec<String> {
		domains
			.iter()
			.map(|d| d.trim().to_ascii_lowercase())
			.filter(|d| !d.is_empty())
			.collect()
	};
	let app = normalize(app_domains);
	let result = match cloud_domains {
		Some(cloud) if !cloud.is_empty() => {
			let cloud = normalize(cloud);
			app.into_iter()
				.filter(|domain| cloud.iter().any(|c| c == domain))
				.collect()
		}
		_ => app,
	};
	if result.is_empty() {
		return Err(AuthError::TestRefused(
			"no email domains are permitted by both app and cloud test policies".into(),
		));
	}
	Ok(result)
}

fn validate_run_id(run_id: &str) -> Result<()> {
	let valid = (1..=100).contains(&run_id.len())
		&& run_id
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'));
	if !valid {
		return Err(AuthError::TestRefused(
			"run_id must be 1 to 100 ASCII letters, digits, `-`, `_`, `.`, or `:`".into(),
		));
	}
	Ok(())
}

fn sanitize_local_prefix(tag: &str) -> String {
	tag.chars()
		.filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_')
		.take(24)
		.collect::<String>()
		.to_ascii_lowercase()
}

fn random_hex(bytes_len: usize) -> Result<String> {
	let mut buf = vec![0_u8; bytes_len];
	getrandom::fill(&mut buf)
		.map_err(|error| AuthError::Config(format!("random bytes unavailable: {error}")))?;
	const HEX: &[u8; 16] = b"0123456789abcdef";
	let mut out = String::with_capacity(bytes_len * 2);
	for byte in buf {
		out.push(char::from(HEX[usize::from(byte >> 4)]));
		out.push(char::from(HEX[usize::from(byte & 0x0f)]));
	}
	Ok(out)
}

#[cfg(all(test, feature = "sqlite"))]
mod tests {
	use super::*;

	#[tokio::test]
	async fn expired_test_account_invalidates_session_and_is_swept() {
		let db = leptoskit_db::Db::connect("sqlite::memory:").await.unwrap();
		leptoskit_db::testing::create_tables(&db).await.unwrap();
		let auth = Auth::builder(&db, crate::Keys::single("test", [5; 32]))
			.mailer(crate::Mailbox::new())
			.environment_kind(TestEnvironmentKind::Staging)
			.build()
			.unwrap();

		let created = auth
			.create_test_account(
				CreateTestAccountRequest {
					email: Some("expiring@test.invalid".into()),
					sign_in: TestSignInMode::Bearer,
					..CreateTestAccountRequest::default()
				},
				"qa-bot",
				None,
				&RequestInfo::default(),
			)
			.await
			.unwrap();
		let bearer = SessionToken::new(created.sign_in.unwrap().bearer_token.unwrap());
		assert!(auth.resolve(&bearer).await.unwrap().is_some());

		// Force the synthetic account past its expires_at.
		TestAccount::update()
			.filter(|row| row.account_id.eq(created.account.account_id))
			.set(
				|row| row.expires_at,
				leptoskit_db::now() - TimeDelta::seconds(5),
			)
			.run(&db.system("test"))
			.await
			.unwrap();

		assert!(
			auth.resolve(&bearer).await.unwrap().is_none(),
			"session of expired synthetic account must immediately stop resolving"
		);
		assert!(
			auth.sign_in_test_account(
				created.account.account_id,
				SignInTestAccountRequest::default(),
				"qa-bot",
				&RequestInfo::default(),
			)
			.await
			.is_err(),
			"cannot mint new sign-in for expired synthetic account"
		);

		let swept = auth
			.sweep_expired_test_accounts(&RequestInfo::default())
			.await
			.unwrap();
		assert_eq!(swept, 1);
		assert!(
			Account::find(&db.system("test"), created.account.account_id)
				.await
				.unwrap()
				.is_none()
		);
	}
}
