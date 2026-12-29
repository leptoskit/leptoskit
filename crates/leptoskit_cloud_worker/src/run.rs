//! The loop: claim a job, run it under a lease, report how it ended.

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU8;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use leptoskit_cloud::deployments::BuildStep;
use leptoskit_cloud::workers::Assignment;
use leptoskit_cloud::workers::BuildOutcome;
use leptoskit_cloud::workers::BuildServerInput;
use leptoskit_cloud::workers::JobInput;
use leptoskit_cloud::workers::JobKind;
use leptoskit_cloud::workers::JobOutcome;
use leptoskit_cloud::workers::MAX_WAIT_SECONDS;
use leptoskit_cloud::workers::PublishInput;
use leptoskit_cloud::workers::PublishOutcome;
use tokio::sync::watch;
use uuid::Uuid;

use crate::build::BuildJob;
use crate::build::Builder;
use crate::build::SourceError;
use crate::build::Stop;
use crate::client::CallError;
use crate::client::Control;
use crate::logs;
use crate::state::Marker;
use crate::state::Saved;
use crate::state::State;
use crate::state::StateError;

/// How long the log's last lines have to arrive before the outcome is
/// reported without them.
/// How many times an outcome is offered before the job is left to its
/// lease: a control plane that keeps failing is not waited on for ever.
const FINISH_TRIES: u32 = 20;

const LOG_FLUSH: Duration = Duration::from_secs(30);

/// How long the worker waits before asking again while the control plane
/// still counts a job as its own.
const HELD_WAIT: Duration = Duration::from_secs(5);

/// The longest wait between two tries of anything.
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// The job is running under a lease that holds.
const RUNNING: u8 = 0;
/// The deployment was cancelled: stop, and say so.
const CANCELLED: u8 = 1;
/// The lease is gone: stop, and say nothing, for nobody is listening.
const LOST: u8 = 2;

/// Default interval between cluster status and runtime-log reports.
pub const DEFAULT_STATUS_EVERY: Duration = Duration::from_secs(30);

/// Default number of cluster jobs one cluster worker runs concurrently.
pub const DEFAULT_CLUSTER_CONCURRENCY: u32 = 16;

/// How a worker runs.
#[derive(Clone, Debug)]
pub struct Settings {
	/// How long one `claim` waits for a job, 20 seconds at most.
	pub wait_seconds: u32,
	/// Where each build's directory is made, and deleted.
	pub workspace: PathBuf,
	/// How often a lease is renewed. A third of the lease when unset.
	pub renew_every: Option<Duration>,
	/// When true, clears stale unfinished cluster-job markers (with no saved
	/// outcome) on startup with a warning instead of exiting with
	/// [`RunError::Unreconciled`]. Useful for Kubernetes deployments where
	/// crashing on restart would enter `CrashLoopBackOff`.
	pub reconcile_on_start: bool,
	/// How often a cluster worker scrapes `Runtime::status` and
	/// `Runtime::logs` for tracked environments and sends status reports.
	/// `None` disables periodic reporting, and with it passing a renewed
	/// Postgres authority on to running apps.
	pub status_every: Option<Duration>,
	/// Maximum jobs a cluster worker runs concurrently (`1..=256`). Ignored
	/// for build workers, which always run one job at a time.
	pub concurrency: u32,
	/// Ends every process still running under this one after a build
	/// worker's job, so nothing a build left behind runs beside the next.
	/// Only for a process that is nothing but the worker.
	pub end_leftovers: bool,
}

impl Settings {
	/// Builds under `workspace`, waiting as long as `claim` allows.
	#[must_use]
	pub fn new(workspace: impl Into<PathBuf>) -> Self {
		Self {
			wait_seconds: MAX_WAIT_SECONDS,
			workspace: workspace.into(),
			renew_every: None,
			reconcile_on_start: false,
			status_every: Some(DEFAULT_STATUS_EVERY),
			concurrency: 1,
			end_leftovers: false,
		}
	}
}

/// Why the worker stopped, or couldn't take a step.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
	#[error(transparent)]
	State(#[from] StateError),
	#[error(transparent)]
	Call(CallError),
	#[error("the control plane no longer knows this worker's key: it was revoked. Pair again")]
	Revoked,
	#[error(
		"job {job} ({kind:?}) was started and never reported, so whether it took effect is \
		 unknown. It is never run twice: an operator reconciles it from what the cluster runs, \
		 and then `leptoskit-cloud-worker forget` lets this worker start"
	)]
	Unreconciled { job: Uuid, kind: JobKind },
	#[error(
		"job {job} left processes running that couldn't be ended; no other build may run beside them"
	)]
	Leftovers { job: Uuid },
}

/// How a job the worker ran ended, for the worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
	/// The control plane has the outcome.
	Reported(JobOutcome),
	/// Nothing was reported, and the control plane gives the job out again
	/// when its lease runs out: why.
	Abandoned(String),
}

/// What one turn of the loop did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
	/// There was no job.
	Idle,
	/// The control plane still counts a job as this worker's, until its
	/// lease runs out.
	Held,
	/// A job ran.
	Ran { job: Uuid, ended: Ended },
}

/// A paired worker.
#[derive(Debug)]
pub struct Worker<B> {
	control: Control,
	state: Arc<State>,
	builder: B,
	/// What a cluster's worker does with its jobs, when this is one.
	cluster: Option<crate::cluster::ClusterRole>,
	/// What a build worker publishes with, when it publishes.
	publisher: Option<crate::publish::CommandPublisher>,
	/// For presigned addresses: no key, and no redirects.
	downloads: reqwest::Client,
	settings: Settings,
}

