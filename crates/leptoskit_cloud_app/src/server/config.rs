//! The operator's environment, read and checked before anything starts.
//!
//! Nothing secret has a default, and no value is ever repeated in an
//! error: a message names the variable and what is wrong with it.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::net::Ipv4Addr;
use std::net::SocketAddr;
use std::sync::Arc;

use leptoskit_auth::EdgeHeaders;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::SmtpMailer;
use leptoskit_cloud::pricing::Catalogue;
use leptoskit_cloud::server::ControlConfig;
use leptoskit_cloud::server::DEFAULT_REGION;
use leptoskit_cloud::server::DevMode;
use leptoskit_cloud::server::DnsOverHttps;
use leptoskit_cloud::server::EnvironmentSnapshot;
use leptoskit_cloud::server::HttpSolanaRpc;
use leptoskit_cloud::server::OAuthApp;
use leptoskit_cloud::server::PaymentsConfig;
use leptoskit_cloud::server::S3Config;
use leptoskit_cloud::server::SecretValue;
use leptoskit_cloud::server::SharedMailer;
use leptoskit_cloud::server::SharedResolver;
use leptoskit_cloud::server::ShippingSettings;
use leptoskit_cloud::server::SolanaPaymentsConfig;
use leptoskit_cloud::server::SolanaPlanSpec;
use leptoskit_cloud::server::StorageConfig;
use leptoskit_cloud::server::Stripe;
use leptoskit_cloud::server::Trial;
use leptoskit_cloud::server::catalogue_from_json;
use leptoskit_cloud::size::Region;
use leptoskit_cloud::solana::SolanaAddress;
use leptoskit_cloud::solana::find_plan;
use leptoskit_cloud::solana::spl_token_program_id;
use leptoskit_cloud::solana::subscriptions_program_id;
use leptoskit_cloud::solana::token_2022_program_id;

/// The public origin, such as `https://cloud.leptoskit.com`.
pub const ORIGIN: &str = "LEPTOSKIT_CLOUD_ORIGIN";
/// The database: `sqlite://path` or `postgres://…`.
pub const DATABASE_URL: &str = "LEPTOSKIT_CLOUD_DATABASE_URL";
/// The keys sessions and codes are signed with: `id:key` pairs, newest
/// first, each key 32 random bytes in unpadded base64url.
pub const AUTH_KEYS: &str = "LEPTOSKIT_CLOUD_AUTH_KEYS";
/// The vault's master keys, which wrap each organisation's data key: `id:key`
/// pairs, newest first, in the form of [`AUTH_KEYS`] and never the same
/// keys.
pub const VAULT_KEYS: &str = "LEPTOSKIT_CLOUD_VAULT_KEYS";
/// The DNS-over-HTTPS resolver custom domains are verified through, which
/// answers `?name=…&type=TXT` in JSON. [`DEFAULT_DNS_RESOLVER`] without it.
pub const DNS_RESOLVER: &str = "LEPTOSKIT_CLOUD_DNS_RESOLVER";
/// Cloudflare's public resolver.
pub const DEFAULT_DNS_RESOLVER: &str = "https://cloudflare-dns.com/dns-query";
/// Where mail is sent through, such as `smtps://user:password@host`.
pub const SMTP_URL: &str = "LEPTOSKIT_CLOUD_SMTP_URL";
/// Who mail is from, such as `LeptosKit Cloud <cloud@leptoskit.com>`.
pub const MAIL_FROM: &str = "LEPTOSKIT_CLOUD_MAIL_FROM";
/// GitHub sign-in's OAuth app.
pub const GITHUB_CLIENT_ID: &str = "LEPTOSKIT_CLOUD_GITHUB_CLIENT_ID";
pub const GITHUB_CLIENT_SECRET: &str = "LEPTOSKIT_CLOUD_GITHUB_CLIENT_SECRET";
/// Google sign-in's OAuth client.
pub const GOOGLE_CLIENT_ID: &str = "LEPTOSKIT_CLOUD_GOOGLE_CLIENT_ID";
pub const GOOGLE_CLIENT_SECRET: &str = "LEPTOSKIT_CLOUD_GOOGLE_CLIENT_SECRET";
/// The address to listen on.
pub const BIND: &str = "LEPTOSKIT_CLOUD_BIND";
/// The directory the console's client build wrote, holding `pkg/`. Without
/// it the console's pages render but don't hydrate.
pub const SITE: &str = "LEPTOSKIT_CLOUD_SITE";
/// Where projects run when they don't say.
pub const DEFAULT_REGION_VAR: &str = "LEPTOSKIT_CLOUD_DEFAULT_REGION";
/// The domain environments are served under, such as `apps.example.com`.
pub const APPS_DOMAIN: &str = "LEPTOSKIT_CLOUD_APPS_DOMAIN";
/// The origin of the relay that gives reviews their public addresses, such as
/// `https://relay.apps.example.com`: one name, without a hyphen, right under
/// [`APPS_DOMAIN`], where the addresses are too. `serve` sends people there,
/// and `relay` answers there. Without it nobody can share a review through
/// this cloud.
pub const RELAY: &str = "LEPTOSKIT_CLOUD_RELAY";
/// Where `relay` reads the control plane's public keys, when that isn't
/// `/oauth/jwks` at [`ORIGIN`]: in a cluster the control plane has an address
/// that doesn't leave it.
pub const RELAY_KEYS: &str = "LEPTOSKIT_CLOUD_RELAY_KEYS";
/// A registry of the operator's own to push built images to, such as
/// `registry.example.com/leptoskit`. Without it the control plane stores
/// them itself; see [`IMAGES`].
pub const REGISTRY: &str = "LEPTOSKIT_CLOUD_REGISTRY";
/// Where the images of new builds go: `cloud`, stored by the control plane in
/// its object store and pulled from its own address, or `registry`, pushed
/// to [`REGISTRY`]. Without it, `registry` when [`REGISTRY`] names one
/// outside the cluster, and `cloud` otherwise: the registry the platform used
/// to run inside the cluster (`….svc.cluster.local`) keeps the images it has,
/// and gets no new ones.
pub const IMAGES: &str = "LEPTOSKIT_CLOUD_IMAGES";
/// A JSON price catalogue's path. Without it, previews say there is no price
/// catalogue, and `serve` refuses to start.
pub const PRICE_CATALOGUE: &str = "LEPTOSKIT_CLOUD_PRICE_CATALOGUE";
/// `true` to run without a price catalogue on purpose: nothing is billed,
/// capped, or limited, and the control plane prints a line saying so when
/// it starts. `--dev` only — anywhere else a control plane without
/// [`PRICE_CATALOGUE`] refuses to start.
pub const ALLOW_UNPRICED: &str = "LEPTOSKIT_CLOUD_ALLOW_UNPRICED";
/// The header the proxy in front of the control plane puts the client's
/// address in, such as `x-real-ip`: one the proxy sets itself, whatever the
/// client sent, to one address. `x-forwarded-for` and `forwarded` are
/// refused: they are lists the client writes the start of. Rate limits
/// count by it. Without it, and for a request the header is missing from,
/// they count by the connection's address, which behind a proxy is the
/// proxy's.
pub const CLIENT_IP_HEADER: &str = "LEPTOSKIT_CLOUD_CLIENT_IP_HEADER";
/// Where the edge network in front of the control plane says a request came
/// from, for the devices on the account page: `cloudflare` (its
/// `cf-ipcity` and `cf-ipcountry`), `vercel`, `cloudfront`, or the names of
/// the city's and the country's headers, separated by a comma, such as
/// `x-geo-city,x-geo-country`. Like [`CLIENT_IP_HEADER`], only behind an
/// edge that always sets them: anyone can send them to a server reached
/// directly. Without it, devices show their address and no place.
pub const LOCATION_HEADERS: &str = "LEPTOSKIT_CLOUD_LOCATION_HEADERS";
/// A restricted Stripe key, to take payment for plans: it writes customers,
/// checkout sessions and customer portal sessions, and reads subscriptions
/// and charges. With it, [`STRIPE_WEBHOOK_SECRET`], [`STRIPE_PRICES`] and
/// [`PRICE_CATALOGUE`] are required. Without it nobody can subscribe.
pub const STRIPE_KEY: &str = "LEPTOSKIT_CLOUD_STRIPE_KEY";
/// The secret Stripe signs the events it posts to `/webhooks/stripe` with.
pub const STRIPE_WEBHOOK_SECRET: &str = "LEPTOSKIT_CLOUD_STRIPE_WEBHOOK_SECRET";
/// Stripe's price for each plan that is sold, as `pro=price_…,team=price_…`.
pub const STRIPE_PRICES: &str = "LEPTOSKIT_CLOUD_STRIPE_PRICES";
/// Optional mapping from `LeptosKit` Cloud meter codes to Stripe Billing Meter
/// event names, as `compute_seconds_xs=lk_compute_seconds_xs,…`. Requires
/// [`STRIPE_KEY`]. When set, paid plans export billable usage beyond allowances
/// to Stripe and may raise their spend cap past the plan default.
pub const STRIPE_METER_EVENTS: &str = "LEPTOSKIT_CLOUD_STRIPE_METER_EVENTS";
/// `true` to have Stripe work out tax at checkout. It collects none until
/// the Stripe account is registered where tax is owed.
pub const STRIPE_AUTOMATIC_TAX: &str = "LEPTOSKIT_CLOUD_STRIPE_AUTOMATIC_TAX";
/// `true` to take a Stripe test key (`rk_test_…`) outside `--dev`, for a
/// staging control plane: nobody pays, and anyone with a test card gets a
/// paid plan. Without it a test key is refused outside `--dev`.
pub const STRIPE_TEST_MODE: &str = "LEPTOSKIT_CLOUD_STRIPE_TEST_MODE";
/// Solana JSON-RPC endpoint for on-chain Solana Subscriptions billing.
/// With it, [`SOLANA_MERCHANT`], [`SOLANA_MINT`], [`SOLANA_PLANS`], and
/// [`PRICE_CATALOGUE`] are required.
pub const SOLANA_RPC_URL: &str = "LEPTOSKIT_CLOUD_SOLANA_RPC_URL";
/// Solana cluster label (such as `mainnet-beta`, `devnet`, or `localnet`).
/// Defaults to `mainnet-beta`.
pub const SOLANA_CLUSTER: &str = "LEPTOSKIT_CLOUD_SOLANA_CLUSTER";
/// Subscriptions program address
/// (`De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44` by default).
pub const SOLANA_PROGRAM_ID: &str = "LEPTOSKIT_CLOUD_SOLANA_PROGRAM_ID";
/// Base58 merchant wallet that owns the on-chain Subscription plans.
pub const SOLANA_MERCHANT: &str = "LEPTOSKIT_CLOUD_SOLANA_MERCHANT";
/// Base58 SPL token mint (for example USDC) used to bill Solana subscriptions.
pub const SOLANA_MINT: &str = "LEPTOSKIT_CLOUD_SOLANA_MINT";
/// SPL Token program ID owning [`SOLANA_MINT`] (`Tokenkeg...` by default, or
/// Token-2022 `TokenzQd...`).
pub const SOLANA_TOKEN_PROGRAM: &str = "LEPTOSKIT_CLOUD_SOLANA_TOKEN_PROGRAM";
/// Solana plans mapping as `plan=plan_id:amount:period_hours:created_at,…`.
pub const SOLANA_PLANS: &str = "LEPTOSKIT_CLOUD_SOLANA_PLANS";
/// `true` to allow paid Solana organisations to raise monthly spend caps above
/// their base plan allowance and settle metered overages via
/// `TransferSubscription`. Defaults to `false`.
pub const SOLANA_OVERAGES: &str = SolanaPaymentsConfig::OVERAGES_ENV;
/// JSON with currency, mint, and a positive integer `atomic_per_minor`.
pub const SOLANA_COLLECTION_RATE: &str = "LEPTOSKIT_CLOUD_SOLANA_COLLECTION_RATE";
/// The S3-compatible store source archives and logs are kept in, such as
/// `https://<account>.r2.cloudflarestorage.com`.
pub const S3_ENDPOINT: &str = "LEPTOSKIT_CLOUD_S3_ENDPOINT";
/// The store's region; `auto` when not set.
pub const S3_REGION: &str = "LEPTOSKIT_CLOUD_S3_REGION";
/// The bucket source archives go in.
pub const S3_SOURCES_BUCKET: &str = "LEPTOSKIT_CLOUD_S3_SOURCES_BUCKET";
/// The bucket build and runtime logs go in.
pub const S3_LOGS_BUCKET: &str = "LEPTOSKIT_CLOUD_S3_LOGS_BUCKET";
/// The store's access key.
pub const S3_ACCESS_KEY_ID: &str = "LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID";
pub const S3_SECRET_ACCESS_KEY: &str = "LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY";
/// `true` to address buckets as `endpoint/bucket`, as `MinIO` does.
pub const S3_PATH_STYLE: &str = "LEPTOSKIT_CLOUD_S3_PATH_STYLE";
/// `false` to disable `x-amz-checksum-sha256` / `x-amz-checksum-mode` headers
/// for S3-compatible gateways that reject checksum headers. Defaults to `true`.
pub const S3_CHECKSUM_HEADERS: &str = "LEPTOSKIT_CLOUD_S3_CHECKSUM_HEADERS";
/// `false` on a control-plane replica that should never run the background
/// sweeper loop, which takes expired leases back and deletes expired archives
/// and logs. Defaults to `true`: every replica of a Deployment gets the same
/// value, and on Postgres the sweeper's advisory lock lets only one replica
/// sweep at a time.
pub const SWEEPER: &str = "LEPTOSKIT_CLOUD_SWEEPER";
/// Optional email address made an operator by `migrate` or `serve` while the
/// database has never had one, without requiring interactive email sign-in
/// first.
pub const BOOTSTRAP_OPERATOR_EMAIL: &str = "LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL";
/// Optional maximum bytes per database backup dump (defaults to 20 GiB).
pub const BACKUP_CAP_BYTES: &str = "LEPTOSKIT_CLOUD_BACKUP_CAP_BYTES";
/// Optional maximum unexpired runtime log bytes per organisation (defaults to
/// 512 MiB).
pub const RUNTIME_LOG_CAP_BYTES: &str = "LEPTOSKIT_CLOUD_RUNTIME_LOG_CAP_BYTES";
/// Optional maximum database pool connections (`1..=512`; defaults to `32` for
/// Postgres and `8` for SQLite).
pub const DB_MAX_CONNECTIONS: &str = "LEPTOSKIT_CLOUD_DB_MAX_CONNECTIONS";
/// Default database pool size for Postgres.
pub const DEFAULT_POSTGRES_MAX_CONNECTIONS: usize = 32;
/// Default database pool size for SQLite.
pub const DEFAULT_SQLITE_MAX_CONNECTIONS: usize = 8;
/// Maximum allowed value for [`DB_MAX_CONNECTIONS`].
pub const MAX_DB_CONNECTIONS: usize = 512;
/// Optional rate limit override for a signed-in person (requests per minute).
pub const RATE_LIMIT_PERSON: &str = "LEPTOSKIT_CLOUD_RATE_LIMIT_PERSON";
/// Optional rate limit override for one API token (requests per minute).
pub const RATE_LIMIT_TOKEN: &str = "LEPTOSKIT_CLOUD_RATE_LIMIT_TOKEN";
/// Optional rate limit override for all of an organisation's API tokens
/// together (requests per minute).
pub const RATE_LIMIT_ORG_TOKENS: &str = "LEPTOSKIT_CLOUD_RATE_LIMIT_ORG_TOKENS";
/// Optional rate limit override for one worker (requests per minute).
pub const RATE_LIMIT_WORKER: &str = "LEPTOSKIT_CLOUD_RATE_LIMIT_WORKER";
/// Optional rate limit override for anonymous requests per IP address
/// (requests per minute).
pub const RATE_LIMIT_ANONYMOUS: &str = "LEPTOSKIT_CLOUD_RATE_LIMIT_ANONYMOUS";
/// Optional rate limit override for checkout and billing portal page creation
/// per organisation (requests per 10 minutes).
pub const RATE_LIMIT_PAYMENT_PAGES: &str = "LEPTOSKIT_CLOUD_RATE_LIMIT_PAYMENT_PAGES";
/// `true` to enforce rate limits across control-plane replicas through the
/// shared `rate_limit_windows` table (with local in-memory short-circuiting).
/// Defaults to `false`.
pub const DISTRIBUTED_THROTTLE: &str = "LEPTOSKIT_CLOUD_DISTRIBUTED_THROTTLE";
/// Optional maximum rows of one kind handled per sweeper pass (`1..=10_000`;
/// defaults to `200`).
pub const SWEEP_BATCH: &str = "LEPTOSKIT_CLOUD_SWEEP_BATCH";
/// Optional interval in seconds between sweeper passes (`1..=86_400`;
/// defaults to `15`).
pub const SWEEP_INTERVAL_SECONDS: &str = "LEPTOSKIT_CLOUD_SWEEP_INTERVAL_SECONDS";
/// Maximum allowed sweeper interval in seconds (24 hours).
pub const MAX_SWEEP_INTERVAL_SECONDS: u64 = 86_400;
/// Optional maximum concurrent jobs one cluster worker may hold at once
/// (`1..=256`; defaults to `32`).
pub const MAX_CLUSTER_WORKER_CONCURRENCY: &str = "LEPTOSKIT_CLOUD_MAX_CLUSTER_WORKER_CONCURRENCY";
/// Optional idle days before sleeping, zero-replica environments are queued
/// for zero-footprint hibernation (`0` disables; `1..=3650` enables).
pub const HIBERNATION_AFTER_DAYS: &str = "LEPTOSKIT_CLOUD_HIBERNATION_AFTER_DAYS";
/// Maximum allowed value for [`HIBERNATION_AFTER_DAYS`].
pub const MAX_HIBERNATION_DAYS: u32 = 3_650;
/// `true` to gate new account activation behind operator-issued invite codes
/// or organisation invitations. Defaults to `false`.
pub const INVITE_ONLY: &str = "LEPTOSKIT_CLOUD_INVITE_ONLY";
/// Optional plan every new personal organisation is granted as its trial,
/// such as `pro`: one in [`PRICE_CATALOGUE`]. Set with [`TRIAL_DAYS`], or
/// neither.
pub const TRIAL_PLAN: &str = "LEPTOSKIT_CLOUD_TRIAL_PLAN";
/// How many days the trial runs (`1..=3650`). Set with [`TRIAL_PLAN`].
pub const TRIAL_DAYS: &str = "LEPTOSKIT_CLOUD_TRIAL_DAYS";
/// In `--dev`, the directory the control plane keeps objects in and serves
/// on loopback, instead of an S3 store.
pub const STORAGE_DIR: &str = "LEPTOSKIT_CLOUD_STORAGE_DIR";

