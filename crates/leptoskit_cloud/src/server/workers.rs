//! The bodies of [`crate::workers`]'s operations: pairing, and the job
//! protocol.
//!
//! Every operation but `pair` takes a worker's key and nothing else
//! ([`identity::worker`](super::identity::worker)), and a worker touches
//! only the jobs it holds: a job it doesn't hold, or doesn't hold any more,
//! answers `job_not_held`, the same as one that doesn't exist.

use std::collections::HashMap;
use std::time::Duration;

use futures::StreamExt as _;
use futures::TryStreamExt as _;
use leptoskit_cloud_runtime::LogLine;
use leptoskit_cloud_runtime::Observed;
use leptoskit_cloud_runtime::ProcessState;
use leptoskit_db::Id;
use leptoskit_db::Json;
use leptoskit_db::Tx;
use leptoskit_rpc as rpc;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use super::audit;
use super::delta;
use super::identity::WorkerCaller;
use super::identity::worker;
use super::jobs;
use super::jobs::Taker;
use super::logs;
use super::logs::StoredLine;
use super::secret;
use super::services;
use super::storage::Bucket;
use super::storage::log_key;
use super::vault::Place;
use crate::operator::JobState;
use crate::tables::Job;
use crate::tables::LogChunk;
use crate::tables::LogKind;
use crate::tables::NewLogChunk;
use crate::tables::NewOrgMeteringState;
use crate::tables::NewStatusReport;
use crate::tables::NewWorker;
use crate::tables::OrgMeteringState;
use crate::tables::Pairing;
use crate::tables::Placement;
use crate::tables::StatusReport;
use crate::tables::Worker;
use crate::workers::Assignment;
use crate::workers::BackupOutcome;
use crate::workers::BuildOutcome;
use crate::workers::ClusterEnvironment;
use crate::workers::DestroyOutcome;
use crate::workers::Finished;
use crate::workers::JobKind;
use crate::workers::JobOutcome;
use crate::workers::MAX_BUILD_LOG_CHUNKS;
use crate::workers::MAX_LOG_BYTES;
use crate::workers::MAX_LOG_LINES;
use crate::workers::MAX_STATUS_BATCH;
use crate::workers::MAX_STATUS_LOG_LINES;
use crate::workers::MAX_WAIT_SECONDS;
use crate::workers::PairedWorker;
use crate::workers::PublishOutcome;
use crate::workers::PublishReport;
use crate::workers::ReleaseOutcome;
use crate::workers::Renewed;
use crate::workers::RestoreOutcome;
use crate::workers::RuntimeValue;
use crate::workers::StatusBatchItem;
use crate::workers::StatusBatchReport;
use crate::workers::StatusReceived;
use crate::workers::SuspendOutcome;
use crate::workers::SuspendReason;
use crate::workers::WORKER_KEY_PREFIX;
use crate::workers::WORKER_LOOKUP_LEN;
use crate::workers::WORKER_SECRET_LEN;
use crate::workers::WorkerRole;
use crate::workers::WorkerSummary;
use crate::workers::check_capabilities;
use crate::workers::is_pairing_code;

/// The longest name a worker may have.
const MAX_NAME_LEN: usize = 64;

/// How often a waiting `claim` looks again when nothing wakes it: another
/// server may have queued a job.
const POLL: Duration = Duration::from_secs(1);

/// How many queued jobs one claim reads at a time. It reads page after page
/// until it finds one this worker may take, so jobs it may not take, however
/// many, never hide one it may.
const CANDIDATES: u64 = 100;

/// Maximum concurrent object-store writes for log chunks.
const MAX_CONCURRENT_LOG_PUTS: usize = 16;

/// Maximum IDs per batched `IN (...)` lookup, below SQLite's parameter limit.
const IN_LIST_BATCH: usize = 500;

fn not_held(job: Uuid) -> rpc::Error {
	rpc::Error::not_found(format!(
		"job_not_held: this worker doesn't hold job {job}; its lease may have run out"
	))
}

fn pairing_invalid() -> rpc::Error {
	rpc::Error::not_found(
		"pairing_invalid: that pairing code is unknown, used, or expired; ask an operator for a \
		 new one",
	)
}

fn build_summary(
	worker: &Worker,
	organization: Option<String>,
	cluster: Option<String>,
) -> WorkerSummary {
	WorkerSummary {
		id: worker.id.uuid(),
		name: worker.name.clone(),
		role: worker.role,
		prefix: worker.prefix.clone(),
		organization,
		cluster,
		capabilities: worker.capabilities.0.clone(),
		paired_at: worker.created_at,
		last_seen_at: worker.last_seen_at,
		revoked_at: worker.revoked_at,
	}
}

/// `worker` as operators see it, with its organisation's and cluster's
/// names.
pub(crate) async fn summary(
	db: &impl super::organizations::Directory,
	worker: &Worker,
) -> rpc::Result<WorkerSummary> {
	let organization = match worker.organization_id {
		Some(id) => super::organizations::Org::find(db, id)
			.await?
			.map(|row| row.slug),
		None => None,
	};

	let cluster = match worker.cluster_id {
		Some(id) => crate::tables::Cluster::query()
			.filter(|row| row.id.eq(id))
			.first(db)
			.await?
			.map(|row| row.name),
		None => None,
	};

	Ok(build_summary(worker, organization, cluster))
}

/// `workers` as operators see them, resolving organisation slugs and cluster
/// names in batched queries instead of per-worker lookups.
pub(crate) async fn summaries(
	db: &impl super::organizations::Directory,
	workers: &[Worker],
) -> rpc::Result<Vec<WorkerSummary>> {
	if workers.is_empty() {
		return Ok(Vec::new());
	}

	let mut organization_ids: Vec<Id<leptoskit_auth::Organization>> = workers
		.iter()
		.filter_map(|worker| worker.organization_id)
		.collect();
	organization_ids.sort_unstable();
	organization_ids.dedup();

	let mut organizations: HashMap<Id<leptoskit_auth::Organization>, String> =
		HashMap::with_capacity(organization_ids.len());

	for batch in organization_ids.chunks(IN_LIST_BATCH) {
		for org in super::organizations::Org::all_of(db, batch.to_vec()).await? {
			organizations.insert(org.id, org.slug);
		}
	}

	let mut cluster_ids: Vec<Id<crate::tables::Cluster>> = workers
		.iter()
		.filter_map(|worker| worker.cluster_id)
		.collect();
	cluster_ids.sort_unstable();
	cluster_ids.dedup();

	let mut clusters: HashMap<Id<crate::tables::Cluster>, String> =
		HashMap::with_capacity(cluster_ids.len());

	for batch in cluster_ids.chunks(IN_LIST_BATCH) {
		for cluster in crate::tables::Cluster::query()
			.filter(|row| row.id.in_list(batch.to_vec()))
			.all(db)
			.await?
		{
			clusters.insert(cluster.id, cluster.name);
		}
	}

	Ok(workers
		.iter()
		.map(|worker| {
			let organization = worker
				.organization_id
				.and_then(|id| organizations.get(&id).cloned());
			let cluster = worker.cluster_id.and_then(|id| clusters.get(&id).cloned());
			build_summary(worker, organization, cluster)
		})
		.collect())
}

pub(crate) async fn pair(
	cx: &rpc::ActionCx,
	code: String,
	name: String,
	capabilities: Vec<String>,
) -> rpc::Result<PairedWorker> {
	cx.mutate(PairWorker {
		code,
		name,
		capabilities,
	})
	.await
}

/// `pair`'s writes, in one transaction. Never registered, so it never has
/// a receipt: its answer holds the key.
#[derive(Clone, Serialize, Deserialize)]
struct PairWorker {
	code: String,
	name: String,
	capabilities: Vec<String>,
}

impl rpc::Operation for PairWorker {
	type Context = rpc::MutationCx;
	type Output = PairedWorker;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "pair";

	fn run(self, cx: &rpc::MutationCx) -> impl Future<Output = rpc::Result<PairedWorker>> + Send {
		pair_worker(cx, self)
	}
}

async fn pair_worker(cx: &rpc::MutationCx, args: PairWorker) -> rpc::Result<PairedWorker> {
	let PairWorker {
		code,
		name,
		capabilities,
	} = args;
	let code = code.trim();

	if !is_pairing_code(code) {
		return Err(pairing_invalid());
	}

	let hash = secret::hash(code);
	let now = leptoskit_db::now();
	let Some(mut pairing) = Pairing::query()
		.filter(|pairing| pairing.code_hash.eq(hash.clone()))
		.first(cx.tx())
		.await?
		.filter(|pairing| pairing.uses_left > 0 && pairing.expires_at > now)
	else {
		return Err(pairing_invalid());
	};
	let name = name.trim().to_owned();

	if name.is_empty() || name.chars().count() > MAX_NAME_LEN || name.chars().any(char::is_control)
	{
		return Err(rpc::Error::invalid(format!(
			"invalid_name: a worker's name has 1 to {MAX_NAME_LEN} characters and no control \
			 characters"
		)));
	}

	let capabilities = check_capabilities(capabilities)
		.map_err(|error| rpc::Error::invalid(format!("invalid_capabilities: {error}")))?;
	let lookup = secret::random_hex(WORKER_LOOKUP_LEN / 2)
		.map_err(|_| rpc::Error::server("no randomness to make a key with"))?;
	let worker_secret = secret::random_hex(WORKER_SECRET_LEN / 2)
		.map_err(|_| rpc::Error::server("no randomness to make a key with"))?;
	let worker = NewWorker {
		name,
		role: pairing.role,
		organization_id: pairing.organization_id,
		cluster_id: pairing.cluster_id,
		prefix: lookup.clone(),
		secret_hash: secret::hash(&worker_secret),
		capabilities: Json(capabilities),
		last_seen_at: None,
		revoked_at: None,
	}
	.insert(cx.tx())
	.await?;

	if pairing.used_at.is_none() {
		pairing.used_at = Some(now);
	}

	pairing.uses_left -= 1;
	pairing.save(cx.tx()).await?;

	audit::record_system(
		cx.tx(),
		"worker.pair",
		Some(format!("{} {} ({})", worker.id, worker.name, worker.role)),
	)
	.await?;
	let services = services(cx.context())?;
	Ok(PairedWorker {
		worker: summary(cx.tx(), &worker).await?,
		key: format!("{WORKER_KEY_PREFIX}{lookup}_{worker_secret}"),
		lease_seconds: services.shipping().settings.lease_seconds(),
	})
}

