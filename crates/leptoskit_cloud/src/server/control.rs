//! The control plane's routes: the operations, the live socket, sign-in,
//! the device flow, the OpenAPI document, and what the CLI needs to find
//! its client.

use std::sync::Arc;

use leptoskit_auth::Auth;
use leptoskit_auth::Keys;
use leptoskit_auth::Mail;
use leptoskit_auth::MailFuture;
use leptoskit_auth::Mailbox;
use leptoskit_auth::Mailer;
use leptoskit_auth::Provider;
use leptoskit_auth::SolanaOptions;
use leptoskit_axum::axum::Router;
use leptoskit_axum::axum::body::Bytes;
use leptoskit_axum::axum::http::HeaderMap;
use leptoskit_axum::axum::http::HeaderValue;
use leptoskit_axum::axum::http::StatusCode;
use leptoskit_axum::axum::http::header;
use leptoskit_axum::axum::response::IntoResponse as _;
use leptoskit_axum::axum::response::Response;
use leptoskit_axum::axum::routing::get;
use leptoskit_axum::axum::routing::post;
use leptoskit_db::Db;
use leptoskit_idp::ClientAuth;
use leptoskit_idp::GrantType;
use leptoskit_idp::Idp;
use leptoskit_idp::NewClientSpec;
use leptoskit_rpc::server::Live;
use leptoskit_rpc::server::Server;
use leptoskit_rpc::spec::SpecOptions;
use serde::Serialize;
use sha2::Digest as _;

use super::Services;
use super::Shipping;
use super::ShippingSettings;
use super::disabling::Disabling;
use super::identity::CloudIdentify;
use super::images::Images;
use super::jobs;
use super::jobs::Swept;
use super::leaving::Leaving;
use super::merging::Merging;
use super::storage::ObjectStore;
use super::storage::StorageConfig;
use crate::OAuthScope;
use crate::access::Role;
use crate::pricing::Catalogue;

/// The name the CLI's OAuth client is registered under, and found by.
pub const CLI_CLIENT_NAME: &str = "LeptosKit CLI";

/// The scopes the CLI asks for: who the person is, and the cloud's
/// operations. The device flow gives it a refresh token as well, to stay
/// signed in.
pub const CLI_SCOPES: [&str; 3] = ["openid", "email", "cloud"];

/// Where projects run when `create_project` names no region.
pub const DEFAULT_REGION: &str = "eu-central";

/// Where the CLI learns its client ID and scopes before it starts the
/// device flow.
pub const DISCOVERY_PATH: &str = "/.well-known/leptoskit-cloud";

/// Where the operations are served.
pub const RPC_PATH: &str = "/rpc";

/// A mailer that can be shared: by `leptoskit_auth` for codes, and by the
/// control plane for invitations.
#[derive(Clone)]
pub struct SharedMailer(Arc<dyn Mailer>);

impl SharedMailer {
	/// Shares `mailer`.
	pub fn new(mailer: impl Mailer) -> Self {
		Self(Arc::new(mailer))
	}
}

impl Mailer for SharedMailer {
	fn send(&self, mail: Mail) -> MailFuture<'_> {
		self.0.send(mail)
	}
}

impl std::fmt::Debug for SharedMailer {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str("SharedMailer")
	}
}

/// A third-party sign-in's OAuth app: its client ID and secret. Its `Debug`
/// never shows the secret.
#[derive(Clone)]
pub struct OAuthApp {
	pub client_id: String,
	pub client_secret: String,
}

impl std::fmt::Debug for OAuthApp {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("OAuthApp")
			.field("client_id", &self.client_id)
			.field("client_secret", &"[redacted]")
			.finish()
	}
}

/// Development mode: `POST /auth/dev/sign-in` signs anyone in without a
/// code, and `GET /_leptoskit/mail` lists every email `mailbox` kept,
/// sign-in codes and invitations alike. Only debug builds have it.
#[derive(Clone, Debug)]
pub struct DevMode {
	/// The mailbox the control plane's mailer keeps mail in.
	pub mailbox: Mailbox,
}

