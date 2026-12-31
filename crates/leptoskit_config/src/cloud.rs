//! `[cloud]`: where `LeptosKit` Cloud runs the app, and how big.
//!
//! The rest of `leptoskit.toml` already says what the app is: `[db]` decides
//! whether there is a database and its dialect, and `[services.<name>]`
//! decides the processes. `[cloud]` adds only placement and scale, so nothing
//! is declared twice. Every key is optional; with only `project` set,
//! production runs one `xs` replica that sleeps when idle, on a shared
//! database when the app has `[db]`.
//!
//! ```toml
//! [cloud]
//! project = "notes"
//!
//! [cloud.database]
//! size = "shared"
//! backups = "daily"
//!
//! [cloud.environments.production]
//! size = "s"
//! min = 1
//! max = 3
//! domains = ["notes.example.com"]
//!
//! [cloud.environments.production.services.search]
//! size = "m"
//! ```
//!
//! [`CloudConfig::resolved`] fills the defaults and checks every rule; it is
//! what the cost estimate and the control plane read. Spend limits, secrets,
//! and billing never live here.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::Serialize;

use crate::DbDialect;
use crate::DbLiveCapture;
use crate::LeptoskitConfig;

mod domain;
mod size;
mod slug;

pub use domain::DEFAULT_APPS_DOMAIN;
pub use domain::Domain;
pub use domain::DomainError;
pub use domain::RESERVED_DOMAINS;
pub use size::Backups;
pub use size::DatabaseInstance;
pub use size::DatabaseSize;
pub use size::MAX_REPLICAS;
pub use size::REGION_PATTERN;
pub use size::Region;
pub use size::RegionError;
pub use size::Scale;
pub use size::ScaleError;
pub use size::Size;
pub use size::Sleep;
pub use size::SleepError;
pub use size::UnknownChoice;
pub use size::check_sleep;
pub use slug::RESERVED_SLUGS;
pub use slug::SLUG_MAX_LEN;
pub use slug::SLUG_MIN_LEN;
pub use slug::SLUG_PATTERN;
pub use slug::Slug;
pub use slug::SlugError;

/// The cloud `lk cloud` talks to when `[cloud] url` isn't set. It is a
/// configuration default, not a promise that the address serves anything
/// yet.
pub const DEFAULT_CLOUD_URL: &str = "https://cloud.leptoskit.dev";

/// The environment every project has, whether `[cloud.environments]` names
/// it or not.
pub const PRODUCTION: &str = "production";

/// Collection preferences for the managed service. Omitted keys leave the
/// project's settings alone. Applying the file never confirms activation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CloudAnalytics {
	/// Accept usage events after the owner confirms.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub enabled: Option<bool>,
	/// Days to keep usage events from receipt. Defaults to 90 on Cloud.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub retention_days: Option<std::num::NonZeroU16>,
}

/// Crash reporting on the managed service, independent of usage analytics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CloudCrashes {
	/// Accept crash reports after the owner confirms.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub enabled: Option<bool>,
}

/// `LeptosKit` Cloud: where the app runs and how big. `lk deploy` deploys to
/// the cloud while `project` is set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CloudConfig {
	/// Usage events on the managed service.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub analytics: Option<CloudAnalytics>,
	/// Crash reports on the managed service.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub crashes: Option<CloudCrashes>,
	/// The project's slug in the cloud, such as `notes`. `lk cloud launch`
	/// writes it.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub project: Option<Slug>,
	/// The organisation that owns the project. Defaults to the signed-in
	/// person's own organisation.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub organization: Option<Slug>,
	/// Where the environments run, such as `eu-central`. Defaults to the
	/// cloud's default region.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub region: Option<Region>,
	/// The cloud's address, for a self-hosted cloud: `https://` with no path,
	/// or `http://` on localhost. Defaults to `https://cloud.leptoskit.dev`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub url: Option<String>,
	/// Directory packed as the container build context, relative to the
	/// directory holding `leptoskit.toml` (such as `"../.."` in a monorepo).
	/// When omitted for a nested Cargo workspace crate, `lk cloud deploy`
	/// packs from the workspace root automatically.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub context: Option<String>,
	/// Path to the `Dockerfile` to build, relative to the build context root
	/// (such as `"services/cloud/Dockerfile"`). Defaults to `Dockerfile` in
	/// the app directory or build context root.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub dockerfile: Option<String>,
	/// The database every environment gets when the app has `[db]`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub database: Option<CloudDatabase>,
	/// Application-level S3-compatible object storage buckets provisioned per
	/// environment (`[cloud.storage.buckets.<name>]`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub storage: Option<CloudStorage>,
	/// Synthetic test user and fixture seeding policy for LeptosKit Cloud's
	/// per-environment Test & Seeding MCP (`[cloud.test_mcp]`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub test_mcp: Option<CloudTestMcp>,
	/// Platform-witnessed and confidential verification settings for
	/// deployments running on LeptosKit Cloud (`[cloud.verify]`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub verify: Option<CloudVerifyConfig>,
	/// Each environment's size, scale, and domains, by name, such as
	/// `[cloud.environments.production]`. Production exists even when it
	/// isn't listed.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub environments: BTreeMap<String, CloudEnvironment>,
}

/// Isolation and attestation tier requested for verified LeptosKit Cloud
/// deployments (`[cloud.verify].mode`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CloudVerificationMode {
	/// Standard cloud build without platform witness signing.
	Standard,
	/// LeptosKit Cloud signs SLSA provenance and serves edge-owned
	/// `/.well-known/leptoskit/cloud-attestation.json` and transparency proofs.
	#[default]
	Witnessed,
	/// Confidential computing (`kata-cc-snp`, `kata-cc-tdx`, or `contrast`)
	/// with TCP TLS pass-through directly into the attested workload.
	Confidential,
}

