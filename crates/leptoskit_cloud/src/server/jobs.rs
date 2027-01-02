//! Jobs: what a job keeps, how one is queued, which worker may take which,
//! and the sweeper that decides what a lapsed lease means.
//!
//! A job keeps its input without presigned addresses ([`StoredInput`]):
//! `claim` makes them fresh for each attempt, so nothing kept in the
//! database grants access to the store.
//!
//! # The sweeper
//!
//! Every [`ShippingSettings::sweep`](super::ShippingSettings::sweep), and
//! whenever [`Control::sweep`](super::Control::sweep) is called, it:
//!
//! - requeues a build whose lease ran out, until it has run
//!   [`BUILD_ATTEMPTS`](crate::workers::BUILD_ATTEMPTS) times, and then fails
//!   its deployment with `builder_unavailable`;
//! - marks a release, a removal, or a restore whose lease ran out *unknown*,
//!   and never retries it or calls it failed;
//! - fails a backup whose lease ran out: nothing was promised, and another can
//!   be asked for;
//! - gives up on a backup or a restore no worker has claimed for an hour, so
//!   neither runs long after it was asked for;
//! - fails a build nobody claimed for
//!   [`ShippingSettings::unclaimed_build`](super::ShippingSettings::unclaimed_build)
//!   with `builder_unavailable`. A release waits for its cluster's worker as
//!   long as it takes: the cluster may be down, and the deployment stays
//!   `rolling_out`;
//! - deletes archives past their expiry that no deployment in flight uses,
//!   images nobody finished handing over or whose project is gone, log chunks
//!   past their retention, and the rows of backups past their expiry.

use std::collections::HashMap;
use std::time::Duration;

use futures::StreamExt as _;
use futures::TryStreamExt as _;
use futures::future::BoxFuture;
use leptoskit_auth::Organization;
use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_db::Json;
use leptoskit_db::Tx;
use leptoskit_rpc as rpc;
use serde::Deserialize;
use serde::Serialize;

use super::Services;
use super::backups;
use super::delta;
use super::deployments;
use super::metering;
use super::organizations::Org;
use super::storage::Bucket;
use crate::archive::Digest;
use crate::deployments::AppFacts;
use crate::deployments::EventKind;
use crate::operator::JobState;
use crate::operator::JobSummary;
use crate::tables::Cluster;
use crate::tables::Deployment;
use crate::tables::Environment;
use crate::tables::Job;
use crate::tables::LogChunk;
use crate::tables::LogKind;
use crate::tables::NewJob;
use crate::tables::OrgMeteringState;
use crate::tables::Pairing;
use crate::tables::Project;
use crate::tables::SourceArchive;
use crate::workers::BackupDatabaseInput;
use crate::workers::BackupOutcome;
use crate::workers::BuildServerInput;
use crate::workers::DeploymentRef;
use crate::workers::DestroyEnvironmentInput;
use crate::workers::DestroyOutcome;
use crate::workers::Download;
use crate::workers::ImagePull;
use crate::workers::JobInput;
use crate::workers::JobKind;
use crate::workers::JobOutcome;
use crate::workers::PublishInput;
use crate::workers::PublishOutcome;
use crate::workers::ReleaseInput;
use crate::workers::RestoreDatabaseInput;
use crate::workers::RestoreOutcome;
use crate::workers::SuspendEnvironmentInput;
use crate::workers::SuspendOutcome;
use crate::workers::Tenant;
use crate::workers::WorkerRole;

/// How many times a transaction the sweeper runs is tried when another
/// gets in its way.
const RETRIES: u32 = 5;

/// Maximum IDs per batched `IN (...)` lookup, below SQLite's parameter limit.
const IN_LIST_BATCH: usize = 500;

/// Maximum concurrent object-store deletions in a sweeper pass.
pub(crate) const MAX_CONCURRENT_SWEEP_DELETES: usize = 16;

/// A job's input as the database keeps it: a build names its archive by
/// key, and `claim` turns that into a download address.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StoredInput {
	/// A build of a deployment's server.
	BuildServer {
		deployment: DeploymentRef,
		/// The archive's key in the sources bucket.
		archive_key: String,
		digest: Digest,
		size: u64,
		toolchain: String,
		targets: Vec<String>,
		image_repository: String,
		/// Whether the cloud stores the image itself, so the worker hands it
		/// over instead of pushing it.
		#[serde(default)]
		image_upload: bool,
		app: AppFacts,
	},
	/// A release, as the worker gets it.
	Release(Box<ReleaseInput>),
	/// A removal, as the worker gets it.
	DestroyEnvironment(DestroyEnvironmentInput),
	/// A suspension (sleep or hibernate), as the worker gets it.
	SuspendEnvironment(SuspendEnvironmentInput),
	/// A backup, as the worker gets it.
	BackupDatabase(BackupDatabaseInput),
	/// A restore, as the worker gets it. Its `location` is the cluster
	/// worker's own name for a dump, and no credential.
	RestoreDatabase(RestoreDatabaseInput),
	/// A publish to app and extension stores.
	Publish {
		organization: String,
		project: String,
		environment: String,
		/// The archive's key in the sources bucket.
		archive_key: String,
		digest: Digest,
		size: u64,
		toolchain: String,
		stores: Vec<String>,
		submit: bool,
		/// The environment's secrets leased to the worker at claim, by
		/// name: each one of `crate::workers::PUBLISH_CREDENTIALS`.
		credentials: Vec<String>,
	},
}

impl StoredInput {
	/// The kind of job it is the input of.
	#[must_use]
	pub const fn kind(&self) -> JobKind {
		match self {
			Self::BuildServer { .. } => JobKind::BuildServer,
			Self::Release(_) => JobKind::Release,
			Self::DestroyEnvironment(_) => JobKind::DestroyEnvironment,
			Self::SuspendEnvironment(_) => JobKind::SuspendEnvironment,
			Self::BackupDatabase(_) => JobKind::BackupDatabase,
			Self::RestoreDatabase(_) => JobKind::RestoreDatabase,
			Self::Publish { .. } => JobKind::Publish,
		}
	}
}

/// A job to queue.
pub(crate) struct Queue {
	pub(crate) organization: Id<Organization>,
	pub(crate) deployment: Option<Id<Deployment>>,
	pub(crate) environment: Option<Id<Environment>>,
	pub(crate) cluster: Option<Id<Cluster>>,
	pub(crate) requirements: Vec<String>,
	pub(crate) max_attempts: u32,
	pub(crate) input: StoredInput,
}

/// Queues a job. Wake the workers waiting to claim once the transaction
/// commits: [`wake`].
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn queue(tx: &Tx, job: Queue) -> rpc::Result<Job> {
	let now = leptoskit_db::now();
	Ok(NewJob {
		kind: job.input.kind(),
		state: JobState::Queued,
		organization_id: job.organization,
		deployment_id: job.deployment,
		environment_id: job.environment,
		cluster_id: job.cluster,
		requirements: Json(job.requirements),
		input: Json(job.input),
		attempt: 0,
		max_attempts: i64::from(job.max_attempts),
		cancel_requested: false,
		worker_id: None,
		lease_expires_at: None,
		claimed_at: None,
		log_bytes: 0,
		outcome: Json(None),
		queued_at: now,
	}
	.insert(tx)
	.await?)
}