/// What a job does.
#[derive(Clone, Copy)]
enum Work<'a> {
	Build(&'a BuildServerInput),
	Publish(&'a PublishInput, &'a crate::publish::CommandPublisher),
	Cluster(&'a crate::cluster::ClusterRole),
}

/// A cluster job's outcome, in a few words for the operator.
fn summary(outcome: &JobOutcome) -> String {
	use leptoskit_cloud::workers::BackupOutcome;
	use leptoskit_cloud::workers::DestroyOutcome;
	use leptoskit_cloud::workers::ReleaseOutcome;
	use leptoskit_cloud::workers::RestoreOutcome;
	use leptoskit_cloud::workers::SuspendOutcome;

	match outcome {
		JobOutcome::Release(ReleaseOutcome::Applied) => "applied".to_owned(),
		JobOutcome::Release(ReleaseOutcome::NotReady { process, reason }) => {
			format!("{process} never became ready: {reason}")
		}
		JobOutcome::Release(ReleaseOutcome::MigrationsFailed { reason }) => {
			format!("migrations failed: {reason}")
		}
		JobOutcome::DestroyEnvironment(DestroyOutcome::Destroyed) => "removed".to_owned(),
		JobOutcome::SuspendEnvironment(SuspendOutcome::Suspended) => "suspended".to_owned(),
		JobOutcome::DestroyEnvironment(DestroyOutcome::Failed { reason })
		| JobOutcome::SuspendEnvironment(SuspendOutcome::Failed { reason })
		| JobOutcome::BackupDatabase(BackupOutcome::Failed { reason })
		| JobOutcome::RestoreDatabase(RestoreOutcome::Failed { reason })
		| JobOutcome::BuildServer(BuildOutcome::Failed { reason, .. })
		| JobOutcome::Publish(PublishOutcome::Failed { reason }) => format!("failed: {reason}"),
		JobOutcome::Publish(PublishOutcome::Published(report)) => {
			format!("published to {} stores", report.stores.len())
		}
		JobOutcome::BackupDatabase(BackupOutcome::Taken(_)) => "backed up".to_owned(),
		JobOutcome::RestoreDatabase(RestoreOutcome::Restored { .. }) => "restored".to_owned(),
		JobOutcome::BuildServer(BuildOutcome::Succeeded(_)) => "built".to_owned(),
		JobOutcome::BuildServer(BuildOutcome::Stopped)
		| JobOutcome::Publish(PublishOutcome::Stopped) => "stopped".to_owned(),
	}
}

/// Tells the operator `text`, which may hold a build's words: no control
/// character reaches their terminal or journal.
pub(crate) fn note(text: &str) {
	let text: String = text
		.chars()
		.map(|c| if c.is_control() { ' ' } else { c })
		.collect();
	eprintln!("leptoskit-cloud-worker: {text}");
}

/// Deletes `path` and everything in it, even what a build made
/// unreadable to its own user, or gave to another user of a rootless
/// `BuildKit`'s namespace. Links are removed, never followed.
pub(crate) fn remove_all(path: &Path) -> std::io::Result<()> {
	use std::os::unix::fs::PermissionsExt as _;

	if std::fs::remove_dir_all(path).is_ok() {
		return Ok(());
	}

	fn open_up(path: &Path) {
		let Ok(metadata) = std::fs::symlink_metadata(path) else {
			return;
		};

		if metadata.is_dir() {
			let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));

			if let Ok(entries) = std::fs::read_dir(path) {
				for entry in entries.flatten() {
					open_up(&entry.path());
				}
			}
		}
	}

	open_up(path);

	let Err(error) = std::fs::remove_dir_all(path) else {
		return Ok(());
	};

	// Only that namespace's root may delete those.
	let removed = std::process::Command::new("rootlesskit")
		.args(["rm", "-rf", "--"])
		.arg(path)
		.stdin(std::process::Stdio::null())
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.status();

	match removed {
		Ok(status) if status.success() => Ok(()),
		_ => Err(error),
	}
}

/// How many bytes the files under `path` hold, or `None` when some of it
/// can't be read: a size that can't be known is never taken to be small.
/// Links are counted, not followed.
pub(crate) fn bytes_under(path: &Path) -> Option<u64> {
	let metadata = std::fs::symlink_metadata(path).ok()?;

	if !metadata.is_dir() {
		return Some(metadata.len());
	}

	let mut bytes = 0;

	for entry in std::fs::read_dir(path).ok()? {
		bytes += bytes_under(&entry.ok()?.path())?;
	}

	Some(bytes)
}

/// Deletes what builds left in `workspace`: a worker that was killed, or
/// stopped by a second signal, leaves its build's directory behind.
fn sweep(workspace: &Path) {
	let Ok(entries) = std::fs::read_dir(workspace) else {
		return;
	};

	for entry in entries.flatten() {
		if entry.file_name().to_string_lossy().starts_with("build-")
			&& remove_all(&entry.path()).is_err()
		{
			note(&format!(
				"{} was left by an earlier build and couldn't be deleted",
				entry.path().display()
			));
		}
	}
}

fn kind_of(input: &JobInput) -> JobKind {
	match input {
		JobInput::BuildServer(_) => JobKind::BuildServer,
		JobInput::Release(_) => JobKind::Release,
		JobInput::DestroyEnvironment(_) => JobKind::DestroyEnvironment,
		JobInput::SuspendEnvironment(_) => JobKind::SuspendEnvironment,
		JobInput::BackupDatabase(_) => JobKind::BackupDatabase,
		JobInput::RestoreDatabase(_) => JobKind::RestoreDatabase,
		JobInput::Publish(_) => JobKind::Publish,
	}
}

/// Keeps `job`'s lease, and says in `fate` and through `stop` when the job
/// should end early.
async fn keep_lease(
	control: Control,
	job: Uuid,
	every: Duration,
	lease: Duration,
	fate: Arc<AtomicU8>,
	stop: watch::Sender<bool>,
) {
	let mut held_until = Instant::now() + lease;

	loop {
		tokio::time::sleep(every).await;

		match control.renew(job).await {
			Ok(renewed) => {
				held_until = Instant::now() + lease;

				if renewed.cancelled && fate.load(Ordering::SeqCst) == RUNNING {
					fate.store(CANCELLED, Ordering::SeqCst);
					let _ = stop.send(true);
				}
			}
			// Unanswered renewals cost nothing until the lease they were
			// meant to extend has run out.
			Err(error) if error.is_transient() && Instant::now() < held_until => {}
			Err(_) => {
				fate.store(LOST, Ordering::SeqCst);
				let _ = stop.send(true);
				return;
			}
		}
	}
}

