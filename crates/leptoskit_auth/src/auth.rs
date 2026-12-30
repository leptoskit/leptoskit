//! [`Auth`]: the server's sign-in service, and how an app configures it.

use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use leptoskit_db::Context;
use leptoskit_db::Db;
use leptoskit_db::Email;
use leptoskit_db::Id;
use leptoskit_db::Tx;
use leptoskit_db::Url;

use crate::Account;
use crate::AuthError;
use crate::DbRateLimiter;
use crate::DefaultEmailRenderer;
use crate::EmailRenderer;
use crate::Keys;
use crate::Limits;
use crate::Mailer;
use crate::Place;
use crate::RateLimiter;
use crate::Result;
use crate::SessionToken;
use crate::SignedIn;
use crate::Transport;
use crate::user_agent::Agent;

/// Sign-in for one app: sessions, email codes, rate limits, and the audit
/// trail, over the `auth` tables in the app's database.
///
/// Build one at startup and share it; clones are cheap.
///
/// ```ignore
/// let auth = Auth::builder(&db, Keys::from_env("AUTH_ENCRYPTION_KEYS")?)
/// 	.app_name("My App")
/// 	.mailer(my_mailer)
/// 	.on_sign_up::<User>()
/// 	.build()?;
/// ```
#[derive(Clone)]
pub struct Auth {
	pub(crate) inner: Arc<Inner>,
}

#[expect(
	clippy::struct_excessive_bools,
	reason = "each is a switch of its own, set by its own builder method"
)]
pub(crate) struct Inner {
	/// The app's database, bypassing policies: only this crate's own
	/// queries run on it.
	pub db: Db,
	pub keys: Keys,
	pub mailer: Arc<dyn Mailer>,
	pub email_renderer: Arc<dyn EmailRenderer>,
	pub limiter: Arc<dyn RateLimiter>,
	pub sign_up: SignUpHook,
	pub on_delete: DeleteHook,
	#[cfg_attr(not(feature = "organizations"), allow(dead_code))]
	pub on_organization: crate::organizations::OrganizationHook,
	pub on_disable: DisableHook,
	pub app_name: String,
	pub sessions: SessionLifetimes,
	pub codes: CodeRules,
	pub limits: Limits,
	// Only the HTTP layer reads these.
	/// The site's own origin, which state-changing requests must come from.
	#[cfg_attr(not(feature = "axum"), allow(dead_code))]
	pub origin: Option<String>,
	/// The header a trusted proxy puts the client's IP address in.
	#[cfg_attr(not(feature = "axum"), allow(dead_code))]
	pub client_ip_header: Option<String>,
	/// What says roughly where a request came from.
	#[cfg(feature = "axum")]
	pub locate: Option<Arc<dyn crate::Locate>>,
	/// The mailbox `/_leptoskit/mail` shows, in development.
	#[cfg_attr(not(feature = "axum"), allow(dead_code))]
	pub dev_mailbox: Option<crate::Mailbox>,
	/// Whether `/auth/dev/sign-in` signs anyone in without a code.
	pub dev_sign_in: bool,
	/// Whether a sign-in from a new device on a new network emails the
	/// account.
	pub new_sign_in_notices: bool,
	/// Whether people may delete their own account.
	pub account_deletion: bool,
	/// Whether a password manager may save a passkey on its own, right
	/// after a password sign-in.
	#[cfg_attr(
		not(feature = "passkey"),
		allow(dead_code, reason = "only the passkey ceremonies read it")
	)]
	pub automatic_passkeys: bool,
	/// Who must have a second factor.
	pub mfa: MfaPolicy,
	/// The app's roles for an account, for [`MfaPolicy::required_for`].
	pub roles: Option<RolesHook>,
	/// The app's gate, which every sign-in must pass.
	pub gate: Option<Arc<GateHook>>,
	/// The app's bot check, which sending a code and a password sign-in
	/// must pass.
	pub human_check: Option<Arc<dyn HumanFn>>,
	/// Which email addresses may be used.
	pub addresses: crate::AddressRules,
	/// The roles whose holders may act on other people's accounts.
	pub operator_roles: Vec<String>,
	/// The ways people may sign in, when the app named them: everything
	/// otherwise.
	pub methods: Option<Vec<String>>,
	/// The app's native builds, whose passkeys and return addresses count
	/// as this site's.
	#[cfg_attr(
		not(feature = "oauth"),
		allow(dead_code, reason = "only provider sign-in reads it after building")
	)]
	pub native: NativeApps,
	/// The WebAuthn relying party: the origin's host. `None` without an
	/// origin, and then passkeys answer a configuration error.
	#[cfg(feature = "passkey")]
	pub webauthn: Option<webauthn_rs::Webauthn>,
	/// The third-party sign-in providers.
	#[cfg(feature = "oauth")]
	pub providers: crate::oauth::Providers,
	/// What's been fetched from organizations' single sign-on providers,
	/// which are reached at public addresses only.
	#[cfg(all(feature = "oauth", feature = "organizations"))]
	pub organization_providers: crate::oauth::Providers,
	/// The platform hosting the app that may act on its accounts, and its
	/// keys.
	#[cfg(feature = "platform")]
	pub platform: Option<crate::platform::Trusted>,
	/// How wallets work here.
	pub solana: crate::SolanaOptions,
	/// How accounts' data moves when they merge, when the app moves some
	/// of it itself.
	pub on_merge: Option<crate::merge::MergeHooks>,
	/// How passwords work, when they're on.
	pub passwords: Option<crate::PasswordOptions>,
	/// Where new passwords are checked for breaches, when that's on.
	#[cfg(feature = "password")]
	pub breaches: Option<Arc<dyn crate::BreachedPasswords>>,
	/// How organizations work, when the app has them.
	#[cfg_attr(
		not(feature = "organizations"),
		allow(dead_code, reason = "only the organizations feature reads it")
	)]
	pub organizations: Option<crate::OrganizationOptions>,
	/// Where proving a domain by DNS reads its records, when the app has
	/// organizations.
	#[cfg_attr(
		not(feature = "organizations"),
		allow(dead_code, reason = "only the organizations feature reads it")
	)]
	pub domain_records: Option<Arc<dyn crate::dns::RecordsFn>>,
	/// App-side configuration for synthetic test accounts (`[cloud.test_mcp]`).
	pub test_accounts: crate::TestAccountOptions,
	/// Optional hook assigning non-operator roles to synthetic test accounts.
	pub test_roles: Option<crate::test_accounts::TestRolesHook>,
	/// Bounded in-memory mailbox capturing emails sent to active `*.invalid`
	/// synthetic test accounts.
	pub test_mailbox: crate::test_accounts::TestMailbox,
	/// Optional override for the authoritative environment kind (otherwise read
	/// from `LEPTOSKIT_ENVIRONMENT_KIND`, failing closed to `Production` in
	/// release builds).
	pub environment_kind_override: Option<crate::TestEnvironmentKind>,
	/// Optional override for the environment slug (otherwise read from
	/// `LEPTOSKIT_ENVIRONMENT`).
	pub environment_name_override: Option<String>,
}