/// Every `LEPTOSKIT_CLOUD_*` environment variable recognized by
/// `leptoskit-cloud-control`, tracked for unexpected changes across restarts.
pub const TRACKED_CLOUD_ENV_VARS: &[&str] = &[
	ORIGIN,
	DATABASE_URL,
	AUTH_KEYS,
	VAULT_KEYS,
	DNS_RESOLVER,
	SMTP_URL,
	MAIL_FROM,
	GITHUB_CLIENT_ID,
	GITHUB_CLIENT_SECRET,
	GOOGLE_CLIENT_ID,
	GOOGLE_CLIENT_SECRET,
	BIND,
	SITE,
	DEFAULT_REGION_VAR,
	APPS_DOMAIN,
	RELAY,
	RELAY_KEYS,
	REGISTRY,
	IMAGES,
	PRICE_CATALOGUE,
	ALLOW_UNPRICED,
	CLIENT_IP_HEADER,
	LOCATION_HEADERS,
	STRIPE_KEY,
	STRIPE_WEBHOOK_SECRET,
	STRIPE_PRICES,
	STRIPE_METER_EVENTS,
	STRIPE_AUTOMATIC_TAX,
	STRIPE_TEST_MODE,
	SOLANA_RPC_URL,
	SOLANA_CLUSTER,
	SOLANA_PROGRAM_ID,
	SOLANA_MERCHANT,
	SOLANA_MINT,
	SOLANA_TOKEN_PROGRAM,
	SOLANA_PLANS,
	SOLANA_OVERAGES,
	SOLANA_COLLECTION_RATE,
	S3_ENDPOINT,
	S3_REGION,
	S3_SOURCES_BUCKET,
	S3_LOGS_BUCKET,
	S3_ACCESS_KEY_ID,
	S3_SECRET_ACCESS_KEY,
	S3_PATH_STYLE,
	S3_CHECKSUM_HEADERS,
	SWEEPER,
	BOOTSTRAP_OPERATOR_EMAIL,
	BACKUP_CAP_BYTES,
	RUNTIME_LOG_CAP_BYTES,
	DB_MAX_CONNECTIONS,
	RATE_LIMIT_PERSON,
	RATE_LIMIT_TOKEN,
	RATE_LIMIT_ORG_TOKENS,
	RATE_LIMIT_WORKER,
	RATE_LIMIT_ANONYMOUS,
	RATE_LIMIT_PAYMENT_PAGES,
	DISTRIBUTED_THROTTLE,
	SWEEP_BATCH,
	SWEEP_INTERVAL_SECONDS,
	MAX_CLUSTER_WORKER_CONCURRENCY,
	HIBERNATION_AFTER_DAYS,
	INVITE_ONLY,
	TRIAL_PLAN,
	TRIAL_DAYS,
	STORAGE_DIR,
];

/// Security-sensitive process environment variables (TLS roots, HTTP proxies,
/// dynamic loader hooks, and logging filters) also tracked alongside
/// `LEPTOSKIT_CLOUD_*` variables so unexpected tampering triggers an admin
/// alert.
pub const TRACKED_RUNTIME_ENV_VARS: &[&str] = &[
	"RUST_LOG",
	"RUST_BACKTRACE",
	"SSL_CERT_FILE",
	"SSL_CERT_DIR",
	"HTTP_PROXY",
	"HTTPS_PROXY",
	"NO_PROXY",
	"ALL_PROXY",
	"http_proxy",
	"https_proxy",
	"no_proxy",
	"all_proxy",
	"LD_PRELOAD",
	"LD_LIBRARY_PATH",
];

/// `--dev`'s apps domain, unless [`APPS_DOMAIN`] says otherwise.
pub const DEV_APPS_DOMAIN: &str = "apps.localhost";

/// Where the server listens unless [`BIND`] says otherwise: this machine
/// only.
pub const DEFAULT_BIND: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080);

/// Reads one environment variable.
pub type Vars<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Why the environment can't run the server.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
	/// A required variable isn't set.
	#[error("set {0}")]
	Missing(&'static str),
	/// A variable is set to something it can't be.
	#[error("{name} {problem}")]
	Invalid { name: &'static str, problem: String },
	/// Development mode can't run here.
	#[error("--dev {0}")]
	Dev(String),
}

fn invalid(name: &'static str, problem: impl Into<String>) -> ConfigError {
	ConfigError::Invalid {
		name,
		problem: problem.into(),
	}
}

/// A set, non-blank variable.
fn read(vars: Vars<'_>, name: &str) -> Option<String> {
	vars(name)
		.map(|value| value.trim().to_owned())
		.filter(|value| !value.is_empty())
}

fn required(vars: Vars<'_>, name: &'static str) -> Result<String, ConfigError> {
	read(vars, name).ok_or(ConfigError::Missing(name))
}

/// The database URL. Its `Debug` hides it: it may hold a password.
#[derive(Clone)]
pub struct DatabaseUrl(String);

impl DatabaseUrl {
	/// [`DATABASE_URL`], checked for a scheme this build can open.
	///
	/// # Errors
	///
	/// When it isn't set, or names a database this build can't open.
	pub fn from_vars(vars: Vars<'_>) -> Result<Self, ConfigError> {
		let url = required(vars, DATABASE_URL)?;

		if url.starts_with("sqlite:") {
			return Ok(Self(url));
		}

		if url.starts_with("postgres://") || url.starts_with("postgresql://") {
			if cfg!(feature = "postgres") {
				return Ok(Self(url));
			}

			return Err(invalid(
				DATABASE_URL,
				"names Postgres, which this build can't open: build with the `postgres` feature",
			));
		}

		Err(invalid(
			DATABASE_URL,
			"must start with `sqlite:` or `postgres://`",
		))
	}

	/// The URL.
	#[must_use]
	pub fn as_str(&self) -> &str {
		&self.0
	}

	/// Whether it names Postgres.
	#[must_use]
	pub fn is_postgres(&self) -> bool {
		self.0.starts_with("postgres")
	}
}

impl std::fmt::Debug for DatabaseUrl {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str("DatabaseUrl([redacted])")
	}
}

/// What `serve` runs with.
#[derive(Debug)]
pub struct ServeConfig {
	/// Where to listen: [`BIND`].
	pub bind: SocketAddr,
	/// The database: [`DATABASE_URL`].
	pub database: DatabaseUrl,
	/// Maximum connections in the database pool: [`DB_MAX_CONNECTIONS`].
	pub db_max_connections: usize,
	/// The control plane's configuration, before the origin follows the
	/// bound port: use [`control_for`](Self::control_for).
	pub control: ControlConfig,
	/// The console's client build: [`SITE`].
	pub site: Option<std::path::PathBuf>,
	/// Optional operator email, made an operator while the database has never
	/// had one: [`BOOTSTRAP_OPERATOR_EMAIL`].
	pub bootstrap_operator_email: Option<String>,
	/// Whether the origin is the bind address, which `--dev` uses when
	/// [`ORIGIN`] isn't set: then a bind to port 0 is reached at the port it
	/// gets.
	origin_from_bind: bool,
}

