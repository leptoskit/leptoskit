//! `leptoskit-cloud-worker`'s commands.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use leptoskit_cloud::workers::WorkerRole;
use leptoskit_cloud_runtime::DatabaseAccess;
use tokio::sync::watch;

use crate::client::Control;
use crate::client::Key;
use crate::cluster::Bounds;
use crate::cluster::ClusterRole;
use crate::cluster::Kubernetes;
use crate::command::CommandBuilder;
use crate::postgres::Postgres;
use crate::publish::CommandPublisher;
use crate::run::Settings;
use crate::run::Worker;
use crate::state::Identity;
use crate::state::State;

/// Pairs with a control plane, claims its jobs, and builds deployments.
#[derive(Debug, clap::Parser)]
#[command(name = "leptoskit-cloud-worker", version, about)]
pub enum Command {
	/// Pairs this machine with a control plane, once, with a code an
	/// operator issued, and keeps the key it is given in the state
	/// directory.
	Pair(Pair),
	/// Claims jobs and runs them, until it is told to stop. It finishes
	/// the job in hand first; a second signal stops it at once.
	Run(Box<Run>),
	/// Forgets a job that was started and never reported, after an
	/// operator has reconciled it.
	Forget(Forget),
	/// Built-in OCI image builder used as the default `--build-command` when
	/// no custom build program is specified.
	BuildApp(Box<crate::builder::BuildAppArgs>),
	/// Runs each build's `BuildKit` daemon, in a container apart from the
	/// build worker that holds none of its credentials.
	ServeBuilds(crate::daemon::ServeBuilds),
}

#[derive(Debug, clap::Args)]
pub struct Pair {
	/// The control plane's address, such as `https://cloud.example.com`.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_URL")]
	pub url: String,
	/// The path the control plane serves its operations under.
	#[arg(long, default_value = "/rpc")]
	pub rpc: String,
	/// The pairing code, `lkp_…`. It works once, for ten minutes. Give it
	/// in the environment: an argument is seen by anyone who lists the
	/// machine's processes.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_PAIRING_CODE",
		hide_env_values = true
	)]
	pub code: String,
	/// What operators call this worker, such as `builder-eu-1`.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_NAME")]
	pub name: String,
	/// What this worker can do, such as `linux` and `x86_64`: a job runs
	/// only on a worker with every capability it needs.
	#[arg(long = "capability")]
	pub capabilities: Vec<String>,
	/// Where the worker keeps its key and its job's state.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_STATE")]
	pub state: PathBuf,
	/// The role the code must be for, when a program pairs itself: a key
	/// for any other role is never kept.
	#[arg(skip)]
	pub role: Option<WorkerRole>,
}