pub(crate) async fn claim(
	cx: &rpc::ActionCx,
	wait_seconds: Option<u32>,
	max_in_flight: Option<u32>,
	image_uploads: bool,
) -> rpc::Result<Option<Assignment>> {
	worker(cx.context())?;
	let services = services(cx.context())?.clone();
	let wait = Duration::from_secs(u64::from(
		wait_seconds.unwrap_or_default().min(MAX_WAIT_SECONDS),
	));
	let deadline = tokio::time::Instant::now() + wait;

	loop {
		let notified = services.shipping().jobs.notified();
		tokio::pin!(notified);
		notified.as_mut().enable();

		if let Some(assignment) = Box::pin(cx.mutate(ClaimJob {
			max_in_flight,
			image_uploads,
		}))
		.await?
		{
			return Ok(Some(assignment));
		}

		let now = tokio::time::Instant::now();

		if now >= deadline {
			return Ok(None);
		}

		let pause = (deadline - now).min(POLL);
		tokio::select! {
			() = &mut notified => {}
			() = tokio::time::sleep(pause) => {}
		}
	}
}

/// One attempt to claim, in one transaction. Never registered.
#[derive(Clone, Serialize, Deserialize)]
struct ClaimJob {
	#[serde(default)]
	max_in_flight: Option<u32>,
	#[serde(default)]
	image_uploads: bool,
}

impl rpc::Operation for ClaimJob {
	type Context = rpc::MutationCx;
	type Output = Option<Assignment>;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "claim";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<Option<Assignment>>> + Send {
		claim_job(cx, self)
	}
}

/// The worker's row as it is now, or `Unauthorized` once it is revoked.
pub(crate) async fn live_worker(
	db: &impl leptoskit_db::Read,
	caller: &WorkerCaller,
) -> rpc::Result<Worker> {
	let id = caller.id;
	Worker::query()
		.filter(|worker| worker.id.eq(id) & worker.revoked_at.is_null())
		.first(db)
		.await?
		.ok_or_else(|| rpc::Error::unauthorized("worker_key_required: this worker was revoked"))
}

async fn ensure_claim_capacity(
	tx: &Tx,
	row: &Worker,
	max_in_flight: Option<u32>,
	settings: &super::ShippingSettings,
) -> rpc::Result<()> {
	// Build workers always run strictly one job at a time for tenant
	// isolation; cluster workers may claim multiple distinct environments
	// concurrently up to the operator's ceiling.
	let allowed = if row.role == WorkerRole::Cluster {
		max_in_flight
			.unwrap_or(1)
			.clamp(1, settings.max_cluster_worker_concurrency())
	} else {
		1
	};

	let worker_id = row.id;
	let held = Job::query()
		.filter(|job| job.worker_id.eq(Some(worker_id)) & job.state.eq(JobState::Leased))
		.order_by(|job| job.created_at.asc())
		.all(tx)
		.await?;

	if held.len() >= usize::try_from(allowed).unwrap_or(usize::MAX) {
		let first = held.first().map_or_else(Uuid::nil, |job| job.id.uuid());
		return Err(rpc::Error::conflict(format!(
			"job_held: this worker holds job {first} ({} of {allowed} allowed); renew and finish \
			 it before claiming another",
			held.len()
		)));
	}

	Ok(())
}

async fn busy_environments(
	tx: &Tx,
	row: &Worker,
) -> rpc::Result<Vec<Id<crate::tables::Environment>>> {
	if row.role != WorkerRole::Cluster {
		return Ok(Vec::new());
	}

	Ok(Job::query()
		.filter(|job| {
			job.cluster_id.eq(row.cluster_id)
				& (job.state.eq(JobState::Leased) | job.state.eq(JobState::Unknown))
		})
		.all(tx)
		.await?
		.into_iter()
		.filter_map(|job| job.environment_id)
		.collect())
}

async fn claim_job(cx: &rpc::MutationCx, asked: ClaimJob) -> rpc::Result<Option<Assignment>> {
	let caller = worker(cx.context())?;
	let services = services(cx.context())?;
	let tx = cx.tx();
	let row = live_worker(tx, caller).await?;
	let worker_id = row.id;
	let settings = services.shipping().settings;
	ensure_claim_capacity(tx, &row, asked.max_in_flight, &settings).await?;

	let kinds: Vec<JobKind> = match row.role {
		// It serves its cluster's tenants, which it asks for itself.
		WorkerRole::Notifications => {
			return Err(rpc::Error::forbidden(
				"notifications_worker_takes_no_jobs: a notifications worker asks for its tenants \
				 with `notification_tenants`",
			));
		}
		WorkerRole::Analytics => {
			return Err(rpc::Error::forbidden(
				"analytics_worker_takes_no_jobs: an analytics worker asks for its tenants with \
				 `analytics_tenants`",
			));
		}
		WorkerRole::Build => vec![JobKind::BuildServer, JobKind::Publish],
		WorkerRole::Cluster => {
			vec![
				JobKind::Release,
				JobKind::DestroyEnvironment,
				JobKind::SuspendEnvironment,
				JobKind::BackupDatabase,
				JobKind::RestoreDatabase,
			]
		}
	};

	// A cluster worker takes one job per environment at a time, and none
	// while one is unknown.
	let busy = busy_environments(tx, &row).await?;
	let taker = Taker {
		role: row.role,
		organization: row.organization_id,
		cluster: row.cluster_id,
		capabilities: &row.capabilities.0,
		image_uploads: asked.image_uploads,
	};
	// Role, organisation, and cluster are decided by the query, so another
	// tenant's or another cluster's queue never fills a page; capabilities
	// and busy environments are decided here, a page at a time.
	let organization = row.organization_id;
	let cluster = row.cluster_id;
	let role = row.role;
	let mut offset = 0;

	let found = loop {
		let page = Job::query()
			.filter(|job| {
				let mut eligible = job.state.eq(JobState::Queued) & job.kind.in_list(kinds.clone());

				if let Some(organization) = organization {
					eligible = eligible & job.organization_id.eq(organization);
				}

				if role == WorkerRole::Cluster {
					eligible = eligible & job.cluster_id.eq(cluster);
				}

				eligible
			})
			.order_by(|job| job.created_at.asc())
			.order_by(|job| job.id.asc())
			.offset(offset)
			.limit(CANDIDATES)
			.all(tx)
			.await?;
		let read = page.len() as u64;
		let found = page.into_iter().find(|job| {
			jobs::takes(&taker, job)
				&& job
					.environment_id
					.is_none_or(|environment| !busy.contains(&environment))
		});

		if found.is_some() || read < CANDIDATES {
			break found;
		}

		offset += CANDIDATES;
	};

	let Some(mut job) = found else {
		return Ok(None);
	};
	let settings = services.shipping().settings;
	let now = leptoskit_db::now();
	job.state = JobState::Leased;
	job.worker_id = Some(worker_id);
	job.attempt += 1;
	job.claimed_at = Some(now);
	job.lease_expires_at = Some(lease_until(&job, now, &settings));
	// A release's secrets: leased to this job, in this transaction, so no
	// value is sent unless the lease and its record commit.
	let secrets = if job.kind == JobKind::Publish {
		match super::publishing::credentials(tx, services, &job, worker_id).await? {
			Ok(secrets) => secrets,
			Err(why) => {
				// Nothing was leased and nothing started: the publish
				// fails, saying why, and this worker asks again.
				job.state = JobState::Abandoned;
				job.worker_id = None;
				job.attempt -= 1;
				job.claimed_at = None;
				job.lease_expires_at = None;
				job.outcome = Json(Some(JobOutcome::Publish(PublishOutcome::Failed {
					reason: why,
				})));
				job.save(tx).await?;
				return Ok(None);
			}
		}
	} else if job.kind == JobKind::Release {
		match super::deployments::release_secrets(tx, services, &job, worker_id).await? {
			Ok(secrets) => secrets,
			Err(why) => {
				// A release whose secrets can't be read never starts: it
				// fails here, so it doesn't sit at the head of its
				// cluster's queue for good, and this worker asks again.
				job.state = JobState::Abandoned;
				job.worker_id = None;
				job.attempt -= 1;
				job.claimed_at = None;
				job.lease_expires_at = None;
				job.save(tx).await?;
				super::deployments::release_unstartable(tx, &job, &why).await?;
				return Ok(None);
			}
		}
	} else {
		crate::workers::LeasedSecrets::default()
	};

	job.save(tx).await?;
	// A build or a publish is told whose it is by ID, from its row as it is
	// now: the worker keys its caches by it.
	let tenant = match job.kind {
		JobKind::BuildServer | JobKind::Publish => jobs::tenant(tx, &job).await?,
		_ => None,
	};

	let attempt = u32::try_from(job.attempt).unwrap_or(u32::MAX);

	match job.kind {
		JobKind::BuildServer => super::deployments::build_claimed(tx, &job, attempt).await?,
		JobKind::Publish | JobKind::SuspendEnvironment => {}
		_ => super::deployments::release_claimed(tx, &job, attempt).await?,
	}

	Ok(Some(Assignment {
		job: job.id.uuid(),
		attempt,
		lease_expires_at: job.lease_expires_at.unwrap_or(now),
		lease_seconds: settings.lease_seconds(),
		input: jobs::assignment_input(services, &job.input.0, tenant, settings.download)?,
		secrets,
		image_pull: jobs::image_pull(services, &job.input.0),
	}))
}