/// Database connection pool size read and validated from
/// [`DB_MAX_CONNECTIONS`], defaulting to `32` for Postgres and `8` for SQLite.
///
/// # Errors
///
/// [`ConfigError::Invalid`] when set to a value outside `1..=512`.
pub fn db_max_connections(vars: Vars<'_>, database: &DatabaseUrl) -> Result<usize, ConfigError> {
	let Some(raw) = read(vars, DB_MAX_CONNECTIONS) else {
		return Ok(if database.is_postgres() {
			DEFAULT_POSTGRES_MAX_CONNECTIONS
		} else {
			DEFAULT_SQLITE_MAX_CONNECTIONS
		});
	};
	raw.parse::<usize>()
		.ok()
		.filter(|&v| (1..=MAX_DB_CONNECTIONS).contains(&v))
		.ok_or_else(|| {
			invalid(
				DB_MAX_CONNECTIONS,
				format!("must be an integer between 1 and {MAX_DB_CONNECTIONS}"),
			)
		})
}

/// Optional operator email read and validated from
/// [`BOOTSTRAP_OPERATOR_EMAIL`].
///
/// # Errors
///
/// [`ConfigError::Invalid`] when set to a value that is not a valid email
/// address.
pub fn bootstrap_operator_email(vars: Vars<'_>) -> Result<Option<String>, ConfigError> {
	let Some(raw) = read(vars, BOOTSTRAP_OPERATOR_EMAIL) else {
		return Ok(None);
	};
	let normalized = raw.to_ascii_lowercase();
	leptoskit_db::Email::parse(&normalized)
		.map_err(|_| invalid(BOOTSTRAP_OPERATOR_EMAIL, "must be a valid email address"))?;
	Ok(Some(normalized))
}

impl ServeConfig {
	/// Merges additional `(name, value)` entries (such as unknown
	/// `LEPTOSKIT_CLOUD_*` variables discovered from the process environment)
	/// into the startup change-monitoring snapshot.
	#[must_use]
	pub fn with_extra_env(mut self, extra_env: &[(String, String)]) -> Self {
		for (name, value) in extra_env {
			self.control.environment_variables.insert(name, value);
		}
		self
	}

	/// The control plane's configuration, once the server listens on
	/// `address`.
	#[must_use]
	pub fn control_for(self, address: SocketAddr) -> ControlConfig {
		let mut control = self.control;

		if self.origin_from_bind {
			control.origin = format!("http://{address}");
		}

		control
	}

	/// Reads and checks everything `serve` needs. With `dev`, the keys may
	/// be left out (a random key is made for this run), mail is kept in
	/// memory, and the server must listen on, and be reached at, this
	/// machine only.
	///
	/// Call it inside a Tokio runtime: the SMTP mailer starts its connection
	/// pool as it is made.
	///
	/// # Errors
	///
	/// [`ConfigError`], naming the variable.
	pub fn from_vars(vars: Vars<'_>, dev: bool) -> Result<Self, ConfigError> {
		if dev && !cfg!(debug_assertions) {
			return Err(ConfigError::Dev(
				"is for development builds only; this is a release build".to_owned(),
			));
		}

		let database = DatabaseUrl::from_vars(vars)?;
		let db_max_connections = db_max_connections(vars, &database)?;
		let bind = bind(vars)?;

		if dev && !bind.ip().is_loopback() {
			return Err(ConfigError::Dev(format!(
				"listens on this machine only: set {BIND} to a loopback address, such as \
				 127.0.0.1:8080, not {}",
				bind.ip()
			)));
		}

		let origin_from_bind = dev && read(vars, ORIGIN).is_none();
		let origin = origin(vars, dev, bind)?;
		let keys = keys(vars, dev)?;
		let vault = vault_keys(vars, Some(&keys), dev)?;
		// Everything else is checked before the SMTP mailer starts its pool.
		let default_region =
			read(vars, DEFAULT_REGION_VAR).unwrap_or_else(|| DEFAULT_REGION.into());
		Region::parse(&default_region)
			.map_err(|error| invalid(DEFAULT_REGION_VAR, error.to_string()))?;
		let storage = storage(vars, dev)?;
		let apps_domain = read(vars, APPS_DOMAIN)
			.or_else(|| dev.then(|| DEV_APPS_DOMAIN.to_owned()))
			.ok_or(ConfigError::Missing(APPS_DOMAIN))?;
		let relay = relay_origin(vars, &apps_domain)?.map(|relay| bare(&relay));
		let registry = registry(vars)?;
		let catalogue = catalogue(vars)?;
		let allow_unpriced = bool_var(vars, ALLOW_UNPRICED, false)?;
		if allow_unpriced && !dev {
			return Err(invalid(
				ALLOW_UNPRICED,
				"is for --dev only: a control plane outside --dev needs a price catalogue",
			));
		}
		let payments = payments(vars, dev)?;
		let solana_payments = solana_payments(vars)?;
		let resolver = resolver(vars, dev)?;
		let rate_limits = rate_limits(vars)?;
		let distributed_throttle = bool_var(vars, DISTRIBUTED_THROTTLE, false)?;
		let shipping = shipping_settings(vars)?;
		let invite_only = bool_var(vars, INVITE_ONLY, false)?;
		let trial = trial(vars)?;
		let bootstrap_operator_email = bootstrap_operator_email(vars)?;
		let environment_variables = snapshot_from_vars(vars);
		let (mailer, mailbox) = if dev {
			let mailbox = Mailbox::new();
			(SharedMailer::new(mailbox.clone()), Some(mailbox))
		} else {
			let url = required(vars, SMTP_URL)?;
			let from = required(vars, MAIL_FROM)?;
			let mailer = SmtpMailer::new(&url, &from).map_err(|error| {
				// The error never repeats the URL, which holds a password.
				invalid(SMTP_URL, format!("(or {MAIL_FROM}) is unusable: {error}"))
			})?;
			(SharedMailer::new(mailer), None)
		};

		Ok(Self {
			bind,
			database,
			db_max_connections,
			control: ControlConfig {
				origin,
				keys,
				vault,
				mailer,
				resolver,
				apps: None,
				github: oauth_app(vars, GITHUB_CLIENT_ID, GITHUB_CLIENT_SECRET)?,
				google: oauth_app(vars, GOOGLE_CLIENT_ID, GOOGLE_CLIENT_SECRET)?,
				default_region,
				storage,
				apps_domain,
				relay,
				registry,
				catalogue,
				allow_unpriced,
				payments,
				solana_payments,
				rate_limits,
				distributed_throttle,
				client_ip_header: client_ip_header(vars)?,
				location_headers: location_headers(vars)?,
				shipping,
				invite_only,
				trial,
				environment_variables,
				dev: mailbox.map(|mailbox| DevMode { mailbox }),
			},
			site: read(vars, SITE).map(std::path::PathBuf::from),
			bootstrap_operator_email,
			origin_from_bind,
		})
	}
}

/// What `relay` runs with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayConfig {
	/// Where to listen: [`BIND`].
	pub bind: SocketAddr,
	/// The control plane whose tickets it takes: [`ORIGIN`].
	pub origin: String,
	/// The relay's own origin: [`RELAY`].
	pub relay: String,
	/// What the addresses are under: the relay's scheme and port at
	/// [`APPS_DOMAIN`].
	pub base: url::Url,
	/// Where the control plane's keys are: [`RELAY_KEYS`].
	pub keys: String,
}

impl RelayConfig {
	/// Reads the environment through `vars`. It takes no secret: whoever runs
	/// a relay can't make a ticket for one.
	///
	/// # Errors
	///
	/// When a variable is missing or can't be what it says.
	pub fn from_vars(vars: Vars<'_>) -> Result<Self, ConfigError> {
		let bind = bind(vars)?;
		let origin = required(vars, ORIGIN)?;
		let origin = bare(&secure_origin(ORIGIN, &origin)?);
		let apps_domain = required(vars, APPS_DOMAIN)?;
		let relay = relay_origin(vars, &apps_domain)?.ok_or(ConfigError::Missing(RELAY))?;
		let mut base = relay.clone();
		base.set_host(Some(&apps_domain))
			.map_err(|_| invalid(APPS_DOMAIN, "must be a DNS name, such as apps.example.com"))?;
		let keys = match read(vars, RELAY_KEYS) {
			// Inside a cluster nothing speaks TLS, and only keys that anyone may
			// read come from there.
			Some(keys) => url::Url::parse(&keys)
				.ok()
				.filter(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
				.map(|_| keys)
				.ok_or_else(|| invalid(RELAY_KEYS, "must be an http or https address"))?,
			None => format!("{origin}/oauth/jwks"),
		};

		Ok(Self {
			bind,
			origin,
			relay: bare(&relay),
			base,
			keys,
		})
	}
}

/// Where to listen: [`BIND`].
fn bind(vars: Vars<'_>) -> Result<SocketAddr, ConfigError> {
	match read(vars, BIND) {
		Some(bind) => bind
			.parse::<SocketAddr>()
			.map_err(|_| invalid(BIND, "must be an address and port, such as 0.0.0.0:8080")),
		None => Ok(DEFAULT_BIND),
	}
}

/// An origin as text, without the slash a URL ends with.
fn bare(origin: &url::Url) -> String {
	origin.as_str().trim_end_matches('/').to_owned()
}

/// `value` as an origin that is `https`, or on this machine.
fn secure_origin(name: &'static str, value: &str) -> Result<url::Url, ConfigError> {
	url::Url::parse(value)
		.ok()
		.filter(|url| {
			let local = match url.host() {
				Some(url::Host::Domain(domain)) => {
					domain == "localhost" || domain.ends_with(".localhost")
				}
				Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
				Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
				None => false,
			};
			(url.scheme() == "https" || (url.scheme() == "http" && local))
				&& url.path() == "/"
				&& url.query().is_none()
				&& url.fragment().is_none()
				&& url.username().is_empty()
				&& url.password().is_none()
		})
		.ok_or_else(|| {
			invalid(
				name,
				"must be an https origin with no path, such as https://name.example.com",
			)
		})
}

/// The relay [`RELAY`] names, checked to be right under `apps_domain`. Its
/// name has no hyphen, and every environment's has one, so no app can be at
/// it.
fn relay_origin(vars: Vars<'_>, apps_domain: &str) -> Result<Option<url::Url>, ConfigError> {
	let Some(relay) = read(vars, RELAY) else {
		return Ok(None);
	};
	let relay = secure_origin(RELAY, &relay)?;
	let name = relay
		.host_str()
		.and_then(|host| host.strip_suffix(apps_domain))
		.and_then(|name| name.strip_suffix('.'));

	if name.is_some_and(|name| {
		!name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric())
	}) {
		Ok(Some(relay))
	} else {
		Err(invalid(
			RELAY,
			format!(
				"must be one name without a hyphen right under {APPS_DOMAIN}, such as \
				 https://relay.{apps_domain}"
			),
		))
	}
}

/// The registry [`REGISTRY`] and [`IMAGES`] have builds push to, or `None`
/// when the control plane stores their images itself.
fn registry(vars: Vars<'_>) -> Result<Option<String>, ConfigError> {
	let registry = read(vars, REGISTRY);

	match read(vars, IMAGES).as_deref() {
		None => Ok(registry.filter(|registry| !inside_cluster(registry))),
		Some("cloud") => Ok(None),
		Some("registry") => registry.map(Some).ok_or(ConfigError::Missing(REGISTRY)),
		Some(_) => Err(invalid(IMAGES, "must be `cloud` or `registry`")),
	}
}

/// Whether `registry` is a service of the cluster the control plane runs in,
/// such as `zot.registry.svc.cluster.local:5000/leptoskit`.
fn inside_cluster(registry: &str) -> bool {
	let host = registry.split('/').next().unwrap_or_default();
	let host = host.split(':').next().unwrap_or_default();
	host.strip_suffix(".cluster.local")
		.unwrap_or(host)
		.rsplit_once('.')
		.is_some_and(|(_, last)| last == "svc")
}

/// The trial from [`TRIAL_PLAN`] and [`TRIAL_DAYS`], both or neither. The
/// control plane refuses to start when the plan isn't in the catalogue.
fn trial(vars: Vars<'_>) -> Result<Option<Trial>, ConfigError> {
	let most = leptoskit_cloud::operator::MAX_GRANT_DAYS;

	match (read(vars, TRIAL_PLAN), read(vars, TRIAL_DAYS)) {
		(None, None) => Ok(None),
		(Some(_), None) => Err(ConfigError::Missing(TRIAL_DAYS)),
		(None, Some(_)) => Err(ConfigError::Missing(TRIAL_PLAN)),
		(Some(plan), Some(days)) => {
			let days = days
				.parse::<u32>()
				.ok()
				.filter(|days| (1..=most).contains(days))
				.ok_or_else(|| {
					invalid(
						TRIAL_DAYS,
						format!("must be an integer between 1 and {most}"),
					)
				})?;
			Ok(Some(Trial { plan, days }))
		}
	}
}

