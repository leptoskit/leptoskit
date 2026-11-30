//! What a worker keeps on disk: who it is, the job it is running, and the
//! outcome it has yet to report.
//!
//! The directory is the worker's alone (`0700`), its files `0600`, and
//! every write lands whole: a temporary file, synced, renamed over the old
//! one, and the directory synced. One worker runs from a directory at a
//! time, held by a lock on `lock`.

use std::fs;
use std::io;
use std::io::Write as _;
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::path::PathBuf;

use leptoskit_cloud::workers::JobKind;
use leptoskit_cloud::workers::JobOutcome;
use leptoskit_cloud::workers::WorkerRole;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

const IDENTITY: &str = "worker.json";
const MARKER: &str = "job.json";
const RESULT: &str = "result.json";
const JOBS_DIR: &str = "jobs";
const MARKER_SUFFIX: &str = ".marker.json";
const RESULT_SUFFIX: &str = ".result.json";
const LOCK: &str = "lock";

/// The most of a state file that is read.
const MAX_FILE: u64 = 4 * 1024 * 1024;

/// Why the state directory couldn't be used.
#[derive(Debug, thiserror::Error)]
pub enum StateError {
	#[error("couldn't use the state directory {}: {source}", path.display())]
	Io {
		path: PathBuf,
		#[source]
		source: io::Error,
	},
	#[error("{} isn't what this worker wrote; move it away to start again", path.display())]
	Unreadable { path: PathBuf },
	#[error(
		"{} must be a directory of this user's, not a link and not one another user can write",
		.0.display()
	)]
	NotPrivate(PathBuf),
	#[error("another worker is running from {}", .0.display())]
	Locked(PathBuf),
	#[error("{} already holds a paired worker; use another directory, or remove it", .0.display())]
	AlreadyPaired(PathBuf),
	#[error("no worker is paired in {}; run `leptoskit-cloud-worker pair` first", .0.display())]
	NotPaired(PathBuf),
}

/// Who the worker is to its control plane.
#[derive(Clone, Serialize, Deserialize)]
pub struct Identity {
	/// The control plane's origin.
	pub origin: String,
	/// The path its operations are under.
	pub rpc: String,
	/// The worker's key.
	pub key: String,
	pub worker: Uuid,
	pub name: String,
	pub role: WorkerRole,
	/// The capabilities it declared when it paired.
	#[serde(default)]
	pub capabilities: Vec<String>,
}

impl std::fmt::Debug for Identity {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Identity")
			.field("origin", &self.origin)
			.field("key", &"[redacted]")
			.field("worker", &self.worker)
			.field("name", &self.name)
			.field("role", &self.role)
			.finish_non_exhaustive()
	}
}

/// The job the worker started, written before it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
	pub job: Uuid,
	pub attempt: u32,
	pub kind: JobKind,
}

/// How a job ended, written before the control plane is told.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
	pub job: Uuid,
	pub attempt: u32,
	pub outcome: JobOutcome,
}

/// A worker's state directory, locked for as long as this is held.
#[derive(Debug)]
pub struct State {
	directory: PathBuf,
	_lock: fs::File,
}