/// When a lease given or renewed at `now` ends: a lease's length on, but
/// for a build never past its claim and the build deadline.
fn lease_until(
	job: &Job,
	now: leptoskit_db::Timestamp,
	settings: &super::ShippingSettings,
) -> leptoskit_db::Timestamp {
	let lease = now + delta(settings.lease);

	match (job.kind, job.claimed_at) {
		(JobKind::BuildServer, Some(claimed)) => {
			lease.min(claimed + delta(settings.build_deadline))
		}
		(JobKind::Publish, Some(claimed)) => lease.min(claimed + delta(settings.publish_deadline)),
		_ => lease,
	}
}

/// The job `id` while this worker holds it under a live lease. A lease
/// past its end holds nothing, whether or not the sweeper has seen it yet.
async fn held(tx: &Tx, caller: &WorkerCaller, id: Uuid) -> rpc::Result<Job> {
	let worker_id = caller.id;
	let now = leptoskit_db::now();
	Job::query()
		.filter(|job| {
			job.id.eq(Id::<Job>::from_uuid(id))
				& job.worker_id.eq(Some(worker_id))
				& job.state.eq(JobState::Leased)
				& job.lease_expires_at.gt(now)
		})
		.first(tx)
		.await?
		.ok_or_else(|| not_held(id))
}

/// The job `id` while this worker holds its run `attempt`.
pub(crate) async fn held_attempt(
	tx: &Tx,
	caller: &WorkerCaller,
	id: Uuid,
	attempt: u32,
) -> rpc::Result<Job> {
	let job = held(tx, caller, id).await?;

	if i64::from(attempt) != job.attempt {
		return Err(not_held(id));
	}

	Ok(job)
}

pub(crate) async fn renew(cx: &rpc::MutationCx, job: Uuid) -> rpc::Result<Renewed> {
	let caller = worker(cx.context())?;
	let services = services(cx.context())?;
	live_worker(cx.tx(), caller).await?;
	let mut row = held(cx.tx(), caller, job).await?;
	let now = leptoskit_db::now();
	let expires = lease_until(&row, now, &services.shipping().settings);

	if expires <= now {
		return Err(not_held(job));
	}

	row.lease_expires_at = Some(expires);
	row.save(cx.tx()).await?;
	Ok(Renewed {
		lease_expires_at: expires,
		cancelled: row.cancel_requested,
	})
}

pub(crate) async fn append_log(
	cx: &rpc::ActionCx,
	job: Uuid,
	attempt: u32,
	seq: u32,
	lines: Vec<String>,
) -> rpc::Result<()> {
	worker(cx.context())?;
	let services = services(cx.context())?.clone();

	if lines.is_empty() {
		return Err(rpc::Error::invalid(
			"log_empty: a chunk has at least one line",
		));
	}

	let size: usize = lines.iter().map(String::len).sum();

	if lines.len() > MAX_LOG_LINES || size > MAX_LOG_BYTES {
		return Err(rpc::Error::invalid(format!(
			"log_too_large: a chunk is at most {MAX_LOG_LINES} lines and {} KiB",
			MAX_LOG_BYTES / 1024
		)));
	}

	let digest = logs::chunk_digest(lines.iter().map(String::as_str));
	// What is kept is what is charged: the caps count a chunk as the store
	// holds it.
	let secrets = &services.shipping().redactions;
	let now = leptoskit_db::now();
	let cut: Vec<String> = lines.iter().map(|line| logs::cut(line)).collect();
	let cut: Vec<&str> = cut.iter().map(String::as_str).collect();
	let stored: Vec<StoredLine> = logs::redact_lines(&cut, secrets)
		.into_iter()
		.map(|text| StoredLine {
			at: now,
			process: None,
			pod: None,
			text,
		})
		.collect();
	let json = serde_json::to_vec(&stored)
		.map_err(|_| rpc::Error::server("couldn't write a log chunk"))?;
	let bytes = logs::compress_chunk(&json)?;
	let chunk = cx
		.mutate(AppendChunk {
			job,
			attempt,
			seq,
			lines: u32::try_from(lines.len()).unwrap_or(u32::MAX),
			bytes: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
			digest,
		})
		.await?;
	// Sent again, the chunk's row is there and its object may not be:
	// writing the same lines again is harmless.
	services
		.shipping()
		.store
		.put(Bucket::Logs, &chunk, bytes)
		.await?;
	Ok(())
}

/// `append_log`'s check and index row, in one transaction. Never
/// registered.
#[derive(Clone, Serialize, Deserialize)]
struct AppendChunk {
	job: Uuid,
	attempt: u32,
	seq: u32,
	lines: u32,
	bytes: u32,
	digest: String,
}

impl rpc::Operation for AppendChunk {
	type Context = rpc::MutationCx;
	type Output = String;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "append_log";

	fn run(self, cx: &rpc::MutationCx) -> impl Future<Output = rpc::Result<String>> + Send {
		append_chunk(cx, self)
	}
}

/// Checks a chunk and indexes it; answers the key its object goes under.
async fn append_chunk(cx: &rpc::MutationCx, args: AppendChunk) -> rpc::Result<String> {
	let caller = worker(cx.context())?;
	let services = services(cx.context())?;
	let tx = cx.tx();
	let mut job = held_attempt(tx, caller, args.job, args.attempt).await?;
	let job_id = job.id;
	let attempt = job.attempt;
	let seq = i64::from(args.seq);

	if let Some(existing) = LogChunk::query()
		.filter(|chunk| {
			chunk.job_id.eq(Some(job_id)) & chunk.attempt.eq(attempt) & chunk.seq.eq(seq)
		})
		.first(tx)
		.await?
	{
		return if existing.digest == args.digest {
			Ok(existing.object_key)
		} else {
			Err(rpc::Error::conflict(format!(
				"log_chunk_conflict: chunk {} of attempt {} was sent with other lines",
				args.seq, args.attempt
			)))
		};
	}

	let sent = LogChunk::query()
		.filter(|chunk| chunk.job_id.eq(Some(job_id)) & chunk.attempt.eq(attempt))
		.count(tx)
		.await?;

	if sent != u64::from(args.seq) {
		return Err(rpc::Error::conflict(format!(
			"log_out_of_order: the next chunk of attempt {} is {sent}, not {}",
			args.attempt, args.seq
		)));
	}

	// Every chunk is an index row and an object, whatever its bytes.
	let chunks = LogChunk::query()
		.filter(|chunk| chunk.job_id.eq(Some(job_id)))
		.count(tx)
		.await?;

	if chunks >= MAX_BUILD_LOG_CHUNKS {
		return Err(rpc::Error::conflict(format!(
			"log_full: this job has sent {chunks} chunks of log, and may send at most \
			 {MAX_BUILD_LOG_CHUNKS}"
		)));
	}

	// A build's log is its deployment's; a publish's is its own.
	let (deployment, environment) = match (job.kind, job.deployment_id, job.environment_id) {
		(JobKind::BuildServer, Some(deployment), Some(environment)) => {
			(Some(deployment), environment)
		}
		(JobKind::Publish, None, Some(environment)) => (None, environment),
		_ => {
			return Err(rpc::Error::invalid(
				"log_unavailable: only a build or a publish keeps a log; a cluster worker reports \
				 lines with `report_status`",
			));
		}
	};

	let settings = services.shipping().settings;
	let bytes = i64::from(args.bytes);
	let build_cap = i64::try_from(settings.build_log_cap).unwrap_or(i64::MAX);

	if job.log_bytes.saturating_add(bytes) > build_cap {
		return Err(rpc::Error::conflict(format!(
			"log_full: this build has sent {} KiB of log, and may send at most {} KiB",
			job.log_bytes / 1024,
			build_cap / 1024
		)));
	}

	charge_log(tx, job.organization_id, bytes, &settings).await?;
	job.log_bytes += bytes;
	job.save(tx).await?;

	let first_line = match deployment {
		Some(deployment) => next_line(tx, |chunk| chunk.deployment_id.eq(Some(deployment))).await?,
		None => next_line(tx, |chunk| chunk.job_id.eq(Some(job_id))).await?,
	};

	let key = log_key(
		job.organization_id.uuid(),
		environment.uuid(),
		Uuid::now_v7(),
	);
	NewLogChunk {
		kind: LogKind::Build,
		organization_id: job.organization_id,
		environment_id: environment,
		deployment_id: deployment,
		job_id: Some(job_id),
		attempt,
		seq,
		first_line,
		lines: i64::from(args.lines),
		bytes,
		digest: args.digest,
		object_key: key.clone(),
		expires_at: leptoskit_db::now() + delta(settings.build_logs),
	}
	.insert(tx)
	.await?;
	Ok(key)
}