/// Waits until `shutdown` says to stop. With nobody left to say so, it
/// waits for ever.
async fn asked(shutdown: &mut watch::Receiver<bool>) {
	if shutdown.wait_for(|asked| *asked).await.is_err() {
		std::future::pending::<()>().await;
	}
}

impl<B: Builder> Worker<B> {
	/// A worker that calls `control` with its key, keeps its state in
	/// `state`, and builds with `builder`.
	///
	/// # Errors
	///
	/// When the workspace directory can't be made.
	pub fn new(
		control: Control,
		state: State,
		builder: B,
		settings: Settings,
	) -> Result<Self, RunError> {
		crate::state::private_directory(&settings.workspace)?;
		sweep(&settings.workspace);
		let downloads = reqwest::Client::builder()
			.redirect(reqwest::redirect::Policy::none())
			.connect_timeout(Duration::from_secs(10))
			.build()
			.map_err(|error| StateError::Io {
				path: settings.workspace.clone(),
				source: std::io::Error::other(error),
			})?;
		Ok(Self {
			control,
			state: Arc::new(state),
			builder,
			cluster: None,
			publisher: None,
			downloads,
			settings,
		})
	}

	/// Takes a cluster's jobs with `cluster`: releases and removals.
	#[must_use]
	pub fn with_cluster(mut self, cluster: crate::cluster::ClusterRole) -> Self {
		self.cluster = Some(cluster);
		self
	}

	/// Takes publish jobs with `publisher`.
	#[must_use]
	pub fn with_publisher(mut self, publisher: crate::publish::CommandPublisher) -> Self {
		self.publisher = Some(publisher);
		self
	}

	/// The worker's state directory.
	pub fn state(&self) -> &State {
		&self.state
	}

	/// Sends every saved outcome still on disk and clears its job files once
	/// acknowledged (or permanently rejected). Safe to call while other
	/// concurrent jobs are still running because only finished jobs write
	/// outcome files.
	async fn recover_saved_outcomes(&self) -> Result<(), RunError> {
		for saved in self.state.saved_outcomes()? {
			match self
				.control
				.finish(saved.job, saved.attempt, saved.outcome.clone())
				.await
			{
				Ok(_) => {
					note(&format!(
						"job {}: reported the outcome saved earlier",
						saved.job
					));
				}

				Err(error) if error.is_unauthorized() => return Err(RunError::Revoked),

				Err(error) if error.is_transient() => return Err(RunError::Call(error)),
				// The control plane has settled the job another way: the
				// lease ran out and it was given out again, or an operator
				// reconciled it.
				Err(error) => {
					note(&format!(
						"job {}: the saved outcome was no longer wanted ({error})",
						saved.job
					));
				}
			}

			self.state.clear_job(saved.job)?;
		}

		Ok(())
	}

	/// Settles what a worker that stopped mid-job left behind: sends every
	/// outcome that was saved (across both legacy single-file and per-job
	/// markers), and drops the markers of builds/publishes that never got as
	/// far as an outcome.
	///
	/// # Errors
	///
	/// [`RunError::Unreconciled`] for a job other than a build that was
	/// started and has no outcome; [`RunError::Call`] when a saved outcome
	/// couldn't be sent yet; [`RunError::Revoked`].
	pub async fn recover(&self) -> Result<(), RunError> {
		self.recover_saved_outcomes().await?;

		for marker in self.state.pending_markers()? {
			if marker.kind == JobKind::Publish {
				// A publish whose lease runs out fails, and is never run
				// again: it may have reached a store.
				note(&format!(
					"job {}: the publish was interrupted; it fails when its lease runs out, and \
					 isn't run again",
					marker.job
				));
				self.state.clear_job(marker.job)?;
				continue;
			}

			if marker.kind != JobKind::BuildServer {
				if self.settings.reconcile_on_start {
					note(&format!(
						"job {} ({:?}) was interrupted before reporting; clearing stale marker \
						 because reconcile_on_start is enabled",
						marker.job, marker.kind
					));
					self.state.clear_job(marker.job)?;
					continue;
				}

				return Err(RunError::Unreconciled {
					job: marker.job,
					kind: marker.kind,
				});
			}

			// A build's only effect is an image named by its digest, so one
			// that was interrupted is simply built again.
			note(&format!(
				"job {}: the build was interrupted; it is built again when its lease runs out",
				marker.job
			));
			self.state.clear_job(marker.job)?;
		}

		self.state.cleanup_empty_jobs_dir();
		Ok(())
	}