impl CloudVerificationMode {
	/// Stable lowercase identifier for attestations and runtime policies.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Standard => "standard",
			Self::Witnessed => "witnessed",
			Self::Confidential => "confidential",
		}
	}
}

/// `[cloud.verify]`: platform-witnessed verifiable builds, edge-owned
/// attestations, transparency anchoring, and egress CIDR allowlists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CloudVerifyConfig {
	/// Opts this project into verified LeptosKit Cloud builds and edge
	/// attestations.
	pub enabled: bool,
	/// Requested verification tier (`standard`, `witnessed`, `confidential`).
	pub mode: CloudVerificationMode,
	/// Canonical public GitHub repository (`https://github.com/<owner>/<repo>`)
	/// that verified cloud builds fetch from directly.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub repository: Option<String>,
	/// Require deterministic double-build verification on the build worker
	/// before publishing a verified release.
	pub require_reproducible: bool,
	/// Explicit public CIDR allowlist enforced via Kubernetes `NetworkPolicy`
	/// (for example `["203.0.113.0/24"]`). When non-empty, open internet
	/// egress is replaced by this allowlist.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub egress_allowlist: Vec<String>,
	/// Anchor every signed cloud witness attestation into the cloud's
	/// append-only Merkle transparency log (default `true`).
	pub transparency_log: bool,
}

impl Default for CloudVerifyConfig {
	fn default() -> Self {
		Self {
			enabled: false,
			mode: CloudVerificationMode::Witnessed,
			repository: None,
			require_reproducible: false,
			egress_allowlist: Vec::new(),
			transparency_log: true,
		}
	}
}

/// `[cloud.test_mcp]`: synthetic test user and fixture seeding settings for
/// LeptosKit Cloud's per-environment Test & Seeding MCP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CloudTestMcp {
	/// Allowed email domains for synthetic test accounts in non-production
	/// environments (defaults to `["test.invalid"]`).
	#[serde(default = "default_test_domains")]
	pub allowed_domains: Vec<String>,
	/// Maximum active synthetic test accounts allowed simultaneously in a
	/// non-production environment (default `200`, max `1000`).
	#[cfg_attr(feature = "schema", schemars(range(min = 1, max = 1000)))]
	#[serde(default = "default_non_prod_max_users")]
	pub max_active_users: u32,
	/// Maximum TTL in minutes for synthetic test accounts in non-production
	/// environments (default `4320` = 72 hours, max `10080` = 7 days).
	#[cfg_attr(feature = "schema", schemars(range(min = 1, max = 10080)))]
	#[serde(default = "default_non_prod_max_ttl")]
	pub max_ttl_minutes: u32,
	/// Whether the Test MCP may invoke app `#[rpc::*]` operations acting as
	/// a synthetic test account in non-production environments (default `true`).
	#[serde(default = "default_true")]
	pub rpc_bridge: bool,
	/// Explicit app-side opt-in and hard bounds for protected/production
	/// environments (`[cloud.test_mcp.production]`). Even when `allow_canary`
	/// is `true`, production Test MCP stays closed until a Cloud Owner or
	/// Admin activates a break-glass window or canary mode with fresh MFA.
	#[serde(default)]
	pub production: CloudProductionTestMcp,
}

impl Default for CloudTestMcp {
	fn default() -> Self {
		Self {
			allowed_domains: default_test_domains(),
			max_active_users: default_non_prod_max_users(),
			max_ttl_minutes: default_non_prod_max_ttl(),
			rpc_bridge: true,
			production: CloudProductionTestMcp::default(),
		}
	}
}

/// `[cloud.test_mcp.production]`: explicit app-side opt-in and bounds for
/// synthetic canary verification in `production`-kind / protected environments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CloudProductionTestMcp {
	/// Opts the compiled application into accepting Cloud-signed synthetic
	/// canary requests on protected/production environments (default `false`).
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub allow_canary: bool,
	/// Allowed email domains for synthetic canary accounts in production
	/// (defaults to `["canary.invalid", "test.invalid"]`).
	#[serde(default = "default_prod_test_domains")]
	pub allowed_domains: Vec<String>,
	/// Non-operator app roles that synthetic canary accounts may be assigned in
	/// production (default empty; `operator_roles` are always forbidden).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub allowed_roles: Vec<String>,
	/// Maximum active synthetic canary accounts allowed simultaneously in
	/// production (default `10`, hard ceiling `50`).
	#[cfg_attr(feature = "schema", schemars(range(min = 1, max = 50)))]
	#[serde(default = "default_prod_max_users")]
	pub max_active_users: u32,
	/// Maximum TTL in minutes for synthetic canary accounts in production
	/// (default `60`, hard ceiling `1440` = 24 hours).
	#[cfg_attr(feature = "schema", schemars(range(min = 1, max = 1440)))]
	#[serde(default = "default_prod_max_ttl")]
	pub max_ttl_minutes: u32,
	/// Whether synthetic canary accounts may invoke the RPC bridge in
	/// production (default `false`).
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub allow_rpc_bridge: bool,
}

impl Default for CloudProductionTestMcp {
	fn default() -> Self {
		Self {
			allow_canary: false,
			allowed_domains: default_prod_test_domains(),
			allowed_roles: Vec::new(),
			max_active_users: default_prod_max_users(),
			max_ttl_minutes: default_prod_max_ttl(),
			allow_rpc_bridge: false,
		}
	}
}

fn default_test_domains() -> Vec<String> {
	vec!["test.invalid".to_owned()]
}

fn default_prod_test_domains() -> Vec<String> {
	vec!["canary.invalid".to_owned(), "test.invalid".to_owned()]
}

const fn default_non_prod_max_users() -> u32 {
	200
}

const fn default_non_prod_max_ttl() -> u32 {
	72 * 60
}

const fn default_prod_max_users() -> u32 {
	10
}

const fn default_prod_max_ttl() -> u32 {
	60
}

const fn default_true() -> bool {
	true
}

