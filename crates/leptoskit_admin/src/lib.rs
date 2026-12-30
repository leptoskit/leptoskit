//! <!-- {=adminSummary|trim|linePrefix:"//! ":true} -->
//!
//! Deployable admin web application for a leptoskit site covering product analytics,
//! messaging, infrastructure status, accounts, organizations, and interactive guides,
//! signed in through your site's `leptoskit_idp` with the `admin` role.
//!
//! <!-- {/adminSummary} -->
//!
//! One admin web app for a leptoskit site: its analytics, its
//! infrastructure, its accounts, and lessons, signed in through the site's
//! own sign-in.
//!
//! The admin is its own deployable web app. People sign in on the main
//! site, which must run `leptoskit_idp` and register the admin as a
//! first-party app, and only accounts the main site gives the `admin` role
//! get in. Infrastructure actions run through the deploy console's control
//! [`Service`], recorded under the signed-in admin's name. With
//! [`MainSite::operate`], the Users area acts on the main site's accounts as
//! one of its operators, with the signed-in admin's own access token.
//!
//! ```no_run
//! # async fn run(service: leptoskit_deploy_console::control::Service) -> Result<(), Box<dyn std::error::Error>> {
//! use leptoskit_admin::Admin;
//! use leptoskit_admin::MainSite;
//!
//! let admin = Admin::builder("Notes")
//! 	.origin("https://admin.notes.example")
//! 	.main_site(MainSite::new(
//! 		"https://notes.example",
//! 		std::env::var("ADMIN_CLIENT_ID")?,
//! 		std::env::var("ADMIN_CLIENT_SECRET")?,
//! 	))
//! 	.keys(leptoskit_auth::Keys::from_env("LEPTOSKIT_ADMIN_KEYS")?)
//! 	.data_dir("/var/lib/notes-admin")
//! 	.control(service)
//! 	.build()
//! 	.await?;
//! let listener = tokio::net::TcpListener::bind("127.0.0.1:4801").await?;
//! axum::serve(listener, admin.router()).await?;
//! # Ok(())
//! # }
//! ```

mod access;
mod analytics;
mod client;
mod fresh;
mod infra;
mod learn;
mod live;
mod notifications;

mod server;
mod signin;
mod users;

use std::path::PathBuf;
use std::sync::Arc;

pub use fresh::FRESH_SIGN_IN;
pub use leptoskit_admin_pages::BASE;
pub use leptoskit_admin_pages::Environment;
use leptoskit_admin_pages::components;
pub use leptoskit_admin_pages::model::UnknownEnvironment;
use leptoskit_admin_pages::style;
use leptoskit_admin_pages::workings;
use leptoskit_auth::Auth;
use leptoskit_auth::Keys;
use leptoskit_auth::Provider;
use leptoskit_auth::ProviderFuture;
use leptoskit_auth::ProviderHttp;
use leptoskit_auth::ProviderRequest;
use leptoskit_auth::SignedIn;
use leptoskit_db::Db;
use leptoskit_deploy_console::control::Service;

/// Whether this build of the admin carries the pages' client, which the
/// release workflow builds in. A build from a checkout doesn't, and needs
/// [`AdminBuilder::client_dir`] for its pages to respond in the browser.
#[must_use]
pub fn has_embedded_client() -> bool {
	client::Client::is_embedded()
}

/// The admin's colour custom properties as one stylesheet fragment, so a
/// page beside the admin, such as the main site's sign-in, can wear the
/// same paper, ink, ember, and mint without copying the values.
///
/// It defines every `--admin-*` property once for the light appearance on
/// `:root`, and once for the dark one, following leptoskit's own rule: the
/// device's `prefers-color-scheme` setting applies unless the root element
/// carries `data-lk-appearance="light"` or `data-lk-appearance="dark"`,
/// which wins either way. It also sets `color-scheme` to match, so native
/// controls follow.
///
/// Only the custom properties are shared. The admin's component classes stay
/// private, so they can change without breaking a page that reads the tokens.
pub use style::tokens_css as theme_css;

/// The main site the admin signs people in through.
#[derive(Clone)]
pub struct MainSite {
	issuer: String,
	client_id: String,
	client_secret: String,
	name: Option<String>,
	operate: bool,
}