/// Postgres `LISTEN`/`NOTIFY` channel carrying cross-replica worker wakeup
/// signals whenever a job is queued or requeued.
pub(crate) const JOBS_NOTIFY_CHANNEL: &str = "leptoskit_cloud_jobs";

/// Wakes every worker waiting in `claim`, both locally and across other
/// control-plane replicas sharing Postgres.
pub(crate) fn wake(services: &Services) {
	services.wake_workers();
}

/// What a worker can take, as far as its row says.
pub(crate) struct Taker<'a> {
	pub(crate) role: WorkerRole,
	pub(crate) organization: Option<Id<Organization>>,
	pub(crate) cluster: Option<Id<Cluster>>,
	pub(crate) capabilities: &'a [String],
	/// Whether it can hand over an image for the cloud to store. A worker
	/// older than that can only push to a registry.
	pub(crate) image_uploads: bool,
}

/// Whether `taker` may take `job`: its role, its pool (a worker bound to an
/// organisation takes only its jobs; the shared pool takes any), its
/// cluster for a cluster job, how it hands over a build's image, and every
/// capability the job requires.
pub(crate) fn takes(taker: &Taker<'_>, job: &Job) -> bool {
	if job.kind.role() != taker.role {
		return false;
	}

	if taker
		.organization
		.is_some_and(|organization| organization != job.organization_id)
	{
		return false;
	}

	if taker.role == WorkerRole::Cluster
		&& (taker.cluster.is_none() || job.cluster_id != taker.cluster)
	{
		return false;
	}

	// A publish carries its organisation's store credentials, and nothing
	// isolates one job from the next on a worker: only a worker bound to
	// the organisation takes one, never the shared pool.
	if job.kind == JobKind::Publish && taker.organization.is_none() {
		return false;
	}

	if !taker.image_uploads
		&& matches!(
			&job.input.0,
			StoredInput::BuildServer {
				image_upload: true,
				..
			}
		) {
		return false;
	}

	job.requirements
		.0
		.iter()
		.all(|requirement| taker.capabilities.contains(requirement))
}

/// Whose `job` is, by ID: its organisation, and the project of its
/// environment. Read when the job is claimed, from the job's own row, so a
/// job queued before its organisation's slug changed, or before the control
/// plane sent IDs at all, is keyed the same as one queued after. `None` for
/// a job with no environment, or whose environment is gone.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn tenant(db: &impl leptoskit_db::Read, job: &Job) -> rpc::Result<Option<Tenant>> {
	let Some(environment) = job.environment_id else {
		return Ok(None);
	};
	let project = Environment::query()
		.filter(|row| row.id.eq(environment))
		.first(db)
		.await?
		.map(|row| row.project_id);

	Ok(project.map(|project| Tenant {
		organization: job.organization_id.uuid(),
		project: project.uuid(),
	}))
}

/// The login a cluster pulls `stored`'s images with, for a release of one
/// this cloud stores.
pub(crate) fn image_pull(services: &Services, stored: &StoredInput) -> Option<ImagePull> {
	let StoredInput::Release(input) = stored else {
		return None;
	};
	let spec = &input.spec.0;
	let images = &services.shipping().images;
	spec.processes.iter().find_map(|process| {
		images.login(
			&process.image.repository,
			spec.environment.organization.id,
			spec.environment.project.id,
		)
	})
}

/// The input a worker gets for `job`: a build's download address is made
/// now, for `ttl`. A build and a publish carry `tenant`, from [`tenant`].
///
/// # Errors
///
/// When the store can't sign an address.
pub(crate) fn assignment_input(
	services: &Services,
	stored: &StoredInput,
	tenant: Option<Tenant>,
	ttl: Duration,
) -> rpc::Result<JobInput> {
	Ok(match stored {
		StoredInput::BuildServer {
			deployment,
			archive_key,
			digest,
			size,
			toolchain,
			targets,
			image_repository,
			image_upload,
			app,
		} => {
			let presigned =
				services
					.shipping()
					.store
					.presign_get(Bucket::Sources, archive_key, ttl)?;
			JobInput::BuildServer(BuildServerInput {
				deployment: deployment.clone(),
				tenant,
				archive: Download {
					url: presigned.url,
					expires_at: presigned.expires_at,
				},
				digest: digest.clone(),
				size: *size,
				toolchain: toolchain.clone(),
				targets: targets.clone(),
				image_repository: image_repository.clone(),
				image_upload: *image_upload,
				app: app.clone(),
			})
		}
		StoredInput::Release(input) => JobInput::Release(input.clone()),
		StoredInput::DestroyEnvironment(input) => JobInput::DestroyEnvironment(input.clone()),
		StoredInput::SuspendEnvironment(input) => JobInput::SuspendEnvironment(input.clone()),
		StoredInput::BackupDatabase(input) => JobInput::BackupDatabase(input.clone()),
		StoredInput::RestoreDatabase(input) => JobInput::RestoreDatabase(input.clone()),
		StoredInput::Publish {
			organization,
			project,
			environment,
			archive_key,
			digest,
			size,
			toolchain,
			stores,
			submit,
			credentials: _,
		} => {
			let presigned =
				services
					.shipping()
					.store
					.presign_get(Bucket::Sources, archive_key, ttl)?;
			JobInput::Publish(PublishInput {
				organization: organization.clone(),
				project: project.clone(),
				environment: environment.clone(),
				tenant,
				archive: Download {
					url: presigned.url,
					expires_at: presigned.expires_at,
				},
				digest: digest.clone(),
				size: *size,
				toolchain: toolchain.clone(),
				stores: stores.clone(),
				submit: *submit,
			})
		}
	})
}

fn build_summary(job: &Job, deployment: Option<DeploymentRef>) -> JobSummary {
	JobSummary {
		id: job.id.uuid(),
		kind: job.kind,
		state: job.state,
		attempt: u32::try_from(job.attempt).unwrap_or(u32::MAX),
		deployment,
		worker: job.worker_id.map(|worker| worker.uuid()),
		lease_expires_at: job.lease_expires_at,
		failure: match &job.outcome.0 {
			Some(
				JobOutcome::DestroyEnvironment(DestroyOutcome::Failed { reason })
				| JobOutcome::SuspendEnvironment(SuspendOutcome::Failed { reason })
				| JobOutcome::BackupDatabase(BackupOutcome::Failed { reason })
				| JobOutcome::RestoreDatabase(RestoreOutcome::Failed { reason })
				| JobOutcome::Publish(PublishOutcome::Failed { reason }),
			) => Some(reason.clone()),
			_ => None,
		},

		created_at: job.created_at,
		updated_at: job.updated_at,
	}
}

/// `job` as operators see it.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn summary(
	db: &impl super::organizations::Directory,
	job: &Job,
) -> rpc::Result<JobSummary> {
	let deployment = match job.deployment_id {
		Some(id) => deployment_ref(db, id).await?,
		None => None,
	};

	Ok(build_summary(job, deployment))
}