/// `[cloud.storage]`: application-level S3-compatible object storage buckets
/// provisioned per environment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CloudStorage {
	/// Named buckets provisioned for the app (e.g.
	/// `[cloud.storage.buckets.uploads]`). Each bucket injects
	/// `LEPTOSKIT_BUCKET_<NAME>_ENDPOINT`, `LEPTOSKIT_BUCKET_<NAME>_NAME`, and
	/// credentials into the environment.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub buckets: BTreeMap<String, CloudBucket>,
}

/// `[cloud.storage.buckets.<name>]`: one application object storage bucket.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CloudBucket {
	/// Whether objects in this bucket may be read publicly over HTTPS without
	/// presigned URLs (defaults to `false`, private).
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub public: bool,
	/// Optional soft size cap in gigabytes (must be >= 1 when set).
	#[cfg_attr(feature = "schema", schemars(range(min = 1)))]
	#[serde(skip_serializing_if = "Option::is_none")]
	pub max_size_gb: Option<u32>,
}

/// `[cloud.database]`: the database each environment gets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CloudDatabase {
	/// `shared` (a database on a shared Postgres cluster), or `s`, `m`, `l`
	/// (a dedicated Postgres instance with 1, 2, or 4 GiB). A SQLite app's
	/// database is a file on its volume, so it stays `shared`.
	pub size: DatabaseSize,
	/// `daily` snapshots, or `continuous` archiving of Postgres's
	/// write-ahead log.
	pub backups: Backups,
}

/// `[cloud.environments.<name>]`: one running copy of the app.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CloudEnvironment {
	/// How much CPU and memory each replica of the app's server gets: `xs`,
	/// `s`, `m`, `l`, or `xl`.
	pub size: Size,
	/// The fewest replicas that run. `0` sleeps when idle. Defaults to `0`,
	/// or `1` when the app serves live queries.
	#[cfg_attr(feature = "schema", schemars(range(max = 20)))]
	#[serde(skip_serializing_if = "Option::is_none")]
	pub min: Option<u32>,
	/// The most replicas that run under load, up to 20. Defaults to `min`,
	/// or `1`.
	#[cfg_attr(feature = "schema", schemars(range(min = 1, max = 20)))]
	#[serde(skip_serializing_if = "Option::is_none")]
	pub max: Option<u32>,
	/// `never`, or `when-idle`, which needs `min = 0`. Follows `min` when
	/// unset.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub sleep: Option<Sleep>,
	/// Lets an app that serves live queries sleep anyway. Sleeping closes
	/// every live connection, so screens reconnect when it wakes.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub allow_sleep_with_live: bool,
	/// Enables LeptosKit Cloud's Test & Seeding MCP for this non-production
	/// environment (refused on `production`). Defaults to `false`.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub test_mcp: bool,
	/// Custom hostnames the environment answers on, such as
	/// `notes.example.com`: lower case, no wildcards.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub domains: Vec<String>,
	/// Size and scale for the app's `[services.<name>]`, by the same name.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub services: BTreeMap<String, CloudService>,
}

/// `[cloud.environments.<env>.services.<name>]`: one service's process.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CloudService {
	/// How much CPU and memory each replica gets.
	pub size: Size,
	/// The fewest replicas that run; `0` sleeps when idle. Defaults to `1`
	/// when the app's server keeps a replica running, and `0` when it
	/// sleeps.
	#[cfg_attr(feature = "schema", schemars(range(max = 20)))]
	#[serde(skip_serializing_if = "Option::is_none")]
	pub min: Option<u32>,
	/// The most replicas that run under load, up to 20. Defaults to `min`,
	/// or `1`.
	#[cfg_attr(feature = "schema", schemars(range(min = 1, max = 20)))]
	#[serde(skip_serializing_if = "Option::is_none")]
	pub max: Option<u32>,
}

/// `[cloud]` with every default filled in and every rule checked: what the
/// cost estimate and the control plane work from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedCloud {
	/// The project's slug, once `lk cloud launch` has written it.
	pub project: Option<Slug>,
	/// The organisation, when the table names one.
	pub organization: Option<Slug>,
	/// The region, when the table names one.
	pub region: Option<Region>,
	/// The cloud's address: `[cloud] url`, or [`DEFAULT_CLOUD_URL`].
	pub url: String,
	/// Application-level object storage buckets declared under
	/// `[cloud.storage]`.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub storage: BTreeMap<Slug, ResolvedBucket>,
	/// Every environment, production included.
	pub environments: BTreeMap<Slug, ResolvedEnvironment>,
}

/// One resolved application object storage bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ResolvedBucket {
	/// Whether reads are public over HTTPS without presigned URLs.
	pub public: bool,
	/// Optional soft size cap in gigabytes.
	pub max_size_gb: Option<u32>,
}

/// One environment, resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedEnvironment {
	/// The app's server.
	pub app: ResolvedProcess,
	/// Each `[services.<name>]` that runs as a process. Remote services run
	/// elsewhere and aren't here.
	pub services: BTreeMap<String, ResolvedService>,
	/// The environment's database.
	pub database: ResolvedDatabase,
	/// Custom hostnames, in the order the table lists them.
	pub domains: Vec<Domain>,
	/// Whether `[cloud.environments.<name>] test_mcp = true` was requested
	/// (always `false` on `production`).
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub test_mcp: bool,
}

/// A process's size and scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ResolvedProcess {
	/// CPU and memory per replica.
	pub size: Size,
	/// How many replicas run.
	pub scale: Scale,
	/// Whether it sleeps when idle; always agrees with `scale`.
	pub sleep: Sleep,
}

/// A service's process, and whether it has a database of its own or shares the
/// app's database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ResolvedService {
	/// Size, scale, and sleep. A service sleeps exactly when `min = 0`.
	pub process: ResolvedProcess,
	/// Whether `[services.<name>] database = true`: the service gets a
	/// database of its own on the app's engine.
	pub database: bool,
	/// Whether `[services.<name>] share_database = true`: the service shares
	/// the app's managed Postgres database.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub share_database: bool,
}