fn snapshot_from_vars(vars: Vars<'_>) -> EnvironmentSnapshot {
	let mut snapshot = EnvironmentSnapshot::default();
	for &name in TRACKED_CLOUD_ENV_VARS
		.iter()
		.chain(TRACKED_RUNTIME_ENV_VARS.iter())
	{
		if let Some(value) = read(vars, name) {
			snapshot.insert(name, value);
		}
	}
	snapshot
}

fn bool_var(vars: Vars<'_>, name: &'static str, default: bool) -> Result<bool, ConfigError> {
	match read(vars, name).as_deref() {
		None => Ok(default),
		Some("true") => Ok(true),
		Some("false") => Ok(false),
		Some(_) => Err(invalid(name, "must be `true` or `false`")),
	}
}

fn positive_u32(vars: Vars<'_>, name: &'static str) -> Result<Option<u32>, ConfigError> {
	let Some(raw) = read(vars, name) else {
		return Ok(None);
	};
	raw.parse::<u32>()
		.ok()
		.filter(|&v| v >= 1)
		.map(Some)
		.ok_or_else(|| invalid(name, "must be a positive integer"))
}

fn rate_limits(vars: Vars<'_>) -> Result<leptoskit_cloud::server::RateLimits, ConfigError> {
	let mut limits = leptoskit_cloud::server::RateLimits::default();
	if let Some(max) = positive_u32(vars, RATE_LIMIT_PERSON)? {
		limits.person.max = max;
	}
	if let Some(max) = positive_u32(vars, RATE_LIMIT_TOKEN)? {
		limits.token.max = max;
	}
	if let Some(max) = positive_u32(vars, RATE_LIMIT_ORG_TOKENS)? {
		limits.organization_tokens.max = max;
	}
	if let Some(max) = positive_u32(vars, RATE_LIMIT_WORKER)? {
		limits.worker.max = max;
	}
	if let Some(max) = positive_u32(vars, RATE_LIMIT_ANONYMOUS)? {
		limits.anonymous.max = max;
	}
	if let Some(max) = positive_u32(vars, RATE_LIMIT_PAYMENT_PAGES)? {
		limits.payment_pages.max = max;
	}
	Ok(limits)
}

fn shipping_settings(vars: Vars<'_>) -> Result<ShippingSettings, ConfigError> {
	let run_sweeper = bool_var(vars, SWEEPER, true)?;
	let mut settings = ShippingSettings {
		run_sweeper,
		..ShippingSettings::default()
	};
	let max_bytes = i64::MAX as u64;
	if let Some(raw) = read(vars, BACKUP_CAP_BYTES) {
		settings.backup_cap = raw
			.parse::<u64>()
			.ok()
			.filter(|&v| (1..=max_bytes).contains(&v))
			.ok_or_else(|| {
				invalid(
					BACKUP_CAP_BYTES,
					"must be a positive byte count within 63-bit range",
				)
			})?;
	}
	if let Some(raw) = read(vars, RUNTIME_LOG_CAP_BYTES) {
		settings.organization_runtime_log_cap = raw
			.parse::<u64>()
			.ok()
			.filter(|&v| (1..=max_bytes).contains(&v))
			.ok_or_else(|| {
				invalid(
					RUNTIME_LOG_CAP_BYTES,
					"must be a positive byte count within 63-bit range",
				)
			})?;
	}
	if let Some(raw) = read(vars, SWEEP_BATCH) {
		let max_batch = leptoskit_cloud::server::MAX_SWEEP_BATCH;
		settings.sweep_batch = raw
			.parse::<u64>()
			.ok()
			.filter(|&v| (1..=max_batch).contains(&v))
			.ok_or_else(|| {
				invalid(
					SWEEP_BATCH,
					format!("must be an integer between 1 and {max_batch}"),
				)
			})?;
	}
	if let Some(raw) = read(vars, SWEEP_INTERVAL_SECONDS) {
		let seconds = raw
			.parse::<u64>()
			.ok()
			.filter(|&v| (1..=MAX_SWEEP_INTERVAL_SECONDS).contains(&v))
			.ok_or_else(|| {
				invalid(
					SWEEP_INTERVAL_SECONDS,
					format!("must be an integer between 1 and {MAX_SWEEP_INTERVAL_SECONDS}"),
				)
			})?;
		settings.sweep = std::time::Duration::from_secs(seconds);
	}
	if let Some(raw) = read(vars, MAX_CLUSTER_WORKER_CONCURRENCY) {
		let max_concurrency = leptoskit_cloud::server::MAX_CLUSTER_WORKER_CONCURRENCY;
		settings.max_cluster_worker_concurrency = raw
			.parse::<u32>()
			.ok()
			.filter(|&v| (1..=max_concurrency).contains(&v))
			.ok_or_else(|| {
				invalid(
					MAX_CLUSTER_WORKER_CONCURRENCY,
					format!("must be an integer between 1 and {max_concurrency}"),
				)
			})?;
	}
	if let Some(raw) = read(vars, HIBERNATION_AFTER_DAYS) {
		let days = raw
			.parse::<u32>()
			.ok()
			.filter(|&v| v <= MAX_HIBERNATION_DAYS)
			.ok_or_else(|| {
				invalid(
					HIBERNATION_AFTER_DAYS,
					format!("must be an integer between 0 and {MAX_HIBERNATION_DAYS}"),
				)
			})?;
		settings.hibernation_after_days = (days > 0).then_some(days);
	}
	Ok(settings)
}

/// What reads a custom domain's challenge record: [`DNS_RESOLVER`], over
/// `https` except in `--dev`.
fn resolver(vars: Vars<'_>, dev: bool) -> Result<SharedResolver, ConfigError> {
	let endpoint = read(vars, DNS_RESOLVER).unwrap_or_else(|| DEFAULT_DNS_RESOLVER.to_owned());

	if !dev && !endpoint.starts_with("https://") {
		return Err(invalid(DNS_RESOLVER, "must be https"));
	}

	let resolver = DnsOverHttps::new(&endpoint)
		.map_err(|error| invalid(DNS_RESOLVER, format!("is unusable: {error}")))?;
	Ok(Arc::new(resolver))
}

/// The public origin: `https` with no path, or in `--dev`, this machine
/// over `http` (by default, the bind address).
fn origin(vars: Vars<'_>, dev: bool, bind: SocketAddr) -> Result<String, ConfigError> {
	let Some(origin) = read(vars, ORIGIN) else {
		return if dev {
			Ok(format!("http://{bind}"))
		} else {
			Err(ConfigError::Missing(ORIGIN))
		};
	};
	let parsed = url::Url::parse(&origin).map_err(|_| {
		invalid(
			ORIGIN,
			"must be an origin, such as https://cloud.example.com",
		)
	})?;
	let bare = parsed.path() == "/"
		&& parsed.query().is_none()
		&& parsed.fragment().is_none()
		&& parsed.username().is_empty()
		&& parsed.password().is_none();

	if !bare || parsed.host().is_none() {
		return Err(invalid(
			ORIGIN,
			"must be a scheme and host with no path, such as https://cloud.example.com",
		));
	}

	let local = match parsed.host() {
		Some(url::Host::Domain(domain)) => domain == "localhost",
		Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
		Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
		None => false,
	};

	if dev && !local {
		return Err(ConfigError::Dev(format!(
			"is reached on this machine only: set {ORIGIN} to http://localhost:<port> or a \
			 loopback address"
		)));
	}

	if !dev && parsed.scheme() != "https" {
		return Err(invalid(
			ORIGIN,
			"must be https outside --dev: sessions and passkeys need it",
		));
	}

	Ok(origin.trim_end_matches('/').to_owned())
}

/// The signing keys: [`AUTH_KEYS`], or in `--dev` without it, a random key
/// for this run only.
fn keys(vars: Vars<'_>, dev: bool) -> Result<Keys, ConfigError> {
	match read(vars, AUTH_KEYS) {
		Some(text) => {
			Keys::parse(&text).map_err(|error| {
				// The error names a key's ID, never the key.
				invalid(AUTH_KEYS, format!("is invalid: {error}"))
			})
		}
		None if dev => {
			let mut secret = [0_u8; 32];
			getrandom::fill(&mut secret).map_err(|_| {
				ConfigError::Dev("couldn't make a key: the system has no randomness".to_owned())
			})?;
			Ok(Keys::single("dev", secret))
		}
		None => Err(ConfigError::Missing(AUTH_KEYS)),
	}
}

/// The vault's master keys: [`VAULT_KEYS`], or in `--dev` without it, a
/// random key for this run only, so a secret stored in one run can't be
/// read in the next.
fn vault_keys(vars: Vars<'_>, auth: Option<&Keys>, dev: bool) -> Result<Keys, ConfigError> {
	match read(vars, VAULT_KEYS) {
		Some(text) => {
			let keys = Keys::parse(&text).map_err(|error| {
				// The error names a key's ID, never the key.
				invalid(VAULT_KEYS, format!("is invalid: {error}"))
			})?;

			// One leaked key must not open both sessions and secrets,
			// whatever each variable calls it.
			if auth.is_some_and(|auth| auth.shares_key_with(&keys)) {
				return Err(invalid(
					VAULT_KEYS,
					format!("must not hold a key that is in {AUTH_KEYS}: make it its own"),
				));
			}

			Ok(keys)
		}
		None if dev => {
			let mut secret = [0_u8; 32];
			getrandom::fill(&mut secret).map_err(|_| {
				ConfigError::Dev("couldn't make a key: the system has no randomness".to_owned())
			})?;
			Ok(Keys::single("dev", secret))
		}
		None => Err(ConfigError::Missing(VAULT_KEYS)),
	}
}

/// The object store: S3 when [`S3_ENDPOINT`] is set, and in `--dev` without
/// it, a directory: [`STORAGE_DIR`], or one under the system's temporary
/// directory.
fn storage(vars: Vars<'_>, dev: bool) -> Result<StorageConfig, ConfigError> {
	if !dev && read(vars, STORAGE_DIR).is_some() {
		return Err(invalid(
			STORAGE_DIR,
			format!("is for --dev only: set {S3_ENDPOINT} and its buckets"),
		));
	}

	let Some(endpoint) = read(vars, S3_ENDPOINT) else {
		return if dev {
			let directory = read(vars, STORAGE_DIR).map_or_else(
				|| std::env::temp_dir().join("leptoskit-cloud-dev-storage"),
				std::path::PathBuf::from,
			);
			Ok(StorageConfig::Local { directory })
		} else {
			Err(ConfigError::Missing(S3_ENDPOINT))
		};
	};
	let endpoint = url::Url::parse(&endpoint)
		.ok()
		.filter(|url| matches!(url.scheme(), "https" | "http") && url.host().is_some())
		.ok_or_else(|| {
			invalid(
				S3_ENDPOINT,
				"must be an http(s) address, such as https://s3.example.com",
			)
		})?;
	let path_style = match read(vars, S3_PATH_STYLE).as_deref() {
		None | Some("false") => false,
		Some("true") => true,
		Some(_) => return Err(invalid(S3_PATH_STYLE, "must be `true` or `false`")),
	};
	let checksum_headers = match read(vars, S3_CHECKSUM_HEADERS).as_deref() {
		None | Some("true") => true,
		Some("false") => false,
		Some(_) => return Err(invalid(S3_CHECKSUM_HEADERS, "must be `true` or `false`")),
	};

	Ok(StorageConfig::S3(S3Config {
		endpoint,
		region: read(vars, S3_REGION).unwrap_or_else(|| "auto".to_owned()),
		sources_bucket: required(vars, S3_SOURCES_BUCKET)?,
		logs_bucket: required(vars, S3_LOGS_BUCKET)?,
		access_key_id: required(vars, S3_ACCESS_KEY_ID)?,
		secret_access_key: SecretValue::new(required(vars, S3_SECRET_ACCESS_KEY)?),
		path_style,
		checksum_headers,
	}))
}

/// The price catalogue at [`PRICE_CATALOGUE`]'s path, if it names one.
fn catalogue(vars: Vars<'_>) -> Result<Option<Catalogue>, ConfigError> {
	let Some(path) = read(vars, PRICE_CATALOGUE) else {
		return Ok(None);
	};
	let text = std::fs::read_to_string(&path)
		.map_err(|error| invalid(PRICE_CATALOGUE, format!("can't be read: {error}")))?;

	catalogue_from_json(&text)
		.map(Some)
		.map_err(|error| invalid(PRICE_CATALOGUE, error.to_string()))
}

