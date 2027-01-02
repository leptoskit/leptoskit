//! How a deployment becomes the [`ReleaseSpec`] its cluster applies, and
//! the hostname an environment is served at.
//!
//! It happens in two steps. [`plan`] runs when the deployment is made, from
//! the resolved `[cloud]` table and the cluster's facts: it decides every
//! process's size and scale, refuses what the cloud can't run yet, and
//! writes the fine print. [`spec`] runs once the build says how each
//! process starts, and turns the plan into a spec that has passed
//! [`ReleaseSpec::validate`].
//!
//! # Hostnames
//!
//! An environment is served at `<label>.<apps domain>`, where the label is
//! `<project>-<organization>` for production and
//! `<environment>-<project>-<organization>` for any other environment.
//! A label longer than 63 characters, the DNS limit, keeps its first 54
//! characters and ends with `-` and eight hex digits of the SHA-256 of the
//! whole label ([`hostname_label`]). Slugs have hyphens of their own, so two
//! environments can still want the same label (`notes-app` in `acme` and
//! `notes` in `app-acme`); the control plane keeps hostnames unique, and the
//! second gets [`fallback_label`] instead, from its environment's ID. A label
//! that could be the address of a shared review ([`crate::reviews`]) gets
//! `app-` in front.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use leptoskit_cloud_runtime::DatabaseAccess;
use leptoskit_cloud_runtime::DedicatedDatabase;
use leptoskit_cloud_runtime::DedicatedDatabaseSize;
use leptoskit_cloud_runtime::Egress;
use leptoskit_cloud_runtime::EnvironmentRef;
use leptoskit_cloud_runtime::Image;
use leptoskit_cloud_runtime::PlatformService;
use leptoskit_cloud_runtime::Policy;
use leptoskit_cloud_runtime::Probes;
use leptoskit_cloud_runtime::Process;
use leptoskit_cloud_runtime::ProcessKind;
use leptoskit_cloud_runtime::Quota;
use leptoskit_cloud_runtime::ReleaseSpec;
use leptoskit_cloud_runtime::Resources;
use leptoskit_cloud_runtime::Route;
use leptoskit_cloud_runtime::Scale;
use leptoskit_cloud_runtime::SpecError;
use leptoskit_cloud_runtime::Tls;
use leptoskit_cloud_runtime::Volume;
use leptoskit_config::DbConfig;
use leptoskit_config::DbDialect;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::ServiceConfig;
use leptoskit_config::ServiceTrust;
use leptoskit_config::cloud::CloudConfig;
use leptoskit_config::cloud::ResolvedDatabase;
use leptoskit_config::cloud::ResolvedEnvironment;
use leptoskit_config::cloud::ResolvedProcess;
use sha2::Digest as _;
use uuid::Uuid;

use crate::deployments::AppFacts;
use crate::deployments::DatabaseDialect;
use crate::deployments::DeployConfig;
use crate::deployments::HostedService;
use crate::deployments::ServiceFacts;
use crate::operator::ClusterFacts;
use crate::projects::EnvironmentScale;
use crate::projects::ProcessScale;
use crate::size::Backups;
use crate::size::DatabaseExtension;
use crate::size::DatabaseSize;
use crate::size::Size;
use crate::size::Sleep;
use crate::workers::BuildServerOutput;

/// The longest DNS label.
pub const MAX_LABEL_LEN: usize = 63;

/// The app's process name.
pub const APP: &str = "app";

/// Where a SQLite app keeps its database file.
pub const SQLITE_MOUNT: &str = "/data";

/// The volume a SQLite app's database lives on, in GiB.
pub const SQLITE_VOLUME_GIB: u32 = 1;

/// The `DATABASE_URL` a SQLite app gets.
pub const SQLITE_URL: &str = "sqlite:///data/app.db";

/// The name a process finds its database's address under.
pub const DATABASE_URL: &str = "DATABASE_URL";

/// The default database pool size environment variable set automatically for
/// managed Postgres processes when not overridden.
pub const DB_MAX_CONNECTIONS: &str = "LEPTOSKIT_DB_MAX_CONNECTIONS";

/// The leased secret key carrying a dedicated database role's password for its
/// in-namespace `CloudNativePG` credentials Secret (`db-credentials`).
pub const DEDICATED_DATABASE_PASSWORD_SECRET: &str = "LEPTOSKIT_DB_PASSWORD";

/// The path prefix a public service is reached under on the app's hostname.
#[must_use]
pub fn service_prefix(name: &str) -> String {
	format!("/_leptoskit/services/{name}/")
}

/// The hostname label an environment wants: see the [module docs](self).
#[must_use]
pub fn hostname_label(
	organization: &str,
	project: &str,
	environment: &str,
	production: bool,
) -> String {
	let label = if production {
		format!("{project}-{organization}")
	} else {
		format!("{environment}-{project}-{organization}")
	};

	// Those names are the relay's, for reviews.
	if crate::reviews::is_relay_label(&label) {
		return format!("app-{label}");
	}

	shorten(&label)
}

/// The label an environment gets when the one it wants is taken: its
/// project and organisation's label, shortened to leave room, and twelve hex
/// digits of the SHA-256 of its ID, which no other environment has.
#[must_use]
pub fn fallback_label(organization: &str, project: &str, environment: Uuid) -> String {
	let digest = hex_digest(environment.as_bytes());
	let suffix = &digest[..12];
	let mut head = format!("{project}-{organization}");
	head.truncate(MAX_LABEL_LEN - suffix.len() - 1);
	let head = head.trim_end_matches('-');
	format!("{head}-{suffix}")
}

/// `label` when it fits a DNS label, or its first 54 characters, `-`, and
/// eight hex digits of its SHA-256.
fn shorten(label: &str) -> String {
	if label.len() <= MAX_LABEL_LEN {
		return label.to_owned();
	}

	let digest = hex_digest(label.as_bytes());
	let head = label[..MAX_LABEL_LEN - 9].trim_end_matches('-');
	format!("{head}-{}", &digest[..8])
}

fn hex_digest(bytes: &[u8]) -> String {
	const HEX: &[u8; 16] = b"0123456789abcdef";
	let hash = sha2::Sha256::digest(bytes);
	let mut out = String::with_capacity(64);

	for byte in hash {
		out.push(char::from(HEX[usize::from(byte >> 4)]));
		out.push(char::from(HEX[usize::from(byte & 0x0f)]));
	}

	out
}

/// What a remote service's address is taken to be when `[cloud]` is
/// resolved: resolution reads only whether a service has one.
const REMOTE_SERVICE: &str = "https://remote.service.invalid";

/// The parts of `leptoskit.toml` resolving `[cloud]` reads, rebuilt from
/// what the CLI reported: `[db] dialect`, whether the app serves live
/// queries, and each service's address, publicity, trust, and database.
#[must_use]
pub fn app_config(facts: &AppFacts) -> LeptoskitConfig {
	let mut app = LeptoskitConfig::default();

	if let Some(dialect) = facts.database {
		app.db = Some(DbConfig {
			dialect: match dialect {
				DatabaseDialect::Sqlite => DbDialect::Sqlite,
				DatabaseDialect::Postgres => DbDialect::Postgres,
			},
			..DbConfig::default()
		});
	}

	if facts.live {
		app.rpc.live_path = Some("/_leptoskit/live".to_owned());
	}

	for (name, service) in &facts.services {
		// A service the cloud serves itself is, to `[cloud]`, one that
		// runs elsewhere: no process, so nothing to size.
		let elsewhere = service.remote || is_hosted(service);
		app.services.insert(
			name.clone(),
			ServiceConfig {
				url: elsewhere.then(|| REMOTE_SERVICE.to_owned()),
				public: Some(service.public),
				database: Some(service.database && !elsewhere),
				share_database: Some(service.share_database && !elsewhere),
				trust: service.isolated.then_some(ServiceTrust::Isolated),
				..ServiceConfig::default()
			},
		);
	}

	app
}

/// Whether the cloud serves `service` itself rather than running a process
/// for it. A remote service is never hosted, whatever it reports.
fn is_hosted(service: &ServiceFacts) -> bool {
	!service.remote && service.hosted.is_some()
}

/// Why a deployment's configuration doesn't resolve.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid_config: {0}")]
pub struct ResolveError(String);

/// The most environments a `[cloud]` table may have.
pub const MAX_ENVIRONMENTS: usize = 50;

/// The most services an app may report, and the most one environment may
/// size.
pub const MAX_SERVICES: usize = 50;

/// The most custom hostnames one environment may answer on.
pub const MAX_DOMAINS: usize = 50;

/// The most custom public route prefixes one service may declare.
pub const MAX_SERVICE_ROUTES: usize = 32;

/// The most plain environment variables one service may declare.
pub const MAX_SERVICE_ENV: usize = 64;

/// The longest relative archive path (`app_dir`, `dockerfile`, or route).
pub const MAX_PATH_LEN: usize = 256;

/// The longest toolchain string an app may report.
pub const MAX_TOOLCHAIN_LEN: usize = 64;

/// The longest name of an environment or a service.
pub const MAX_NAME_LEN: usize = 100;

/// The longest custom hostname: DNS's own limit.
pub const MAX_DOMAIN_LEN: usize = 253;

fn check_archive_rel_path(what: &str, path: &str) -> Result<(), ResolveError> {
	if path.is_empty()
		|| path.len() > MAX_PATH_LEN
		|| path.starts_with('/')
		|| path.as_bytes().get(1).is_some_and(|second| *second == b':')
		|| path.contains(['\\', ',', '\0'])
		|| path.chars().any(char::is_control)
		|| path
			.split('/')
			.any(|segment| segment.is_empty() || segment == "." || segment == "..")
	{
		return Err(ResolveError(format!(
			"{what} `{path}` must be a relative path inside the source archive"
		)));
	}

	Ok(())
}