/// The database decision for an environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "dialect", rename_all = "lowercase")]
pub enum ResolvedDatabase {
	/// The app has no `[db]`.
	None,
	/// Postgres: shared, or a dedicated instance.
	Postgres {
		/// `shared`, or the dedicated instance's size.
		size: DatabaseSize,
		/// How often it is backed up.
		backups: Backups,
	},
	/// SQLite: a file on the app's persistent volume, so the app runs one
	/// replica at most.
	Sqlite {
		/// How often it is backed up.
		backups: Backups,
	},
}

impl ResolvedDatabase {
	/// The dialect, or `None` without a database.
	#[must_use]
	pub const fn dialect(self) -> Option<DbDialect> {
		match self {
			Self::None => None,
			Self::Postgres { .. } => Some(DbDialect::Postgres),
			Self::Sqlite { .. } => Some(DbDialect::Sqlite),
		}
	}

	/// Whether the database lives on the shared Postgres cluster.
	#[must_use]
	pub const fn is_shared(self) -> bool {
		matches!(
			self,
			Self::Postgres {
				size: DatabaseSize::Shared,
				..
			}
		)
	}

	/// The dedicated Postgres instance, if the environment has one.
	#[must_use]
	pub const fn instance(self) -> Option<DatabaseInstance> {
		match self {
			Self::Postgres { size, .. } => size.instance(),
			Self::None | Self::Sqlite { .. } => None,
		}
	}
}

/// Why `[cloud]` can't work as written. Each message names the table and
/// key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CloudError {
	/// An environment's name isn't a slug.
	#[error("cloud.environments.{name}: an environment's name is a slug, and {reason}")]
	EnvironmentName {
		/// The name as written.
		name: String,
		/// The rule it breaks.
		reason: SlugError,
	},
	/// `min` and `max` can't be a scale.
	#[error("{at}: {error}")]
	Scale {
		/// The table, such as `cloud.environments.production`.
		at: String,
		/// The rule broken.
		error: ScaleError,
	},
	/// `sleep` disagrees with `min`.
	#[error("{at}: {error}")]
	Sleep {
		/// The table.
		at: String,
		/// The disagreement.
		error: SleepError,
	},
	/// The app would sleep while `[rpc]` or `[db]` says it serves live
	/// queries.
	#[error(
		"{at} sleeps when idle, and sleeping closes every live connection, but {signal} says the \
		 app serves live queries; set min = 1 to keep a replica running, or allow_sleep_with_live \
		 = true to let screens reconnect when it wakes"
	)]
	SleepWithLive {
		/// The table.
		at: String,
		/// The key that says the app serves live queries.
		signal: &'static str,
	},
	/// More than one replica of a process whose database is SQLite.
	#[error(
		"{at}.max = {max}: a SQLite database is a file on one volume, so the process runs one \
		 replica; set max = 1, or use Postgres to run more"
	)]
	SqliteReplicas {
		/// The table.
		at: String,
		/// The `max` asked for.
		max: u32,
	},
	/// Cloud settings for a service the app doesn't declare.
	#[error(
		"cloud.environments.{environment}.services.{service} places a service that has no \
		 [services.{service}] table"
	)]
	UnknownService {
		/// The environment.
		environment: String,
		/// The service named.
		service: String,
	},
	/// Cloud settings for a remote service.
	#[error(
		"cloud.environments.{environment}.services.{service}: [services.{service}] sets url, so \
		 it runs elsewhere and takes no cloud settings"
	)]
	RemoteService {
		/// The environment.
		environment: String,
		/// The service named.
		service: String,
	},
	/// `[cloud]` and `infra.control_url` both claim `lk deploy`.
	#[error(
		"[cloud] and infra.control_url both say where `lk deploy` sends the app; keep one of them"
	)]
	ControlUrl,
	/// `url` isn't a cloud's address.
	#[error("cloud.url `{url}` {reason}")]
	Url {
		/// The address as written.
		url: String,
		/// What is wrong with it.
		reason: &'static str,
	},
	/// `context` isn't a usable relative directory path.
	#[error("cloud.context `{path}` {reason}")]
	Context {
		/// The path as written.
		path: String,
		/// What is wrong with it.
		reason: &'static str,
	},
	/// `dockerfile` isn't a usable relative path inside the build context.
	#[error("cloud.dockerfile `{path}` {reason}")]
	Dockerfile {
		/// The path as written.
		path: String,
		/// What is wrong with it.
		reason: &'static str,
	},
	/// A domain isn't a usable hostname.
	#[error("cloud.environments.{environment}.domains: {error}")]
	Domain {
		/// The environment.
		environment: String,
		/// What is wrong with the domain.
		error: DomainError,
	},
	/// One environment lists a domain twice.
	#[error("cloud.environments.{environment}.domains lists `{domain}` twice")]
	RepeatedDomain {
		/// The environment.
		environment: String,
		/// The domain.
		domain: String,
	},
	/// Two environments claim one domain.
	#[error(
		"`{domain}` is in both cloud.environments.{first}.domains and \
		 cloud.environments.{second}.domains; a hostname serves one environment"
	)]
	SharedDomain {
		/// The domain.
		domain: String,
		/// The environment that lists it first, by name.
		first: String,
		/// The other environment.
		second: String,
	},
	/// `[cloud.database]` without `[db]`.
	#[error("[cloud.database] places the app's database, but the app has no [db] table")]
	DatabaseWithoutDb,
	/// A service asks to share the app's database when the app has no `[db]`.
	#[error(
		"services.{service}.share_database = true asks to share the app's database, but the app \
		 has no [db] table"
	)]
	SharedDatabaseWithoutDb {
		/// The service named.
		service: String,
	},
	/// A service asks to share a SQLite database.
	#[error(
		"services.{service}.share_database = true can't share a SQLite database across processes; \
		 switch [db] to Postgres, or remove share_database"
	)]
	SqliteSharedDatabase {
		/// The service named.
		service: String,
	},
	/// A dedicated instance for a SQLite database.
	#[error(
		r#"cloud.database.size = "{size}" is a dedicated Postgres instance, but [db] dialect = "sqlite" keeps the database in a file on the app's volume; leave size out, or switch to Postgres"#
	)]
	SqliteDatabaseSize {
		/// The size asked for.
		size: DatabaseSize,
	},
	/// Continuous backups for a SQLite database.
	#[error(
		r#"cloud.database.backups = "continuous" archives Postgres's write-ahead log, but [db] dialect = "sqlite"; use backups = "daily", or switch to Postgres"#
	)]
	SqliteContinuousBackups,
	/// A bucket's name isn't a slug.
	#[error("cloud.storage.buckets.{name}: a bucket name is a slug, and {reason}")]
	BucketName {
		/// The bucket name as written.
		name: String,
		/// The rule it breaks.
		reason: SlugError,
	},
	/// A bucket's `max_size_gb` is zero.
	#[error("cloud.storage.buckets.{name}.max_size_gb must be at least 1")]
	BucketSize {
		/// The bucket name as written.
		name: String,
	},
	/// Static `test_mcp = true` was set on `[cloud.environments.production]`.
	#[error(
		"cloud.environments.production.test_mcp cannot be enabled statically; opt in on the app \
		 with `[cloud.test_mcp.production] allow_canary = true` and open a break-glass window or \
		 canary mode with `lk cloud test enable -e production`"
	)]
	ProductionTestMcpInEnv,
	/// `[cloud.test_mcp]` contains an invalid setting.
	#[error("cloud.test_mcp: {reason}")]
	TestMcpInvalid {
		/// What failed validation.
		reason: String,
	},
	/// `[cloud.verify]` contains an invalid setting.
	#[error("cloud.verify: {reason}")]
	VerifyInvalid {
		/// What failed validation.
		reason: String,
	},
}