impl MainSite {
	/// The main site at `issuer` (its origin, such as
	/// `https://notes.example`), and the client ID and secret it gave the
	/// admin when you registered it with `leptoskit auth idp client add`.
	pub fn new(
		issuer: impl Into<String>,
		client_id: impl Into<String>,
		client_secret: impl Into<String>,
	) -> Self {
		Self {
			issuer: issuer.into(),
			client_id: client_id.into(),
			client_secret: client_secret.into(),
			name: None,
			operate: false,
		}
	}

	/// The name on the sign-in button, **Continue with <name>**. The app's
	/// name by default.
	#[must_use]
	pub fn name(mut self, name: impl Into<String>) -> Self {
		self.name = Some(name.into());
		self
	}

	/// Asks the main site for the `operate` scope too, which the admin's
	/// Users area needs to look people up and act on their accounts there,
	/// with the signed-in admin's own access token. Register the admin with
	/// it first (`--scopes openid,email,profile,roles,operate`): a main site
	/// that didn't refuses the sign-in. Off by default, and the Users area
	/// then explains how to turn it on.
	#[must_use]
	pub fn operate(mut self, operate: bool) -> Self {
		self.operate = operate;
		self
	}

	/// The main site's origin.
	#[must_use]
	pub fn issuer(&self) -> &str {
		&self.issuer
	}
}

impl std::fmt::Debug for MainSite {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("MainSite")
			.field("issuer", &self.issuer)
			.field("client_id", &self.client_id)
			.field("name", &self.name)
			.field("operate", &self.operate)
			.finish_non_exhaustive()
	}
}

/// The main site's analytics service, which the Analytics area reads.
///
/// The admin is its own app, so it calls the service the way the main
/// site's server does: at the service's private URL, signed with the
/// service's token (`LEPTOSKIT_SERVICE_ANALYTICS_TOKEN` on the main site),
/// as the caller the service knows as the app. Only the admin's server
/// holds the token; pages never see it.
#[derive(Clone)]
pub struct AnalyticsService {
	url: String,
	token: String,
}

impl AnalyticsService {
	/// The service at `url`, its private origin (such as
	/// `http://127.0.0.1:3110`), signed with `token`.
	pub fn new(url: impl Into<String>, token: impl Into<String>) -> Self {
		Self {
			url: url.into().trim_end_matches('/').to_owned(),
			token: token.into(),
		}
	}

	/// The service as the main site's server is told about it:
	/// `LEPTOSKIT_SERVICE_ANALYTICS_URL` and
	/// `LEPTOSKIT_SERVICE_ANALYTICS_TOKEN`. `None` unless both are set.
	#[must_use]
	pub fn from_env() -> Option<Self> {
		let read = |name: &str| {
			std::env::var(name)
				.ok()
				.filter(|value| !value.trim().is_empty())
		};
		Some(Self::new(
			read("LEPTOSKIT_SERVICE_ANALYTICS_URL")?,
			read("LEPTOSKIT_SERVICE_ANALYTICS_TOKEN")?,
		))
	}

	/// The service's origin.
	#[must_use]
	pub fn url(&self) -> &str {
		&self.url
	}
}

impl std::fmt::Debug for AnalyticsService {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("AnalyticsService")
			.field("url", &self.url)
			.finish_non_exhaustive()
	}
}

/// The main site's notifications service, which the Messaging area reads.
///
/// The admin calls it the way the main site's server does: at the
/// service's private URL, signed with the service's token
/// (`LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN` on the main site), as the
/// caller the service knows as the app. Only the admin's server holds the
/// token; pages never see it. With it the admin can send to anyone the
/// service knows, so the admin decides who may do what with
/// [`NotificationRoles`].
#[derive(Clone)]
pub struct NotificationsService {
	url: String,
	token: String,
}

impl NotificationsService {
	/// The service at `url`, its private origin (such as
	/// `http://127.0.0.1:3120`), signed with `token`.
	pub fn new(url: impl Into<String>, token: impl Into<String>) -> Self {
		Self {
			url: url.into().trim_end_matches('/').to_owned(),
			token: token.into(),
		}
	}

	/// The service as the main site's server is told about it:
	/// `LEPTOSKIT_SERVICE_NOTIFICATIONS_URL` and
	/// `LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN`. `None` unless both are set.
	#[must_use]
	pub fn from_env() -> Option<Self> {
		let read = |name: &str| {
			std::env::var(name)
				.ok()
				.filter(|value| !value.trim().is_empty())
		};
		Some(Self::new(
			read("LEPTOSKIT_SERVICE_NOTIFICATIONS_URL")?,
			read("LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN")?,
		))
	}