	/// Takes one turn: settles anything left behind, asks for a job, and
	/// runs it to its end.
	///
	/// # Errors
	///
	/// As [`recover`](Self::recover), and [`RunError::Call`] when the
	/// control plane couldn't be asked.
	pub async fn step(&self) -> Result<Step, RunError> {
		self.recover().await?;

		let assignment = match self.control.claim(self.settings.wait_seconds).await {
			Ok(Some(assignment)) => assignment,
			Ok(None) => return Ok(Step::Idle),

			Err(error) if error.is_unauthorized() => return Err(RunError::Revoked),

			Err(error) if error.is("job_held") => return Ok(Step::Held),
			Err(error) => return Err(RunError::Call(error)),
		};

		let job = assignment.job;

		let ended = match (&assignment.input, &self.cluster) {
			(JobInput::BuildServer(input), None) => {
				note(&format!(
					"job {job}: building {}/{} #{} (attempt {})",
					input.deployment.organization,
					input.deployment.project,
					input.deployment.number,
					assignment.attempt
				));
				self.job(&assignment, Work::Build(input)).await?
			}

			(JobInput::Publish(input), None) if self.publisher.is_some() => {
				note(&format!(
					"job {job}: publishing {}/{} to {} (attempt {})",
					input.organization,
					input.project,
					input.stores.join(", "),
					assignment.attempt
				));
				let publisher = self.publisher.as_ref().expect("checked above");
				self.job(&assignment, Work::Publish(input, publisher))
					.await?
			}

			(input, Some(cluster))
				if !matches!(input, JobInput::BuildServer(_) | JobInput::Publish(_)) =>
			{
				note(&format!(
					"job {job}: {:?} (attempt {})",
					kind_of(input),
					assignment.attempt
				));
				self.job(&assignment, Work::Cluster(cluster)).await?
			}
			// Nothing is started, so nothing needs reconciling: the lease
			// runs out and says the job never began.
			(other, _) => {
				let kind = kind_of(other);
				note(&format!("job {job}: this worker doesn't run {kind:?} jobs"));
				Ended::Abandoned(format!("this worker doesn't run {kind:?} jobs"))
			}
		};

		if self.settings.end_leftovers && self.cluster.is_none() {
			match crate::leftovers::end().await {
				(0, _) => {}
				(ended, false) => note(&format!("job {job}: ended {ended} processes it left")),
				// A worker that stops is started again with none of them.
				(_, true) => return Err(RunError::Leftovers { job }),
			}
		}

		Ok(Step::Ran { job, ended })
	}

	/// Fetches and builds, or says why there is nothing to report.
	async fn build_in(
		&self,
		input: &BuildServerInput,
		attempt: crate::images::Attempt,
		log: &logs::LogSink,
		stop: &Stop,
	) -> Result<BuildOutcome, String> {
		let workspace = tempfile::Builder::new()
			.prefix("build-")
			.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
			.tempdir_in(&self.settings.workspace)
			.map_err(|error| format!("the workspace couldn't be made: {}", error.kind()))?;
		let source = workspace.path().join("source");
		let scratch = workspace.path().join("scratch");
		tokio::fs::create_dir(&scratch)
			.await
			.map_err(|error| format!("the workspace couldn't be made: {}", error.kind()))?;
		log.line("worker: fetching the source");
		let mut fetching = stop.clone();
		let fetched = crate::build::fetch(
			&self.downloads,
			input.into(),
			&source,
			&scratch,
			&mut fetching,
		)
		.await;

		let outcome = match fetched {
			// The fetch waited for the unpack it started, so nothing is
			// left writing in the workspace.
			Err(SourceError::Stopped) => Ok(BuildOutcome::Stopped),
			Err(SourceError::Wrong(reason)) => {
				log.line(format!("worker: {reason}"));
				Ok(BuildOutcome::Failed {
					reason,
					steps: Vec::new(),
				})
			}
			Err(error) => Err(error.to_string()),
			Ok(unpacked) => {
				log.line(format!(
					"worker: unpacked {} files, {} bytes",
					unpacked.files.len(),
					unpacked.bytes
				));
				let built = self
					.builder
					.build(BuildJob {
						input,
						source: &source,
						scratch: &scratch,
						log: log.clone(),
						stop: stop.clone(),
					})
					.await;
				self.keep_image(input, attempt, built, &scratch, log, stop)
					.await
			}
		};

		// The source and everything the build wrote go, however it ended.
		let directory = workspace.keep();

		if tokio::task::spawn_blocking(move || remove_all(&directory))
			.await
			.map_or(true, |removed| removed.is_err())
		{
			note("a build's directory couldn't be deleted");
		}

		outcome
	}

	/// Hands over the image of a build that succeeded, when the cloud stores
	/// it: the deployment it is for can't start without it, so a build whose
	/// image is refused has failed.
	async fn keep_image(
		&self,
		input: &BuildServerInput,
		attempt: crate::images::Attempt,
		built: BuildOutcome,
		scratch: &Path,
		log: &logs::LogSink,
		stop: &Stop,
	) -> Result<BuildOutcome, String> {
		let BuildOutcome::Succeeded(mut output) = built else {
			return Ok(built);
		};

		if !input.image_upload {
			return Ok(BuildOutcome::Succeeded(output));
		}

		let started = Instant::now();
		let layout = scratch.join(crate::images::IMAGE_LAYOUT);
		let mut stop = stop.clone();
		let handed_over = tokio::select! {
			handed_over = crate::images::hand_over(
				&self.control,
				&self.downloads,
				attempt,
				&layout,
				&output,
				log,
			) => handed_over,
			() = stop.stopped() => return Ok(BuildOutcome::Stopped),
		};
		output.steps.push(BuildStep {
			name: "store the image".to_owned(),
			millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
			cached_percent: None,
		});

		match handed_over {
			Ok(()) => Ok(BuildOutcome::Succeeded(output)),
			Err(crate::images::ImageError::Refused(reason)) => {
				log.line(format!("worker: {reason}"));
				Ok(BuildOutcome::Failed {
					reason,
					steps: output.steps,
				})
			}
			Err(error @ crate::images::ImageError::Unavailable(_)) => {
				log.line(format!("worker: {error}"));
				Err(error.to_string())
			}
		}
	}