fn check_test_domain(label: &str, domain: &str) -> Result<(), CloudError> {
	let trimmed = domain.trim();
	let valid = !trimmed.is_empty()
		&& trimmed.len() <= 253
		&& trimmed.contains('.')
		&& !trimmed.starts_with('.')
		&& !trimmed.ends_with('.')
		&& !trimmed.contains("..")
		&& trimmed.bytes().all(|byte| {
			byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'.')
		});

	if !valid {
		return Err(CloudError::TestMcpInvalid {
			reason: format!(
				"{label}: `{domain}` must be a lowercase DNS domain such as `test.invalid`"
			),
		});
	}

	Ok(())
}

fn check_test_mcp(cfg: &CloudTestMcp) -> Result<(), CloudError> {
	if cfg.allowed_domains.is_empty() || cfg.allowed_domains.len() > 16 {
		return Err(CloudError::TestMcpInvalid {
			reason: "allowed_domains must contain 1 to 16 domains".to_owned(),
		});
	}

	for domain in &cfg.allowed_domains {
		check_test_domain("allowed_domains", domain)?;
	}

	if !(1..=1000).contains(&cfg.max_active_users) {
		return Err(CloudError::TestMcpInvalid {
			reason: "max_active_users must be between 1 and 1000".to_owned(),
		});
	}

	if !(1..=10_080).contains(&cfg.max_ttl_minutes) {
		return Err(CloudError::TestMcpInvalid {
			reason: "max_ttl_minutes must be between 1 and 10080 (7 days)".to_owned(),
		});
	}

	let prod = &cfg.production;

	if prod.allowed_domains.is_empty() || prod.allowed_domains.len() > 16 {
		return Err(CloudError::TestMcpInvalid {
			reason: "production.allowed_domains must contain 1 to 16 domains".to_owned(),
		});
	}

	for domain in &prod.allowed_domains {
		check_test_domain("production.allowed_domains", domain)?;
	}

	if !(1..=50).contains(&prod.max_active_users) {
		return Err(CloudError::TestMcpInvalid {
			reason: "production.max_active_users must be between 1 and 50".to_owned(),
		});
	}

	if !(1..=1440).contains(&prod.max_ttl_minutes) {
		return Err(CloudError::TestMcpInvalid {
			reason: "production.max_ttl_minutes must be between 1 and 1440 (24 hours)".to_owned(),
		});
	}

	if prod.allowed_roles.len() > 32
		|| prod
			.allowed_roles
			.iter()
			.any(|role| role.trim().is_empty() || role.len() > 64)
	{
		return Err(CloudError::TestMcpInvalid {
			reason: "production.allowed_roles entries must be non-empty (at most 32 roles, 64 chars each)"
				.to_owned(),
		});
	}
	Ok(())
}

fn check_cloud_verify(cfg: &CloudVerifyConfig) -> Result<(), CloudError> {
	if let Some(repo) = &cfg.repository {
		let valid = repo
			.strip_prefix("https://github.com/")
			.and_then(|rest| rest.split_once('/'))
			.is_some_and(|(owner, name)| {
				!owner.is_empty()
					&& !name.is_empty()
					&& !name.contains('/')
					&& !std::path::Path::new(name)
						.extension()
						.is_some_and(|ext| ext.eq_ignore_ascii_case("git"))
			});

		if !valid {
			return Err(CloudError::VerifyInvalid {
				reason: format!(
					"repository `{repo}` must use canonical `https://github.com/<owner>/<repo>`"
				),
			});
		}
	}

	if cfg.egress_allowlist.len() > 64 {
		return Err(CloudError::VerifyInvalid {
			reason: "egress_allowlist may contain at most 64 CIDRs".to_owned(),
		});
	}

	for cidr in &cfg.egress_allowlist {
		check_cidr(cidr)?;
	}

	Ok(())
}