/// How the control plane runs. Nothing secret has a default: the keys come
/// from the operator, and a sign-in provider is on only when its app is
/// given.
#[derive(Clone, Debug)]
pub struct ControlConfig {
	/// The public origin, such as `https://cloud.leptoskit.com`: what
	/// sessions, passkeys, wallet messages, and mail links name.
	pub origin: String,
	/// The keys sessions and codes are signed with.
	pub keys: Keys,
	/// The vault's master keys, newest first: each organisation's data key
	/// is wrapped by the newest, and any of them unwraps one. Never the
	/// sign-in keys.
	pub vault: Keys,
	/// How mail is sent.
	pub mailer: SharedMailer,
	/// What reads a custom domain's challenge record from DNS.
	pub resolver: super::dns::SharedResolver,
	/// What reaches apps' own `/auth/operator` routes, for the console's
	/// Users sections. `None` reaches them over HTTPS.
	pub apps: Option<super::users::SharedAppRoutes>,
	/// GitHub sign-in, when configured.
	pub github: Option<OAuthApp>,
	/// Google sign-in, when configured.
	pub google: Option<OAuthApp>,
	/// Where projects run when they don't say.
	pub default_region: String,
	/// Where source archives and logs are kept.
	pub storage: StorageConfig,
	/// The domain environments are served under, such as
	/// `apps.leptoskit.dev`: a production environment at
	/// `<project>-<organization>.<domain>`.
	pub apps_domain: String,
	/// The origin of the relay that gives reviews their public addresses, such
	/// as `https://relay.apps.leptoskit.dev`: a name under the domain the
	/// addresses are under. Without one nobody can share a review through this
	/// cloud.
	pub relay: Option<String>,
	/// A registry of the operator's to push built images to, such as
	/// `registry.example.com/leptoskit`: each project's under
	/// `<registry>/<organization id>/<project id>`. `None`, and the control
	/// plane stores them itself, in `storage`, and clusters pull them from
	/// `origin`.
	pub registry: Option<String>,
	/// The prices `preview_release` estimates with, when there are any.
	pub catalogue: Option<Catalogue>,
	/// `true` only to run without a price catalogue on purpose, for local
	/// development: nothing is priced, so nothing is capped or limited, and
	/// the operator has said so. Without a catalogue and without this, the
	/// control plane refuses to start, so a production deployment can't
	/// boot silently uncapped.
	pub allow_unpriced: bool,
	/// How payment is taken through Stripe. Without it nobody can start a
	/// Stripe subscription, and Stripe webhooks aren't listened for.
	pub payments: Option<super::payments::PaymentsConfig>,
	/// How payment is taken through on-chain Solana Subscriptions.
	pub solana_payments: Option<super::solana_payments::SolanaPaymentsConfig>,
	/// How often each kind of caller may ask.
	pub rate_limits: super::RateLimits,
	/// When `true`, rate limits are enforced across control-plane replicas
	/// using atomic fixed-window upserts in `rate_limit_windows` (with local
	/// in-memory short-circuiting once a replica exceeds the limit). Defaults
	/// to `false`, using the in-memory sharded throttle only.
	pub distributed_throttle: bool,
	/// The header a proxy in front of the control plane puts the client's
	/// address in, such as `x-real-ip`: one the proxy sets itself, whatever
	/// the client sent. Rate limits, sign-in's own included, count by it.
	/// `None` when clients connect directly, and the connection's address
	/// is used.
	pub client_ip_header: Option<String>,
	/// The headers an edge network in front of the control plane says
	/// where a request came from in, for the devices on the account page.
	/// `None` shows their address and no place.
	pub location_headers: Option<leptoskit_auth::EdgeHeaders>,
	/// Leases, addresses, retention, and the storage cap.
	pub shipping: ShippingSettings,
	/// When `true`, new accounts cannot create personal or team organisations
	/// until admitted by an operator, a redeemed invite code, or an accepted
	/// organisation invitation.
	pub invite_only: bool,
	/// The trial every new personal organisation starts with: a grant of a
	/// catalogue plan for some days, unless the invite its owner redeems
	/// carries its own plan. `None` starts everyone on the plan everyone
	/// starts on.
	pub trial: Option<super::plans::Trial>,
	/// Tracked control-plane environment variables (`name -> value`) used to
	/// detect changes across restarts and email all cloud operators with a
	/// warning. Leave empty to skip startup environment-change monitoring.
	pub environment_variables: super::EnvironmentSnapshot,
	/// Development mode, in debug builds only.
	pub dev: Option<DevMode>,
}