/// Checks `config` is no bigger than any real one before anything is made
/// of it: resolving copies every service into every environment, so a
/// table of thousands of each would cost the control plane their product.
fn bounded(config: &DeployConfig) -> Result<(), ResolveError> {
	fn count(what: &str, found: usize, most: usize) -> Result<(), ResolveError> {
		if found > most {
			return Err(ResolveError(format!(
				"{what} has {found} entries, and {most} is the most"
			)));
		}

		Ok(())
	}

	fn name<'a>(
		what: &str,
		names: impl IntoIterator<Item = &'a String>,
		longest: usize,
	) -> Result<(), ResolveError> {
		if names.into_iter().any(|name| name.len() > longest) {
			return Err(ResolveError(format!(
				"{what} has a name longer than {longest} characters"
			)));
		}

		Ok(())
	}

	if config.app.port == Some(0) {
		return Err(ResolveError(
			"`[serve] port` must be greater than zero".to_owned(),
		));
	}

	if let Some(app_dir) = &config.app.app_dir {
		check_archive_rel_path("`app_dir`", app_dir)?;
	}

	if let Some(dockerfile) = &config.app.dockerfile {
		check_archive_rel_path("`[cloud] dockerfile`", dockerfile)?;
	}

	if let Some(toolchain) = &config.app.toolchain {
		let valid = !toolchain.is_empty()
			&& toolchain.len() <= MAX_TOOLCHAIN_LEN
			&& toolchain
				.bytes()
				.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'));

		if !valid {
			return Err(ResolveError(format!(
				"toolchain `{toolchain}` must be 1 to {MAX_TOOLCHAIN_LEN} ASCII letters, digits, \
				 `.`, `-`, or `_`"
			)));
		}
	}

	count("`[services]`", config.app.services.len(), MAX_SERVICES)?;
	name("`[services]`", config.app.services.keys(), MAX_NAME_LEN)?;
	let mut seen_routes: Vec<(&str, &str)> = Vec::new();

	for (svc_name, service) in &config.app.services {
		if service.port == Some(0) {
			return Err(ResolveError(format!(
				"`services.{svc_name}.port` must be greater than zero"
			)));
		}

		if service.pool == Some(0) {
			return Err(ResolveError(format!(
				"`services.{svc_name}.pool` must be at least 1"
			)));
		}

		if service.database && service.share_database {
			return Err(ResolveError(format!(
				"`services.{svc_name}` sets both `database` and `share_database`; keep one"
			)));
		}

		if !service.routes.is_empty() && !service.public {
			return Err(ResolveError(format!(
				"`services.{svc_name}` has `routes` but isn't public; set `public = true`"
			)));
		}

		count(
			&format!("`services.{svc_name}.routes`"),
			service.routes.len(),
			MAX_SERVICE_ROUTES,
		)?;

		for route in &service.routes {
			if route.len() > MAX_PATH_LEN {
				return Err(ResolveError(format!(
					"`services.{svc_name}.routes` has a path longer than {MAX_PATH_LEN} characters"
				)));
			}

			if let Some(problem) = leptoskit_config::services::route_problem(route) {
				return Err(ResolveError(format!(
					"`services.{svc_name}.routes`: `{route}` {problem}"
				)));
			}

			if let Some((_, other)) = seen_routes
				.iter()
				.find(|(taken, _)| leptoskit_config::services::overlaps(taken, route))
			{
				return Err(ResolveError(format!(
					"`services.{svc_name}.routes`: `{route}` overlaps a route of `services.{other}`"
				)));
			}

			seen_routes.push((route.as_str(), svc_name.as_str()));
		}

		count(
			&format!("`services.{svc_name}.env`"),
			service.env.len(),
			MAX_SERVICE_ENV,
		)?;

		for (key, value) in &service.env {
			crate::config::check_name(key)
				.map_err(|reason| ResolveError(format!("`services.{svc_name}.env`: {reason}")))?;

			if value.len() > crate::config::MAX_VARIABLE_VALUE_LEN || value.contains('\0') {
				return Err(ResolveError(format!(
					"`services.{svc_name}.env.{key}` value is invalid or exceeds the size limit"
				)));
			}
		}
	}

	count(
		"`[cloud.environments]`",
		config.cloud.environments.len(),
		MAX_ENVIRONMENTS,
	)?;
	name(
		"`[cloud.environments]`",
		config.cloud.environments.keys(),
		MAX_NAME_LEN,
	)?;

	for environment in config.cloud.environments.values() {
		count(
			"an environment's `domains`",
			environment.domains.len(),
			MAX_DOMAINS,
		)?;
		name(
			"an environment's `domains`",
			&environment.domains,
			MAX_DOMAIN_LEN,
		)?;
		count(
			"an environment's `services`",
			environment.services.len(),
			MAX_SERVICES,
		)?;
		name(
			"an environment's `services`",
			environment.services.keys(),
			MAX_NAME_LEN,
		)?;
	}

	Ok(())
}

/// The environment `environment` as `config` resolves it, with
/// [`app_config`]'s facts. An environment the table doesn't list gets the
/// defaults, as production does.
///
/// # Errors
///
/// [`ResolveError`], naming the table and key, or saying what `config`
/// has too many of.
pub fn resolve(
	config: &DeployConfig,
	environment: &str,
) -> Result<ResolvedEnvironment, ResolveError> {
	bounded(config)?;
	let app = app_config(&config.app);
	let mut cloud: CloudConfig = config.cloud.clone();
	cloud
		.environments
		.entry(environment.to_owned())
		.or_default();
	let resolved = cloud
		.resolved(&app)
		.map_err(|error| ResolveError(error.to_string()))?;
	resolved
		.environments
		.into_iter()
		.find(|(name, _)| name.as_str() == environment)
		.map(|(_, resolved)| resolved)
		.ok_or_else(|| ResolveError(format!("`{environment}` isn't an environment's name")))
}

/// Every environment `config`'s `[cloud]` table has, production included,
/// resolved with [`app_config`]'s facts.
///
/// # Errors
///
/// [`ResolveError`], naming the table and key, or saying what `config`
/// has too many of.
pub fn resolve_all(
	config: &DeployConfig,
) -> Result<leptoskit_config::cloud::ResolvedCloud, ResolveError> {
	bounded(config)?;
	config
		.cloud
		.resolved(&app_config(&config.app))
		.map_err(|error| ResolveError(error.to_string()))
}

/// One process, as the plan runs it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[expect(
	clippy::struct_excessive_bools,
	reason = "each is a fact of its own, and the plans deployments keep name them this way"
)]
pub struct PlannedProcess {
	pub name: String,
	pub kind: ProcessKind,
	pub size: Size,
	pub min: u32,
	pub max: u32,
	pub sleep: bool,
	/// Reached from browsers: the app always, a service when `public`.
	pub routed: bool,
	/// Keeps the app's SQLite database on a volume.
	pub sqlite: bool,
	/// Uses the environment's managed Postgres database, as the app does:
	/// it starts with `DATABASE_URL` as a secret.
	#[serde(default)]
	pub postgres: bool,
	/// Extra public path prefixes routed to this service, beyond
	/// `/_leptoskit/services/<name>/`.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub routes: Vec<String>,
	/// Plain environment variables declared under `[services.<name>] env`.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub env: BTreeMap<String, String>,
	/// Optional database pool connection cap declared under
	/// `[services.<name>] pool`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub pool: Option<u32>,
}

/// The managed Postgres database a plan's environment has.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlannedDatabase {
	pub size: DatabaseSize,
	pub backups: Backups,
	/// Optional shared Postgres shard (`shared-2`, …, `shared-N`) assigned to
	/// this environment when the cluster runs multiple shared Postgres shards.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub shard: Option<String>,
	/// The extensions its worker creates in it.
	#[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
	pub extensions: BTreeSet<DatabaseExtension>,
}

/// The hosted notifications a plan's environment is a tenant of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlannedNotifications {
	/// Browsers reach it under `/_leptoskit/services/notifications/` on
	/// the environment's hostnames.
	pub public: bool,
	/// The app's server tells it who is signed in.
	pub forward_identity: bool,
}

/// The managed analytics a plan's environment is a tenant of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlannedAnalytics {
	/// Browsers reach it under `/_leptoskit/services/analytics/` on the
	/// environment's hostnames.
	pub public: bool,
	/// The app's server tells it who is signed in.
	pub forward_identity: bool,
}

/// What a deployment will run, before the build says how each process
/// starts.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Plan {
	/// The app first, then services by name.
	pub processes: Vec<PlannedProcess>,
	/// Whether the app has a SQLite database.
	pub sqlite: bool,
	/// Whether the app has a database at all.
	pub database: bool,
	/// The managed Postgres database, when that is the app's database.
	#[serde(default)]
	pub postgres: Option<PlannedDatabase>,
	/// The cluster's shared notifications service, when the app declares
	/// `[services.notifications]` with [`crate::notifications::CRATE`].
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub notifications: Option<PlannedNotifications>,
	/// The cluster's shared analytics collector, when the app's
	/// `[services.analytics]` is served by it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub analytics: Option<PlannedAnalytics>,
	/// What the release won't do, as sentences.
	pub fine_print: Vec<String>,
}

/// Why the cloud can't run a configuration yet.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
	/// The app's database is Postgres, and the environment's cluster has no
	/// Postgres server.
	#[error(
		"postgres_unavailable: the app's `[db]` is Postgres, and the cluster this environment \
		 runs on has no managed Postgres"
	)]
	PostgresUnavailable,
	/// A dedicated Postgres instance, which comes later.
	#[error(
		"dedicated_database_unavailable: `[cloud.database] size = \"{size}\"` is a dedicated \
		 Postgres instance, which the cloud can't run yet; use `shared`"
	)]
	DedicatedDatabase { size: DatabaseSize },
	/// A service with a Postgres database of its own, which comes later.
	#[error(
		"service_database_unavailable: `{name}` has `database = true`, and the cloud can't give a \
		 service a Postgres database of its own yet"
	)]
	ServiceDatabase { name: String },
	/// An isolated service asks to share the app's database.
	#[error(
		"isolated_shared_database: `{name}` has `share_database = true` and `trust = \
		 \"isolated\"`; only `first-party` services may share the app's database"
	)]
	IsolatedSharedDatabase { name: String },
	/// A service asks to share the app's database when the app has no database.
	#[error(
		"shared_database_without_db: `{name}` has `share_database = true`, but the app has no \
		 `[db]`"
	)]
	SharedDatabaseWithoutDb { name: String },
	/// An isolated service is public, and stripping cookies on its route
	/// comes later.
	#[error(
		"isolated_public_service: `{name}` is public and `trust = \"isolated\"`, which the cloud \
		 can't serve yet: its route would have to strip the app's cookies"
	)]
	IsolatedPublicService { name: String },
	/// A service shares the app's SQLite database, which lives on the app's
	/// own volume.
	#[error(
		"sqlite_shared: `{name}` uses the app's SQLite database, which lives on the app's own \
		 volume, so it can't run as a separate process"
	)]
	SqliteShared { name: String },
	/// The app uses hosted notifications, and the environment's cluster
	/// runs no notifications hub, or no Postgres server for its database.
	#[error(
		"notifications_unavailable: `[services.notifications]` is served by the cluster's shared \
		 notifications service, and the cluster this environment runs on has none"
	)]
	NotificationsUnavailable,
	/// The app uses managed analytics, and the environment's cluster runs
	/// no collector, or no Postgres server for its database.
	#[error(
		"analytics_unavailable: `[services.analytics]` is served by the cluster's shared \
		 analytics service, and the cluster this environment runs on has none"
	)]
	AnalyticsUnavailable,
	/// A hosted service under a name its paths don't answer to.
	#[error(
		"hosted_service_name: `{name}` is `{krate}`, which the cloud serves only as \
		 `[services.{expected}]`; rename the table"
	)]
	HostedServiceName {
		name: String,
		krate: &'static str,
		expected: &'static str,
	},
	/// A service's name can't name a process.
	#[error(
		"invalid_service_name: `{name}` can't name a process: it must be a DNS label other than \
		 `app`"
	)]
	ServiceName { name: String },
}

