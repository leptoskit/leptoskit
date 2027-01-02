//! What the people who run the cloud do through the API: register the
//! clusters environments run on, pair and revoke workers, see the jobs,
//! settle a release whose worker went quiet, issue invite codes, and put
//! organisations on a plan without payment.
//!
//! Only an operator may: a person in the `operators` table, granted from the
//! server's command line. A token never may, whatever its scopes, and every
//! change is in the audit log.
//!
//! # Placement
//!
//! An environment is placed on a cluster the first time it is deployed: among
//! non-draining clusters in the project's region that have not reached
//! `max_environments`, the control plane picks the cluster with the lowest
//! weighted utilization (ties going to the oldest). It stays there and keeps
//! deploying even if the cluster later drains or fills up. With no eligible
//! cluster in the region, `deploy` fails with `cluster_unavailable` and makes
//! no deployment.

use leptoskit_db::Timestamp;
use leptoskit_rpc as rpc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use crate::workers::DeploymentRef;
use crate::workers::JobKind;
use crate::workers::WorkerRole;
use crate::workers::WorkerSummary;

/// Default placement weight for a cluster when omitted (`100`).
pub const DEFAULT_CLUSTER_WEIGHT: u32 = 100;

/// Maximum accepted placement weight for a cluster (`10_000`).
pub const MAX_CLUSTER_WEIGHT: u32 = 10_000;

const fn default_cluster_weight() -> u32 {
	DEFAULT_CLUSTER_WEIGHT
}

#[expect(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if passes field values by reference"
)]
const fn is_default_cluster_weight(weight: &u32) -> bool {
	*weight == DEFAULT_CLUSTER_WEIGHT
}

/// What the control plane knows about a cluster's setup, as its operator
/// registers it: enough to write a release spec it can apply and to place
/// new environments across clusters by capacity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ClusterFacts {
	/// The `RuntimeClass` every process runs under, such as `gvisor`.
	pub runtime_class: Option<String>,
	/// Whether it can wake a sleeping process on its first request (the
	/// KEDA HTTP add-on). Without it, nothing sleeps: a process that would
	/// keeps one replica.
	pub wakes_sleeping: bool,
	/// Its shared Postgres server, when it has one: environments whose app
	/// has a Postgres `[db]` get a database and a role of their own on it.
	/// Without it, such an app can't be deployed here.
	pub postgres: Option<ClusterPostgres>,
	/// Its shared notifications hub, when it runs one: environments whose
	/// app declares `[services.notifications]` are served by it. Without it,
	/// such an app can't be deployed here.
	pub notifications: Option<ClusterNotifications>,
	/// Its shared analytics collector, when it runs one: environments whose
	/// release uses managed analytics are served by it. Without it, such an
	/// app can't be deployed here. Only a cluster whose own worker makes and
	/// drops analytics databases may say it has one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub analytics: Option<ClusterAnalytics>,
	/// Hard cap on placed non-removing environments on this cluster. `None`
	/// means unbounded.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub max_environments: Option<u64>,
	/// Advertised total tenant CPU capacity, in millicores, for operator
	/// planning and capacity reporting.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cpu_capacity_millis: Option<u64>,
	/// Advertised total tenant memory capacity, in MiB, for operator planning
	/// and capacity reporting.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub memory_capacity_mib: Option<u64>,
	/// When `true`, existing environments stay placed here and continue
	/// deploying, while new environments are never placed on this cluster.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub draining: bool,
	/// Relative placement weight (`1..=10_000`, defaults to `100`). Larger
	/// weights receive proportionally more new environments.
	#[serde(
		default = "default_cluster_weight",
		skip_serializing_if = "is_default_cluster_weight"
	)]
	pub weight: u32,
	/// Optional per-cluster ingress target / CNAME domain (for example
	/// `eu-2.apps.example.com`) when running a multi-cluster edge.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub ingress_domain: Option<String>,
}

impl Default for ClusterFacts {
	fn default() -> Self {
		Self {
			runtime_class: None,
			wakes_sleeping: false,
			postgres: None,
			notifications: None,
			analytics: None,
			max_environments: None,
			cpu_capacity_millis: None,
			memory_capacity_mib: None,
			draining: false,
			weight: DEFAULT_CLUSTER_WEIGHT,
			ingress_domain: None,
		}
	}
}

/// A cluster's shared notifications hub, as the edge and processes reach
/// it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClusterNotifications {
	/// The namespace it runs in: a release that uses it opens its
	/// processes' network to that namespace on `port`, and to nothing else
	/// there.
	pub namespace: String,
	/// The name its Service answers on, such as
	/// `hub.leptoskit-notifications.svc.cluster.local`.
	pub host: String,
	pub port: u16,
}

/// A cluster's shared analytics collector, as the edge and processes reach
/// it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClusterAnalytics {
	/// The namespace it runs in.
	pub namespace: String,
	/// The name its Service answers on, such as
	/// `collector.leptoskit-analytics.svc.cluster.local`.
	pub host: String,
	pub port: u16,
}

/// Maximum number of additional shared Postgres shards on one cluster
/// (primary `"shared"` plus up to 63 additional shards = 64 total).
pub const MAX_POSTGRES_SHARDS: usize = 63;