/// Why the control plane didn't start.
#[derive(Debug, thiserror::Error)]
pub enum ControlError {
	/// The configuration is wrong.
	#[error("{0}")]
	Config(String),
	/// `leptoskit_auth` refused its configuration.
	#[error("sign-in: {0}")]
	Auth(#[from] leptoskit_auth::AuthError),
	/// `leptoskit_idp` refused its configuration, or couldn't register the
	/// CLI's client.
	#[error("OAuth provider: {0}")]
	Idp(#[from] leptoskit_idp::IdpError),
	/// The OpenAPI document couldn't be collected.
	#[error("OpenAPI: {0}")]
	Spec(#[from] leptoskit_rpc::spec::SpecError),
	/// The live socket couldn't start.
	#[error("live: {0}")]
	Live(String),
	/// A startup database query failed.
	#[error("database: {0}")]
	Db(#[from] leptoskit_db::DbError),
}

/// The control plane, built: its sign-in, its OAuth provider, and its
/// routes.
#[derive(Clone)]
pub struct Control {
	auth: Auth,
	idp: Idp,
	live: Live,
	router: Router,
	cli_client_id: String,
	services: Services,
	_sweeper: Arc<Option<Sweeper>>,
}

/// The sweeper's task, stopped when the last [`Control`] goes.
struct Sweeper(tokio::task::JoinHandle<()>);

impl Drop for Sweeper {
	fn drop(&mut self) {
		self.0.abort();
	}
}

impl std::fmt::Debug for Control {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Control")
			.field("cli_client_id", &self.cli_client_id)
			.finish_non_exhaustive()
	}
}

/// What [`DISCOVERY_PATH`] answers.
#[derive(Clone, Debug, Serialize)]
struct Discovery {
	cli_client_id: String,
	scope: String,
	rpc: &'static str,
}

impl Control {
	/// Builds sign-in and the OAuth provider over `db`, which must be
	/// migrated, registers the CLI's client unless it is, and starts the
	/// live socket.
	///
	/// # Errors
	///
	/// [`ControlError`] when the configuration is refused, or the database
	/// fails.
	#[expect(
		clippy::too_many_lines,
		reason = "initializes auth, IdP, RPC, Test MCP, and operator routes in one startup sequence"
	)]
	pub async fn start(db: &Db, config: ControlConfig) -> Result<Self, ControlError> {
		let origin = config.origin.trim_end_matches('/').to_owned();
		let auth = auth(db, &origin, &config)?;
		let idp = Idp::builder(db, &auth)
			.issuer(&origin)
			.scopes::<OAuthScope>()
			.build()?;
		let cli_client_id = cli_client(&idp).await?;
		check_apps_domain(&config.apps_domain)?;
		config.registry.as_deref().map(check_registry).transpose()?;
		check_catalogue(config.catalogue.as_ref(), config.allow_unpriced)?;
		check_trial(config.trial.as_ref(), config.catalogue.as_ref())?;

		check_payments(config.payments.as_ref(), config.catalogue.as_ref())?;
		check_solana_payments(config.solana_payments.as_ref(), config.catalogue.as_ref())?;
		let store = ObjectStore::new(&config.storage, &origin)
			.map_err(|error| ControlError::Config(error.to_string()))?;
		let jobs_notify = Arc::new(tokio::sync::Notify::new());
		let jobs_listener = {
			let notify = Arc::clone(&jobs_notify);
			db.listen_channel(jobs::JOBS_NOTIFY_CHANNEL, move |_payload| {
				notify.notify_waiters();
			})
			.await
			.map_err(|error| ControlError::Live(format!("jobs listener: {error}")))?
			.map(Arc::new)
		};

		let apps: super::users::SharedAppRoutes = match &config.apps {
			Some(apps) => Arc::clone(apps),
			None => {
				Arc::new(super::users::AppRoutesOverHttps::new().map_err(ControlError::Config)?)
			}
		};

		let services = Services::with_app_bridge(
			db,
			config.mailer.clone(),
			origin.clone(),
			config.default_region.clone(),
			config.invite_only,
			Shipping {
				redactions: store
					.secrets()
					.into_iter()
					.chain(config.payments.iter().flat_map(|payments| {
						let mut secrets = payments.provider.secrets();
						secrets.push(payments.webhook_secret.clone());
						secrets
					}))
					.chain(
						config
							.solana_payments
							.iter()
							.flat_map(super::solana_payments::SolanaPaymentsConfig::secrets),
					)
					.collect(),
				payments: config.payments.clone(),
				solana_payments: config.solana_payments.clone(),
				rates: config.rate_limits,
				throttle: Arc::default(),
				distributed_throttle: config.distributed_throttle,
				client_ip_header: config
					.client_ip_header
					.as_deref()
					.map(str::to_ascii_lowercase),
				vault: super::vault::Vault::new(config.vault.clone()),
				resolver: config.resolver.clone(),
				store: store.clone(),
				apps_domain: config.apps_domain.clone(),
				relay: config
					.relay
					.as_deref()
					.map(|relay| relay.trim_end_matches('/').to_owned()),
				images: Images::new(&origin, config.registry.as_deref(), &config.vault),
				catalogue: config.catalogue.clone(),
				trial: config.trial.clone(),
				settings: config.shipping,
				jobs: jobs_notify,
				_jobs_listener: jobs_listener,
			},
			Some((idp.clone(), Arc::clone(&apps))),
		);
		super::pricing::validate_saved(&services).await?;

		let users = super::users::Users::new(
			CloudIdentify::new(auth.clone(), services.clone(), cli_client_id.clone()),
			services.clone(),
			auth.clone(),
			idp.clone(),
			Arc::clone(&apps),
		);
		let test_mcp = super::test_mcp::TestMcp::new(
			CloudIdentify::new(auth.clone(), services.clone(), cli_client_id.clone()),
			services.clone(),
			idp.clone(),
			apps,
		);
		let identify = CloudIdentify::new(auth.clone(), services.clone(), cli_client_id.clone());
		let server = Server::new(db.clone()).identify(identify).guard(
			super::identity::DistributedThrottleGuard::new(services.clone()),
		);
		let live = server.live().origin(origin.clone());
		live.start()
			.await
			.map_err(|error| ControlError::Live(error.to_string()))?;
		let mut spec = SpecOptions::new("LeptosKit Cloud", env!("CARGO_PKG_VERSION"));
		spec.description = Some("The LeptosKit Cloud control plane.".to_owned());
		spec.servers = vec![origin.clone()];
		RPC_PATH.clone_into(&mut spec.path);
		let discovery = Discovery {
			cli_client_id: cli_client_id.clone(),
			scope: CLI_SCOPES.join(" "),
			rpc: RPC_PATH,
		};
		let (discovery_body, discovery_etag) = encode_discovery(&discovery)?;
		let mut router = Router::new()
			.merge(server.router())
			.merge(live.router())
			.merge(auth.router())
			.merge(idp.router())
			.merge(super::users::router(users))
			.merge(super::test_mcp::router(test_mcp))
			.merge(leptoskit_rpc::spec::openapi_router(&spec)?)
			.route(
				DISCOVERY_PATH,
				get(move |headers: HeaderMap| {
					let body = discovery_body.clone();
					let etag = discovery_etag.clone();
					async move { discovery_response(&headers, body, etag) }
				}),
			);

		if let Some(dev) = &config.dev {
			router = router.merge(dev_routes(dev));
		}

		router = router.merge(
			Router::new()
				.route(super::pictures::ROUTE, get(super::pictures::serve))
				.with_state(services.clone()),
		);

		if let Some(routes) = store.routes() {
			router = router.merge(routes);
		}

		if config.payments.is_some() {
			router = router.merge(
				Router::new()
					.route(
						super::subscriptions::STRIPE_WEBHOOK_PATH,
						post(super::subscriptions::stripe_webhook),
					)
					.with_state(services.clone()),
			);
		}

		// The session layer, then the OAuth provider's outside it: the
		// provider turns the CLI's access token into a delegation the
		// session layer then carries.
		// Pulling an image has its own login, which neither layer knows; keep
		// it and the public Ed25519-signed CodePush/auto-updater feeds outside
		// dynamic compression so OCI manifests and binary installer/delta
		// downloads preserve exact `Content-Length` and `Range` semantics.
		let router = super::images::serve(
			router
				.layer(auth.layer())
				.layer(idp.layer())
				.layer(leptoskit_axum::compression_layer()),
			&services,
		);
		let router = super::updates::serve(router, &services);

		// Asks the payment provider about every running subscription once,
		// in the background: the first metered export waits for it, and the
		// provider being away doesn't keep the control plane from starting.
		if config.payments.is_some() {
			let services = services.clone();
			tokio::spawn(async move {
				super::subscriptions::reconcile_at_start(&services).await;
			});
		}

		let sweeper = if services.shipping().settings.run_sweeper {
			Some(Sweeper(tokio::spawn(sweep_forever(services.clone()))))
		} else {
			None
		};

		super::env_monitor::check_and_notify(
			db,
			&config.vault,
			&config.mailer,
			&origin,
			&config.environment_variables,
			config.dev.is_some(),
		)
		.await?;

		Ok(Self {
			auth,
			idp,
			live,
			router,
			cli_client_id,
			services,
			_sweeper: Arc::new(sweeper),
		})
	}

	/// Every route, layered.
	pub fn router(&self) -> Router {
		self.router.clone()
	}

	/// Sign-in.
	#[must_use]
	pub fn auth(&self) -> &Auth {
		&self.auth
	}

	/// The OAuth provider.
	#[must_use]
	pub fn idp(&self) -> &Idp {
		&self.idp
	}

	/// The live socket's server, to drain on shutdown.
	#[must_use]
	pub fn live(&self) -> &Live {
		&self.live
	}

	/// The CLI's OAuth client ID.
	#[must_use]
	pub fn cli_client_id(&self) -> &str {
		&self.cli_client_id
	}

	/// Sweeps now, as the sweeper does on its own every
	/// [`ShippingSettings::sweep`]: lapsed leases, builds nobody claimed,
	/// expired archives, and expired logs.
	///
	/// # Errors
	///
	/// When the database or the store fails.
	pub async fn sweep(&self) -> leptoskit_rpc::Result<Swept> {
		jobs::sweep(&self.services).await
	}

	/// Runs limit enforcement's last step for the placement `placement`
	/// alone, as a sweep runs it once it has found the environment within
	/// its plan and cap again: the step decides again, in its own
	/// transaction, by what is in force then. Answers whether it queued the
	/// wake. Tests use it to change what the sweep decided by before the
	/// step runs.
	///
	/// # Errors
	///
	/// When the database fails.
	#[doc(hidden)]
	pub async fn resume_placement(&self, placement: uuid::Uuid) -> leptoskit_rpc::Result<bool> {
		super::billing::try_resume_placement(&self.services, leptoskit_db::Id::from_uuid(placement))
			.await
	}

	/// [`Control::resume_placement`]'s twin for putting an environment to
	/// sleep: the step decides again whether it is over its cap or its
	/// plan's limits. Answers whether it queued the sleep.
	///
	/// # Errors
	///
	/// When the database fails.
	#[doc(hidden)]
	pub async fn suspend_placement(&self, placement: uuid::Uuid) -> leptoskit_rpc::Result<bool> {
		super::billing::try_suspend_placement(
			&self.services,
			leptoskit_db::Id::from_uuid(placement),
		)
		.await
	}
}

/// `Config` when the control plane has no price catalogue and nobody opted
/// in to running it that way, or `catalogue` lacks the plan every
/// organisation starts on: without a price none of them would be capped or
/// limited, and nothing would say so.
pub(super) fn check_catalogue(
	catalogue: Option<&Catalogue>,
	allow_unpriced: bool,
) -> Result<(), ControlError> {
	let Some(catalogue) = catalogue else {
		if allow_unpriced {
			return Ok(());
		}
		return Err(ControlError::Config(
			"no price catalogue: without one no organisation is capped or limited. Configure a \
			 price catalogue, or opt in to running without one (development only)"
				.to_owned(),
		));
	};

	let starting = catalogue.starting_plan();

	if catalogue.plan(starting).is_none() {
		return Err(ControlError::Config(format!(
			"the price catalogue has no `{starting}` plan, the one every organisation starts \
			 on"
		)));
	}

	Ok(())
}

/// `Config` when the trial names a plan the catalogue doesn't have, or a
/// length out of `1..=MAX_GRANT_DAYS`: every new personal organisation
/// would be unpriced, and so unlimited, or never get it.
pub(super) fn check_trial(
	trial: Option<&super::plans::Trial>,
	catalogue: Option<&Catalogue>,
) -> Result<(), ControlError> {
	let Some(trial) = trial else {
		return Ok(());
	};

	if catalogue
		.and_then(|catalogue| catalogue.plan(&trial.plan))
		.is_none()
	{
		return Err(ControlError::Config(format!(
			"the trial's plan `{}` isn't in the price catalogue",
			trial.plan
		)));
	}

	if !(1..=crate::operator::MAX_GRANT_DAYS).contains(&trial.days) {
		return Err(ControlError::Config(format!(
			"a trial runs between 1 and {} days",
			crate::operator::MAX_GRANT_DAYS
		)));
	}

	Ok(())
}

/// The shortest secret for the provider's events that is taken.
const MIN_WEBHOOK_SECRET_LEN: usize = 24;

/// `Config` when payment is taken for something the catalogue doesn't
/// sell: every price must be for a plan in the catalogue that costs money,
/// or an organisation could pay its way onto a plan nothing prices, caps
/// or limits. A plan that is sold has a monthly price and a spend cap,
/// and the secret events are signed with is one nobody guesses.
pub(super) fn check_payments(
	payments: Option<&super::payments::PaymentsConfig>,
	catalogue: Option<&Catalogue>,
) -> Result<(), ControlError> {
	let Some(payments) = payments else {
		return Ok(());
	};
	let Some(catalogue) = catalogue else {
		return Err(ControlError::Config(
			"payment needs a price catalogue: there is nothing to sell without one".to_owned(),
		));
	};

	// Anyone who can guess the secret can sign an event.
	if !payments.webhook_secret.starts_with("whsec_")
		|| payments.webhook_secret.len() < MIN_WEBHOOK_SECRET_LEN
		|| !payments
			.webhook_secret
			.bytes()
			.all(|byte| byte.is_ascii_graphic())
	{
		return Err(ControlError::Config(format!(
			"payment needs the secret the provider signs its events with: `whsec_…`, \
			 {MIN_WEBHOOK_SECRET_LEN} characters or more"
		)));
	}

	for (plan, price) in &payments.prices {
		let Some(sold) = catalogue.plan(plan).filter(|plan| !plan.is_free()) else {
			return Err(ControlError::Config(format!(
				"the payment provider has a price for `{plan}`, which isn't a plan the catalogue \
				 sells for money"
			)));
		};

		// Usage beyond what a plan includes isn't invoiced yet, so a plan
		// anyone can buy has a price to include usage in and a cap on the
		// rest.
		if sold.monthly.is_none() || sold.spend_cap.is_none() {
			return Err(ControlError::Config(format!(
				"the payment provider has a price for `{plan}`, which the catalogue gives no \
				 `monthly` price or no `spend_cap`: a plan sold here needs both"
			)));
		}

		if !super::payments::is_id(price) {
			return Err(ControlError::Config(format!(
				"the payment provider's price for `{plan}` isn't a price ID"
			)));
		}
	}

	let mut prices: Vec<&String> = payments.prices.values().collect();
	prices.sort();
	prices.dedup();

	if prices.len() != payments.prices.len() {
		return Err(ControlError::Config(
			"two plans share one of the payment provider's prices: each plan needs its own"
				.to_owned(),
		));
	}

	for (meter, event_name) in &payments.meter_events {
		if meter.parse::<crate::pricing::Meter>().is_err() {
			return Err(ControlError::Config(format!(
				"the payment provider's metered billing maps unknown meter `{meter}`"
			)));
		}

		if !super::payments::is_meter_event_name(event_name) {
			return Err(ControlError::Config(format!(
				"the payment provider's meter event name for `{meter}` is invalid"
			)));
		}
	}

	Ok(())
}

/// Validates on-chain Solana Subscriptions configuration against the price
/// catalogue before serving requests: every configured plan must be a paid
/// plan in the catalogue with both `monthly` price and `spend_cap`, positive
/// on-chain amount and cadence, canonical `Plan` PDA derivation, and unique
/// on-chain `plan_id` / `plan_pda`.
pub(super) fn check_solana_payments(
	solana: Option<&super::solana_payments::SolanaPaymentsConfig>,
	catalogue: Option<&Catalogue>,
) -> Result<(), ControlError> {
	let Some(solana) = solana else {
		return Ok(());
	};
	let Some(catalogue) = catalogue else {
		return Err(ControlError::Config(
			"Solana payment needs a price catalogue: there is nothing to sell without one"
				.to_owned(),
		));
	};

	if solana.cluster.is_empty()
		|| solana.cluster.len() > 64
		|| !solana.cluster.bytes().all(|byte| byte.is_ascii_graphic())
	{
		return Err(ControlError::Config(
			"Solana payment needs a valid cluster name (such as `mainnet-beta` or `devnet`)"
				.to_owned(),
		));
	}

	if solana.plans.is_empty() {
		return Err(ControlError::Config(
			"Solana payment needs at least one configured plan".to_owned(),
		));
	}

	let mut plan_ids = std::collections::BTreeSet::new();
	let mut plan_pdas = std::collections::BTreeSet::new();

	for (plan, spec) in &solana.plans {
		let Some(sold) = catalogue.plan(plan).filter(|plan| !plan.is_free()) else {
			return Err(ControlError::Config(format!(
				"Solana payment has a plan for `{plan}`, which isn't a plan the catalogue sells \
				 for money"
			)));
		};

		if sold.monthly.is_none() || sold.spend_cap.is_none() {
			return Err(ControlError::Config(format!(
				"Solana payment has a plan for `{plan}`, which the catalogue gives no `monthly` \
				 price or no `spend_cap`: a plan sold here needs both"
			)));
		}

		if spec.amount == 0 || spec.period_hours == 0 {
			return Err(ControlError::Config(format!(
				"Solana payment plan `{plan}` must have positive amount and period_hours"
			)));
		}

		let derived = crate::solana::find_plan(&solana.program_id, &solana.merchant, spec.plan_id)
			.ok_or_else(|| {
				ControlError::Config(format!(
					"Solana payment plan `{plan}` could not derive a canonical Plan PDA"
				))
			})?;

		if derived.address != spec.plan_pda {
			return Err(ControlError::Config(format!(
				"Solana payment plan `{plan}` has a Plan PDA that doesn't match its merchant and \
				 plan_id"
			)));
		}

		if !plan_ids.insert(spec.plan_id) || !plan_pdas.insert(spec.plan_pda) {
			return Err(ControlError::Config(
				"two Solana payment plans share one on-chain plan_id or Plan PDA: each plan needs \
				 its own"
					.to_owned(),
			));
		}
	}

	Ok(())
}

/// The price catalogue in `text`, a JSON object of `currency`, `plans`, and
/// `meters`, as [`Catalogue`] reads it.
///
/// # Errors
///
/// `Config` when `text` isn't a catalogue, or the catalogue can't work.
pub fn catalogue_from_json(text: &str) -> Result<Catalogue, ControlError> {
	serde_json::from_str(text)
		.map_err(|error| ControlError::Config(format!("isn't a price catalogue: {error}")))
}

/// Dedicated Postgres advisory lock ID (`"lkcloudS"`) ensuring only one
/// control-plane replica sweeps at a time in HA multi-replica deployments.
const SWEEPER_ADVISORY_LOCK: i64 = 0x6c6b_636c_6f75_6453;

/// Runs the sweeper every [`ShippingSettings::sweep`]. A failed sweep is
/// reported and tried again at the next. On Postgres, replicas coordinate via
/// a session advisory lock so only the current leader sweeps while standbys
/// take over automatically if the leader disconnects.
async fn sweep_forever(services: Services) {
	let mut interval = tokio::time::interval(services.shipping().settings.sweep);
	interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
	let mut lock: Option<leptoskit_db::AdvisoryLock> = None;

	loop {
		interval.tick().await;

		if lock
			.as_ref()
			.is_none_or(leptoskit_db::AdvisoryLock::is_closed)
		{
			match services.db().try_advisory_lock(SWEEPER_ADVISORY_LOCK).await {
				Ok(Some(acquired)) => lock = Some(acquired),
				Ok(None) => {
					lock = None;
					continue;
				}
				Err(error) => {
					lock = None;
					eprintln!("leptoskit-cloud: couldn't acquire sweeper lock: {error}");
					continue;
				}
			}
		}

		if let Err(error) = jobs::sweep(&services).await {
			eprintln!("leptoskit-cloud: the sweep failed: {error}");
		}
	}
}

/// `Config` unless `domain` is a lower-case DNS name of two labels or more,
/// short enough to put a 63-character label before.
fn check_apps_domain(domain: &str) -> Result<(), ControlError> {
	let labels: Vec<&str> = domain.split('.').collect();
	let valid = domain.len() <= 253 - 64
		&& labels.len() >= 2
		&& labels.iter().all(|label| {
			(1..=63).contains(&label.len())
				&& label
					.bytes()
					.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
				&& !label.starts_with('-')
				&& !label.ends_with('-')
		});

	if valid {
		Ok(())
	} else {
		Err(ControlError::Config(format!(
			"the apps domain must be a lower-case DNS name, such as apps.example.com, of at most \
			 {} characters; `{domain}` isn't",
			253 - 64
		)))
	}
}

/// `Config` unless `registry` is a host and path, such as
/// `registry.example.com/leptoskit`.
fn check_registry(registry: &str) -> Result<(), ControlError> {
	let registry = registry.trim_end_matches('/');
	let valid = !registry.is_empty()
		&& !registry.contains("://")
		&& registry.bytes().all(|byte| {
			byte.is_ascii_lowercase()
				|| byte.is_ascii_digit()
				|| matches!(byte, b'.' | b'-' | b'_' | b'/' | b':')
		});

	if valid {
		Ok(())
	} else {
		Err(ControlError::Config(
			"the registry must be a host and path with no scheme, such as \
			 registry.example.com/leptoskit"
				.to_owned(),
		))
	}
}

/// Sign-in: emailed codes, passkeys, Solana wallets, and GitHub and Google
/// when they're configured. No passwords.
///
/// People delete their own accounts from the console's account page. Cloud
/// keeps its members without a foreign key, so [`Leaving`] deals with their
/// organisations first, or refuses and says what has to happen before,
/// [`Merging`] deals with the rows of one that is merged into another, and
/// [`Disabling`] stops the tokens of one an administrator has disabled.
///
/// Organisations are auth's, with single sign-on, directory sync, verified
/// domains, and setup links, but only the cloud's operations make them,
/// since they keep each one's plan, and [`Changes`] holds the cloud's rules
/// for every change auth makes. A viewer is auth's built-in `member`; a
/// developer and a billing member see who's in an organisation, as a
/// viewer does, and a contributor doesn't.
///
/// [`Changes`]: super::organization_changes::Changes
fn auth(db: &Db, origin: &str, config: &ControlConfig) -> Result<Auth, ControlError> {
	let mut methods = vec!["email", "passkey", "wallet"];
	let read_members = vec![leptoskit_auth::READ_MEMBERS.to_owned()];
	let mut builder = Auth::builder(db, config.keys.clone())
		.app_name("LeptosKit Cloud")
		.origin(origin)
		.mailer(config.mailer.clone())
		.email_renderer(super::emails::CloudEmailRenderer)
		.on_delete_account::<Leaving>()
		.on_merge::<Merging>()
		.on_disable_account::<Disabling>()
		.organizations(leptoskit_auth::OrganizationOptions {
			self_serve: false,
			roles: [
				(Role::Developer.auth_name().to_owned(), read_members.clone()),
				(Role::Billing.auth_name().to_owned(), read_members),
				(Role::Contributor.auth_name().to_owned(), Vec::new()),
			]
			.into(),
			invitation_page: super::account::INVITATION_PAGE.to_owned(),
			setup_page: super::account::SETUP_PAGE.to_owned(),
			..leptoskit_auth::OrganizationOptions::default()
		})
		.on_organization::<super::organization_changes::Changes>()
		.solana(SolanaOptions {
			sign_in: true,
			chain_id: "mainnet".to_owned(),
		});

	if let Some(github) = &config.github {
		builder = builder.provider(Provider::github(&github.client_id, &github.client_secret));
		methods.push("github");
	}

	if let Some(google) = &config.google {
		builder = builder.provider(Provider::google(&google.client_id, &google.client_secret));
		methods.push("google");
	}

	builder = builder.sign_in_methods(methods);

	if let Some(header) = &config.client_ip_header {
		builder = builder.client_ip_header(header);
	}

	if let Some(headers) = &config.location_headers {
		builder = builder.locate(headers.clone());
	}

	if config.dev.is_some() {
		builder = dev_sign_in(builder)?;
	}

	Ok(builder.build()?)
}

#[cfg(debug_assertions)]
#[allow(
	clippy::unnecessary_wraps,
	reason = "release builds refuse development mode here"
)]
fn dev_sign_in(
	builder: leptoskit_auth::AuthBuilder,
) -> Result<leptoskit_auth::AuthBuilder, ControlError> {
	Ok(builder.dev_sign_in())
}