/// Plans an environment's release from its resolved `[cloud]` table.
///
/// `stored` is the environment's scale as `lk cloud env update` last set it, when
/// it differs from `leptoskit.toml`: then it wins, and the fine print says
/// so. `facts` says which services are public; `cluster` whether it can
/// wake a sleeping process.
///
/// # Errors
///
/// [`PlanError`] for what the cloud can't run yet.
pub fn plan(
	resolved: &ResolvedEnvironment,
	stored: Option<&EnvironmentScale>,
	facts: &AppFacts,
	cluster: &ClusterFacts,
) -> Result<Plan, PlanError> {
	let mut fine_print = Vec::new();

	let sqlite = match resolved.database {
		ResolvedDatabase::Postgres { .. } | ResolvedDatabase::None => false,
		ResolvedDatabase::Sqlite { .. } => true,
	};

	let postgres = match resolved.database {
		ResolvedDatabase::Postgres { size, backups } => {
			let Some(server) = &cluster.postgres else {
				return Err(PlanError::PostgresUnavailable);
			};

			if size != DatabaseSize::Shared && !server.dedicated_supported {
				return Err(PlanError::DedicatedDatabase { size });
			}

			Some(PlannedDatabase {
				size,
				backups,
				shard: None,
				extensions: facts.extensions.clone(),
			})
		}
		ResolvedDatabase::Sqlite { .. } | ResolvedDatabase::None => None,
	};

	if stored.is_some() {
		fine_print.push(
			"Its sizes and scale are the ones set with `lk cloud env update`, not the ones in \
			 `leptoskit.toml`; this deployment keeps them, and after that `leptoskit.toml` sets \
			 the scale again, so set them there to keep them."
				.to_owned(),
		);
	}

	let app_scale = stored.map_or_else(|| from_resolved(resolved.app), |stored| stored.app);
	let mut processes = vec![planned(
		APP,
		ProcessKind::App,
		app_scale,
		true,
		sqlite,
		cluster,
		&mut fine_print,
	)];
	processes[0].postgres = postgres.is_some();

	processes.extend(plan_services(
		resolved,
		stored,
		facts,
		cluster,
		&mut fine_print,
	)?);

	let notifications = hosted_notifications(facts, cluster)?;

	if notifications.is_some() {
		fine_print.push(
			"Its notifications are served by the cluster's shared notifications service, with a \
			 database of their own on the cluster's Postgres server, which isn't backed up on a \
			 schedule yet. Each push a provider accepts counts toward `notification_pushes`."
				.to_owned(),
		);
	}

	let analytics = managed_analytics(facts, cluster)?;

	if analytics.is_some() {
		fine_print.push(
			"Its crash reports and usage analytics are collected by the cluster's shared \
			 analytics service, with a database of their own on the cluster's Postgres server, \
			 which isn't backed up on a schedule yet. It collects only what an owner turned on, \
			 and nothing is charged for it."
				.to_owned(),
		);
	}

	if let Some(planned_db) = &postgres {
		if planned_db.size == DatabaseSize::Shared {
			fine_print.push(
				"Its Postgres database is a database and a role of its own on the cluster's \
				 shared server. It isn't backed up on a schedule yet, whatever `[cloud.database] \
				 backups` says: `create_backup` takes one when asked."
					.to_owned(),
			);
		} else if let Some(profile) = dedicated_profile(planned_db.size) {
			fine_print.push(format!(
				"Its Postgres database runs as a dedicated `{}` CloudNativePG cluster ({} vCPU, \
				 {} MiB memory, {} GiB disk, {} {}, max {} connections) in the environment's own \
				 namespace behind a local PgBouncer pooler.",
				profile.label,
				profile.cpu_millis / 1000,
				profile.memory_mib,
				profile.storage_gib,
				profile.instances,
				if profile.instances == 1 {
					"instance"
				} else {
					"instances"
				},
				profile.max_connections,
			));

			for extension in &planned_db.extensions {
				fine_print.push(format!(
					"Its migrations create the extension `{}`, which only a superuser may, and the \
					 cloud doesn't create it on a dedicated cluster yet: use the shared server.",
					extension.name()
				));
			}
		}
	}

	if sqlite {
		fine_print.push(format!(
			"The SQLite database lives on a {SQLITE_VOLUME_GIB} GiB volume at `{SQLITE_MOUNT}`, \
			 so the app runs one replica, and replacing it stops it before the new one starts."
		));
	}

	if !resolved.domains.is_empty() {
		let domains: Vec<String> = resolved
			.domains
			.iter()
			.map(|domain| format!("`{domain}`"))
			.collect();
		fine_print.push(format!(
			"It serves {} only once {} attached to the environment and verified.",
			domains.join(", "),
			if domains.len() == 1 {
				"it is"
			} else {
				"each is"
			}
		));
	}

	Ok(Plan {
		processes,
		sqlite,
		database: !matches!(resolved.database, ResolvedDatabase::None),
		postgres,
		notifications,
		analytics,
		fine_print,
	})
}

fn plan_services(
	resolved: &ResolvedEnvironment,
	stored: Option<&EnvironmentScale>,
	facts: &AppFacts,
	cluster: &ClusterFacts,
	fine_print: &mut Vec<String>,
) -> Result<Vec<PlannedProcess>, PlanError> {
	let sqlite = matches!(resolved.database, ResolvedDatabase::Sqlite { .. });
	let has_postgres = matches!(resolved.database, ResolvedDatabase::Postgres { .. });
	let mut services = Vec::with_capacity(resolved.services.len());

	for (name, service) in &resolved.services {
		if name == APP || !is_dns_label(name) {
			return Err(PlanError::ServiceName { name: name.clone() });
		}

		let declared = facts.services.get(name).cloned().unwrap_or_default();
		let share_database = service.share_database || declared.share_database;

		if declared.public && declared.isolated {
			return Err(PlanError::IsolatedPublicService { name: name.clone() });
		}

		if share_database {
			if declared.isolated {
				return Err(PlanError::IsolatedSharedDatabase { name: name.clone() });
			}

			if sqlite {
				return Err(PlanError::SqliteShared { name: name.clone() });
			}

			if !has_postgres {
				return Err(PlanError::SharedDatabaseWithoutDb { name: name.clone() });
			}
		}

		if sqlite && service.database {
			return Err(PlanError::SqliteShared { name: name.clone() });
		}

		if has_postgres && service.database {
			return Err(PlanError::ServiceDatabase { name: name.clone() });
		}

		let scale = stored
			.and_then(|stored| stored.services.get(name).copied())
			.unwrap_or_else(|| from_resolved(service.process));
		let mut process = planned(
			name,
			ProcessKind::Service,
			scale,
			declared.public,
			false,
			cluster,
			fine_print,
		);
		process.postgres = share_database && has_postgres;
		process.pool = share_database.then_some(declared.pool).flatten();
		process.routes = if declared.public {
			declared.routes
		} else {
			Vec::new()
		};

		process.env = declared.env;
		services.push(process);
	}

	Ok(services)
}

/// The one service of `facts` that the cloud serves as `hosted`, found by the
/// registry crate `krate`. It answers under its own name's paths, so its table
/// must be called `expected`.
fn hosted_service<'a>(
	facts: &'a AppFacts,
	hosted: HostedService,
	krate: &'static str,
	expected: &'static str,
) -> Result<Option<&'a ServiceFacts>, PlanError> {
	let mut found = None;

	for (name, service) in &facts.services {
		if !is_hosted(service) || service.hosted != Some(hosted) {
			continue;
		}

		if name != expected {
			return Err(PlanError::HostedServiceName {
				name: name.clone(),
				krate,
				expected,
			});
		}

		if service.public && service.isolated {
			return Err(PlanError::IsolatedPublicService { name: name.clone() });
		}

		found = Some(service);
	}

	Ok(found)
}

/// The hosted notifications `facts` declare, when the cluster can serve
/// them.
fn hosted_notifications(
	facts: &AppFacts,
	cluster: &ClusterFacts,
) -> Result<Option<PlannedNotifications>, PlanError> {
	let Some(service) = hosted_service(
		facts,
		HostedService::Notifications,
		crate::notifications::CRATE,
		crate::notifications::SERVICE,
	)?
	else {
		return Ok(None);
	};

	if cluster.notifications.is_none() || cluster.postgres.is_none() {
		return Err(PlanError::NotificationsUnavailable);
	}

	Ok(Some(PlannedNotifications {
		public: service.public,
		forward_identity: service.forward_identity,
	}))
}

/// The managed analytics `facts` declare, when the cluster can serve them.
fn managed_analytics(
	facts: &AppFacts,
	cluster: &ClusterFacts,
) -> Result<Option<PlannedAnalytics>, PlanError> {
	let Some(service) = hosted_service(
		facts,
		HostedService::Analytics,
		crate::analytics::CRATE,
		crate::analytics::SERVICE,
	)?
	else {
		return Ok(None);
	};

	if cluster.analytics.is_none() || cluster.postgres.is_none() {
		return Err(PlanError::AnalyticsUnavailable);
	}

	Ok(Some(PlannedAnalytics {
		public: service.public,
		forward_identity: service.forward_identity,
	}))
}

fn from_resolved(process: ResolvedProcess) -> ProcessScale {
	ProcessScale {
		size: process.size,
		min: process.scale.min(),
		max: process.scale.max(),
		sleep: process.sleep,
	}
}

/// One process of the plan, with what the cluster and the database allow.
fn planned(
	name: &str,
	kind: ProcessKind,
	scale: ProcessScale,
	routed: bool,
	sqlite: bool,
	cluster: &ClusterFacts,
	fine_print: &mut Vec<String>,
) -> PlannedProcess {
	let mut min = scale.min;
	let mut max = scale.max.max(1);
	let mut sleep = scale.sleep == Sleep::WhenIdle && min == 0;

	if sleep && !cluster.wakes_sleeping {
		fine_print.push(format!(
			"`{name}` won't sleep: its cluster can't wake a process on its first request, so it \
			 keeps one replica."
		));
		sleep = false;
	} else if sleep && !routed {
		fine_print.push(format!(
			"`{name}` won't sleep: only a process browsers reach can be woken by a request, so it \
			 keeps one replica."
		));
		sleep = false;
	}

	if !sleep && min == 0 {
		min = 1;
	}

	if sqlite && max > 1 {
		fine_print.push(format!(
			"`{name}` runs one replica, not {max}: its SQLite database can't be shared."
		));
		max = 1;
	}

	min = min.min(max);

	PlannedProcess {
		name: name.to_owned(),
		kind,
		size: scale.size,
		min,
		max,
		sleep,
		routed,
		sqlite,
		postgres: false,
		routes: Vec::new(),
		env: BTreeMap::new(),
		pool: None,
	}
}

/// Why a plan and a build don't make a spec.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SpecBuildError {
	/// The build didn't say how a process starts.
	#[error("the build didn't say how to run `{name}`")]
	MissingProcess { name: String },
	/// The plan has a Postgres database, and the cluster's facts no longer
	/// say where its server is.
	#[error("the cluster no longer has a Postgres server for this environment's database")]
	NoPostgres,
	/// The plan has hosted notifications, and the cluster's facts no longer
	/// say where its hub is, or the environment has no tenant.
	#[error("the cluster no longer has a notifications service for this environment")]
	NoNotifications,
	/// The spec failed [`ReleaseSpec::validate`].
	#[error("the release spec is invalid: {0}")]
	Invalid(#[from] SpecError),
}

/// What [`spec`] needs besides the plan and the build.
#[derive(Clone, Debug)]
pub struct SpecTarget<'a> {
	pub environment: EnvironmentRef,
	pub deployment: u64,
	pub hostname: &'a str,
	pub cluster: &'a ClusterFacts,
	/// The environment's variables, which every process starts with.
	pub variables: &'a BTreeMap<String, String>,
	/// The names of the environment's secrets, which every process starts
	/// with. The values never come here: a cluster worker is given them
	/// with the release it claims.
	pub secrets: &'a [String],
	/// The environment's verified custom domains. Each serves what the
	/// hostname does, with a certificate issued for it.
	pub domains: &'a [String],
	/// The environment's hosted notifications tenant, when it has one.
	pub notifications: Option<Uuid>,
	/// Optional shared Postgres shard assigned to this environment's database.
	pub database_shard: Option<&'a str>,
	/// The environment's structural kind (`production`, `staging`, or
	/// `preview`), injected as `LEPTOSKIT_ENVIRONMENT_KIND`.
	pub environment_kind: crate::projects::EnvironmentKind,
	/// The cloud's issuer, such as `https://cloud.leptoskit.dev`: the app's
	/// auth trusts the tokens it signs for this environment on its
	/// `/auth/operator` routes, so the project's team can help its users
	/// from the console.
	pub platform: Option<&'a str>,
}

/// The environment variable naming the structural environment kind
/// (`production`, `staging`, or `preview`), injected into every process.
pub const ENVIRONMENT_KIND: &str = "LEPTOSKIT_ENVIRONMENT_KIND";

/// The environment variable naming the issuer whose tokens the app's auth
/// takes on its `/auth/operator` routes, as `leptoskit_auth` reads it.
pub const PLATFORM_ISSUER: &str = "LEPTOSKIT_PLATFORM_ISSUER";

/// The environment variable naming this deployment, as the cloud's tokens
/// must: the environment's ID.
pub const PLATFORM_AUDIENCE: &str = "LEPTOSKIT_PLATFORM_AUDIENCE";

/// The environment variable holding the name the app's activity gives the
/// cloud, before the person's own.
pub const PLATFORM_NAME: &str = "LEPTOSKIT_PLATFORM_NAME";