impl Auth {
	/// Starts configuring sign-in over `db`, with the server's `keys`.
	pub fn builder(db: &Db, keys: Keys) -> AuthBuilder {
		AuthBuilder {
			db: db.system("auth: sign-in"),
			keys,
			mailer: None,
			email_renderer: None,
			limiter: None,
			sign_up: |_, _, _| Box::pin(async { Ok(()) }),
			on_delete: |_, _| Box::pin(async { Ok(()) }),
			on_organization: |_, _, _, _| Box::pin(async { Ok(()) }),
			on_disable: |_, _| Box::pin(async { Ok(()) }),
			app_name: "this app".into(),
			sessions: SessionLifetimes::default(),
			codes: CodeRules::default(),
			limits: Limits::default(),
			origin: None,
			client_ip_header: None,
			#[cfg(feature = "axum")]
			locate: None,
			dev_mailbox: None,
			dev_sign_in: false,
			new_sign_in_notices: true,
			account_deletion: true,
			automatic_passkeys: true,
			mfa: MfaPolicy::default(),
			roles: None,
			gate: None,
			human_check: None,
			addresses: crate::AddressRules::default(),
			operator_roles: vec!["admin".to_owned()],
			methods: None,
			solana: crate::SolanaOptions::default(),
			on_merge: None,
			native: NativeApps::default(),
			#[cfg(feature = "oauth")]
			providers: Vec::new(),
			#[cfg(feature = "oauth")]
			provider_http: None,
			#[cfg(feature = "platform")]
			platform: None,
			passwords: None,
			#[cfg(feature = "password")]
			breaches: None,
			organizations: None,
			domain_records: None,
			test_accounts: crate::TestAccountOptions::default(),
			test_roles: None,
			environment_kind_override: None,
			environment_name_override: None,
		}
	}

	/// The app's name, as emails say it.
	pub fn app_name(&self) -> &str {
		&self.inner.app_name
	}

	/// What a notice's message calls the app: what the rest of that email
	/// calls it.
	pub(crate) fn name_in_emails(&self) -> &str {
		self.inner
			.email_renderer
			.app_name()
			.unwrap_or(&self.inner.app_name)
	}

	/// The site's origin, such as `https://myapp.com`, if one was set.
	pub fn origin(&self) -> Option<&str> {
		self.inner.origin.as_deref()
	}

	/// The server's keys, for crates that build on sign-in, such as
	/// `leptoskit_idp`, to derive their own secrets from.
	pub fn keys(&self) -> &Keys {
		&self.inner.keys
	}
}

impl std::fmt::Debug for Auth {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Auth")
			.field("app_name", &self.inner.app_name)
			.field("keys", &self.inner.keys)
			.finish_non_exhaustive()
	}
}

/// Configures an [`Auth`].
#[must_use]
#[expect(
	clippy::struct_excessive_bools,
	reason = "each is a switch of its own, set by its own builder method"
)]
pub struct AuthBuilder {
	db: Db,
	keys: Keys,
	mailer: Option<Arc<dyn Mailer>>,
	email_renderer: Option<Arc<dyn EmailRenderer>>,
	limiter: Option<Arc<dyn RateLimiter>>,
	sign_up: SignUpHook,
	on_delete: DeleteHook,
	on_organization: crate::organizations::OrganizationHook,
	on_disable: DisableHook,
	app_name: String,
	sessions: SessionLifetimes,
	codes: CodeRules,
	limits: Limits,
	origin: Option<String>,
	client_ip_header: Option<String>,
	#[cfg(feature = "axum")]
	locate: Option<Arc<dyn crate::Locate>>,
	dev_mailbox: Option<crate::Mailbox>,
	dev_sign_in: bool,
	new_sign_in_notices: bool,
	account_deletion: bool,
	automatic_passkeys: bool,
	mfa: MfaPolicy,
	roles: Option<RolesHook>,
	gate: Option<Arc<GateHook>>,
	human_check: Option<Arc<dyn HumanFn>>,
	addresses: crate::AddressRules,
	operator_roles: Vec<String>,
	methods: Option<Vec<String>>,
	organizations: Option<crate::OrganizationOptions>,
	domain_records: Option<Arc<dyn crate::dns::RecordsFn>>,
	solana: crate::SolanaOptions,
	on_merge: Option<crate::merge::MergeHooks>,
	native: NativeApps,
	#[cfg(feature = "oauth")]
	providers: Vec<crate::oauth::Provider>,
	#[cfg(feature = "oauth")]
	provider_http: Option<Arc<dyn crate::oauth::ProviderHttp>>,
	#[cfg(feature = "platform")]
	platform: Option<crate::Platform>,
	passwords: Option<crate::PasswordOptions>,
	#[cfg(feature = "password")]
	breaches: Option<Arc<dyn crate::BreachedPasswords>>,
	test_accounts: crate::TestAccountOptions,
	test_roles: Option<crate::test_accounts::TestRolesHook>,
	environment_kind_override: Option<crate::TestEnvironmentKind>,
	environment_name_override: Option<String>,
}

impl std::fmt::Debug for AuthBuilder {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("AuthBuilder")
			.field("app_name", &self.app_name)
			.field("keys", &self.keys)
			.finish_non_exhaustive()
	}
}

impl AuthBuilder {
	/// The app's name, as emails say it.
	pub fn app_name(mut self, name: impl Into<String>) -> Self {
		self.app_name = name.into();
		self
	}

	/// How email reaches people. [`Mailbox`](crate::Mailbox) keeps it, for
	/// development and tests.
	pub fn mailer(mut self, mailer: impl Mailer) -> Self {
		self.mailer = Some(Arc::new(mailer));
		self
	}

	/// The app's look, for every email auth sends: its name, colours, logo
	/// and footer. Emails then call the app by the brand's name.
	///
	/// ```ignore
	/// let brand = Brand::new("Notes", Color::hex(0x3b5bdb));
	/// let auth = Auth::from_config(&db, &config)?.email_brand(brand).build()?;
	/// ```
	pub fn email_brand(self, brand: leptoskit_email::Brand) -> Self {
		self.email_renderer(crate::BrandedEmailRenderer::new(brand))
	}

	/// Writes the emails auth sends in the app's own words and layout.
	/// Defaults to [`DefaultEmailRenderer`]. To change only how they look,
	/// set [`AuthBuilder::email_brand`].
	pub fn email_renderer(mut self, renderer: impl EmailRenderer) -> Self {
		self.email_renderer = Some(Arc::new(renderer));
		self
	}

	/// Where attempts are counted, instead of `auth.rate_limits`.
	pub fn rate_limiter(mut self, limiter: impl RateLimiter) -> Self {
		self.limiter = Some(Arc::new(limiter));
		self
	}

	/// How often each step may be tried.
	pub fn limits(mut self, limits: Limits) -> Self {
		self.limits = limits;
		self
	}

	/// How long sessions last.
	pub fn sessions(mut self, lifetimes: SessionLifetimes) -> Self {
		self.sessions = lifetimes;
		self
	}

	/// How long emailed codes last, and how often each may be tried.
	pub fn codes(mut self, rules: CodeRules) -> Self {
		self.codes = rules;
		self
	}

	/// The site's origin, such as `https://myapp.com`: state-changing
	/// requests from anywhere else are refused, and an `https` origin keeps
	/// sessions in a `__Host-` cookie that only this origin can set. Without
	/// one, requests must come from the host they're sent to.
	pub fn origin(mut self, origin: impl Into<String>) -> Self {
		self.origin = Some(origin.into().trim_end_matches('/').to_owned());
		self
	}

	/// Reads the client's IP address from `header`, such as
	/// `fly-client-ip`, which a proxy in front of the server sets. Only name a
	/// header your proxy always overwrites: anyone can send one. A request
	/// without the header, or with one that isn't an address, is taken to
	/// come from its connection's address.
	pub fn client_ip_header(mut self, header: impl Into<String>) -> Self {
		self.client_ip_header = Some(header.into().to_ascii_lowercase());
		self
	}

	/// Says roughly where each request came from, for the list of devices:
	/// [`EdgeHeaders`](crate::EdgeHeaders) for the headers an edge network
	/// such as Cloudflare sets, or a closure over an IP geolocation database.
	/// Without one, devices show their IP address and no place.
	#[cfg(feature = "axum")]
	pub fn locate(mut self, locate: impl crate::Locate) -> Self {
		self.locate = Some(Arc::new(locate));
		self
	}