	/// The service's origin.
	#[must_use]
	pub fn url(&self) -> &str {
		&self.url
	}
}

impl std::fmt::Debug for NotificationsService {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("NotificationsService")
			.field("url", &self.url)
			.finish_non_exhaustive()
	}
}

/// What an admin may do with notifications. Each is checked on the admin's
/// server, after the sign-in gate, against the roles the main site
/// released for the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationCapability {
	/// See what was sent, to whom, and how it went.
	Read,
	/// Write drafts, preview them, estimate an audience, and test on your
	/// own device.
	Compose,
	/// Send, schedule, and cancel. A test still goes only to the admin's
	/// own devices.
	Send,
	/// Send to everyone (or everyone except some people), or to an audience
	/// larger than [`NotificationRoles::broadcast_over`]. It needs
	/// [`NotificationCapability::Send`] as well.
	Broadcast,
}

/// Who a send is for, as far as the roles it needs go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendAudience {
	/// Everyone the service knows, or everyone but the people a condition
	/// leaves out: a broadcast whatever it counts to.
	Everyone,
	/// An audience of this many people: a topic, a condition, or named
	/// people, counted before the send.
	People(u64),
}

/// The roles each [`NotificationCapability`] needs, any one of which will
/// do. Set them with [`AdminBuilder::notification_roles`].
///
/// By default the admin roles ([`AdminBuilder::roles`]) may read, compose,
/// and send, and broadcasting needs `notifications.broadcast`, a role the
/// main site gives nobody until you decide who should have it. A list
/// narrows within the admin roles: someone needs an admin role to get in at
/// all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationRoles {
	read: Option<Vec<String>>,
	compose: Option<Vec<String>>,
	send: Option<Vec<String>>,
	broadcast: Vec<String>,
	broadcast_over: u64,
}

impl Default for NotificationRoles {
	fn default() -> Self {
		Self {
			read: None,
			compose: None,
			send: None,
			broadcast: vec![Self::BROADCAST.to_owned()],
			broadcast_over: Self::BROADCAST_OVER,
		}
	}
}

impl NotificationRoles {
	/// The role broadcasting needs by default.
	pub const BROADCAST: &'static str = "notifications.broadcast";
	/// The largest audience a send needs no broadcast role for, by default.
	pub const BROADCAST_OVER: u64 = 10_000;

	/// The roles that may see notifications. The admin roles by default.
	#[must_use]
	pub fn read<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
		self.read = Some(roles.into_iter().map(Into::into).collect());
		self
	}

	/// The roles that may write drafts and test them on their own device.
	/// The admin roles by default.
	#[must_use]
	pub fn compose<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
		self.compose = Some(roles.into_iter().map(Into::into).collect());
		self
	}

	/// The roles that may send, schedule, and cancel. The admin roles by
	/// default.
	#[must_use]
	pub fn send<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
		self.send = Some(roles.into_iter().map(Into::into).collect());
		self
	}

	/// The roles that may send to everyone, or to more people than
	/// [`NotificationRoles::broadcast_over`]: `notifications.broadcast` by
	/// default. An empty list lets nobody.
	#[must_use]
	pub fn broadcast<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
		self.broadcast = roles.into_iter().map(Into::into).collect();
		self
	}

	/// The largest audience a send needs no broadcast role for: 10,000 by
	/// default.
	#[must_use]
	pub fn broadcast_over(mut self, people: u64) -> Self {
		self.broadcast_over = people;
		self
	}

	/// What sending to `audience` needs: [`NotificationCapability::Broadcast`]
	/// for everyone or for more than [`NotificationRoles::broadcast_over`]
	/// people, and [`NotificationCapability::Send`] otherwise.
	#[must_use]
	pub fn needed_to_send(&self, audience: SendAudience) -> NotificationCapability {
		match audience {
			SendAudience::People(people) if people <= self.broadcast_over => {
				NotificationCapability::Send
			}

			_ => NotificationCapability::Broadcast,
		}
	}

	/// Whether someone holding `held` may do `capability`, when the admin
	/// roles are `admin_roles`: a list left unset is the admin roles, and
	/// broadcasting needs the send roles too.
	#[must_use]
	pub fn allows<S: AsRef<str>>(
		&self,
		admin_roles: &[String],
		held: &[S],
		capability: NotificationCapability,
	) -> bool {
		let any = |roles: &[String]| {
			held.iter()
				.any(|role| roles.iter().any(|allowed| allowed == role.as_ref()))
		};
		let list = |roles: &Option<Vec<String>>| any(roles.as_deref().unwrap_or(admin_roles));

		match capability {
			NotificationCapability::Read => list(&self.read),
			NotificationCapability::Compose => list(&self.compose),
			NotificationCapability::Send => list(&self.send),
			NotificationCapability::Broadcast => list(&self.send) && any(&self.broadcast),
		}
	}
}