/// What the app's activity calls the cloud, as in "LeptosKit Cloud: Ana
/// Lima".
pub const PLATFORM_NAME_VALUE: &str = "LeptosKit Cloud";

fn web_asset_route(
	output: &BuildServerOutput,
) -> Result<Option<leptoskit_cloud_runtime::spec::WebAssetRoute>, SpecError> {
	let Some(crate::workers::WebAssets::Offloaded(assets)) = &output.web_assets else {
		return Ok(None);
	};
	let Some(location) = assets
		.location
		.as_deref()
		.and_then(|location| location.strip_prefix("s3://"))
	else {
		return Ok(None);
	};
	let (_, key) = location.split_once('/').ok_or(SpecError::WebAssetPath)?;
	let manifest = crate::archive::Digest::parse(&assets.manifest_digest)
		.map_err(|_| SpecError::WebAssetPath)?;
	let digest = manifest
		.as_str()
		.strip_prefix("sha256:")
		.ok_or(SpecError::WebAssetPath)?;
	let manifest_name = format!("manifests/{digest}.json");
	let stem = key
		.strip_suffix(&manifest_name)
		.filter(|stem| stem.is_empty() || stem.ends_with('/'))
		.ok_or(SpecError::WebAssetPath)?;
	Ok(Some(leptoskit_cloud_runtime::spec::WebAssetRoute {
		prefix: assets.prefix.clone(),
		directory: format!("{stem}assets/{digest}"),
	}))
}

/// The spec for `plan`, built as `output` says, checked with
/// [`ReleaseSpec::validate`]. Its quota is exactly what its processes need
/// at full scale, with a surge replica each for rolling updates.
///
/// # Errors
///
/// [`SpecBuildError`] when the build leaves a process out, or the spec is
/// invalid.
pub fn spec(
	plan: &Plan,
	output: &BuildServerOutput,
	target: &SpecTarget<'_>,
) -> Result<ReleaseSpec, SpecBuildError> {
	let mut processes = Vec::with_capacity(plan.processes.len());
	let mut routes = Vec::new();
	let hub = match (
		&plan.notifications,
		&target.cluster.notifications,
		target.notifications,
	) {
		(None, ..) => None,
		(Some(planned), Some(hub), Some(tenant)) => Some((planned, hub, tenant)),

		(Some(_), ..) => return Err(SpecBuildError::NoNotifications),
	};
	let public_origin = format!(
		"https://{}",
		target
			.domains
			.first()
			.map_or(target.hostname, String::as_str)
	);

	for planned in &plan.processes {
		let facts = output
			.processes
			.iter()
			.find(|facts| facts.name == planned.name)
			.ok_or_else(|| SpecBuildError::MissingProcess {
				name: planned.name.clone(),
			})?;
		let image = facts.image.as_ref().unwrap_or(&output.image);
		let mut env = build_process_env(plan, planned, facts.port, target, &public_origin);
		let mut volumes = Vec::new();

		if planned.sqlite {
			env.insert(DATABASE_URL.to_owned(), SQLITE_URL.to_owned());
			volumes.push(Volume {
				name: "data".to_owned(),
				mount_path: SQLITE_MOUNT.to_owned(),
				size_gib: SQLITE_VOLUME_GIB,
			});
		}

		let mut secret_env: BTreeMap<String, String> = target
			.secrets
			.iter()
			.filter(|name| !env.contains_key(*name))
			.map(|name| (name.clone(), name.clone()))
			.collect();

		if planned.postgres {
			apply_postgres_env(plan, planned, target, &mut env, &mut secret_env);
		}

		if let (ProcessKind::App, Some(hub)) = (planned.kind, &hub) {
			reach_notifications(&mut env, &mut secret_env, *hub);
		}

		processes.push(Process {
			name: planned.name.clone(),
			kind: planned.kind,
			image: Image {
				repository: image.repository.clone(),
				digest: image.digest.as_str().to_owned(),
			},
			command: facts.command.clone(),
			args: facts.args.clone(),
			port: facts.port,
			probes: Probes {
				ready: facts.ready_path.clone(),
				live: facts.live_path.clone(),
			},
			secret_env,
			env,
			resources: Resources {
				cpu_request_millis: planned.size.cpu_request_millicores(),
				cpu_limit_millis: planned.size.cpu_limit_millicores(),
				memory_mib: planned.size.memory_mib(),
			},
			scale: Scale {
				min: planned.min,
				max: planned.max,
				sleep: planned.sleep,
			},
			volumes,
		});

		if planned.routed {
			push_process_routes(planned, target, &mut routes);
		}
	}

	let platform = hub.map_or_else(Vec::new, |hub| {
		bridge_notifications(hub, target, &mut routes)
	});

	let (database_access, dedicated_database) = spec_database(plan, target)?;
	let quota = Quota::for_release(&processes, dedicated_database.as_ref());
	let spec = ReleaseSpec {
		web_assets: web_asset_route(output)?,
		platform,
		environment: target.environment.clone(),
		deployment: target.deployment,
		processes,
		routes,
		database: dedicated_database,
		policy: Policy {
			runtime_class: target.cluster.runtime_class.clone(),
			confidential: None,
			egress: Egress::Internet,
			egress_allowlist: Vec::new(),
			quota,
			database: database_access,
		},
	};
	spec.validate()?;
	Ok(spec)
}

fn build_process_env(
	plan: &Plan,
	planned: &PlannedProcess,
	port: u16,
	target: &SpecTarget<'_>,
	public_origin: &str,
) -> BTreeMap<String, String> {
	// Environment-wide variables come first, then per-service static
	// variables from `[services.<name>.env]`, and finally what the cloud
	// sets itself, so nothing stands in for cloud-managed values;
	// `config::check_name` refuses those names too.
	let mut env = target.variables.clone();
	env.extend(planned.env.clone());
	env.insert("PORT".to_owned(), port.to_string());
	env.insert(
		"LEPTOSKIT_ENVIRONMENT".to_owned(),
		target.environment.environment.slug.clone(),
	);
	env.insert(
		ENVIRONMENT_KIND.to_owned(),
		target.environment_kind.as_str().to_owned(),
	);
	env.insert(
		"LEPTOSKIT_DEPLOYMENT".to_owned(),
		target.deployment.to_string(),
	);
	env.insert(
		"LEPTOSKIT_PUBLIC_ORIGIN".to_owned(),
		public_origin.to_owned(),
	);

	match planned.kind {
		ProcessKind::App => {
			for service in plan
				.processes
				.iter()
				.filter(|process| process.kind == ProcessKind::Service)
			{
				let segment = leptoskit_config::services::env_segment(&service.name);
				env.insert(
					format!("LEPTOSKIT_SERVICE_{segment}_URL"),
					format!("http://{}", service.name),
				);
			}
		}
		ProcessKind::Service => {
			env.insert("LEPTOSKIT_SERVICE_NAME".to_owned(), planned.name.clone());
			env.insert(
				"LEPTOSKIT_SERVICE_ADDR".to_owned(),
				format!("0.0.0.0:{port}"),
			);
			env.insert("LEPTOSKIT_APP_URL".to_owned(), format!("http://{APP}"));
		}
	}

	if let Some(issuer) = target.platform {
		env.insert(PLATFORM_ISSUER.to_owned(), issuer.to_owned());
		env.insert(
			PLATFORM_AUDIENCE.to_owned(),
			target.environment.environment.id.to_string(),
		);
		env.insert(PLATFORM_NAME.to_owned(), PLATFORM_NAME_VALUE.to_owned());
	}

	env
}

fn apply_postgres_env(
	plan: &Plan,
	planned: &PlannedProcess,
	target: &SpecTarget<'_>,
	env: &mut BTreeMap<String, String>,
	secret_env: &mut BTreeMap<String, String>,
) {
	// The address holds the role's password, so it is a secret:
	// named here, and given to the cluster's worker with the
	// release it claims.
	env.remove(DATABASE_URL);
	secret_env.insert(DATABASE_URL.to_owned(), DATABASE_URL.to_owned());

	if !env.contains_key(DB_MAX_CONNECTIONS)
		&& !secret_env.contains_key(DB_MAX_CONNECTIONS)
		&& let Some(planned_db) = &plan.postgres
	{
		let shard_name = target.database_shard.or(planned_db.shard.as_deref());
		let pooled_shared = target
			.cluster
			.postgres
			.as_ref()
			.and_then(|server| server.resolve_shard(shard_name))
			.is_some_and(|resolved| resolved.pooler_host.is_some());
		let default_pool = default_db_max_connections(planned_db.size, pooled_shared);
		let max_connections = planned
			.pool
			.map_or(default_pool, |requested| requested.min(default_pool));
		env.insert(DB_MAX_CONNECTIONS.to_owned(), max_connections.to_string());
	}
}

fn push_process_routes(planned: &PlannedProcess, target: &SpecTarget<'_>, routes: &mut Vec<Route>) {
	let prefixes: Vec<String> = match planned.kind {
		ProcessKind::App => vec!["/".to_owned()],
		ProcessKind::Service => std::iter::once(service_prefix(&planned.name))
			.chain(planned.routes.iter().cloned())
			.collect(),
	};

	for path_prefix in prefixes {
		routes.push(Route {
			hostname: target.hostname.to_owned(),
			path_prefix: path_prefix.clone(),
			process: planned.name.clone(),
			strip_cookies: false,
			tls: Tls::Wildcard,
		});

		for domain in target.domains {
			routes.push(Route {
				hostname: domain.clone(),
				path_prefix: path_prefix.clone(),
				process: planned.name.clone(),
				strip_cookies: false,
				tls: Tls::Issued,
			});
		}
	}
}

fn spec_database(
	plan: &Plan,
	target: &SpecTarget<'_>,
) -> Result<(Option<DatabaseAccess>, Option<DedicatedDatabase>), SpecBuildError> {
	match (&plan.postgres, &target.cluster.postgres) {
		(None, _) => Ok((None, None)),
		(Some(_), None) => Err(SpecBuildError::NoPostgres),

		(Some(planned_db), Some(server)) if planned_db.size == DatabaseSize::Shared => {
			let shard_name = target.database_shard.or(planned_db.shard.as_deref());
			let resolved = server
				.resolve_shard(shard_name)
				.ok_or(SpecBuildError::NoPostgres)?;
			Ok((
				Some(DatabaseAccess {
					namespace: resolved.namespace.to_owned(),
					port: resolved.port,
					pooler_port: resolved.distinct_pooler_port(),
				}),
				None,
			))
		}

		(Some(planned_db), Some(server)) => {
			if !server.dedicated_supported {
				return Err(SpecBuildError::NoPostgres);
			}

			let Some(profile) = dedicated_profile(planned_db.size) else {
				return Err(SpecBuildError::NoPostgres);
			};
			let dedicated = DedicatedDatabase {
				size: profile.size,
				name: format!("env_{}", target.environment.environment.id.simple()),
				storage_gib: profile.storage_gib,
				cpu_millis: profile.cpu_millis,
				memory_mib: profile.memory_mib,
				instances: profile.instances,
				max_connections: profile.max_connections,
				storage_class: server.dedicated_storage_class.clone(),
				backup_bucket: None,
				secret_key: DEDICATED_DATABASE_PASSWORD_SECRET.to_owned(),
			};
			Ok((None, Some(dedicated)))
		}
	}
}

#[derive(Clone, Copy, Debug)]
struct DedicatedProfile {
	label: &'static str,
	size: DedicatedDatabaseSize,
	cpu_millis: u32,
	memory_mib: u32,
	storage_gib: u32,
	instances: u16,
	max_connections: u32,
}

