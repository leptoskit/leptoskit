//! The control plane's tables: what it keeps about each organisation
//! beside auth's own rows for it, its members, and its invitations; API
//! tokens, projects and who has a role on one, environments, operators,
//! and the audit log; source archives, deployments and their events,
//! clusters and where environments are placed on them, workers and their
//! pairing codes, jobs, log chunks, and what clusters report; variables,
//! secrets and the keys they are sealed with, and the leases that say where
//! a secret's value went; managed databases and the backups taken of them;
//! what each organisation used each month, and its spend cap; the plans
//! granted to organisations without payment; and logos and pictures.
//!
//! Every key is a UUID v7, so rows order by creation. People are
//! `Id<Account>`s from `leptoskit_auth`, stored without a foreign key: a
//! token or an audit entry outlives nothing it shouldn't when an account
//! goes, because every check reads the membership again, and the audit log
//! must keep naming who did what after they've left. Auth's memberships go
//! with their account, once the cloud's `OnDeleteAccount` has dealt with its
//! organisations.
//!
//! None of these tables is `public`: clients never read them directly, only
//! through the operations, which decide who sees which rows.

// Tables are server-only; client types are plain serde types and operations
// never return rows.
use leptoskit_auth::Account;
use leptoskit_auth::Invitation;
use leptoskit_auth::Membership;
use leptoskit_auth::Organization;
use leptoskit_db::Id;
use leptoskit_db::Json;
use leptoskit_db::Timestamp;
use leptoskit_db::table;

use crate::access::ProjectRole;
use crate::access::TokenScope;
use crate::databases::BackupKind;
use crate::databases::BackupState;
use crate::deployment::DeploymentState;
use crate::deployment::Source;
use crate::deployments::DeployConfig;
use crate::deployments::EventKind;
use crate::deployments::Line;
use crate::deployments::Signer;
use crate::operator::ClusterFacts;
use crate::operator::JobState;
use crate::projects::EnvironmentKind;
use crate::projects::EnvironmentScale;
use crate::release::Plan;
use crate::workers::BuildServerOutput;
use crate::workers::JobKind;
use crate::workers::JobOutcome;
use crate::workers::MigrationFingerprint;
use crate::workers::WorkerRole;

/// What the cloud keeps about an organisation beside auth's own row, which
/// holds its slug, its name, and who is in it with what role: the plan
/// it's on, and whose personal organisation it is. Each person has one
/// personal organisation, made the first time they use the cloud, and may
/// make or join others. It shares its organisation's ID.
#[cfg_attr(feature = "server", derive(Clone))]
#[table(name = "tenants")]
pub struct Tenant {
	/// The organisation's ID in `auth.organizations`.
	#[db(on_delete = cascade)]
	pub id: Id<Organization>,
	/// The plan it is on, such as `hobby`: an identifier billing reads,
	/// never a price.
	#[db(min_len = 1, max_len = 40)]
	pub plan: String,
	/// Operator exceptions to the current plan's resource limits.
	pub limit_overrides: Option<Json<crate::operator::LimitOverrides>>,
	/// The person whose personal organisation this is. Unique, so a person
	/// has at most one, however many first requests race to make it.
	#[db(unique, no_foreign_key)]
	pub personal_owner: Option<Id<Account>>,
	/// Who made it.
	#[db(no_foreign_key)]
	pub created_by: Id<Account>,
}

/// The operator's catalogue, when it replaces the deployment defaults.
/// Replacing the singleton gives it a new ID for optimistic concurrency.
#[table(name = "price_catalogues")]
pub struct PriceCatalogue {
	pub id: Id<Self>,
	#[db(unique)]
	pub slot: i32,
	pub catalogue: Json<crate::pricing::Catalogue>,
}

/// An API token, `lkc_<prefix>_<secret>`. The prefix finds the row; only
/// the SHA-256 of the secret is kept, and the whole value is shown once,
/// when it is made.
#[table(name = "api_tokens", index(organization_id))]
pub struct ApiToken {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// The one project it may touch, when it is bound to one.
	#[db(on_delete = cascade)]
	pub project_id: Option<Id<Project>>,
	/// The one environment it may touch, when it is bound to one (required for
	/// `test_data` and `test_canary` tokens).
	#[db(on_delete = cascade)]
	pub environment_id: Option<Id<Environment>>,
	#[db(min_len = 1, max_len = 64)]
	pub name: String,
	pub scopes: Json<Vec<TokenScope>>,
	/// The non-secret part of the value, which finds the row.
	#[db(unique, min_len = 12, max_len = 12)]
	pub prefix: String,
	/// SHA-256 of the secret part.
	#[db(secret)]
	pub secret_hash: Vec<u8>,
	pub expires_at: Timestamp,
	/// When it last authenticated a request, to within a few minutes.
	pub last_used_at: Option<Timestamp>,
	pub revoked_at: Option<Timestamp>,
	/// The person it acts for: it never does more than their current role
	/// allows.
	#[db(no_foreign_key)]
	pub created_by: Id<Account>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A project: one app, deployed to one or more environments.
#[table(name = "projects", unique(organization_id, slug))]
pub struct Project {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// Unique within its organisation.
	#[db(min_len = 3, max_len = 40)]
	pub slug: String,
	#[db(min_len = 1, max_len = 100)]
	pub name: String,
	#[db(min_len = 2, max_len = 32)]
	pub region: String,
	/// The targets `lk cloud launch` found, such as `server` or `ios`.
	pub detected_targets: Json<Vec<String>>,
	/// The variable names `lk cloud launch` noticed in `.env`, never their
	/// values.
	pub detected_variables: Json<Vec<String>>,
	/// The organisation it was made in, once it has moved to another
	/// ([`made_in`](Self::made_in)). It may be gone since.
	#[db(no_foreign_key)]
	pub home_id: Option<Id<Organization>>,
	/// Someone took its logo away, so a deploy doesn't offer the app's icon
	/// in its place ([`crate::projects::suggest_project_picture`]). Setting
	/// a logo clears it.
	#[db(default = false)]
	pub picture_removed: bool,
	/// Show both choices on until the owner decides. Never grants collection.
	#[db(default = false)]
	pub collection_pending: bool,
	#[db(default = false)]
	pub collect_analytics: bool,
	#[db(default = false)]
	pub collect_crashes: bool,
	#[db(default = 90)]
	pub analytics_retention_days: i32,
	#[db(default = 0)]
	pub collection_revision: i64,
	#[db(created_at)]
	pub created_at: Timestamp,
}

impl Project {
	/// The organisation it was made in, wherever it is now. A cluster finds
	/// each environment by an ID made from this one, so what runs stays
	/// where it is when the project moves to another organisation.
	pub(crate) fn made_in(&self) -> Id<Organization> {
		self.home_id.unwrap_or(self.organization_id)
	}
}

/// Someone's role on one project, beside their role in its organisation:
/// the stronger of the two decides what they may do there. It belongs to
/// their membership, so it goes however they leave the organisation, and
/// coming back starts without it.
#[table(
	name = "project_access",
	unique(membership_id, project_id),
	index(project_id)
)]
pub struct ProjectAccess {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub membership_id: Id<Membership>,
	#[db(on_delete = cascade)]
	pub project_id: Id<Project>,
	pub role: ProjectRole,
	/// Who gave it.
	#[db(no_foreign_key)]
	pub granted_by: Id<Account>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// A project an invitation to its organisation comes with, and the role
/// on it: whoever accepts gets a [`ProjectAccess`] for each.
#[table(
	name = "invitation_projects",
	unique(invitation_id, project_id),
	index(project_id)
)]
pub struct InvitationProject {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub invitation_id: Id<Invitation>,
	#[db(on_delete = cascade)]
	pub project_id: Id<Project>,
	pub role: ProjectRole,
}