/// Who a signed-in admin is at the main site, as the admin's server knows
/// them: what [`AdminBuilder::notification_person`] maps to a person the
/// notifications service knows.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MainSiteAccount {
	/// Their account's id at the main site: the subject of the ID token it
	/// signed them in with.
	pub subject: String,
	/// Their email there, when it released one.
	pub email: Option<String>,
	/// Their name there, when it released one.
	pub name: Option<String>,
}

/// How the admin finds the notifications service's person for a signed-in
/// admin, for a test on their own devices.
type PersonOf = Arc<dyn Fn(&MainSiteAccount) -> Option<uuid::Uuid> + Send + Sync>;

/// The default: the person whose id is the admin's main-site account id.
fn same_id(account: &MainSiteAccount) -> Option<uuid::Uuid> {
	account.subject.parse().ok()
}

/// Why the admin couldn't start or answer.
#[derive(Clone, Debug, thiserror::Error)]
pub enum AdminError {
	/// Something it needs wasn't set, or was set wrong.
	#[error("{0}")]
	Config(String),
	/// Its database refused.
	#[error("the admin's database: {0}")]
	Database(String),
	/// A file it reads or writes.
	#[error("{0}")]
	Io(String),
	/// A request it can't act on.
	#[error("{0}")]
	Invalid(String),
}

impl AdminError {
	pub(crate) fn database(error: impl std::fmt::Display) -> Self {
		Self::Database(error.to_string())
	}
}

/// Sends the admin's requests to the main site through an embedder's
/// transport, for tests and for a main site in the same process.
#[derive(Clone)]
struct SharedHttp(Arc<dyn ProviderHttp>);

impl ProviderHttp for SharedHttp {
	fn send(&self, request: ProviderRequest) -> ProviderFuture<'_> {
		self.0.send(request)
	}
}

/// Sets up an [`Admin`].
pub struct AdminBuilder {
	app_name: String,
	origin: Option<String>,
	main_site: Option<MainSite>,
	roles: Vec<String>,
	environment: Environment,
	keys: Option<Keys>,
	data_dir: Option<PathBuf>,
	db: Option<Db>,
	control: Option<Service>,
	analytics: Option<AnalyticsService>,
	notifications: Option<NotificationsService>,
	notification_roles: NotificationRoles,
	notification_person: PersonOf,
	simulated_infrastructure: bool,
	http: Option<SharedHttp>,
	client_dir: Option<PathBuf>,
	embedded_client: bool,
}

impl AdminBuilder {
	/// The admin's own public origin, such as `https://admin.notes.example`.
	/// The main site sends people back here after they sign in.
	#[must_use]
	pub fn origin(mut self, origin: impl Into<String>) -> Self {
		self.origin = Some(origin.into().trim_end_matches('/').to_owned());
		self
	}

	/// The main site people sign in through.
	#[must_use]
	pub fn main_site(mut self, main_site: MainSite) -> Self {
		self.main_site = Some(main_site);
		self
	}