#[cfg(not(debug_assertions))]
fn dev_sign_in(
	_: leptoskit_auth::AuthBuilder,
) -> Result<leptoskit_auth::AuthBuilder, ControlError> {
	Err(ControlError::Config(
		"release builds have no development mode".to_owned(),
	))
}

/// `GET /_leptoskit/mail`: every email kept, newest first, as plain text.
/// `GET /_leptoskit/mail/preview`: the same emails rendered with HTML previews.
fn dev_routes(dev: &DevMode) -> Router {
	let mailbox = dev.mailbox.clone();
	let preview_mailbox = dev.mailbox.clone();
	Router::new()
		.route(
			"/_leptoskit/mail",
			get(move || {
				let mailbox = mailbox.clone();
				async move {
					let mut out = String::new();

					for mail in mailbox.messages().iter().rev() {
						for part in [
							"To: ",
							mail.to.as_str(),
							"\nSubject: ",
							mail.subject.as_str(),
							"\n\n",
							mail.text.as_str(),
							"\n\n----\n\n",
						] {
							out.push_str(part);
						}
					}

					out
				}
			}),
		)
		.route(
			"/_leptoskit/mail/preview",
			get(move || {
				let mailbox = preview_mailbox.clone();
				async move {
					use std::fmt::Write as _;

					let mut page = String::from(
						"<!doctype html><meta charset=utf-8><title>LeptosKit Cloud \
						 Mailbox</title><style>body{font:15px \
						 system-ui;background:#ffffff;color:#2a1a40;max-width:52rem;margin:2rem \
						 auto;padding:0 1rem}article{background:#fef0fc;border:1px solid \
						 #958ea3;border-radius:12px;padding:1.25rem;margin-bottom:1.\
						 5rem}iframe{width:100%;min-height:560px;border:1px solid \
						 #dfcde3;border-radius:8px;background:#ffffff}pre{white-space:pre-wrap;\
						 background:#ffddef;padding:1rem;border-radius:8px}</style><h1>LeptosKit \
						 Cloud Mailbox</h1>",
					);
					for mail in mailbox.messages().iter().rev() {
						let _ = write!(
							page,
							"<article><p><strong>To:</strong> {}</p><h2>{}</h2>",
							leptoskit_email::escape::escape_html(&mail.to),
							leptoskit_email::escape::escape_html(&mail.subject),
						);
						if let Some(html) = &mail.html {
							let _ = write!(
								page,
								"<iframe sandbox=\"\" srcdoc=\"{}\"></iframe>",
								leptoskit_email::escape::escape_attr(html),
							);
						}

						let _ = write!(
							page,
							"<details><summary>Plain-text \
							 fallback</summary><pre>{}</pre></details></article>",
							leptoskit_email::escape::escape_html(&mail.text),
						);
					}

					leptoskit_axum::axum::response::Html(page)
				}
			}),
		)
}