	/// Whether a sign-in from a browser or app the account hasn't used, on a
	/// network it hasn't used either, emails the account's primary address,
	/// so its owner hears of a sign-in that wasn't them. On by default.
	pub fn new_sign_in_notices(mut self, on: bool) -> Self {
		self.new_sign_in_notices = on;
		self
	}

	/// Whether people may delete their own account, with
	/// [`Auth::delete_own_account`] or `POST /auth/account/delete`. On by
	/// default: Apple's and Google's app stores require an app that makes
	/// accounts to let people delete them. Turned off, an administrator
	/// still can, with [`Auth::delete_account`].
	pub fn account_deletion(mut self, on: bool) -> Self {
		self.account_deletion = on;
		self
	}

	/// Whether a password manager may save a passkey on its own, right after
	/// someone signs in with a password it filled in, so next time they
	/// sign in with the passkey instead. On by default; the browser client
	/// asks where the browser can, and the person sees only their password
	/// manager's note that it saved one. Such a passkey signs in, but isn't
	/// a second step until the account has one the person chose.
	pub fn automatic_passkeys(mut self, on: bool) -> Self {
		self.automatic_passkeys = on;
		self
	}

	/// Development only: keeps every email in a mailbox instead of sending
	/// it, and shows them at `/_leptoskit/mail`. Release builds don't have
	/// this method.
	#[cfg(debug_assertions)]
	pub fn dev_mailbox(mut self) -> Self {
		let mailbox = crate::Mailbox::new();
		self.mailer = Some(Arc::new(mailbox.clone()));
		self.dev_mailbox = Some(mailbox);
		self
	}

	/// Development only: `POST /auth/dev/sign-in` signs in to any address
	/// without a code, creating its account if needed, so you can try the
	/// app as several people. Release builds don't have this method.
	#[cfg(debug_assertions)]
	pub fn dev_sign_in(mut self) -> Self {
		self.dev_sign_in = true;
		self
	}

	/// Who must have a second factor: everyone, or people with certain
	/// roles. Until they have one, their sessions may only set one up.
	pub fn mfa(mut self, policy: MfaPolicy) -> Self {
		self.mfa = policy;
		self
	}