/// `jobs` as operators see them, resolving all deployment references in
/// batched queries instead of per-job lookups.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn summaries(
	db: &impl super::organizations::Directory,
	jobs: &[Job],
) -> rpc::Result<Vec<JobSummary>> {
	if jobs.is_empty() {
		return Ok(Vec::new());
	}

	let mut deployment_ids: Vec<Id<Deployment>> =
		jobs.iter().filter_map(|job| job.deployment_id).collect();
	deployment_ids.sort_unstable();
	deployment_ids.dedup();
	let refs = deployment_refs(db, &deployment_ids).await?;

	Ok(jobs
		.iter()
		.map(|job| {
			let deployment = job.deployment_id.and_then(|id| refs.get(&id).cloned());
			build_summary(job, deployment)
		})
		.collect())
}

/// Resolves deployment references for `ids` in batched queries.
async fn deployment_refs(
	db: &impl super::organizations::Directory,
	ids: &[Id<Deployment>],
) -> rpc::Result<HashMap<Id<Deployment>, DeploymentRef>> {
	if ids.is_empty() {
		return Ok(HashMap::new());
	}

	let mut deployments = Vec::with_capacity(ids.len());

	for batch in ids.chunks(IN_LIST_BATCH) {
		deployments.extend(
			Deployment::query()
				.filter(|row| row.id.in_list(batch.to_vec()))
				.all(db)
				.await?,
		);
	}

	if deployments.is_empty() {
		return Ok(HashMap::new());
	}

	let mut organization_ids: Vec<Id<Organization>> =
		deployments.iter().map(|row| row.organization_id).collect();
	organization_ids.sort_unstable();
	organization_ids.dedup();
	let mut organizations: HashMap<Id<Organization>, String> =
		HashMap::with_capacity(organization_ids.len());

	for batch in organization_ids.chunks(IN_LIST_BATCH) {
		for org in Org::all_of(db, batch.to_vec()).await? {
			organizations.insert(org.id, org.slug);
		}
	}

	let mut project_ids: Vec<Id<Project>> = deployments.iter().map(|row| row.project_id).collect();
	project_ids.sort_unstable();
	project_ids.dedup();
	let mut projects: HashMap<Id<Project>, String> = HashMap::with_capacity(project_ids.len());

	for batch in project_ids.chunks(IN_LIST_BATCH) {
		for project in Project::query()
			.filter(|row| row.id.in_list(batch.to_vec()))
			.all(db)
			.await?
		{
			projects.insert(project.id, project.slug);
		}
	}

	let mut environment_ids: Vec<Id<Environment>> =
		deployments.iter().map(|row| row.environment_id).collect();
	environment_ids.sort_unstable();
	environment_ids.dedup();
	let mut environments: HashMap<Id<Environment>, String> =
		HashMap::with_capacity(environment_ids.len());

	for batch in environment_ids.chunks(IN_LIST_BATCH) {
		for environment in Environment::query()
			.filter(|row| row.id.in_list(batch.to_vec()))
			.all(db)
			.await?
		{
			environments.insert(environment.id, environment.name);
		}
	}

	let mut out = HashMap::with_capacity(deployments.len());

	for deployment in deployments {
		let organization = organizations
			.get(&deployment.organization_id)
			.cloned()
			.ok_or_else(|| leptoskit_db::DbError::NotFound {
				table: "tenants".to_owned(),
			})?;
		let project = projects
			.get(&deployment.project_id)
			.cloned()
			.ok_or_else(|| leptoskit_db::DbError::NotFound {
				table: "projects".to_owned(),
			})?;
		let environment = environments
			.get(&deployment.environment_id)
			.cloned()
			.ok_or_else(|| leptoskit_db::DbError::NotFound {
				table: "environments".to_owned(),
			})?;
		out.insert(
			deployment.id,
			DeploymentRef {
				organization,
				project,
				environment,
				number: u64::try_from(deployment.number).unwrap_or_default(),
			},
		);
	}

	Ok(out)
}

/// Names a deployment by its organisation's, project's, and environment's
/// slugs, while it exists.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn deployment_ref(
	db: &impl super::organizations::Directory,
	id: Id<Deployment>,
) -> rpc::Result<Option<DeploymentRef>> {
	let Some(deployment) = Deployment::query()
		.filter(|row| row.id.eq(id))
		.first(db)
		.await?
	else {
		return Ok(None);
	};
	let organization = Org::one(db, deployment.organization_id).await?;
	let project = Project::query()
		.filter(|row| row.id.eq(deployment.project_id))
		.one(db)
		.await?;
	let environment = Environment::query()
		.filter(|row| row.id.eq(deployment.environment_id))
		.one(db)
		.await?;
	Ok(Some(DeploymentRef {
		organization: organization.slug,
		project: project.slug,
		environment: environment.name,
		number: u64::try_from(deployment.number).unwrap_or_default(),
	}))
}

/// Takes a held job back: a build is queued again for another worker while
/// it has attempts left, and fails its deployment when it hasn't; a backup
/// fails; a release, a removal, or a restore becomes unknown. `reason`
/// says why, for the deployment's history.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn lapse(tx: &Tx, mut job: Job, reason: &str) -> rpc::Result<Lapsed> {
	let now = leptoskit_db::now();
	let held_until = job.lease_expires_at.map_or(now, |expires| expires.min(now));
	job.lease_expires_at = None;

	if job.kind == JobKind::BackupDatabase {
		job.state = JobState::Abandoned;
		job.save(tx).await?;
		backups::backup_abandoned(tx, &job, reason).await?;

		return Ok(Lapsed::Abandoned);
	}

	// A publish may have reached a store, so it isn't run again: it fails,
	// saying what is known.
	if job.kind == JobKind::Publish {
		metering::build_ended(tx, &job, held_until).await?;
		job.state = JobState::Abandoned;
		job.outcome = Json(Some(JobOutcome::Publish(PublishOutcome::Failed {
			reason: format!(
				"{reason}; it may have uploaded to a store before it stopped, so check each \
				 store's dashboard before publishing again"
			),
		})));
		job.save(tx).await?;

		return Ok(Lapsed::Abandoned);
	}

	if job.kind != JobKind::BuildServer {
		job.state = JobState::Unknown;
		job.save(tx).await?;

		if job.kind == JobKind::Release {
			deployments::release_unknown(tx, &job, reason).await?;
		}

		return Ok(Lapsed::Unknown);
	}

	// The attempt used a build worker until its lease ended, finished or
	// not: a build that never ends is counted like one that does.
	metering::build_ended(tx, &job, held_until).await?;

	if job.cancel_requested || job.attempt >= job.max_attempts {
		job.state = JobState::Abandoned;
		job.save(tx).await?;
		deployments::build_abandoned(
			tx,
			&job,
			&format!("{reason}, and the build has run {} times", job.attempt),
		)
		.await?;

		return Ok(Lapsed::Abandoned);
	}

	job.state = JobState::Queued;
	job.worker_id = None;
	job.claimed_at = None;
	job.queued_at = leptoskit_db::now();
	let attempt = u32::try_from(job.attempt).unwrap_or(u32::MAX);
	job.save(tx).await?;
	deployments::record(
		tx,
		&job,
		EventKind::Retrying {
			job: job.id.uuid(),
			attempt,
			reason: reason.to_owned(),
		},
	)
	.await?;
	Ok(Lapsed::Requeued)
}