/// Counts `bytes` more of build log against `organization`, or refuses
/// with `Conflict` (`log_full`) when that takes it past its cap. The count
/// goes down as the sweeper deletes chunks.
async fn charge_log(
	tx: &Tx,
	organization: Id<leptoskit_auth::Organization>,
	bytes: i64,
	settings: &super::ShippingSettings,
) -> rpc::Result<()> {
	let cap = i64::try_from(settings.organization_log_cap).unwrap_or(i64::MAX);
	let usage = OrgMeteringState::query()
		.filter(|usage| usage.organization_id.eq(organization))
		.first(tx)
		.await?;
	let used = usage.as_ref().map_or(0, |usage| usage.log_bytes);

	if used.saturating_add(bytes) > cap {
		return Err(rpc::Error::conflict(format!(
			"log_full: the organisation keeps {} MiB of build logs, its most; older logs expire \
			 after a while",
			used / 1024 / 1024
		)));
	}

	match usage {
		Some(mut usage) => {
			usage.log_bytes += bytes;
			usage.save(tx).await?;
		}
		None => {
			NewOrgMeteringState {
				organization_id: organization,
				log_bytes: bytes,
				runtime_log_bytes: 0,
				object_storage_metered_at: None,
				object_storage_carry: 0,
			}
			.insert(tx)
			.await?;
		}
	}

	Ok(())
}

/// The number the next chunk's first line gets in the log `filter` picks:
/// one past the last line so far, from 1.
async fn next_line(
	tx: &Tx,
	filter: impl FnOnce(&<LogChunk as leptoskit_db::Table>::Columns) -> leptoskit_db::Expr,
) -> rpc::Result<i64> {
	let last = LogChunk::query()
		.filter(filter)
		.order_by(|chunk| chunk.first_line.desc())
		.first(tx)
		.await?;
	Ok(last.map_or(1, |chunk| chunk.first_line + chunk.lines))
}

/// `outcome` with every secret its reason can be seen to carry replaced,
/// as a log line's are: a worker's reason for a failure often quotes what
/// the process printed, and a server that can't reach its database prints
/// the address, password and all.
fn scrubbed(mut outcome: JobOutcome, secrets: &[String]) -> JobOutcome {
	let reason = match &mut outcome {
		JobOutcome::BuildServer(BuildOutcome::Failed { reason, .. })
		| JobOutcome::Release(
			ReleaseOutcome::NotReady { reason, .. } | ReleaseOutcome::MigrationsFailed { reason },
		)
		| JobOutcome::DestroyEnvironment(DestroyOutcome::Failed { reason })
		| JobOutcome::SuspendEnvironment(SuspendOutcome::Failed { reason })
		| JobOutcome::BackupDatabase(BackupOutcome::Failed { reason })
		| JobOutcome::RestoreDatabase(RestoreOutcome::Failed { reason })
		| JobOutcome::Publish(PublishOutcome::Failed { reason }) => reason,
		JobOutcome::Publish(PublishOutcome::Published(report)) => {
			let report = std::mem::take(report);
			return JobOutcome::Publish(PublishOutcome::Published(redacted_report(
				report, secrets,
			)));
		}
		JobOutcome::Publish(PublishOutcome::Stopped)
		| JobOutcome::BuildServer(_)
		| JobOutcome::Release(ReleaseOutcome::Applied)
		| JobOutcome::DestroyEnvironment(DestroyOutcome::Destroyed)
		| JobOutcome::SuspendEnvironment(SuspendOutcome::Suspended)
		| JobOutcome::BackupDatabase(BackupOutcome::Taken(_))
		| JobOutcome::RestoreDatabase(RestoreOutcome::Restored { .. }) => return outcome,
	};
	*reason = logs::redact_lines(&[reason.as_str()], secrets).remove(0);
	outcome
}

/// `outcome` with each of `values`, the values leased to its job, hidden
/// in every text, as the worker should already have.
fn hide_leased(outcome: JobOutcome, values: &[String]) -> JobOutcome {
	let values: Vec<String> = values
		.iter()
		.filter(|value| value.trim().len() >= 8)
		.map(|value| value.trim().to_owned())
		.collect();

	if values.is_empty() {
		return outcome;
	}

	let hide = |text: &mut String| {
		for value in &values {
			if text.contains(value.as_str()) {
				*text = text.replace(value.as_str(), "[redacted]");
			}
		}
	};

	match outcome {
		JobOutcome::Release(ReleaseOutcome::NotReady {
			process,
			mut reason,
		}) => {
			hide(&mut reason);
			JobOutcome::Release(ReleaseOutcome::NotReady { process, reason })
		}
		JobOutcome::Release(ReleaseOutcome::MigrationsFailed { mut reason }) => {
			hide(&mut reason);
			JobOutcome::Release(ReleaseOutcome::MigrationsFailed { reason })
		}
		JobOutcome::Publish(PublishOutcome::Failed { mut reason }) => {
			hide(&mut reason);
			JobOutcome::Publish(PublishOutcome::Failed { reason })
		}
		JobOutcome::Publish(PublishOutcome::Published(mut report)) => {
			for status in &mut report.stores {
				hide(&mut status.summary);
			}

			for step in &mut report.steps {
				hide(&mut step.what);
				hide(&mut step.why);
				hide(&mut step.done_when);

				if let Some(url) = &mut step.url {
					hide(url);
				}

				for field in &mut step.enter {
					hide(&mut field.label);
					hide(&mut field.value);
				}
			}

			JobOutcome::Publish(PublishOutcome::Published(report))
		}
		outcome => outcome,
	}
}

/// `report` with every text redacted as a log line is.
fn redacted_report(mut report: PublishReport, secrets: &[String]) -> PublishReport {
	let redact = |text: &mut String| {
		*text = logs::redact_lines(&[text.as_str()], secrets).remove(0);
	};

	for status in &mut report.stores {
		redact(&mut status.summary);
	}

	for step in &mut report.steps {
		redact(&mut step.what);
		redact(&mut step.why);
		redact(&mut step.done_when);

		if let Some(url) = &mut step.url {
			redact(url);
		}

		for field in &mut step.enter {
			redact(&mut field.label);
			redact(&mut field.value);
		}
	}

	report
}

pub(crate) async fn finish(
	cx: &rpc::MutationCx,
	job: Uuid,
	attempt: u32,
	outcome: JobOutcome,
) -> rpc::Result<Finished> {
	let caller = worker(cx.context())?;
	let services = services(cx.context())?;
	// Before anything keeps it: the job's row, the sheet, an event.
	let outcome = super::backups::kept(
		scrubbed(outcome, &services.shipping().redactions),
		services.shipping().settings.backup_cap,
	);
	let tx = cx.tx();
	live_worker(tx, caller).await?;
	let worker_id = caller.id;
	let Some(mut row) = Job::query()
		.filter(|row| row.id.eq(Id::<Job>::from_uuid(job)) & row.worker_id.eq(Some(worker_id)))
		.first(tx)
		.await?
		.filter(|row| row.attempt == i64::from(attempt))
	else {
		return Err(not_held(job));
	};

	// A publish's report and reason held to their bounds, a build's steps
	// held to theirs, and the values leased to this attempt hidden from
	// what a publish or a release keeps, whatever the worker sent.
	let outcome = match (outcome, &row.input.0) {
		(JobOutcome::Publish(outcome), jobs::StoredInput::Publish { stores, .. }) => {
			let leased = super::config::leased_values(tx, services, &row).await?;
			hide_leased(JobOutcome::Publish(outcome.bounded(stores)), &leased)
		}
		(JobOutcome::Release(outcome), jobs::StoredInput::Release { .. }) => {
			let leased = super::config::leased_values(tx, services, &row).await?;
			hide_leased(JobOutcome::Release(outcome), &leased)
		}
		(JobOutcome::BuildServer(outcome), _) => JobOutcome::BuildServer(outcome.bounded()),
		(outcome, _) => outcome,
	};

	if outcome.kind() != row.kind {
		return Err(rpc::Error::invalid(format!(
			"outcome_kind: job {job} is a {} job, and this is a {} outcome",
			row.kind,
			outcome.kind()
		)));
	}

	// A removal that failed and then worked, on the worker's own retry,
	// may say so: the failure it recorded is what it replaces.
	let retried_removal = row.state == JobState::Unknown
		&& matches!(
			&row.outcome.0,
			Some(JobOutcome::DestroyEnvironment(
				DestroyOutcome::Failed { .. }
			))
		) && outcome == JobOutcome::DestroyEnvironment(DestroyOutcome::Destroyed);

	if let Some(recorded) = row.outcome.0.as_ref().filter(|_| !retried_removal) {
		return if *recorded == outcome {
			Ok(Finished {
				job,
				repeated: true,
			})
		} else {
			Err(rpc::Error::conflict(format!(
				"outcome_conflict: job {job} finished already, with another outcome"
			)))
		};
	}

	match row.state {
		// A build's lease past its end holds nothing, even before the
		// sweeper sees it: the build is the sweeper's to offer again.
		JobState::Leased
			if matches!(row.kind, JobKind::BuildServer | JobKind::Publish)
				&& row
					.lease_expires_at
					.is_none_or(|expires| expires <= leptoskit_db::now()) =>
		{
			return Err(not_held(job));
		}
		// A release, removal, or restore reports what happened whenever it
		// can, its lease run out or the sweeper having called it unknown:
		// the cluster did it or not either way, and is never asked twice.
		// A backup the sweeper gave up on is abandoned, and stays failed.
		JobState::Leased | JobState::Unknown => {}
		JobState::Done => {
			return Err(rpc::Error::conflict(format!(
				"already_reconciled: an operator settled job {job} from what the cluster runs"
			)));
		}
		JobState::Queued | JobState::Abandoned => return Err(not_held(job)),
	}

	// A removal that failed left workloads, routes, or data behind, and
	// nothing else remembers them: the job stays unknown, in front of
	// operators, until one reconciles it, which can run it again.
	row.state = match &outcome {
		JobOutcome::DestroyEnvironment(DestroyOutcome::Failed { .. }) => JobState::Unknown,
		_ => JobState::Done,
	};

	row.lease_expires_at = None;
	row.outcome = Json(Some(outcome.clone()));
	row.save(tx).await?;

	match &outcome {
		JobOutcome::BuildServer(outcome) => {
			super::metering::build_ended(tx, &row, leptoskit_db::now()).await?;
			Box::pin(super::deployments::build_finished(
				tx,
				&row,
				outcome,
				services.origin(),
				services.shipping(),
			))
			.await?;
		}
		JobOutcome::Release(outcome) => {
			Box::pin(super::deployments::release_finished(tx, &row, outcome)).await?;
		}
		JobOutcome::DestroyEnvironment(DestroyOutcome::Destroyed) => {
			// Off the cluster: the hostnames it held are free.
			if let Some(environment) = row.environment_id {
				super::domains::environment_destroyed(tx, environment).await?;
				super::deployments::placement_destroyed(tx, environment).await?;
			}
		}
		JobOutcome::DestroyEnvironment(DestroyOutcome::Failed { .. })
		| JobOutcome::SuspendEnvironment(SuspendOutcome::Suspended) => {}
		JobOutcome::SuspendEnvironment(SuspendOutcome::Failed { .. }) => {
			super::billing::suspend_failed(tx, &row).await?;
		}
		JobOutcome::BackupDatabase(outcome) => {
			super::backups::backup_finished(tx, &row, outcome).await?;
		}
		JobOutcome::RestoreDatabase(outcome) => {
			super::backups::restore_finished(tx, &row, outcome).await?;
		}
		JobOutcome::Publish(_) => {
			super::metering::build_ended(tx, &row, leptoskit_db::now()).await?;
		}
	}

	let waker = services.clone();
	cx.after_commit(async move { jobs::wake(&waker) });
	Ok(Finished {
		job,
		repeated: false,
	})
}