	/// Reads an account's roles with `R::roles`, for
	/// [`MfaPolicy::required_for`].
	pub fn roles<R: Roles + 'static>(mut self) -> Self {
		self.roles = Some(|db, account| Box::pin(R::roles(db, account)));
		self
	}

	/// Checks every sign-in with `gate.check` before a session starts: a
	/// refusal ends the sign-in, with no session and no account made, and
	/// the person sees [`AuthError::NotAllowed`]. It runs once per sign-in,
	/// when its first factor checks out — a provider sign-in after the ID
	/// token (and `userinfo`, when on) checked out, an emailed code or
	/// password when the code or password is right, and so on. The second
	/// factor completes the same sign-in and isn't checked again.
	///
	/// ```ignore
	/// impl auth::SignInGate for AdminGate {
	/// 	async fn check(&self, _tx: &auth::Tx, attempt: &auth::SignInAttempt<'_>) -> auth::Result<()> {
	/// 		if attempt.roles().iter().any(|role| *role == "admin") {
	/// 			Ok(())
	/// 		} else {
	/// 			Err(auth::AuthError::NotAllowed)
	/// 		}
	/// 	}
	/// }
	/// ```
	pub fn gate(mut self, gate: impl SignInGate + 'static) -> Self {
		let gate: Arc<GateHook> = Arc::new(Gated(gate));
		self.gate = Some(gate);
		self
	}

	/// Asks for proof a person, not a bot, is there before emailing a code
	/// (which signs in, signs up, and resets passwords) and before checking
	/// a password: the requests bots make in bulk, to send mail to people
	/// who didn't ask for it, make accounts, or try leaked passwords.
	/// [`Turnstile`](crate::Turnstile) is built in, with the `turnstile`
	/// feature; `[auth.human_check]` in `leptoskit.toml` sets it up.
	///
	/// A refused request answers [`AuthError::NotHuman`] (`human_check`),
	/// and the browser client runs the check in [`HumanCheck::challenge`]
	/// and sends it again, so the app's screens need nothing more.
	pub fn human_check(mut self, check: impl HumanCheck + 'static) -> Self {
		self.human_check = Some(Arc::new(Human(check)));
		self
	}

	/// Says which email addresses may be used here: only some domains,
	/// never some others, no throwaway domains, or no `+tag`
	/// subaddresses. An address the rules refuse gets no code, makes no
	/// account, can't be added to one, and can't come with a provider's
	/// sign-up; it answers [`AuthError::AddressNotAllowed`]. With an allow
	/// list, a provider's sign-up needs an address the provider vouched
	/// for. `[auth.addresses]` in `leptoskit.toml` sets them.
	///
	/// They don't touch accounts that exist, which keep signing in with
	/// passkeys, providers, and passwords; only their emailed codes stop.
	pub fn addresses(mut self, rules: crate::AddressRules) -> Self {
		self.addresses = rules;
		self
	}

	/// Names the roles whose holders are operators, who may look people's
	/// accounts up and act on them through [`Auth::operator`]: disable,
	/// enable, unlock, reset two-step verification, and delete. `["admin"]`
	/// by default; empty, no one is. Roles come from the [`Roles`] hook,
	/// so without one there are no operators. `[auth] operator_roles` in
	/// `leptoskit.toml` sets them.
	pub fn operator_roles<I, R>(mut self, roles: I) -> Self
	where
		I: IntoIterator<Item = R>,
		R: Into<String>,
	{
		self.operator_roles = roles.into_iter().map(Into::into).collect();
		self
	}

	/// Trusts `platform`, the one hosting the app, such as LeptosKit Cloud,
	/// to act on its accounts as an [`Operator`](crate::Operator) does,
	/// with tokens it signs: the `/auth/operator` routes take them in
	/// [`PLATFORM_HEADER`](crate::PLATFORM_HEADER), whatever the
	/// [`operator_roles`](Self::operator_roles). Needs the `platform`
	/// feature. [`Auth::from_config`] reads it from
	/// [`PLATFORM_ISSUER_ENV`](crate::PLATFORM_ISSUER_ENV) and
	/// [`PLATFORM_AUDIENCE_ENV`](crate::PLATFORM_AUDIENCE_ENV), which
	/// LeptosKit Cloud sets for each release.
	#[cfg(feature = "platform")]
	pub fn platform(mut self, platform: crate::Platform) -> Self {
		self.platform = Some(platform);
		self
	}

	/// Turns organizations on: people make them, invite others by email,
	/// give members roles, and choose the one their session works in.
	/// Needs the `organizations` feature. `[auth.organizations]` in
	/// `leptoskit.toml` sets them.
	pub fn organizations(mut self, options: crate::OrganizationOptions) -> Self {
		self.organizations = Some(options);
		self
	}

	/// Runs `U::on_organization` for every change auth makes to an
	/// organization or who's in it, in the transaction that makes it, so
	/// the app's own rows follow, or it refuses.
	pub fn on_organization<U: crate::OnOrganization + 'static>(mut self) -> Self {
		self.on_organization = |tx, organization, actor, change| {
			Box::pin(U::on_organization(tx, organization, actor, change))
		};
		self
	}

	/// Reads domains' DNS records your own way when an organization proves
	/// it controls one, instead of asking
	/// [`OrganizationOptions::dns_resolver`](crate::OrganizationOptions::dns_resolver)
	/// over DNS-over-HTTPS: tests answer with fixed records.
	pub fn domain_records(mut self, records: impl crate::DomainRecords + 'static) -> Self {
		self.domain_records = Some(Arc::new(crate::dns::Records(records)));
		self
	}

	/// Names the ways people may sign in, such as
	/// `["email", "oidc:main"]`: `email` (emailed codes), `password`,
	/// `passkey`, `wallet`, or a provider as `<kind>:<id>`, or `<id>` for
	/// one configured under another name. Every other way is off: its
	/// routes answer 404 and the sign-in pages see none of it. Without
	/// this, every way the features allow is on.
	///
	/// # Errors
	///
	/// [`AuthError::Config`] when the list is empty or names a provider
	/// that isn't configured, at [`AuthBuilder::build`].
	pub fn sign_in_methods<S: Into<String>>(
		mut self,
		methods: impl IntoIterator<Item = S>,
	) -> Self {
		self.methods = Some(methods.into_iter().map(Into::into).collect());
		self
	}

	/// How Solana wallets work: whether one may sign in once its owner
	/// turns that on, and the cluster messages name. Linking needs the
	/// `solana` feature and an [`origin`](Self::origin).
	pub fn solana(mut self, options: crate::SolanaOptions) -> Self {
		self.solana = options;
		self
	}

	/// Lets a merge bring the other account's data along with `U`'s
	/// [`OnMerge`](crate::OnMerge): its summary for the preview, and the
	/// tables marked `on_account_merge = custom`, which it moves itself.
	pub fn on_merge<U: crate::OnMerge + 'static>(mut self) -> Self {
		self.on_merge = Some(crate::merge::MergeHooks::of::<U>());
		self
	}

	/// The app's native builds: their passkeys are accepted as this site's,
	/// and their system-browser sign-ins may return to them. `from_config`
	/// reads these from `[native]`.
	pub fn native_apps(mut self, apps: NativeApps) -> Self {
		self.native = apps;
		self
	}

	/// Adds a third-party sign-in provider, such as
	/// [`Provider::google`](crate::Provider::google).
	#[cfg(feature = "oauth")]
	pub fn provider(mut self, provider: crate::oauth::Provider) -> Self {
		self.providers.retain(|existing| existing.id != provider.id);
		self.providers.push(provider);
		self
	}

	/// Sends the providers' requests through `http` instead of the network,
	/// for tests.
	#[cfg(feature = "oauth")]
	pub fn provider_http(mut self, http: impl crate::oauth::ProviderHttp) -> Self {
		self.provider_http = Some(Arc::new(http));
		self
	}

	/// Lets people set a password and sign in with it, under `options`.
	/// Needs the `password` feature; `build` refuses without it.
	pub fn passwords(mut self, options: crate::PasswordOptions) -> Self {
		self.passwords = Some(options);
		self
	}

	/// Checks new passwords for breaches with `breaches` instead of Have I
	/// Been Pwned, when [`PasswordOptions::breach_check`] is on: for tests,
	/// or a copy of the list kept nearby.
	///
	/// [`PasswordOptions::breach_check`]: crate::PasswordOptions::breach_check
	#[cfg(feature = "password")]
	pub fn breached_passwords(mut self, breaches: impl crate::BreachedPasswords) -> Self {
		self.breaches = Some(Arc::new(breaches));
		self
	}

	/// Runs `U::on_sign_up` whenever an account is created, so the app's
	/// user row exists from the first request.
	pub fn on_sign_up<U: OnSignUp + 'static>(mut self) -> Self {
		self.sign_up = |tx, account, profile| Box::pin(U::on_sign_up(tx, account, profile));
		self
	}

	/// Runs `U::on_delete_account` whenever an account is deleted, in the
	/// transaction that deletes it, so the app can deal with what doesn't
	/// cascade from the account, or refuse.
	pub fn on_delete_account<U: OnDeleteAccount + 'static>(mut self) -> Self {
		self.on_delete = |tx, account| Box::pin(U::on_delete_account(tx, account));
		self
	}

	/// Runs `U::on_disable_account` whenever an account is disabled, in
	/// the transaction that disables it, so the app can end what the
	/// account holds that the schema can't see, such as credentials kept
	/// without a foreign key.
	pub fn on_disable_account<U: OnDisableAccount + 'static>(mut self) -> Self {
		self.on_disable = |tx, account| Box::pin(U::on_disable_account(tx, account));
		self
	}

	/// Configures synthetic test account limits, allowed domains, and optional
	/// production canary opt-in. [`Auth::from_config`] populates this from
	/// `[cloud.test_mcp]` in `leptoskit.toml`.
	pub fn test_accounts(mut self, options: crate::TestAccountOptions) -> Self {
		self.test_accounts = options;
		self
	}

	/// Registers `R::assign_test_roles` to grant non-operator roles to newly
	/// created synthetic test accounts inside the creation transaction.
	pub fn on_test_roles<R: crate::TestRoles + 'static>(mut self) -> Self {
		self.test_roles =
			Some(|tx, account, roles| Box::pin(R::assign_test_roles(tx, account, roles)));
		self
	}

	/// Overrides the deployment's authoritative environment kind instead of
	/// reading `LEPTOSKIT_ENVIRONMENT_KIND` (primarily for tests and local
	/// harnesses).
	pub fn environment_kind(mut self, kind: crate::TestEnvironmentKind) -> Self {
		self.environment_kind_override = Some(kind);
		self
	}

	/// Overrides the deployment's environment slug instead of reading
	/// `LEPTOSKIT_ENVIRONMENT` (primarily for tests and local harnesses).
	pub fn environment_name(mut self, name: impl Into<String>) -> Self {
		self.environment_name_override = Some(name.into());
		self
	}

	/// The configured service.
	///
	/// # Errors
	///
	/// [`AuthError::Config`] without a mailer, when roles require a second
	/// factor but nothing reads them, when the origin can't be a passkey
	/// relying party, when a provider trusts an `auth_time` it can't give
	/// (`Provider::trust_auth_time` on one without ID tokens), when one
	/// that hosts no addresses is `EmailTrust::Authoritative`, or when a
	/// [`leptoskit`](crate::Provider::leptoskit) provider can't reach this
	/// app's metadata document: there's no origin, or it isn't `https`.
	#[expect(
		clippy::too_many_lines,
		reason = "validates all AuthBuilder options and assembles the immutable Inner state in one place"
	)]
	pub fn build(self) -> Result<Auth> {
		let mailer = self.mailer.ok_or_else(|| {
			AuthError::Config("set a mailer, such as `Mailbox::new()` in development".into())
		})?;
		let test_mailbox = crate::test_accounts::TestMailbox::new();
		let mailer: Arc<dyn Mailer> = Arc::new(crate::test_accounts::TestInterceptMailer::new(
			mailer,
			self.db.clone(),
			test_mailbox.clone(),
		));

		if !self.mfa.required_for.is_empty() && self.roles.is_none() {
			return Err(AuthError::Config(
				"`required_for` names roles; tell sign-in how to read them with \
				 `AuthBuilder::roles`"
					.into(),
			));
		}

		// A passkey belongs to a host name, never an IP address, so a site
		// served on one, such as `leptoskit dev`'s `http://127.0.0.1:3000`,
		// starts without passkeys; every other way to sign in still works.
		#[cfg(feature = "passkey")]
		let webauthn = self
			.origin
			.as_deref()
			.filter(|origin| !crate::passkeys::is_ip_origin(origin))
			.map(|origin| crate::passkeys::relying_party(origin, &self.app_name, &self.native))
			.transpose()?;
		#[cfg(feature = "oauth")]
		let mut list = self.providers;

		#[cfg(feature = "oauth")]
		for provider in &mut list {
			provider.name_by_document(self.origin.as_deref())?;
			provider.check_config()?;

			if provider.id().starts_with(crate::oauth::SSO_PREFIX) {
				return Err(AuthError::Config(format!(
					"provider ID `{}` starts with `{}`, which organizations' single sign-on \
					 keeps for itself",
					provider.id(),
					crate::oauth::SSO_PREFIX
				)));
			}
		}

		#[cfg(all(feature = "oauth", feature = "organizations"))]
		let organization_providers =
			crate::oauth::Providers::for_organizations(self.provider_http.clone());
		#[cfg(feature = "platform")]
		let platform = self
			.platform
			.map(|platform| crate::platform::Trusted::new(platform, self.provider_http.clone()))
			.transpose()?;
		#[cfg(feature = "oauth")]
		let providers = crate::oauth::Providers::new(list, self.provider_http);

		let kind_of = |id: &str| -> Option<&'static str> {
			#[cfg(feature = "oauth")]
			return providers.get(id).map(crate::oauth::Provider::kind);
			#[cfg(not(feature = "oauth"))]
			{
				let _ = id;
				None
			}
		};
		let methods = checked_methods(self.methods, &kind_of)?;

		if let Some(options) = &self.passwords {
			if !cfg!(feature = "password") {
				return Err(AuthError::Config(
					"passwords need leptoskit_auth's `password` feature".into(),
				));
			}

			if options.min_length < 8 {
				return Err(AuthError::Config(
					"passwords must be at least 8 characters".into(),
				));
			}
		}

		if let Some(options) = &self.organizations {
			if !cfg!(feature = "organizations") {
				return Err(AuthError::Config(
					"organizations need leptoskit_auth's `organizations` feature".into(),
				));
			}

			options.check()?;
		}

		#[cfg(feature = "organizations")]
		let domain_records = self.domain_records.or_else(|| {
			let options = self.organizations.as_ref()?;
			let reader: Arc<dyn crate::dns::RecordsFn> = Arc::new(crate::dns::Records(
				crate::DnsOverHttps::new(options.dns_resolver.clone()),
			));
			Some(reader)
		});
		#[cfg(not(feature = "organizations"))]
		let domain_records = self.domain_records;
		#[cfg(feature = "password")]
		let breaches = self
			.passwords
			.as_ref()
			.and_then(|options| crate::passwords::breaches(options, self.breaches));
		let email_renderer = self
			.email_renderer
			.unwrap_or_else(|| Arc::new(DefaultEmailRenderer));
		let limiter = self
			.limiter
			.unwrap_or_else(|| Arc::new(DbRateLimiter::new(&self.db)));

		Ok(Auth {
			inner: Arc::new(Inner {
				db: self.db,
				keys: self.keys,
				mailer,
				email_renderer,
				limiter,
				sign_up: self.sign_up,
				on_delete: self.on_delete,
				on_organization: self.on_organization,
				on_disable: self.on_disable,
				app_name: self.app_name,
				sessions: self.sessions,
				codes: self.codes,
				limits: self.limits,
				origin: self.origin,
				client_ip_header: self.client_ip_header,
				#[cfg(feature = "axum")]
				locate: self.locate,
				dev_mailbox: self.dev_mailbox,
				dev_sign_in: self.dev_sign_in,
				new_sign_in_notices: self.new_sign_in_notices,
				account_deletion: self.account_deletion,
				automatic_passkeys: self.automatic_passkeys,
				mfa: self.mfa,
				roles: self.roles,
				gate: self.gate,
				human_check: self.human_check,
				addresses: self.addresses,
				operator_roles: self.operator_roles,
				methods,
				solana: self.solana,
				on_merge: self.on_merge,
				native: self.native,
				#[cfg(feature = "passkey")]
				webauthn,
				#[cfg(feature = "oauth")]
				providers,
				#[cfg(all(feature = "oauth", feature = "organizations"))]
				organization_providers,
				#[cfg(feature = "platform")]
				platform,
				passwords: self.passwords,
				#[cfg(feature = "password")]
				breaches,
				domain_records,
				organizations: self.organizations,
				test_accounts: self.test_accounts,
				test_roles: self.test_roles,
				test_mailbox,
				environment_kind_override: self.environment_kind_override,
				environment_name_override: self.environment_name_override,
			}),
		})
	}
}