/// One additional shared Postgres shard inside a cluster's Postgres namespace.
///
/// The primary shard is configured directly on [`ClusterPostgres`]; additional
/// shards (`shared-2`, …, `shared-N`) are declared here and receive new
/// environments via deterministic sharding in [`ClusterPostgres::pick_shard`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PostgresShard {
	/// Shard identifier (a lower-case DNS label other than `"shared"`, e.g.
	/// `shared-2`).
	pub name: String,
	/// Direct Postgres Service host for admin DDL, migrations, and backups
	/// (e.g. `shared-2-rw.database.svc`).
	pub host: String,
	/// Direct Postgres Service port.
	pub port: u16,
	/// Optional `PgBouncer` pooler Service host for application connections
	/// (e.g. `shared-2-pooler-rw.database.svc`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub pooler_host: Option<String>,
	/// Optional `PgBouncer` pooler port. Defaults to `port` when omitted.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub pooler_port: Option<u16>,
}

/// Resolved endpoint information for either the primary shared Postgres server
/// or one of its [`PostgresShard`]s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedPostgres<'a> {
	pub shard: Option<&'a str>,
	pub namespace: &'a str,
	pub host: &'a str,
	pub port: u16,
	pub tls: bool,
	pub pooler_host: Option<&'a str>,
	pub pooler_port: Option<u16>,
}

impl ResolvedPostgres<'_> {
	/// The host app processes connect to: the `PgBouncer` pooler when
	/// configured, or the direct Postgres Service otherwise.
	#[must_use]
	pub fn app_host(&self) -> &str {
		self.pooler_host.unwrap_or(self.host)
	}

	/// The port app processes connect to: `pooler_port` when `pooler_host` is
	/// configured, defaulting to `port`.
	#[must_use]
	pub const fn app_port(&self) -> u16 {
		if self.pooler_host.is_some() {
			match self.pooler_port {
				Some(port) => port,
				None => self.port,
			}
		} else {
			self.port
		}
	}

	/// A pooler port to open in the network policy when it differs from `port`.
	#[must_use]
	pub const fn distinct_pooler_port(&self) -> Option<u16> {
		if self.pooler_host.is_some()
			&& let Some(pooler_port) = self.pooler_port
			&& pooler_port != self.port
		{
			return Some(pooler_port);
		}

		None
	}
}

/// A cluster's shared Postgres server, as its processes reach it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClusterPostgres {
	/// The namespace it runs in: a release opens its processes' network
	/// to that namespace on `port`, and to nothing else in the cluster.
	pub namespace: String,
	/// The name processes connect to, such as
	/// `postgres-rw.leptoskit-postgres.svc`.
	pub host: String,
	pub port: u16,
	/// Whether it takes TLS connections: every `DATABASE_URL` ends
	/// `?sslmode=require` or `?sslmode=disable`. It must be said. Whether
	/// `require` checks the server's certificate is up to the client:
	/// `leptoskit_db` does, with the authority the cluster's worker gives it.
	pub tls: bool,
	/// Optional `PgBouncer` pooler Service host (such as
	/// `shared-pooler-rw.leptoskit-postgres.svc`). When set, app processes
	/// connect through this host while cluster workers still connect directly
	/// to `host` for role and database administration.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub pooler_host: Option<String>,
	/// Optional `PgBouncer` pooler port. Defaults to `port` when omitted.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub pooler_port: Option<u16>,
	/// Whether this cluster can host dedicated `CloudNativePG` clusters
	/// (`DatabaseSize::{S, M, L}`) inside tenant namespaces.
	#[serde(default)]
	pub dedicated_supported: bool,
	/// Optional Kubernetes `StorageClass` used for dedicated Postgres PVCs.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub dedicated_storage_class: Option<String>,
	/// Optional per-database disk quota in MiB enforced by the cluster worker
	/// on shared Postgres databases.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub shared_storage_limit_mib: Option<u64>,
	/// Optional additional shared Postgres shards (`shared-2`, …, `shared-N`)
	/// in the same `namespace` for horizontally scaling shared tenant
	/// databases.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub shards: Vec<PostgresShard>,
}

impl ClusterPostgres {
	/// The host app processes connect to for shared databases: the `PgBouncer`
	/// pooler when configured, or the direct Postgres Service otherwise.
	#[must_use]
	pub fn app_host(&self) -> &str {
		self.pooler_host.as_deref().unwrap_or(&self.host)
	}

	/// The port app processes connect to for shared databases: `pooler_port`
	/// when `pooler_host` is configured, defaulting to `port`.
	#[must_use]
	pub const fn app_port(&self) -> u16 {
		if self.pooler_host.is_some() {
			match self.pooler_port {
				Some(port) => port,
				None => self.port,
			}
		} else {
			self.port
		}
	}

	/// A pooler port to open in the network policy when it differs from `port`.
	#[must_use]
	pub const fn distinct_pooler_port(&self) -> Option<u16> {
		if self.pooler_host.is_some()
			&& let Some(pooler_port) = self.pooler_port
			&& pooler_port != self.port
		{
			return Some(pooler_port);
		}

		None
	}