/// What [`lapse`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lapsed {
	Requeued,
	Abandoned,
	Unknown,
}

/// What one sweep did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Swept {
	/// Builds queued again after their lease ran out.
	pub retried: u32,
	/// Builds given up on: out of attempts, or never claimed. Backups
	/// whose worker went quiet, and backups and restores never claimed.
	pub abandoned: u32,
	/// Releases, removals, and restores whose outcome is now unknown.
	pub unknown: u32,
	/// Archives deleted.
	pub archives: u32,
	/// Pieces of images deleted.
	pub images: u32,
	/// Log chunks deleted.
	pub log_chunks: u32,
	/// Expired backups forgotten.
	pub backups: u32,
	/// Subscriptions the payment provider was asked about, because their
	/// paid time ended and nothing was heard.
	pub subscriptions: u32,
	/// Metered usage deltas exported to the payment provider.
	pub meter_exports: u32,
	/// Plan grants ended because their date passed.
	pub plan_grants: u32,
	/// Environments queued for suspension due to spend cap or plan limits.
	pub suspended: u32,
	/// Suspended environments queued to resume after limits cleared.
	pub resumed: u32,
	/// Idle sleeping environments queued for zero-footprint hibernation.
	pub hibernated: u32,
	/// Expired distributed rate-limit window rows pruned.
	pub rate_limit_windows: u32,
	/// Expired update uploads and superseded CodePush/native releases pruned.
	pub updates: u32,
}

/// Runs `work` in a serializable transaction, again when another
/// transaction gets in its way.
///
/// # Errors
///
/// What `work` fails with, or the database's error.
pub(crate) async fn serializable<T, F>(db: &Db, mut work: F) -> rpc::Result<T>
where
	F: for<'a> FnMut(&'a Tx) -> BoxFuture<'a, rpc::Result<T>>,
{
	let mut attempt = 0;

	loop {
		attempt += 1;
		let tx = db.begin_serializable().await?;

		let result = match work(&tx).await {
			Ok(value) => tx.commit().await.map(|()| value).map_err(rpc::Error::from),
			Err(error) => Err(error),
		};

		match result {
			Err(rpc::Error::Contended) if attempt < RETRIES => {}
			result => return result,
		}
	}
}

/// One sweep: see the [module docs](self).
///
/// # Errors
///
/// When the database or the store fails; what it did before stays done.
pub(crate) async fn sweep(services: &Services) -> rpc::Result<Swept> {
	let services = &services.with_pricing(services.db()).await?;
	let db = services.db();
	let now = leptoskit_db::now();
	let settings = services.shipping().settings;
	let batch = settings.sweep_batch();
	let mut swept = Swept::default();
	let mut woke = false;

	let lapsed = Job::query()
		.filter(|job| job.state.eq(JobState::Leased) & job.lease_expires_at.lt(now))
		.order_by(|job| job.lease_expires_at.asc())
		.limit(batch)
		.all(db)
		.await?;

	for candidate in lapsed {
		let id = candidate.id;
		let outcome = serializable(db, move |tx| {
			Box::pin(async move {
				let now = leptoskit_db::now();
				let Some(job) = Job::query()
					.filter(|job| {
						job.id.eq(id)
							& job.state.eq(JobState::Leased)
							& job.lease_expires_at.lt(now)
					})
					.first(tx)
					.await?
				else {
					return Ok(None);
				};
				lapse(tx, job, "its worker's lease ran out").await.map(Some)
			})
		})
		.await?;

		match outcome {
			Some(Lapsed::Requeued) => {
				swept.retried += 1;
				woke = true;
			}
			Some(Lapsed::Abandoned) => swept.abandoned += 1,
			Some(Lapsed::Unknown) => swept.unknown += 1,
			None => {}
		}
	}

	let stale = now - delta(settings.unclaimed_build);
	let unclaimed = Job::query()
		.filter(|job| {
			job.state.eq(JobState::Queued)
				& job
					.kind
					.in_list(vec![JobKind::BuildServer, JobKind::Publish])
				& job.queued_at.lt(stale)
		})
		.limit(batch)
		.all(db)
		.await?;

	for candidate in unclaimed {
		let id = candidate.id;
		let abandoned = serializable(db, move |tx| {
			Box::pin(async move {
				let Some(mut job) = Job::query()
					.filter(|job| job.id.eq(id) & job.state.eq(JobState::Queued))
					.first(tx)
					.await?
				else {
					return Ok(false);
				};
				job.state = JobState::Abandoned;

				if job.kind == JobKind::Publish {
					job.outcome = Json(Some(JobOutcome::Publish(PublishOutcome::Failed {
						reason: "no build worker that can build for these stores claimed it in \
						         time"
							.to_owned(),
					})));
					job.save(tx).await?;
					return Ok(true);
				}

				job.save(tx).await?;
				deployments::build_abandoned(tx, &job, "no build worker claimed it in time")
					.await?;
				Ok(true)
			})
		})
		.await?;
		swept.abandoned += u32::from(abandoned);
	}

	swept.archives = sweep_archives(services, batch).await?;
	swept.images = super::images::sweep(services, batch).await?;
	swept.log_chunks = sweep_logs(services, batch).await?;
	swept.abandoned += backups::sweep_unclaimed(db, batch).await?;
	swept.backups = backups::sweep(db, batch).await?;
	metering::sweep_storage_and_domains(services).await?;
	swept.subscriptions = super::subscriptions::sweep(services).await?;
	// Before metered export and limit enforcement, so both read the plan
	// each organisation is now on.
	let (plan_grants, grants_woke) = super::plans::sweep(services).await?;

	swept.plan_grants = plan_grants;

	swept.meter_exports = super::subscriptions::export_metered_usage(services).await?;
	let (suspended, resumed) = super::billing::enforce_limits(services).await?;
	swept.suspended = suspended;
	swept.resumed = resumed;
	let hibernated = super::billing::hibernate_idle_environments(services).await?;
	swept.hibernated = hibernated;
	swept.rate_limit_windows = super::throttle::prune_expired(db, batch).await?;
	swept.updates = super::updates::sweep(services, batch).await?;

	sweep_expired_pairings(db, batch).await?;
	sweep_terminal_jobs(db, batch).await?;

	if woke || grants_woke || suspended > 0 || resumed > 0 || hibernated > 0 {
		wake(services);
	}

	Ok(swept)
}

/// Retention window for expired worker pairing codes before pruning.
const PAIRING_RETENTION: chrono::TimeDelta = chrono::TimeDelta::hours(24);

/// Retention window for terminal job rows before pruning.
const TERMINAL_JOB_RETENTION: chrono::TimeDelta = chrono::TimeDelta::days(30);