/// The CLI's client ID: the oldest first-party client named
/// [`CLI_CLIENT_NAME`], registered now when there is none. Two servers
/// starting at once may both register one; each then keeps the oldest and
/// removes its own.
async fn cli_client(idp: &Idp) -> Result<String, ControlError> {
	if let Some(existing) = oldest_cli_client(idp).await? {
		return Ok(existing);
	}

	let (registered, _) = idp
		.register_client(NewClientSpec {
			name: CLI_CLIENT_NAME.to_owned(),
			redirect_uris: Vec::new(),
			post_logout_redirect_uris: Vec::new(),
			scopes: CLI_SCOPES.iter().map(|&scope| scope.to_owned()).collect(),
			auth_method: ClientAuth::None,
			grant_types: vec![GrantType::DeviceCode],
			jwks: None,
			id_token_alg: leptoskit_idp::SigningAlgorithm::Es256,
			first_party: true,
			introspection: false,
			dpop_bound: false,
		})
		.await?;
	let oldest = oldest_cli_client(idp)
		.await?
		.unwrap_or_else(|| registered.client_id.clone());

	if oldest != registered.client_id {
		idp.remove_client(&registered.client_id).await?;
	}

	Ok(oldest)
}

async fn oldest_cli_client(idp: &Idp) -> Result<Option<String>, ControlError> {
	Ok(idp
		.clients()
		.await?
		.into_iter()
		.find(|client| {
			client.name == CLI_CLIENT_NAME
				&& client.first_party
				&& client.auth_method == ClientAuth::None
				&& client.grant_types.contains(&GrantType::DeviceCode)
		})
		.map(|client| client.client_id))
}