impl State {
	/// Opens `directory`, making it if need be, and locks it.
	///
	/// # Errors
	///
	/// [`StateError::Locked`] while another worker holds it, or an I/O
	/// failure.
	pub fn open(directory: &Path) -> Result<Self, StateError> {
		let io = |source| {
			StateError::Io {
				path: directory.to_owned(),
				source,
			}
		};
		private_directory(directory)?;
		let lock = private(&directory.join(LOCK), false).map_err(io)?;
		rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive)
			.map_err(|_| StateError::Locked(directory.to_owned()))?;
		Ok(Self {
			directory: directory.to_owned(),
			_lock: lock,
		})
	}

	/// The directory.
	#[must_use]
	pub fn directory(&self) -> &Path {
		&self.directory
	}

	fn jobs_dir(&self) -> PathBuf {
		self.directory.join(JOBS_DIR)
	}

	fn read_path<T: DeserializeOwned>(&self, path: &Path) -> Result<Option<T>, StateError> {
		let _ = self;
		let io = |source| {
			StateError::Io {
				path: path.to_owned(),
				source,
			}
		};
		let length = match fs::metadata(path) {
			Ok(metadata) => metadata.len(),
			Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
			Err(error) => return Err(io(error)),
		};

		if length > MAX_FILE {
			return Err(StateError::Unreadable {
				path: path.to_owned(),
			});
		}

		let bytes = fs::read(path).map_err(io)?;
		serde_json::from_slice(&bytes).map(Some).map_err(|_| {
			StateError::Unreadable {
				path: path.to_owned(),
			}
		})
	}

	fn write_path<T: Serialize>(&self, path: &Path, value: &T) -> Result<(), StateError> {
		let parent = path.parent().unwrap_or(&self.directory);
		if parent != self.directory {
			private_directory(parent)?;
		}
		let io = |source| {
			StateError::Io {
				path: path.to_owned(),
				source,
			}
		};
		let bytes = serde_json::to_vec_pretty(value)
			.map_err(|error| io(io::Error::new(io::ErrorKind::InvalidData, error)))?;
		let file_name = path
			.file_name()
			.and_then(|name| name.to_str())
			.unwrap_or("state");
		let temporary = parent.join(format!("{file_name}.new"));
		// What a worker that died while writing left, or anything else:
		// the new file is made afresh, never written through.
		match fs::remove_file(&temporary) {
			Ok(()) => {}
			Err(error) if error.kind() == io::ErrorKind::NotFound => {}
			Err(error) => return Err(io(error)),
		}
		let mut file = private(&temporary, true).map_err(io)?;
		file.write_all(&bytes).map_err(io)?;
		file.sync_all().map_err(io)?;
		fs::rename(&temporary, path).map_err(io)?;
		fs::File::open(parent)
			.and_then(|directory| directory.sync_all())
			.map_err(io)
	}

	fn remove_path(&self, path: &Path) -> Result<(), StateError> {
		let parent = path.parent().unwrap_or(&self.directory);
		match fs::remove_file(path) {
			Ok(()) => {}
			Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
			Err(source) => {
				return Err(StateError::Io {
					path: path.to_owned(),
					source,
				});
			}
		}

		fs::File::open(parent)
			.and_then(|directory| directory.sync_all())
			.map_err(|source| {
				StateError::Io {
					path: path.to_owned(),
					source,
				}
			})
	}

	fn read<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, StateError> {
		self.read_path(&self.directory.join(name))
	}

	fn write<T: Serialize>(&self, name: &str, value: &T) -> Result<(), StateError> {
		self.write_path(&self.directory.join(name), value)
	}

	fn remove(&self, name: &str) -> Result<(), StateError> {
		self.remove_path(&self.directory.join(name))
	}

	// Only the idle worker or exclusive recovery may remove this parent.
	// An assignment can still be syncing it after unlinking its last file.
	pub(crate) fn cleanup_empty_jobs_dir(&self) {
		let _ = fs::remove_dir(self.jobs_dir());
	}

	/// Who the worker is.
	///
	/// # Errors
	///
	/// [`StateError::NotPaired`] before `pair`.
	pub fn identity(&self) -> Result<Identity, StateError> {
		self.read(IDENTITY)?
			.ok_or_else(|| StateError::NotPaired(self.directory.clone()))
	}

	/// Keeps who the worker is. A directory holds one worker for good.
	///
	/// # Errors
	///
	/// [`StateError::AlreadyPaired`] when it already holds one.
	pub fn pair(&self, identity: &Identity) -> Result<(), StateError> {
		self.ensure_unpaired()?;
		self.write(IDENTITY, identity)
	}

	/// Checks nothing is paired here yet, before a pairing code is spent.
	///
	/// # Errors
	///
	/// [`StateError::AlreadyPaired`] when a worker is.
	pub fn ensure_unpaired(&self) -> Result<(), StateError> {
		if self.directory.join(IDENTITY).exists() {
			return Err(StateError::AlreadyPaired(self.directory.clone()));
		}

		Ok(())
	}

	/// The job that was started and not yet cleared (legacy single-file path).
	///
	/// # Errors
	///
	/// When the file can't be read.
	pub fn marker(&self) -> Result<Option<Marker>, StateError> {
		self.read(MARKER)
	}

	/// Notes that `marker`'s job is about to run (legacy single-file path).
	///
	/// # Errors
	///
	/// When it can't be written: the job must not run then.
	pub fn start(&self, marker: &Marker) -> Result<(), StateError> {
		self.write(MARKER, marker)
	}

	/// The outcome that was saved and not yet acknowledged (legacy single-file
	/// path).
	///
	/// # Errors
	///
	/// When the file can't be read.
	pub fn saved(&self) -> Result<Option<Saved>, StateError> {
		self.read(RESULT)
	}

	/// Keeps `saved` until the control plane has it (legacy single-file path).
	///
	/// # Errors
	///
	/// When it can't be written.
	pub fn save(&self, saved: &Saved) -> Result<(), StateError> {
		self.write(RESULT, saved)
	}

	/// Forgets the legacy single-job files: its outcome first, then its marker,
	/// so a crash between the two leaves a marker, never an outcome without
	/// one.
	///
	/// # Errors
	///
	/// When a file can't be removed.
	pub fn clear(&self) -> Result<(), StateError> {
		self.remove(RESULT)?;
		self.remove(MARKER)
	}

	/// Records a per-job marker under `jobs/<job>.marker.json` before starting
	/// a concurrent job.
	///
	/// # Errors
	///
	/// When the marker can't be written: the job must not run then.
	pub fn start_job(&self, marker: &Marker) -> Result<(), StateError> {
		let path = self
			.jobs_dir()
			.join(format!("{}{MARKER_SUFFIX}", marker.job));
		self.write_path(&path, marker)
	}

	/// Records a per-job saved outcome under `jobs/<job>.result.json` before
	/// reporting `finish` to the control plane.
	///
	/// # Errors
	///
	/// When the outcome can't be written.
	pub fn save_job(&self, saved: &Saved) -> Result<(), StateError> {
		let path = self
			.jobs_dir()
			.join(format!("{}{RESULT_SUFFIX}", saved.job));
		self.write_path(&path, saved)
	}

	/// Clears the saved outcome and marker for `job` (both per-job files under
	/// `jobs/` and any matching legacy single-file entry), removing outcome
	/// before marker.
	///
	/// # Errors
	///
	/// When a file can't be removed.
	pub fn clear_job(&self, job: Uuid) -> Result<(), StateError> {
		let jobs = self.jobs_dir();
		self.remove_path(&jobs.join(format!("{job}{RESULT_SUFFIX}")))?;
		self.remove_path(&jobs.join(format!("{job}{MARKER_SUFFIX}")))?;

		if self.saved()?.is_some_and(|saved| saved.job == job) {
			self.remove(RESULT)?;
		}
		if self.marker()?.is_some_and(|marker| marker.job == job) {
			self.remove(MARKER)?;
		}
		Ok(())
	}

	/// Lists every pending job marker across both `jobs/*.marker.json` and the
	/// legacy `job.json`, sorted by job ID.
	///
	/// # Errors
	///
	/// When a marker file can't be read.
	pub fn pending_markers(&self) -> Result<Vec<Marker>, StateError> {
		let mut by_job = std::collections::BTreeMap::new();
		if let Some(legacy) = self.marker()? {
			by_job.insert(legacy.job, legacy);
		}
		let jobs = self.jobs_dir();
		match fs::read_dir(&jobs) {
			Ok(entries) => {
				for entry in entries {
					let entry = entry.map_err(|source| {
						StateError::Io {
							path: jobs.clone(),
							source,
						}
					})?;
					let path = entry.path();
					if path
						.file_name()
						.and_then(|name| name.to_str())
						.is_some_and(|name| name.ends_with(MARKER_SUFFIX))
						&& let Some(marker) = self.read_path::<Marker>(&path)?
					{
						by_job.insert(marker.job, marker);
					}
				}
			}
			Err(error) if error.kind() == io::ErrorKind::NotFound => {}
			Err(source) => {
				return Err(StateError::Io { path: jobs, source });
			}
		}
		Ok(by_job.into_values().collect())
	}

	/// Lists every saved job outcome across both `jobs/*.result.json` and the
	/// legacy `result.json`, sorted by job ID.
	///
	/// # Errors
	///
	/// When an outcome file can't be read.
	pub fn saved_outcomes(&self) -> Result<Vec<Saved>, StateError> {
		let mut by_job = std::collections::BTreeMap::new();
		if let Some(legacy) = self.saved()? {
			by_job.insert(legacy.job, legacy);
		}
		let jobs = self.jobs_dir();
		match fs::read_dir(&jobs) {
			Ok(entries) => {
				for entry in entries {
					let entry = entry.map_err(|source| {
						StateError::Io {
							path: jobs.clone(),
							source,
						}
					})?;
					let path = entry.path();
					if path
						.file_name()
						.and_then(|name| name.to_str())
						.is_some_and(|name| name.ends_with(RESULT_SUFFIX))
						&& let Some(saved) = self.read_path::<Saved>(&path)?
					{
						by_job.insert(saved.job, saved);
					}
				}
			}
			Err(error) if error.kind() == io::ErrorKind::NotFound => {}
			Err(source) => {
				return Err(StateError::Io { path: jobs, source });
			}
		}
		Ok(by_job.into_values().collect())
	}

	/// Forgets every pending job marker and saved outcome (both legacy and
	/// per-job files under `jobs/`), returning the forgotten markers.
	///
	/// # Errors
	///
	/// When any marker or outcome can't be read or removed.
	pub fn clear_all(&self) -> Result<Vec<Marker>, StateError> {
		let markers = self.pending_markers()?;
		let outcomes = self.saved_outcomes()?;
		for saved in outcomes {
			self.clear_job(saved.job)?;
		}
		for marker in &markers {
			self.clear_job(marker.job)?;
		}
		self.clear()?;
		self.cleanup_empty_jobs_dir();
		Ok(markers)
	}
}