/// Whether a status report carries any untrusted text (`logs` or a non-empty
/// failed process `reason`) that must be redacted against the environment's
/// vault secrets before persisting.
fn report_needs_redaction(observed: &Observed, logs: &[RuntimeValue<LogLine>]) -> bool {
	!logs.is_empty()
		|| observed.processes.iter().any(
			|process| matches!(&process.state, ProcessState::Failed { reason } if !reason.is_empty()),
		)
}

/// Minimum interval between `placement.updated_at` activity refreshes during
/// periodic status heartbeats, preventing write amplification while keeping
/// idle-hibernation age tracking accurate when sleeping apps wake up.
const ACTIVE_PLACEMENT_TOUCH_INTERVAL: chrono::TimeDelta = chrono::TimeDelta::hours(1);

/// Whether `observed` reports any process with running or desired replicas.
fn observed_is_active(observed: &Observed) -> bool {
	observed
		.processes
		.iter()
		.any(|process| process.ready_replicas > 0 || process.desired_replicas > 0)
}

/// Redacts failed process reasons in `observed` and builds redacted
/// [`StoredLine`] entries from `logs` against `secrets`.
fn redact_report(
	observed: &mut Observed,
	logs: Vec<RuntimeValue<LogLine>>,
	secrets: &[String],
) -> Vec<StoredLine> {
	for process in &mut observed.processes {
		if let ProcessState::Failed { reason } = &mut process.state
			&& !reason.is_empty()
		{
			*reason = logs::redact_lines(&[reason.as_str()], secrets).remove(0);
		}
	}

	if logs.is_empty() {
		return Vec::new();
	}

	let messages: Vec<String> = logs
		.iter()
		.map(|RuntimeValue(line)| logs::cut(&line.message))
		.collect();
	let refs: Vec<&str> = messages.iter().map(String::as_str).collect();
	let texts = logs::redact_lines(&refs, secrets);
	logs.into_iter()
		.zip(texts)
		.map(|(RuntimeValue(line), text)| {
			let at = chrono::DateTime::from_timestamp_millis(line.at_millis)
				.unwrap_or_else(leptoskit_db::now);
			StoredLine {
				at,
				process: Some(logs::plain(&logs::cut(&line.process))),
				pod: line.pod.as_deref().map(|pod| logs::plain(&logs::cut(pod))),
				text,
			}
		})
		.collect()
}

fn validate_status_item(
	environment: Uuid,
	observed: &Observed,
	logs: &[RuntimeValue<LogLine>],
) -> rpc::Result<()> {
	if logs.len() > MAX_STATUS_LOG_LINES {
		return Err(rpc::Error::invalid(format!(
			"log_too_large: a report carries at most {MAX_STATUS_LOG_LINES} lines"
		)));
	}

	if observed.environment.environment.id != environment {
		return Err(rpc::Error::invalid(
			"environment_mismatch: the report observes another environment",
		));
	}

	Ok(())
}

pub(crate) async fn report_status(
	cx: &rpc::ActionCx,
	environment: Uuid,
	mut observed: RuntimeValue<Observed>,
	logs: Vec<RuntimeValue<LogLine>>,
) -> rpc::Result<StatusReceived> {
	let caller = worker(cx.context())?;

	if caller.role != WorkerRole::Cluster {
		return Err(rpc::Error::forbidden(
			"cluster_worker_required: only a cluster's worker reports what it runs",
		));
	}

	validate_status_item(environment, &observed.0, &logs)?;

	let services = services(cx.context())?.clone();
	// Fast-path clean heartbeats (no logs and no failed process reasons):
	// skip opening the org's vault data key and decrypting every secret.
	// Authorization (`live_worker` + `placed`) is still enforced inside
	// `ReportStatus` before anything is written.
	let lines = if report_needs_redaction(&observed.0, &logs) {
		let mut secrets = services.shipping().redactions.to_vec();
		secrets.extend(cx.query(EnvironmentSecrets { environment }).await?);
		redact_report(&mut observed.0, logs, &secrets)
	} else {
		Vec::new()
	};

	let groups = status_chunks(&lines)?;
	let received = cx
		.mutate(ReportStatus {
			environment,
			observed: observed.0,
			chunks: groups
				.iter()
				.map(|(group, bytes)| ReportedChunk {
					lines: u32::try_from(group.len()).unwrap_or(u32::MAX),
					bytes: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
					digest: logs::chunk_digest(group.iter().map(|line| line.text.as_str())),
				})
				.collect(),
		})
		.await?;

	let writes: Vec<(String, Vec<u8>)> = received
		.chunks
		.into_iter()
		.zip(groups.into_iter().map(|(_, bytes)| bytes))
		.collect();
	put_log_chunks(&services.shipping().store, writes).await?;

	Ok(received.status)
}

pub(crate) async fn report_status_batch(
	cx: &rpc::ActionCx,
	items: Vec<StatusBatchItem>,
) -> rpc::Result<StatusBatchReport> {
	let caller = worker(cx.context())?;

	if caller.role != WorkerRole::Cluster {
		return Err(rpc::Error::forbidden(
			"cluster_worker_required: only a cluster's worker reports what it runs",
		));
	}

	if items.len() > MAX_STATUS_BATCH {
		return Err(rpc::Error::invalid(format!(
			"batch_too_large: a batch carries at most {MAX_STATUS_BATCH} environment reports"
		)));
	}

	for item in &items {
		validate_status_item(item.environment, &item.observed.0, &item.logs)?;
	}

	let services = services(cx.context())?.clone();
	// Fast-path clean heartbeats: only query the vault for environments whose
	// items carry runtime logs or a non-empty failed process reason.
	let mut redact_ids: Vec<Uuid> = items
		.iter()
		.filter(|item| report_needs_redaction(&item.observed.0, &item.logs))
		.map(|item| item.environment)
		.collect();
	redact_ids.sort_unstable();
	redact_ids.dedup();
	let env_secrets = if redact_ids.is_empty() {
		HashMap::new()
	} else {
		cx.query(BatchEnvironmentSecrets {
			environments: redact_ids,
		})
		.await?
	};

	let mut prepared = Vec::with_capacity(items.len());
	let mut item_bytes: Vec<Vec<Vec<u8>>> = Vec::with_capacity(items.len());

	for mut item in items {
		let lines = if report_needs_redaction(&item.observed.0, &item.logs) {
			let mut secrets = services.shipping().redactions.to_vec();

			if let Some(extra) = env_secrets.get(&item.environment) {
				secrets.extend(extra.iter().cloned());
			}

			redact_report(&mut item.observed.0, item.logs, &secrets)
		} else {
			Vec::new()
		};

		let groups = status_chunks(&lines)?;

		let chunks: Vec<ReportedChunk> = groups
			.iter()
			.map(|(group, bytes)| ReportedChunk {
				lines: u32::try_from(group.len()).unwrap_or(u32::MAX),
				bytes: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
				digest: logs::chunk_digest(group.iter().map(|line| line.text.as_str())),
			})
			.collect();
		item_bytes.push(groups.into_iter().map(|(_, bytes)| bytes).collect());
		prepared.push(ReportStatus {
			environment: item.environment,
			observed: item.observed.0,
			chunks,
		});
	}

	let persisted = cx.mutate(ReportStatusBatch { items: prepared }).await?;
	let mut writes = Vec::new();

	for (index, keys) in persisted.chunk_keys {
		if let Some(blobs) = item_bytes.get_mut(index) {
			writes.extend(keys.into_iter().zip(std::mem::take(blobs)));
		}
	}

	put_log_chunks(&services.shipping().store, writes).await?;

	Ok(persisted.report)
}

/// Writes log chunk objects concurrently with bounded parallelism.
async fn put_log_chunks(
	store: &super::storage::ObjectStore,
	writes: Vec<(String, Vec<u8>)>,
) -> rpc::Result<()> {
	if writes.is_empty() {
		return Ok(());
	}

	futures::stream::iter(writes)
		.map(|(key, bytes)| async move {
			store.put(Bucket::Logs, &key, bytes).await?;
			Ok::<(), rpc::Error>(())
		})
		.buffer_unordered(MAX_CONCURRENT_LOG_PUTS)
		.try_collect::<Vec<()>>()
		.await?;
	Ok(())
}