/// `Cache-Control` header emitted on [`DISCOVERY_PATH`].
const DISCOVERY_CACHE_CONTROL: &str = "public, max-age=300";

/// Serialises `discovery` once and computes its deterministic strong SHA-256
/// `ETag`.
fn encode_discovery(discovery: &Discovery) -> Result<(Bytes, HeaderValue), ControlError> {
	let body = serde_json::to_vec(discovery)
		.map_err(|error| ControlError::Config(format!("discovery JSON: {error}")))?;
	let digest = hex::encode(sha2::Sha256::digest(&body));
	let etag =
		HeaderValue::from_str(&format!("\"{digest}\"")).expect("hex SHA-256 ETag is valid ASCII");
	Ok((Bytes::from(body), etag))
}

/// Builds a response for [`DISCOVERY_PATH`] with `ETag`, `Cache-Control`, and
/// `304 Not Modified` when `If-None-Match` matches.
fn discovery_response(headers: &HeaderMap, body: Bytes, etag: HeaderValue) -> Response {
	let cache_control = HeaderValue::from_static(DISCOVERY_CACHE_CONTROL);

	if etag
		.to_str()
		.is_ok_and(|tag| if_none_match_matches(headers, tag))
	{
		return (
			StatusCode::NOT_MODIFIED,
			[(header::ETAG, etag), (header::CACHE_CONTROL, cache_control)],
		)
			.into_response();
	}

	(
		[
			(
				header::CONTENT_TYPE,
				HeaderValue::from_static("application/json"),
			),
			(header::ETAG, etag),
			(header::CACHE_CONTROL, cache_control),
		],
		body,
	)
		.into_response()
}