/// Validates one public routable CIDR entry in `[cloud.verify].egress_allowlist`,
/// rejecting malformed addresses, zero prefixes, and private/link-local/loopback
/// ranges that would bypass cluster metadata and RFC 1918 isolation.
fn check_cidr(cidr: &str) -> Result<(), CloudError> {
	let Some((addr_str, prefix_str)) = cidr.split_once('/') else {
		return Err(CloudError::VerifyInvalid {
			reason: format!("egress_allowlist entry `{cidr}` must be a CIDR like `203.0.113.0/24`"),
		});
	};
	let addr = addr_str
		.parse::<std::net::IpAddr>()
		.map_err(|_| CloudError::VerifyInvalid {
			reason: format!("egress_allowlist entry `{cidr}` has an invalid IP address"),
		})?;
	let prefix = prefix_str
		.parse::<u8>()
		.map_err(|_| CloudError::VerifyInvalid {
			reason: format!("egress_allowlist entry `{cidr}` has an invalid prefix length"),
		})?;

	match addr {
		std::net::IpAddr::V4(ip) => check_v4_cidr(cidr, ip, prefix),
		std::net::IpAddr::V6(ip) => check_v6_cidr(cidr, ip, prefix),
	}
}

fn check_v4_cidr(cidr: &str, ip: std::net::Ipv4Addr, prefix: u8) -> Result<(), CloudError> {
	const IPV4_BITS: u8 = 32;

	if prefix == 0 || prefix > IPV4_BITS {
		return Err(CloudError::VerifyInvalid {
			reason: format!(
				"egress_allowlist entry `{cidr}` prefix must be between 1 and {IPV4_BITS}"
			),
		});
	}

	if overlaps_blocked_v4(ip, prefix) {
		return Err(CloudError::VerifyInvalid {
			reason: format!(
				"egress_allowlist entry `{cidr}` overlaps a private, link-local, loopback, or \
				 reserved range"
			),
		});
	}

	Ok(())
}

fn check_v6_cidr(cidr: &str, ip: std::net::Ipv6Addr, prefix: u8) -> Result<(), CloudError> {
	const IPV6_BITS: u8 = 128;

	if prefix == 0 || prefix > IPV6_BITS {
		return Err(CloudError::VerifyInvalid {
			reason: format!(
				"egress_allowlist entry `{cidr}` prefix must be between 1 and {IPV6_BITS}"
			),
		});
	}

	if overlaps_blocked_v6(ip, prefix) {
		return Err(CloudError::VerifyInvalid {
			reason: format!(
				"egress_allowlist entry `{cidr}` overlaps a private, link-local, loopback, or \
				 reserved range"
			),
		});
	}

	Ok(())
}

fn overlaps_blocked_v4(addr: std::net::Ipv4Addr, prefix: u8) -> bool {
	use std::net::Ipv4Addr;

	const IPV4_BITS: u8 = 32;
	const BLOCKED: &[(Ipv4Addr, u8)] = &[
		(Ipv4Addr::UNSPECIFIED, 8),
		(Ipv4Addr::new(10, 0, 0, 0), 8),
		(Ipv4Addr::new(100, 64, 0, 0), 10),
		(Ipv4Addr::new(127, 0, 0, 0), 8),
		(Ipv4Addr::new(169, 254, 0, 0), 16),
		(Ipv4Addr::new(172, 16, 0, 0), 12),
		(Ipv4Addr::new(192, 168, 0, 0), 16),
		(Ipv4Addr::new(224, 0, 0, 0), 4),
		(Ipv4Addr::new(240, 0, 0, 0), 4),
	];

	BLOCKED.iter().any(|&(blocked, blocked_prefix)| {
		let min_prefix = prefix.min(blocked_prefix);
		let mask = u32::MAX << (IPV4_BITS - min_prefix);
		(u32::from(addr) & mask) == (u32::from(blocked) & mask)
	})
}

fn overlaps_blocked_v6(addr: std::net::Ipv6Addr, prefix: u8) -> bool {
	use std::net::Ipv6Addr;

	const IPV6_BITS: u8 = 128;
	const BLOCKED: &[(Ipv6Addr, u8)] = &[
		(Ipv6Addr::UNSPECIFIED, IPV6_BITS),
		(Ipv6Addr::LOCALHOST, IPV6_BITS),
		(Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 0), 7),
		(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0), 10),
		(Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 0), 8),
	];

	BLOCKED.iter().any(|&(blocked, blocked_prefix)| {
		let min_prefix = prefix.min(blocked_prefix);
		let mask = u128::MAX << (IPV6_BITS - min_prefix);
		(u128::from(addr) & mask) == (u128::from(blocked) & mask)
	})
}

impl CloudConfig {
	fn validate_top_level(&self, app: &LeptoskitConfig) -> Result<(), CloudError> {
		if app
			.infra
			.as_ref()
			.and_then(crate::infra::InfraConfig::as_managed)
			.is_some_and(|infra| infra.control_url.is_some())
		{
			return Err(CloudError::ControlUrl);
		}

		if let Some(url) = &self.url {
			check_url(url)?;
		}

		if let Some(context) = &self.context {
			check_context(context)?;
		}

		if let Some(dockerfile) = &self.dockerfile {
			check_dockerfile(dockerfile)?;
		}

		if let Some(test_mcp) = &self.test_mcp {
			check_test_mcp(test_mcp)?;
		}

		if let Some(verify) = &self.verify {
			check_cloud_verify(verify)?;
		}

		Ok(())
	}

	fn resolved_storage(&self) -> Result<BTreeMap<Slug, ResolvedBucket>, CloudError> {
		let mut storage = BTreeMap::new();

		let Some(table) = &self.storage else {
			return Ok(storage);
		};

		for (name, bucket) in &table.buckets {
			let slug = Slug::parse(name).map_err(|reason| CloudError::BucketName {
				name: name.clone(),
				reason,
			})?;

			if bucket.max_size_gb == Some(0) {
				return Err(CloudError::BucketSize { name: name.clone() });
			}

			storage.insert(
				slug,
				ResolvedBucket {
					public: bucket.public,
					max_size_gb: bucket.max_size_gb,
				},
			);
		}

		Ok(storage)
	}