	/// Fetches and publishes, or says why there is nothing to report.
	async fn publish_in(
		&self,
		input: &PublishInput,
		publisher: &crate::publish::CommandPublisher,
		credentials: leptoskit_cloud::workers::LeasedSecrets,
		log: &logs::LogSink,
		stop: &Stop,
	) -> Result<PublishOutcome, String> {
		let workspace = tempfile::Builder::new()
			.prefix("build-")
			.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
			.tempdir_in(&self.settings.workspace)
			.map_err(|error| format!("the workspace couldn't be made: {}", error.kind()))?;
		let source = workspace.path().join("source");
		let scratch = workspace.path().join("scratch");
		tokio::fs::create_dir(&scratch)
			.await
			.map_err(|error| format!("the workspace couldn't be made: {}", error.kind()))?;
		log.line("worker: fetching the source");
		let mut fetching = stop.clone();
		let fetched = crate::build::fetch(
			&self.downloads,
			input.into(),
			&source,
			&scratch,
			&mut fetching,
		)
		.await;

		let outcome = match fetched {
			// The fetch waited for the unpack it started, so nothing is
			// left writing in the workspace.
			Err(SourceError::Stopped) => Ok(PublishOutcome::Stopped),
			// Nothing reached a store, but a publish is never run again.
			Err(error) => {
				log.line(format!("worker: {error}"));
				Ok(PublishOutcome::Failed {
					reason: error.to_string(),
				})
			}
			Ok(unpacked) => {
				log.line(format!(
					"worker: unpacked {} files, {} bytes",
					unpacked.files.len(),
					unpacked.bytes
				));
				Ok(publisher
					.publish(crate::publish::PublishJob {
						input,
						source: &source,
						scratch: &scratch,
						credentials,
						log: log.clone(),
						stop: stop.clone(),
					})
					.await)
			}
		};

		// The source, and everything the publish wrote, goes.
		let directory = workspace.keep();

		if tokio::task::spawn_blocking(move || remove_all(&directory))
			.await
			.map_or(true, |removed| removed.is_err())
		{
			note("a publish's directory couldn't be deleted");
		}

		outcome
	}

	/// Runs a job from its marker to its reported outcome.
	async fn job(&self, assignment: &Assignment, work: Work<'_>) -> Result<Ended, RunError> {
		let job = assignment.job;
		let attempt = assignment.attempt;
		// Before anything runs: a worker that dies from here on knows on
		// its return which job it had.
		self.state.start_job(&Marker {
			job,
			attempt,
			kind: kind_of(&assignment.input),
		})?;
		let lease = Duration::from_secs(u64::from(assignment.lease_seconds.max(3)));
		let every = self.settings.renew_every.unwrap_or(lease / 3);
		let fate = Arc::new(AtomicU8::new(RUNNING));
		let (stopper, stop) = Stop::new();
		let lease_task = tokio::spawn(keep_lease(
			self.control.clone(),
			job,
			every,
			lease,
			Arc::clone(&fate),
			stopper,
		));

		let (log, mut shipping) = logs::ship(self.control.clone(), job, attempt);

		let done = match work {
			Work::Build(input) => self
				.build_in(
					input,
					crate::images::Attempt {
						job,
						number: attempt,
					},
					&log,
					&stop,
				)
				.await
				.map(JobOutcome::BuildServer),
			Work::Publish(input, publisher) => self
				.publish_in(input, publisher, assignment.secrets.clone(), &log, &stop)
				.await
				.map(JobOutcome::Publish),
			Work::Cluster(cluster) => Ok(cluster.run(assignment, &log).await),
		};

		let is_cluster = matches!(work, Work::Cluster(_));

		let outcome = match (fate.load(Ordering::SeqCst), done) {
			// A cluster job (release/destroy/restore) may have already taken
			// effect on the cluster, and the control plane accepts a late
			// `finish` for it — never discard a completed cluster outcome just
			// because the lease lapsed while waiting for rollout readiness.
			(LOST, Ok(done)) if is_cluster => {
				note(&format!(
					"job {job}: lease lapsed before completion; still reporting cluster outcome"
				));
				Ok(done)
			}

			(LOST, _) => Err("its lease ran out".to_owned()),
			// Only a build stops when its deployment is cancelled; a
			// cluster's job runs to its end.
			(CANCELLED, _) if matches!(work, Work::Build(_)) => {
				Ok(JobOutcome::BuildServer(BuildOutcome::Stopped))
			}

			(_, done) => done,
		};

		// Every sink is dropped, so the log's task ends once it has sent
		// what it holds.
		drop(log);

		let outcome = match outcome {
			Ok(outcome) => outcome,
			Err(reason) => {
				shipping.abort();
				lease_task.abort();
				self.state.clear_job(job)?;
				self.state.cleanup_empty_jobs_dir();
				note(&format!("job {job}: left for another attempt: {reason}"));
				return Ok(Ended::Abandoned(reason));
			}
		};

		let ended = finish_and_clear_job(
			&self.control,
			&self.state,
			job,
			attempt,
			outcome,
			&mut shipping,
			&lease_task,
			&fate,
			is_cluster,
		)
		.await?;
		self.state.cleanup_empty_jobs_dir();
		Ok(ended)
	}

	/// Scrapes and reports runtime status and logs once for every tracked
	/// environment (no-op for build workers). Returns how many reports
	/// succeeded.
	pub async fn report_status_once(&self) -> usize {
		let Some(cluster) = &self.cluster else {
			return 0;
		};
		cluster
			.report_all(&self.control)
			.await
			.into_iter()
			.filter(|(_, outcome)| outcome.is_ok())
			.count()
	}

	/// Re-hydrates tracked cluster environments from the control plane so
	/// restarted cluster workers immediately resume status and log reporting.
	///
	/// # Errors
	///
	/// [`RunError::Revoked`] on 401, or [`RunError::Call`] on transient
	/// failure.
	pub async fn rehydrate_cluster(&self) -> Result<usize, RunError> {
		let Some(cluster) = &self.cluster else {
			return Ok(0);
		};

		match cluster.rehydrate(&self.control).await {
			Ok(count) => Ok(count),

			Err(error) if error.is_unauthorized() => Err(RunError::Revoked),
			Err(error) => Err(RunError::Call(error)),
		}
	}