	/// Resolves `shard` to its concrete host/port/pooler settings. `None` or
	/// `Some("shared")` resolves to the primary server; any other name looks up
	/// [`Self::shards`], returning `None` if that shard is not configured.
	#[must_use]
	pub fn resolve_shard(&self, shard: Option<&str>) -> Option<ResolvedPostgres<'_>> {
		match shard {
			None | Some("shared") => Some(ResolvedPostgres {
				shard: None,
				namespace: &self.namespace,
				host: &self.host,
				port: self.port,
				tls: self.tls,
				pooler_host: self.pooler_host.as_deref(),
				pooler_port: self.pooler_port,
			}),
			Some(name) => self
				.shards
				.iter()
				.find(|entry| entry.name == name)
				.map(|entry| ResolvedPostgres {
					shard: Some(entry.name.as_str()),
					namespace: &self.namespace,
					host: &entry.host,
					port: entry.port,
					tls: self.tls,
					pooler_host: entry.pooler_host.as_deref(),
					pooler_port: entry.pooler_port,
				}),
		}
	}

	/// Deterministically assigns a new shared database for `environment` across
	/// the primary server (`None`) and [`Self::shards`] (`Some(shard_name)`).
	/// Returns `None` whenever no additional shards are configured.
	#[must_use]
	pub fn pick_shard(&self, environment: Uuid) -> Option<&str> {
		if self.shards.is_empty() {
			return None;
		}

		use sha2::Digest as _;
		let digest = sha2::Sha256::digest(environment.as_bytes());
		let hash = u64::from_be_bytes([
			digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
		]);
		let total = 1_u64.saturating_add(self.shards.len() as u64);
		let bucket = usize::try_from(hash % total).unwrap_or(0);

		if bucket == 0 {
			None
		} else {
			self.shards.get(bucket - 1).map(|shard| shard.name.as_str())
		}
	}
}

/// A cluster environments run on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClusterSummary {
	pub id: Uuid,
	pub name: String,
	pub region: String,
	pub facts: ClusterFacts,
	/// Whatever the operator wrote about its capacity.
	pub capacity_notes: String,
	/// How many environments are placed on it.
	pub environments: u64,
	pub created_at: Timestamp,
}

/// Where a job is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, leptoskit_db::Enum)]
pub enum JobState {
	/// Waiting for a worker.
	#[db(rename = "queued")]
	Queued,
	/// A worker holds it.
	#[db(rename = "leased")]
	Leased,
	/// Its worker went quiet, and what it did is unknown until it is
	/// reconciled.
	#[db(rename = "unknown")]
	Unknown,
	/// It finished, and its outcome is recorded.
	#[db(rename = "done")]
	Done,
	/// It was given up on: cancelled, retried too often, or its environment
	/// was deleted.
	#[db(rename = "abandoned")]
	Abandoned,
}

/// A job, as operators see it. Never its payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct JobSummary {
	pub id: Uuid,
	pub kind: JobKind,
	pub state: JobState,
	pub attempt: u32,
	/// The deployment it is for.
	pub deployment: Option<DeploymentRef>,
	/// The worker that holds or last held it.
	pub worker: Option<Uuid>,
	pub lease_expires_at: Option<Timestamp>,
	/// Why its worker said it failed, for a removal that failed: it stays
	/// unknown until an operator reconciles it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub failure: Option<String>,
	pub created_at: Timestamp,
	pub updated_at: Timestamp,
}

/// A pairing code, shown this once. Its `Debug` never shows the code.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IssuedPairing {
	/// `lkp_…`: give it to the worker, which pairs with it once.
	pub code: String,
	pub role: WorkerRole,
	/// The organisation whose jobs the worker will take, or `None` for the
	/// shared pool.
	pub organization: Option<String>,
	pub cluster: Option<String>,
	pub expires_at: Timestamp,
}

impl std::fmt::Debug for IssuedPairing {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("IssuedPairing")
			.field("code", &"[redacted]")
			.field("role", &self.role)
			.field("expires_at", &self.expires_at)
			.finish_non_exhaustive()
	}
}

/// What an operator found running, for a job whose worker went quiet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "found", rename_all = "snake_case")]
pub enum Reconciliation {
	/// The cluster runs what the job asked for: a release is live, an
	/// environment is gone.
	Applied,
	/// It doesn't: the previous release serves, or the environment is still
	/// there. A release fails with `interrupted`; a removal is queued again.
	NotApplied { detail: String },
}

/// Every cluster, oldest first.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::query]
pub async fn clusters(cx: &rpc::QueryCx) -> rpc::Result<Vec<ClusterSummary>> {
	crate::server::operator::clusters(cx).await
}

/// Registers a cluster in a region, for environments there to be placed
/// on. Its cluster worker pairs with a code issued for it.
///
/// # Arguments
///
/// - `name`: a slug, unique across the cloud, such as `eu-central-1`.
/// - `region`: such as `eu-central`.
///
/// # Errors
///
/// `Conflict` (`name_taken`) for a name a cluster has.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::mutation]
pub async fn register_cluster(
	cx: &rpc::MutationCx,
	name: String,
	region: String,
	#[serde(default)] facts: ClusterFacts,
	#[serde(default)] capacity_notes: String,
) -> rpc::Result<ClusterSummary> {
	crate::server::operator::register_cluster(cx, name, region, facts, capacity_notes).await
}