const fn dedicated_profile(size: DatabaseSize) -> Option<DedicatedProfile> {
	match size {
		DatabaseSize::Shared => None,
		DatabaseSize::S => Some(DedicatedProfile {
			label: "s",
			size: DedicatedDatabaseSize::S,
			cpu_millis: 1_000,
			memory_mib: 1_024,
			storage_gib: 20,
			instances: 1,
			max_connections: 200,
		}),
		DatabaseSize::M => Some(DedicatedProfile {
			label: "m",
			size: DedicatedDatabaseSize::M,
			cpu_millis: 2_000,
			memory_mib: 4_096,
			storage_gib: 50,
			instances: 2,
			max_connections: 400,
		}),
		DatabaseSize::L => Some(DedicatedProfile {
			label: "l",
			size: DedicatedDatabaseSize::L,
			cpu_millis: 4_000,
			memory_mib: 8_192,
			storage_gib: 200,
			instances: 3,
			max_connections: 800,
		}),
	}
}

/// Default per-process database connection pool size for a managed Postgres
/// tier. Shared apps keep tiny pools (4 direct, 8 when multiplexed behind
/// `PgBouncer`) so thousands of tenants cannot exhaust Postgres's
/// `max_connections`.
const fn default_db_max_connections(size: DatabaseSize, pooled_shared: bool) -> u32 {
	match size {
		DatabaseSize::Shared if pooled_shared => 8,
		DatabaseSize::Shared => 4,
		DatabaseSize::S => 20,
		DatabaseSize::M => 40,
		DatabaseSize::L => 80,
	}
}

/// The hub serving a plan's hosted notifications: what is planned, where
/// the hub is, and the environment's tenant.
type Hub<'a> = (
	&'a PlannedNotifications,
	&'a crate::operator::ClusterNotifications,
	Uuid,
);

/// The app's server calls hosted notifications as it would its own
/// service: at an address, with a token, under the tenant's path.
fn reach_notifications(
	env: &mut BTreeMap<String, String>,
	secret_env: &mut BTreeMap<String, String>,
	(notifications, server, tenant): Hub<'_>,
) {
	use crate::notifications::IDENTITY_ENV;
	use crate::notifications::TOKEN_ENV;
	use crate::notifications::URL_ENV;

	env.insert(
		URL_ENV.to_owned(),
		format!(
			"http://{}:{}{}",
			server.host,
			server.port,
			crate::notifications::tenant_path(tenant)
		),
	);

	if notifications.forward_identity {
		env.insert(IDENTITY_ENV.to_owned(), "forward".to_owned());
	} else {
		env.remove(IDENTITY_ENV);
	}

	env.remove(TOKEN_ENV);
	secret_env.insert(TOKEN_ENV.to_owned(), TOKEN_ENV.to_owned());
}

/// The bridge to the hub, and, when the service is public, a route to it on
/// the hostname and each verified domain.
fn bridge_notifications(
	(notifications, server, _): Hub<'_>,
	target: &SpecTarget<'_>,
	routes: &mut Vec<Route>,
) -> Vec<PlatformService> {
	if notifications.public {
		let hostnames = std::iter::once((target.hostname, Tls::Wildcard)).chain(
			target
				.domains
				.iter()
				.map(|domain| (domain.as_str(), Tls::Issued)),
		);

		for (hostname, tls) in hostnames {
			routes.push(Route {
				hostname: hostname.to_owned(),
				path_prefix: service_prefix(crate::notifications::SERVICE),
				process: crate::notifications::PLATFORM_SERVICE.to_owned(),
				strip_cookies: false,
				tls,
			});
		}
	}

	vec![PlatformService {
		name: crate::notifications::PLATFORM_SERVICE.to_owned(),
		namespace: server.namespace.clone(),
		host: server.host.clone(),
		port: server.port,
	}]
}

/// Whether `name` is a DNS label: 1 to 63 lower-case letters, digits, and
/// hyphens, starting with a letter and not ending with a hyphen.
#[must_use]
pub fn is_dns_label(name: &str) -> bool {
	(1..=MAX_LABEL_LEN).contains(&name.len())
		&& name.starts_with(|first: char| first.is_ascii_lowercase())
		&& !name.ends_with('-')
		&& name.chars().all(|character| {
			character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
		})
}

#[cfg(test)]
mod tests {
	use leptoskit_cloud_runtime::NamedRef;
	use leptoskit_config::LeptoskitConfig;
	use leptoskit_config::cloud::ResolvedCloud;

	use super::*;
	use crate::archive::Digest;
	use crate::deployments::ServiceFacts;
	use crate::workers::BuiltImage;
	use crate::workers::ProcessFacts;

	fn digest(byte: char) -> Digest {
		Digest::parse(&format!("sha256:{}", byte.to_string().repeat(64))).unwrap()
	}

	fn environment() -> EnvironmentRef {
		let named = |slug: &str| NamedRef {
			slug: slug.to_owned(),
			id: Uuid::now_v7(),
		};
		EnvironmentRef {
			organization: named("acme"),
			project: named("notes"),
			environment: named("production"),
		}
	}

	fn resolve(toml: &str) -> ResolvedCloud {
		let app: LeptoskitConfig = toml::from_str(toml).expect("leptoskit.toml");
		app.cloud
			.clone()
			.unwrap_or_default()
			.resolved(&app)
			.expect("[cloud] resolves")
	}

	fn production(cloud: &ResolvedCloud) -> &ResolvedEnvironment {
		cloud
			.environments
			.iter()
			.find(|(name, _)| name.as_str() == "production")
			.map(|(_, environment)| environment)
			.expect("production")
	}

	fn output(names: &[&str]) -> BuildServerOutput {
		BuildServerOutput {
			image: BuiltImage {
				repository: "registry.example.com/acme/notes".to_owned(),
				digest: digest('a'),
			},
			processes: names
				.iter()
				.map(|name| ProcessFacts {
					name: (*name).to_owned(),
					image: None,
					command: vec![format!("/bin/{name}")],
					args: Vec::new(),
					port: 8080,
					ready_path: "/readyz".to_owned(),
					live_path: "/healthz".to_owned(),
				})
				.collect(),
			web_assets: None,
			migrations: Vec::new(),
			steps: Vec::new(),
			verification: None,
		}
	}

	fn built(plan: &Plan, names: &[&str]) -> ReleaseSpec {
		let cluster = ClusterFacts {
			runtime_class: Some("gvisor".to_owned()),
			wakes_sleeping: true,
			postgres: Some(server()),
			notifications: Some(hub()),
			..ClusterFacts::default()
		};
		built_on(plan, names, &cluster, &BTreeMap::new())
	}

	fn built_on(
		plan: &Plan,
		names: &[&str],
		cluster: &ClusterFacts,
		variables: &BTreeMap<String, String>,
	) -> ReleaseSpec {
		let spec = spec(
			plan,
			&output(names),
			&SpecTarget {
				environment: environment(),
				deployment: 1,
				hostname: "notes-acme.leptoskit.app",
				cluster,
				variables,
				secrets: &[],
				domains: &[],
				notifications: Some(TENANT),
				database_shard: None,
				environment_kind: crate::projects::EnvironmentKind::Production,
				platform: Some(ISSUER),
			},
		)
		.expect("a spec");
		// Every spec validates, and its quota fits its processes (plus any
		// dedicated database) at full scale with their surge.
		assert_eq!(spec.validate(), Ok(()));
		assert_eq!(
			spec.policy.quota,
			Quota::for_release(&spec.processes, spec.database.as_ref())
		);
		spec
	}

	const WAKES: ClusterFacts = ClusterFacts {
		runtime_class: None,
		wakes_sleeping: true,
		postgres: None,
		notifications: None,
		analytics: None,
		max_environments: None,
		cpu_capacity_millis: None,
		memory_capacity_mib: None,
		draining: false,
		weight: crate::operator::DEFAULT_CLUSTER_WEIGHT,
		ingress_domain: None,
	};

	const TENANT: Uuid = Uuid::from_u128(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);

	const ISSUER: &str = "https://cloud.leptoskit.dev";

	fn hub() -> crate::operator::ClusterNotifications {
		crate::operator::ClusterNotifications {
			namespace: "leptoskit-notifications".to_owned(),
			host: "hub.leptoskit-notifications.svc.cluster.local".to_owned(),
			port: 8080,
		}
	}

	fn server() -> crate::operator::ClusterPostgres {
		crate::operator::ClusterPostgres {
			namespace: "leptoskit-postgres".to_owned(),
			host: "postgres-rw.leptoskit-postgres.svc".to_owned(),
			port: 5432,
			tls: true,
			pooler_host: None,
			pooler_port: None,
			dedicated_supported: false,
			dedicated_storage_class: None,
			shared_storage_limit_mib: None,
			shards: Vec::new(),
		}
	}