	/// Runs until `shutdown` says so, finishing any in-flight job(s) first.
	///
	/// # Errors
	///
	/// [`RunError::Revoked`], [`RunError::Unreconciled`], or a state
	/// directory that can't be used. A control plane that can't be reached
	/// is waited for.
	pub async fn run(&self, mut shutdown: watch::Receiver<bool>) -> Result<(), RunError> {
		let mut wait = Duration::from_secs(1);
		let mut needs_rehydrate = self.cluster.is_some();

		if let Some(cluster) = &self.cluster {
			match cluster.rehydrate(&self.control).await {
				Ok(count) => {
					needs_rehydrate = false;
					if count > 0 {
						note(&format!(
							"rehydrated {count} placed environment(s) for status reporting"
						));
					}
				}

				Err(error) if error.is_unauthorized() => return Err(RunError::Revoked),
				Err(error) => {
					note(&format!(
						"couldn't rehydrate placed environments yet (will retry): {error}"
					));
				}
			}
		}

		// For cluster workers, periodically report observed pod status and
		// recent runtime logs so `environment_status`, `runtime_logs`, and
		// compute metering stay up to date.
		let (status_trigger, status_rx) = watch::channel(0_u64);
		let (revoked_tx, mut revoked_rx) = watch::channel(false);

		let status_task = match (&self.cluster, self.settings.status_every) {
			(Some(cluster), Some(interval)) if !interval.is_zero() => {
				Some(tokio::spawn(status_reporter_loop(
					cluster.clone(),
					self.control.clone(),
					interval,
					needs_rehydrate,
					status_rx,
					shutdown.clone(),
					revoked_tx,
				)))
			}

			_ => None,
		};

		let result = if let Some(cluster) = self
			.cluster
			.as_ref()
			.filter(|_| self.settings.concurrency > 1)
		{
			self.run_concurrent_cluster(cluster, shutdown, &status_trigger, revoked_rx)
				.await
		} else {
			let mut triggers = 0_u64;

			loop {
				if *revoked_rx.borrow() {
					break Err(RunError::Revoked);
				}

				if *shutdown.borrow() {
					break Ok(());
				}

				let pause = match self.step().await {
					// A `claim` that doesn't wait would otherwise ask without rest.
					Ok(Step::Idle) if self.settings.wait_seconds == 0 => Duration::from_secs(1),
					Ok(Step::Idle) => {
						wait = Duration::from_secs(1);
						continue;
					}
					Ok(Step::Ran { .. }) => {
						wait = Duration::from_secs(1);
						if self.cluster.is_some() {
							triggers = triggers.wrapping_add(1);
							let _ = status_trigger.send(triggers);
						}

						continue;
					}
					Ok(Step::Held) => HELD_WAIT,
					Err(RunError::Call(error)) => {
						note(&format!("waiting for the control plane: {error}"));
						let pause = wait;
						wait = (wait * 2).min(MAX_BACKOFF);
						pause
					}
					Err(error) => break Err(error),
				};

				tokio::select! {
					() = tokio::time::sleep(pause) => {}
					() = asked(&mut shutdown) => {}
					() = asked(&mut revoked_rx) => {}
				}
			}
		};

		drop(status_trigger);

		if let Some(mut task) = status_task
			&& tokio::time::timeout(Duration::from_secs(5), &mut task)
				.await
				.is_err()
		{
			task.abort();
		}

		result
	}

	async fn recover_until_ready(
		&self,
		shutdown: &mut watch::Receiver<bool>,
		revoked_rx: &mut watch::Receiver<bool>,
	) -> Result<bool, RunError> {
		let mut wait = Duration::from_secs(1);

		loop {
			if *revoked_rx.borrow() {
				return Err(RunError::Revoked);
			}

			if *shutdown.borrow() {
				return Ok(false);
			}

			match self.recover().await {
				Ok(()) => return Ok(true),
				Err(RunError::Call(error)) => {
					note(&format!("waiting for the control plane: {error}"));
					let pause = wait;
					wait = (wait * 2).min(MAX_BACKOFF);
					tokio::select! {
						() = tokio::time::sleep(pause) => {}
						() = asked(shutdown) => return Ok(false),
						() = asked(revoked_rx) => return Err(RunError::Revoked),
					}
				}
				Err(error) => return Err(error),
			}
		}
	}

	async fn run_concurrent_cluster(
		&self,
		cluster: &crate::cluster::ClusterRole,
		mut shutdown: watch::Receiver<bool>,
		status_trigger: &watch::Sender<u64>,
		mut revoked_rx: watch::Receiver<bool>,
	) -> Result<(), RunError> {
		let concurrency = self
			.settings
			.concurrency
			.clamp(1, leptoskit_cloud::workers::MAX_CLUSTER_WORKER_CONCURRENCY);

		// Settle any leftover markers/outcomes from an earlier process before
		// spawning concurrent tasks.
		if !self
			.recover_until_ready(&mut shutdown, &mut revoked_rx)
			.await?
		{
			return Ok(());
		}

		let permits = Arc::new(tokio::sync::Semaphore::new(concurrency as usize));
		let mut in_flight: tokio::task::JoinSet<Result<Ended, RunError>> =
			tokio::task::JoinSet::new();
		let status_seq = Arc::new(std::sync::atomic::AtomicU64::new(0));
		let mut needs_saved_recover = false;
		let mut wait = Duration::from_secs(1);

		let mut result = loop {
			if let Some(fatal) = reap_completed(&mut in_flight, &mut needs_saved_recover) {
				break Err(fatal);
			}

			if *revoked_rx.borrow() {
				break Err(RunError::Revoked);
			}

			if *shutdown.borrow() {
				break Ok(());
			}

			if needs_saved_recover {
				match self
					.retry_saved_outcomes(
						&mut wait,
						&mut in_flight,
						&mut needs_saved_recover,
						&mut shutdown,
						&mut revoked_rx,
					)
					.await
				{
					Ok(true) => continue,
					Ok(false) => break Ok(()),
					Err(fatal) => break Err(fatal),
				}
			}

			if in_flight.is_empty() {
				self.state.cleanup_empty_jobs_dir();
			}

			let Some(permit) = acquire_permit_or_reap(
				&permits,
				&mut in_flight,
				&mut needs_saved_recover,
				&mut shutdown,
				&mut revoked_rx,
			)
			.await?
			else {
				if *shutdown.borrow() {
					break Ok(());
				}

				continue;
			};

			let pause = match self
				.control
				.claim_with_concurrency(self.settings.wait_seconds, Some(concurrency))
				.await
			{
				Ok(Some(assignment)) => {
					wait = Duration::from_secs(1);
					self.spawn_cluster_assignment(
						cluster,
						assignment,
						permit,
						&mut in_flight,
						status_trigger,
						&status_seq,
					);
					continue;
				}

				Ok(None) if self.settings.wait_seconds == 0 => Duration::from_secs(1),
				Ok(None) => {
					wait = Duration::from_secs(1);
					continue;
				}

				Err(error) if error.is_unauthorized() => break Err(RunError::Revoked),

				Err(error) if error.is("job_held") => HELD_WAIT,
				Err(error) => {
					note(&format!("waiting for the control plane: {error}"));
					let pause = wait;
					wait = (wait * 2).min(MAX_BACKOFF);
					pause
				}
			};

			drop(permit);

			if !pause_while_draining(
				pause,
				&mut in_flight,
				&mut needs_saved_recover,
				&mut shutdown,
				&mut revoked_rx,
			)
			.await?
			{
				break Ok(());
			}
		};

		// Drain every in-flight cluster job before returning so graceful
		// shutdown never leaves a release/destroy/suspend half-applied.
		while let Some(joined) = in_flight.join_next().await {
			if let Some(fatal) = handle_joined(joined, &mut needs_saved_recover)
				&& result.is_ok()
			{
				result = Err(fatal);
			}
		}

		self.state.cleanup_empty_jobs_dir();
		result
	}