/// `lines` in runs whose stored object stays under
/// [`MAX_SMALL_OBJECT`](super::storage::MAX_SMALL_OBJECT), which is all the
/// log readers read, each gzip-compressed as stored.
fn status_chunks(lines: &[StoredLine]) -> rpc::Result<Vec<(&[StoredLine], Vec<u8>)>> {
	// Reserve 1 KiB of headroom below `MAX_SMALL_OBJECT` so even incompressible
	// JSON payloads stay strictly under the store read limit after gzip framing.
	status_chunks_with_limit(lines, super::storage::MAX_SMALL_OBJECT - 1024)
}

fn status_chunks_with_limit(
	lines: &[StoredLine],
	limit: usize,
) -> rpc::Result<Vec<(&[StoredLine], Vec<u8>)>> {
	let mut chunks = Vec::new();
	let mut json = Vec::new();
	let mut encoded_line = Vec::new();
	let mut start = 0;

	for (index, line) in lines.iter().enumerate() {
		encoded_line.clear();
		serde_json::to_writer(&mut encoded_line, line)
			.map_err(|_| rpc::Error::server("couldn't write a log chunk"))?;

		if json.is_empty() {
			json.push(b'[');
			json.extend_from_slice(&encoded_line);
			start = index;
			continue;
		}

		// `,` + `encoded_line` + closing `]`.
		if json.len() + 1 + encoded_line.len() + 1 > limit {
			json.push(b']');
			let compressed = logs::compress_chunk(&json)?;
			chunks.push((&lines[start..index], compressed));
			json.clear();
			json.push(b'[');
			json.extend_from_slice(&encoded_line);
			start = index;
		} else {
			json.push(b',');
			json.extend_from_slice(&encoded_line);
		}
	}

	if !json.is_empty() {
		json.push(b']');
		let compressed = logs::compress_chunk(&json)?;
		chunks.push((&lines[start..], compressed));
	}

	Ok(chunks)
}

/// `report_status`'s writes. Never registered.
#[derive(Clone, Serialize, Deserialize)]
struct ReportStatus {
	environment: Uuid,
	observed: Observed,
	/// The report's lines, in chunks small enough to read back.
	chunks: Vec<ReportedChunk>,
}

/// One chunk of a report's lines.
#[derive(Clone, Serialize, Deserialize)]
struct ReportedChunk {
	lines: u32,
	bytes: u32,
	digest: String,
}

/// What [`ReportStatus`] wrote: the answer, and where each chunk's lines
/// go.
#[derive(Clone, Serialize, Deserialize)]
struct Reported {
	status: StatusReceived,
	chunks: Vec<String>,
}

impl rpc::Operation for ReportStatus {
	type Context = rpc::MutationCx;
	type Output = Reported;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "report_status";

	fn run(self, cx: &rpc::MutationCx) -> impl Future<Output = rpc::Result<Reported>> + Send {
		Box::pin(report(cx, self))
	}
}

/// Persists one environment's status report, metering deltas, optional
/// placement activity timestamp, and runtime log chunks inside `tx`.
#[allow(
	clippy::too_many_arguments,
	reason = "internal helper sharing one transaction between single and batch status writes"
)]
async fn persist_one_status_in_tx(
	tx: &Tx,
	services: &super::Services,
	placement: &mut Placement,
	environment: &crate::tables::Environment,
	project: &crate::tables::Project,
	existing_report: Option<StatusReport>,
	observed: Observed,
	reported_chunks: Vec<ReportedChunk>,
	now: leptoskit_db::Timestamp,
) -> rpc::Result<(StatusReport, Reported)> {
	let environment_id = environment.id;
	let active = observed_is_active(&observed);

	let saved_report = if let Some(mut existing) = existing_report {
		let carry = super::metering::MeterCarry::from_columns(
			existing.db_storage_carry,
			existing.egress_carry,
			existing.db_hours_carry,
		);
		let (counted_to, next_carry) = super::metering::observed(
			tx,
			project,
			environment,
			existing.metered_at.unwrap_or(existing.reported_at),
			now,
			&observed,
			carry,
		)
		.await?;
		let (db_storage_carry, egress_carry, db_hours_carry) = next_carry.into_columns();
		existing.metered_at = Some(counted_to);
		existing.db_storage_carry = db_storage_carry;
		existing.egress_carry = egress_carry;
		existing.db_hours_carry = db_hours_carry;
		existing.observed = Json(observed);

		existing.reported_at = now;
		existing.save(tx).await?;
		existing
	} else {
		let initial_carry =
			super::metering::observed_initial_egress(tx, project, &observed).await?;
		let (db_storage_carry, egress_carry, db_hours_carry) = initial_carry.into_columns();
		NewStatusReport {
			environment_id,
			observed: Json(observed),
			reported_at: now,
			metered_at: Some(now),
			db_storage_carry,
			egress_carry,
			db_hours_carry,
		}
		.insert(tx)
		.await?
	};

	if active && (now - placement.updated_at) >= ACTIVE_PLACEMENT_TOUCH_INTERVAL {
		placement.updated_at = now;
		placement.save(tx).await?;
	}

	if reported_chunks.is_empty() {
		return Ok((
			saved_report,
			Reported {
				status: StatusReceived {
					environment: environment_id.uuid(),
					reported_at: now,
					log_lines: 0,
				},
				chunks: Vec::new(),
			},
		));
	}

	let (lines, chunks) =
		persist_runtime_chunks_in_tx(tx, services, project, environment_id, reported_chunks, now)
			.await?;
	Ok((
		saved_report,
		Reported {
			status: StatusReceived {
				environment: environment_id.uuid(),
				reported_at: now,
				log_lines: lines,
			},
			chunks,
		},
	))
}

async fn persist_runtime_chunks_in_tx(
	tx: &Tx,
	services: &super::Services,
	project: &crate::tables::Project,
	environment_id: Id<crate::tables::Environment>,
	reported_chunks: Vec<ReportedChunk>,
	now: leptoskit_db::Timestamp,
) -> rpc::Result<(u32, Vec<String>)> {
	let mut chunks = Vec::with_capacity(reported_chunks.len());
	let mut first_line = next_line(tx, |chunk| {
		chunk.environment_id.eq(environment_id) & chunk.kind.eq(LogKind::Runtime)
	})
	.await?;
	let runtime_cap = i64::try_from(services.shipping().settings.organization_runtime_log_cap)
		.unwrap_or(i64::MAX);
	let org_id = project.organization_id;
	let mut usage = OrgMeteringState::query()
		.filter(|row| row.organization_id.eq(org_id))
		.first(tx)
		.await?;
	let mut runtime_used: i64 = usage.as_ref().map_or(0, |row| row.runtime_log_bytes);
	let mut added_bytes: i64 = 0;
	let mut lines = 0;

	for reported in reported_chunks {
		let chunk_bytes = i64::from(reported.bytes);

		if runtime_used.saturating_add(chunk_bytes) > runtime_cap {
			break;
		}

		runtime_used = runtime_used.saturating_add(chunk_bytes);
		added_bytes = added_bytes.saturating_add(chunk_bytes);
		let key = log_key(
			project.organization_id.uuid(),
			environment_id.uuid(),
			Uuid::now_v7(),
		);
		NewLogChunk {
			kind: LogKind::Runtime,
			organization_id: project.organization_id,
			environment_id,
			deployment_id: None,
			job_id: None,
			attempt: 0,
			seq: 0,
			first_line,
			lines: i64::from(reported.lines),
			bytes: chunk_bytes,
			digest: reported.digest,
			object_key: key.clone(),
			expires_at: now + delta(services.shipping().settings.runtime_logs),
		}
		.insert(tx)
		.await?;
		first_line += i64::from(reported.lines);

		lines += reported.lines;
		chunks.push(key);
	}

	if added_bytes > 0 {
		match usage.as_mut() {
			Some(row) => {
				row.runtime_log_bytes = runtime_used;
				row.save(tx).await?;
			}
			None => {
				NewOrgMeteringState {
					organization_id: org_id,
					log_bytes: 0,
					runtime_log_bytes: runtime_used,
					object_storage_metered_at: None,
					object_storage_carry: 0,
				}
				.insert(tx)
				.await?;
			}
		}
	}

	Ok((lines, chunks))
}

async fn report(cx: &rpc::MutationCx, args: ReportStatus) -> rpc::Result<Reported> {
	let caller = worker(cx.context())?;
	let services = services(cx.context())?;
	let tx = cx.tx();
	live_worker(tx, caller).await?;
	let environment_id = Id::from_uuid(args.environment);
	let mut placement = placed(tx, caller, args.environment).await?;
	let environment = crate::tables::Environment::query()
		.filter(|row| row.id.eq(environment_id))
		.one(tx)
		.await?;
	let project_id = environment.project_id;

	let project = crate::tables::Project::query()
		.filter(|row| row.id.eq(project_id))
		.one(tx)
		.await?;
	let existing = StatusReport::query()
		.filter(|row| row.environment_id.eq(environment_id))
		.first(tx)
		.await?;
	let now = leptoskit_db::now();

	let (_, reported) = persist_one_status_in_tx(
		tx,
		services,
		&mut placement,
		&environment,
		&project,
		existing,
		args.observed,
		args.chunks,
		now,
	)
	.await?;
	Ok(reported)
}

/// `report_status_batch`'s writes, in a single transaction. Never registered.
#[derive(Clone, Serialize, Deserialize)]
struct ReportStatusBatch {
	items: Vec<ReportStatus>,
}