/// Deletes expired worker pairing codes older than [`PAIRING_RETENTION`] so
/// `worker_pairings` stays bounded in long-lived deployments.
async fn sweep_expired_pairings(db: &Db, batch: u64) -> rpc::Result<u32> {
	let cutoff = leptoskit_db::now() - PAIRING_RETENTION;
	let expired = Pairing::query()
		.filter(|row| row.expires_at.lt(cutoff))
		.limit(batch)
		.all(db)
		.await?;

	if expired.is_empty() {
		return Ok(0);
	}

	let ids: Vec<Id<Pairing>> = expired.into_iter().map(|row| row.id).collect();
	let count = u32::try_from(ids.len()).unwrap_or(u32::MAX);
	Pairing::query()
		.filter(|row| row.id.in_list(ids))
		.delete(db)
		.await?;
	Ok(count)
}

/// Deletes terminal job rows (`Done`, `Abandoned`) older than
/// [`TERMINAL_JOB_RETENTION`] so `jobs` never grows unboundedly.
async fn sweep_terminal_jobs(db: &Db, batch: u64) -> rpc::Result<u32> {
	let cutoff = leptoskit_db::now() - TERMINAL_JOB_RETENTION;
	let old = Job::query()
		.filter(|row| {
			row.state.in_list(vec![JobState::Done, JobState::Abandoned]) & row.created_at.lt(cutoff)
		})
		.limit(batch)
		.all(db)
		.await?;

	if old.is_empty() {
		return Ok(0);
	}

	let ids: Vec<Id<Job>> = old.into_iter().map(|row| row.id).collect();
	let count = u32::try_from(ids.len()).unwrap_or(u32::MAX);
	Job::query()
		.filter(|row| row.id.in_list(ids))
		.delete(db)
		.await?;
	Ok(count)
}

/// Deletes archives past their expiry that no deployment in flight uses,
/// and keeps the rest a while longer.
async fn sweep_archives(services: &Services, batch: u64) -> rpc::Result<u32> {
	let db = services.db();
	let now = leptoskit_db::now();
	let keep = delta(services.shipping().settings.archive_keep);
	let expired = SourceArchive::query()
		.filter(|archive| archive.expires_at.lt(now))
		.limit(batch)
		.all(db)
		.await?;
	let mut keys = Vec::new();

	for archive in expired {
		let id = archive.id;
		let gone = serializable(db, move |tx| {
			Box::pin(async move {
				// Read again, and expired again: a `begin_upload` of the
				// same bytes since the candidates were listed renews it.
				let Some(mut archive) = SourceArchive::query()
					.filter(|row| row.id.eq(id) & row.expires_at.lt(leptoskit_db::now()))
					.first(tx)
					.await?
				else {
					return Ok(None);
				};
				let in_use = Deployment::query()
					.filter(|row| {
						row.archive_id.eq(Some(id)) & row.in_flight_environment.is_not_null()
					})
					.exists(tx)
					.await?;

				if in_use {
					archive.expires_at = leptoskit_db::now() + keep;
					archive.save(tx).await?;
					return Ok(None);
				}

				let key = super::storage::archive_key(
					archive.organization_id.uuid(),
					archive.id.uuid(),
					&Digest::parse(&archive.digest)
						.map_err(|_| rpc::Error::server("an archive's digest is malformed"))?,
				);
				archive.destroy(tx).await?;
				Ok(Some(key))
			})
		})
		.await?;

		if let Some(key) = gone {
			// The row is gone first: an object without one is unreachable.
			// The key is this row's own, so a later upload of the same bytes,
			// which makes a new row, writes a key this can't delete.
			keys.push(key);
		}
	}

	delete_objects(&services.shipping().store, Bucket::Sources, keys).await
}

/// Deletes log chunks past their retention, and their objects.
async fn sweep_logs(services: &Services, batch: u64) -> rpc::Result<u32> {
	let db = services.db();
	let now = leptoskit_db::now();
	let expired = LogChunk::query()
		.filter(|chunk| chunk.expires_at.lt(now))
		.limit(batch)
		.all(db)
		.await?;
	let mut keys = Vec::new();

	for chunk in expired {
		let id = chunk.id;
		let gone = serializable(db, move |tx| {
			Box::pin(async move {
				let Some(chunk) = LogChunk::query()
					.filter(|row| row.id.eq(id))
					.first(tx)
					.await?
				else {
					return Ok(None);
				};

				// A chunk stops counting against its organisation's log cap as
				// it goes.
				let organization = chunk.organization_id;

				if let Some(mut usage) = OrgMeteringState::query()
					.filter(|usage| usage.organization_id.eq(organization))
					.first(tx)
					.await?
				{
					match chunk.kind {
						LogKind::Build => {
							usage.log_bytes = (usage.log_bytes - chunk.bytes).max(0);
						}
						LogKind::Runtime => {
							usage.runtime_log_bytes =
								(usage.runtime_log_bytes - chunk.bytes).max(0);
						}
					}

					usage.save(tx).await?;
				}

				let key = chunk.object_key.clone();
				chunk.destroy(tx).await?;
				Ok(Some(key))
			})
		})
		.await?;

		if let Some(key) = gone {
			keys.push(key);
		}
	}

	delete_objects(&services.shipping().store, Bucket::Logs, keys).await
}