#[derive(Debug, clap::Args)]
pub struct Run {
	/// Where the worker keeps its key and its job's state.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_STATE")]
	pub state: PathBuf,
	/// Where each build's directory is made, and deleted afterwards.
	/// Defaults to `workspace` in the state directory.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_WORKSPACE")]
	pub workspace: Option<PathBuf>,
	/// The program that builds: run once for each build, in the unpacked
	/// source. When omitted, defaults to this binary's built-in `build-app`
	/// OCI builder subcommand.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_BUILD_COMMAND")]
	pub build_command: Option<PathBuf>,
	/// An argument for the build command. Repeat it for more.
	#[arg(long = "build-arg", allow_hyphen_values = true)]
	pub build_arguments: Vec<String>,
	/// The name of a variable of the worker's own to give the build
	/// command, which otherwise gets `PATH` and nothing else of them.
	#[arg(long = "build-env")]
	pub build_environment: Vec<String>,
	/// Persistent cache directory shared across builds (`CARGO_HOME`,
	/// `SCCACHE_DIR`, and `BuildKit` local cache). Each project's own is
	/// kept between its jobs; what may happen to the others is set by the
	/// three `--build-cache-…` options after this.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_BUILD_CACHE_DIR")]
	pub build_cache_dir: Option<PathBuf>,
	/// The most of the build cache one project may keep, in MiB. An export
	/// larger than it is removed once its build has succeeded: the build's
	/// result doesn't change, and its next build is only slower. Without it
	/// one build with a large layer fills the volume every organisation's
	/// builds share.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_BUILD_CACHE_MAX_MIB",
		default_value_t = crate::builder::DEFAULT_CACHE_MAX_MIB
	)]
	pub build_cache_max_mib: u64,
	/// How long another project's cache may go unused before a build removes
	/// it, in days. Without it every project a worker ever built keeps its
	/// cache for good.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_BUILD_CACHE_IDLE_DAYS",
		default_value_t = crate::command::DEFAULT_CACHE_IDLE_DAYS
	)]
	pub build_cache_idle_days: u64,
	/// The most of the cache directory's volume that may be taken when a
	/// build starts, in percent: the least recently used caches of other
	/// projects are removed until less is, so that one organisation's caches
	/// never decide whether another's build has room.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_BUILD_CACHE_MAX_USED_PERCENT",
		default_value_t = crate::command::DEFAULT_CACHE_MAX_USED_PERCENT
	)]
	pub build_cache_max_used_percent: u64,
	/// Sandbox wrapper command prefix (repeatable, e.g.
	/// `--build-sandbox bwrap --build-sandbox --unshare-pid`). Required for
	/// build workers unless `--allow-unsandboxed-builds`,
	/// `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`, or a hardened built-in
	/// sandbox profile (`LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE`) is set.
	#[arg(long = "build-sandbox", allow_hyphen_values = true)]
	pub build_sandbox: Vec<String>,
	/// Explicitly allow a build worker to execute builds without a sandbox
	/// wrapper or hardened builder profile. Intended only for trusted local
	/// development.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_ALLOW_UNSANDBOXED_BUILDS",
		default_value_t = false
	)]
	pub allow_unsandboxed_builds: bool,
	/// How long one build may run, in minutes.
	#[arg(long, default_value_t = 60)]
	pub build_timeout_minutes: u64,
	/// The program that publishes to app and extension stores: run once for
	/// each publish, in the unpacked source, with the job's store
	/// credentials. The worker doesn't isolate it; see the readme. Without
	/// it, a build worker takes no publish jobs: pair one with
	/// `--capability publish` to be offered them.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_PUBLISH_COMMAND")]
	pub publish_command: Option<PathBuf>,
	/// An argument for the publish command. Repeat it for more.
	#[arg(long = "publish-arg")]
	pub publish_arguments: Vec<String>,
	/// The name of a variable of the worker's own to give the publish
	/// command, which otherwise gets `PATH`, the job's credentials, and
	/// nothing else of them.
	#[arg(long = "publish-env")]
	pub publish_environment: Vec<String>,
	/// How long one publish may run, in minutes.
	#[arg(long, default_value_t = 120)]
	pub publish_timeout_minutes: u64,
	/// For a cluster's worker: the kubeconfig file to reach the cluster
	/// with, while developing. Without it the worker uses the service
	/// account of the pod it runs in.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_KUBECONFIG")]
	pub kubeconfig: Option<PathBuf>,
	/// For a cluster's worker: path to a JSON file containing a serialized
	/// `leptoskit_cloud_runtime::ClusterProfile` (for example mounted from
	/// the platform's `cluster-profile` `ConfigMap`). Defaults to
	/// `ClusterProfile::platform_defaults()` when omitted.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_PROFILE_JSON")]
	pub profile_json: Option<PathBuf>,
	/// Overrides `ClusterProfile.image_pull_secret` (for external registries).
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_IMAGE_PULL_SECRET")]
	pub image_pull_secret: Option<String>,
	/// Overrides `ClusterProfile.cluster_issuer` (e.g. `apps-http01`).
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_CLUSTER_ISSUER")]
	pub cluster_issuer: Option<String>,
	/// Overrides `ClusterProfile.edge_terminated_custom_domains` (true under
	/// Cloudflare for `SaaS` / Tunnel edge TLS).
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_EDGE_TERMINATED_CUSTOM_DOMAINS")]
	pub edge_terminated_custom_domains: Option<bool>,
	/// Additional egress CIDRs to block in tenant `NetworkPolicy` manifests.
	#[arg(long = "blocked-egress-cidr")]
	pub blocked_egress_cidrs: Vec<String>,
	/// Overrides `ClusterProfile.tmp_size_limit_mib` (bounded `/tmp`
	/// `emptyDir`).
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_TMP_SIZE_LIMIT_MIB")]
	pub tmp_size_limit_mib: Option<u32>,
	/// For a cluster's worker: the shared Postgres server's administrator,
	/// as `postgres://…`. Without it, a release that needs a managed
	/// database fails. Give it in the environment: an argument is seen by
	/// anyone who lists the machine's processes.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_POSTGRES_URL",
		hide_env_values = true
	)]
	pub postgres_url: Option<Hidden>,
	/// For a cluster's worker: a PEM file of certificates to trust for the
	/// Postgres server's, besides the webpki roots, when a private
	/// authority signed it.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_POSTGRES_CA")]
	pub postgres_ca: Option<PathBuf>,
	/// For a cluster's worker: an additional shared Postgres shard name (such
	/// as `shared-2`). Repeat once per shard. Its administrator URI is read
	/// from `LEPTOSKIT_CLOUD_WORKER_POSTGRES_URL_<SHARD>` (with `-`
	/// replaced by `_`), keeping credentials out of process arguments.
	#[arg(long = "postgres-shard")]
	pub postgres_shards: Vec<String>,
	/// For a cluster's worker: optional PEM CA bundle for a named Postgres
	/// shard in `<SHARD>=<PATH>` format (defaults to `--postgres-ca` when
	/// omitted).
	#[arg(long = "postgres-shard-ca")]
	pub postgres_shard_cas: Vec<String>,
	/// For a cluster's worker: the namespace the Postgres server runs in,
	/// the only one a release's processes may reach a database in. Needed
	/// with `--postgres-url`.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_POSTGRES_NAMESPACE")]
	pub postgres_namespace: Option<String>,
	/// For a cluster's worker: the Postgres server's port.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_POSTGRES_PORT",
		default_value_t = 5432
	)]
	pub postgres_port: u16,
	/// For a cluster's worker: optional `PgBouncer` pooler port in the Postgres
	/// namespace when it differs from `--postgres-port`.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_POSTGRES_POOLER_PORT")]
	pub postgres_pooler_port: Option<u16>,
	/// Per-environment role `CONNECTION LIMIT` on the shared Postgres server.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_POSTGRES_CONNECTION_LIMIT",
		default_value_t = crate::postgres::CONNECTION_LIMIT
	)]
	pub postgres_connection_limit: u32,
	/// Default per-database disk storage quota in MiB enforced on shared
	/// Postgres databases (`0` disables quota enforcement).
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_POSTGRES_STORAGE_LIMIT_MIB",
		default_value_t = crate::postgres::DEFAULT_STORAGE_LIMIT_MIB
	)]
	pub postgres_storage_limit_mib: u64,
	/// Warn instead of failing when the Postgres admin role does not own
	/// system databases (`postgres`, `template1`) on managed Postgres.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_POSTGRES_ALLOW_UNOWNED_SYSTEM_DBS",
		default_value_t = false
	)]
	pub postgres_allow_unowned_system_dbs: bool,
	/// For a cluster's worker: the namespace the cluster's notifications
	/// hub runs in. With `--notifications-host` and `--notifications-port`,
	/// a release may be bridged to that hub and to no other platform
	/// service; without them, a release that names one is refused.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_NOTIFICATIONS_NAMESPACE")]
	pub notifications_namespace: Option<String>,
	/// For a cluster's worker: the name the notifications hub's Service
	/// answers on, such as `hub.leptoskit-notifications.svc.cluster.local`,
	/// exactly as the cluster's `notifications` facts give it.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_NOTIFICATIONS_HOST")]
	pub notifications_host: Option<String>,
	/// For a cluster's worker: the port the notifications hub serves on.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_NOTIFICATIONS_PORT")]
	pub notifications_port: Option<u16>,
	/// For a cluster's worker: the `RuntimeClass` every release must run
	/// under, such as a sandboxed one. Without it a release may keep the
	/// cluster's default.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_RUNTIME_CLASS")]
	pub runtime_class: Option<String>,
	/// For a cluster's worker: how long a release may take to become
	/// ready, in minutes, a day at most.
	#[arg(long, default_value_t = 10)]
	pub rollout_timeout_minutes: u64,
	/// Clears an unfinished cluster-job marker (`job.json` with no saved
	/// outcome) on startup with a warning instead of exiting with
	/// `Unreconciled`. Recommended in Kubernetes pods to avoid
	/// `CrashLoopBackOff` after pod preemption or restarts.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_RECONCILE_ON_START",
		default_value_t = false
	)]
	pub reconcile_on_start: bool,
	/// Seconds between periodic `report_status` scrapes on a cluster worker.
	/// Set to `0` to disable periodic status reporting. Running apps then get a
	/// renewed `--postgres-ca` only with their next deployment.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_STATUS_INTERVAL_SECONDS",
		default_value_t = 30
	)]
	pub status_interval_seconds: u64,
	/// Maximum jobs a cluster worker runs concurrently (`1..=256`; defaults to
	/// `16` for cluster workers). Build workers always run one job at a time
	/// for tenant isolation.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_CONCURRENCY")]
	pub concurrency: Option<u32>,
	/// For a cluster's worker: local directory where managed Postgres database
	/// backups and `.meta.json` ownership sidecars are stored. Defaults to
	/// `<state>/backups` when Postgres is configured and no S3 backup bucket is
	/// set.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_BACKUP_DIR")]
	pub backup_dir: Option<PathBuf>,
	/// For a cluster's worker: S3/R2 bucket where managed Postgres database
	/// backups and `.meta.json` sidecars are stored. Requires
	/// `--backup-s3-endpoint` and `--backup-s3-region`.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_BACKUP_S3_BUCKET")]
	pub backup_s3_bucket: Option<String>,
	/// For a cluster's worker: HTTPS S3/R2 endpoint URL for database backups.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_BACKUP_S3_ENDPOINT")]
	pub backup_s3_endpoint: Option<String>,
	/// For a cluster's worker: S3/R2 signing region for database backups.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_BACKUP_S3_REGION")]
	pub backup_s3_region: Option<String>,
	/// For a cluster's worker: optional object-key prefix under the S3 backup
	/// bucket.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_BACKUP_S3_PREFIX")]
	pub backup_s3_prefix: Option<String>,
	/// Optional path to the `pg_dump` executable used for Postgres backups.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_PG_DUMP_BIN")]
	pub pg_dump_bin: Option<PathBuf>,
	/// Optional path to the `pg_restore` executable used for Postgres restores.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_PG_RESTORE_BIN")]
	pub pg_restore_bin: Option<PathBuf>,
	/// Optional Prometheus or Traefik text-exposition metrics URL scraped for
	/// per-namespace network egress bytes (falls back to kubelet summary
	/// proxy).
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_EGRESS_METRICS_URL")]
	pub egress_metrics_url: Option<String>,
}