/// Opens `path` for writing, readable by its owner only, and never
/// through a link. With `fresh`, the file must not be there yet.
fn private(path: &Path, fresh: bool) -> io::Result<fs::File> {
	let mut options = fs::OpenOptions::new();
	options
		.write(true)
		.mode(0o600)
		.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed());

	if fresh {
		options.create_new(true);
	} else {
		options.create(true).truncate(false);
	}

	options.open(path)
}

/// Makes `directory` if need be and keeps it to this user: it must be a
/// directory, not a link to one, owned by this user, and no one else may
/// read or write it.
///
/// # Errors
///
/// [`StateError::NotPrivate`] for a directory that isn't this user's, or
/// an I/O failure.
pub(crate) fn private_directory(directory: &Path) -> Result<(), StateError> {
	let io = |source| {
		StateError::Io {
			path: directory.to_owned(),
			source,
		}
	};
	fs::create_dir_all(directory).map_err(io)?;
	let metadata = fs::symlink_metadata(directory).map_err(io)?;

	if !metadata.is_dir() || metadata.uid() != rustix::process::geteuid().as_raw() {
		return Err(StateError::NotPrivate(directory.to_owned()));
	}

	fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).map_err(io)
}

#[cfg(test)]
mod tests {
	use leptoskit_cloud::workers::BuildOutcome;