/// RFC 9110 §13.1.2 weak `If-None-Match` comparison against `etag`.
pub(super) fn if_none_match_matches(headers: &HeaderMap, etag: &str) -> bool {
	let target = etag.strip_prefix("W/").unwrap_or(etag);
	headers
		.get_all(header::IF_NONE_MATCH)
		.iter()
		.filter_map(|value| value.to_str().ok())
		.flat_map(|value| value.split(','))
		.map(str::trim)
		.any(|candidate| {
			candidate == "*"
				|| (!candidate.is_empty()
					&& candidate.strip_prefix("W/").unwrap_or(candidate) == target)
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn if_none_match_handles_strong_weak_lists_and_wildcard() {
		let etag = "\"sha256:abcdef\"";

		let with = |values: &[&str]| {
			let mut headers = HeaderMap::new();
			for value in values {
				headers.append(
					header::IF_NONE_MATCH,
					HeaderValue::from_str(value).expect("header value"),
				);
			}
			headers
		};

		assert!(if_none_match_matches(&with(&[etag]), etag));
		assert!(if_none_match_matches(&with(&["W/\"sha256:abcdef\""]), etag));
		assert!(if_none_match_matches(
			&with(&["\"other\", \"sha256:abcdef\""]),
			etag
		));
		assert!(if_none_match_matches(
			&with(&["\"other\"", "\"sha256:abcdef\""]),
			etag
		));
		assert!(if_none_match_matches(&with(&["*"]), etag));
		assert!(!if_none_match_matches(&with(&["\"different\""]), etag));
		assert!(!if_none_match_matches(&with(&[""]), etag));
		assert!(!if_none_match_matches(&HeaderMap::new(), etag));
	}

	#[test]
	fn discovery_response_sets_etag_cache_control_and_handles_304() {
		let discovery = Discovery {
			cli_client_id: "cli-test".to_owned(),
			scope: CLI_SCOPES.join(" "),
			rpc: RPC_PATH,
		};
		let (first_body, first_etag) = encode_discovery(&discovery).expect("encode discovery");
		let (second_body, second_etag) =
			encode_discovery(&discovery).expect("encode discovery again");
		assert_eq!(first_body, second_body);
		assert_eq!(first_etag, second_etag);

		let ok = discovery_response(&HeaderMap::new(), first_body.clone(), first_etag.clone());
		assert_eq!(ok.status(), StatusCode::OK);
		assert_eq!(ok.headers()[header::CONTENT_TYPE], "application/json");
		assert_eq!(ok.headers()[header::ETAG], first_etag);
		assert_eq!(ok.headers()[header::CACHE_CONTROL], DISCOVERY_CACHE_CONTROL);

		let mut conditional = HeaderMap::new();
		conditional.insert(header::IF_NONE_MATCH, first_etag.clone());
		let not_modified = discovery_response(&conditional, first_body.clone(), first_etag.clone());
		assert_eq!(not_modified.status(), StatusCode::NOT_MODIFIED);
		assert_eq!(not_modified.headers()[header::ETAG], first_etag);
		assert_eq!(
			not_modified.headers()[header::CACHE_CONTROL],
			DISCOVERY_CACHE_CONTROL
		);

		let mut stale = HeaderMap::new();
		stale.insert(
			header::IF_NONE_MATCH,
			HeaderValue::from_static("\"00000000\""),
		);
		let refreshed = discovery_response(&stale, first_body, first_etag);
		assert_eq!(refreshed.status(), StatusCode::OK);
	}
}