/// Replaces what the control plane knows about a cluster's setup. It reaches
/// the releases planned from then on: nothing running changes.
///
/// # Errors
///
/// `NotFound` (`cluster_not_found`); `Invalid` (`invalid_facts`); `Conflict`
/// (`cluster_has_databases`) for facts without the shared Postgres server
/// while environments keep a database on it.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::mutation]
pub async fn set_cluster_facts(
	cx: &rpc::MutationCx,
	name: String,
	facts: ClusterFacts,
) -> rpc::Result<ClusterSummary> {
	crate::server::operator::set_cluster_facts(cx, name, facts).await
}

/// Every worker, newest first, revoked ones included.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::query]
pub async fn workers(cx: &rpc::QueryCx) -> rpc::Result<Vec<WorkerSummary>> {
	crate::server::operator::workers(cx).await
}

/// Jobs, newest first: those in `state`, or those not done.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::query]
pub async fn jobs(
	cx: &rpc::QueryCx,
	#[serde(default)] state: Option<JobState>,
) -> rpc::Result<Vec<JobSummary>> {
	crate::server::operator::jobs(cx, state).await
}

/// Issues a pairing code for one worker: a build worker for the shared pool
/// or one organisation, or the cluster worker of one cluster. It works once,
/// for ten minutes. A sharded notifications hub pairs one worker per shard
/// with one code, so its code may ask for `uses`, up to 64.
///
/// It is an action, so the code is never kept, not even as the answer to a
/// repeated request.
///
/// # Errors
///
/// `Invalid` (`invalid_pairing`) for a cluster worker without a cluster, or
/// a build worker with one; `NotFound` for an organisation or cluster that
/// doesn't exist.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::action]
pub async fn issue_pairing(
	cx: &rpc::ActionCx,
	role: WorkerRole,
	#[serde(default)] organization: Option<String>,
	#[serde(default)] cluster: Option<String>,
	#[serde(default)] uses: Option<u32>,
) -> rpc::Result<IssuedPairing> {
	crate::server::operator::issue_pairing(cx, role, organization, cluster, uses).await
}

/// Revokes a worker: its key stops working at once, a build it held runs
/// again elsewhere, and a release it held becomes unknown.
///
/// # Errors
///
/// `NotFound` (`worker_not_found`) for a worker that doesn't exist or is
/// already revoked.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::mutation]
pub async fn revoke_worker(cx: &rpc::MutationCx, worker: Uuid) -> rpc::Result<WorkerSummary> {
	Box::pin(crate::server::operator::revoke_worker(cx, worker)).await
}

/// Settles a job whose worker went quiet, from what the operator found the
/// cluster running.
///
/// # Errors
///
/// `NotFound` (`job_not_found`); `Conflict` (`not_unknown`) for a job whose
/// outcome is known.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::mutation]
pub async fn reconcile(
	cx: &rpc::MutationCx,
	job: Uuid,
	found: Reconciliation,
) -> rpc::Result<JobSummary> {
	Box::pin(crate::server::operator::reconcile(cx, job, found)).await
}

/// What every cloud invite code starts with.
pub const INVITE_CODE_PREFIX: &str = "lki_";

/// How many lower-case hex characters a cloud invite code's lookup prefix has.
pub const INVITE_LOOKUP_LEN: usize = 8;

/// How many lower-case hex characters a cloud invite code's secret part has:
/// 16 random bytes (128 bits).
pub const INVITE_SECRET_LEN: usize = 32;

/// The most uses one cohort invite code may allow.
pub const MAX_INVITE_USES: u32 = 10_000;

/// The longest expiry in days an operator may set on a cloud invite.
pub const MAX_INVITE_DAYS: u32 = 3_650;

/// The longest note an operator may attach to a cloud invite.
pub const MAX_INVITE_NOTE_LEN: usize = 200;

/// A cloud invite code, split into its lookup prefix and secret part.
/// Its `Debug` never shows the secret.
#[derive(Clone, PartialEq, Eq)]
pub struct CloudInviteCode<'a> {
	/// The eight lower-case hex characters after `lki_`.
	pub lookup: &'a str,
	/// The 32 lower-case hex characters after the second underscore.
	pub secret: &'a str,
}

impl<'a> CloudInviteCode<'a> {
	/// Splits `value`, or returns `None` when it isn't shaped like a cloud
	/// invite code (`lki_<8hex>_<32hex>`).
	#[must_use]
	pub fn parse(value: &'a str) -> Option<Self> {
		let rest = value.strip_prefix(INVITE_CODE_PREFIX)?;
		let (lookup, secret) = rest.split_once('_')?;
		(is_lower_hex(lookup, INVITE_LOOKUP_LEN) && is_lower_hex(secret, INVITE_SECRET_LEN))
			.then_some(Self { lookup, secret })
	}
}

impl std::fmt::Debug for CloudInviteCode<'_> {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("CloudInviteCode")
			.field("lookup", &self.lookup)
			.field("secret", &"[redacted]")
			.finish()
	}
}