	/// The roles that let someone in, any one of which will do: `["admin"]`
	/// by default. The main site's `Roles` hook decides who has them.
	#[must_use]
	pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
		self.roles = roles.into_iter().map(Into::into).collect();
		self
	}

	/// Which environment this admin acts on: production by default.
	#[must_use]
	pub fn environment(mut self, environment: Environment) -> Self {
		self.environment = environment;
		self
	}

	/// The keys that sign the admin's own sessions, as
	/// [`Keys::from_env`] reads them.
	#[must_use]
	pub fn keys(mut self, keys: Keys) -> Self {
		self.keys = Some(keys);
		self
	}

	/// Where the admin keeps its database: sessions, the roles the main
	/// site released, and each admin's preferences. Nothing else.
	#[must_use]
	pub fn data_dir(mut self, path: impl Into<PathBuf>) -> Self {
		self.data_dir = Some(path.into());
		self
	}

	/// The admin's database, instead of one in [`AdminBuilder::data_dir`].
	/// Its tables must already exist.
	#[must_use]
	pub fn database(mut self, db: Db) -> Self {
		self.db = Some(db);
		self
	}

	/// The deploy console's control service, whose projects the
	/// Infrastructure area shows and acts on. Run its worker yourself, as
	/// `lk admin serve` does.
	#[must_use]
	pub fn control(mut self, service: Service) -> Self {
		self.control = Some(service);
		self
	}

	/// The main site's analytics service, which the Analytics area reads
	/// and saves insights to. Without it, every Analytics screen says how
	/// to connect one.
	#[must_use]
	pub fn analytics(mut self, service: AnalyticsService) -> Self {
		self.analytics = Some(service);
		self
	}

	/// The main site's notifications service, which the Messaging area
	/// reads. Without it, the Notifications page says how to connect one.
	#[must_use]
	pub fn notifications(mut self, service: NotificationsService) -> Self {
		self.notifications = Some(service);
		self
	}

	/// Who may read, compose, send, and broadcast notifications. See
	/// [`NotificationRoles`] for the defaults.
	#[must_use]
	pub fn notification_roles(mut self, roles: NotificationRoles) -> Self {
		self.notification_roles = roles;
		self
	}

	/// Who the notifications service knows a signed-in admin as, for a test
	/// on their own devices: the person `person` answers for their
	/// main-site account, or nobody.
	///
	/// By default it's the person whose id is their main-site account id,
	/// which holds when your app names people in the service by their
	/// account ids, as a server forwarding its signed-in people does. Map
	/// them here when it names them otherwise:
	///
	/// ```no_run
	/// # fn person_by_email(email: &str) -> Option<uuid::Uuid> { None }
	/// # let builder = leptoskit_admin::Admin::builder("Notes");
	/// let builder = builder.notification_person(|account| person_by_email(account.email.as_deref()?));
	/// ```
	#[must_use]
	pub fn notification_person(
		mut self,
		person: impl Fn(&MainSiteAccount) -> Option<uuid::Uuid> + Send + Sync + 'static,
	) -> Self {
		self.notification_person = Arc::new(person);
		self
	}

	/// Says that the control service's worker runs against a stand-in
	/// cloud, as `admin_demo`'s simulated executor does, rather than real
	/// providers. Every screen then shows **Simulated** beside the
	/// environment pill, Overview and Changes say no provider is contacted,
	/// and plan and apply confirmations say they act on the stand-in.
	///
	/// Off by default, so a production admin never claims its actions are
	/// pretend. Only turn it on when the executor really is simulated.
	#[must_use]
	pub fn simulated_infrastructure(mut self, simulated: bool) -> Self {
		self.simulated_infrastructure = simulated;
		self
	}

	/// How the admin reaches the main site, instead of the network: for
	/// tests, and for a main site served from the same process.
	#[must_use]
	pub fn provider_http(mut self, http: impl ProviderHttp) -> Self {
		self.http = Some(SharedHttp(Arc::new(http)));
		self
	}

	/// Where `leptoskit build --release --platform web` wrote the admin's
	/// pages for the browser, run in `crates/leptoskit_admin_pages`: the
	/// directory that holds `pkg/`. With it, the pages the admin has moved
	/// to Wasm answer presses and keys in the browser. Without it, they
	/// render and stay as the server drew them.
	#[must_use]
	pub fn client_dir(mut self, path: impl Into<PathBuf>) -> Self {
		self.client_dir = Some(path.into());
		self
	}

	/// Serves the pages' client built into this binary, when it has one
	/// (see [`has_embedded_client`]) and no [`client_dir`](Self::client_dir)
	/// is given. `leptoskit-admin` asks for it; a binary built from a
	/// checkout has none, and its pages render as without a client.
	#[must_use]
	pub fn embedded_client(mut self) -> Self {
		self.embedded_client = true;
		self
	}

	/// Opens the database and sets up sign-in.
	///
	/// # Errors
	///
	/// When the origin, main site, or keys are missing, a role list is
	/// empty, or the database can't be opened or brought up to date.
	pub async fn build(self) -> Result<Admin, AdminError> {
		let origin = self
			.origin
			.ok_or_else(|| AdminError::Config("set the admin's origin with `.origin(…)`".into()))?;
		let main_site = self.main_site.ok_or_else(|| {
			AdminError::Config(
				"set the main site with `.main_site(MainSite::new(issuer, client_id, secret))`"
					.into(),
			)
		})?;
		let keys = self.keys.ok_or_else(|| {
			AdminError::Config("set the session keys with `.keys(Keys::from_env(…)?)`".into())
		})?;

		if self.roles.is_empty() {
			return Err(AdminError::Config(
				"`.roles(…)` needs at least one role, or no one could sign in".into(),
			));
		}

		let db = match (self.db, &self.data_dir) {
			(Some(db), _) => db,
			(None, Some(directory)) => {
				std::fs::create_dir_all(directory).map_err(|error| {
					AdminError::Io(format!("can't create {}: {error}", directory.display()))
				})?;
				let path = directory.join("admin.sqlite3");
				let db = Db::connect(&format!("sqlite://{}?mode=rwc", path.display()))
					.await
					.map_err(AdminError::database)?;
				access::migrate(&db, &directory.join("admin.schema.json")).await?;
				db
			}
			(None, None) => {
				return Err(AdminError::Config(
					"set where the admin keeps its sessions with `.data_dir(…)`".into(),
				));
			}
		};

		let button = main_site
			.name
			.clone()
			.unwrap_or_else(|| self.app_name.clone());
		let provider = Provider::oidc(
			access::PROVIDER,
			&button,
			&main_site.issuer,
			&main_site.client_id,
			Some(main_site.client_secret.clone()),
		)
		.map_err(|error| AdminError::Config(error.to_string()))?
		.userinfo(true)
		// Each session is dated by when its owner last signed in at the main
		// site, so a dangerous action can ask for a fresh sign-in there.
		.trust_auth_time(true);
		// The Users area calls the main site with the admin's own token, so
		// it keeps the token, sealed, beside the session.
		let provider = if main_site.operate {
			provider
				.scopes(["openid", "email", "profile", "roles", "operate"])
				.store_tokens(true)
		} else {
			provider.scopes(["openid", "email", "profile", "roles"])
		};

		let mut auth = Auth::builder(&db, keys)
			.app_name(format!("{} admin", self.app_name))
			.origin(&origin)
			.mailer(leptoskit_auth::Mailbox::new())
			.provider(provider)
			.gate(access::AdminGate {
				roles: self.roles.clone(),
			})
			.roles::<access::AdminRoles>()
			.sign_in_methods([format!("oidc:{}", access::PROVIDER)]);

		let main_site_http: Arc<dyn ProviderHttp> = match &self.http {
			Some(http) => Arc::new(http.clone()),
			None => Arc::new(users::Network::new()),
		};

		if let Some(http) = self.http {
			auth = auth.provider_http(http);
		}

		let auth = auth
			.build()
			.map_err(|error| AdminError::Config(error.to_string()))?;

		let client = match &self.client_dir {
			Some(directory) => client::Client::load(directory)?,

			None if self.embedded_client => {
				client::Client::embedded()?.unwrap_or_else(client::Client::absent)
			}

			None => client::Client::absent(),
		};

		Ok(Admin(Arc::new(Inner {
			app_name: self.app_name,
			origin,
			main_site,
			button,
			roles: self.roles,
			environment: self.environment,
			db,
			auth,
			control: self.control,
			analytics: self.analytics.map(analytics::Connection::new),
			notifications: self.notifications.map(notifications::Connection::new),
			notification_roles: self.notification_roles,
			notification_person: self.notification_person,
			simulated_infrastructure: self.simulated_infrastructure,
			client,
			main_site_http,
		})))
	}
}