/// [`LOCATION_HEADERS`]: an edge network's name, or two headers' names.
fn location_headers(vars: Vars<'_>) -> Result<Option<EdgeHeaders>, ConfigError> {
	let Some(value) = read(vars, LOCATION_HEADERS) else {
		return Ok(None);
	};
	let named = |name: &str| {
		!name.is_empty()
			&& name
				.bytes()
				.all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
	};

	match value.trim().to_ascii_lowercase().as_str() {
		"cloudflare" => Ok(Some(EdgeHeaders::cloudflare())),
		"vercel" => Ok(Some(EdgeHeaders::vercel())),
		"cloudfront" => Ok(Some(EdgeHeaders::cloudfront())),
		pair => match pair.split_once(',') {
			Some((city, country)) if named(city.trim()) && named(country.trim()) => {
				Ok(Some(EdgeHeaders::new(city.trim(), country.trim())))
			}
			_ => Err(invalid(
				LOCATION_HEADERS,
				"is `cloudflare`, `vercel`, `cloudfront`, or the city's and the country's \
				 headers, such as `x-geo-city,x-geo-country`"
					.to_owned(),
			)),
		},
	}
}

/// [`CLIENT_IP_HEADER`], when it is a header's name.
fn client_ip_header(vars: Vars<'_>) -> Result<Option<String>, ConfigError> {
	let Some(header) = read(vars, CLIENT_IP_HEADER) else {
		return Ok(None);
	};

	if header.is_empty()
		|| !header
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
	{
		return Err(invalid(
			CLIENT_IP_HEADER,
			"is a header's name, such as `x-real-ip`".to_owned(),
		));
	}

	let header = header.to_ascii_lowercase();

	// These are lists a client starts and each proxy adds to, so part of
	// their value is whatever the client sent.
	if matches!(header.as_str(), "x-forwarded-for" | "forwarded") {
		return Err(invalid(
			CLIENT_IP_HEADER,
			format!(
				"is a header holding one address that the proxy sets itself, such as `x-real-ip`; \
				 `{header}` is a list the client can write the start of"
			),
		));
	}

	Ok(Some(header))
}

/// How payment is taken: [`STRIPE_KEY`], [`STRIPE_WEBHOOK_SECRET`] and
/// [`STRIPE_PRICES`] together, or none of them. A test key is taken in
/// `--dev`, and elsewhere only with [`STRIPE_TEST_MODE`]: with one, a made
/// up card buys a plan.
fn payments(vars: Vars<'_>, dev: bool) -> Result<Option<PaymentsConfig>, ConfigError> {
	let Some(key) = read(vars, STRIPE_KEY) else {
		for name in [
			STRIPE_WEBHOOK_SECRET,
			STRIPE_PRICES,
			STRIPE_METER_EVENTS,
			STRIPE_AUTOMATIC_TAX,
			STRIPE_TEST_MODE,
		] {
			if read(vars, name).is_some() {
				return Err(invalid(name, format!("is set without {STRIPE_KEY}")));
			}
		}

		return Ok(None);
	};
	// The error never repeats the key.
	let stripe =
		Stripe::new(&key).map_err(|error| invalid(STRIPE_KEY, format!("is unusable: {error}")))?;
	let livemode = Stripe::is_live_key(&key);
	let test_mode = match read(vars, STRIPE_TEST_MODE).as_deref() {
		None | Some("false") => false,
		Some("true") => true,
		Some(_) => return Err(invalid(STRIPE_TEST_MODE, "is `true` or `false`".to_owned())),
	};

	if livemode && test_mode {
		return Err(invalid(
			STRIPE_TEST_MODE,
			format!("is `true`, and {STRIPE_KEY} is a live key"),
		));
	}

	let webhook_secret = required(vars, STRIPE_WEBHOOK_SECRET)?;
	let mut prices = BTreeMap::new();

	for pair in required(vars, STRIPE_PRICES)?.split(',') {
		let Some((plan, price)) = pair.trim().split_once('=') else {
			return Err(invalid(
				STRIPE_PRICES,
				"is a list of `plan=price` pairs, such as `pro=price_123`".to_owned(),
			));
		};

		if prices
			.insert(plan.trim().to_owned(), price.trim().to_owned())
			.is_some()
		{
			return Err(invalid(
				STRIPE_PRICES,
				format!("names `{}` twice", plan.trim()),
			));
		}
	}

	let mut meter_events = BTreeMap::new();

	if let Some(raw) = read(vars, STRIPE_METER_EVENTS) {
		for pair in raw.split(',') {
			let Some((meter, event_name)) = pair.trim().split_once('=') else {
				return Err(invalid(
					STRIPE_METER_EVENTS,
					"is a list of `meter=event_name` pairs, such as \
					 `compute_seconds_xs=lk_compute_seconds_xs`"
						.to_owned(),
				));
			};
			let meter = meter.trim();
			let event_name = event_name.trim();
			if meter.parse::<leptoskit_cloud::pricing::Meter>().is_err() {
				return Err(invalid(
					STRIPE_METER_EVENTS,
					format!("names unknown meter `{meter}`"),
				));
			}
			if !leptoskit_cloud::server::is_meter_event_name(event_name) {
				return Err(invalid(
					STRIPE_METER_EVENTS,
					format!("has an invalid meter event name for `{meter}`"),
				));
			}
			if meter_events
				.insert(meter.to_owned(), event_name.to_owned())
				.is_some()
			{
				return Err(invalid(
					STRIPE_METER_EVENTS,
					format!("names `{meter}` twice"),
				));
			}
		}
	}

	let automatic_tax = match read(vars, STRIPE_AUTOMATIC_TAX).as_deref() {
		None | Some("false") => false,
		Some("true") => true,
		Some(_) => {
			return Err(invalid(
				STRIPE_AUTOMATIC_TAX,
				"is `true` or `false`".to_owned(),
			));
		}
	};
	// Last, so what else is wrong with the variables is said first.
	if !livemode && !test_mode && !dev {
		return Err(invalid(
			STRIPE_KEY,
			format!(
				"is a test key: with one, a made up card buys a plan. Use a live key, or set \
				 {STRIPE_TEST_MODE}=true for a control plane nobody pays"
			),
		));
	}

	Ok(Some(PaymentsConfig {
		provider: Arc::new(stripe),
		webhook_secret,
		livemode,
		prices,
		meter_events,
		automatic_tax,
	}))
}

/// On-chain Solana Subscriptions billing: either [`SOLANA_RPC_URL`] together
/// with [`SOLANA_MERCHANT`], [`SOLANA_MINT`], [`SOLANA_PLANS`], and
/// [`PRICE_CATALOGUE`], or none of them.
fn solana_payments(vars: Vars<'_>) -> Result<Option<SolanaPaymentsConfig>, ConfigError> {
	let Some(rpc_url) = read(vars, SOLANA_RPC_URL) else {
		for other in [
			SOLANA_CLUSTER,
			SOLANA_PROGRAM_ID,
			SOLANA_MERCHANT,
			SOLANA_MINT,
			SOLANA_TOKEN_PROGRAM,
			SOLANA_PLANS,
			SOLANA_OVERAGES,
			SOLANA_COLLECTION_RATE,
		] {
			if read(vars, other).is_some() {
				return Err(invalid(other, format!("needs {SOLANA_RPC_URL}")));
			}
		}

		return Ok(None);
	};

	if read(vars, PRICE_CATALOGUE).is_none() {
		return Err(ConfigError::Missing(PRICE_CATALOGUE));
	}

	let rpc = HttpSolanaRpc::new(&rpc_url).map_err(|error| invalid(SOLANA_RPC_URL, error))?;
	let rpc_url_public = rpc.public_endpoint().to_owned();
	let cluster = read(vars, SOLANA_CLUSTER).unwrap_or_else(|| "mainnet-beta".to_owned());
	if cluster.is_empty()
		|| cluster.len() > 64
		|| !cluster.bytes().all(|byte| byte.is_ascii_graphic())
	{
		return Err(invalid(
			SOLANA_CLUSTER,
			"must be a cluster name such as `mainnet-beta`, `devnet`, or `localnet`",
		));
	}

	let program_id = match read(vars, SOLANA_PROGRAM_ID) {
		Some(raw) => parse_solana_var(SOLANA_PROGRAM_ID, &raw)?,
		None => subscriptions_program_id(),
	};
	let merchant = parse_solana_var(SOLANA_MERCHANT, &required(vars, SOLANA_MERCHANT)?)?;
	let mint = parse_solana_var(SOLANA_MINT, &required(vars, SOLANA_MINT)?)?;
	let token_program = match read(vars, SOLANA_TOKEN_PROGRAM) {
		Some(raw) => {
			let parsed = parse_solana_var(SOLANA_TOKEN_PROGRAM, &raw)?;
			if parsed != spl_token_program_id() && parsed != token_2022_program_id() {
				return Err(invalid(
					SOLANA_TOKEN_PROGRAM,
					"must be the SPL Token or Token-2022 program ID",
				));
			}
			parsed
		}
		None => spl_token_program_id(),
	};
	let plans = parse_solana_plans(&required(vars, SOLANA_PLANS)?, &program_id, &merchant)?;
	let allow_overages = bool_var(vars, SOLANA_OVERAGES, false)?;

	Ok(Some(SolanaPaymentsConfig {
		rpc: Arc::new(rpc),
		rpc_url_public,
		cluster,
		program_id,
		merchant,
		mint,
		token_program,
		plans,
		allow_overages,
		collection_rate: read(vars, SOLANA_COLLECTION_RATE).and_then(|raw| {
			raw.parse()
				.inspect_err(|_| {
					eprintln!("invalid {SOLANA_COLLECTION_RATE}: new Solana collections disabled");
				})
				.ok()
		}),
	}))
}

fn parse_solana_var(name: &'static str, raw: &str) -> Result<SolanaAddress, ConfigError> {
	SolanaAddress::parse(raw).map_err(|_| invalid(name, "must be a valid base58 Solana address"))
}

fn parse_solana_plans(
	raw: &str,
	program_id: &SolanaAddress,
	merchant: &SolanaAddress,
) -> Result<BTreeMap<String, SolanaPlanSpec>, ConfigError> {
	let mut plans = BTreeMap::new();
	let mut seen_ids = std::collections::BTreeSet::new();

	for entry in raw.split(',') {
		let entry = entry.trim();
		let Some((slug, spec)) = entry.split_once('=') else {
			return Err(invalid(
				SOLANA_PLANS,
				"is a list of `plan=plan_id:amount:period_hours:created_at` entries, such as \
				 `pro=1:29000000:720:1700000000`",
			));
		};
		let slug = slug.trim();
		if slug.is_empty() {
			return Err(invalid(SOLANA_PLANS, "contains an empty plan slug"));
		}
		let parts: Vec<&str> = spec.trim().split(':').collect();
		if parts.len() != 4 {
			return Err(invalid(
				SOLANA_PLANS,
				format!("entry for `{slug}` must be `plan_id:amount:period_hours:created_at`"),
			));
		}
		let plan_id = parts[0]
			.parse::<u64>()
			.map_err(|_| invalid(SOLANA_PLANS, format!("invalid plan_id for `{slug}`")))?;
		let amount = parts[1]
			.parse::<u64>()
			.ok()
			.filter(|&value| value > 0)
			.ok_or_else(|| {
				invalid(
					SOLANA_PLANS,
					format!("amount for `{slug}` must be a positive integer"),
				)
			})?;
		let period_hours = parts[2]
			.parse::<u64>()
			.ok()
			.filter(|&value| value > 0)
			.ok_or_else(|| {
				invalid(
					SOLANA_PLANS,
					format!("period_hours for `{slug}` must be a positive integer"),
				)
			})?;
		let created_at = parts[3]
			.parse::<i64>()
			.map_err(|_| invalid(SOLANA_PLANS, format!("invalid created_at for `{slug}`")))?;
		if !seen_ids.insert(plan_id) {
			return Err(invalid(
				SOLANA_PLANS,
				format!("uses on-chain plan_id `{plan_id}` twice"),
			));
		}
		let plan_pda = find_plan(program_id, merchant, plan_id)
			.ok_or_else(|| {
				invalid(
					SOLANA_PLANS,
					format!("could not derive canonical Plan PDA for `{slug}`"),
				)
			})?
			.address;
		if plans
			.insert(
				slug.to_owned(),
				SolanaPlanSpec {
					plan_id,
					plan_pda,
					amount,
					period_hours,
					created_at,
				},
			)
			.is_some()
		{
			return Err(invalid(SOLANA_PLANS, format!("names `{slug}` twice")));
		}
	}

	if plans.is_empty() {
		return Err(invalid(
			SOLANA_PLANS,
			"must configure at least one plan".to_owned(),
		));
	}

	Ok(plans)
}