fn is_lower_hex(part: &str, len: usize) -> bool {
	part.len() == len
		&& part
			.bytes()
			.all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// A cloud invite, as operators see it. Never its secret code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CloudInviteSummary {
	pub id: Uuid,
	/// The non-secret lookup prefix, `lki_<prefix>_…`.
	pub prefix: String,
	/// Optional lowercased email address this invite is restricted to.
	pub email: Option<String>,
	pub note: String,
	pub max_uses: u32,
	pub uses: u32,
	pub expires_at: Option<Timestamp>,
	pub revoked_at: Option<Timestamp>,
	pub issued_by: Uuid,
	pub created_at: Timestamp,
	/// The plan a redeemer's personal organisation is granted, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub plan: Option<String>,
	/// How many days that grant runs; with a plan and no days, it runs
	/// until revoked.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub plan_days: Option<u32>,
}

/// A newly issued cloud invite and its code, shown this once. Its `Debug`
/// never shows `code`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IssuedCloudInvite {
	pub invite: CloudInviteSummary,
	/// The full invite code, `lki_<prefix>_<secret>`. Keep it: the cloud
	/// cannot show it again.
	pub code: String,
}

impl std::fmt::Debug for IssuedCloudInvite {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("IssuedCloudInvite")
			.field("invite", &self.invite)
			.field("code", &"[redacted]")
			.finish()
	}
}

/// Issues a cloud invite code that admits accounts when the cloud runs in
/// invite-only mode. Shown once; only the hash of its secret part is kept.
///
/// With `plan`, redeeming it also grants the redeemer's personal
/// organisation that plan, for `plan_days` days or, without them, until
/// revoked. The grant replaces a trial or an expired unswept grant, never
/// replaces a live operator or invite grant, and is never applied over a
/// running subscription: an already-admitted caller in that state is refused
/// with `Conflict` (`plan_not_applied`) without consuming a use.
///
/// It is an action so the code is never kept, even as a receipt.
///
/// # Errors
///
/// `Invalid` for a malformed email, over-long note, `max_uses` outside
/// `1..=10_000`, `expires_in_days` outside `1..=3_650`, `plan_days` outside
/// `1..=3_650` or without a `plan` (`invalid_days`); `NotFound`
/// (`plan_not_found`) for a plan the catalogue doesn't have; `Conflict`
/// (`unpriced`) for a plan on a cloud without a catalogue.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::action]
pub async fn issue_cloud_invite(
	cx: &rpc::ActionCx,
	#[serde(default)] email: Option<String>,
	#[serde(default)] note: String,
	#[serde(default)] max_uses: Option<u32>,
	#[serde(default)] expires_in_days: Option<u32>,
	#[serde(default)] plan: Option<String>,
	#[serde(default)] plan_days: Option<u32>,
) -> rpc::Result<IssuedCloudInvite> {
	crate::server::operator::issue_cloud_invite(
		cx,
		email,
		note,
		max_uses,
		expires_in_days,
		plan,
		plan_days,
	)
	.await
}

/// Every cloud invite, newest first, revoked and expired ones included.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::query]
pub async fn cloud_invites(cx: &rpc::QueryCx) -> rpc::Result<Vec<CloudInviteSummary>> {
	crate::server::operator::cloud_invites(cx).await
}

/// Revokes a cloud invite: its code stops working at once.
///
/// # Errors
///
/// `NotFound` (`invite_not_found`) for an invite that doesn't exist or is
/// already revoked.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::mutation]
pub async fn revoke_cloud_invite(
	cx: &rpc::MutationCx,
	invite: Uuid,
) -> rpc::Result<CloudInviteSummary> {
	crate::server::operator::revoke_cloud_invite(cx, invite).await
}

/// The longest a plan grant may run, in days.
pub const MAX_GRANT_DAYS: u32 = 3_650;

/// The longest note an operator may attach to a plan grant.
pub const MAX_GRANT_NOTE_LEN: usize = 200;

/// A plan an organisation is on without payment, as operators see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanGrantSummary {
	pub id: Uuid,
	/// The organisation's slug.
	pub organization: String,
	/// The plan granted, such as `pro`.
	pub plan: String,
	/// When it ends, or `None` when it runs until revoked.
	pub expires_at: Option<Timestamp>,
	/// Whether it is the trial every new personal organisation gets.
	pub trial: bool,
	pub note: String,
	/// The operator who granted it, or who issued the invite it came with.
	pub granted_by: Option<Uuid>,
	/// The invite it came with.
	pub invite: Option<Uuid>,
	pub created_at: Timestamp,
}

/// Puts `organization` on `plan` without payment, for `days` days or, with
/// none, until revoked. It replaces any grant the organisation has, and
/// while it lasts it decides the plan above any subscription; when it ends
/// the organisation goes back to the plan its subscription pays for, or to
/// the plan everyone starts on.
///
/// On a plan with a monthly price, an organisation with no running
/// subscription stops at what the plan includes: nobody pays for more. A
/// plan priced by agreement (no monthly price) keeps the catalogue's own
/// limits and cap, so an operator who wants no limits defines such a plan
/// and grants it.
///
/// # Errors
///
/// `NotFound` (`organization_not_found`, `plan_not_found`); `Conflict`
/// (`unpriced`) on a cloud without a catalogue; `Invalid` (`invalid_days`,
/// `invalid_note`).
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::mutation]
pub async fn grant_plan(
	cx: &rpc::MutationCx,
	organization: String,
	plan: String,
	#[serde(default)] days: Option<u32>,
	#[serde(default)] note: String,
) -> rpc::Result<PlanGrantSummary> {
	crate::server::plans::grant_plan(cx, &organization, &plan, days, note).await
}