/// Deletes `keys` from `bucket` concurrently with bounded parallelism,
/// returning how many objects were deleted.
pub(crate) async fn delete_objects(
	store: &super::storage::ObjectStore,
	bucket: Bucket,
	keys: Vec<String>,
) -> rpc::Result<u32> {
	if keys.is_empty() {
		return Ok(0);
	}

	let count = u32::try_from(keys.len()).unwrap_or(u32::MAX);
	futures::stream::iter(keys)
		.map(|key| async move {
			store.delete(bucket, &key).await?;
			Ok::<(), rpc::Error>(())
		})
		.buffer_unordered(MAX_CONCURRENT_SWEEP_DELETES)
		.try_collect::<Vec<()>>()
		.await?;
	Ok(count)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn job(kind: JobKind, organization: Id<Organization>, requirements: &[&str]) -> Job {
		let now = leptoskit_db::now();
		Job {
			id: Id::new(),
			kind,
			state: JobState::Queued,
			organization_id: organization,
			deployment_id: None,
			environment_id: None,
			cluster_id: None,
			requirements: Json(requirements.iter().map(|&value| value.to_owned()).collect()),
			input: Json(StoredInput::DestroyEnvironment(DestroyEnvironmentInput {
				environment: crate::workers::RuntimeValue(
					leptoskit_cloud_runtime::EnvironmentRef {
						organization: named("acme"),
						project: named("notes"),
						environment: named("production"),
					},
				),
				database: None,
				database_shard: None,
				notifications: None,
				analytics: None,
			})),
			attempt: 0,
			max_attempts: 1,
			cancel_requested: false,
			worker_id: None,
			lease_expires_at: None,
			claimed_at: None,
			log_bytes: 0,
			outcome: Json(None),
			queued_at: now,
			created_at: now,
			updated_at: now,
		}
	}

	fn named(slug: &str) -> leptoskit_cloud_runtime::NamedRef {
		leptoskit_cloud_runtime::NamedRef {
			slug: slug.to_owned(),
			id: uuid::Uuid::now_v7(),
		}
	}

	#[test]
	fn a_worker_takes_its_role_pool_cluster_and_capabilities() {
		let acme = Id::new();
		let other = Id::new();
		let capabilities = ["linux-x86_64".to_owned()];
		let shared = Taker {
			role: WorkerRole::Build,
			organization: None,
			cluster: None,
			capabilities: &capabilities,
			image_uploads: true,
		};
		let dedicated = Taker {
			organization: Some(acme),
			..shared
		};

		assert!(takes(&shared, &job(JobKind::BuildServer, acme, &[])));
		assert!(takes(
			&shared,
			&job(JobKind::BuildServer, other, &["linux-x86_64"])
		));
		assert!(!takes(
			&shared,
			&job(JobKind::BuildServer, other, &["macos"])
		));
		assert!(takes(&dedicated, &job(JobKind::BuildServer, acme, &[])));
		assert!(!takes(&dedicated, &job(JobKind::BuildServer, other, &[])));
		assert!(!takes(&shared, &job(JobKind::Release, acme, &[])));

		let cluster = Id::new();
		let cluster_worker = Taker {
			role: WorkerRole::Cluster,
			organization: None,
			cluster: Some(cluster),
			capabilities: &[],
			image_uploads: false,
		};
		let mut release = job(JobKind::Release, acme, &[]);
		assert!(!takes(&cluster_worker, &release));
		release.cluster_id = Some(cluster);
		assert!(takes(&cluster_worker, &release));
		release.cluster_id = Some(Id::new());
		assert!(!takes(&cluster_worker, &release));

		assert!(!takes(
			&cluster_worker,
			&job(JobKind::BuildServer, acme, &[])
		));
	}

	#[tokio::test]
	async fn sweep_prunes_expired_pairings_and_old_terminal_jobs_and_cascades_metering() {
		let db = leptoskit_db::testing::sqlite_migrated(crate::MIGRATIONS).await;
		let now = leptoskit_db::now();

		// 1. Expired pairings past PAIRING_RETENTION (24h) are pruned; recent &
		// active pairings stay.
		let old_pairing = crate::tables::NewPairing {
			code_hash: vec![1; 32],
			role: WorkerRole::Build,
			organization_id: None,
			cluster_id: None,
			expires_at: now - PAIRING_RETENTION - chrono::TimeDelta::hours(1),
			used_at: None,
			uses_left: 1,
		}
		.insert(&db)
		.await
		.expect("old pairing");
		let recent_expired = crate::tables::NewPairing {
			code_hash: vec![2; 32],
			role: WorkerRole::Build,
			organization_id: None,
			cluster_id: None,
			expires_at: now - chrono::TimeDelta::hours(1),
			used_at: None,
			uses_left: 1,
		}
		.insert(&db)
		.await
		.expect("recent expired pairing");
		let active_pairing = crate::tables::NewPairing {
			code_hash: vec![3; 32],
			role: WorkerRole::Build,
			organization_id: None,
			cluster_id: None,
			expires_at: now + chrono::TimeDelta::minutes(10),
			used_at: None,
			uses_left: 1,
		}
		.insert(&db)
		.await
		.expect("active pairing");

		assert_eq!(sweep_expired_pairings(&db, 100).await.expect("prune"), 1);
		let remaining_pairings: Vec<Id<Pairing>> = Pairing::query()
			.all(&db)
			.await
			.expect("pairings")
			.into_iter()
			.map(|p| p.id)
			.collect();
		assert!(!remaining_pairings.contains(&old_pairing.id));
		assert!(remaining_pairings.contains(&recent_expired.id));
		assert!(remaining_pairings.contains(&active_pairing.id));

		// 2. Old Done & Abandoned jobs past TERMINAL_JOB_RETENTION (30d) are
		// pruned; recent terminal jobs and old active/Unknown jobs stay.
		let org = super::super::organizations::made(&db, "prune-org", "hobby").await;
		let insert_job = |state: JobState, age_days: i64| {
			let db = db.clone();
			let org_id = org.id;
			async move {
				let created = now - chrono::TimeDelta::days(age_days);
				let row = NewJob {
					kind: JobKind::DestroyEnvironment,
					state,
					organization_id: org_id,
					deployment_id: None,
					environment_id: None,
					cluster_id: None,
					requirements: Json(Vec::new()),
					input: job(JobKind::DestroyEnvironment, org_id, &[]).input,
					attempt: 1,
					max_attempts: 1,
					cancel_requested: false,
					worker_id: None,
					lease_expires_at: None,
					claimed_at: None,
					log_bytes: 0,
					outcome: Json(None),
					queued_at: created,
				}
				.insert(&db)
				.await
				.expect("insert job");
				Job::update()
					.filter(|r| r.id.eq(row.id))
					.set(|r| r.created_at, created)
					.run(&db)
					.await
					.expect("age job");
				row.id
			}
		};
		let old_done = insert_job(JobState::Done, 31).await;
		let old_abandoned = insert_job(JobState::Abandoned, 31).await;
		let recent_done = insert_job(JobState::Done, 5).await;
		let old_unknown = insert_job(JobState::Unknown, 45).await;
		let old_queued = insert_job(JobState::Queued, 45).await;

		assert_eq!(sweep_terminal_jobs(&db, 100).await.expect("prune jobs"), 2);
		let remaining_jobs: Vec<Id<Job>> = Job::query()
			.all(&db)
			.await
			.expect("jobs")
			.into_iter()
			.map(|j| j.id)
			.collect();
		assert!(!remaining_jobs.contains(&old_done));
		assert!(!remaining_jobs.contains(&old_abandoned));
		assert!(remaining_jobs.contains(&recent_done));
		assert!(remaining_jobs.contains(&old_unknown));
		assert!(remaining_jobs.contains(&old_queued));

		// 3. Deleting an organization cascades to OrgMeteringState (no orphan leak).
		crate::tables::NewOrgMeteringState {
			organization_id: org.id,
			log_bytes: 4096,
			runtime_log_bytes: 1024,
			object_storage_metered_at: Some(now),
			object_storage_carry: 500,
		}
		.insert(&db)
		.await
		.expect("metering state");
		let system = db.system("test: delete org");
		let tx = system.begin().await.expect("tx");
		leptoskit_auth::organization_rows(&tx)
			.delete(org.id)
			.await
			.expect("delete org");
		tx.commit().await.expect("commit");
		assert!(
			OrgMeteringState::query()
				.filter(|row| row.organization_id.eq(org.id))
				.first(&db)
				.await
				.expect("query metering")
				.is_none(),
			"OrgMeteringState must cascade when its organization is deleted"
		);
	}

	#[expect(
		clippy::too_many_lines,
		reason = "end-to-end migration backfill test seeds every superseded table before upgrading"
	)]
	#[tokio::test]
	async fn schema_simplification_migration_backfills_existing_rows_losslessly() {
		use leptoskit_db::Connection as _;
		use leptoskit_db::Statement;
		use leptoskit_db::Value;

		let split = crate::MIGRATIONS
			.iter()
			.position(|m| m.name.ends_with("_schema_simplification"))
			.expect("schema_simplification migration present");
		let db = leptoskit_db::testing::sqlite_migrated(&crate::MIGRATIONS[..split]).await;
		let ts = "2026-11-15T12:00:00Z";

		let org_a = uuid::Uuid::now_v7();
		let org_b = uuid::Uuid::now_v7();
		let orphan_org = uuid::Uuid::now_v7();

		for (id, slug) in [(org_a, "org-a"), (org_b, "org-b")] {
			db.execute(Statement {
				sql: "INSERT INTO auth_organizations \
				      (id, slug, name, require_sso, require_second_step, created_at, \
				      updated_at) VALUES (?1, ?2, ?2, 0, 0, ?3, ?3)"
					.into(),
				args: vec![
					Value::Uuid(id),
					Value::Text(slug.into()),
					Value::Text(ts.into()),
				],
			})
			.await
			.expect("insert org");
		}

		// Waitlist + CloudGrant rows: 1 waiting, 1 waitlisted+granted, 1 standalone grant.
		let acct_waiting = uuid::Uuid::now_v7();
		let acct_both = uuid::Uuid::now_v7();
		let acct_grant_only = uuid::Uuid::now_v7();
		let wait_id = uuid::Uuid::now_v7();
		let both_id = uuid::Uuid::now_v7();
		let grant_only_id = uuid::Uuid::now_v7();
		db.execute(Statement {
			sql: "INSERT INTO waitlist_entries (id, account_id, email, joined_at) VALUES (?1, ?2, \
			      ?3, ?4)"
				.into(),
			args: vec![
				Value::Uuid(wait_id),
				Value::Uuid(acct_waiting),
				Value::Text("wait@example.com".into()),
				Value::Text(ts.into()),
			],
		})
		.await
		.expect("waitlist 1");
		db.execute(Statement {
			sql: "INSERT INTO waitlist_entries (id, account_id, email, joined_at) VALUES (?1, ?2, \
			      ?3, ?4)"
				.into(),
			args: vec![
				Value::Uuid(both_id),
				Value::Uuid(acct_both),
				Value::Text("both@example.com".into()),
				Value::Text(ts.into()),
			],
		})
		.await
		.expect("waitlist 2");

		for (id, acct) in [
			(uuid::Uuid::now_v7(), acct_both),
			(grant_only_id, acct_grant_only),
		] {
			db.execute(Statement {
				sql: "INSERT INTO cloud_grants (id, account_id, created_at) VALUES (?1, ?2, ?3)"
					.into(),
				args: vec![Value::Uuid(id), Value::Uuid(acct), Value::Text(ts.into())],
			})
			.await
			.expect("cloud grant");
		}

		// MeterState + LogUsage (including an orphaned log_usage row for a deleted org).
		db.execute(Statement {
			sql: "INSERT INTO meter_states (id, organization_id, object_storage_metered_at, \
			      object_storage_carry, created_at, updated_at) VALUES (?1, ?2, ?3, 777, ?3, ?3)"
				.into(),
			args: vec![
				Value::Uuid(uuid::Uuid::now_v7()),
				Value::Uuid(org_a),
				Value::Text(ts.into()),
			],
		})
		.await
		.expect("meter state");
		for (org, bytes, runtime) in [
			(org_a, 1000_i64, Some(250_i64)),
			(org_b, 500_i64, None),
			(orphan_org, 9999_i64, Some(100_i64)),
		] {
			db.execute(Statement {
				sql: "INSERT INTO log_usage (id, organization_id, bytes, runtime_bytes) VALUES \
				      (?1, ?2, ?3, ?4)"
					.into(),
				args: vec![
					Value::Uuid(uuid::Uuid::now_v7()),
					Value::Uuid(org),
					Value::Int(bytes),
					runtime.map_or(Value::Null, Value::Int),
				],
			})
			.await
			.expect("log usage");
		}

		// BillingAccounts: org_a is Solana (6 legacy cols); org_b is Stripe with hold + 2 periods.
		db.execute(Statement {
			sql: "INSERT INTO billing_accounts (id, organization_id, provider, subscription, \
			      status, solana_subscriber, solana_plan_pda, solana_delegation_pda, \
			      solana_authority_pda, solana_mint, solana_tx_signature, subscribed_plan, \
			      created_at, updated_at) VALUES (?1, ?2, 'solana', NULL, 'active', 'subW', \
			      'planP', 'delP', 'authP', 'mintM', 'sigS', 'pro', ?3, ?3)"
				.into(),
			args: vec![
				Value::Uuid(uuid::Uuid::now_v7()),
				Value::Uuid(org_a),
				Value::Text(ts.into()),
			],
		})
		.await
		.expect("solana billing account");
		db.execute(Statement {
			sql: "INSERT INTO billing_accounts (id, organization_id, provider, customer, \
			      subscription, status, subscribed_plan, created_at, updated_at) VALUES (?1, ?2, \
			      'stripe', 'cus_b', 'sub_b', 'active', 'pro', ?3, ?3)"
				.into(),
			args: vec![
				Value::Uuid(uuid::Uuid::now_v7()),
				Value::Uuid(org_b),
				Value::Text(ts.into()),
			],
		})
		.await
		.expect("stripe billing account");
		db.execute(Statement {
			sql: "INSERT INTO subscription_reconcile_holds (id, subscription, organization_id, \
			      created_at) VALUES (?1, 'sub_b', ?2, ?3)"
				.into(),
			args: vec![
				Value::Uuid(uuid::Uuid::now_v7()),
				Value::Uuid(org_b),
				Value::Text(ts.into()),
			],
		})
		.await
		.expect("reconcile hold");

		for period in ["2026-11", "2026-10"] {
			db.execute(Statement {
				sql: "INSERT INTO pending_export_periods (id, organization_id, period, \
				      created_at) VALUES (?1, ?2, ?3, ?4)"
					.into(),
				args: vec![
					Value::Uuid(uuid::Uuid::now_v7()),
					Value::Uuid(org_b),
					Value::Text(period.into()),
					Value::Text(ts.into()),
				],
			})
			.await
			.expect("pending period");
		}

		// MeterExports + PendingMeterExports: 1 existing row + 1 brand-new meter row.
		db.execute(Statement {
			sql: "INSERT INTO meter_exports (id, organization_id, period, meter, \
			      exported_quantity, created_at, updated_at) VALUES (?1, ?2, '2026-11', \
			      'build_minutes_linux', 40, ?3, ?3)"
				.into(),
			args: vec![
				Value::Uuid(uuid::Uuid::now_v7()),
				Value::Uuid(org_b),
				Value::Text(ts.into()),
			],
		})
		.await
		.expect("meter export");
		for (meter, id_key, delta, target) in [
			("build_minutes_linux", "lk:existing", 10_i64, 50_i64),
			("egress_mb", "lk:new", 25_i64, 25_i64),
		] {
			db.execute(Statement {
				sql: "INSERT INTO pending_meter_exports (id, organization_id, period, meter, \
				      identifier, delta, target_quantity, event_timestamp, created_at) VALUES \
				      (?1, ?2, '2026-11', ?3, ?4, ?5, ?6, ?7, ?7)"
					.into(),
				args: vec![
					Value::Uuid(uuid::Uuid::now_v7()),
					Value::Uuid(org_b),
					Value::Text(meter.into()),
					Value::Text(id_key.into()),
					Value::Int(delta),
					Value::Int(target),
					Value::Text(ts.into()),
				],
			})
			.await
			.expect("pending meter export");
		}

		// Apply schema_simplification and verify lossless typed deserialization!
		db.migrate(crate::MIGRATIONS)
			.await
			.expect("apply schema_simplification");

		// Verify CloudAdmission
		let admissions = crate::tables::CloudAdmission::query()
			.all(&db)
			.await
			.expect("admissions");
		assert_eq!(admissions.len(), 3);
		let w = admissions
			.iter()
			.find(|a| a.account_id.uuid() == acct_waiting)
			.expect("waiting");
		assert_eq!(w.id.uuid(), wait_id);
		assert!(w.waitlist_joined_at.is_some() && w.admitted_at.is_none());
		let b = admissions
			.iter()
			.find(|a| a.account_id.uuid() == acct_both)
			.expect("both");
		assert_eq!(b.id.uuid(), both_id);
		assert!(b.waitlist_joined_at.is_some() && b.admitted_at.is_some());

		let g = admissions
			.iter()
			.find(|a| a.account_id.uuid() == acct_grant_only)
			.expect("grant only");
		assert_eq!(g.id.uuid(), grant_only_id);
		assert!(g.waitlist_joined_at.is_none() && g.admitted_at.is_some());

		// Verify OrgMeteringState (and orphan filtered out)
		let metering = OrgMeteringState::query().all(&db).await.expect("metering");
		assert_eq!(metering.len(), 2, "orphaned log_usage row must be dropped");
		let ma = metering
			.iter()
			.find(|m| m.organization_id.uuid() == org_a)
			.expect("org_a metering");
		assert_eq!(
			(ma.log_bytes, ma.runtime_log_bytes, ma.object_storage_carry),
			(1000, 250, 777)
		);
		assert!(ma.object_storage_metered_at.is_some());
		let mb = metering
			.iter()
			.find(|m| m.organization_id.uuid() == org_b)
			.expect("org_b metering");
		assert_eq!(
			(mb.log_bytes, mb.runtime_log_bytes, mb.object_storage_carry),
			(500, 0, 0)
		);
		assert!(mb.object_storage_metered_at.is_none());

		// Verify BillingAccount Solana JSON + Stripe reconcile_held & pending_export_periods
		let ba_a = crate::tables::BillingAccount::query()
			.filter(|r| r.organization_id.eq(Id::from_uuid(org_a)))
			.one(&db)
			.await
			.expect("ba_a");
		assert_eq!(ba_a.subscription.as_deref(), Some("solana:delP"));
		assert!(!ba_a.reconcile_held);
		assert_eq!(
			ba_a.solana.expect("solana json").0,
			crate::tables::SolanaSubscriptionRecord {
				subscriber: "subW".into(),
				plan_pda: "planP".into(),
				authority_pda: "authP".into(),
				mint: "mintM".into(),
				tx_signature: Some("sigS".into()),
			}
		);
		let ba_b = crate::tables::BillingAccount::query()
			.filter(|r| r.organization_id.eq(Id::from_uuid(org_b)))
			.one(&db)
			.await
			.expect("ba_b");
		assert!(ba_b.reconcile_held);
		assert_eq!(
			ba_b.pending_export_periods.expect("periods").0,
			vec!["2026-10".to_owned(), "2026-11".to_owned()]
		);

		// Verify MeterExport.pending backfill (both merged existing + inserted new)
		let exports = crate::tables::MeterExport::query()
			.filter(|r| r.organization_id.eq(Id::from_uuid(org_b)))
			.all(&db)
			.await
			.expect("exports");
		assert_eq!(exports.len(), 2);
		let ex_existing = exports
			.iter()
			.find(|e| e.meter == "build_minutes_linux")
			.expect("existing meter");
		assert_eq!(ex_existing.exported_quantity, 40);
		let p1 = ex_existing.pending.as_ref().expect("pending 1").0.clone();
		assert_eq!(
			(p1.identifier.as_str(), p1.delta, p1.target_quantity),
			("lk:existing", 10, 50)
		);
		let ex_new = exports
			.iter()
			.find(|e| e.meter == "egress_mb")
			.expect("new meter");
		assert_eq!(ex_new.exported_quantity, 0);

		let p2 = ex_new.pending.as_ref().expect("pending 2").0.clone();
		assert_eq!(
			(p2.identifier.as_str(), p2.delta, p2.target_quantity),
			("lk:new", 25, 25)
		);
	}

	#[tokio::test]
	async fn jobs_summaries_handles_empty_sets_and_matches_single_summary() {
		let db = leptoskit_db::testing::sqlite_migrated(crate::MIGRATIONS).await;
		let system = db.system("test: job summaries");

		assert!(summaries(&system, &[]).await.expect("empty").is_empty());

		let org = super::super::organizations::made(&db, "jobs-batch-org", "hobby").await;
		let mut job_without_deployment = job(JobKind::DestroyEnvironment, org.id, &[]);
		job_without_deployment.deployment_id = None;
		let mut job_with_deleted_deployment = job(JobKind::BuildServer, org.id, &[]);
		job_with_deleted_deployment.deployment_id = Some(Id::new());

		let rows = [job_without_deployment, job_with_deleted_deployment];
		let batched = summaries(&system, &rows).await.expect("batched");
		assert_eq!(batched.len(), 2);

		for (row, item) in rows.iter().zip(&batched) {
			let single = summary(&system, row).await.expect("single");
			assert_eq!(&single, item);
		}
	}

	#[tokio::test]
	async fn delete_objects_deletes_multiple_keys_concurrently_and_handles_empty() {
		use super::super::storage::ObjectStore;
		use super::super::storage::StorageConfig;
		use super::super::storage::log_key;

		let dir = tempfile::tempdir().expect("temp storage");
		let store = ObjectStore::new(
			&StorageConfig::Local {
				directory: dir.path().to_owned(),
			},
			"http://127.0.0.1",
		)
		.expect("local store");

		assert_eq!(
			delete_objects(&store, Bucket::Logs, Vec::new())
				.await
				.expect("empty delete"),
			0
		);

		let org_id = uuid::Uuid::now_v7();
		let env_id = uuid::Uuid::now_v7();
		let mut keys = Vec::new();

		for index in 0..24 {
			let key = log_key(org_id, env_id, uuid::Uuid::now_v7());
			store
				.put(Bucket::Logs, &key, format!("object-{index}").into_bytes())
				.await
				.expect("put");
			keys.push(key);
		}

		let deleted = delete_objects(&store, Bucket::Logs, keys.clone())
			.await
			.expect("concurrent delete");
		assert_eq!(deleted, 24);

		for key in &keys {
			assert_eq!(store.get(Bucket::Logs, key).await.expect("get"), None);
		}
	}
}