/// An OAuth app: both its ID and secret, or neither.
fn oauth_app(
	vars: Vars<'_>,
	id: &'static str,
	secret: &'static str,
) -> Result<Option<OAuthApp>, ConfigError> {
	match (read(vars, id), read(vars, secret)) {
		(Some(client_id), Some(client_secret)) => Ok(Some(OAuthApp {
			client_id,
			client_secret,
		})),
		(None, None) => Ok(None),
		(Some(_), None) => Err(ConfigError::Missing(secret)),
		(None, Some(_)) => Err(ConfigError::Missing(id)),
	}
}

#[cfg(test)]
mod tests {
	use std::collections::HashMap;

	use super::*;

	const KEY: &str = "k1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
	const VAULT_KEY: &str = "v1:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBA";
	const SMTP: &str = "smtp://user:hunter2@127.0.0.1:2525";

	fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
		let map: HashMap<String, String> = pairs
			.iter()
			.map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
			.collect();
		move |name| map.get(name).cloned()
	}

	fn production() -> Vec<(&'static str, &'static str)> {
		vec![
			(DATABASE_URL, "sqlite://cloud.db"),
			(ORIGIN, "https://cloud.example.com"),
			(AUTH_KEYS, KEY),
			(VAULT_KEYS, VAULT_KEY),
			(SMTP_URL, SMTP),
			(MAIL_FROM, "Cloud <cloud@example.com>"),
			(APPS_DOMAIN, "apps.example.com"),
			(REGISTRY, "registry.example.com/leptoskit"),
			(S3_ENDPOINT, "https://s3.example.com"),
			(S3_SOURCES_BUCKET, "sources"),
			(S3_LOGS_BUCKET, "logs"),
			(S3_ACCESS_KEY_ID, "AKIDEXAMPLE"),
			(S3_SECRET_ACCESS_KEY, "wJalrXUtnFEMI-hunter3"), // gitleaks:allow (fake key)
		]
	}

	fn without(name: &str) -> Vec<(&'static str, &'static str)> {
		production()
			.into_iter()
			.filter(|(variable, _)| *variable != name)
			.collect()
	}

	fn error(pairs: &[(&str, &str)], dev: bool) -> String {
		ServeConfig::from_vars(&vars(pairs), dev)
			.expect_err("refused")
			.to_string()
	}

	#[tokio::test]
	async fn a_complete_environment_serves() {
		let config = ServeConfig::from_vars(&vars(&production()), false).expect("valid");
		assert_eq!(config.bind, DEFAULT_BIND);
		assert_eq!(config.control.origin, "https://cloud.example.com");
		assert_eq!(config.control.default_region, DEFAULT_REGION);
		assert!(config.control.dev.is_none());
		assert!(config.control.github.is_none());
		assert!(!format!("{config:?}").contains("hunter2"));
		assert!(!format!("{config:?}").contains("hunter3"));
		assert_eq!(config.control.apps_domain, "apps.example.com");
		assert!(config.control.catalogue.is_none());
		let StorageConfig::S3(s3) = &config.control.storage else {
			panic!("an S3 store");
		};
		assert_eq!((s3.region.as_str(), s3.path_style), ("auto", false));
		assert_eq!(s3.secret_access_key.expose(), "wJalrXUtnFEMI-hunter3");
	}

	#[test]
	fn a_relay_is_right_under_the_apps_domain() {
		let with = |relay: &'static str| {
			let mut pairs = without("");
			pairs.push((RELAY, relay));
			pairs
		};

		for wrong in [
			"http://relay.apps.example.com",
			"https://relay.example.com",
			"https://apps.example.com",
			"https://a.relay.apps.example.com",
			"https://re-lay.apps.example.com",
			"https://relayapps.example.com",
			"https://relay.apps.example.com/path",
			"relay.apps.example.com",
		] {
			let message = error(&with(wrong), false);
			assert!(message.starts_with(RELAY), "{wrong}: {message}");
			RelayConfig::from_vars(&vars(&with(wrong))).expect_err(wrong);
		}

		assert_eq!(error_of_relay(&production()), format!("set {RELAY}"));
		let config = RelayConfig::from_vars(&vars(&with("https://relay.apps.example.com/")))
			.expect("a relay");
		assert_eq!(config.relay, "https://relay.apps.example.com");
		assert_eq!(config.base.as_str(), "https://apps.example.com/");
		assert_eq!(config.origin, "https://cloud.example.com");
		assert_eq!(config.keys, "https://cloud.example.com/oauth/jwks");
	}

	#[test]
	fn a_relay_reads_no_secret() {
		let pairs = [
			(ORIGIN, "https://cloud.example.com"),
			(APPS_DOMAIN, "apps.example.com"),
			(RELAY, "https://relay.apps.example.com"),
			(RELAY_KEYS, "http://control.cloud.svc/oauth/jwks"),
			(BIND, "0.0.0.0:8080"),
		];
		let config = RelayConfig::from_vars(&vars(&pairs)).expect("a relay");
		assert_eq!(config.keys, "http://control.cloud.svc/oauth/jwks");
		assert_eq!(config.bind.port(), 8080);
		let mut wrong = pairs;
		wrong[3].1 = "file:///etc/keys";
		assert!(error_of_relay(&wrong).starts_with(RELAY_KEYS));
	}

	fn error_of_relay(pairs: &[(&str, &str)]) -> String {
		RelayConfig::from_vars(&vars(pairs))
			.expect_err("refused")
			.to_string()
	}

	#[test]
	fn nothing_secret_is_defaulted() {
		for name in [
			AUTH_KEYS,
			VAULT_KEYS,
			SMTP_URL,
			MAIL_FROM,
			ORIGIN,
			DATABASE_URL,
			APPS_DOMAIN,
			S3_ENDPOINT,
			S3_SOURCES_BUCKET,
			S3_LOGS_BUCKET,
			S3_ACCESS_KEY_ID,
			S3_SECRET_ACCESS_KEY,
		] {
			assert_eq!(error(&without(name), false), format!("set {name}"));
		}
	}

	#[tokio::test]
	async fn bad_values_are_named_without_repeating_them() {
		let mut pairs = without(AUTH_KEYS);
		pairs.push((AUTH_KEYS, "k1:not-a-key-at-all-secretish"));
		let message = error(&pairs, false);
		assert!(message.starts_with(AUTH_KEYS), "{message}");
		assert!(!message.contains("secretish"), "{message}");

		let mut pairs = without(VAULT_KEYS);
		pairs.push((VAULT_KEYS, "v1:not-a-key-at-all-secretish"));
		let message = error(&pairs, false);
		assert!(message.starts_with(VAULT_KEYS), "{message}");
		assert!(!message.contains("secretish"), "{message}");

		// The vault's keys are its own: one leaked variable mustn't open
		// both sessions and secrets.
		let mut pairs = without(VAULT_KEYS);
		pairs.push((VAULT_KEYS, KEY));
		let message = error(&pairs, false);
		assert!(
			message.contains("must not hold a key that is in"),
			"{message}"
		);
		assert!(!message.contains("AAAA"), "{message}");

		// The same key under another name, beside one of its own, is still
		// the same key.
		let renamed = format!(
			"{VAULT_KEY},other-name:{}",
			KEY.split_once(':').expect("id:key").1
		);
		let mut pairs = without(VAULT_KEYS);
		pairs.push((VAULT_KEYS, &renamed));
		let message = error(&pairs, false);
		assert!(
			message.contains("must not hold a key that is in"),
			"{message}"
		);

		for (name, value, expected) in [
			(ORIGIN, "http://cloud.example.com", "must be https"),
			(
				DNS_RESOLVER,
				"http://dns.example.com/dns-query",
				"must be https",
			),
			(
				DNS_RESOLVER,
				"https://dns.example.com/q?name=x",
				"is unusable",
			),
			(ORIGIN, "https://cloud.example.com/path", "no path"),
			(DATABASE_URL, "mysql://x", "must start with"),
			(BIND, "everywhere", "must be an address"),
			(DEFAULT_REGION_VAR, "Mars!", "isn't a region name"),
			(S3_ENDPOINT, "s3.example.com", "must be an http(s) address"),
			(S3_PATH_STYLE, "yes", "must be `true` or `false`"),
			(STORAGE_DIR, "/var/objects", "is for --dev only"),
			(PRICE_CATALOGUE, "/nonexistent/prices.json", "can't be read"),
		] {
			let mut pairs = without(name);
			pairs.push((name, value));
			let message = error(&pairs, false);
			assert!(message.contains(expected), "{name}: {message}");
		}
	}

	#[tokio::test]
	async fn images_go_to_the_cloud_unless_an_outside_registry_is_named() {
		let zot = "zot.registry.svc.cluster.local:5000/leptoskit";
		let outside = "registry.example.com/leptoskit";

		for (registry, images, expected) in [
			(None, None, None),
			(Some(outside), None, Some(outside)),
			(Some(zot), None, None),
			(Some(zot), Some("registry"), Some(zot)),
			(Some(outside), Some("cloud"), None),
			(None, Some("cloud"), None),
		] {
			let mut pairs = without(REGISTRY);
			pairs.extend(registry.map(|value| (REGISTRY, value)));
			pairs.extend(images.map(|value| (IMAGES, value)));
			let config = ServeConfig::from_vars(&vars(&pairs), false).expect("valid");
			assert_eq!(
				config.control.registry.as_deref(),
				expected,
				"{registry:?} and {images:?}"
			);
		}

		let mut pairs = without(REGISTRY);
		pairs.push((IMAGES, "registry"));
		assert_eq!(error(&pairs, false), format!("set {REGISTRY}"));
		pairs.push((IMAGES, "elsewhere"));
		assert!(error(&pairs, false).contains(IMAGES));
	}

	#[tokio::test]
	async fn an_oauth_app_needs_both_halves() {
		let mut pairs = production();
		pairs.push((GITHUB_CLIENT_ID, "abc"));
		assert_eq!(error(&pairs, false), format!("set {GITHUB_CLIENT_SECRET}"));
		pairs.push((GITHUB_CLIENT_SECRET, "shh"));
		let config = ServeConfig::from_vars(&vars(&pairs), false).expect("valid");
		let github = config.control.github.expect("GitHub");
		assert_eq!(github.client_id, "abc");
		assert!(!format!("{github:?}").contains("shh"));
	}

	#[test]
	fn development_stays_on_this_machine() {
		let local = [(DATABASE_URL, "sqlite::memory:")];
		let config = ServeConfig::from_vars(&vars(&local), true).expect("valid");
		assert_eq!(config.control.origin, "http://127.0.0.1:8080");
		assert!(config.control.dev.is_some());
		assert_eq!(config.control.apps_domain, DEV_APPS_DOMAIN);
		assert_eq!(config.control.registry, None);
		assert!(matches!(
			config.control.storage,
			StorageConfig::Local { .. }
		));

		// A free port is reached at the port it gets.
		let any_port = [(DATABASE_URL, "sqlite::memory:"), (BIND, "127.0.0.1:0")];
		let config = ServeConfig::from_vars(&vars(&any_port), true).expect("valid");
		let bound = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4321);
		assert_eq!(config.control_for(bound).origin, "http://127.0.0.1:4321");

		let everywhere = [(DATABASE_URL, "sqlite::memory:"), (BIND, "0.0.0.0:8080")];
		assert!(error(&everywhere, true).contains("loopback"));
		let remote = [
			(DATABASE_URL, "sqlite::memory:"),
			(ORIGIN, "https://cloud.example.com"),
		];
		assert!(error(&remote, true).contains("this machine only"));
	}

	#[tokio::test]
	async fn a_price_catalogue_is_read_from_its_file() {
		let directory = tempfile::tempdir().expect("a directory");
		let path = directory.path().join("prices.json");
		let path_text = path.to_string_lossy().into_owned();
		let mut pairs: Vec<(&str, &str)> = production();
		pairs.push((PRICE_CATALOGUE, &path_text));

		std::fs::write(&path, r#"{"currency": "usd", "plans": []}"#).expect("written");
		let message = error(&pairs, false);
		assert!(
			message.starts_with(PRICE_CATALOGUE) && message.contains("at least one plan"),
			"{message}"
		);

		std::fs::write(
			&path,
			r#"{"currency": "usd", "plans": [{"id": "hobby", "name": "Hobby", "monthly": 0}]}"#,
		)
		.expect("written");
		let config = ServeConfig::from_vars(&vars(&pairs), false).expect("valid");
		let catalogue = config.control.catalogue.expect("a catalogue");
		assert_eq!(catalogue.plans().len(), 1);
	}

	#[tokio::test]
	async fn a_proxys_header_is_a_headers_name() {
		let mut pairs = production();
		let config = ServeConfig::from_vars(&vars(&pairs), false).expect("valid");
		assert_eq!(config.control.client_ip_header, None);
		pairs.push((CLIENT_IP_HEADER, "X-Real-IP"));
		let config = ServeConfig::from_vars(&vars(&pairs), false).expect("valid");
		assert_eq!(
			config.control.client_ip_header.as_deref(),
			Some("x-real-ip")
		);
		pairs.pop();
		pairs.push((CLIENT_IP_HEADER, "x-real-ip: 1.2.3.4"));
		let refused = error(&pairs, false);
		assert!(refused.starts_with(CLIENT_IP_HEADER), "{refused}");

		// A list the client writes the start of is nobody's word.
		for list in ["X-Forwarded-For", "forwarded"] {
			pairs.pop();
			pairs.push((CLIENT_IP_HEADER, list));
			let refused = error(&pairs, false);
			assert!(
				refused.starts_with(CLIENT_IP_HEADER) && refused.contains("is a list"),
				"{refused}"
			);
		}
	}

	#[tokio::test]
	async fn the_edges_location_headers_are_its_name_or_two_headers() {
		let mut pairs = production();
		let config = ServeConfig::from_vars(&vars(&pairs), false).expect("valid");
		assert_eq!(config.control.location_headers, None);

		for (value, headers) in [
			("cloudflare", EdgeHeaders::cloudflare()),
			("Vercel", EdgeHeaders::vercel()),
			("cloudfront", EdgeHeaders::cloudfront()),
			(
				"X-Geo-City, x-geo-country",
				EdgeHeaders::new("x-geo-city", "x-geo-country"),
			),
		] {
			pairs.push((LOCATION_HEADERS, value));
			let config = ServeConfig::from_vars(&vars(&pairs), false).expect("valid");
			assert_eq!(config.control.location_headers, Some(headers), "{value}");
			pairs.pop();
		}

		for value in ["fastly", "x-geo-city", "x-geo-city,", "city: x,country"] {
			pairs.push((LOCATION_HEADERS, value));
			let refused = error(&pairs, false);
			assert!(refused.starts_with(LOCATION_HEADERS), "{value}: {refused}");
			pairs.pop();
		}
	}

	#[tokio::test]
	async fn stripe_is_all_of_its_variables_or_none() {
		let directory = tempfile::tempdir().expect("a directory");
		let path = directory.path().join("prices.json");
		let path_text = path.to_string_lossy().into_owned();
		std::fs::write(
			&path,
			r#"{"currency": "usd", "plans": [
				{"id": "hobby", "name": "Hobby", "monthly": 0},
				{"id": "pro", "name": "Pro", "monthly": 100, "spend_cap": 100}
			]}"#,
		)
		.expect("written");
		let mut pairs: Vec<(&str, &str)> = production();
		pairs.push((PRICE_CATALOGUE, &path_text));
		let with = |extra: &[(&'static str, &'static str)]| {
			let mut pairs = pairs.clone();
			pairs.extend_from_slice(extra);
			pairs
		};
		let config = ServeConfig::from_vars(&vars(&pairs), false).expect("valid");
		assert!(config.control.payments.is_none());

		let alone = error(&with(&[(STRIPE_PRICES, "pro=price_1")]), false);
		assert!(alone.starts_with(STRIPE_PRICES), "{alone}");
		let key = (STRIPE_KEY, "rk_test_made_up"); // gitleaks:allow (fake key)
		let no_secret = error(&with(&[key, (STRIPE_PRICES, "pro=price_1")]), false);
		assert!(no_secret.contains(STRIPE_WEBHOOK_SECRET), "{no_secret}");
		let secret = (STRIPE_WEBHOOK_SECRET, "whsec_made_up_for_the_tests");
		let publishable = error(
			&with(&[
				(STRIPE_KEY, "pk_test_made_up"),
				secret,
				(STRIPE_PRICES, "pro=price_1"),
			]),
			false,
		);
		assert!(
			publishable.starts_with(STRIPE_KEY) && !publishable.contains("pk_test_made_up"),
			"{publishable}"
		);
		let unpaired = error(&with(&[key, secret, (STRIPE_PRICES, "pro")]), false);
		assert!(unpaired.starts_with(STRIPE_PRICES), "{unpaired}");
		let twice = error(
			&with(&[key, secret, (STRIPE_PRICES, "pro=price_1,pro=price_2")]),
			false,
		);
		assert!(twice.contains("twice"), "{twice}");

		let complete = with(&[
			key,
			secret,
			(STRIPE_PRICES, "pro=price_1"),
			(STRIPE_AUTOMATIC_TAX, "true"),
		]);
		// A test key buys a plan with a made up card, so it is asked for.
		let test_key = error(&complete, false);
		assert!(
			test_key.starts_with(STRIPE_KEY) && test_key.contains(STRIPE_TEST_MODE),
			"{test_key}"
		);
		let mut staging = complete.clone();
		staging.push((STRIPE_TEST_MODE, "true"));
		let config = ServeConfig::from_vars(&vars(&staging), false).expect("valid");
		let payments = config.control.payments.expect("payments");
		assert_eq!(payments.prices["pro"], "price_1");
		assert!(payments.automatic_tax);
		assert!(!payments.livemode);
		assert!(!format!("{payments:?}").contains("whsec_made_up"));

		let live = (STRIPE_KEY, "rk_live_made_up"); // gitleaks:allow (fake key)
		let mut paid = with(&[live, secret, (STRIPE_PRICES, "pro=price_1")]);
		let config = ServeConfig::from_vars(&vars(&paid), false).expect("valid");
		assert!(config.control.payments.expect("payments").livemode);
		paid.push((STRIPE_TEST_MODE, "true"));
		let mixed = error(&paid, false);
		assert!(mixed.starts_with(STRIPE_TEST_MODE), "{mixed}");
	}

	#[tokio::test]
	async fn path_style_buckets_for_stores_that_need_them() {
		let mut pairs = production();
		pairs.push((S3_PATH_STYLE, "true"));
		pairs.push((S3_REGION, "us-east-1"));
		let config = ServeConfig::from_vars(&vars(&pairs), false).expect("valid");
		let StorageConfig::S3(s3) = config.control.storage else {
			panic!("an S3 store");
		};
		assert_eq!((s3.region.as_str(), s3.path_style), ("us-east-1", true));
	}

	#[tokio::test]
	async fn validates_bootstrap_operator_email_and_byte_caps() {
		let mut pairs = production();
		pairs.push((BOOTSTRAP_OPERATOR_EMAIL, "not-an-email"));
		let bad_email = error(&pairs, false);
		assert!(
			bad_email.starts_with(BOOTSTRAP_OPERATOR_EMAIL),
			"{bad_email}"
		);

		let mut pairs = production();
		pairs.push((BACKUP_CAP_BYTES, "9223372036854775808"));
		let bad_backup = error(&pairs, false);
		assert!(bad_backup.starts_with(BACKUP_CAP_BYTES), "{bad_backup}");

		let mut pairs = production();
		pairs.push((RUNTIME_LOG_CAP_BYTES, "0"));
		let bad_log_cap = error(&pairs, false);
		assert!(
			bad_log_cap.starts_with(RUNTIME_LOG_CAP_BYTES),
			"{bad_log_cap}"
		);

		let mut pairs = production();
		pairs.push((BOOTSTRAP_OPERATOR_EMAIL, "OPS@Example.COM"));
		pairs.push((BACKUP_CAP_BYTES, "1048576"));
		pairs.push((RUNTIME_LOG_CAP_BYTES, "2097152"));
		let ok = ServeConfig::from_vars(&vars(&pairs), false).expect("valid");
		assert_eq!(
			ok.bootstrap_operator_email.as_deref(),
			Some("ops@example.com")
		);
		assert_eq!(ok.control.shipping.backup_cap, 1_048_576);
		assert_eq!(ok.control.shipping.organization_runtime_log_cap, 2_097_152);
	}

	#[tokio::test]
	async fn configures_pool_rate_limits_sweeper_and_invite_only() {
		// Defaults on SQLite.
		let base = ServeConfig::from_vars(&vars(&production()), false).expect("valid");
		assert_eq!(base.db_max_connections, DEFAULT_SQLITE_MAX_CONNECTIONS);
		assert!(!base.control.invite_only);
		assert!(!base.control.distributed_throttle);
		assert_eq!(
			base.control.shipping.sweep_batch,
			ShippingSettings::default().sweep_batch
		);
		assert_eq!(
			base.control.shipping.sweep,
			ShippingSettings::default().sweep
		);
		assert_eq!(
			base.control.shipping.max_cluster_worker_concurrency,
			ShippingSettings::default().max_cluster_worker_concurrency
		);
		assert_eq!(base.control.shipping.hibernation_after_days, None);
		assert_eq!(
			base.control.rate_limits.person.max,
			leptoskit_cloud::server::RateLimits::default().person.max
		);

		// Defaults on Postgres (32 connections).
		#[cfg(feature = "postgres")]
		{
			let mut pg = without(DATABASE_URL);
			pg.push((DATABASE_URL, "postgres://user:pass@127.0.0.1:5432/cloud"));
			let pg_cfg = ServeConfig::from_vars(&vars(&pg), false).expect("valid postgres");
			assert_eq!(pg_cfg.db_max_connections, DEFAULT_POSTGRES_MAX_CONNECTIONS);
		}

		// Valid overrides for every scaling and launch knob.
		let mut custom = production();
		custom.extend_from_slice(&[
			(DB_MAX_CONNECTIONS, "128"),
			(RATE_LIMIT_PERSON, "600"),
			(RATE_LIMIT_TOKEN, "1200"),
			(RATE_LIMIT_ORG_TOKENS, "2400"),
			(RATE_LIMIT_WORKER, "3600"),
			(RATE_LIMIT_ANONYMOUS, "90"),
			(RATE_LIMIT_PAYMENT_PAGES, "25"),
			(DISTRIBUTED_THROTTLE, "true"),
			(SWEEP_BATCH, "500"),
			(SWEEP_INTERVAL_SECONDS, "15"),
			(MAX_CLUSTER_WORKER_CONCURRENCY, "64"),
			(HIBERNATION_AFTER_DAYS, "14"),
			(INVITE_ONLY, "true"),
			(TRIAL_PLAN, "pro"),
			(TRIAL_DAYS, "30"),
		]);
		let cfg = ServeConfig::from_vars(&vars(&custom), false).expect("valid custom");
		assert_eq!(cfg.db_max_connections, 128);
		assert_eq!(cfg.control.rate_limits.person.max, 600);
		assert_eq!(cfg.control.rate_limits.token.max, 1200);
		assert_eq!(cfg.control.rate_limits.organization_tokens.max, 2400);
		assert_eq!(cfg.control.rate_limits.worker.max, 3600);
		assert_eq!(cfg.control.rate_limits.anonymous.max, 90);
		assert_eq!(cfg.control.rate_limits.payment_pages.max, 25);
		assert!(cfg.control.distributed_throttle);
		assert_eq!(cfg.control.shipping.sweep_batch, 500);
		assert_eq!(
			cfg.control.shipping.sweep,
			std::time::Duration::from_secs(15)
		);
		assert_eq!(cfg.control.shipping.max_cluster_worker_concurrency, 64);
		assert_eq!(cfg.control.shipping.hibernation_after_days, Some(14));
		assert!(cfg.control.invite_only);
		assert_eq!(
			cfg.control.trial,
			Some(Trial {
				plan: "pro".to_owned(),
				days: 30
			})
		);
		assert_eq!(base.control.trial, None);

		// `HIBERNATION_AFTER_DAYS=0` explicitly disables idle hibernation.
		let mut disabled_hibernation = production();
		disabled_hibernation.push((HIBERNATION_AFTER_DAYS, "0"));
		let disabled_cfg =
			ServeConfig::from_vars(&vars(&disabled_hibernation), false).expect("0 disables");
		assert_eq!(disabled_cfg.control.shipping.hibernation_after_days, None);

		// Out-of-bounds and invalid values are rejected cleanly naming their
		// variable.
		for (name, bad) in [
			(DB_MAX_CONNECTIONS, "0"),
			(DB_MAX_CONNECTIONS, "513"),
			(DB_MAX_CONNECTIONS, "many"),
			(RATE_LIMIT_PERSON, "0"),
			(RATE_LIMIT_TOKEN, "0"),
			(RATE_LIMIT_ORG_TOKENS, "abc"),
			(RATE_LIMIT_WORKER, "0"),
			(RATE_LIMIT_ANONYMOUS, "-1"),
			(RATE_LIMIT_PAYMENT_PAGES, "0"),
			(DISTRIBUTED_THROTTLE, "yes"),
			(SWEEP_BATCH, "0"),
			(SWEEP_BATCH, "10001"),
			(SWEEP_INTERVAL_SECONDS, "0"),
			(SWEEP_INTERVAL_SECONDS, "86401"),
			(MAX_CLUSTER_WORKER_CONCURRENCY, "0"),
			(MAX_CLUSTER_WORKER_CONCURRENCY, "257"),
			(MAX_CLUSTER_WORKER_CONCURRENCY, "many"),
			(HIBERNATION_AFTER_DAYS, "3651"),
			(HIBERNATION_AFTER_DAYS, "-1"),
			(INVITE_ONLY, "yes"),
		] {
			let mut invalid_pairs = production();
			invalid_pairs.push((name, bad));
			let message = error(&invalid_pairs, false);
			assert!(message.starts_with(name), "{name}={bad}: {message}");
		}

		// A trial runs for a number of days in range.
		for bad in ["0", "3651", "a month"] {
			let mut invalid_pairs = production();
			invalid_pairs.extend_from_slice(&[(TRIAL_PLAN, "pro"), (TRIAL_DAYS, bad)]);
			let message = error(&invalid_pairs, false);
			assert!(message.starts_with(TRIAL_DAYS), "{bad}: {message}");
		}

		// The trial's plan and its days come together.
		for (name, missing) in [(TRIAL_PLAN, TRIAL_DAYS), (TRIAL_DAYS, TRIAL_PLAN)] {
			let mut half = production();
			half.push((name, "30"));
			let message = error(&half, false);
			assert!(message.contains(missing), "{name} alone: {message}");
		}
	}

	#[tokio::test]
	async fn stripe_meter_events_and_default_catalogue_round_trip() {
		let directory = tempfile::tempdir().expect("a directory");
		let path = directory.path().join("default-prices.json");
		let path_text = path.to_string_lossy().into_owned();
		let catalogue_json = leptoskit_cloud_platform::pricing::default_catalogue_json();
		std::fs::write(&path, &catalogue_json).expect("written");

		let mut pairs: Vec<(&str, &str)> = production();
		pairs.push((PRICE_CATALOGUE, &path_text));
		let config = ServeConfig::from_vars(&vars(&pairs), false).expect("valid default catalogue");
		let catalogue = config.control.catalogue.expect("catalogue loaded");
		assert_eq!(catalogue.currency().as_str(), "usd");
		assert_eq!(catalogue.plans().len(), 4);
		let hobby = catalogue.plan("hobby").expect("hobby plan");
		assert_eq!(hobby.monthly, Some(0));
		assert_eq!(hobby.spend_cap, Some(0));
		assert!(hobby.limits.require_sleep);
		assert_eq!(hobby.limits.max_replicas, Some(1));
		let pro = catalogue.plan("pro").expect("pro plan");
		assert_eq!(pro.monthly, Some(2900));
		assert_eq!(pro.included_usage, 1000);
		assert_eq!(pro.spend_cap, Some(5000));
		let team = catalogue.plan("team").expect("team plan");
		assert_eq!(team.monthly, Some(9900));
		assert_eq!(team.included_usage, 3500);
		assert_eq!(team.spend_cap, Some(25_000));
		for meter in leptoskit_cloud::pricing::Meter::ALL {
			assert!(
				catalogue.price(meter).is_some(),
				"default catalogue should price meter {}",
				meter.code()
			);
		}

		// Meter events without STRIPE_KEY are rejected.
		let mut alone = pairs.clone();
		alone.push((STRIPE_METER_EVENTS, "build_minutes_linux=lk_build_minutes"));
		let msg = error(&alone, false);
		assert!(msg.starts_with(STRIPE_METER_EVENTS), "{msg}");

		// Valid meter events with Stripe payment config.
		let key = (STRIPE_KEY, "rk_live_made_up"); // gitleaks:allow (fake key)
		let secret = (STRIPE_WEBHOOK_SECRET, "whsec_made_up_for_the_tests");
		let base_stripe = [
			key,
			secret,
			(STRIPE_PRICES, "pro=price_pro,team=price_team"),
		];
		let mut with_meters = pairs.clone();
		with_meters.extend_from_slice(&base_stripe);
		with_meters.push((
			STRIPE_METER_EVENTS,
			"build_minutes_linux=lk_build_min,compute_seconds_xs=lk_compute_xs,\
			 egress_mb=lk_egress_mb",
		));
		let config = ServeConfig::from_vars(&vars(&with_meters), false).expect("valid meters");
		let payments = config.control.payments.expect("payments");
		assert_eq!(payments.meter_events.len(), 3);
		assert_eq!(payments.meter_events["build_minutes_linux"], "lk_build_min");
		assert_eq!(payments.meter_events["egress_mb"], "lk_egress_mb");

		// Invalid meter event configurations are rejected cleanly.
		for bad in [
			"build_minutes_linux",
			"unknown_meter=lk_event",
			"build_minutes_linux=bad event!",
			"build_minutes_linux=lk_a,build_minutes_linux=lk_b",
		] {
			let mut invalid = pairs.clone();
			invalid.extend_from_slice(&base_stripe);
			invalid.push((STRIPE_METER_EVENTS, bad));
			let msg = error(&invalid, false);
			assert!(msg.starts_with(STRIPE_METER_EVENTS), "{bad}: {msg}");
		}
	}

	#[tokio::test]
	async fn solana_payments_validation_and_secret_hygiene() {
		let directory = tempfile::tempdir().expect("a directory");
		let path = directory.path().join("prices.json");
		let path_text = path.to_string_lossy().into_owned();
		std::fs::write(
			&path,
			r#"{"currency": "usd", "plans": [
				{"id": "hobby", "name": "Hobby", "monthly": 0},
				{"id": "pro", "name": "Pro", "monthly": 2900, "spend_cap": 5000},
				{"id": "team", "name": "Team", "monthly": 9900, "spend_cap": 25000}
			]}"#,
		)
		.expect("written");

		let merchant = SolanaAddress::from_bytes([11; 32]).to_string();
		let mint = leptoskit_cloud::solana::USDC_DEVNET_MINT;
		let secret_rpc = "https://rpc.example.com/?api-key=super-secret-rpc-token-999";

		let mut base: Vec<(&str, &str)> = production();
		base.push((PRICE_CATALOGUE, &path_text));
		fn with<'a>(
			base: &[(&'a str, &'a str)],
			extra: &[(&'a str, &'a str)],
		) -> Vec<(&'a str, &'a str)> {
			let mut pairs = base.to_vec();
			pairs.extend_from_slice(extra);
			pairs
		}

		// Orphaned Solana vars without SOLANA_RPC_URL are rejected.
		let orphan = error(&with(&base, &[(SOLANA_MERCHANT, merchant.as_str())]), false);
		assert!(orphan.starts_with(SOLANA_MERCHANT), "{orphan}");

		// SOLANA_RPC_URL without PRICE_CATALOGUE is rejected.
		let mut no_cat = production();
		no_cat.push((SOLANA_RPC_URL, "https://api.devnet.solana.com"));
		assert_eq!(error(&no_cat, false), format!("set {PRICE_CATALOGUE}"));

		// Insecure HTTP RPC URL is refused without leaking secret query params.
		let bad_url = error(
			&with(
				&base,
				&[
					(
						SOLANA_RPC_URL,
						"http://rpc.example.com/?api-key=never-leak-this-secret",
					),
					(SOLANA_MERCHANT, merchant.as_str()),
					(SOLANA_MINT, mint),
					(SOLANA_PLANS, "pro=1:29000000:720:1700000000"),
				],
			),
			false,
		);
		assert!(bad_url.starts_with(SOLANA_RPC_URL), "{bad_url}");
		assert!(!bad_url.contains("never-leak-this-secret"), "{bad_url}");

		// Malformed plans / duplicate plan_id / bad token program are rejected.
		for (var, val) in [
			(SOLANA_MERCHANT, "not-base58!"),
			(SOLANA_MINT, "not-base58!"),
			(SOLANA_TOKEN_PROGRAM, merchant.as_str()),
			(SOLANA_PLANS, "pro=bad"),
			(SOLANA_PLANS, "pro=1:0:720:1700000000"),
			(SOLANA_PLANS, "pro=1:29000000:0:1700000000"),
			(
				SOLANA_PLANS,
				"pro=1:29000000:720:1700000000,team=1:99000000:720:1700000000",
			),
			(
				SOLANA_PLANS,
				"pro=1:29000000:720:1700000000,pro=2:29000000:720:1700000000",
			),
		] {
			let mut extra = vec![
				(SOLANA_RPC_URL, "https://api.devnet.solana.com"),
				(SOLANA_MERCHANT, merchant.as_str()),
				(SOLANA_MINT, mint),
				(SOLANA_PLANS, "pro=1:29000000:720:1700000000"),
			];
			extra.retain(|(name, _)| *name != var);
			extra.push((var, val));
			let msg = error(&with(&base, &extra), false);
			assert!(msg.starts_with(var), "{var}={val}: {msg}");
		}

		// Valid full config parses cleanly, derives canonical Plan PDAs, strips
		// RPC secrets from public URL & Debug, and registers secrets for
		// redaction.
		let valid = with(
			&base,
			&[
				(SOLANA_RPC_URL, secret_rpc),
				(SOLANA_CLUSTER, "devnet"),
				(SOLANA_MERCHANT, merchant.as_str()),
				(SOLANA_MINT, mint),
				(
					SOLANA_TOKEN_PROGRAM,
					leptoskit_cloud::solana::TOKEN_2022_PROGRAM_ID,
				),
				(
					SOLANA_PLANS,
					"pro=1:29000000:720:1700000000,team=2:99000000:720:1700000000",
				),
			],
		);
		let cfg = ServeConfig::from_vars(&vars(&valid), false).expect("valid Solana config");
		let solana = cfg.control.solana_payments.expect("solana_payments set");
		assert_eq!(solana.cluster, "devnet");
		assert_eq!(solana.rpc_url_public, "https://rpc.example.com");
		assert_eq!(solana.program_id, subscriptions_program_id());
		assert_eq!(solana.token_program, token_2022_program_id());
		assert!(!solana.allow_overages);
		assert!(solana.collection_rate.is_none());
		assert_eq!(solana.plans.len(), 2);
		assert_eq!(
			solana.plans["pro"].plan_pda,
			find_plan(&solana.program_id, &solana.merchant, 1)
				.expect("pda")
				.address
		);
		assert!(!format!("{solana:?}").contains("super-secret-rpc-token-999"));
		assert!(
			solana
				.secrets()
				.iter()
				.any(|s| s.contains("super-secret-rpc-token-999"))
		);

		for (factor, accepted) in [("7", true), ("0", false), ("0.5", false)] {
			let value =
				format!(r#"{{"currency":"usd","mint":"{mint}","atomic_per_minor":{factor}}}"#);
			let mut priced = valid.clone();
			priced.push((SOLANA_COLLECTION_RATE, value.as_str()));
			let cfg = ServeConfig::from_vars(&vars(&priced), false).unwrap();
			assert_eq!(
				cfg.control
					.solana_payments
					.unwrap()
					.collection_rate
					.is_some(),
				accepted
			);
		}
		let mut with_overages = valid.clone();
		with_overages.push((SOLANA_OVERAGES, "true"));
		let cfg = ServeConfig::from_vars(&vars(&with_overages), false)
			.expect("valid Solana config with overages");
		assert!(cfg.control.solana_payments.unwrap().allow_overages);

		let orphan_overages = error(&with(&base, &[(SOLANA_OVERAGES, "true")]), false);
		assert!(
			orphan_overages.starts_with(SOLANA_OVERAGES),
			"{orphan_overages}"
		);
	}

	#[tokio::test]
	async fn environment_snapshot_captures_cloud_and_runtime_vars_without_leaking_values() {
		let mut env = production();
		env.extend([
			(INVITE_ONLY, "true"),
			("HTTPS_PROXY", "http://proxy.internal:8080"),
			("RUST_LOG", "info"),
		]);
		let cfg = ServeConfig::from_vars(&vars(&env), false)
			.expect("valid production config")
			.with_extra_env(&[(
				"LEPTOSKIT_CLOUD_CUSTOM_FLAG".to_owned(),
				"secret-custom-val".to_owned(),
			)]);
		let snapshot = &cfg.control.environment_variables;
		assert!(snapshot.contains(ORIGIN));
		assert!(snapshot.contains(MAIL_FROM));
		assert!(snapshot.contains(SMTP_URL));
		assert!(snapshot.contains(AUTH_KEYS));
		assert!(snapshot.contains(VAULT_KEYS));
		assert!(snapshot.contains(INVITE_ONLY));
		assert!(snapshot.contains("HTTPS_PROXY"));
		assert!(snapshot.contains("RUST_LOG"));
		assert!(snapshot.contains("LEPTOSKIT_CLOUD_CUSTOM_FLAG"));
		let debug = format!("{cfg:?}");
		assert!(!debug.contains("secret-custom-val"));
		assert!(!debug.contains("proxy.internal:8080"));
	}
}