/// Ends `organization`'s plan grant now, and puts it back on the plan its
/// subscription pays for, or on the plan everyone starts on.
///
/// # Errors
///
/// `NotFound` (`organization_not_found`, `grant_not_found`).
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::mutation]
pub async fn revoke_plan_grant(
	cx: &rpc::MutationCx,
	organization: String,
) -> rpc::Result<PlanGrantSummary> {
	crate::server::plans::revoke_plan_grant(cx, &organization).await
}

/// Every plan grant, the soonest to end first and those without an end
/// last. A grant whose end has passed is listed until the next sweep ends
/// it.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::query]
pub async fn plan_grants(cx: &rpc::QueryCx) -> rpc::Result<Vec<PlanGrantSummary>> {
	crate::server::plans::plan_grants(cx).await
}

/// Someone on the waitlist.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WaitlistEntrySummary {
	pub id: Uuid,
	pub account: Uuid,
	/// The verified address they joined with, where the admission is
	/// mailed.
	pub email: String,
	pub joined_at: Timestamp,
	/// When they were let in; `None` while they wait.
	pub admitted_at: Option<Timestamp>,
	/// The operator who let them in; `None` while they wait, or when they
	/// came in another way, by an invite or an organisation's invitation.
	pub admitted_by: Option<Uuid>,
	/// In `admit_from_waitlist`'s answer only: what letting them in left
	/// undone. `None` when it did everything asked.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub skipped: Option<AdmissionSkipped>,
}

/// What letting someone in from the waitlist left undone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum AdmissionSkipped {
	/// They were in already, another way: the entry is marked, nothing is
	/// granted, and nobody is mailed.
	AlreadyIn,
	/// They are let in and mailed, but their organisation keeps
	/// `current_plan`, from a live grant or a running subscription, instead
	/// of the plan named.
	PlanKept { current_plan: String },
}

/// Everyone on the waitlist, oldest first, those let in included.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::query]
pub async fn waitlist(cx: &rpc::QueryCx) -> rpc::Result<Vec<WaitlistEntrySummary>> {
	crate::server::waitlist::waitlist(cx).await
}

/// Lets someone on the waitlist in: admits their account, makes their
/// personal organisation on `plan` for `days` (or until revoked) when one
/// is named, else on the trial, and mails them. Someone in already, another
/// way, has their entry marked and nothing else; a named plan never
/// replaces a live grant from an operator or an invite, or a running
/// subscription. The answer's `skipped` says when either happened.
///
/// # Errors
///
/// `NotFound` (`entry_not_found`, `plan_not_found`); `Conflict`
/// (`already_admitted`, or `unpriced` without a catalogue); `Invalid`
/// (`invalid_days`, also for `days` without a `plan`).
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::mutation]
pub async fn admit_from_waitlist(
	cx: &rpc::MutationCx,
	entry: Uuid,
	plan: Option<String>,
	days: Option<u32>,
) -> rpc::Result<WaitlistEntrySummary> {
	Box::pin(crate::server::waitlist::admit_from_waitlist(
		cx, entry, plan, days,
	))
	.await
}

/// A Solana-billed organisation whose on-chain `SubscriptionDelegation` is due
/// for a recurring pull or has pending metered overage minor units.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CollectibleSolanaSubscription {
	/// Last ledger receipt observed when quoting this transfer.
	#[serde(default)]
	pub previous_receipt: Option<Uuid>,
	pub organization_id: Uuid,
	pub organization_slug: String,
	pub plan_slug: String,
	/// Base58 subscriber wallet address.
	pub subscriber: String,
	/// Base58 on-chain `Plan` PDA.
	pub plan_pda: String,
	/// Base58 on-chain `SubscriptionDelegation` PDA.
	pub delegation_pda: String,
	/// Base58 on-chain `SubscriptionAuthority` PDA.
	pub authority_pda: String,
	/// Base58 subscriber associated token account.
	pub subscriber_ata: String,
	/// Base58 SPL token mint (for example USDC).
	pub mint: String,
	/// Base58 treasury owner address (first configured plan destination or
	/// merchant owner).
	pub treasury: String,
	/// Base58 treasury associated token account receiving
	/// `TransferSubscription` transfers.
	pub treasury_ata: String,
	/// Base58 Subscriptions program ID.
	pub program_id: String,
	/// Base58 SPL Token or Token-2022 program ID.
	pub token_program: String,
	/// Sanitized public Solana JSON-RPC endpoint URL.
	pub rpc_url: String,
	/// Cluster label such as `mainnet-beta`, `devnet`, or `localnet`.
	pub cluster: String,
	/// Exact conversion and catalogue terms used for this quote.
	pub currency: String,
	pub atomic_per_minor: std::num::NonZeroU64,
	pub monthly_minor: u64,
	pub period_start: i64,
	/// Identifies this subscriber authorization on chain.
	pub init_id: i64,
	/// On-chain amount already pulled when the quote was prepared.
	pub pulled_atomic: u64,
	/// Amounts settled through this ledger in the same delegation window.
	pub settled_atomic: u64,
	pub settled_base_minor: u64,
	pub period_allowance_atomic: u64,
	pub authorized_pullers: Vec<String>,
	/// Unpaid catalogue base, in token atomic units.
	pub base_amount_atomic: u64,
	/// Uncollected metered usage in catalogue minor units.
	pub overage_amount_minor: u64,
	/// Largest transferable amount after applying all on-chain limits.
	pub total_due_atomic: u64,
	/// Effective monthly spend cap in minor units, when priced.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub spend_cap_minor: Option<u64>,
	/// Timestamp when the next (or currently due) recurring pull is eligible.
	pub next_pull_at: Timestamp,
	/// Current UTC billing period (`YYYY-MM`).
	pub billing_period: String,
	/// Timestamp of the last recorded collection for this organisation, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub last_pulled_at: Option<Timestamp>,
}