/// A built admin: hand [`Admin::router`] to your server.
#[derive(Clone)]
pub struct Admin(Arc<Inner>);

pub(crate) struct Inner {
	pub app_name: String,
	pub origin: String,
	pub main_site: MainSite,
	/// The name on the sign-in button.
	pub button: String,
	pub roles: Vec<String>,
	pub environment: Environment,
	pub db: Db,
	pub auth: Auth,
	pub control: Option<Service>,
	pub analytics: Option<analytics::Connection>,
	pub notifications: Option<notifications::Connection>,
	/// Who may do what with notifications.
	pub notification_roles: NotificationRoles,
	/// Who the notifications service knows a signed-in admin as.
	pub notification_person: PersonOf,
	/// Whether infrastructure actions run against a stand-in cloud.
	pub simulated_infrastructure: bool,
	/// The pages' browser half.
	pub client: client::Client,
	/// How the Users area reaches the main site's operator routes.
	pub main_site_http: Arc<dyn ProviderHttp>,
}

impl Admin {
	/// Starts an admin for the app called `app_name`.
	pub fn builder(app_name: impl Into<String>) -> AdminBuilder {
		AdminBuilder {
			app_name: app_name.into(),
			origin: None,
			main_site: None,
			roles: vec!["admin".to_owned()],
			environment: Environment::default(),
			keys: None,
			data_dir: None,
			db: None,
			control: None,
			analytics: None,
			notifications: None,
			notification_roles: NotificationRoles::default(),
			notification_person: Arc::new(same_id),
			simulated_infrastructure: false,
			http: None,
			client_dir: None,
			embedded_client: false,
		}
	}