/// An app's native builds, as `[native]` in `leptoskit.toml` describes them.
///
/// - Their passkeys count as this site's: Apple's carry the relying party's own
///   `https` origin, and Android's `android:apk-key-hash:` and the signing
///   certificate's SHA-256.
/// - Their system-browser sign-ins may return to `<package
///   id>:/auth/native/return`.
/// - Sign in with Apple on the device issues ID tokens to the package ID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeApps {
	/// The bundle ID and Android application ID, such as
	/// `com.example.myapp`. Empty for none.
	pub package_id: String,
	/// The Apple team that signs the iOS and macOS apps.
	pub apple_team_id: Option<String>,
	/// SHA-256 digests of the certificates that sign the Android app.
	pub android_certificates: Vec<[u8; 32]>,
}

impl NativeApps {
	/// The origins their passkeys report: `android:apk-key-hash:` and each
	/// Android certificate's digest, base64url.
	pub fn android_origins(&self) -> Vec<String> {
		use base64::Engine;

		self.android_certificates
			.iter()
			.map(|digest| {
				format!(
					"android:apk-key-hash:{}",
					base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
				)
			})
			.collect()
	}
}

/// How long sessions last. The defaults follow NIST SP 800-63B for a
/// single factor: 14 days unused, and 90 days at most. A native app's
/// access token lasts 15 minutes before it refreshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionLifetimes {
	/// How long a session lasts without being used.
	pub idle: Duration,
	/// How long a session lasts however often it's used.
	pub absolute: Duration,
	/// How long a native app's access token works before the app trades its
	/// refresh token for a new one.
	pub access: Duration,
}

impl Default for SessionLifetimes {
	fn default() -> Self {
		Self {
			idle: Duration::from_hours(14 * 24),
			absolute: Duration::from_hours(90 * 24),
			access: Duration::from_mins(15),
		}
	}
}

/// How long an emailed code lasts, and how often it may be tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeRules {
	/// How long a code works.
	pub lifetime: Duration,
	/// Wrong guesses before the code stops working.
	pub attempts: u32,
}

impl Default for CodeRules {
	fn default() -> Self {
		Self {
			lifetime: Duration::from_mins(10),
			attempts: 5,
		}
	}
}

/// What the server knows about where a request came from, for rate
/// limits, the audit trail, and the list of signed-in devices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestInfo {
	/// The client's IP address.
	pub ip: Option<IpAddr>,
	/// The `User-Agent` header.
	pub user_agent: Option<String>,
	/// How the device keeps a session: a cookie, or access and refresh
	/// tokens.
	pub transport: Transport,
	/// What a native app calls its device, such as "Ada's iPhone".
	pub device_name: Option<String>,
	/// Roughly where the request came from, when an edge network in front
	/// of the server, or the app's [`Locate`](crate::Locate), says.
	pub place: Option<Place>,
	/// The device's key, from a browser's device cookie or a native app's
	/// [`DEVICE_KEY_HEADER`](crate::DEVICE_KEY_HEADER): given at its first
	/// sign-in here, it tells a device that signed in before from a new
	/// one.
	pub device_key: Option<SessionToken>,
	/// Proof a person made the request, from
	/// [`HUMAN_PROOF_HEADER`](crate::HUMAN_PROOF_HEADER), for the app's
	/// [`HumanCheck`].
	pub human_proof: Option<String>,
	/// Whether the request says it came from a native app, with
	/// [`CLIENT_HEADER`](crate::CLIENT_HEADER). Anyone can say so.
	pub native_app: bool,
	/// Who acted, when it wasn't the account's owner: an operator acting
	/// on the account through [`Operator`](crate::Operator). The audit
	/// trail records them as each event's actor.
	pub actor: Option<Id<Account>>,
	/// Who acted for the platform hosting the app, through its token, as
	/// the audit trail names them, such as "LeptosKit Cloud: Ana Lima".
	pub actor_name: Option<String>,
}