/// A project's logo or an organisation's, as a small square PNG
/// ([`crate::pictures`]); a personal organisation's is its person's
/// picture. Exactly one of the two subjects is set, and each has at most
/// one. Replacing one makes a row with a new ID, so a picture's address
/// never shows anything else. It goes with its subject.
#[table(
	name = "pictures",
	check(
		name = "pictures_one_subject",
		sql = "(organization_id IS NULL) <> (project_id IS NULL)"
	)
)]
pub struct Picture {
	pub id: Id<Self>,
	#[db(unique, on_delete = cascade)]
	pub organization_id: Option<Id<Organization>>,
	#[db(unique, on_delete = cascade)]
	pub project_id: Option<Id<Project>>,
	/// The PNG, checked by [`crate::pictures::check`].
	pub png: Vec<u8>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A running copy of a project, such as `production`. Its scale is stored
/// state, changed only with the revision it was read at.
#[table(name = "environments", unique(project_id, name))]
pub struct Environment {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub project_id: Id<Project>,
	/// Unique within its project.
	#[db(min_len = 3, max_len = 40)]
	pub name: String,
	pub kind: EnvironmentKind,
	pub scale: Json<EnvironmentScale>,
	/// Bumped by every write, so a change based on an older read is a
	/// conflict instead of a lost update.
	#[db(version)]
	pub revision: i64,
	/// Whether the scale was changed here since the last deployment's
	/// `leptoskit.toml`, which the next deployment should be told about.
	pub scale_differs: bool,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// Per-environment Test & Seeding MCP policy, break-glass window, and bounded
/// production Canary Mode configuration. All environments default to disabled
/// when no row exists.
#[table(name = "environment_test_policies")]
pub struct EnvironmentTestPolicy {
	pub id: Id<Self>,
	#[db(unique, on_delete = cascade)]
	pub environment_id: Id<Environment>,
	pub mode: crate::test_mcp::TestMcpMode,
	pub window_expires_at: Option<Timestamp>,
	pub allowed_domains: Json<Vec<String>>,
	pub max_active_users: i32,
	pub max_ttl_minutes: i32,
	pub allow_rpc_bridge: bool,
	#[db(max_len = 200)]
	pub reason: Option<String>,
	#[db(no_foreign_key)]
	pub updated_by: Option<Id<Account>>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// Someone who runs the cloud itself. Granted and revoked from the server's
/// command line, never through an operation.
#[table(name = "operators")]
pub struct Operator {
	pub id: Id<Self>,
	#[db(unique, no_foreign_key)]
	pub account_id: Id<Account>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// Who acted: a person, an API token, or the server's own command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, leptoskit_db::Enum)]
pub enum ActorKind {
	#[db(rename = "person")]
	Person,
	#[db(rename = "token")]
	Token,
	#[db(rename = "system")]
	System,
}

/// One thing someone did, kept forever: who, what, in which organisation
/// and project, when, and from which client. Never a secret's value: a
/// token is named by its ID and prefix, an invitation by its ID and
/// address. Nothing updates or deletes these rows.
#[table(name = "audit_log", index(organization_id, created_at))]
pub struct AuditEvent {
	pub id: Id<Self>,
	pub actor: ActorKind,
	/// The person, or the person a token acts for.
	#[db(no_foreign_key)]
	pub account_id: Option<Id<Account>>,
	#[db(no_foreign_key)]
	pub token_id: Option<Id<ApiToken>>,
	/// What happened, such as `project.create`.
	#[db(min_len = 1, max_len = 64)]
	pub action: String,
	#[db(no_foreign_key)]
	pub organization_id: Option<Id<Organization>>,
	#[db(no_foreign_key)]
	pub project_id: Option<Id<Project>>,
	/// What it happened to, such as a member's account or a token's ID.
	#[db(max_len = 400)]
	pub target: Option<String>,
	/// Where it came from: the web, the CLI, or an API token.
	#[db(min_len = 1, max_len = 300)]
	pub client: String,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A source archive an organisation uploaded, kept under
/// `sources/<organization>/<archive id>/<digest>` in the object store, a key
/// of its own so a deleted row's object is never a later row's. Unique by
/// organisation and digest: bytes are shared within an organisation, never
/// across them. Until `verified_at` is set it is an upload in progress,
/// and `expires_at` is when its upload address stops working; after, it is
/// when the archive is deleted unless a deployment uses it.
#[table(
	name = "source_archives",
	unique(organization_id, digest),
	index(expires_at)
)]
pub struct SourceArchive {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// `sha256:<hex>`.
	#[db(min_len = 71, max_len = 71)]
	pub digest: String,
	/// The size it was promised, then checked, in bytes.
	pub size: i64,
	pub verified_at: Option<Timestamp>,
	pub expires_at: Timestamp,
	#[db(no_foreign_key)]
	pub created_by: Id<Account>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// One piece of an app's image that the cloud stores itself: a layer, a
/// configuration, or a manifest, kept under `images/<organization>/<row
/// id>/<hex>` in the sources bucket, a key of its own so a deleted row's
/// object is never a later row's. Unique by project and digest: a project's
/// images share the layers they have in common, and no two projects do.
/// Until `stored_at` is set it is an upload in progress.
#[table(name = "image_objects", unique(project_id, digest), index(expires_at))]
pub struct ImageObject {
	pub id: Id<Self>,
	/// Not a foreign key, and nor is `project_id`: the row outlives them
	/// until the sweeper has deleted its object.
	#[db(no_foreign_key)]
	pub organization_id: Id<Organization>,
	#[db(no_foreign_key)]
	pub project_id: Id<Project>,
	/// `sha256:<hex>`.
	#[db(min_len = 71, max_len = 71)]
	pub digest: String,
	/// Its size in bytes, as it was promised and then checked.
	pub size: i64,
	/// What a manifest is served as. `None` for a layer or a configuration.
	#[db(min_len = 1, max_len = 255)]
	pub media_type: Option<String>,
	pub stored_at: Option<Timestamp>,
	/// When it is deleted: an upload nobody finished, or an image whose
	/// project is gone. `None` while its project may still run it.
	pub expires_at: Option<Timestamp>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A Kubernetes cluster environments run on, registered by an operator.
#[table(name = "clusters")]
pub struct Cluster {
	pub id: Id<Self>,
	/// Unique across the cloud, such as `eu-central-1`.
	#[db(unique, min_len = 3, max_len = 40)]
	pub name: String,
	#[db(min_len = 2, max_len = 32)]
	pub region: String,
	pub facts: Json<ClusterFacts>,
	#[db(max_len = 2_000)]
	pub capacity_notes: String,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// Where an environment runs: its cluster, its hostname, and the migrations
/// its database has, as far as the control plane knows. Made by its first
/// deployment.
#[table(name = "environment_placements")]
pub struct Placement {
	pub id: Id<Self>,
	/// Not a foreign key: a hostname the cluster may still route outlives
	/// its environment's row, until the cluster's worker has removed it.
	#[db(unique, no_foreign_key)]
	pub environment_id: Id<Environment>,
	pub cluster_id: Id<Cluster>,
	/// Unique across the cloud.
	#[db(unique, min_len = 3, max_len = 253)]
	pub hostname: String,
	/// Its environment is deleted while the cluster may still route its
	/// hostname. The row, and its hold on the hostname, go when the removal
	/// is reported destroyed.
	#[db(default = false)]
	pub removing: bool,
	/// The migrations the last live deployment carried, which its server
	/// applied as it started.
	pub migrations: Json<Vec<MigrationFingerprint>>,
	/// Whether a release that may have applied migrations failed or was
	/// interrupted, so the database may have more than `migrations` says.
	pub schema_uncertain: bool,
	/// Why this environment is currently suspended (`spend_cap_reached`,
	/// `plan_limit_exceeded`, `idle_hibernation`), or `None` when active.
	#[db(max_len = 64)]
	pub suspended_reason: Option<String>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// One deployment of an environment, numbered from 1 in it. Its state
/// changes only in `server::lifecycle`, each change with its event.
#[table(
	name = "deployments",
	live,
	unique(environment_id, number),
	index(organization_id, created_at),
	index(project_id, created_at)
)]
pub struct Deployment {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	#[db(on_delete = cascade)]
	pub project_id: Id<Project>,
	#[db(on_delete = cascade)]
	pub environment_id: Id<Environment>,
	pub number: i64,
	pub state: Json<DeploymentState>,
	/// The environment, while this deployment is queued, building,
	/// migrating, or rolling out: unique, so an environment has one
	/// deployment in flight, whoever races to make a second.
	#[db(unique, no_foreign_key)]
	pub in_flight_environment: Option<Id<Environment>>,
	/// The environment, while this deployment is live: unique, so an
	/// environment has one.
	#[db(unique, no_foreign_key)]
	pub live_environment: Option<Id<Environment>>,
	pub source: Json<Source>,
	/// The archive an upload source uses, kept while this deployment needs
	/// it.
	#[db(no_foreign_key)]
	pub archive_id: Option<Id<SourceArchive>>,
	/// The number of the deployment a rollback returns to.
	pub rollback_of: Option<i64>,
	pub signer: Json<Signer>,
	pub config: Json<DeployConfig>,
	pub plan: Json<Plan>,
	pub lines: Json<Vec<Line>>,
	pub fine_print: Json<Vec<String>>,
	pub cluster_id: Id<Cluster>,
	#[db(min_len = 3, max_len = 253)]
	pub hostname: String,
	/// What the build made, once it has.
	pub build: Json<Option<BuildServerOutput>>,
	/// The spec its release applies, once built.
	pub spec: Json<Option<leptoskit_cloud_runtime::ReleaseSpec>>,
	/// Whether its release's worker went quiet and what the cluster runs is
	/// unknown.
	pub unknown: bool,
	/// The number of the deployment that replaced it.
	pub superseded_by: Option<i64>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// One thing that happened to a deployment, numbered from 1.
#[table(name = "deployment_events", live, unique(deployment_id, seq))]
pub struct EventRecord {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub deployment_id: Id<Deployment>,
	pub seq: i64,
	pub event: Json<EventKind>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A worker: a build worker for the shared pool or one organisation, or a
/// cluster's worker. Its key is `lkw_<prefix>_<secret>`; only the SHA-256
/// of the secret is kept.
#[table(name = "workers")]
pub struct Worker {
	pub id: Id<Self>,
	#[db(min_len = 1, max_len = 64)]
	pub name: String,
	pub role: WorkerRole,
	/// The organisation whose jobs it takes, or `None` for the shared pool.
	#[db(on_delete = cascade)]
	pub organization_id: Option<Id<Organization>>,
	/// The cluster it applies releases to.
	pub cluster_id: Option<Id<Cluster>>,
	#[db(unique, min_len = 12, max_len = 12)]
	pub prefix: String,
	#[db(secret)]
	pub secret_hash: Vec<u8>,
	pub capabilities: Json<Vec<String>>,
	pub last_seen_at: Option<Timestamp>,
	pub revoked_at: Option<Timestamp>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A code that pairs workers, for ten minutes: one worker, unless it was
/// issued for a sharded notifications hub, which pairs one worker per shard.
/// Only its SHA-256 is kept. Expired rows are pruned by the sweeper.
#[table(name = "worker_pairings", index(expires_at))]
pub struct Pairing {
	pub id: Id<Self>,
	#[db(unique, secret)]
	pub code_hash: Vec<u8>,
	pub role: WorkerRole,
	#[db(on_delete = cascade)]
	pub organization_id: Option<Id<Organization>>,
	pub cluster_id: Option<Id<Cluster>>,
	pub expires_at: Timestamp,
	pub used_at: Option<Timestamp>,
	/// How many more workers may pair with it: `1`, except a code issued
	/// for a sharded notifications hub, which pairs one worker per shard.
	/// `0` keeps an existing row spent, as single-use codes were.
	#[db(default = 0)]
	pub uses_left: i64,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A job for a worker. Its input is kept without presigned addresses, which
/// `claim` makes fresh for each attempt.
#[table(name = "jobs", index(state, created_at), index(deployment_id))]
pub struct Job {
	pub id: Id<Self>,
	pub kind: JobKind,
	pub state: JobState,
	/// The organisation it is for: a worker bound to one takes only its
	/// jobs, and a shared-pool worker any.
	#[db(no_foreign_key)]
	pub organization_id: Id<Organization>,
	#[db(no_foreign_key)]
	pub deployment_id: Option<Id<Deployment>>,
	#[db(no_foreign_key)]
	pub environment_id: Option<Id<Environment>>,
	/// The cluster whose worker takes it, for a cluster job.
	#[db(no_foreign_key)]
	pub cluster_id: Option<Id<Cluster>>,
	/// The capabilities a worker needs to take it.
	pub requirements: Json<Vec<String>>,
	pub input: Json<crate::server::StoredInput>,
	/// Runs so far.
	pub attempt: i64,
	pub max_attempts: i64,
	/// Its deployment was cancelled: `renew` tells the worker to stop.
	pub cancel_requested: bool,
	/// The worker that holds it, or last held it.
	#[db(no_foreign_key)]
	pub worker_id: Option<Id<Worker>>,
	pub lease_expires_at: Option<Timestamp>,
	/// When the attempt now held was claimed: a build's lease is never
	/// renewed past this and the build deadline.
	pub claimed_at: Option<Timestamp>,
	/// The log bytes its attempts have sent, held to the build log cap.
	pub log_bytes: i64,
	pub outcome: Json<Option<JobOutcome>>,
	/// When it first went unclaimed: a build nobody claims for long enough
	/// fails with `builder_unavailable`.
	pub queued_at: Timestamp,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// Which log a chunk belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, leptoskit_db::Enum)]
pub enum LogKind {
	/// A deployment's build.
	#[db(rename = "build")]
	Build,
	/// An environment's processes.
	#[db(rename = "runtime")]
	Runtime,
}

/// A chunk of a log, kept in the object store under `object_key`, with its
/// place in the log: its lines are `first_line` to `first_line + lines -
/// 1`. Deleted with its object when it expires.
#[table(
	name = "log_chunks",
	live,
	unique(job_id, attempt, seq),
	index(deployment_id, first_line),
	index(environment_id, first_line),
	index(expires_at)
)]
pub struct LogChunk {
	pub id: Id<Self>,
	pub kind: LogKind,
	#[db(no_foreign_key)]
	pub organization_id: Id<Organization>,
	#[db(no_foreign_key)]
	pub environment_id: Id<Environment>,
	/// The deployment, for a build log.
	#[db(no_foreign_key)]
	pub deployment_id: Option<Id<Deployment>>,
	/// The job and its attempt, for a build log.
	#[db(no_foreign_key)]
	pub job_id: Option<Id<Job>>,
	pub attempt: i64,
	pub seq: i64,
	pub first_line: i64,
	pub lines: i64,
	/// The bytes of the chunk as it is stored, counted against the
	/// organisation's log cap until the chunk is deleted.
	pub bytes: i64,
	/// SHA-256 of the lines as the worker sent them, so a chunk sent again
	/// is recognised.
	#[db(min_len = 64, max_len = 64)]
	pub digest: String,
	#[db(min_len = 1, max_len = 300)]
	pub object_key: String,
	pub expires_at: Timestamp,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// Per-organisation high-frequency metering counters: unexpired build and
/// runtime log byte totals held to the organisation's log caps, plus the
/// periodic object-storage metering cursor and sub-megabyte-month remainder.
/// Kept separate from `tenants` to avoid Postgres SSI contention with plan and
/// auth reads, and cascaded when the organisation is deleted.
#[table(name = "org_metering_state")]
pub struct OrgMeteringState {
	pub id: Id<Self>,
	#[db(unique, on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// Unexpired build log bytes kept across this organisation's deployments.
	pub log_bytes: i64,
	/// Unexpired runtime log bytes kept across this organisation's
	/// environments.
	pub runtime_log_bytes: i64,
	/// Last sweeper tick that prorated archive + log storage for this
	/// organisation, or `None` before its first storage sweep baseline.
	pub object_storage_metered_at: Option<Timestamp>,
	/// Sub-megabyte-month remainder in byte-seconds (`< 2_628_000_000_000`).
	pub object_storage_carry: i64,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// What a cluster worker last reported an environment runs.
#[table(name = "environment_statuses", live)]
pub struct StatusReport {
	pub id: Id<Self>,
	#[db(unique, on_delete = cascade)]
	pub environment_id: Id<Environment>,
	pub observed: Json<leptoskit_cloud_runtime::Observed>,
	pub reported_at: Timestamp,
	/// The time the environment's compute is counted up to: `reported_at`,
	/// less the part of a second the last report left over.
	pub metered_at: Option<Timestamp>,
	/// Sub-megabyte-month remainder carried across status reports for database
	/// storage metering (byte-seconds, `< 2_628_000_000_000`).
	pub db_storage_carry: Option<i64>,
	/// Sub-megabyte remainder carried across status reports for egress metering
	/// (bytes, `< 1_000_000`).
	pub egress_carry: Option<i64>,
	/// Sub-hour remainder carried across status reports for dedicated Postgres
	/// hours metering (seconds, `< 3_600`).
	pub db_hours_carry: Option<i64>,
}

/// A variable an environment's processes start with: a name and a value
/// anyone who can see the project can read. What mustn't be read is a
/// [`Secret`].
#[table(name = "variables", unique(environment_id, name))]
pub struct Variable {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub environment_id: Id<Environment>,
	#[db(min_len = 1, max_len = 128)]
	pub name: String,
	#[db(max_len = 32_768)]
	pub value: String,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// An organisation's data key, wrapped by a master key: what its secrets
/// are sealed with. One row per organisation, made by its first secret.
#[table(name = "vault_data_keys")]
pub struct DataKey {
	pub id: Id<Self>,
	#[db(unique, on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// The key, sealed to this organisation by the master key its header
	/// names.
	#[db(secret)]
	pub wrapped: Vec<u8>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A secret an environment's processes start with. The value is sealed with
/// the organisation's data key, bound to this row's organisation, project,
/// environment, name, and version, and no operation returns it.
#[table(name = "secrets", unique(environment_id, name))]
pub struct Secret {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub environment_id: Id<Environment>,
	#[db(min_len = 1, max_len = 128)]
	pub name: String,
	/// Counts the values this name has had here, from 1.
	pub version: i64,
	#[db(secret)]
	pub sealed: Vec<u8>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// A custom domain of an environment. It routes nothing until it is
/// verified, and a verified hostname is one environment's in the whole
/// cloud: `claim` holds it, uniquely.
#[table(name = "domains", unique(environment_id, hostname), index(hostname))]
pub struct Domain {
	pub id: Id<Self>,
	/// Not a foreign key: a hostname the cluster may still route outlives
	/// its environment's row, until the cluster's worker has removed it.
	#[db(no_foreign_key)]
	pub environment_id: Id<Environment>,
	#[db(min_len = 3, max_len = 253)]
	pub hostname: String,
	/// What the challenge record must hold. It isn't a secret: it is
	/// published in DNS.
	#[db(min_len = 32, max_len = 64)]
	pub token: String,
	/// The hostname again, from when it is verified until the row goes:
	/// unique, so two environments never hold one hostname, whoever races
	/// to verify it.
	#[db(unique, max_len = 253)]
	pub claim: Option<String>,
	pub verified_at: Option<Timestamp>,
	/// Whether a release that routes it has been handed to the cluster,
	/// applied or not: the cluster may answer on it. Cleared only when a
	/// release without it is applied.
	pub routed: bool,
	/// Detached, or its environment deleted, while the cluster may still
	/// route it. The row, and its claim, go when a release without it is
	/// applied or the environment is removed from the cluster.
	pub removing: bool,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// An environment's managed Postgres database: a database and a login role
/// of the same name on its cluster's shared server. The cluster's worker
/// makes them; this row is what the control plane decided, and the role's
/// password, sealed with the organisation's data key and bound to this row.
/// No operation returns the password.
#[table(name = "databases")]
pub struct Database {
	pub id: Id<Self>,
	#[db(unique, on_delete = cascade)]
	pub environment_id: Id<Environment>,
	#[db(no_foreign_key)]
	pub organization_id: Id<Organization>,
	#[db(no_foreign_key)]
	pub cluster_id: Id<Cluster>,
	/// The database's name and its role's, from the environment's ID:
	/// never another environment's, and never used again.
	#[db(unique, min_len = 8, max_len = 63)]
	pub name: String,
	/// The size and backups its latest deployment planned.
	pub settings: Json<crate::release::PlannedDatabase>,
	/// Counts the passwords the role has had, from 1.
	pub credential_version: i64,
	#[db(secret)]
	pub sealed_password: Vec<u8>,
	/// Whether a release that uses it has been applied.
	pub ready: bool,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// An environment's hosted notifications: its tenant on its cluster's
/// shared hub. The cluster's worker makes its database; this row is what
/// the control plane decided, the role's password, the token the app and
/// the hub share, and the private key its web pushes are signed with, each
/// sealed with the organisation's data key and bound to this row. Only the
/// hub's own operation returns them.
#[table(name = "notification_tenants", index(cluster_id))]
pub struct NotificationTenant {
	pub id: Id<Self>,
	#[db(unique, on_delete = cascade)]
	pub environment_id: Id<Environment>,
	#[db(no_foreign_key)]
	pub organization_id: Id<Organization>,
	#[db(no_foreign_key)]
	pub project_id: Id<Project>,
	#[db(no_foreign_key)]
	pub cluster_id: Id<Cluster>,
	/// The database's name and its role's, from the environment's ID:
	/// never another environment's, and never used again.
	#[db(unique, min_len = 8, max_len = 63)]
	pub database: String,
	/// Counts the passwords the role has had, and the tokens, from 1.
	pub credential_version: i64,
	#[db(secret)]
	pub sealed_password: Vec<u8>,
	#[db(secret)]
	pub sealed_token: Vec<u8>,
	/// The credential version the values below are sealed to, while they
	/// replace the ones above: from when a worker that was given the old
	/// ones is revoked, until a release that leased these is applied.
	pub next_version: Option<i64>,
	#[db(secret)]
	pub next_sealed_password: Option<Vec<u8>>,
	#[db(secret)]
	pub next_sealed_token: Option<Vec<u8>>,
	/// Counts the web push keys it has had, from 1: what the private half
	/// below is sealed to. Null, with the two below, for a tenant from
	/// before they were made here, until its next deployment.
	pub web_key_version: Option<i64>,
	/// The public half of the key its web pushes are signed with, unpadded
	/// base64url: what a browser subscribes with.
	#[db(max_len = 100)]
	pub web_public_key: Option<String>,
	/// The private half. Browsers subscribed with the public one stop being
	/// reachable without it.
	#[db(secret)]
	pub sealed_web_key: Option<Vec<u8>>,
	/// Whether a release that uses it has been applied, so its database
	/// exists.
	pub ready: bool,
	/// Whether the live release uses it: the hub serves it only then.
	pub serving: bool,
	/// Its environment is being deleted: the hub drops it, and the removal
	/// drops its database.
	pub removing: bool,
	/// Goes up whenever anything the hub is given for it changes.
	pub version: i64,
	/// What the hub last said: `serving` or `failed`, for `reported_version`.
	#[db(max_len = 16)]
	pub hub_state: Option<String>,
	#[db(max_len = 500)]
	pub hub_reason: Option<String>,
	/// The push providers the hub serves it without, and why.
	pub hub_problems: Option<Json<Vec<crate::notifications::ProviderProblem>>>,
	pub reported_version: Option<i64>,
	pub reported_at: Option<Timestamp>,
	/// Where the next usage report must start.
	#[db(max_len = 128)]
	pub usage_cursor: Option<String>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// The key an organisation's apps are pushed to on Apple devices with, when
/// an environment sets none of its own: one Apple team's, whose key works
/// for every app of that team. It is sealed with the organisation's data
/// key and bound to this row, so it opens for no other organisation, and
/// only a hub is given it, with the settings of a tenant that uses it.
#[table(name = "apple_push_keys")]
pub struct ApplePushKey {
	pub id: Id<Self>,
	#[db(unique, on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// The Apple team the key belongs to: ten letters and digits.
	#[db(max_len = 10)]
	pub team_id: String,
	/// What Apple calls the key: ten letters and digits.
	#[db(max_len = 10)]
	pub key_id: String,
	/// Counts the keys the organisation has had, from 1.
	pub version: i64,
	#[db(secret)]
	pub sealed_key: Vec<u8>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// That a hub was given a tenant's values: which version, which names,
/// written in the transaction that answers it, before the values leave.
/// Kept after the tenant is gone, as the record of where a value went.
#[table(name = "notification_leases", index(tenant_id), index(environment_id))]
pub struct NotificationLease {
	pub id: Id<Self>,
	#[db(no_foreign_key)]
	pub tenant_id: Id<NotificationTenant>,
	#[db(no_foreign_key)]
	pub worker_id: Id<Worker>,
	#[db(no_foreign_key)]
	pub organization_id: Id<Organization>,
	#[db(no_foreign_key)]
	pub environment_id: Id<Environment>,
	pub version: i64,
	/// The values' names: the database's address, the token, and each
	/// setting.
	pub names: Json<Vec<String>>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// An environment's managed analytics: its tenant on its cluster's shared
/// collector. The cluster's worker makes its database; this row is what the
/// control plane decided, the role's password and the token the app and the
/// collector share, each sealed with the organisation's data key and bound to
/// this row. Only the collector's own operation returns them.
#[table(name = "analytics_tenants", index(cluster_id), index(project_id))]
pub struct AnalyticsTenant {
	pub id: Id<Self>,
	#[db(unique, on_delete = cascade)]
	pub environment_id: Id<Environment>,
	#[db(no_foreign_key)]
	pub organization_id: Id<Organization>,
	#[db(no_foreign_key)]
	pub project_id: Id<Project>,
	#[db(no_foreign_key)]
	pub cluster_id: Id<Cluster>,
	/// The database's name and its role's, from the environment's ID:
	/// never another environment's, and never used again.
	#[db(unique, min_len = 8, max_len = 63)]
	pub database: String,
	/// Counts the passwords the role has had, and the tokens, from 1.
	pub credential_version: i64,
	#[db(secret)]
	pub sealed_password: Vec<u8>,
	#[db(secret)]
	pub sealed_token: Vec<u8>,
	/// The credential version the values below are sealed to, while they
	/// replace the ones above: from when a worker that was given the old
	/// ones is revoked, until a release that leased these is applied.
	pub next_version: Option<i64>,
	#[db(secret)]
	pub next_sealed_password: Option<Vec<u8>>,
	#[db(secret)]
	pub next_sealed_token: Option<Vec<u8>>,
	/// Whether a release that uses it has been applied: the collector is
	/// given it from then on.
	pub ready: bool,
	/// Whether the live release uses it. When it doesn't, the collector
	/// takes nothing for it and only removes what expires.
	pub serving: bool,
	/// Its environment is being deleted: the collector drops it, and the
	/// removal drops its database.
	pub removing: bool,
	/// Goes up whenever anything the collector is given for it changes: its
	/// values, hostnames, organisation, whether it is used, and what its
	/// project's owner allows.
	pub version: i64,
	/// What the collector last said: `serving` or `failed`, for
	/// `reported_version`.
	#[db(max_len = 16)]
	pub hub_state: Option<String>,
	#[db(max_len = 500)]
	pub hub_reason: Option<String>,
	pub reported_version: Option<i64>,
	pub reported_at: Option<Timestamp>,
	/// Where the next usage report must start.
	#[db(max_len = 128)]
	pub usage_cursor: Option<String>,
	/// Every event the collector has counted. It is kept here, and never in
	/// `usage_totals`, because nothing is charged for it: what prices usage,
	/// caps spending and exports invoices reads only that table.
	#[db(default = 0)]
	pub events: i64,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// That a collector was given a tenant's values: which version, which names,
/// written in the transaction that answers it, before the values leave. Kept
/// after the tenant is gone, as the record of where a value went.
#[table(name = "analytics_leases", index(tenant_id), index(environment_id))]
pub struct AnalyticsLease {
	pub id: Id<Self>,
	#[db(no_foreign_key)]
	pub tenant_id: Id<AnalyticsTenant>,
	#[db(no_foreign_key)]
	pub worker_id: Id<Worker>,
	#[db(no_foreign_key)]
	pub organization_id: Id<Organization>,
	#[db(no_foreign_key)]
	pub environment_id: Id<Environment>,
	pub version: i64,
	/// The values' names: the database's address and the token, and those
	/// replacing them.
	pub names: Json<Vec<String>>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// How much of one meter an organisation's project used in one calendar
/// month (UTC). Not a foreign key to anything: usage outlives the project
/// it was for.
#[table(
	name = "usage_totals",
	unique(organization_id, project_id, period, meter),
	index(organization_id, period)
)]
pub struct UsageTotal {
	pub id: Id<Self>,
	#[db(no_foreign_key)]
	pub organization_id: Id<Organization>,
	/// The nil ID when the project was gone before the usage was counted.
	#[db(no_foreign_key)]
	pub project_id: Id<Project>,
	/// The month, as `2026-11`.
	#[db(min_len = 7, max_len = 7)]
	pub period: String,
	/// The meter's code, such as `build_minutes_linux`.
	#[db(min_len = 1, max_len = 40)]
	pub meter: String,
	pub quantity: i64,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// On-chain Solana subscription coordinates stored as JSON on [`BillingAccount`]
/// (the delegation PDA itself lives in `BillingAccount.subscription`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SolanaSubscriptionRecord {
	/// Base58 subscriber wallet address.
	pub subscriber: String,
	/// Base58 on-chain `Plan` PDA.
	pub plan_pda: String,
	/// Base58 on-chain `SubscriptionAuthority` PDA.
	pub authority_pda: String,
	/// Base58 SPL token mint (for example USDC).
	pub mint: String,
	/// Optional base58 transaction signature last verified for this subscription.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tx_signature: Option<String>,
}

/// An organisation's bill: its own spend cap, and its customer and
/// subscription at the payment provider.
#[table(name = "billing_accounts", index(subscription))]
pub struct BillingAccount {
	pub id: Id<Self>,
	#[db(unique, on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// The most a month's usage may cost beyond what the plan includes, in
	/// the catalogue's minor units, or `None` for the plan's own cap.
	pub spend_cap: Option<i64>,
	/// The payment provider's customer for the organisation, once it has
	/// one. Unique: an event about a customer is about one organisation.
	#[db(unique, max_len = 255)]
	pub customer: Option<String>,
	/// The provider's subscription the organisation's plan follows (Stripe
	/// subscription ID or `"solana:<delegation_pda>"`).
	#[db(max_len = 255)]
	pub subscription: Option<String>,
	/// That subscription's status, as the provider last said it.
	#[db(max_len = 32)]
	pub status: Option<String>,
	/// When what the subscription has paid for ends.
	pub period_end: Option<Timestamp>,
	/// Whether the subscription ends then instead of renewing.
	pub cancel_at_period_end: Option<bool>,
	/// Which payment provider backs the subscription (`stripe` or `solana`).
	#[db(max_len = 16)]
	pub provider: Option<String>,
	/// Solana on-chain subscription coordinates when `provider == "solana"`.
	pub solana: Option<Json<SolanaSubscriptionRecord>>,
	/// The plan the followed subscription pays for, as last heard, while it
	/// isn't over. Kept apart from `organizations.plan`, which a
	/// [`PlanGrant`] can hold above it: when the grant ends, the
	/// organisation goes back to this plan.
	#[db(max_len = 40)]
	pub subscribed_plan: Option<String>,
	/// Database-backed hold set when start-up reconciliation could not reach
	/// the payment provider. Survives leader handoff so a standby does not
	/// export metered usage on a potentially stale `subscribed_plan` until a
	/// provider refresh succeeds in `apply`.
	#[db(default = false)]
	pub reconcile_held: bool,
	/// Durable list of billing months (`YYYY-MM`) that still have unexported
	/// or held metered usage, preventing failed exports or reconcile holds
	/// from losing a closed month across UTC midnight. `None` when empty.
	pub pending_export_periods: Option<Json<Vec<String>>>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// A signed transfer reserved before broadcast. One unresolved signature per
/// organization survives concurrent collectors and CLI restarts.
#[table(name = "solana_collection_attempts")]
pub struct CollectionAttempt {
	pub id: Id<Self>,
	#[db(unique, on_delete = cascade)]
	pub organization_id: Id<Organization>,
	pub attempt: Json<crate::operator::ReservedSolanaCollection>,
	/// Finalized slot at which the cluster recognized the blockhash.
	pub observed_slot: i64,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// An event the payment provider sent that was dealt with, so that the
/// same event sent again is dealt with once.
#[table(name = "payment_events", index(organization_id))]
pub struct PaymentEvent {
	pub id: Id<Self>,
	/// The provider's ID for the event.
	#[db(unique, min_len = 1, max_len = 255)]
	pub event: String,
	/// What kind of event, such as `customer.subscription.updated`.
	#[db(min_len = 1, max_len = 100)]
	pub kind: String,
	/// The organisation it was about, when it was about one here.
	#[db(no_foreign_key)]
	pub organization_id: Option<Id<Organization>>,
	/// Reserved pricing, allocation, billing period, and subscription window
	/// for a settled Solana collection transfer.
	pub collection_terms: Option<Json<crate::operator::ReservedSolanaCollection>>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A backup of an environment's managed database: a record of a dump its
/// cluster's worker took and keeps. The control plane never holds the
/// dump, and `location` is the worker's own name for it, which no
/// operation answers.
#[table(name = "database_backups", index(environment_id, created_at))]
pub struct DatabaseBackup {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub environment_id: Id<Environment>,
	#[db(no_foreign_key)]
	pub organization_id: Id<Organization>,
	#[db(no_foreign_key)]
	pub database_id: Id<Database>,
	pub kind: BackupKind,
	pub state: BackupState,
	/// Where the worker keeps the dump, once it has taken it.
	#[db(max_len = 512)]
	pub location: Option<String>,
	pub bytes: Option<i64>,
	/// The migrations the database had when the dump was taken, as the
	/// environment's placement recorded them then.
	pub migrations: Json<Vec<MigrationFingerprint>>,
	/// Whether the database may have had more than `migrations` says.
	pub schema_uncertain: bool,
	#[db(max_len = 400)]
	pub failure: Option<String>,
	pub completed_at: Option<Timestamp>,
	/// When its row is deleted, and its worker deletes the dump.
	pub expires_at: Timestamp,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// That a job was given a secret's value: which secret, and which version,
/// written in the transaction that leases the job, before the value leaves.
/// Kept after the secret and the job are gone, as the record of where a
/// value went.
#[table(name = "secret_leases", index(job_id), index(environment_id))]
pub struct SecretLease {
	pub id: Id<Self>,
	#[db(no_foreign_key)]
	pub job_id: Id<Job>,
	/// Which run of the job, from 1.
	pub attempt: i64,
	#[db(no_foreign_key)]
	pub worker_id: Id<Worker>,
	#[db(no_foreign_key)]
	pub organization_id: Id<Organization>,
	#[db(no_foreign_key)]
	pub environment_id: Id<Environment>,
	#[db(no_foreign_key)]
	pub secret_id: Id<Secret>,
	#[db(max_len = 128)]
	pub name: String,
	pub version: i64,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// An invite code that admits new accounts when the control plane runs in
/// invite-only mode. Its code is `lki_<prefix>_<secret>`: the lookup prefix
/// finds the row, only the SHA-256 of the secret part is kept, and the whole
/// code is shown once when issued.
#[table(name = "cloud_invites", index(expires_at))]
pub struct CloudInvite {
	pub id: Id<Self>,
	/// The non-secret lookup prefix, `lki_<prefix>_…`.
	#[db(unique, min_len = 8, max_len = 8)]
	pub prefix: String,
	/// SHA-256 of the secret part.
	#[db(unique, secret)]
	pub code_hash: Vec<u8>,
	/// Optional lowercased email restriction: when set, only an account whose
	/// verified primary address matches may redeem this invite.
	#[db(max_len = 320)]
	pub email: Option<String>,
	#[db(max_len = 200)]
	pub note: String,
	/// How many accounts may redeem this code (1 for single-use, up to 10,000
	/// for cohort invites).
	pub max_uses: i64,
	pub uses: i64,
	pub expires_at: Option<Timestamp>,
	pub revoked_at: Option<Timestamp>,
	#[db(no_foreign_key)]
	pub issued_by: Id<Account>,
	/// The plan a redeemer's personal organisation is granted, if any.
	#[db(max_len = 40)]
	pub plan: Option<String>,
	/// How many days that grant runs; `None` with a plan runs until revoked.
	pub plan_days: Option<i64>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// Records permanently that `account_id` redeemed `invite_id`, whether to be
/// admitted or to receive the plan the invite carries. Kept after any plan
/// grant expires or is revoked so one account redeems a given invite at most
/// once.
#[table(name = "cloud_invite_redemptions", unique(invite_id, account_id))]
pub struct CloudInviteRedemption {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub invite_id: Id<CloudInvite>,
	#[db(no_foreign_key)]
	pub account_id: Id<Account>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// One account's admission & waitlist lifecycle in an invite-only cloud.
///
/// - Waitlisted (pending): `waitlist_joined_at.is_some()`, `admitted_at.is_none()`.
/// - Admitted directly (invite or org invitation): `waitlist_joined_at.is_none()`,
///   `admitted_at.is_some()`.
/// - Waitlisted then admitted: both timestamps set (with `admitted_by` naming
///   the operator when admitted from the waitlist).
#[table(name = "cloud_admissions")]
pub struct CloudAdmission {
	pub id: Id<Self>,
	#[db(unique, no_foreign_key)]
	pub account_id: Id<Account>,
	/// The verified address they joined the waitlist with, where the admission
	/// is mailed; `None` when admitted without joining the waitlist.
	#[db(max_len = 320)]
	pub email: Option<String>,
	/// When they joined the waitlist; `None` if admitted directly.
	pub waitlist_joined_at: Option<Timestamp>,
	/// When they were let in; `None` while waiting on the waitlist.
	pub admitted_at: Option<Timestamp>,
	/// The operator who let them in; `None` while waiting or when admitted
	/// through an invite or organisation invitation.
	#[db(no_foreign_key)]
	pub admitted_by: Option<Id<Account>>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// An organisation put on a named plan without payment, until
/// `expires_at` or until it is revoked: by an operator, by a redeemed
/// invite that carries a plan, or as the trial a new personal organisation
/// gets. One at a time; a grant that ends is deleted, and the audit log
/// keeps what it was. While it lasts it decides the organisation's plan,
/// above any subscription (`server::plans`).
#[table(name = "plan_grants", index(expires_at))]
pub struct PlanGrant {
	pub id: Id<Self>,
	#[db(unique, on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// A plan in the catalogue, such as `pro`.
	#[db(min_len = 1, max_len = 40)]
	pub plan: String,
	/// When it ends; `None` runs until it is revoked.
	pub expires_at: Option<Timestamp>,
	/// Whether it is the trial every new personal organisation gets.
	pub trial: bool,
	#[db(max_len = 200)]
	pub note: String,
	/// The operator who granted it, or who issued the invite it came with.
	/// `None` for a trial.
	#[db(no_foreign_key)]
	pub granted_by: Option<Id<Account>>,
	/// The invite it came with, when it came with one.
	#[db(no_foreign_key)]
	pub invite_id: Option<Id<CloudInvite>>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// A calendar month (UTC) in which an organisation held a plan grant at
/// any moment. No metered overage is charged for it
/// (`server::plans::held_grant`). One row per organisation and month,
/// written when a grant is put, for the month that is running while a grant
/// lives, and for every month a grant spanned when it ends; never deleted
/// when the grant is.
#[table(name = "grant_months", unique(organization_id, month))]
pub struct GrantMonth {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// `YYYY-MM`, as metering writes a month.
	#[db(min_len = 7, max_len = 7)]
	pub month: String,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// An in-flight Stripe Billing Meter Event persisted on [`MeterExport`] before
/// sending, so a lost acknowledgement or crash retries the exact same
/// identifier, delta, and event timestamp until confirmed before exporting any
/// later delta.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PendingMeterEvent {
	/// Deterministic Stripe idempotency identifier sent in `report_meter_event`.
	pub identifier: String,
	/// Positive delta sent to Stripe for this event.
	pub delta: i64,
	/// Cumulative exported quantity once this event is confirmed (`exported + delta`).
	pub target_quantity: i64,
	/// Event timestamp sent to Stripe, always inside `period`.
	pub event_timestamp: Timestamp,
}

/// Billable usage already exported to the payment provider's metered billing
/// API for one organisation, calendar month (UTC), and meter, so repeated
/// sweeps send only the positive delta. Any in-flight unconfirmed event lives
/// in `pending` on the same row for atomic single-row exactly-once delivery.
#[table(name = "meter_exports", unique(organization_id, period, meter))]
pub struct MeterExport {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// The month, as `2026-11`.
	#[db(min_len = 7, max_len = 7)]
	pub period: String,
	/// The meter's code, such as `compute_seconds_xs`.
	#[db(min_len = 1, max_len = 40)]
	pub meter: String,
	/// Cumulative billable quantity already confirmed for this period.
	pub exported_quantity: i64,
	/// In-flight unconfirmed meter event awaiting provider acknowledgement.
	pub pending: Option<Json<PendingMeterEvent>>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// A shared fixed-window rate-limit counter used when distributed throttling
/// is enabled across multiple control-plane replicas. Pruned by the sweeper
/// once `expires_at_secs` passes.
#[table(
	name = "rate_limit_windows",
	unique(bucket_key, window_start_secs),
	index(expires_at_secs)
)]
pub struct RateLimitWindow {
	pub id: Id<Self>,
	#[db(min_len = 1, max_len = 160)]
	pub bucket_key: String,
	pub window_start_secs: i64,
	pub expires_at_secs: i64,
	pub hits: i64,
}

/// Last-seen vault-keyed HMAC fingerprints of the control plane's environment
/// variables, used to detect additions, modifications, or removals across
/// restarts and email all cloud operators with a warning. Never stores raw
/// variable values.
#[table(name = "control_env_snapshots")]
pub struct ControlEnvSnapshot {
	pub id: Id<Self>,
	/// Singleton slot key (`control`) so concurrent replicas coordinate on one
	/// row.
	#[db(unique, min_len = 1, max_len = 32)]
	pub slot: String,
	/// ID of the vault key used to derive the HMAC key for `fingerprints`.
	#[db(min_len = 1, max_len = 64)]
	pub key_id: String,
	/// Hex-encoded HMAC-SHA256 of a fixed domain constant under `key_id`,
	/// verifying the same key material is present before comparing entries.
	#[db(min_len = 64, max_len = 64)]
	pub key_check: String,
	/// Map of environment variable name to hex-encoded vault-keyed HMAC-SHA256
	/// of `(name, value)`. Never holds values.
	pub fingerprints: Json<std::collections::BTreeMap<String, String>>,
	/// Bumped on every write so concurrent replicas racing during a rollout
	/// deduplicate change alerts through optimistic concurrency.
	#[db(version)]
	pub revision: i64,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// A presigned object-storage upload for a `CodePush` bundle/delta or native
/// desktop release artifact/delta. Uncommitted uploads expire and are swept
/// together with their backing storage objects.
#[table(name = "update_uploads", index(expires_at), index(environment_id))]
pub struct UpdateUpload {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	#[db(on_delete = cascade)]
	pub project_id: Id<Project>,
	#[db(on_delete = cascade)]
	pub environment_id: Id<Environment>,
	/// Upload kind (`codepush-bundle`, `codepush-delta`, `native-artifact`,
	/// `native-delta`).
	#[db(min_len = 1, max_len = 32)]
	pub kind: String,
	/// Server-assigned key in `Bucket::Sources`.
	#[db(unique, min_len = 1, max_len = 300)]
	pub object_key: String,
	/// `sha256:<64 hex>` digest bound to the presigned PUT.
	#[db(min_len = 71, max_len = 71)]
	pub digest: String,
	pub size: i64,
	/// `true` once attached to a published release; uncommitted uploads are
	/// deleted after `expires_at`.
	pub committed: bool,
	pub expires_at: Timestamp,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A hosted `CodePush` Wasm release (for mobile and desktop apps) served under
/// `/_leptoskit/codepush/<org>/<project>/<env>/<app>/<channel>/...`.
#[table(
	name = "codepush_releases",
	unique(environment_id, app, channel, version, build),
	index(environment_id, app, channel, created_at)
)]
pub struct CodepushRelease {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	#[db(on_delete = cascade)]
	pub project_id: Id<Project>,
	#[db(on_delete = cascade)]
	pub environment_id: Id<Environment>,
	#[db(min_len = 1, max_len = 128)]
	pub app: String,
	#[db(min_len = 1, max_len = 128)]
	pub channel: String,
	#[db(min_len = 1, max_len = 64)]
	pub version: String,
	pub build: i64,
	/// `{version}+{build}` path segment.
	#[db(min_len = 1, max_len = 96)]
	pub release_dir: String,
	/// Lowercase SHA-256 hex digest of `release.lkb`.
	#[db(min_len = 64, max_len = 64)]
	pub bundle_hash: String,
	pub mandatory: bool,
	/// Object key of `release.lkb` in `Bucket::Sources`.
	#[db(min_len = 1, max_len = 300)]
	pub bundle_object_key: String,
	pub bundle_size: i64,
	/// Validated `ChannelIndex` JSON served verbatim at `index.json`.
	pub index_json: String,
	/// Validated `ReleaseSignature` JSON served verbatim at `release.sig`.
	pub signature_json: String,
	/// JSON map of delta filename (`<base>.lkdelta` / `<base>.jsondelta`) to
	/// stored object metadata (`{object_key, digest, size}`).
	pub deltas_json: String,
	/// Optional JSON map of approval filename (`<bundle>.json`) to approvals JSON.
	pub approvals_json: Option<String>,
	/// `true` for the release currently pointed to by `index.json`.
	pub active: bool,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A hosted native desktop auto-updater release served under
/// `/_leptoskit/updates/<org>/<project>/<env>/<channel>/...`.
#[table(
	name = "native_app_releases",
	unique(environment_id, channel, version),
	index(environment_id, channel, created_at)
)]
pub struct NativeAppRelease {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	#[db(on_delete = cascade)]
	pub project_id: Id<Project>,
	#[db(on_delete = cascade)]
	pub environment_id: Id<Environment>,
	#[db(min_len = 1, max_len = 64)]
	pub channel: String,
	#[db(min_len = 1, max_len = 64)]
	pub version: String,
	pub notes: String,
	pub mandatory: bool,
	#[db(max_len = 64)]
	pub minimum_version: Option<String>,
	/// Staged rollout percentage (`0..=100`).
	pub rollout_percent: i64,
	/// Whether the manifest carries a verified publisher Ed25519 signature.
	pub signed: bool,
	/// Verbatim `SignedReleaseManifest` JSON served at `manifest.json` and
	/// `/check/{target}/{current_version}`.
	pub manifest_json: String,
	/// JSON map of `"{artifacts|deltas}/{target}/{filename}"` to stored object
	/// metadata (`{object_key, digest, size}`).
	pub objects_json: String,
	/// `true` for the current release on this `(environment_id, channel)`.
	pub active: bool,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// Per-environment automatic retention policy controlling how many older
/// `CodePush` and native desktop releases are retained before background cleanup
/// removes them and deletes their backing objects.
#[table(name = "update_retention_policies")]
pub struct UpdateRetentionPolicy {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	#[db(on_delete = cascade)]
	pub project_id: Id<Project>,
	#[db(unique, on_delete = cascade)]
	pub environment_id: Id<Environment>,
	pub codepush_keep_previous: i64,
	pub native_keep_previous: i64,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}