	/// Every page and endpoint: the admin under [`BASE`], sign-in under
	/// `/auth`, and `/` sending people to the admin.
	pub fn router(&self) -> axum::Router {
		server::router(self.clone())
	}

	/// Whether someone holding `roles` may do `capability` with
	/// notifications, by this admin's [`NotificationRoles`].
	#[must_use]
	pub fn may<S: AsRef<str>>(&self, roles: &[S], capability: NotificationCapability) -> bool {
		self.0
			.notification_roles
			.allows(&self.0.roles, roles, capability)
	}

	/// The admin's sign-in, for embedders that add their own routes.
	#[must_use]
	pub fn auth(&self) -> &Auth {
		&self.0.auth
	}

	/// Whether `me` signed in at the main site within `within`, such as
	/// [`FRESH_SIGN_IN`]: the question to ask before a dangerous action,
	/// such as a broadcast. Every admin session is dated by when its owner
	/// last authenticated at the main site (its ID token's `auth_time`),
	/// not by when they came back to the admin, so an admin who was already
	/// signed in there days ago isn't fresh. When they aren't, send them to
	/// [`Admin::fresh_sign_in_path`].
	///
	/// ```ignore
	/// if !admin.signed_in_within(&me, leptoskit_admin::FRESH_SIGN_IN) {
	/// 	// `here` is the admin page they were on, such as the composer.
	/// 	let again = admin.fresh_sign_in_path(&here).ok_or(NotAnAdminPage)?;
	/// 	return Ok(Redirect::to(&again).into_response());
	/// }
	/// ```
	#[must_use]
	pub fn signed_in_within(&self, me: &SignedIn, within: std::time::Duration) -> bool {
		me.authenticated_within(within)
	}

	/// The admin's own path that asks the main site for a fresh sign-in, at
	/// most [`FRESH_SIGN_IN`] old (with `prompt=login`), then comes back to
	/// `return_to`: `{BASE}/sign-in/fresh?return_to=…`. Send the browser
	/// there with a link or a redirect from one of the admin's pages: the
	/// route starts a sign-in only for a signed-in admin, and refuses a
	/// request from another site with 403. `None` when `return_to` isn't a
	/// page of this admin: a path under [`BASE`], in plain ASCII, without
	/// `..`, `//`, or `\`. The route checks it again, so a hand-made link
	/// can't send anyone elsewhere either.
	#[must_use]
	pub fn fresh_sign_in_path(&self, return_to: &str) -> Option<String> {
		fresh::path(return_to)
	}

	pub(crate) fn inner(&self) -> &Inner {
		&self.0
	}
}

impl std::fmt::Debug for Admin {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Admin")
			.field("app_name", &self.0.app_name)
			.field("origin", &self.0.origin)
			.field("main_site", &self.0.main_site)
			.field("roles", &self.0.roles)
			.field("notification_roles", &self.0.notification_roles)
			.field("simulated_infrastructure", &self.0.simulated_infrastructure)
			.finish_non_exhaustive()
	}
}