	async fn retry_saved_outcomes(
		&self,
		wait: &mut Duration,
		in_flight: &mut tokio::task::JoinSet<Result<Ended, RunError>>,
		needs_saved_recover: &mut bool,
		shutdown: &mut watch::Receiver<bool>,
		revoked_rx: &mut watch::Receiver<bool>,
	) -> Result<bool, RunError> {
		match self.recover_saved_outcomes().await {
			Ok(()) => {
				*needs_saved_recover = false;
				*wait = Duration::from_secs(1);
				Ok(true)
			}
			Err(RunError::Call(error)) => {
				note(&format!("waiting for the control plane: {error}"));
				let pause = *wait;
				*wait = (*wait * 2).min(MAX_BACKOFF);
				pause_while_draining(pause, in_flight, needs_saved_recover, shutdown, revoked_rx)
					.await
			}
			Err(error) => Err(error),
		}
	}

	fn spawn_cluster_assignment(
		&self,
		cluster: &crate::cluster::ClusterRole,
		assignment: Assignment,
		permit: tokio::sync::OwnedSemaphorePermit,
		in_flight: &mut tokio::task::JoinSet<Result<Ended, RunError>>,
		status_trigger: &watch::Sender<u64>,
		status_seq: &Arc<std::sync::atomic::AtomicU64>,
	) {
		let job = assignment.job;
		if matches!(
			assignment.input,
			JobInput::BuildServer(_) | JobInput::Publish(_)
		) {
			let kind = kind_of(&assignment.input);
			note(&format!("job {job}: this worker doesn't run {kind:?} jobs"));
			drop(permit);

			return;
		}
		note(&format!(
			"job {job}: {:?} (attempt {})",
			kind_of(&assignment.input),
			assignment.attempt
		));
		let control = self.control.clone();

		let state = Arc::clone(&self.state);
		let cluster = cluster.clone();
		let renew_every = self.settings.renew_every;
		let trigger = status_trigger.clone();
		let seq = Arc::clone(status_seq);
		in_flight.spawn(async move {
			let _permit = permit;
			let outcome = run_cluster_job(control, state, cluster, assignment, renew_every).await;
			if outcome.is_ok() {
				let next = seq.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
				let _ = trigger.send(next);
			}

			outcome
		});
	}
}

async fn acquire_permit_or_reap(
	permits: &Arc<tokio::sync::Semaphore>,
	in_flight: &mut tokio::task::JoinSet<Result<Ended, RunError>>,
	needs_saved_recover: &mut bool,
	shutdown: &mut watch::Receiver<bool>,
	revoked_rx: &mut watch::Receiver<bool>,
) -> Result<Option<tokio::sync::OwnedSemaphorePermit>, RunError> {
	tokio::select! {
		acquired = Arc::clone(permits).acquire_owned() => Ok(acquired.ok()),
		Some(joined) = in_flight.join_next(), if !in_flight.is_empty() => {
			if let Some(fatal) = handle_joined(joined, needs_saved_recover) {
				return Err(fatal);
			}

			Ok(None)
		}

		() = asked(shutdown) => Ok(None),
		() = asked(revoked_rx) => Err(RunError::Revoked),
	}
}

async fn pause_while_draining(
	pause: Duration,
	in_flight: &mut tokio::task::JoinSet<Result<Ended, RunError>>,
	needs_saved_recover: &mut bool,
	shutdown: &mut watch::Receiver<bool>,
	revoked_rx: &mut watch::Receiver<bool>,
) -> Result<bool, RunError> {
	tokio::select! {
		() = tokio::time::sleep(pause) => Ok(true),
		Some(joined) = in_flight.join_next(), if !in_flight.is_empty() => {
			if let Some(fatal) = handle_joined(joined, needs_saved_recover) {
				return Err(fatal);
			}

			Ok(true)
		}

		() = asked(shutdown) => Ok(false),
		() = asked(revoked_rx) => Err(RunError::Revoked),
	}
}

fn handle_joined(
	joined: Result<Result<Ended, RunError>, tokio::task::JoinError>,
	needs_saved_recover: &mut bool,
) -> Option<RunError> {
	match joined {
		Ok(Ok(_)) => None,
		Ok(Err(RunError::Call(error))) => {
			note(&format!(
				"a cluster job's outcome wasn't sent yet (will retry): {error}"
			));
			*needs_saved_recover = true;
			None
		}
		Ok(Err(fatal)) => Some(fatal),
		Err(join_error) => {
			note(&format!(
				"cluster job task ended unexpectedly: {join_error}"
			));
			None
		}
	}
}