impl CollectibleSolanaSubscription {
	/// Binds the operator's signed intent to the price and destination it
	/// inspected.
	pub fn fingerprint(&self) -> Result<String, serde_json::Error> {
		use sha2::Digest as _;
		let serialized = serde_json::to_vec(self)?;
		Ok(leptoskit_db::base58::encode(&sha2::Sha256::digest(
			serialized,
		)))
	}

	/// Allocate base first. Metered usage is collected only in whole
	/// catalogue minor units so the ledger can represent the payment exactly.
	pub fn allocate(&self, atomic_limit: u64) -> (u64, u64) {
		let limit = atomic_limit.min(self.total_due_atomic);
		let available = limit - limit % self.atomic_per_minor;
		let base = available.min(self.base_amount_atomic);
		let overage = ((available - base) / self.atomic_per_minor)
			.min(self.overage_amount_minor)
			.min(self.spend_cap_minor.unwrap_or(u64::MAX));
		(base + overage * self.atomic_per_minor.get(), overage)
	}
}

/// Immutable server-verified quote and signed intent for one broadcast.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReservedSolanaCollection {
	pub intent: SolanaCollectionAttempt,
	pub quote: Box<CollectibleSolanaSubscription>,
}

/// A transfer signed locally by the operator and reserved before broadcast.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SolanaCollectionAttempt {
	pub billing_period: String,
	pub tx_signature: String,
	pub blockhash: String,
	pub amount_atomic: u64,
	pub overage_minor: u64,
}

/// Reserves the sole in-flight transfer for this organization, named by the
/// `organization_id` of the quote the operator signed for: the collection
/// is reserved and recorded against that ID, never a slug looked up again.
///
/// # Errors
///
/// `NotFound` (`organization_not_found`); a conflict for an outstanding
/// attempt or superseded quote.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::action]
pub async fn reserve_solana_collection(
	cx: &rpc::ActionCx,
	organization_id: Uuid,
	attempt: SolanaCollectionAttempt,
	quote_fingerprint: String,
) -> rpc::Result<()> {
	crate::server::operator::reserve_collection(cx, organization_id, attempt, quote_fingerprint)
		.await
}

/// Reconciles previous attempts before an operator signs another transfer.
///
/// # Errors
///
/// Returns an error if the configured RPC cannot establish finality.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::action]
pub async fn reconcile_solana_collections(
	cx: &rpc::ActionCx,
	organization: Option<String>,
) -> rpc::Result<()> {
	crate::server::operator::reconcile_collections(cx, organization).await
}

/// Receipt returned by [`record_solana_collection`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordedSolanaCollection {
	pub organization_id: Uuid,
	pub organization_slug: String,
	pub billing_period: String,
	pub tx_signature: String,
	pub amount_atomic: u64,
	pub overage_amount_minor: u64,
	/// True when this globally unique transaction signature was first recorded.
	pub recorded: bool,
	/// Timestamp when this collection was recorded.
	pub collected_at: Timestamp,
	/// Whether the follow-up on-chain subscription sync succeeded.
	pub synced: bool,
}

/// Lists active and past-due Solana-billed organisations whose on-chain
/// `SubscriptionDelegation` is due for a recurring pull or has pending metered
/// overage minor units.
///
/// Operators only; never holds or uses a puller private key on the control
/// plane.
///
/// # Errors
///
/// `NotFound` (`organization_not_found`) when `organization` is given and does
/// not exist; `Conflict` (`payments_unavailable` / `solana_rpc_error`) when
/// live Solana RPC inspection fails.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::action]
pub async fn solana_collectible_subscriptions(
	cx: &rpc::ActionCx,
	#[serde(default)] organization: Option<String>,
) -> rpc::Result<Vec<CollectibleSolanaSubscription>> {
	let organization = match organization {
		Some(slug) => crate::server::operator::Collectible::Slug(slug),
		None => crate::server::operator::Collectible::All,
	};

	crate::server::operator::solana_collectible_subscriptions(cx, organization).await
}