	use super::*;

	fn identity() -> Identity {
		Identity {
			origin: "https://cloud.example.com".to_owned(),
			rpc: "/rpc".to_owned(),
			key: "lkw_example".to_owned(),
			worker: Uuid::nil(),
			name: "builder-1".to_owned(),
			role: WorkerRole::Build,
			capabilities: Vec::new(),
		}
	}

	#[test]
	fn a_directory_holds_one_worker_and_only_its_owner_reads_it() {
		let directory = tempfile::tempdir().expect("a directory");
		let path = directory.path().join("state");
		let state = State::open(&path).expect("opens");
		assert!(matches!(state.identity(), Err(StateError::NotPaired(_))));
		state.pair(&identity()).expect("pairs");
		assert_eq!(state.identity().expect("an identity").name, "builder-1");
		assert!(matches!(
			state.pair(&identity()),
			Err(StateError::AlreadyPaired(_))
		));
		assert!(!format!("{:?}", state.identity()).contains("secret"));

		let mode = |path: &Path| fs::metadata(path).expect("metadata").permissions().mode() & 0o777;
		assert_eq!(mode(&path), 0o700);
		assert_eq!(mode(&path.join(IDENTITY)), 0o600);

		// A second worker can't run from the same directory.
		assert!(matches!(State::open(&path), Err(StateError::Locked(_))));
		drop(state);
		State::open(&path).expect("opens once the first is gone");
	}

	#[test]
	fn a_job_is_marked_saved_and_cleared() {
		let directory = tempfile::tempdir().expect("a directory");
		let state = State::open(directory.path()).expect("opens");
		assert_eq!(state.marker().expect("reads"), None);
		let marker = Marker {
			job: Uuid::from_u128(7),
			attempt: 2,
			kind: JobKind::BuildServer,
		};
		state.start(&marker).expect("marks");
		assert_eq!(state.marker().expect("reads"), Some(marker));
		assert_eq!(state.saved().expect("reads"), None);
		let saved = Saved {
			job: marker.job,
			attempt: marker.attempt,
			outcome: JobOutcome::BuildServer(BuildOutcome::Stopped),
		};
		state.save(&saved).expect("saves");
		assert_eq!(state.saved().expect("reads"), Some(saved));
		state.clear().expect("clears");
		assert_eq!(state.marker().expect("reads"), None);
		assert_eq!(state.saved().expect("reads"), None);
		state.clear().expect("clearing nothing is fine");
		// Nothing temporary is left behind.
		let left: Vec<_> = fs::read_dir(directory.path())
			.expect("lists")
			.map(|entry| entry.expect("an entry").file_name())
			.collect();
		assert_eq!(left, [LOCK]);
	}