	/// Fills every default and checks every rule against the rest of the
	/// app's configuration.
	///
	/// # Errors
	///
	/// The first problem, as a [`CloudError`] naming the table and key.
	pub fn resolved(&self, app: &LeptoskitConfig) -> Result<ResolvedCloud, CloudError> {
		self.validate_top_level(app)?;
		let storage = self.resolved_storage()?;

		let database = self.resolved_database(app)?;
		let facts = Facts {
			app,
			database,
			live: live_signal(app),
		};
		let production = CloudEnvironment::default();
		let mut tables: Vec<(&str, &CloudEnvironment)> = self
			.environments
			.iter()
			.map(|(name, table)| (name.as_str(), table))
			.collect();

		if !self.environments.contains_key(PRODUCTION) {
			tables.push((PRODUCTION, &production));
		}

		let mut environments = BTreeMap::new();
		let mut claimed: BTreeMap<Domain, String> = BTreeMap::new();

		for (name, table) in tables {
			let slug = Slug::parse(name).map_err(|reason| CloudError::EnvironmentName {
				name: name.to_owned(),
				reason,
			})?;
			let environment = facts.environment(name, table)?;

			for domain in &environment.domains {
				if let Some(first) = claimed.insert(domain.clone(), name.to_owned()) {
					return Err(CloudError::SharedDomain {
						domain: domain.to_string(),
						first,
						second: name.to_owned(),
					});
				}
			}

			environments.insert(slug, environment);
		}

		Ok(ResolvedCloud {
			project: self.project.clone(),
			organization: self.organization.clone(),
			region: self.region.clone(),
			url: self
				.url
				.clone()
				.unwrap_or_else(|| DEFAULT_CLOUD_URL.to_owned()),
			storage,
			environments,
		})
	}

	fn resolved_database(&self, app: &LeptoskitConfig) -> Result<ResolvedDatabase, CloudError> {
		let table = self.database.clone().unwrap_or_default();

		let Some(db) = &app.db else {
			return match self.database {
				Some(_) => Err(CloudError::DatabaseWithoutDb),
				None => Ok(ResolvedDatabase::None),
			};
		};

		match db.dialect {
			DbDialect::Postgres => Ok(ResolvedDatabase::Postgres {
				size: table.size,
				backups: table.backups,
			}),
			DbDialect::Sqlite => {
				if table.size.instance().is_some() {
					return Err(CloudError::SqliteDatabaseSize { size: table.size });
				}

				if table.backups == Backups::Continuous {
					return Err(CloudError::SqliteContinuousBackups);
				}

				Ok(ResolvedDatabase::Sqlite {
					backups: table.backups,
				})
			}
		}
	}
}

/// What resolving one environment needs to know about the whole app.
struct Facts<'a> {
	app: &'a LeptoskitConfig,
	database: ResolvedDatabase,
	/// The key that says the app serves live queries, if any does.
	live: Option<&'static str>,
}

impl Facts<'_> {
	fn environment(
		&self,
		name: &str,
		table: &CloudEnvironment,
	) -> Result<ResolvedEnvironment, CloudError> {
		let at = format!("cloud.environments.{name}");
		let app = self.app_process(&at, table)?;

		if matches!(self.database, ResolvedDatabase::Sqlite { .. }) && app.scale.max() > 1 {
			return Err(CloudError::SqliteReplicas {
				at,
				max: app.scale.max(),
			});
		}

		let services = self.services(name, &at, table, app.scale)?;
		let mut domains: Vec<Domain> = Vec::with_capacity(table.domains.len());

		for written in &table.domains {
			let domain = Domain::parse(written).map_err(|error| CloudError::Domain {
				environment: name.to_owned(),
				error,
			})?;

			if domains.contains(&domain) {
				return Err(CloudError::RepeatedDomain {
					environment: name.to_owned(),
					domain: written.clone(),
				});
			}

			domains.push(domain);
		}

		if name == PRODUCTION && table.test_mcp {
			return Err(CloudError::ProductionTestMcpInEnv);
		}

		Ok(ResolvedEnvironment {
			app,
			services,
			database: self.database,
			domains,
			test_mcp: table.test_mcp,
		})
	}

	/// The app's server: `min` follows `sleep` when only `sleep` is written,
	/// and otherwise defaults to `0`, or `1` for an app that serves live
	/// queries and hasn't allowed sleeping with them.
	fn app_process(
		&self,
		at: &str,
		table: &CloudEnvironment,
	) -> Result<ResolvedProcess, CloudError> {
		let keeps_live = self.live.is_some() && !table.allow_sleep_with_live;
		let min = table.min.unwrap_or(match table.sleep {
			Some(Sleep::WhenIdle) => 0,
			Some(Sleep::Never) => 1,
			None => u32::from(keeps_live),
		});

		let scale = scale(at, min, table.max)?;
		let sleep = table.sleep.unwrap_or(Sleep::for_min(min));
		check_sleep(sleep, scale).map_err(|error| CloudError::Sleep {
			at: at.to_owned(),
			error,
		})?;

		if let (Sleep::WhenIdle, true, Some(signal)) = (sleep, keeps_live, self.live) {
			return Err(CloudError::SleepWithLive {
				at: at.to_owned(),
				signal,
			});
		}

		Ok(ResolvedProcess {
			size: table.size,
			scale,
			sleep,
		})
	}

	/// Every service that runs as a process. One without a table follows the
	/// app: it sleeps when the app sleeps and keeps one replica when the app
	/// keeps any.
	fn services(
		&self,
		environment: &str,
		at: &str,
		table: &CloudEnvironment,
		app: Scale,
	) -> Result<BTreeMap<String, ResolvedService>, CloudError> {
		for service in table.services.keys() {
			let Some(declared) = self.app.services.get(service) else {
				return Err(CloudError::UnknownService {
					environment: environment.to_owned(),
					service: service.clone(),
				});
			};

			if declared.url.is_some() {
				return Err(CloudError::RemoteService {
					environment: environment.to_owned(),
					service: service.clone(),
				});
			}
		}

		let engine = self
			.app
			.db
			.as_ref()
			.map_or(DbDialect::Sqlite, |db| db.dialect);
		let unplaced = CloudService::default();
		let mut services = BTreeMap::new();

		for (name, declared) in &self.app.services {
			if declared.url.is_some() {
				continue;
			}

			let placed = table.services.get(name).unwrap_or(&unplaced);
			let at = format!("{at}.services.{name}");
			let min = placed.min.unwrap_or(app.min().min(1));
			let scale = scale(&at, min, placed.max)?;
			let database = declared.database == Some(true);
			let share_database = declared.share_database == Some(true);

			if share_database {
				match self.database {
					ResolvedDatabase::None => {
						return Err(CloudError::SharedDatabaseWithoutDb {
							service: name.clone(),
						});
					}
					ResolvedDatabase::Sqlite { .. } => {
						return Err(CloudError::SqliteSharedDatabase {
							service: name.clone(),
						});
					}
					ResolvedDatabase::Postgres { .. } => {}
				}
			}

			if database && engine == DbDialect::Sqlite && scale.max() > 1 {
				return Err(CloudError::SqliteReplicas {
					at,
					max: scale.max(),
				});
			}

			services.insert(
				name.clone(),
				ResolvedService {
					process: ResolvedProcess {
						size: placed.size,
						scale,
						sleep: Sleep::for_min(min),
					},
					database,
					share_database,
				},
			);
		}

		Ok(services)
	}
}