/// The longest device name kept, in characters.
const DEVICE_NAME_LENGTH: usize = 100;

impl RequestInfo {
	/// A short label for the device: the name the app gave it, or one read
	/// from the user agent, such as "Firefox on macOS".
	pub fn device(&self) -> String {
		let name = self
			.device_name
			.as_deref()
			.map(str::trim)
			.filter(|name| !name.is_empty());

		if let Some(name) = name {
			return name.chars().take(DEVICE_NAME_LENGTH).collect();
		}

		let agent = Agent::parse(self.user_agent.as_deref().unwrap_or_default());

		match (agent.browser, agent.os) {
			(Some(browser), Some(system)) => format!("{browser} on {system}"),
			(Some(name), None) | (None, Some(name)) => name.to_owned(),
			(None, None) => "Unknown device".to_owned(),
		}
	}

	/// The client's address as the limits per address count it: the address,
	/// or for IPv6 its /64, since one network hands a machine all of that.
	/// An IPv4 address written as an IPv6 one is that address: as IPv6 they
	/// would all share one /64.
	pub(crate) fn limit_ip_text(&self) -> Option<String> {
		match self.ip.map(|ip| ip.to_canonical()) {
			Some(IpAddr::V4(address)) => Some(address.to_string()),
			Some(IpAddr::V6(address)) => {
				let [a, b, c, d, ..] = address.segments();
				Some(format!("{a:x}:{b:x}:{c:x}:{d:x}::/64"))
			}
			None => None,
		}
	}

	/// The client's exact address, as the audit trail records it.
	pub(crate) fn ip_text(&self) -> Option<String> {
		self.ip.map(|ip| ip.to_string())
	}

	pub(crate) fn user_agent_text(&self) -> Option<String> {
		self.user_agent
			.as_deref()
			.map(|agent| agent.chars().take(512).collect())
	}
}

/// What a sign-in method learned about a new person, for
/// [`OnSignUp::on_sign_up`] to fill in their profile from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Profile {
	/// Their verified email address.
	pub email: Option<Email>,
	/// Their name, as the provider has it.
	pub name: Option<String>,
	/// The username they'd like.
	pub preferred_username: Option<String>,
	/// A picture of them.
	pub picture: Option<Url>,
}

impl Profile {
	/// A profile that only knows an email address.
	pub fn from_email(email: Email) -> Self {
		Self {
			email: Some(email),
			..Self::default()
		}
	}
}

/// Creates the app's own row for a new account, such as its `User`. Runs
/// once per account, in the transaction that creates it: if it fails,
/// nothing is created.
///
/// ```ignore
/// impl auth::OnSignUp for User {
/// 	async fn on_sign_up(tx: &Tx, account: Id<auth::Account>, profile: &auth::Profile) -> auth::Result<()> {
/// 		NewUser { id: account.into(), name: profile.name.clone().unwrap_or_default() }
/// 			.insert(tx)
/// 			.await?;
/// 		Ok(())
/// 	}
/// }
/// ```
///
/// The transaction bypasses policies: nobody is signed in yet.
pub trait OnSignUp {
	/// Creates the app's rows for `account`.
	fn on_sign_up(
		tx: &Tx,
		account: Id<Account>,
		profile: &Profile,
	) -> impl Future<Output = Result<()>> + Send;
}

/// Deals with the app's own rows for an account that's being deleted, or
/// refuses. Runs in the transaction that deletes it, before the account
/// goes: if it fails, nothing is deleted.
///
/// Rows whose foreign key to the account says `on_delete = cascade` go with
/// it, and need nothing here. This is for the rest: rows to keep but
/// anonymise, such as posts others replied to; rows the app links to the
/// account without a foreign key; and accounts that mustn't go yet, such as
/// the last owner of an organization others are in.
///
/// ```ignore
/// impl auth::OnDeleteAccount for User {
/// 	async fn on_delete_account(tx: &Tx, account: Id<auth::Account>) -> auth::Result<()> {
/// 		if Team::query().filter(|team| team.owner_id.eq(account.into())).exists(tx).await? {
/// 			return Err(auth::AuthError::delete_refused("hand your teams to someone else first"));
/// 		}
/// 		Post::update()
/// 			.filter(|post| post.author_id.eq(Some(account.into())))
/// 			.set(|post| post.author_id, None)
/// 			.run(tx)
/// 			.await?;
/// 		Ok(())
/// 	}
/// }
/// ```
///
/// The transaction bypasses policies.
pub trait OnDeleteAccount {
	/// Deals with the app's rows for `account`, or refuses with
	/// [`AuthError::delete_refused`](crate::AuthError::delete_refused).
	fn on_delete_account(tx: &Tx, account: Id<Account>) -> impl Future<Output = Result<()>> + Send;
}

/// Deals with the app's own rows for an account that's being disabled.
/// Runs in the transaction that disables it, after the account is marked:
/// if it fails, nothing is disabled. This is for what the disable can't
/// reach by itself — rows the app links to the account without a foreign
/// key, such as API tokens a person made that must stop working with them.
/// A disabled account can't sign in, and every session it has ends now;
/// what it holds has to end with it too.
///
/// ```ignore
/// impl auth::OnDisableAccount for User {
/// 	async fn on_disable_account(tx: &Tx, account: Id<auth::Account>) -> auth::Result<()> {
/// 		Post::update()
/// 			.filter(|post| post.author_id.eq(Some(account.into())) & post.live.eq(true))
/// 			.set(|post| post.live, false)
/// 			.run(tx)
/// 			.await?;
/// 		Ok(())
/// 	}
/// }
/// ```
///
/// The transaction bypasses policies.
pub trait OnDisableAccount {
	/// Deals with the app's rows for `account`.
	fn on_disable_account(tx: &Tx, account: Id<Account>)
	-> impl Future<Output = Result<()>> + Send;
}

/// Who must have a second factor. The default asks no one: people turn
/// it on themselves, and sensitive actions ask for step-up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MfaPolicy {
	/// Everyone must.
	pub required: bool,
	/// People with any of these roles must, as [`Roles`] reads them.
	pub required_for: Vec<String>,
}

impl MfaPolicy {
	/// Everyone must have a second factor.
	pub fn required() -> Self {
		Self {
			required: true,
			required_for: Vec::new(),
		}
	}

	/// People with any of `roles` must have a second factor.
	pub fn required_for<R: Into<String>>(roles: impl IntoIterator<Item = R>) -> Self {
		Self {
			required: false,
			required_for: roles.into_iter().map(Into::into).collect(),
		}
	}

	/// Whether nobody has to.
	pub(crate) fn optional(&self) -> bool {
		!self.required && self.required_for.is_empty()
	}
}

/// Reads an account's roles, such as `"Admin"`, for
/// [`MfaPolicy::required_for`]. Sign-in calls it for sessions that haven't
/// used a second factor, so it should be one indexed query.
///
/// ```ignore
/// impl auth::Roles for User {
/// 	async fn roles(db: &Db, account: Id<auth::Account>) -> auth::Result<Vec<String>> {
/// 		let user = User::get(db, account.into()).await?;
/// 		Ok(vec![user.role.to_string()])
/// 	}
/// }
/// ```
///
/// The `Db` bypasses policies.
pub trait Roles {
	/// The roles `account` has.
	fn roles(db: &Db, account: Id<Account>) -> impl Future<Output = Result<Vec<String>>> + Send;
}

pub(crate) type RolesHook =
	for<'a> fn(
		&'a Db,
		Id<Account>,
	) -> Pin<Box<dyn Future<Output = Result<Vec<String>>> + Send + 'a>>;