/// What [`ReportStatusBatch`] persisted: the summary plus object-store keys
/// indexed by the item's position in `items`.
#[derive(Clone, Serialize, Deserialize)]
struct BatchPersisted {
	report: StatusBatchReport,
	chunk_keys: Vec<(usize, Vec<String>)>,
}

impl rpc::Operation for ReportStatusBatch {
	type Context = rpc::MutationCx;
	type Output = BatchPersisted;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	const NAME: &'static str = "report_status_batch";

	fn run(self, cx: &rpc::MutationCx) -> impl Future<Output = rpc::Result<BatchPersisted>> + Send {
		Box::pin(report_batch(cx, self))
	}
}

async fn report_batch(
	cx: &rpc::MutationCx,
	args: ReportStatusBatch,
) -> rpc::Result<BatchPersisted> {
	let caller = worker(cx.context())?;
	let services = services(cx.context())?;
	let tx = cx.tx();
	live_worker(tx, caller).await?;

	if args.items.is_empty() {
		return Ok(BatchPersisted {
			report: StatusBatchReport {
				reported: 0,
				skipped: 0,
				items: Vec::new(),
				unknown: Vec::new(),
			},
			chunk_keys: Vec::new(),
		});
	}

	let Some(cluster_id) = caller.cluster else {
		let skipped = u32::try_from(args.items.len()).unwrap_or(u32::MAX);
		let unknown = args.items.iter().map(|item| item.environment).collect();
		return Ok(BatchPersisted {
			report: StatusBatchReport {
				reported: 0,
				skipped,
				items: Vec::new(),
				unknown,
			},
			chunk_keys: Vec::new(),
		});
	};

	let mut env_ids: Vec<Id<crate::tables::Environment>> = args
		.items
		.iter()
		.map(|item| Id::from_uuid(item.environment))
		.collect();
	env_ids.sort_unstable();
	env_ids.dedup();

	let mut placements: HashMap<Id<crate::tables::Environment>, Placement> = Placement::query()
		.filter(|row| {
			row.environment_id.in_list(env_ids.clone())
				& row.cluster_id.eq(cluster_id)
				& row.removing.eq(false)
		})
		.all(tx)
		.await?
		.into_iter()
		.map(|row| (row.environment_id, row))
		.collect();

	let placed_ids: Vec<Id<crate::tables::Environment>> = placements.keys().copied().collect();
	let environments: HashMap<Id<crate::tables::Environment>, crate::tables::Environment> =
		if placed_ids.is_empty() {
			HashMap::new()
		} else {
			crate::tables::Environment::query()
				.filter(|row| row.id.in_list(placed_ids.clone()))
				.all(tx)
				.await?
				.into_iter()
				.map(|row| (row.id, row))
				.collect()
		};

	let mut project_ids: Vec<Id<crate::tables::Project>> =
		environments.values().map(|env| env.project_id).collect();
	project_ids.sort_unstable();
	project_ids.dedup();
	let projects: HashMap<Id<crate::tables::Project>, crate::tables::Project> =
		if project_ids.is_empty() {
			HashMap::new()
		} else {
			crate::tables::Project::query()
				.filter(|row| row.id.in_list(project_ids))
				.all(tx)
				.await?
				.into_iter()
				.map(|row| (row.id, row))
				.collect()
		};

	let mut existing_reports: HashMap<Id<crate::tables::Environment>, StatusReport> =
		if placed_ids.is_empty() {
			HashMap::new()
		} else {
			StatusReport::query()
				.filter(|row| row.environment_id.in_list(placed_ids))
				.all(tx)
				.await?
				.into_iter()
				.map(|row| (row.environment_id, row))
				.collect()
		};

	let now = leptoskit_db::now();
	let mut reported_count = 0_u32;
	let mut skipped_count = 0_u32;
	let mut received_items = Vec::with_capacity(args.items.len());
	let mut unknown = Vec::new();
	let mut chunk_keys = Vec::new();

	for (index, item) in args.items.into_iter().enumerate() {
		let env_id = Id::from_uuid(item.environment);
		let (Some(placement), Some(environment)) =
			(placements.get_mut(&env_id), environments.get(&env_id))
		else {
			skipped_count += 1;
			unknown.push(item.environment);
			continue;
		};
		let Some(project) = projects.get(&environment.project_id) else {
			skipped_count += 1;
			unknown.push(item.environment);
			continue;
		};
		let existing = existing_reports.remove(&env_id);
		let (saved, reported) = persist_one_status_in_tx(
			tx,
			services,
			placement,
			environment,
			project,
			existing,
			item.observed,
			item.chunks,
			now,
		)
		.await?;
		existing_reports.insert(env_id, saved);
		reported_count += 1;
		received_items.push(reported.status);

		if !reported.chunks.is_empty() {
			chunk_keys.push((index, reported.chunks));
		}
	}

	Ok(BatchPersisted {
		report: StatusBatchReport {
			reported: reported_count,
			skipped: skipped_count,
			items: received_items,
			unknown,
		},
		chunk_keys,
	})
}

/// The environment's placement, when it is on the calling cluster worker's
/// cluster and isn't being removed; `NotFound` otherwise.
async fn placed(
	db: &impl leptoskit_db::Read,
	caller: &WorkerCaller,
	environment: Uuid,
) -> rpc::Result<Placement> {
	let environment_id = Id::from_uuid(environment);

	Placement::query()
		.filter(|placement| {
			placement.environment_id.eq(environment_id) & placement.removing.eq(false)
		})
		.first(db)
		.await?
		.filter(|placement| Some(placement.cluster_id) == caller.cluster)
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"environment_not_found: environment {environment} isn't placed on this worker's \
				 cluster"
			))
		})
}

/// What [`report_status`] reads before it keeps anything: the environment's
/// secrets, opened. Never registered.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct EnvironmentSecrets {
	environment: Uuid,
}

impl rpc::Operation for EnvironmentSecrets {
	type Context = rpc::QueryCx;
	type Output = Vec<String>;

	const KIND: rpc::Kind = rpc::Kind::Query;
	const NAME: &'static str = "report_status";

	fn run(self, cx: &rpc::QueryCx) -> impl Future<Output = rpc::Result<Vec<String>>> + Send {
		environment_secrets(cx, self)
	}
}

/// Opens all secret, hosted-notification and managed-analytics values for
/// `environment_id` for log and failure-reason redaction.
async fn load_environment_secrets(
	db: &impl leptoskit_db::Read,
	services: &super::Services,
	environment_id: Id<crate::tables::Environment>,
) -> rpc::Result<Vec<String>> {
	let rows = crate::tables::Secret::query()
		.filter(|row| row.environment_id.eq(environment_id))
		.all(db)
		.await?;
	let hosted = super::notifications::for_environment(db, environment_id)
		.await?
		.is_some()
		|| super::analytics::for_environment(db, environment_id)
			.await?
			.is_some();

	if rows.is_empty() && !hosted {
		return Ok(Vec::new());
	}

	let environment = crate::tables::Environment::query()
		.filter(|row| row.id.eq(environment_id))
		.one(db)
		.await?;
	let project_id = environment.project_id;
	let project = crate::tables::Project::query()
		.filter(|row| row.id.eq(project_id))
		.one(db)
		.await?;
	let key = services
		.shipping()
		.vault
		.data_key(db, project.organization_id)
		.await?
		.ok_or_else(super::vault::unavailable)?;

	let mut values = rows
		.iter()
		.map(|row| {
			key.open(
				&Place {
					organization: project.organization_id,
					project: project.id,
					environment: environment.id,
					secret: row.id,
					name: &row.name,
					version: row.version,
				},
				&row.sealed,
			)
		})
		.collect::<rpc::Result<Vec<String>>>()?;
	values.extend(super::notifications::printable(db, &key, environment.id).await?);
	values.extend(super::analytics::printable(db, &key, environment.id).await?);
	Ok(values)
}

/// The values of `environment`'s secrets, for hiding them in what its
/// cluster's worker reports: a process may print one. Nothing is opened
/// until the environment is known to be on the calling cluster's, and a
/// value the vault can't open fails the lookup, so no report is kept with
/// its secrets as printed. The values go to the caller, and nowhere else.
async fn environment_secrets(
	cx: &rpc::QueryCx,
	args: EnvironmentSecrets,
) -> rpc::Result<Vec<String>> {
	let caller = worker(cx.context())?;
	let services = services(cx.context())?;
	let db = cx.db();
	placed(db, caller, args.environment).await?;
	load_environment_secrets(db, services, Id::from_uuid(args.environment)).await
}

/// Opens redaction secrets for the placed environments in a
/// [`report_status_batch`] call that carry logs or failed process reasons.
/// Environments no longer placed on this cluster are silently skipped here and
/// reported as skipped by [`ReportStatusBatch`]. Never registered.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct BatchEnvironmentSecrets {
	environments: Vec<Uuid>,
}

impl rpc::Operation for BatchEnvironmentSecrets {
	type Context = rpc::QueryCx;
	type Output = HashMap<Uuid, Vec<String>>;

	const KIND: rpc::Kind = rpc::Kind::Query;
	const NAME: &'static str = "report_status_batch";

	fn run(
		self,
		cx: &rpc::QueryCx,
	) -> impl Future<Output = rpc::Result<HashMap<Uuid, Vec<String>>>> + Send {
		batch_environment_secrets(cx, self)
	}
}