/// A scale from `min` and an optional `max`, which defaults to `min`, or
/// `1`.
fn scale(at: &str, min: u32, max: Option<u32>) -> Result<Scale, CloudError> {
	Scale::new(min, max.unwrap_or(min.max(1))).map_err(|error| CloudError::Scale {
		at: at.to_owned(),
		error,
	})
}

/// The key that says the app serves live queries, if any does.
///
/// `leptoskit.toml` has no switch for live queries: a table is live when
/// its `#[table]` says so, which only the code knows. These keys only make
/// sense for an app that serves them, so they are what configuration can
/// tell.
fn live_signal(app: &LeptoskitConfig) -> Option<&'static str> {
	if app.rpc.live.relay_url_env.is_some() {
		return Some("rpc.live.relay_url_env");
	}

	if app.rpc.live_path.is_some() {
		return Some("rpc.live_path");
	}

	if app
		.db
		.as_ref()
		.is_some_and(|db| db.live_capture == DbLiveCapture::Replication)
	{
		return Some("db.live_capture");
	}

	None
}

/// A relative build context directory path, such as `"."` or `"../.."`.
fn check_context(written: &str) -> Result<(), CloudError> {
	let problem = |reason| {
		Err(CloudError::Context {
			path: written.to_owned(),
			reason,
		})
	};

	if written.is_empty() {
		return problem("must not be empty");
	}

	if written.starts_with('/')
		|| written
			.as_bytes()
			.get(1)
			.is_some_and(|second| *second == b':')
	{
		return problem("must be a relative path, such as `../..`");
	}

	if written.contains(['\\', '\0']) || written.chars().any(char::is_control) {
		return problem("must use forward slashes and contain no control characters");
	}

	if written.ends_with('/') || written.split('/').any(str::is_empty) {
		return problem("must not have leading, trailing, or repeated slashes");
	}

	Ok(())
}

/// A relative Dockerfile path inside the build context, such as
/// `"services/cloud/Dockerfile"`.
fn check_dockerfile(written: &str) -> Result<(), CloudError> {
	let problem = |reason| {
		Err(CloudError::Dockerfile {
			path: written.to_owned(),
			reason,
		})
	};

	if written.is_empty() {
		return problem("must not be empty");
	}

	if written.starts_with('/')
		|| written
			.as_bytes()
			.get(1)
			.is_some_and(|second| *second == b':')
	{
		return problem("must be a relative path inside the build context");
	}

	if written.contains(['\\', ',', '\0']) || written.chars().any(char::is_control) {
		return problem("must use forward slashes and contain no commas or control characters");
	}

	if written
		.split('/')
		.any(|segment| segment.is_empty() || segment == "." || segment == "..")
	{
		return problem("must stay inside the build context without `.`, `..`, or empty segments");
	}

	Ok(())
}

/// A cloud's address: `https://`, or `http://` on localhost, with a host and
/// nothing after it.
fn check_url(written: &str) -> Result<(), CloudError> {
	let problem = |reason| {
		Err(CloudError::Url {
			url: written.to_owned(),
			reason,
		})
	};
	let Ok(url) = url::Url::parse(written) else {
		return problem("isn't an address, such as `https://cloud.example.com`");
	};

	let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));

	match url.scheme() {
		"https" => {}

		"http" if local => {}
		"http" => return problem("must use https://; only localhost may use http://"),
		_ => return problem("must be an https:// address"),
	}

	if url.host_str().is_none_or(str::is_empty) {
		return problem("has no host");
	}

	if !url.username().is_empty() || url.password().is_some() {
		return problem("must not carry credentials; `lk cloud login` signs in");
	}

	if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
		return problem("must be just the origin, with no path, query, or fragment");
	}

	Ok(())
}

#[cfg(test)]
#[test]
fn collection_settings_do_not_imply_activation() {
	let cloud: CloudConfig =
		toml::from_str("[analytics]\nretention_days = 30\n[crashes]\nenabled = false").unwrap();
	assert_eq!(cloud.analytics.unwrap().retention_days.unwrap().get(), 30);
	assert_eq!(cloud.analytics.unwrap().enabled, None);
	assert_eq!(cloud.crashes.unwrap().enabled, Some(false));

	for value in ["0", "-1", "65536"] {
		assert!(
			toml::from_str::<CloudConfig>(&format!("[analytics]\nretention_days = {value}"))
				.is_err()
		);
	}
}