	#[test]
	fn an_app_alone() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[cloud]\nproject = \
			 \"notes\"\n[cloud.environments.production]\nsize = \"s\"\nmin = 1\nmax = 3\nsleep = \
			 \"never\"\n",
		);
		let plan = plan(production(&cloud), None, &AppFacts::default(), &WAKES).unwrap();
		let spec = built(&plan, &["app"]);
		assert_eq!(spec.processes.len(), 1);
		let app = &spec.processes[0];
		assert_eq!(
			(app.scale.min, app.scale.max, app.scale.sleep),
			(1, 3, false)
		);
		assert_eq!(app.resources.memory_mib, 256);
		assert_eq!(spec.routes.len(), 1);

		assert_eq!(spec.routes[0].path_prefix, "/");
		assert_eq!(spec.policy.runtime_class.as_deref(), Some("gvisor"));
		// Three replicas and one surge.
		assert_eq!(spec.policy.quota.pods, 4);
	}

	#[test]
	fn every_process_trusts_the_cloud_for_its_environment() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[cloud]\nproject = \"notes\"\n[cloud.environments.production]\n",
		);
		let plan = plan(production(&cloud), None, &AppFacts::default(), &WAKES).unwrap();
		let spec = built(&plan, &["app"]);
		let env = &spec.processes[0].env;
		assert_eq!(env.get(PLATFORM_ISSUER).map(String::as_str), Some(ISSUER));
		assert_eq!(
			env.get(PLATFORM_AUDIENCE),
			Some(&spec.environment.environment.id.to_string())
		);
		assert_eq!(
			env.get(PLATFORM_NAME).map(String::as_str),
			Some("LeptosKit Cloud")
		);
	}

	#[test]
	fn an_app_and_two_services_one_public() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[services.search]\npackage = \"search\"\npublic = \
			 true\n[services.mailer]\npackage = \"mailer\"\n[cloud]\nproject = \
			 \"notes\"\n[cloud.environments.production]\nmin = 1\n",
		);
		let mut facts = AppFacts::default();
		facts.services.insert(
			"search".to_owned(),
			ServiceFacts {
				public: true,
				..ServiceFacts::default()
			},
		);
		facts
			.services
			.insert("mailer".to_owned(), ServiceFacts::default());
		let plan = plan(production(&cloud), None, &facts, &WAKES).unwrap();
		let spec = built(&plan, &["app", "search", "mailer"]);
		let names: Vec<&str> = spec.processes.iter().map(|p| p.name.as_str()).collect();
		assert_eq!(names, ["app", "mailer", "search"]);

		let routed: Vec<(&str, &str)> = spec
			.routes
			.iter()
			.map(|route| (route.process.as_str(), route.path_prefix.as_str()))
			.collect();
		assert_eq!(
			routed,
			[("app", "/"), ("search", "/_leptoskit/services/search/")]
		);
	}

	#[test]
	fn sqlite_gets_a_volume_and_one_replica() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[db]\ndialect = \"sqlite\"\n[cloud]\nproject = \
			 \"notes\"\n[cloud.environments.production]\nmin = 1\n",
		);
		let plan = plan(production(&cloud), None, &AppFacts::default(), &WAKES).unwrap();
		assert!(plan.sqlite);
		let spec = built(&plan, &["app"]);
		let app = &spec.processes[0];
		assert_eq!(app.scale.max, 1);
		assert_eq!(app.volumes.len(), 1);
		assert_eq!(
			app.env.get("DATABASE_URL").map(String::as_str),
			Some(SQLITE_URL)
		);

		// A process with a volume gets no surge replica.
		assert_eq!(spec.policy.quota.pods, 1);
		assert_eq!(spec.policy.quota.storage_gib, SQLITE_VOLUME_GIB);

		// The console's scale can't give it a second replica either.
		let mut stored = EnvironmentScale::sleeping();
		stored.app = ProcessScale {
			size: Size::M,
			min: 1,
			max: 4,
			sleep: Sleep::Never,
		};
		let plan = super::plan(
			production(&cloud),
			Some(&stored),
			&AppFacts::default(),
			&WAKES,
		)
		.unwrap();
		assert_eq!(plan.processes[0].max, 1);
		assert!(
			plan.fine_print
				.iter()
				.any(|line| line.contains("one replica, not 4"))
		);
	}

	#[test]
	fn postgres_needs_a_cluster_with_a_server() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[db]\ndialect = \"postgres\"\n[cloud]\nproject = \"notes\"\n",
		);
		assert_eq!(
			plan(production(&cloud), None, &AppFacts::default(), &WAKES),
			Err(PlanError::PostgresUnavailable)
		);
	}

	#[test]
	fn postgres_is_a_secret_address_and_a_door() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[db]\ndialect = \"postgres\"\n[services.mailer]\npackage = \
			 \"mailer\"\n[cloud]\nproject = \"notes\"\n[cloud.environments.production]\nmin = \
			 1\nmax = 3\n",
		);
		let with_server = ClusterFacts {
			postgres: Some(server()),
			..WAKES
		};
		let plan = plan(production(&cloud), None, &AppFacts::default(), &with_server).unwrap();
		assert!(!plan.sqlite && plan.database);
		assert_eq!(
			plan.postgres,
			Some(PlannedDatabase {
				size: DatabaseSize::Shared,
				backups: Backups::Daily,
				shard: None,
				extensions: BTreeSet::new(),
			})
		);
		assert!(
			plan.fine_print
				.iter()
				.any(|line| line.contains("isn't backed up on a schedule yet")),
			"{:?}",
			plan.fine_print
		);
		let spec = built(&plan, &["app", "mailer"]);

		for process in &spec.processes {
			// Never in the plain environment, and only the app's.
			assert!(!process.env.contains_key(DATABASE_URL), "{}", process.name);
			assert_eq!(process.volumes, []);
			assert_eq!(
				process.secret_env.contains_key(DATABASE_URL),
				process.name == APP,
				"{}",
				process.name
			);
		}

		// Shared unpooled Postgres defaults to 4 connections per process.
		assert_eq!(
			spec.processes[0]
				.env
				.get(DB_MAX_CONNECTIONS)
				.map(String::as_str),
			Some("4")
		);
		assert!(
			!spec.processes[1].env.contains_key(DB_MAX_CONNECTIONS),
			"services without DB should not get DB_MAX_CONNECTIONS"
		);

		// More than one replica, unlike SQLite.
		assert_eq!(spec.processes[0].scale.max, 3);
		assert_eq!(spec.database, None);
		assert_eq!(
			spec.policy.database,
			Some(DatabaseAccess {
				namespace: "leptoskit-postgres".to_owned(),
				port: 5432,
				pooler_port: None,
			})
		);
	}

	#[test]
	fn shared_postgres_with_pooler_sets_pool_size_and_opens_distinct_port() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[db]\ndialect = \"postgres\"\n[cloud]\nproject = \
			 \"notes\"\n[cloud.environments.production]\nmin = 1\n",
		);
		let mut pooled_server = server();
		pooled_server.pooler_host = Some("shared-pooler-rw.leptoskit-postgres.svc".to_owned());
		pooled_server.pooler_port = Some(6432);
		let cluster = ClusterFacts {
			runtime_class: Some("gvisor".to_owned()),
			wakes_sleeping: true,
			postgres: Some(pooled_server),
			notifications: None,
			..ClusterFacts::default()
		};
		let plan = plan(production(&cloud), None, &AppFacts::default(), &cluster).unwrap();
		let spec = built_on(&plan, &["app"], &cluster, &BTreeMap::new());
		assert_eq!(
			spec.processes[0]
				.env
				.get(DB_MAX_CONNECTIONS)
				.map(String::as_str),
			Some("8")
		);

		assert_eq!(
			spec.policy.database,
			Some(DatabaseAccess {
				namespace: "leptoskit-postgres".to_owned(),
				port: 5432,
				pooler_port: Some(6432),
			})
		);

		// Explicit user override in variables is respected.
		let mut vars = BTreeMap::new();
		vars.insert(DB_MAX_CONNECTIONS.to_owned(), "12".to_owned());
		let overridden = built_on(&plan, &["app"], &cluster, &vars);
		assert_eq!(
			overridden.processes[0]
				.env
				.get(DB_MAX_CONNECTIONS)
				.map(String::as_str),
			Some("12")
		);
	}

	#[test]
	fn a_plan_keeps_the_extensions_the_app_needs() {
		let facts = AppFacts {
			extensions: BTreeSet::from([DatabaseExtension::Postgis]),
			..AppFacts::default()
		};
		let mut server = server();
		server.dedicated_supported = true;
		let cluster = ClusterFacts {
			postgres: Some(server),
			..WAKES
		};

		for (size, warned) in [("shared", false), ("s", true)] {
			let cloud = resolve(&format!(
				"[app]\nname = \"notes\"\n[db]\ndialect = \"postgres\"\n[cloud]\nproject = \
				 \"notes\"\n[cloud.database]\nsize = \"{size}\"\n"
			));
			let plan = plan(production(&cloud), None, &facts, &cluster).unwrap();
			assert_eq!(plan.postgres.unwrap().extensions, facts.extensions);
			assert_eq!(
				plan.fine_print
					.iter()
					.any(|line| line.contains("`postgis`")),
				warned,
				"{size}: {:?}",
				plan.fine_print
			);
		}
	}

	#[test]
	fn a_dedicated_instance_is_refused_unless_cluster_supports_dedicated() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[db]\ndialect = \"postgres\"\n[cloud]\nproject = \
			 \"notes\"\n[cloud.database]\nsize = \"m\"\n",
		);
		let with_server = ClusterFacts {
			postgres: Some(server()),
			..WAKES
		};
		assert_eq!(
			plan(production(&cloud), None, &AppFacts::default(), &with_server),
			Err(PlanError::DedicatedDatabase {
				size: DatabaseSize::M
			})
		);

		// When the cluster advertises dedicated_supported, S/M/L plan and
		// produce a validated ReleaseSpec with DedicatedDatabase and no
		// shared DB door.
		for (size_str, expected_size, cpu, mem, gib, instances, max_conn, app_pool) in [
			(
				"s",
				DedicatedDatabaseSize::S,
				1_000,
				1_024,
				20,
				1,
				200,
				"20",
			),
			(
				"m",
				DedicatedDatabaseSize::M,
				2_000,
				4_096,
				50,
				2,
				400,
				"40",
			),
			(
				"l",
				DedicatedDatabaseSize::L,
				4_000,
				8_192,
				200,
				3,
				800,
				"80",
			),
		] {
			let toml = format!(
				"[app]\nname = \"notes\"\n[db]\ndialect = \"postgres\"\n[cloud]\nproject = \
				 \"notes\"\n[cloud.database]\nsize = \"{size_str}\"\n"
			);
			let cloud = resolve(&toml);
			let mut dedicated_server = server();
			dedicated_server.dedicated_supported = true;
			dedicated_server.dedicated_storage_class = Some("hcloud-volumes".to_owned());
			let cluster = ClusterFacts {
				runtime_class: Some("gvisor".to_owned()),
				wakes_sleeping: true,
				postgres: Some(dedicated_server),
				notifications: None,
				..ClusterFacts::default()
			};
			let plan = plan(production(&cloud), None, &AppFacts::default(), &cluster).unwrap();
			assert!(
				plan.fine_print
					.iter()
					.any(|line| line.contains("dedicated") && line.contains("CloudNativePG")),
				"{:?}",
				plan.fine_print
			);
			let spec = built_on(&plan, &["app"], &cluster, &BTreeMap::new());
			assert_eq!(spec.policy.database, None);
			assert_eq!(
				spec.processes[0]
					.env
					.get(DB_MAX_CONNECTIONS)
					.map(String::as_str),
				Some(app_pool)
			);
			let db = spec.database.as_ref().expect("dedicated database");
			assert_eq!(db.size, expected_size);
			assert_eq!(db.cpu_millis, cpu);
			assert_eq!(db.memory_mib, mem);
			assert_eq!(db.storage_gib, gib);
			assert_eq!(db.instances, instances);
			assert_eq!(db.max_connections, max_conn);
			assert_eq!(db.storage_class.as_deref(), Some("hcloud-volumes"));
			assert_eq!(db.secret_key, DEDICATED_DATABASE_PASSWORD_SECRET);
			assert!(db.name.starts_with("env_"));
		}
	}

	#[test]
	fn a_service_with_its_own_postgres_is_refused() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[db]\ndialect = \"postgres\"\n[services.search]\npackage = \
			 \"search\"\ndatabase = true\n[cloud]\nproject = \"notes\"\n",
		);
		let with_server = ClusterFacts {
			postgres: Some(server()),
			..WAKES
		};
		assert_eq!(
			plan(production(&cloud), None, &AppFacts::default(), &with_server),
			Err(PlanError::ServiceDatabase {
				name: "search".to_owned()
			})
		);
	}

	/// An app that declares hosted notifications, as the CLI reports it.
	fn hosted(name: &str, public: bool) -> DeployConfig {
		let mut facts = AppFacts {
			database: Some(DatabaseDialect::Sqlite),
			..AppFacts::default()
		};
		facts.services.insert(
			name.to_owned(),
			ServiceFacts {
				public,
				database: true,
				forward_identity: true,
				hosted: Some(HostedService::Notifications),
				..ServiceFacts::default()
			},
		);
		reported(
			"[app]\nname = \"notes\"\n[db]\ndialect = \"sqlite\"\n[cloud]\nproject = \"notes\"\n",
			facts,
		)
		.1
	}

	#[test]
	fn hosted_notifications_are_a_platform_service_and_no_process() {
		let config = hosted("notifications", true);
		let resolved = super::resolve(&config, "production").expect("resolved");
		// Nothing to size: `[cloud]` sees a service that runs elsewhere.
		assert!(resolved.services.is_empty());
		let cluster = ClusterFacts {
			postgres: Some(server()),
			notifications: Some(hub()),
			..WAKES
		};
		// Its database is its own, on Postgres, even beside a SQLite app.
		let plan = plan(&resolved, None, &config.app, &cluster).expect("planned");
		assert_eq!(
			plan.notifications,
			Some(PlannedNotifications {
				public: true,
				forward_identity: true,
			})
		);
		assert_eq!(plan.processes.len(), 1);
		assert!(
			plan.fine_print
				.iter()
				.any(|line| line.contains("shared notifications service"))
		);

		let domains = ["notes.example.com".to_owned()];
		let spec = spec(
			&plan,
			&output(&["app"]),
			&SpecTarget {
				environment: environment(),
				deployment: 1,
				hostname: "notes-acme.leptoskit.app",
				cluster: &cluster,
				variables: &BTreeMap::new(),
				secrets: &[],
				domains: &domains,
				notifications: Some(TENANT),
				database_shard: None,
				environment_kind: crate::projects::EnvironmentKind::Production,
				platform: None,
			},
		)
		.expect("a spec");
		assert_eq!(
			spec.platform,
			[PlatformService {
				name: "notifications".to_owned(),
				namespace: "leptoskit-notifications".to_owned(),
				host: "hub.leptoskit-notifications.svc.cluster.local".to_owned(),
				port: 8080,
			}]
		);
		let routed: Vec<(&str, &str, &str)> = spec
			.routes
			.iter()
			.map(|route| {
				(
					route.hostname.as_str(),
					route.process.as_str(),
					route.path_prefix.as_str(),
				)
			})
			.collect();
		assert_eq!(
			routed,
			[
				("notes-acme.leptoskit.app", "app", "/"),
				("notes.example.com", "app", "/"),
				(
					"notes-acme.leptoskit.app",
					"notifications",
					"/_leptoskit/services/notifications/"
				),
				(
					"notes.example.com",
					"notifications",
					"/_leptoskit/services/notifications/"
				),
			]
		);
		let app = &spec.processes[0];
		assert_eq!(
			app.env
				.get(crate::notifications::URL_ENV)
				.map(String::as_str),
			Some(
				"http://hub.leptoskit-notifications.svc.cluster.local:8080/t/\
				 0123456789abcdef0123456789abcdef"
			)
		);
		assert_eq!(
			app.env
				.get(crate::notifications::IDENTITY_ENV)
				.map(String::as_str),
			Some("forward")
		);

		// The token is a secret, leased with the release.
		assert_eq!(
			app.secret_env
				.get(crate::notifications::TOKEN_ENV)
				.map(String::as_str),
			Some(crate::notifications::TOKEN_ENV)
		);
		assert!(!app.env.contains_key(crate::notifications::TOKEN_ENV));
	}

	#[test]
	fn private_hosted_notifications_have_no_route() {
		let config = hosted("notifications", false);
		let resolved = super::resolve(&config, "production").expect("resolved");
		let cluster = ClusterFacts {
			postgres: Some(server()),
			notifications: Some(hub()),
			..WAKES
		};
		let plan = plan(&resolved, None, &config.app, &cluster).expect("planned");
		let spec = built(&plan, &["app"]);
		assert_eq!(spec.platform.len(), 1);
		assert!(
			spec.routes.iter().all(|route| route.process == "app"),
			"{:?}",
			spec.routes
		);
	}

	#[test]
	fn hosted_notifications_need_a_hub_a_server_and_their_own_name() {
		let config = hosted("notifications", true);
		let resolved = super::resolve(&config, "production").expect("resolved");

		for cluster in [
			WAKES,
			ClusterFacts {
				postgres: Some(server()),
				..WAKES
			},
			ClusterFacts {
				notifications: Some(hub()),
				..WAKES
			},
		] {
			assert_eq!(
				plan(&resolved, None, &config.app, &cluster),
				Err(PlanError::NotificationsUnavailable)
			);
		}

		let renamed = hosted("inbox", true);
		let resolved = super::resolve(&renamed, "production").expect("resolved");
		let cluster = ClusterFacts {
			postgres: Some(server()),
			notifications: Some(hub()),
			..WAKES
		};
		assert_eq!(
			plan(&resolved, None, &renamed.app, &cluster),
			Err(PlanError::HostedServiceName {
				name: "inbox".to_owned(),
				krate: "leptoskit_notifications",
				expected: "notifications",
			})
		);

		// A spec without the tenant is refused, not built without it.
		let plan = plan(
			&super::resolve(&config, "production").expect("resolved"),
			None,
			&config.app,
			&cluster,
		)
		.expect("planned");
		assert_eq!(
			spec(
				&plan,
				&output(&["app"]),
				&SpecTarget {
					environment: environment(),
					deployment: 1,
					hostname: "notes-acme.leptoskit.app",
					cluster: &cluster,
					variables: &BTreeMap::new(),
					secrets: &[],
					domains: &[],
					notifications: None,
					database_shard: None,
					environment_kind: crate::projects::EnvironmentKind::Production,
					platform: None,
				},
			),
			Err(SpecBuildError::NoNotifications)
		);
	}

	/// An app whose `[services.<name>]` the cluster's collector serves.
	fn collected(name: &str) -> AppFacts {
		let service = ServiceFacts {
			public: true,
			database: true,
			forward_identity: true,
			hosted: Some(HostedService::Analytics),
			..ServiceFacts::default()
		};
		AppFacts {
			services: BTreeMap::from([(name.to_owned(), service)]),
			..AppFacts::default()
		}
	}

	#[test]
	fn managed_analytics_need_a_collector_a_server_and_their_own_name() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[cloud]\nproject = \
			 \"notes\"\n[cloud.environments.production]\nmin = 1\n",
		);
		let collector = crate::operator::ClusterAnalytics {
			namespace: "leptoskit-analytics".to_owned(),
			host: "collector.leptoskit-analytics.svc.cluster.local".to_owned(),
			port: 8080,
		};

		for cluster in [
			WAKES,
			ClusterFacts {
				postgres: Some(server()),
				..WAKES
			},
			ClusterFacts {
				analytics: Some(collector.clone()),
				..WAKES
			},
		] {
			assert_eq!(
				plan(production(&cloud), None, &collected("analytics"), &cluster),
				Err(PlanError::AnalyticsUnavailable)
			);
		}

		let cluster = ClusterFacts {
			postgres: Some(server()),
			analytics: Some(collector),
			..WAKES
		};
		assert_eq!(
			plan(production(&cloud), None, &collected("events"), &cluster),
			Err(PlanError::HostedServiceName {
				name: "events".to_owned(),
				krate: "leptoskit_analytics",
				expected: "analytics",
			})
		);

		// It is a tenant of the collector, and runs nothing for it.
		let planned =
			plan(production(&cloud), None, &collected("analytics"), &cluster).expect("planned");
		assert_eq!(
			planned.analytics,
			Some(PlannedAnalytics {
				public: true,
				forward_identity: true,
			})
		);
		assert_eq!(planned.processes.len(), 1);
		assert_eq!(planned.notifications, None);
	}

	/// An app that names the crate runs it as a process of its own until its
	/// command line says the cluster serves it.
	#[test]
	fn the_analytics_crate_alone_is_not_hosted() {
		assert_eq!(HostedService::for_crate(crate::analytics::CRATE), None);
	}

	#[test]
	fn a_plan_stored_before_databases_still_reads() {
		let stored = r#"{"processes":[{"name":"app","kind":"app","size":"s","min":1,"max":1,"sleep":false,"routed":true,"sqlite":false}],"sqlite":false,"database":false,"fine_print":[]}"#;
		let plan: Plan = serde_json::from_str(stored).expect("an older plan");
		assert_eq!(plan.postgres, None);
		assert_eq!(plan.analytics, None);
		assert!(!plan.processes[0].postgres);
	}

	#[test]
	fn every_size_fits_its_quota() {
		for size in [Size::Xs, Size::S, Size::M, Size::L, Size::Xl] {
			let cloud = resolve(&format!(
				"[app]\nname = \"notes\"\n[cloud]\nproject = \
				 \"notes\"\n[cloud.environments.production]\nsize = \"{}\"\nmin = 2\nmax = 20\n",
				size.name()
			));
			let plan = plan(production(&cloud), None, &AppFacts::default(), &WAKES).unwrap();
			let spec = built(&plan, &["app"]);
			let app = &spec.processes[0];
			assert_eq!(app.resources.cpu_limit_millis, size.cpu_limit_millicores());
			assert_eq!(
				spec.policy.quota.memory_mib,
				21 * size.memory_mib(),
				"{size:?}: twenty replicas and a surge"
			);
		}
	}

	#[test]
	fn sleeping_needs_a_cluster_that_wakes_and_a_route() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[services.worker]\npackage = \"worker\"\n[cloud]\nproject = \
			 \"notes\"\n[cloud.environments.production]\nsleep = \"when-idle\"\n",
		);
		let plan = plan(production(&cloud), None, &AppFacts::default(), &WAKES).unwrap();
		let app = &plan.processes[0];
		assert!(app.sleep && app.min == 0);
		// The service isn't public, so nothing could wake it.
		let worker = &plan.processes[1];
		assert!(!worker.sleep && worker.min == 1);

		let asleep = ClusterFacts::default();
		let plan = super::plan(production(&cloud), None, &AppFacts::default(), &asleep).unwrap();
		assert!(!plan.processes[0].sleep);
		assert_eq!(plan.processes[0].min, 1);
		built(&plan, &["app", "worker"]);
	}

	#[test]
	fn isolated_public_services_wait_for_cookie_stripping() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[services.widget]\npackage = \"widget\"\npublic = \
			 true\n[cloud]\nproject = \"notes\"\n",
		);
		let mut facts = AppFacts::default();
		facts.services.insert(
			"widget".to_owned(),
			ServiceFacts {
				public: true,
				isolated: true,
				..ServiceFacts::default()
			},
		);
		assert_eq!(
			plan(production(&cloud), None, &facts, &WAKES),
			Err(PlanError::IsolatedPublicService {
				name: "widget".to_owned()
			})
		);
	}

	#[test]
	fn a_build_must_say_how_every_process_starts() {
		let cloud = resolve(
			"[app]\nname = \"notes\"\n[services.search]\npackage = \"search\"\n[cloud]\nproject = \
			 \"notes\"\n",
		);
		let plan = plan(production(&cloud), None, &AppFacts::default(), &WAKES).unwrap();
		let error = spec(
			&plan,
			&output(&["app"]),
			&SpecTarget {
				environment: environment(),
				deployment: 1,
				hostname: "notes-acme.leptoskit.app",
				cluster: &WAKES,
				variables: &BTreeMap::new(),
				secrets: &[],
				domains: &[],
				notifications: None,
				database_shard: None,
				environment_kind: crate::projects::EnvironmentKind::Production,
				platform: None,
			},
		)
		.unwrap_err();
		assert_eq!(
			error,
			SpecBuildError::MissingProcess {
				name: "search".to_owned()
			}
		);
	}

	#[test]
	fn hostnames_fit_dns_and_collapse_production() {
		assert_eq!(
			hostname_label("acme", "notes", "production", true),
			"notes-acme"
		);
		assert_eq!(
			hostname_label("acme", "notes", "staging", false),
			"staging-notes-acme"
		);
		// The address of a shared review is the relay's.
		assert_eq!(
			hostname_label("after", "abcdefghijklmnopqrst", "r", false),
			"app-r-abcdefghijklmnopqrst-after"
		);

		let organization = "o".repeat(40);
		let project = "p".repeat(40);
		let long = hostname_label(&organization, &project, "staging", false);
		assert_eq!(long.len(), MAX_LABEL_LEN);
		assert!(is_dns_label(&long), "{long}");
		// Deterministic, and different for different environments.
		assert_eq!(
			long,
			hostname_label(&organization, &project, "staging", false)
		);
		assert_ne!(
			long,
			hostname_label(&organization, &project, "preview", false)
		);
		// A cut that lands on a hyphen doesn't leave two.
		let hyphens = hostname_label(
			"ab-cd-ef-gh-ij-kl-mn-op-qr-st",
			"x-y-z-a-b-c-d-e-f-g-h-i-j-k-l",
			"preview-env",
			false,
		);

		assert!(
			is_dns_label(&hyphens) && !hyphens.contains("--"),
			"{hyphens}"
		);

		let id = Uuid::now_v7();
		let fallback = fallback_label(&organization, &project, id);
		assert!(fallback.len() <= MAX_LABEL_LEN);
		assert!(is_dns_label(&fallback), "{fallback}");
		assert_ne!(
			fallback,
			fallback_label(&organization, &project, Uuid::now_v7())
		);
		assert_eq!(fallback, fallback_label(&organization, &project, id));
	}

	/// `toml` as `leptoskit.toml`, and the facts the CLI would report of it.
	fn reported(toml: &str, facts: AppFacts) -> (ResolvedCloud, DeployConfig) {
		let app: LeptoskitConfig = toml::from_str(toml).expect("leptoskit.toml");
		let config = DeployConfig {
			cloud: app.cloud.clone().unwrap_or_default(),
			app: facts,
		};
		(resolve(toml), config)
	}

	#[test]
	fn a_table_bigger_than_any_real_one_is_refused_before_it_is_resolved() {
		let refused = |config: &DeployConfig| {
			let all = resolve_all(config).expect_err("too big").to_string();
			let one = super::resolve(config, "production")
				.expect_err("too big")
				.to_string();
			assert_eq!(all, one);
			all
		};
		let fits = |config: &DeployConfig| {
			resolve_all(config).expect("resolves");
		};

		let mut config = DeployConfig::default();

		for number in 0..MAX_SERVICES {
			config
				.app
				.services
				.insert(format!("service-{number}"), ServiceFacts::default());
		}

		for number in 0..MAX_ENVIRONMENTS {
			config.cloud.environments.insert(
				format!("preview-{number}"),
				leptoskit_config::cloud::CloudEnvironment::default(),
			);
		}

		fits(&config);
		let mut more = config.clone();
		more.app
			.services
			.insert("one-more".to_owned(), ServiceFacts::default());
		assert_eq!(
			refused(&more),
			"invalid_config: `[services]` has 51 entries, and 50 is the most"
		);
		let mut more = config.clone();
		more.cloud.environments.insert(
			"one-more".to_owned(),
			leptoskit_config::cloud::CloudEnvironment::default(),
		);
		assert!(
			refused(&more).contains("`[cloud.environments]` has 51 entries"),
			"{}",
			refused(&more)
		);
		let mut long = config.clone();

		long.cloud.environments.insert(
			"e".repeat(MAX_NAME_LEN + 1),
			leptoskit_config::cloud::CloudEnvironment::default(),
		);
		long.cloud.environments.remove("preview-0");
		assert!(
			refused(&long).contains("a name longer than 100 characters"),
			"{}",
			refused(&long)
		);
		let mut domains = DeployConfig::default();
		domains
			.cloud
			.environments
			.entry("production".to_owned())
			.or_default()
			.domains = (0..=MAX_DOMAINS)
			.map(|number| format!("site-{number}.example.com"))
			.collect();
		assert!(
			refused(&domains).contains("an environment's `domains` has 51 entries"),
			"{}",
			refused(&domains)
		);
	}

	#[test]
	fn the_facts_rebuild_what_resolution_reads() {
		let mut facts = AppFacts {
			database: Some(DatabaseDialect::Sqlite),
			live: true,
			..AppFacts::default()
		};
		facts.services.insert(
			"search".to_owned(),
			ServiceFacts {
				public: true,
				database: true,
				..ServiceFacts::default()
			},
		);
		facts.services.insert(
			"mail".to_owned(),
			ServiceFacts {
				remote: true,
				isolated: true,
				..ServiceFacts::default()
			},
		);
		let app = app_config(&facts);

		assert_eq!(
			app.db.as_ref().map(|db| db.dialect),
			Some(DbDialect::Sqlite)
		);
		assert!(app.rpc.live_path.is_some());
		let search = &app.services["search"];
		assert_eq!(
			(search.url.as_deref(), search.public, search.database),
			(None, Some(true), Some(true))
		);
		let mail = &app.services["mail"];
		assert_eq!(mail.url.as_deref(), Some(REMOTE_SERVICE));
		assert_eq!(mail.trust, Some(ServiceTrust::Isolated));

		let bare = app_config(&AppFacts::default());
		assert!(bare.db.is_none() && bare.rpc.live_path.is_none() && bare.services.is_empty());
	}

	#[test]
	fn resolving_from_the_facts_agrees_with_the_file() {
		let mut facts = AppFacts {
			database: Some(DatabaseDialect::Sqlite),
			..AppFacts::default()
		};
		facts.services.insert(
			"search".to_owned(),
			ServiceFacts {
				public: true,
				..ServiceFacts::default()
			},
		);
		let (cloud, config) = reported(
			"[app]\nname = \"notes\"\n[db]\ndialect = \"sqlite\"\n[services.search]\npackage = \
			 \"search\"\npublic = true\n[cloud]\nproject = \
			 \"notes\"\n[cloud.environments.production]\nmin = 1\nsize = \"m\"\n",
			facts,
		);

		assert_eq!(
			super::resolve(&config, "production").as_ref(),
			Ok(production(&cloud))
		);
	}

	#[test]
	fn an_environment_the_table_does_not_list_gets_the_defaults() {
		let (cloud, config) = reported(
			"[app]\nname = \"notes\"\n[cloud]\nproject = \"notes\"\n",
			AppFacts::default(),
		);
		let staging = super::resolve(&config, "staging").expect("staging resolves");

		assert_eq!(&staging, production(&cloud));
		assert!(super::resolve(&config, "Not A Slug").is_err());
	}

	#[test]
	fn a_table_that_does_not_resolve_says_why() {
		let (_, config) = reported(
			"[app]\nname = \"notes\"\n[cloud]\nproject = \"notes\"\n",
			AppFacts::default(),
		);
		let mut config = config;
		config.app.database = Some(DatabaseDialect::Sqlite);
		config.cloud =
			toml::from_str("project = \"notes\"\n[database]\nbackups = \"continuous\"\n")
				.expect("[cloud]");
		let error = super::resolve(&config, "production")
			.unwrap_err()
			.to_string();

		assert!(
			error.starts_with("invalid_config: cloud.database.backups"),
			"{error}"
		);
	}

	fn companion_process_fact(name: &str, port: u16) -> ProcessFacts {
		ProcessFacts {
			name: name.to_owned(),
			image: None,
			command: Vec::new(),
			args: Vec::new(),
			port,
			ready_path: "/readyz".to_owned(),
			live_path: "/healthz".to_owned(),
		}
	}

	#[test]
	fn companion_service_shares_postgres_routes_and_env() {
		let mut facts = AppFacts {
			database: Some(DatabaseDialect::Postgres),
			port: Some(8080),
			app_dir: Some("services/cloud".to_owned()),
			dockerfile: Some("services/cloud/Dockerfile".to_owned()),
			toolchain: Some("1.96.0".to_owned()),
			..AppFacts::default()
		};
		facts.services.insert(
			"convert".to_owned(),
			ServiceFacts {
				public: true,
				share_database: true,
				port: Some(8081),
				routes: vec!["/v1/convert".to_owned()],
				env: BTreeMap::from([("CANVIST_ROLE".to_owned(), "convert".to_owned())]),
				pool: Some(2),
				..ServiceFacts::default()
			},
		);
		let (_, config) = reported(
			"[app]\nname = \"canvist_cloud\"\n[serve]\nport = 8080\n[db]\ndialect = \
			 \"postgres\"\n[services.convert]\npackage = \"canvist_cloud\"\nport = 8081\npublic = \
			 true\nroutes = [\"/v1/convert\"]\nshare_database = true\n[cloud]\nproject = \
			 \"canvist-cloud\"\n[cloud.environments.production]\nmin = 1\n[cloud.environments.production.services.convert]\nmin = 1\nmax = 3\n",
			facts,
		);
		let resolved = super::resolve(&config, "production").expect("resolves");
		let cluster = ClusterFacts {
			postgres: Some(server()),
			..WAKES
		};
		let plan = plan(&resolved, None, &config.app, &cluster).expect("plans");
		let convert_plan = plan.processes.iter().find(|p| p.name == "convert").unwrap();
		assert!(convert_plan.postgres);

		assert_eq!(convert_plan.routes, vec!["/v1/convert"]);
		assert_eq!(
			convert_plan.env.get("CANVIST_ROLE").map(String::as_str),
			Some("convert")
		);

		let build_output = BuildServerOutput {
			image: BuiltImage {
				repository: "registry.internal/org/proj".to_owned(),
				digest: digest('a'),
			},
			processes: vec![
				companion_process_fact("app", 8080),
				companion_process_fact("convert", 8081),
			],
			web_assets: None,
			migrations: Vec::new(),
			steps: Vec::new(),
			verification: None,
		};
		let domains = ["cloud.canvist.dev".to_owned()];
		let spec = spec(
			&plan,
			&build_output,
			&SpecTarget {
				environment: environment(),
				deployment: 1,
				hostname: "canvist-cloud-canvist.leptoskit.app",
				cluster: &cluster,
				variables: &BTreeMap::from([("CANVIST_LOG_FORMAT".to_owned(), "json".to_owned())]),
				secrets: &["CANVIST_TOKEN_SECRET".to_owned()],
				domains: &domains,
				notifications: None,
				database_shard: None,
				environment_kind: crate::projects::EnvironmentKind::Production,
				platform: None,
			},
		)
		.expect("spec");

		let app = spec.processes.iter().find(|p| p.name == "app").unwrap();
		assert_eq!(app.port, 8080);
		assert_eq!(app.env.get("PORT").map(String::as_str), Some("8080"));
		assert_eq!(
			app.env.get("LEPTOSKIT_PUBLIC_ORIGIN").map(String::as_str),
			Some("https://cloud.canvist.dev")
		);
		assert_eq!(
			app.env
				.get("LEPTOSKIT_SERVICE_CONVERT_URL")
				.map(String::as_str),
			Some("http://convert")
		);

		let convert = spec.processes.iter().find(|p| p.name == "convert").unwrap();
		assert_eq!(convert.port, 8081);
		for (key, expected) in [
			("PORT", "8081"),
			("CANVIST_ROLE", "convert"),
			("CANVIST_LOG_FORMAT", "json"),
			("LEPTOSKIT_SERVICE_NAME", "convert"),
			("LEPTOSKIT_SERVICE_ADDR", "0.0.0.0:8081"),
			("LEPTOSKIT_APP_URL", "http://app"),
			(DB_MAX_CONNECTIONS, "2"),
		] {
			assert_eq!(
				convert.env.get(key).map(String::as_str),
				Some(expected),
				"{key}"
			);
		}
		assert_eq!(
			convert.secret_env.get(DATABASE_URL).map(String::as_str),
			Some(DATABASE_URL)
		);

		let convert_routes: Vec<(&str, &str)> = spec
			.routes
			.iter()
			.filter(|route| route.process == "convert")
			.map(|route| (route.hostname.as_str(), route.path_prefix.as_str()))
			.collect();
		assert_eq!(
			convert_routes,
			[
				(
					"canvist-cloud-canvist.leptoskit.app",
					"/_leptoskit/services/convert/"
				),
				("cloud.canvist.dev", "/_leptoskit/services/convert/"),
				("canvist-cloud-canvist.leptoskit.app", "/v1/convert"),
				("cloud.canvist.dev", "/v1/convert"),
			]
		);
	}

	#[test]
	fn bounded_rejects_reserved_service_env_and_overlapping_routes() {
		let mut facts = AppFacts::default();
		facts.services.insert(
			"worker".to_owned(),
			ServiceFacts {
				env: BTreeMap::from([("PORT".to_owned(), "9000".to_owned())]),
				..ServiceFacts::default()
			},
		);
		let (_, config) = reported(
			"[app]\nname = \"notes\"\n[cloud]\nproject = \"notes\"\n",
			facts,
		);
		let error = super::resolve(&config, "production")
			.unwrap_err()
			.to_string();
		assert!(error.contains("PORT"), "{error}");

		let mut overlap = AppFacts::default();
		overlap.services.insert(
			"a".to_owned(),
			ServiceFacts {
				public: true,
				routes: vec!["/v1/convert".to_owned()],
				..ServiceFacts::default()
			},
		);
		overlap.services.insert(
			"b".to_owned(),
			ServiceFacts {
				public: true,
				routes: vec!["/v1/convert/html".to_owned()],
				..ServiceFacts::default()
			},
		);
		let (_, config) = reported(
			"[app]\nname = \"notes\"\n[cloud]\nproject = \"notes\"\n",
			overlap,
		);
		let error = super::resolve(&config, "production")
			.unwrap_err()
			.to_string();
		assert!(error.contains("overlaps"), "{error}");
	}
}