/// Verifies the finalized transfer and token balance changes. Each signature
/// settles one organization, named by the `organization_id` it was reserved
/// for, month and allocation. An exact replay returns
/// its original receipt. A new collection updates usage exports and the audit
/// log before synchronizing the subscription with the chain.
///
/// # Errors
///
/// `NotFound` (`organization_not_found`); `Invalid` (`invalid_period`,
/// `invalid_tx_signature`, `invalid_amount`); `Conflict`
/// (`payments_unavailable`, `no_solana_subscription`).
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::action]
pub async fn record_solana_collection(
	cx: &rpc::ActionCx,
	organization_id: Uuid,
	billing_period: String,
	tx_signature: String,
	amount_atomic: u64,
	#[serde(default)] overage_amount_minor: u64,
) -> rpc::Result<RecordedSolanaCollection> {
	crate::server::operator::record_solana_collection(
		cx,
		organization_id,
		billing_period,
		tx_signature,
		amount_atomic,
		overage_amount_minor,
	)
	.await
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn cloud_invite_code_parses_and_redacts_secret_in_debug() {
		let lookup = "0123abcd";
		let secret = "e".repeat(INVITE_SECRET_LEN);
		let code = format!("{INVITE_CODE_PREFIX}{lookup}_{secret}");
		let parsed = CloudInviteCode::parse(&code).expect("valid invite code");
		assert_eq!(parsed.lookup, lookup);
		assert_eq!(parsed.secret, secret);
		assert!(!format!("{parsed:?}").contains(&secret));

		for bad in [
			format!("lkc_{lookup}_{secret}"),
			format!("lki_{lookup}{secret}"),
			format!("lki_0123ABCD_{secret}"),
			format!("lki_{lookup}_{secret}0"),
			format!("lki_0123456_{secret}"),
		] {
			assert!(CloudInviteCode::parse(&bad).is_none(), "{bad}");
		}
	}
}

/// A plan ceiling can be inherited, removed, or replaced (including with zero).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ceiling<T> {
	#[default]
	Inherit,
	Unlimited,
	Set(T),
}

impl<T> Ceiling<T> {
	/// Resolve an exception against the current plan, including after plan changes.
	pub fn resolve(self, plan: Option<T>) -> Option<T> {
		match self {
			Self::Inherit => plan,
			Self::Unlimited => None,
			Self::Set(value) => Some(value),
		}
	}
}

/// Resource exceptions for one organisation. Unspecified fields follow its plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LimitOverrides {
	/// Only on a personal organisation, for its owner's unpaid organisations.
	pub organizations: Ceiling<u64>,
	pub projects: Ceiling<u64>,
	pub custom_domains: Ceiling<u64>,
	pub max_size: Ceiling<crate::size::Size>,
	pub max_replicas: Ceiling<u32>,
	pub require_sleep: Option<bool>,
}

impl LimitOverrides {
	/// Apply only the operator's explicit choices.
	#[must_use]
	pub fn apply(self, base: crate::pricing::Limits) -> crate::pricing::Limits {
		crate::pricing::Limits {
			organizations: self.organizations.resolve(base.organizations),
			projects: self.projects.resolve(base.projects),
			custom_domains: self.custom_domains.resolve(base.custom_domains),
			max_size: self.max_size.resolve(base.max_size),
			max_replicas: self.max_replicas.resolve(base.max_replicas),
			require_sleep: self.require_sleep.unwrap_or(base.require_sleep),
		}
	}
}

/// The complete editable catalogue, or no catalogue in unpriced development mode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogueSettings {
	/// Absent when following the deployment file.
	pub revision: Option<Uuid>,
	pub json: Option<String>,
}

/// Read this deployment's active pricing and limits.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::query]
pub async fn operator_catalogue(cx: &rpc::QueryCx) -> rpc::Result<CatalogueSettings> {
	crate::server::pricing::catalogue(cx).await
}

/// Save a validated catalogue or restore the deployment file by sending null.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::mutation]
pub async fn set_price_catalogue(
	cx: &rpc::MutationCx,
	revision: Option<Uuid>,
	json: Option<String>,
) -> rpc::Result<CatalogueSettings> {
	crate::server::pricing::replace(cx, revision, json).await
}

/// The limits in force for one organisation, including its exceptions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OrganizationLimitSummary {
	pub id: Uuid,
	pub organization: String,
	pub personal: bool,
	pub plan: String,
	pub overrides: LimitOverrides,
	pub effective: crate::billing::PlanLimits,
}

/// Look up an organisation by slug before editing its exceptions.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::query]
pub async fn organization_limits(
	cx: &rpc::QueryCx,
	organization: String,
) -> rpc::Result<OrganizationLimitSummary> {
	crate::server::pricing::lookup(cx, &organization).await
}

/// Replace the exceptions for this organisation. An empty set restores the plan.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "operator")]
#[rpc::mutation]
pub async fn set_organization_limits(
	cx: &rpc::MutationCx,
	id: Uuid,
	previous: LimitOverrides,
	overrides: LimitOverrides,
) -> rpc::Result<OrganizationLimitSummary> {
	crate::server::pricing::set_limits(cx, id, previous, overrides).await
}