/// What a sign-in looked like when its first factor checked out, for
/// [`SignInGate::check`].
#[derive(Clone, Copy, Debug)]
pub struct SignInAttempt<'a> {
	/// How they're signing in: a provider's ID, such as `main`, or
	/// `email`, `password`, `passkey`, or `wallet`.
	pub method: &'a str,
	/// The subject the provider gave them, when a provider did.
	pub subject: Option<&'a str>,
	/// The claims the provider released about them, from the ID token and,
	/// with [`Provider::userinfo`](crate::Provider::userinfo), `/userinfo`.
	pub claims: Option<&'a serde_json::Map<String, serde_json::Value>>,
}

impl SignInAttempt<'_> {
	/// The roles the provider released in its `roles` claim, as signing in
	/// through your own app with `leptoskit_idp` does. Anything else in the
	/// claim is ignored.
	pub fn roles(&self) -> Vec<&str> {
		self.claims
			.and_then(|claims| claims.get("roles"))
			.and_then(serde_json::Value::as_array)
			.map(|roles| roles.iter().filter_map(serde_json::Value::as_str).collect())
			.unwrap_or_default()
	}
}

/// The app's gate: it says who may sign in, and refuses everyone else
/// before a session or account is made. Register one with
/// [`AuthBuilder::gate`].
///
/// ```ignore
/// struct AdminGate;
///
/// impl auth::SignInGate for AdminGate {
/// 	async fn check(&self, tx: &auth::Tx, attempt: &auth::SignInAttempt<'_>) -> auth::Result<()> {
/// 		if attempt.roles().contains(&"admin") {
/// 			store_roles(tx, attempt.subject.unwrap(), &attempt.roles()).await?;
/// 			Ok(())
/// 		} else {
/// 			Err(auth::AuthError::NotAllowed)
/// 		}
/// 	}
/// }
/// ```
///
/// The transaction is the sign-in's own: what the gate writes lands with
/// the sign-in, and a refusal rolls all of it back, so nothing — not even
/// a first account — is made. `attempt.subject` is the provider's subject;
/// store what it said under that, and read it back in the app's
/// [`Roles`](crate::Roles).
pub trait SignInGate: Send + Sync {
	/// Whether this person may sign in now. Returning an error refuses the
	/// whole sign-in.
	fn check(
		&self,
		tx: &Tx,
		attempt: &SignInAttempt<'_>,
	) -> impl Future<Output = Result<()>> + Send;
}

/// The dyn-friendly form of [`SignInGate`], which [`AuthBuilder::gate`]
/// builds from the app's type.
pub(crate) trait GateFn: Send + Sync {
	fn check<'a>(
		&'a self,
		tx: &'a Tx,
		attempt: &'a SignInAttempt<'a>,
	) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;
}

/// The hook a sign-in flow calls.
pub(crate) type GateHook = dyn GateFn;

/// Erases the app's gate type, keeping its [`SignInGate::check`].
struct Gated<G>(G);

impl<G: SignInGate> GateFn for Gated<G> {
	fn check<'a>(
		&'a self,
		tx: &'a Tx,
		attempt: &'a SignInAttempt<'a>,
	) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
		Box::pin(self.0.check(tx, attempt))
	}
}

/// A request a bot check guards, for [`HumanCheck::check`].
#[derive(Clone, Copy, Debug)]
pub struct HumanAttempt<'a> {
	/// What the request does.
	pub action: crate::HumanAction,
	/// The proof it came with, from
	/// [`HUMAN_PROOF_HEADER`](crate::HUMAN_PROOF_HEADER), if any.
	pub proof: Option<&'a str>,
	/// Where it came from.
	pub request: &'a RequestInfo,
}

/// The app's bot check: whether a person, not a bot, made a request that
/// sends email or checks a password. Register one with
/// [`AuthBuilder::human_check`]; [`Turnstile`](crate::Turnstile) is one.
///
/// ```ignore
/// struct OfficeOnly;
///
/// impl auth::HumanCheck for OfficeOnly {
/// 	fn challenge(&self) -> auth::HumanChallenge {
/// 		auth::HumanChallenge { kind: "office".into(), site_key: String::new() }
/// 	}
///
/// 	async fn check(&self, attempt: &auth::HumanAttempt<'_>) -> auth::Result<()> {
/// 		match attempt.request.ip {
/// 			Some(ip) if OFFICE.contains(&ip) => Ok(()),
/// 			_ => Err(auth::AuthError::NotHuman),
/// 		}
/// 	}
/// }
/// ```
pub trait HumanCheck: Send + Sync {
	/// What a client runs to get proof, served at `GET /auth/human-check`.
	/// The browser client runs `turnstile` itself.
	fn challenge(&self) -> crate::HumanChallenge;

	/// Whether a person made this request. [`AuthError::NotHuman`] refuses
	/// it, and the client may run the challenge and try again; any other
	/// error refuses it too. It runs before rate limits count the request,
	/// so a bot can't spend a person's tries.
	fn check(&self, attempt: &HumanAttempt<'_>) -> impl Future<Output = Result<()>> + Send;
}

/// The dyn-friendly form of [`HumanCheck`].
pub(crate) trait HumanFn: Send + Sync {
	fn challenge(&self) -> crate::HumanChallenge;

	fn check<'a>(
		&'a self,
		attempt: &'a HumanAttempt<'a>,
	) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;
}

/// Erases the app's bot check type.
struct Human<H>(H);

impl<H: HumanCheck> HumanFn for Human<H> {
	fn challenge(&self) -> crate::HumanChallenge {
		self.0.challenge()
	}

	fn check<'a>(
		&'a self,
		attempt: &'a HumanAttempt<'a>,
	) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
		Box::pin(self.0.check(attempt))
	}
}

impl Auth {
	/// The app's bot check's challenge, for `GET /auth/human-check`: none
	/// without one.
	pub fn human_challenge(&self) -> Option<crate::HumanChallenge> {
		self.inner
			.human_check
			.as_ref()
			.map(|check| check.challenge())
	}

	/// Refuses `address` when the app's [`AddressRules`](crate::AddressRules)
	/// do.
	pub(crate) fn check_address(&self, address: &Email) -> Result<()> {
		match self.inner.addresses.refuses(address) {
			Some(refusal) => Err(AuthError::AddressNotAllowed(refusal.message())),
			None => Ok(()),
		}
	}

	/// Runs the app's bot check on a request that does `action`.
	pub(crate) async fn check_human(
		&self,
		action: crate::HumanAction,
		request: &RequestInfo,
	) -> Result<()> {
		let Some(check) = &self.inner.human_check else {
			return Ok(());
		};
		let attempt = HumanAttempt {
			action,
			proof: request.human_proof.as_deref(),
			request,
		};
		check.check(&attempt).await
	}
}

pub(crate) type SignUpHook = for<'a> fn(
	&'a Tx,
	Id<Account>,
	&'a Profile,
) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

pub(crate) type DeleteHook =
	for<'a> fn(&'a Tx, Id<Account>) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

pub(crate) type DisableHook =
	for<'a> fn(&'a Tx, Id<Account>) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

/// The ways an app may sign people in: emailed codes, passwords, passkeys,
/// and wallets. Providers are named as `<kind>:<id>`, such as `oidc:main`.
const CORE_METHODS: [&str; 4] = ["email", "password", "passkey", "wallet"];