fn reap_completed(
	in_flight: &mut tokio::task::JoinSet<Result<Ended, RunError>>,
	needs_saved_recover: &mut bool,
) -> Option<RunError> {
	while let Some(joined) = in_flight.try_join_next() {
		if let Some(fatal) = handle_joined(joined, needs_saved_recover) {
			return Some(fatal);
		}
	}

	None
}

/// Flushes a job's log stream, persists its outcome on disk, retries
/// `control.finish` on transient failures, aborts lease renewal, and clears the
/// per-job disk markers.
#[allow(clippy::too_many_arguments)]
async fn finish_and_clear_job(
	control: &Control,
	state: &State,
	job: Uuid,
	attempt: u32,
	outcome: JobOutcome,
	shipping: &mut tokio::task::JoinHandle<u64>,
	lease_task: &tokio::task::JoinHandle<()>,
	fate: &AtomicU8,
	is_cluster: bool,
) -> Result<Ended, RunError> {
	if tokio::time::timeout(LOG_FLUSH, &mut *shipping)
		.await
		.is_err()
	{
		shipping.abort();
		note(&format!("job {job}: reporting without the end of its log"));
	}

	// Before the control plane is told: a worker that dies between the
	// two sends this on its return.
	state.save_job(&Saved {
		job,
		attempt,
		outcome: outcome.clone(),
	})?;
	let mut wait = Duration::from_secs(1);
	let mut tries = 0;

	let ended = loop {
		tries += 1;

		match control.finish(job, attempt, outcome.clone()).await {
			Ok(_) => break Ended::Reported(outcome),

			Err(error) if error.is_unauthorized() => {
				lease_task.abort();
				return Err(RunError::Revoked);
			}

			Err(error)
				if error.is_transient()
					&& (is_cluster || fate.load(Ordering::SeqCst) != LOST)
					&& tries < FINISH_TRIES =>
			{
				tokio::time::sleep(wait).await;
				wait = (wait * 2).min(MAX_BACKOFF);
			}

			Err(error) if error.is_transient() => {
				// Keep the saved outcome on disk so `recover()` retries once
				// the control plane returns.
				lease_task.abort();
				return Err(RunError::Call(error));
			}

			Err(error) => break Ended::Abandoned(format!("its outcome wasn't taken: {error}")),
		}
	};

	lease_task.abort();
	state.clear_job(job)?;

	match &ended {
		Ended::Reported(JobOutcome::BuildServer(BuildOutcome::Succeeded(_))) => {
			note(&format!("job {job}: built"));
		}
		Ended::Reported(JobOutcome::BuildServer(BuildOutcome::Failed { reason, .. })) => {
			note(&format!("job {job}: failed: {reason}"));
		}
		Ended::Reported(JobOutcome::BuildServer(BuildOutcome::Stopped)) => {
			note(&format!("job {job}: stopped"));
		}
		Ended::Reported(outcome) => note(&format!("job {job}: {}", summary(outcome))),
		Ended::Abandoned(reason) => note(&format!("job {job}: {reason}")),
	}

	Ok(ended)
}

/// Runs one claimed cluster job concurrently with its own per-job disk marker,
/// lease renewal task, log shipper, and `finish` retry loop.
async fn run_cluster_job(
	control: Control,
	state: Arc<State>,
	cluster: crate::cluster::ClusterRole,
	assignment: Assignment,
	renew_every: Option<Duration>,
) -> Result<Ended, RunError> {
	let job = assignment.job;
	let attempt = assignment.attempt;
	state.start_job(&Marker {
		job,
		attempt,
		kind: kind_of(&assignment.input),
	})?;
	let lease = Duration::from_secs(u64::from(assignment.lease_seconds.max(3)));
	let every = renew_every.unwrap_or(lease / 3);
	let fate = Arc::new(AtomicU8::new(RUNNING));
	let (stopper, _stop) = Stop::new();
	let lease_task = tokio::spawn(keep_lease(
		control.clone(),
		job,
		every,
		lease,
		Arc::clone(&fate),
		stopper,
	));
	let (log, mut shipping) = logs::ship(control.clone(), job, attempt);
	let outcome = cluster.run(&assignment, &log).await;

	if fate.load(Ordering::SeqCst) == LOST {
		note(&format!(
			"job {job}: lease lapsed before completion; still reporting cluster outcome"
		));
	}

	drop(log);
	finish_and_clear_job(
		&control,
		&state,
		job,
		attempt,
		outcome,
		&mut shipping,
		&lease_task,
		&fate,
		true,
	)
	.await
}

/// Periodically scrapes observed runtime status and recent logs for tracked
/// environments, retrying initial rehydration until it succeeds and signaling
/// `revoked_tx` if the control plane revokes the worker's key.
async fn status_reporter_loop(
	cluster: crate::cluster::ClusterRole,
	control: Control,
	interval: Duration,
	mut pending_rehydrate: bool,
	mut status_rx: watch::Receiver<u64>,
	mut stop: watch::Receiver<bool>,
	revoked_tx: watch::Sender<bool>,
) {
	loop {
		tokio::select! {
			() = tokio::time::sleep(interval) => {}
			changed = status_rx.changed() => {
				if changed.is_err() {
					break;
				}
			}
			() = asked(&mut stop) => break,
		}

		if *stop.borrow() {
			break;
		}

		if pending_rehydrate {
			match cluster.rehydrate(&control).await {
				Ok(_) => pending_rehydrate = false,

				Err(error) if error.is_unauthorized() => {
					let _ = revoked_tx.send(true);
					break;
				}

				Err(_) => {}
			}
		}

		let outcomes = cluster.report_all(&control).await;

		if outcomes
			.iter()
			.any(|(_, res)| res.as_ref().is_err_and(CallError::is_unauthorized))
		{
			let _ = revoked_tx.send(true);
			break;
		}
	}
}