/// A value that is never printed, such as an address with a password in
/// it.
#[derive(Clone)]
pub struct Hidden(String);

impl Hidden {
	/// The value itself.
	#[must_use]
	pub fn expose(&self) -> &str {
		&self.0
	}
}

impl std::fmt::Debug for Hidden {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str("[hidden]")
	}
}

impl std::str::FromStr for Hidden {
	type Err = std::convert::Infallible;

	fn from_str(value: &str) -> Result<Self, Self::Err> {
		Ok(Self(value.to_owned()))
	}
}

/// The longest a rollout may be given, in minutes: a day.
const MOST_ROLLOUT_MINUTES: u64 = 24 * 60;

#[derive(Debug, clap::Args)]
pub struct Forget {
	/// Where the worker keeps its key and its job's state.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_STATE")]
	pub state: PathBuf,
}

/// Why a command failed, as it is printed.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
	#[error(transparent)]
	State(#[from] crate::state::StateError),
	#[error(transparent)]
	Origin(#[from] crate::client::OriginError),
	#[error("pairing failed: {0}")]
	Pair(crate::client::CallError),
	#[error(transparent)]
	Run(#[from] crate::run::RunError),
	#[error("{0}")]
	Usage(String),
}

/// Where Kubernetes reads a container's last words, which it keeps with the
/// pod.
pub const TERMINATION_LOG: &str = "/dev/termination-log";

/// Leaves why the worker ended where the platform reads it: a worker that
/// ends whenever it is started is otherwise only seen to restart. Kubernetes
/// makes the file, so elsewhere there is none and nothing is written.
pub fn leave_last_words(file: &std::path::Path, error: &CommandError) {
	use std::io::Write as _;

	if let Ok(mut file) = std::fs::OpenOptions::new()
		.write(true)
		.truncate(true)
		.open(file)
	{
		// What wrote nothing is still told by the worker's log.
		let _ = file.write_all(error.to_string().as_bytes());
	}
}

/// The cluster's notifications hub, from `--notifications-namespace`,
/// `--notifications-host` and `--notifications-port`: all three, or none.
///
/// # Errors
///
/// [`CommandError::Usage`] when only some are given, the namespace isn't a
/// namespace's name or the host a host name, or the port is zero.
pub fn notifications_hub(
	namespace: Option<String>,
	host: Option<String>,
	port: Option<u16>,
) -> Result<Option<leptoskit_cloud_runtime::PlatformService>, CommandError> {
	match (namespace, host, port) {
		(None, None, None) => Ok(None),
		(Some(namespace), Some(host), Some(port))
			if port != 0
				&& leptoskit_cloud::release::is_dns_label(&namespace)
				&& host.len() <= 253
				&& host.split('.').all(leptoskit_cloud::release::is_dns_label) =>
		{
			Ok(Some(leptoskit_cloud_runtime::PlatformService {
				name: leptoskit_cloud::notifications::PLATFORM_SERVICE.to_owned(),
				namespace,
				host,
				port,
			}))
		}
		_ => Err(CommandError::Usage(
			"the notifications hub needs --notifications-namespace (a namespace's name), \
				 --notifications-host (a host name) and a non-zero --notifications-port together"
				.to_owned(),
		)),
	}
}

/// Loads `ClusterProfile` from `--profile-json` when provided (falling back to
/// `ClusterProfile::platform_defaults()`) and applies explicit CLI/env
/// overrides on top.
///
/// # Errors
///
/// [`CommandError::Usage`] if the JSON file cannot be read or parsed.
pub fn load_cluster_profile(
	arguments: &Run,
) -> Result<leptoskit_cloud_runtime::ClusterProfile, CommandError> {
	let mut profile = match &arguments.profile_json {
		Some(path) => {
			let bytes = std::fs::read(path)
				.map_err(|error| CommandError::Usage(format!("{}: {error}", path.display())))?;
			serde_json::from_slice(&bytes).map_err(|error| {
				CommandError::Usage(format!(
					"invalid ClusterProfile JSON in {}: {error}",
					path.display()
				))
			})?
		}
		None => leptoskit_cloud_runtime::ClusterProfile::platform_defaults(),
	};

	if let Some(secret) = &arguments.image_pull_secret {
		profile.image_pull_secret = if secret.is_empty() {
			None
		} else {
			Some(secret.clone())
		};
	}

	if let Some(issuer) = &arguments.cluster_issuer {
		profile.cluster_issuer = if issuer.is_empty() {
			None
		} else {
			Some(issuer.clone())
		};
	}

	if let Some(edge_terminated) = arguments.edge_terminated_custom_domains {
		profile.edge_terminated_custom_domains = edge_terminated;
	}

	for cidr in &arguments.blocked_egress_cidrs {
		if !profile.blocked_egress_cidrs.contains(cidr) {
			profile.blocked_egress_cidrs.push(cidr.clone());
		}
	}

	if let Some(limit) = arguments.tmp_size_limit_mib {
		profile.tmp_size_limit_mib = limit.max(1);
	}

	profile
		.validate()
		.map_err(|error| CommandError::Usage(error.to_string()))?;

	Ok(profile)
}

/// Environment variables automatically forwarded to the built-in `build-app`
/// subcommand when `--build-command` is omitted, so `CommandBuilder`'s
/// cleared environment never strips builder configuration or registry auth.
const BUILTIN_BUILDER_ENV_VARS: &[&str] = &[
	"LEPTOSKIT_CLOUD_BUILDER_BACKEND",
	"LEPTOSKIT_CLOUD_BUILDER_LK_BIN",
	"LEPTOSKIT_CLOUD_BUILDER_PLATFORM",
	"LEPTOSKIT_CLOUD_BUILDER_INSECURE_REGISTRY",
	"LEPTOSKIT_CLOUD_BUILDER_PORT",
	"LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER",
	"LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE",
	"LEPTOSKIT_BUILD_CACHE_REGISTRY_REF",
	"LEPTOSKIT_BUILD_CACHE_S3_BUCKET",
	"LEPTOSKIT_BUILD_CACHE_S3_ENDPOINT",
	"LEPTOSKIT_BUILD_CACHE_S3_REGION",
	"LEPTOSKIT_BUILD_WEB_ASSETS_DIR",
	"LEPTOSKIT_BUILD_WEB_ASSETS_STAGING_DIR",
	"LEPTOSKIT_BUILD_WEB_ASSETS_PREFIX",
	"LEPTOSKIT_BUILD_WEB_ASSETS_S3_BUCKET",
	"LEPTOSKIT_BUILD_WEB_ASSETS_S3_ENDPOINT",
	"LEPTOSKIT_BUILD_WEB_ASSETS_S3_REGION",
	"LEPTOSKIT_BUILD_WEB_ASSETS_S3_PREFIX",
	"LEPTOSKIT_CLOUD_WEB_ASSETS_BUCKET",
	"LEPTOSKIT_CLOUD_WEB_ASSETS_PUBLIC_URL",
	"LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID",
	"LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY",
	"AWS_ACCESS_KEY_ID",
	"AWS_SECRET_ACCESS_KEY",
	"DOCKER_CONFIG",
	"BUILDKIT_HOST",
	"XDG_RUNTIME_DIR",
];

fn effective_build_env(explicit: Vec<String>, using_builtin: bool) -> Vec<String> {
	let mut passed = explicit;

	if using_builtin {
		for &name in BUILTIN_BUILDER_ENV_VARS {
			if !passed.iter().any(|existing| existing == name) {
				passed.push(name.to_owned());
			}
		}
	}

	passed
}

fn build_args_have_sandbox_runner(args: &[String]) -> bool {
	let mut iter = args.iter();

	while let Some(arg) = iter.next() {
		if arg == "--sandbox-runner" {
			if iter.next().is_some_and(|value| !value.trim().is_empty()) {
				return true;
			}
		} else if let Some(value) = arg.strip_prefix("--sandbox-runner=")
			&& !value.trim().is_empty()
		{
			return true;
		}
	}

	false
}

/// Refuses to start a build worker whose image gives `BuildKit` ids that its
/// container doesn't have: every build would fail, and the worker would look
/// ready. A pod in a user namespace has only the ids its node was set up to
/// give it.
fn validate_build_ids() -> Result<(), CommandError> {
	let (Ok(held), Ok(wanted)) = (
		std::fs::read_to_string("/proc/self/uid_map"),
		std::fs::read_to_string("/etc/subuid"),
	) else {
		return Ok(());
	};

	match ids_not_held(&held, &wanted) {
		None => Ok(()),
		Some((first, last)) => Err(CommandError::Usage(format!(
			"builds need the user ids {first} to {last}, which this container doesn't have; on \
			 Kubernetes, run the node's bootstrap script again so that its kubelet gives a pod \
			 131072 ids"
		))),
	}
}

/// The first range of `/etc/subuid` that isn't whole in one line of
/// `/proc/self/uid_map`.
fn ids_not_held(uid_map: &str, subuid: &str) -> Option<(u64, u64)> {
	let held: Vec<(u64, u64)> = uid_map
		.lines()
		.filter_map(|line| {
			let mut fields = line.split_ascii_whitespace();
			let first: u64 = fields.next()?.parse().ok()?;
			let count: u64 = fields.nth(1)?.parse().ok()?;

			Some((first, first.checked_add(count)?))
		})
		.collect();

	subuid
		.lines()
		.filter_map(|line| {
			let mut fields = line.trim().split(':').skip(1);
			let first: u64 = fields.next()?.parse().ok()?;
			let count: u64 = fields.next()?.parse().ok()?;

			Some((first, first.checked_add(count)?))
		})
		.find(|(first, end)| !held.iter().any(|(from, to)| from <= first && end <= to))
		.map(|(first, end)| (first, end.saturating_sub(1)))
}

/// Enforces fail-closed build sandboxing for `WorkerRole::Build`.
///
/// Build workers must configure an explicit sandbox (`--build-sandbox`,
/// `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER` / `--sandbox-runner` for the
/// built-in builder, or `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE` set to
/// `hardened-container` / `rootless-buildkit` for the built-in builder)
/// unless `--allow-unsandboxed-builds` is explicitly passed. When the
/// `external-microvm` profile is active, an explicit sandbox wrapper or
/// runner is always mandatory.
fn validate_build_sandbox(
	arguments: &Run,
	env_sandbox_profile: Option<&str>,
	env_sandbox_runner: Option<&str>,
) -> Result<(), CommandError> {
	let using_builtin = arguments.build_command.is_none();
	let has_build_sandbox = !arguments.build_sandbox.is_empty();
	let has_builder_runner = using_builtin
		&& (env_sandbox_runner.is_some_and(|value| !value.trim().is_empty())
			|| build_args_have_sandbox_runner(&arguments.build_arguments));
	let profile = env_sandbox_profile
		.map(str::trim)
		.filter(|value| !value.is_empty());

	match profile {
		Some("external-microvm") => {
			if !has_build_sandbox && !has_builder_runner {
				return Err(CommandError::Usage(
					"LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE=external-microvm requires \
					 --build-sandbox or LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER; refusing to run \
					 tenant builds unsandboxed"
						.to_owned(),
				));
			}
			return Ok(());
		}
		Some("hardened-container" | "rootless-buildkit") => {
			if using_builtin || has_build_sandbox {
				return Ok(());
			}
		}
		Some(other) => {
			return Err(CommandError::Usage(format!(
				"unknown LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE `{other}` (expected \
				 `rootless-buildkit`, `hardened-container`, or `external-microvm`)"
			)));
		}
		None => {}
	}

	if has_build_sandbox || has_builder_runner || arguments.allow_unsandboxed_builds {
		return Ok(());
	}

	Err(CommandError::Usage(
		"build workers require a sandbox (`--build-sandbox`, \
		 `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER`, or \
		 `LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE=hardened-container|rootless-buildkit`); pass \
		 `--allow-unsandboxed-builds` (or `LEPTOSKIT_CLOUD_WORKER_ALLOW_UNSANDBOXED_BUILDS=true`) \
		 only for trusted local development"
			.to_owned(),
	))
}

/// Pairs the state directory with a control plane, as `pair` does.
///
/// # Errors
///
/// [`CommandError`] when the state is already paired, or the control plane
/// refuses the code.
pub async fn pair(arguments: Pair) -> Result<(), CommandError> {
	let state = State::open(&arguments.state)?;
	// Before the code is spent: it works once.
	state.ensure_unpaired()?;
	let control = Control::new(&arguments.url, &arguments.rpc, None)?;
	let paired = control
		.pair(
			&arguments.code,
			&arguments.name,
			arguments.capabilities.clone(),
		)
		.await
		.map_err(CommandError::Pair)?;

	if let Some(role) = arguments.role
		&& paired.worker.role != role
	{
		return Err(CommandError::Usage(format!(
			"the pairing code was for a {:?} worker, not {role:?}, so its key wasn't kept; revoke \
			 the worker {} it made and issue a code for the right role",
			paired.worker.role, paired.worker.name
		)));
	}
	state.pair(&Identity {
		origin: crate::client::origin(&arguments.url)?,
		rpc: arguments.rpc,
		key: paired.key.clone(),
		worker: paired.worker.id,
		name: paired.worker.name.clone(),
		role: paired.worker.role,
		capabilities: arguments.capabilities,
	})?;

	println!(
		"Paired as {} ({:?}). The key is kept in {}.",
		paired.worker.name,
		paired.worker.role,
		arguments.state.display()
	);
	Ok(())
}

fn validate_run_args(arguments: &Run) -> Result<(), CommandError> {
	if arguments.build_timeout_minutes == 0
		|| arguments.publish_timeout_minutes == 0
		|| arguments.rollout_timeout_minutes == 0
	{
		return Err(CommandError::Usage(
			"a timeout is a minute or more".to_owned(),
		));
	}

	if arguments.rollout_timeout_minutes > MOST_ROLLOUT_MINUTES {
		return Err(CommandError::Usage(format!(
			"a rollout may take {MOST_ROLLOUT_MINUTES} minutes at most"
		)));
	}

	if arguments
		.build_sandbox
		.first()
		.is_some_and(|head| head.trim().is_empty())
	{
		return Err(CommandError::Usage(
			"--build-sandbox program cannot be empty".to_owned(),
		));
	}

	if arguments.build_cache_max_used_percent > 100 {
		return Err(CommandError::Usage(
			"--build-cache-max-used-percent must be at most 100".to_owned(),
		));
	}

	if arguments.postgres_url.is_some()
		&& !(1..=1000).contains(&arguments.postgres_connection_limit)
	{
		return Err(CommandError::Usage(
			"--postgres-connection-limit must be between 1 and 1000".to_owned(),
		));
	}

	if arguments.postgres_pooler_port == Some(0) {
		return Err(CommandError::Usage(
			"--postgres-pooler-port must be between 1 and 65535".to_owned(),
		));
	}

	if let Some(concurrency) = arguments.concurrency {
		let max = leptoskit_cloud::workers::MAX_CLUSTER_WORKER_CONCURRENCY;

		if !(1..=max).contains(&concurrency) {
			return Err(CommandError::Usage(format!(
				"--concurrency must be between 1 and {max}"
			)));
		}
	}

	if !arguments.postgres_shards.is_empty() && arguments.postgres_url.is_none() {
		return Err(CommandError::Usage(
			"--postgres-shard requires --postgres-url for the primary shard".to_owned(),
		));
	}

	let mut seen_shards = std::collections::BTreeSet::new();

	for shard in &arguments.postgres_shards {
		if shard == "shared" || !is_valid_shard_name(shard) {
			return Err(CommandError::Usage(format!(
				"--postgres-shard `{shard}` must be a lowercase DNS label other than `shared`"
			)));
		}

		if !seen_shards.insert(shard.as_str()) {
			return Err(CommandError::Usage(format!(
				"duplicate --postgres-shard `{shard}`"
			)));
		}
	}

	let shard_cas = parse_shard_cas(&arguments.postgres_shard_cas)?;

	for shard in shard_cas.keys() {
		if !seen_shards.contains(shard.as_str()) {
			return Err(CommandError::Usage(format!(
				"--postgres-shard-ca names `{shard}`, which is not listed with --postgres-shard"
			)));
		}
	}

	Ok(())
}

/// Environment variable holding the administrator Postgres URI for `shard`.
#[must_use]
pub fn postgres_shard_env_var(shard: &str) -> String {
	format!(
		"LEPTOSKIT_CLOUD_WORKER_POSTGRES_URL_{}",
		shard.to_ascii_uppercase().replace('-', "_")
	)
}

fn is_valid_shard_name(name: &str) -> bool {
	!name.is_empty()
		&& name.len() <= 63
		&& !name.starts_with('-')
		&& !name.ends_with('-')
		&& name
			.bytes()
			.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn parse_shard_cas(
	entries: &[String],
) -> Result<std::collections::BTreeMap<String, PathBuf>, CommandError> {
	let mut map = std::collections::BTreeMap::new();

	for entry in entries {
		let Some((shard, path)) = entry.split_once('=') else {
			return Err(CommandError::Usage(format!(
				"--postgres-shard-ca `{entry}` must use `<SHARD>=<PATH>`"
			)));
		};

		if shard.is_empty() || path.is_empty() {
			return Err(CommandError::Usage(format!(
				"--postgres-shard-ca `{entry}` must use `<SHARD>=<PATH>`"
			)));
		}

		if map.insert(shard.to_owned(), PathBuf::from(path)).is_some() {
			return Err(CommandError::Usage(format!(
				"duplicate --postgres-shard-ca for `{shard}`"
			)));
		}
	}

	Ok(map)
}

/// Makes this process the parent of what a build leaves running, so the
/// worker can end it before the next.
fn adopt_leftovers() -> Result<(), CommandError> {
	crate::leftovers::adopt().map_err(|error| {
		CommandError::Usage(format!("couldn't adopt what builds leave running: {error}"))
	})
}

async fn run(arguments: Run, shutdown: watch::Receiver<bool>) -> Result<(), CommandError> {
	validate_run_args(&arguments)?;

	let state = State::open(&arguments.state)?;
	let identity = state.identity()?;
	let control = Control::new(
		&identity.origin,
		&identity.rpc,
		Some(Key::new(identity.key)),
	)?;
	let workspace = arguments
		.workspace
		.clone()
		.unwrap_or_else(|| arguments.state.join("workspace"));
	let mut settings = Settings::new(workspace);
	settings.reconcile_on_start = arguments.reconcile_on_start;
	settings.status_every = (arguments.status_interval_seconds > 0)
		.then(|| Duration::from_secs(arguments.status_interval_seconds));

	let worker =
		match identity.role {
			WorkerRole::Notifications => {
				return Err(CommandError::Usage(
				"this worker is paired as a notifications hub, which takes no jobs; run it with \
				 `leptoskit-cloud-notifications`"
					.to_owned(),
			));
			}
			WorkerRole::Analytics => {
				return Err(CommandError::Usage(
					"this worker is paired as an analytics collector, which takes no jobs; run \
					 the collector with its pairing instead"
						.to_owned(),
				));
			}
			WorkerRole::Build => {
				validate_build_sandbox(
					&arguments,
					std::env::var("LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE")
						.ok()
						.as_deref(),
					std::env::var("LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER")
						.ok()
						.as_deref(),
				)?;

				// With a daemon in another container, that one needs the ids.
				if arguments.build_command.is_none()
					&& !arguments
						.build_arguments
						.iter()
						.any(|argument| argument == "--daemon" || argument.starts_with("--daemon="))
					&& std::env::var("LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE")
						.is_ok_and(|profile| profile.trim() == "rootless-buildkit")
				{
					validate_build_ids()?;
				}

				// Build workers always run strictly one job at a time for tenant
				// isolation, regardless of --concurrency.
				settings.concurrency = 1;
				adopt_leftovers()?;
				settings.end_leftovers = true;
				let using_builtin = arguments.build_command.is_none();
				let (program, args) = if let Some(program) = arguments.build_command {
					(program, arguments.build_arguments)
				} else {
					let self_bin = std::env::current_exe().map_err(|error| {
						CommandError::Usage(format!(
							"couldn't locate current executable for built-in build-app: {error}"
						))
					})?;
					let mut args = vec!["build-app".to_owned()];
					args.extend(arguments.build_arguments);
					(self_bin, args)
				};

				let pass = effective_build_env(arguments.build_environment, using_builtin);
				let mut builder = CommandBuilder::new(program, args)
					.pass(pass)
					.sandbox(arguments.build_sandbox)
					.timeout(Duration::from_secs(
						arguments.build_timeout_minutes.saturating_mul(60),
					))
					.cache_idle(crate::command::days(arguments.build_cache_idle_days))
					.cache_max_used(arguments.build_cache_max_used_percent)
					.cache_max_mib(arguments.build_cache_max_mib);
				if let Some(cache_dir) = arguments.build_cache_dir {
					builder = builder.cache_dir(cache_dir);
				}

				// Offered publishes, it must be able to run them: one it can't
				// would hold its organisation's credentials and then fail.
				if arguments.publish_command.is_none()
					&& identity.capabilities.iter().any(|capability| {
						capability == leptoskit_cloud::workers::PUBLISH_CAPABILITY
					}) {
					return Err(CommandError::Usage(
						"this worker paired with the `publish` capability, so it needs \
					 --publish-command"
							.to_owned(),
					));
				}

				let worker = Worker::new(control, state, builder, settings)?;

				match arguments.publish_command {
					Some(program) => worker.with_publisher(
						CommandPublisher::new(program, arguments.publish_arguments)
							.pass(arguments.publish_environment)
							.timeout(Duration::from_secs(
								arguments.publish_timeout_minutes.saturating_mul(60),
							)),
					),
					None => worker,
				}
			}
			WorkerRole::Cluster => build_cluster_worker(arguments, control, state, settings)?,
		};
	eprintln!(
		"leptoskit-cloud-worker: {} is asking {} for {} jobs",
		identity.name,
		identity.origin,
		match identity.role {
			WorkerRole::Build => "build",
			WorkerRole::Cluster => "cluster",
			WorkerRole::Notifications => "notifications",
			WorkerRole::Analytics => "analytics",
		}
	);
	Ok(worker.run(shutdown).await?)
}

fn build_cluster_worker(
	arguments: Run,
	control: Control,
	state: State,
	mut settings: Settings,
) -> Result<Worker<CommandBuilder>, CommandError> {
	settings.concurrency = arguments
		.concurrency
		.unwrap_or(crate::run::DEFAULT_CLUSTER_CONCURRENCY);
	let deadline = Duration::from_secs(arguments.rollout_timeout_minutes.saturating_mul(60));
	let profile = load_cluster_profile(&arguments)?;

	let mut place = match arguments.kubeconfig {
		Some(path) => Kubernetes::from_kubeconfig(path, profile, deadline),
		None => Kubernetes::in_cluster(profile, deadline),
	};

	if let Some(url) = arguments.egress_metrics_url {
		place = place.with_egress_metrics_url(url);
	}

	let mut bounds = Bounds {
		runtime_class: arguments.runtime_class,
		database: None,
		notifications: notifications_hub(
			arguments.notifications_namespace,
			arguments.notifications_host,
			arguments.notifications_port,
		)?,
	};
	let mut databases = None;
	let mut shard_databases: Vec<(String, Arc<dyn crate::cluster::Databases>)> = Vec::new();
	let mut postgres_cas = Vec::new();

	if let Some(address) = arguments.postgres_url {
		let Some(namespace) = arguments.postgres_namespace else {
			return Err(CommandError::Usage(
				"a database server needs --postgres-namespace".to_owned(),
			));
		};
		let shard_cas = parse_shard_cas(&arguments.postgres_shard_cas)?;
		let pg_dump_bin = arguments.pg_dump_bin;
		let pg_restore_bin = arguments.pg_restore_bin;
		let primary_ca = arguments.postgres_ca;

		let build_pg = |uri: &str, ca: Option<&PathBuf>| -> Result<Postgres, CommandError> {
			let mut postgres = Postgres::new(uri)
				.map_err(|error| CommandError::Usage(error.to_string()))?
				.connection_limit(arguments.postgres_connection_limit)
				.allow_unowned_system_databases(arguments.postgres_allow_unowned_system_dbs);

			if let Some(path) = ca {
				let pem = std::fs::read(path)
					.map_err(|error| CommandError::Usage(format!("{}: {error}", path.display())))?;
				postgres = postgres
					.trust(&pem)
					.map_err(|error| CommandError::Usage(error.to_string()))?
					.ca_path(path.clone());
			}

			if let Some(bin) = &pg_dump_bin {
				postgres = postgres.pg_dump_bin(bin.clone());
			}

			if let Some(bin) = &pg_restore_bin {
				postgres = postgres.pg_restore_bin(bin.clone());
			}

			Ok(postgres)
		};

		let primary = build_pg(address.expose(), primary_ca.as_ref())?;
		postgres_cas.extend(primary_ca.iter().chain(shard_cas.values()).cloned());

		for shard in &arguments.postgres_shards {
			let env_name = postgres_shard_env_var(shard);
			let uri = std::env::var(&env_name).map_err(|_| {
				CommandError::Usage(format!(
					"Postgres shard `{shard}` requires environment variable `{env_name}`"
				))
			})?;

			if uri.trim().is_empty() {
				return Err(CommandError::Usage(format!(
					"environment variable `{env_name}` for Postgres shard `{shard}` is empty"
				)));
			}

			let ca = shard_cas.get(shard).or(primary_ca.as_ref());
			let shard_pg = build_pg(&uri, ca)?;

			shard_databases.push((shard.clone(), Arc::new(shard_pg)));
		}

		bounds.database = Some(DatabaseAccess {
			namespace,
			port: arguments.postgres_port,
			pooler_port: arguments
				.postgres_pooler_port
				.filter(|port| *port != arguments.postgres_port),
		});
		databases = Some(Arc::new(primary));
	}

	let backup_store = resolve_backup_store(
		arguments.backup_dir,
		arguments.backup_s3_bucket,
		arguments.backup_s3_endpoint,
		arguments.backup_s3_region,
		arguments.backup_s3_prefix,
		&arguments.state,
		databases.is_some(),
	)?;

	let mut cluster = ClusterRole::new(Arc::new(place))
		.bounds(bounds)
		.storage_limit_mib(arguments.postgres_storage_limit_mib);

	if let Some(postgres) = databases {
		cluster = cluster.databases(postgres);
	}

	for path in postgres_cas {
		cluster = cluster.postgres_ca(path);
	}

	for (name, shard_db) in shard_databases {
		cluster = cluster.database_shard(name, shard_db);
	}

	if let Some(backups) = backup_store {
		cluster = cluster.backups(backups);
	}

	// A cluster's worker is never given a build: this builder is
	// never run.
	let builder = CommandBuilder::new("false", Vec::new());
	Ok(Worker::new(control, state, builder, settings)?.with_cluster(cluster))
}

fn resolve_backup_store(
	backup_dir: Option<PathBuf>,
	s3_bucket: Option<String>,
	s3_endpoint: Option<String>,
	s3_region: Option<String>,
	s3_prefix: Option<String>,
	state_dir: &std::path::Path,
	has_postgres: bool,
) -> Result<Option<crate::backups::BackupStore>, CommandError> {
	let any_s3 =
		s3_bucket.is_some() || s3_endpoint.is_some() || s3_region.is_some() || s3_prefix.is_some();

	if backup_dir.is_some() && any_s3 {
		return Err(CommandError::Usage(
			"configure either --backup-dir or --backup-s3-* for database backups, not both"
				.to_owned(),
		));
	}

	if any_s3 {
		let bucket = s3_bucket.ok_or_else(|| {
			CommandError::Usage(
				"S3 database backups require --backup-s3-bucket, --backup-s3-endpoint, and \
				 --backup-s3-region"
					.to_owned(),
			)
		})?;
		let endpoint = s3_endpoint.ok_or_else(|| {
			CommandError::Usage(
				"S3 database backups require --backup-s3-bucket, --backup-s3-endpoint, and \
				 --backup-s3-region"
					.to_owned(),
			)
		})?;
		let region = s3_region.ok_or_else(|| {
			CommandError::Usage(
				"S3 database backups require --backup-s3-bucket, --backup-s3-endpoint, and \
				 --backup-s3-region"
					.to_owned(),
			)
		})?;
		let credentials = crate::s3::S3Credentials::from_env().map_err(CommandError::Usage)?;
		let client = crate::s3::S3Client::new(
			crate::s3::S3Target {
				bucket,
				endpoint,
				region,
				prefix: s3_prefix,
			},
			credentials,
		)
		.map_err(CommandError::Usage)?;

		return Ok(Some(crate::backups::BackupStore::s3(client)));
	}

	if let Some(dir) = backup_dir {
		return Ok(Some(crate::backups::BackupStore::local(dir)));
	}

	if has_postgres {
		return Ok(Some(crate::backups::BackupStore::local(
			state_dir.join("backups"),
		)));
	}

	Ok(None)
}

fn forget(arguments: &Forget) -> Result<(), CommandError> {
	let state = State::open(&arguments.state)?;
	let markers = state.clear_all()?;

	if markers.is_empty() {
		println!("There is no job to forget.");
	} else {
		for marker in markers {
			println!("Forgot job {} ({:?}).", marker.job, marker.kind);
		}
	}

	Ok(())
}

/// Runs `command`. `shutdown` turning true stops `run` after the job in
/// hand.
///
/// # Errors
///
/// [`CommandError`], to print.
pub async fn execute(
	command: Command,
	shutdown: watch::Receiver<bool>,
) -> Result<(), CommandError> {
	match command {
		Command::Pair(arguments) => pair(arguments).await,
		Command::Run(arguments) => run(*arguments, shutdown).await,
		Command::Forget(arguments) => forget(&arguments),
		Command::BuildApp(arguments) => crate::builder::run(*arguments)
			.await
			.map_err(CommandError::Usage),
		Command::ServeBuilds(arguments) => {
			validate_build_ids()?;
			crate::daemon::serve(arguments, shutdown)
				.await
				.map_err(CommandError::Usage)
		}
	}
}

#[cfg(test)]
mod tests {
	use clap::Parser as _;

	use super::*;

	#[test]
	fn a_notifications_hub_is_named_whole_or_not_at_all() {
		assert!(matches!(notifications_hub(None, None, None), Ok(None)));
		let hub = notifications_hub(
			Some("leptoskit-notifications".to_owned()),
			Some("hub.leptoskit-notifications.svc.cluster.local".to_owned()),
			Some(8080),
		)
		.expect("a hub")
		.expect("some hub");
		assert_eq!(hub.name, "notifications");
		assert_eq!(hub.port, 8080);

		assert!(notifications_hub(Some("ns".to_owned()), None, None).is_err());
		assert!(notifications_hub(None, Some("hub".to_owned()), Some(8080)).is_err());
		assert!(notifications_hub(Some("ns".to_owned()), Some("hub".to_owned()), Some(0)).is_err());
		assert!(
			notifications_hub(Some("Bad NS".to_owned()), Some("hub".to_owned()), Some(80)).is_err()
		);
		assert!(
			notifications_hub(Some("ns".to_owned()), Some("hub..svc".to_owned()), Some(80))
				.is_err()
		);
	}

	#[test]
	fn loads_cluster_profile_from_json_and_applies_overrides() {
		let dir = tempfile::tempdir().expect("tempdir");
		let path = dir.path().join("profile.json");
		let mut base = leptoskit_cloud_runtime::ClusterProfile::platform_defaults();
		base.image_pull_secret = Some("ghcr-pull".to_owned());
		base.edge_terminated_custom_domains = true;
		std::fs::write(&path, serde_json::to_vec(&base).expect("json")).expect("write");

		let Command::Run(args) = Command::parse_from([
			"leptoskit-cloud-worker",
			"run",
			"--state",
			"/tmp/state",
			"--profile-json",
			path.to_str().expect("utf-8"),
			"--blocked-egress-cidr",
			"10.42.0.0/16",
			"--tmp-size-limit-mib",
			"256",
		]) else {
			panic!("expected Run");
		};
		let loaded = load_cluster_profile(&args).expect("loads");
		assert_eq!(loaded.image_pull_secret.as_deref(), Some("ghcr-pull"));
		assert!(loaded.edge_terminated_custom_domains);
		assert!(
			loaded
				.blocked_egress_cidrs
				.contains(&"10.42.0.0/16".to_owned())
		);
		assert_eq!(loaded.tmp_size_limit_mib, 256);
	}

	#[test]
	fn rejects_invalid_blocked_egress_cidr_on_profile_load() {
		let Command::Run(args) = Command::parse_from([
			"leptoskit-cloud-worker",
			"run",
			"--state",
			"/tmp/state",
			"--blocked-egress-cidr",
			"not-a-cidr",
		]) else {
			panic!("expected Run");
		};
		let error = load_cluster_profile(&args).expect_err("invalid CIDR should fail");
		assert!(
			error.to_string().contains("CIDR"),
			"unexpected error: {error}"
		);
	}

	#[test]
	fn builtin_builder_auto_forwards_config_env_without_duplicates() {
		let custom = effective_build_env(vec!["CUSTOM_VAR".to_owned()], false);
		assert_eq!(custom, vec!["CUSTOM_VAR"]);

		let builtin = effective_build_env(
			vec!["DOCKER_CONFIG".to_owned(), "CUSTOM_VAR".to_owned()],
			true,
		);
		assert_eq!(
			builtin
				.iter()
				.filter(|name| name.as_str() == "DOCKER_CONFIG")
				.count(),
			1
		);
		assert!(builtin.contains(&"CUSTOM_VAR".to_owned()));
		assert!(builtin.contains(&"LEPTOSKIT_CLOUD_BUILDER_BACKEND".to_owned()));
		assert!(builtin.contains(&"BUILDKIT_HOST".to_owned()));
	}

	#[test]
	fn the_build_cache_is_bounded_by_default_and_a_share_is_at_most_the_whole_volume() {
		let Command::Run(arguments) =
			Command::parse_from(["leptoskit-cloud-worker", "run", "--state", "/tmp/state"])
		else {
			panic!("expected Run");
		};

		assert_eq!(
			arguments.build_cache_max_mib,
			crate::builder::DEFAULT_CACHE_MAX_MIB
		);
		assert_eq!(
			arguments.build_cache_idle_days,
			crate::command::DEFAULT_CACHE_IDLE_DAYS
		);
		assert_eq!(
			arguments.build_cache_max_used_percent,
			crate::command::DEFAULT_CACHE_MAX_USED_PERCENT
		);
		assert!(validate_run_args(&arguments).is_ok());

		let Command::Run(arguments) = Command::parse_from([
			"leptoskit-cloud-worker",
			"run",
			"--state",
			"/tmp/state",
			"--build-cache-max-used-percent",
			"101",
		]) else {
			panic!("expected Run");
		};

		let refused = validate_run_args(&arguments).expect_err("more than the whole volume");
		assert!(
			refused
				.to_string()
				.contains("--build-cache-max-used-percent"),
			"{refused}"
		);
	}

	#[test]
	fn a_worker_that_ends_leaves_why_only_where_it_is_read() {
		let directory = tempfile::tempdir().unwrap();
		let file = directory.path().join("termination-log");
		let error = CommandError::Usage("no sandbox".to_owned());
		leave_last_words(&file, &error);
		assert!(!file.exists(), "a file nothing reads was made");
		std::fs::write(&file, "what an earlier one said, at length").unwrap();
		leave_last_words(&file, &error);
		assert_eq!(std::fs::read_to_string(&file).unwrap(), "no sandbox");
	}

	#[test]
	fn a_build_worker_without_its_builds_ids_is_told() {
		let subuid = "buildkit:65536:65536\n";
		assert_eq!(ids_not_held("0 0 4294967295\n", subuid), None);
		assert_eq!(ids_not_held("  0 12320768 131072\n", subuid), None);
		assert_eq!(
			ids_not_held("  0 1000000 65536\n", subuid),
			Some((65536, 131_071))
		);
		assert_eq!(ids_not_held("0 0 65537\n", subuid), Some((65536, 131_071)));
		assert_eq!(ids_not_held("0 1000000 65536\n", "\n"), None);
	}

	#[test]
	fn a_promised_build_sandbox_profile_needs_a_mechanism_the_worker_has() {
		let Command::Run(arguments) =
			Command::parse_from(["leptoskit-cloud-worker", "run", "--state", "/tmp/state"])
		else {
			panic!("expected Run");
		};

		// Delivered pod profiles are honoured for the built-in builder; bare
		// runs with no profile and no sandbox fail closed unless opted out.
		assert!(validate_build_sandbox(&arguments, None, None).is_err());
		assert!(validate_build_sandbox(&arguments, Some("rootless-buildkit"), None).is_ok());
		assert!(validate_build_sandbox(&arguments, Some("hardened-container"), None).is_ok());
		assert!(validate_build_sandbox(&arguments, Some(""), None).is_err());

		// A profile that needs a runner is refused without one: a silently
		// unsandboxed tenant build is the failure this guards against.
		let refused = validate_build_sandbox(&arguments, Some("external-microvm"), None)
			.expect_err("external-microvm without a mechanism must be refused");
		assert!(
			refused
				.to_string()
				.contains("LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE")
				&& refused.to_string().contains("unsandboxed"),
			"{refused}"
		);
		assert!(validate_build_sandbox(&arguments, Some("something-new"), None).is_err());

		// `--build-sandbox` honours the profile; the runner variable does
		// too, but only for the built-in builder, which is the only path it
		// is forwarded on.
		assert!(
			validate_build_sandbox(
				&arguments,
				Some("external-microvm"),
				Some("/usr/local/bin/lk-microvm-run")
			)
			.is_ok()
		);
		let Command::Run(custom) = Command::parse_from([
			"leptoskit-cloud-worker",
			"run",
			"--state",
			"/tmp/state",
			"--build-command",
			"/usr/local/bin/custom-builder",
		]) else {
			panic!("expected Run");
		};
		assert!(
			validate_build_sandbox(
				&custom,
				Some("external-microvm"),
				Some("/usr/local/bin/lk-microvm-run")
			)
			.is_err()
		);

		let Command::Run(arguments) = Command::parse_from([
			"leptoskit-cloud-worker",
			"run",
			"--state",
			"/tmp/state",
			"--build-sandbox=bwrap",
		]) else {
			panic!("expected Run");
		};
		assert!(validate_build_sandbox(&arguments, Some("external-microvm"), None).is_ok());
	}

	#[test]
	fn concurrency_flag_is_validated_within_bounds() {
		let Command::Run(valid) = Command::parse_from([
			"leptoskit-cloud-worker",
			"run",
			"--state",
			"/tmp/state",
			"--concurrency",
			"16",
		]) else {
			panic!("expected Run");
		};
		assert_eq!(valid.concurrency, Some(16));
		assert!(validate_run_args(&valid).is_ok());

		for bad in ["0", "257"] {
			let Command::Run(invalid) = Command::parse_from([
				"leptoskit-cloud-worker",
				"run",
				"--state",
				"/tmp/state",
				"--concurrency",
				bad,
			]) else {
				panic!("expected Run");
			};
			let error = validate_run_args(&invalid).expect_err("out of bounds");
			assert!(error.to_string().contains("--concurrency"), "{error}");
		}
	}

	#[test]
	fn postgres_shard_flags_and_env_var_naming_are_validated() {
		assert_eq!(
			postgres_shard_env_var("shared-2"),
			"LEPTOSKIT_CLOUD_WORKER_POSTGRES_URL_SHARED_2"
		);

		let Command::Run(valid) = Command::parse_from([
			"leptoskit-cloud-worker",
			"run",
			"--state",
			"/tmp/state",
			"--postgres-url",
			"postgres://postgres:pw@shared-rw.database.svc.cluster.local:5432/postgres",
			"--postgres-namespace",
			"database",
			"--postgres-shard",
			"shared-2",
			"--postgres-shard-ca",
			"shared-2=/etc/leptoskit/postgres-ca-shared-2/ca.crt",
		]) else {
			panic!("expected Run");
		};
		assert!(validate_run_args(&valid).is_ok());

		// Requires primary --postgres-url.
		let Command::Run(no_primary) = Command::parse_from([
			"leptoskit-cloud-worker",
			"run",
			"--state",
			"/tmp/state",
			"--postgres-shard",
			"shared-2",
		]) else {
			panic!("expected Run");
		};
		assert!(validate_run_args(&no_primary).is_err());

		// Rejects reserved name `shared`, duplicates, and unmatched CA flags.
		for extra in [
			vec!["--postgres-shard", "shared"],
			vec!["--postgres-shard", "BAD_NAME"],
			vec![
				"--postgres-shard",
				"shared-2",
				"--postgres-shard",
				"shared-2",
			],
			vec![
				"--postgres-shard",
				"shared-2",
				"--postgres-shard-ca",
				"shared-3=/tmp/ca.crt",
			],
			vec![
				"--postgres-shard",
				"shared-2",
				"--postgres-shard-ca",
				"missing-equals",
			],
		] {
			let mut argv = vec![
				"leptoskit-cloud-worker",
				"run",
				"--state",
				"/tmp/state",
				"--postgres-url",
				"postgres://postgres:pw@shared-rw:5432/postgres",
				"--postgres-namespace",
				"database",
			];
			argv.extend(extra);
			let Command::Run(invalid) = Command::parse_from(argv) else {
				panic!("expected Run");
			};
			assert!(validate_run_args(&invalid).is_err());
		}
	}

	#[test]
	fn build_worker_requires_sandbox_unless_explicitly_opted_out() {
		let parse = |extra: &[&str]| {
			let mut argv = vec!["leptoskit-cloud-worker", "run", "--state", "/tmp/state"];
			argv.extend_from_slice(extra);
			let Command::Run(parsed) = Command::parse_from(argv) else {
				panic!("expected Run");
			};
			parsed
		};

		// Bare build worker with no sandbox fails closed by default.
		let bare = parse(&[]);
		let err = validate_build_sandbox(&bare, None, None).expect_err("must reject bare build");
		assert!(
			err.to_string().contains("--allow-unsandboxed-builds"),
			"{err}"
		);

		// Explicit --build-sandbox succeeds.
		let bwrap = parse(&[
			"--build-sandbox",
			"bwrap",
			"--build-sandbox",
			"--unshare-pid",
		]);
		assert!(validate_build_sandbox(&bwrap, None, None).is_ok());

		// Built-in builder with LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER or --build-arg --sandbox-runner succeeds.
		assert!(validate_build_sandbox(&bare, None, Some("/usr/local/bin/kata-wrap")).is_ok());
		let arg_runner = parse(&["--build-arg", "--sandbox-runner=/usr/local/bin/kata-wrap"]);
		assert!(validate_build_sandbox(&arg_runner, None, None).is_ok());

		// Custom --build-command cannot rely on built-in sandbox runner/profile env vars.
		let custom = parse(&["--build-command", "/usr/local/bin/my-builder"]);
		assert!(
			validate_build_sandbox(&custom, Some("hardened-container"), Some("/usr/bin/wrap"))
				.is_err()
		);
		let custom_sandboxed = parse(&[
			"--build-command",
			"/usr/local/bin/my-builder",
			"--build-sandbox",
			"bwrap",
		]);
		assert!(validate_build_sandbox(&custom_sandboxed, None, None).is_ok());

		// Hardened built-in profiles succeed for built-in builder.
		assert!(validate_build_sandbox(&bare, Some("hardened-container"), None).is_ok());
		assert!(validate_build_sandbox(&bare, Some("rootless-buildkit"), None).is_ok());

		// external-microvm ALWAYS requires an explicit sandbox wrapper or runner, even with --allow-unsandboxed-builds.
		let opted_out = parse(&["--allow-unsandboxed-builds"]);
		assert!(validate_build_sandbox(&opted_out, None, None).is_ok());
		let microvm_err = validate_build_sandbox(&opted_out, Some("external-microvm"), None)
			.expect_err("external-microvm must fail closed without a runner");
		assert!(
			microvm_err.to_string().contains("external-microvm"),
			"{microvm_err}"
		);
		assert!(
			validate_build_sandbox(
				&bare,
				Some("external-microvm"),
				Some("/usr/local/bin/firecracker-wrap"),
			)
			.is_ok()
		);
		assert!(validate_build_sandbox(&bwrap, Some("external-microvm"), None).is_ok());

		// Unknown profile fails closed.
		assert!(validate_build_sandbox(&opted_out, Some("none"), None).is_err());

		// Built-in env forwarding includes LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE.
		let forwarded = effective_build_env(Vec::new(), true);
		assert!(forwarded.contains(&"LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE".to_owned()));
	}
}