/// Checks the methods [`AuthBuilder::sign_in_methods`] names: none of them
/// empty or unknown, and each provider one that's configured. `kind_of`
/// says what kind each configured provider is.
fn checked_methods(
	methods: Option<Vec<String>>,
	kind_of: &dyn Fn(&str) -> Option<&'static str>,
) -> Result<Option<Vec<String>>> {
	let Some(methods) = methods else {
		return Ok(None);
	};

	if methods.is_empty() {
		return Err(AuthError::Config(
			"[auth] methods names at least one way to sign in".into(),
		));
	}

	let mut allowed: Vec<String> = Vec::new();
	for method in methods {
		let entry = match method.split_once(':') {
			None if CORE_METHODS.contains(&method.as_str()) => method,
			None | Some(_) => {
				let id = method.split(':').next_back().unwrap_or_default();
				let kind = kind_of(id).ok_or_else(|| {
					AuthError::Config(format!(
						"`{method}` in [auth] methods isn't a way to sign in here: name one of \
						 {}, or a provider from [auth.providers]",
						CORE_METHODS.join(", ")
					))
				})?;
				let asked = method.split_once(':').map(|(asked, _)| asked);

				if asked.is_some_and(|asked| asked != kind) {
					return Err(AuthError::Config(format!(
						"`{id}` is a `{kind}` provider: name it `{kind}:{id}` or `{id}` in [auth] \
						 methods"
					)));
				}

				format!("{kind}:{id}")
			}
		};

		if !allowed.contains(&entry) {
			allowed.push(entry);
		}
	}

	Ok(Some(allowed))
}

/// The context a request's policies read: [`SignedIn`] when it has a live
/// session, with the account as the [`Actor`](leptoskit_db::Actor) that
/// `#[db(created_by)]`, `#[db(updated_by)]`, and the audit log record, and
/// nothing when it doesn't. [`Auth::request_context`] adds the person's
/// wallets too.
pub fn context(signed_in: Option<SignedIn>) -> Context {
	match signed_in {
		Some(signed_in) => Context::new()
			.with(leptoskit_db::Actor::of(signed_in.account))
			.with(signed_in),
		None => Context::new(),
	}
}

impl Auth {
	/// The roles `account` has, as the app's [`Roles`](crate::Roles) hook
	/// reads them, for role guards and for `leptoskit_idp`'s `roles` scope.
	///
	/// # Errors
	///
	/// [`AuthError::Config`] when no `Roles` hook was registered, or as the
	/// hook and the database fail.
	pub async fn roles(&self, account: Id<Account>) -> Result<Vec<String>> {
		let roles = self.inner.roles.as_ref().ok_or_else(|| {
			AuthError::Config(
				"no `Roles` hook is registered; add `AuthBuilder::roles::<R>()`".into(),
			)
		})?;
		roles(&self.inner.db, account).await
	}

	/// Whether a [`Roles`](crate::Roles) hook was registered.
	pub fn has_roles(&self) -> bool {
		self.inner.roles.is_some()
	}

	/// Whether `method` — `email`, `password`, `passkey`, or `wallet` — is
	/// still a way to sign in here, as [`AuthBuilder::sign_in_methods`]
	/// named them. The HTTP routes ask, and so does confirming an address
	/// another account has.
	pub(crate) fn allows_method(&self, method: &str) -> bool {
		self.inner
			.methods
			.as_ref()
			.is_none_or(|methods| methods.iter().any(|named| named == method))
	}

	/// Whether the provider `id` may still sign people in here.
	#[cfg(feature = "oauth")]
	pub(crate) fn allows_provider(&self, id: &str) -> bool {
		self.inner.methods.as_ref().is_none_or(|methods| {
			methods.iter().any(|named| {
				named == id
					|| named
						.split_once(':')
						.is_some_and(|(_, provider)| provider == id)
			})
		})
	}

	/// The context a request's policies read: [`SignedIn`] and the person's
	/// linked [`Wallets`](crate::Wallets) when it has a live session, and
	/// nothing when it doesn't. The layer builds one per request. Reading
	/// the wallets is one indexed query, made only with the `solana` feature.
	///
	/// # Errors
	///
	/// When the database fails.
	#[cfg_attr(
		not(feature = "solana"),
		allow(
			clippy::unused_async,
			clippy::unused_async_trait_impl,
			reason = "the `solana` feature reads the wallets"
		)
	)]
	pub async fn request_context(&self, signed_in: Option<SignedIn>) -> Result<Context> {
		let Some(signed_in) = signed_in else {
			return Ok(Context::new());
		};
		#[cfg(feature = "solana")]
		let wallets = self.wallet_addresses(signed_in.account).await?;
		#[cfg(not(feature = "solana"))]
		let wallets: Vec<leptoskit_db::Pubkey> = Vec::new();
		let context = Context::new().with(signed_in);

		Ok(if wallets.is_empty() {
			context
		} else {
			context.with(crate::Wallets::new(wallets))
		})
	}
}

/// Ends a transaction: commits it when `result` is `Ok`, and rolls it back
/// when it isn't.
pub(crate) async fn finish<T>(tx: Tx, result: Result<T>) -> Result<T> {
	match result {
		Ok(value) => {
			tx.commit().await?;
			Ok(value)
		}
		Err(error) => {
			tx.rollback().await?;
			Err(error)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn devices_are_named_from_the_user_agent() {
		let device = |agent: Option<&str>| {
			RequestInfo {
				ip: None,
				user_agent: agent.map(Into::into),
				..RequestInfo::default()
			}
			.device()
		};

		assert_eq!(
			device(Some(
				"Mozilla/5.0 (Macintosh; Intel Mac OS X 14.5; rv:131.0) Gecko/20100101 \
				 Firefox/131.0"
			)),
			"Firefox on macOS"
		);
		assert_eq!(
			device(Some(
				"Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 \
				 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1"
			)),
			"Safari on iOS"
		);
		assert_eq!(device(Some("curl/8.0")), "Unknown device");
		assert_eq!(device(Some("Windows")), "Windows");
		assert_eq!(device(None), "Unknown device");
	}

	#[test]
	fn request_details_are_bounded() {
		let request = RequestInfo {
			ip: Some("203.0.113.9".parse().unwrap()),
			user_agent: Some("a".repeat(600)),
			..RequestInfo::default()
		};

		assert_eq!(request.ip_text().as_deref(), Some("203.0.113.9"));
		assert_eq!(request.user_agent_text().unwrap().len(), 512);
	}

	#[test]
	fn the_audit_trail_keeps_the_exact_address() {
		let request = RequestInfo {
			ip: Some("2001:db8:1:2::1".parse().unwrap()),
			..RequestInfo::default()
		};

		assert_eq!(request.ip_text().as_deref(), Some("2001:db8:1:2::1"));
	}

	#[test]
	fn limits_count_the_addresses_one_network_covers() {
		let limit = |ip: &str| {
			RequestInfo {
				ip: Some(ip.parse().unwrap()),
				..RequestInfo::default()
			}
			.limit_ip_text()
		};

		assert_eq!(limit("203.0.113.9").as_deref(), Some("203.0.113.9"));
		// An IPv4 address written as IPv6 is that address.
		assert_eq!(limit("::ffff:203.0.113.9").as_deref(), Some("203.0.113.9"));
		// Every address in one /64 is one source.
		assert_eq!(
			limit("2001:db8:1:2:aaaa::1").as_deref(),
			Some("2001:db8:1:2::/64")
		);
		assert_eq!(limit("2001:db8:1:2:bbbb::9"), limit("2001:db8:1:2::1"));
		assert_eq!(RequestInfo::default().limit_ip_text(), None);
	}

	#[test]
	fn an_apps_device_name_wins_and_is_bounded() {
		let named = |name: &str| {
			RequestInfo {
				user_agent: Some("Firefox/131.0".into()),
				device_name: Some(name.into()),
				..RequestInfo::default()
			}
			.device()
		};

		assert_eq!(named("  Ada's iPhone "), "Ada's iPhone");
		assert_eq!(named("   "), "Firefox");
		assert_eq!(named(&"é".repeat(300)).chars().count(), 100);
	}
}