	#[test]
	fn a_file_that_is_not_ours_is_not_guessed_at() {
		let directory = tempfile::tempdir().expect("a directory");
		let state = State::open(directory.path()).expect("opens");
		fs::write(directory.path().join(MARKER), b"{ not json").expect("written");
		assert!(matches!(state.marker(), Err(StateError::Unreadable { .. })));
	}

	#[test]
	fn a_state_directory_must_be_a_directory_of_this_users() {
		let root = tempfile::tempdir().expect("a directory");
		let real = root.path().join("real");
		fs::create_dir(&real).expect("a directory");
		let link = root.path().join("link");
		std::os::unix::fs::symlink(&real, &link).expect("a link");
		assert!(matches!(State::open(&link), Err(StateError::NotPrivate(_))));

		// A file left where a new one is written is replaced, not written
		// through.
		let path = root.path().join("state");
		let state = State::open(&path).expect("opens");
		let elsewhere = root.path().join("elsewhere");
		fs::write(&elsewhere, "untouched").expect("a file");
		std::os::unix::fs::symlink(&elsewhere, path.join(format!("{IDENTITY}.new")))
			.expect("a link");
		state.pair(&identity()).expect("pairs");
		assert_eq!(fs::read_to_string(&elsewhere).expect("reads"), "untouched");
		assert!(
			!fs::symlink_metadata(path.join(IDENTITY))
				.expect("written")
				.is_symlink()
		);
	}

	#[test]
	fn sibling_job_can_sync_its_unlink_until_idle_cleanup() {
		let directory = tempfile::tempdir().expect("a directory");
		let state = State::open(directory.path()).expect("opens");
		let first = Marker {
			job: Uuid::from_u128(1),
			attempt: 1,
			kind: JobKind::Release,
		};
		let second = Marker {
			job: Uuid::from_u128(2),
			..first
		};
		state.start_job(&first).expect("first marker");
		state.start_job(&second).expect("second marker");

		// Pause the first clear between unlinking its marker and syncing the
		// parent. The second clear makes the directory empty in that window.
		let jobs = directory.path().join(JOBS_DIR);
		fs::remove_file(jobs.join(format!("{}{MARKER_SUFFIX}", first.job)))
			.expect("unlink the first marker");
		state
			.clear_job(second.job)
			.expect("clear the second marker");
		fs::File::open(&jobs)
			.and_then(|parent| parent.sync_all())
			.expect("the first clear can still make its unlink durable");

		state.cleanup_empty_jobs_dir();
		assert!(!jobs.exists());
	}

	#[test]
	fn concurrent_per_job_markers_and_results_coexist_with_legacy_files() {
		let directory = tempfile::tempdir().expect("a directory");
		let state = State::open(directory.path()).expect("opens");
		let legacy = Marker {
			job: Uuid::from_u128(1),
			attempt: 1,
			kind: JobKind::Release,
		};
		let job_a = Marker {
			job: Uuid::from_u128(2),
			attempt: 1,
			kind: JobKind::Release,
		};
		let job_b = Marker {
			job: Uuid::from_u128(3),
			attempt: 2,
			kind: JobKind::SuspendEnvironment,
		};
		state.start(&legacy).expect("legacy marker");
		state.start_job(&job_a).expect("job a marker");
		state.start_job(&job_b).expect("job b marker");

		let markers = state.pending_markers().expect("markers");
		assert_eq!(markers, vec![legacy, job_a, job_b]);

		let saved_a = Saved {
			job: job_a.job,
			attempt: job_a.attempt,
			outcome: JobOutcome::Release(leptoskit_cloud::workers::ReleaseOutcome::Applied),
		};
		state.save_job(&saved_a).expect("saves a");
		assert_eq!(state.saved_outcomes().expect("saved"), vec![saved_a]);

		// Clearing job A leaves legacy and job B untouched.
		state.clear_job(job_a.job).expect("clears a");
		assert_eq!(state.saved_outcomes().expect("saved"), Vec::new());
		assert_eq!(
			state.pending_markers().expect("markers"),
			vec![legacy, job_b]
		);

		// Clearing all removes legacy + per-job files AND the empty `jobs/`
		// dir.
		let forgotten = state.clear_all().expect("clears all");
		assert_eq!(forgotten, vec![legacy, job_b]);
		assert_eq!(state.pending_markers().expect("empty"), Vec::new());
		assert!(!directory.path().join(JOBS_DIR).exists());
	}
}