async fn batch_environment_secrets(
	cx: &rpc::QueryCx,
	args: BatchEnvironmentSecrets,
) -> rpc::Result<HashMap<Uuid, Vec<String>>> {
	let caller = worker(cx.context())?;
	let services = services(cx.context())?;
	let db = cx.db();
	live_worker(db, caller).await?;
	let Some(cluster_id) = caller.cluster else {
		return Ok(HashMap::new());
	};

	if args.environments.is_empty() {
		return Ok(HashMap::new());
	}

	let env_ids: Vec<Id<crate::tables::Environment>> =
		args.environments.into_iter().map(Id::from_uuid).collect();
	let placements = Placement::query()
		.filter(|row| {
			row.environment_id.in_list(env_ids)
				& row.cluster_id.eq(cluster_id)
				& row.removing.eq(false)
		})
		.all(db)
		.await?;

	let mut out = HashMap::with_capacity(placements.len());

	for placement in placements {
		let values = load_environment_secrets(db, services, placement.environment_id).await?;

		if !values.is_empty() {
			out.insert(placement.environment_id.uuid(), values);
		}
	}

	Ok(out)
}

/// Chunk size for batched `IN (...)` lookups in `cluster_environments`:
/// safely below SQLite's 999 bind-parameter limit while keeping Postgres fast.
const CLUSTER_ENV_CHUNK: usize = 500;

/// Maximum page size when a caller specifies `limit` on `cluster_environments`.
const MAX_CLUSTER_ENV_PAGE: u32 = 5_000;

/// Resolves a batch of at most [`CLUSTER_ENV_CHUNK`] placements into
/// [`ClusterEnvironment`] entries using 3 batched `in_list` queries.
async fn resolve_placement_batch(
	db: &impl super::organizations::Directory,
	placements: &[Placement],
	out: &mut Vec<ClusterEnvironment>,
) -> rpc::Result<()> {
	let env_ids: Vec<Id<crate::tables::Environment>> =
		placements.iter().map(|p| p.environment_id).collect();

	if env_ids.is_empty() {
		return Ok(());
	}

	let environments: HashMap<Id<crate::tables::Environment>, crate::tables::Environment> =
		crate::tables::Environment::query()
			.filter(|row| row.id.in_list(env_ids))
			.all(db)
			.await?
			.into_iter()
			.map(|row| (row.id, row))
			.collect();

	let mut project_ids: Vec<Id<crate::tables::Project>> =
		environments.values().map(|env| env.project_id).collect();
	project_ids.sort_unstable();
	project_ids.dedup();

	if project_ids.is_empty() {
		return Ok(());
	}

	let projects: HashMap<Id<crate::tables::Project>, crate::tables::Project> =
		crate::tables::Project::query()
			.filter(|row| row.id.in_list(project_ids))
			.all(db)
			.await?
			.into_iter()
			.map(|row| (row.id, row))
			.collect();

	let mut org_ids: Vec<Id<leptoskit_auth::Organization>> = projects
		.values()
		.map(|project| project.organization_id)
		.collect();
	org_ids.sort_unstable();
	org_ids.dedup();

	if org_ids.is_empty() {
		return Ok(());
	}

	let organizations: HashMap<Id<leptoskit_auth::Organization>, super::organizations::Org> =
		super::organizations::Org::all_of(db, org_ids)
			.await?
			.into_iter()
			.map(|row| (row.id, row))
			.collect();

	for placement in placements {
		let Some(environment) = environments.get(&placement.environment_id) else {
			continue;
		};
		let Some(project) = projects.get(&environment.project_id) else {
			continue;
		};
		let Some(organization) = organizations.get(&project.organization_id) else {
			continue;
		};
		out.push(ClusterEnvironment {
			environment: RuntimeValue(super::deployments::environment_ref(
				organization,
				project,
				environment,
			)),
		});
	}

	Ok(())
}

pub(crate) async fn cluster_environments(
	cx: &rpc::QueryCx,
	after: Option<Uuid>,
	limit: Option<u32>,
) -> rpc::Result<Vec<ClusterEnvironment>> {
	let caller = worker(cx.context())?;

	if caller.role != WorkerRole::Cluster {
		return Err(rpc::Error::forbidden(
			"cluster_worker_required: only a cluster's worker lists its placed environments",
		));
	}

	let db = cx.db();
	live_worker(db, caller).await?;
	let Some(cluster_id) = caller.cluster else {
		return Ok(Vec::new());
	};

	let max_items =
		limit.map(|n| usize::try_from(n.clamp(1, MAX_CLUSTER_ENV_PAGE)).unwrap_or(usize::MAX));
	let mut cursor = after.map(Id::<crate::tables::Environment>::from_uuid);
	let mut out = Vec::new();
	let hibernated = SuspendReason::IdleHibernation.as_str();

	loop {
		let batch_size = match max_items {
			Some(max) => {
				let remaining = max.saturating_sub(out.len());
				if remaining == 0 {
					break;
				}

				remaining.min(CLUSTER_ENV_CHUNK)
			}
			None => CLUSTER_ENV_CHUNK,
		};

		let placements = Placement::query()
			.filter(|row| {
				// Skip idle-hibernated environments: their namespaces were
				// deleted to reclaim cluster capacity, so restarted workers
				// should not re-track and scrape them until woken.
				let base = row.cluster_id.eq(cluster_id)
					& row.removing.eq(false)
					& (row.suspended_reason.is_null() | row.suspended_reason.ne(hibernated));
				match cursor {
					Some(last) => base & row.environment_id.gt(last),
					None => base,
				}
			})
			.order_by(|row| row.environment_id.asc())
			.limit(batch_size as u64)
			.all(db)
			.await?;

		if placements.is_empty() {
			break;
		}

		let fetched = placements.len();
		cursor = placements.last().map(|row| row.environment_id);
		resolve_placement_batch(db, &placements, &mut out).await?;

		if fetched < batch_size {
			break;
		}
	}

	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::workers::PAIRING_CODE_LEN;

	#[test]
	fn a_pairing_code_has_the_length_the_constant_says() {
		let code = format!("lkp_{}", "a".repeat(PAIRING_CODE_LEN));
		assert!(is_pairing_code(&code));
	}

	#[test]
	fn status_chunks_serializes_splits_and_round_trips_through_gzip() {
		assert!(status_chunks(&[]).expect("empty").is_empty());

		let now = leptoskit_db::now();
		let lines: Vec<StoredLine> = (0..6)
			.map(|index| StoredLine {
				at: now,
				process: Some("web".to_owned()),
				pod: Some("web-0".to_owned()),
				text: format!("runtime line {index} with payload"),
			})
			.collect();

		let single = status_chunks(&lines).expect("single chunk");
		assert_eq!(single.len(), 1);
		assert_eq!(single[0].0.len(), lines.len());
		assert!(single[0].1.starts_with(&[0x1f, 0x8b]));
		assert_eq!(
			logs::decode_chunk(&single[0].1).expect("decode single"),
			lines
		);

		let split = status_chunks_with_limit(&lines, 240).expect("split chunks");
		assert!(split.len() >= 2);
		let mut decoded = Vec::new();

		for (group, payload) in split {
			assert!(payload.starts_with(&[0x1f, 0x8b]));
			let chunk_lines = logs::decode_chunk(&payload).expect("decode split chunk");
			assert_eq!(chunk_lines.as_slice(), group);
			decoded.extend(chunk_lines);
		}

		assert_eq!(decoded, lines);
	}

	#[tokio::test]
	async fn workers_summaries_batches_organizations_and_clusters_including_empty() {
		let db = leptoskit_db::testing::sqlite_migrated(crate::MIGRATIONS).await;
		let system = db.system("test: worker summaries");
		assert!(summaries(&system, &[]).await.expect("empty").is_empty());

		let org = super::super::organizations::made(&db, "worker-batch-org", "hobby").await;
		let cluster = crate::tables::NewCluster {
			name: "eu-batch".to_owned(),
			region: "eu-central".to_owned(),
			facts: Json(crate::operator::ClusterFacts::default()),
			capacity_notes: String::new(),
		}
		.insert(&system)
		.await
		.expect("cluster");

		let shared = NewWorker {
			name: "shared-builder".to_owned(),
			role: WorkerRole::Build,
			organization_id: None,
			cluster_id: None,
			prefix: "aaaaaaaaaaaa".to_owned(),
			secret_hash: vec![1; 32],
			capabilities: Json(Vec::new()),
			last_seen_at: None,
			revoked_at: None,
		}
		.insert(&system)
		.await
		.expect("shared worker");
		let dedicated = NewWorker {
			name: "org-builder".to_owned(),
			role: WorkerRole::Build,
			organization_id: Some(org.id),
			cluster_id: None,
			prefix: "bbbbbbbbbbbb".to_owned(),
			secret_hash: vec![2; 32],
			capabilities: Json(vec!["linux-x86_64".to_owned()]),
			last_seen_at: None,
			revoked_at: None,
		}
		.insert(&system)
		.await
		.expect("dedicated worker");
		let cluster_worker = NewWorker {
			name: "cluster-agent".to_owned(),
			role: WorkerRole::Cluster,
			organization_id: None,
			cluster_id: Some(cluster.id),
			prefix: "cccccccccccc".to_owned(),
			secret_hash: vec![3; 32],
			capabilities: Json(Vec::new()),
			last_seen_at: None,
			revoked_at: None,
		}
		.insert(&system)
		.await
		.expect("cluster worker");

		let rows = [shared, dedicated, cluster_worker];
		let batched = summaries(&system, &rows).await.expect("batched summaries");
		assert_eq!(batched.len(), 3);
		assert_eq!(batched[0].organization, None);
		assert_eq!(batched[0].cluster, None);
		assert_eq!(batched[1].organization.as_deref(), Some("worker-batch-org"));
		assert_eq!(batched[1].cluster, None);
		assert_eq!(batched[2].organization, None);
		assert_eq!(batched[2].cluster.as_deref(), Some("eu-batch"));

		for (row, item) in rows.iter().zip(&batched) {
			let single = summary(&system, row).await.expect("single summary");
			assert_eq!(&single, item);
		}
	}
}
