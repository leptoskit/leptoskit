//! Crash-safe local update storage, version history, rollback tracking, and
//! automatic old-version cleanup.
//!
//! Layout under `root`:
//! - `state.json` — atomically replaced metadata (active version, pending trial,
//!   backups, rejected versions).
//! - `downloads/` — resumable `.part` downloads and verified artifacts.
//! - `staged/<version>/` — extracted/verified candidate bundles ready to swap.
//! - `backups/<version>/` — previous installed versions retained for rollback
//!   and automatically pruned by [`RetentionPolicy`].

use std::fs;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use serde::Deserialize;
use serde::Serialize;

use crate::Error;

/// Policy governing automatic cleanup of old native versions, cached downloads,
/// and orphaned staging files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RetentionPolicy {
	/// How many previous installed versions to retain as rollback backups.
	/// Default: `1` (keeps only the immediately preceding version). Set to `0`
	/// to remove all previous backups immediately after boot confirmation.
	pub retain_previous_versions: usize,
	/// Soft upper bound on total bytes stored under `downloads/`, `staged/`,
	/// and `backups/`. Default: `512 MiB`.
	pub max_cache_bytes: u64,
	/// Maximum age in seconds for orphaned `.part` downloads and inactive
	/// staging directories before cleanup removes them. Default: 24 hours.
	pub max_staging_age_secs: u64,
	/// Whether to automatically run cleanup on startup confirmation and after
	/// staging new releases. Default: `true`.
	pub auto_cleanup: bool,
}

impl Default for RetentionPolicy {
	fn default() -> Self {
		Self {
			retain_previous_versions: 1,
			max_cache_bytes: 512 * 1024 * 1024,
			max_staging_age_secs: 24 * 60 * 60,
			auto_cleanup: true,
		}
	}
}

/// Summary of disk space reclaimed by [`VersionStore::cleanup`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupReport {
	/// Number of old backup versions removed.
	pub removed_backups: usize,
	/// Number of obsolete staging directories removed.
	pub removed_staging: usize,
	/// Number of temporary/orphaned files (including Windows `.old` binaries
	/// and expired `.part` files) removed.
	pub removed_temp_files: usize,
	/// Total disk space reclaimed in bytes.
	pub freed_bytes: u64,
}

/// Record of a previously installed native version backed up during a swap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRecord {
	/// Semantic version string of the backed-up release.
	pub version: String,
	/// Relative directory name under `backups/`.
	pub directory: String,
	/// Unix timestamp when this backup was recorded.
	pub created_unix: u64,
	/// Approximate size in bytes when captured.
	pub size_bytes: u64,
}

/// Durable trial record written before restarting into a newly swapped version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingTrial {
	/// Version being launched.
	pub target_version: String,
	/// Previous version backed up in case the new binary fails to start.
	pub previous_version: String,
	/// Relative backup directory name under `backups/`.
	pub backup_directory: Option<String>,
	/// Unix timestamp when installation occurred.
	pub started_unix: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoreState {
	#[serde(default)]
	active_version: Option<String>,
	#[serde(default)]
	pending_trial: Option<PendingTrial>,
	#[serde(default)]
	backups: Vec<BackupRecord>,
	#[serde(default)]
	rejected_versions: Vec<String>,
}

/// Crash-safe local storage for staged native updates, backups, and cleanup.
#[derive(Debug, Clone)]
pub struct VersionStore {
	root: PathBuf,
	installed_binary: Option<PathBuf>,
	state: StoreState,
}

impl VersionStore {
	/// Opens or initializes an updater store directory.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] on filesystem or state-decoding failure.
	pub fn open(root: impl AsRef<Path>) -> Result<Self, Error> {
		let root = root.as_ref().to_path_buf();

		for sub in ["downloads", "staged", "backups"] {
			fs::create_dir_all(root.join(sub))
				.map_err(|error| Error::Native(format!("create updater dir {sub}: {error}")))?;
		}

		let state_path = root.join("state.json");
		let state = if state_path.is_file() {
			let bytes = fs::read(&state_path)
				.map_err(|error| Error::Native(format!("read updater state: {error}")))?;
			serde_json::from_slice(&bytes).unwrap_or_default()
		} else {
			StoreState::default()
		};

		Ok(Self {
			root,
			installed_binary: None,
			state,
		})
	}

	/// Configures the live installed executable or `.app` path so cleanup can
	/// also remove leftover Windows `.old` side-by-side binaries.
	#[must_use]
	pub fn with_installed_binary(mut self, path: PathBuf) -> Self {
		self.installed_binary = Some(path);
		self
	}

	/// Root directory of this updater store.
	#[must_use]
	pub fn root(&self) -> &Path {
		&self.root
	}

	/// Directory holding downloads and resumable `.part` files.
	#[must_use]
	pub fn downloads_dir(&self) -> PathBuf {
		self.root.join("downloads")
	}

	/// Path for a staged release version directory.
	#[must_use]
	pub fn staging_dir_for(&self, version: &str) -> PathBuf {
		self.root.join("staged").join(sanitize_segment(version))
	}

	/// Path for a backup directory of `version`.
	#[must_use]
	pub fn backup_dir_for(&self, version: &str) -> PathBuf {
		self.root.join("backups").join(sanitize_segment(version))
	}

	/// Returns the currently recorded pending trial, if any.
	#[must_use]
	pub const fn pending_trial(&self) -> Option<&PendingTrial> {
		self.state.pending_trial.as_ref()
	}

	/// Returns recorded backups, oldest first.
	#[must_use]
	pub fn backups(&self) -> &[BackupRecord] {
		&self.state.backups
	}

	/// Returns `true` if `version` was previously rolled back / rejected.
	#[must_use]
	pub fn is_rejected(&self, version: &str) -> bool {
		self.state.rejected_versions.iter().any(|v| v == version)
	}

	/// Records a newly created backup and marks `target_version` as pending
	/// confirmation on next boot.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] if persisting state fails.
	pub fn record_swap_started(
		&mut self,
		previous_version: &str,
		target_version: &str,
		backup_dir: Option<&Path>,
	) -> Result<(), Error> {
		let now = now_unix();
		let backup_rel = backup_dir.and_then(|dir| {
			dir.file_name()
				.and_then(|name| name.to_str())
				.map(str::to_owned)
		});

		if let (Some(dir), Some(rel)) = (backup_dir, backup_rel.as_ref()) {
			let size_bytes = path_size(dir);
			self.state.backups.retain(|item| item.directory != *rel);
			self.state.backups.push(BackupRecord {
				version: previous_version.to_owned(),
				directory: rel.clone(),
				created_unix: now,
				size_bytes,
			});
		}

		self.state.pending_trial = Some(PendingTrial {
			target_version: target_version.to_owned(),
			previous_version: previous_version.to_owned(),
			backup_directory: backup_rel,
			started_unix: now,
		});
		self.persist()
	}

	/// Marks `running_version` as healthy after startup, clears any matching
	/// pending trial, and optionally runs automatic cleanup of old versions.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] on persistence or cleanup failure.
	pub fn confirm_running_version(
		&mut self,
		running_version: &str,
		policy: &RetentionPolicy,
	) -> Result<CleanupReport, Error> {
		self.state.active_version = Some(running_version.to_owned());
		self.resolve_pending_trial(running_version);
		self.persist()?;

		if policy.auto_cleanup {
			self.cleanup(policy)
		} else {
			Ok(CleanupReport::default())
		}
	}

	fn resolve_pending_trial(&mut self, running_version: &str) {
		let Some(trial) = &self.state.pending_trial else {
			return;
		};

		if trial.target_version == running_version {
			self.state.pending_trial = None;
			return;
		}

		if trial.previous_version != running_version {
			return;
		}

		// The app booted back into the previous version after a failed upgrade;
		// record the broken target so we do not loop on it.
		let bad = trial.target_version.clone();
		self.record_rejected_version(bad);
		self.state.pending_trial = None;
	}

	fn record_rejected_version(&mut self, version: String) {
		if self.state.rejected_versions.contains(&version) {
			return;
		}

		self.state.rejected_versions.push(version);

		if self.state.rejected_versions.len() > 32 {
			self.state.rejected_versions.remove(0);
		}
	}

	/// Prunes superseded backups, obsolete staging directories, expired `.part`
	/// downloads, and leftover side-by-side `.old` executables.
	///
	/// Always protects:
	/// - Any active [`PendingTrial`] backup and target staging directory.
	/// - The newest `policy.retain_previous_versions` backups (within budget).
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] if persisting updated state fails.
	pub fn cleanup(&mut self, policy: &RetentionPolicy) -> Result<CleanupReport, Error> {
		let mut report = CleanupReport::default();
		let now = SystemTime::now();
		let max_age = Duration::from_secs(policy.max_staging_age_secs);

		let protected_backup = self
			.state
			.pending_trial
			.as_ref()
			.and_then(|t| t.backup_directory.clone());
		let protected_stage = self
			.state
			.pending_trial
			.as_ref()
			.map(|t| sanitize_segment(&t.target_version));

		self.cleanup_downloads(policy, now, max_age, &mut report);
		self.cleanup_staged(protected_stage.as_deref(), now, max_age, &mut report);
		self.cleanup_backups(protected_backup.as_deref(), policy, &mut report);
		self.cleanup_side_by_side_old(&mut report);

		self.persist()?;

		Ok(report)
	}

	fn cleanup_downloads(
		&self,
		policy: &RetentionPolicy,
		now: SystemTime,
		max_age: Duration,
		report: &mut CleanupReport,
	) {
		let Ok(entries) = fs::read_dir(self.downloads_dir()) else {
			return;
		};

		for entry in entries.flatten() {
			let path = entry.path();
			let is_part = has_ascii_extension(&path, "part");
			let expired = entry_age_exceeds(&entry, now, max_age);

			let should_remove = if is_part {
				expired || policy.max_staging_age_secs == 0
			} else {
				self.state.pending_trial.is_none()
					&& (expired || policy.retain_previous_versions == 0)
			};

			if !should_remove {
				continue;
			}

			let freed = remove_path_counting(&path);

			if freed > 0 || !path.exists() {
				report.removed_temp_files += 1;
				report.freed_bytes = report.freed_bytes.saturating_add(freed);
			}
		}
	}

	fn cleanup_staged(
		&self,
		protected_stage: Option<&str>,
		now: SystemTime,
		max_age: Duration,
		report: &mut CleanupReport,
	) {
		let Ok(entries) = fs::read_dir(self.root.join("staged")) else {
			return;
		};
		let active_stage = self.state.active_version.as_deref().map(sanitize_segment);

		for entry in entries.flatten() {
			let path = entry.path();
			let name = entry.file_name().to_string_lossy().into_owned();

			if protected_stage == Some(name.as_str()) {
				continue;
			}

			let is_active = active_stage.as_deref() == Some(name.as_str());
			let expired = entry_age_exceeds(&entry, now, max_age);

			if !(is_active || expired || self.state.pending_trial.is_none()) {
				continue;
			}

			let freed = remove_path_counting(&path);

			if freed > 0 || !path.exists() {
				report.removed_staging += 1;
				report.freed_bytes = report.freed_bytes.saturating_add(freed);
			}
		}
	}

	fn cleanup_backups(
		&mut self,
		protected_backup: Option<&str>,
		policy: &RetentionPolicy,
		report: &mut CleanupReport,
	) {
		let backups_root = self.root.join("backups");
		self.remove_orphan_backups(&backups_root, protected_backup, report);

		self.state
			.backups
			.retain(|record| backups_root.join(&record.directory).exists());
		self.state
			.backups
			.sort_by_key(|backup| std::cmp::Reverse(backup.created_unix));

		let mut kept = Vec::with_capacity(self.state.backups.len());
		let mut cumulative_bytes = 0u64;

		for record in self.state.backups.drain(..) {
			let is_protected = protected_backup == Some(record.directory.as_str());
			let dir_path = backups_root.join(&record.directory);
			let actual_size = path_size(&dir_path);

			let within_count = kept.len() < policy.retain_previous_versions;
			let within_budget =
				cumulative_bytes.saturating_add(actual_size) <= policy.max_cache_bytes;

			if is_protected || (within_count && within_budget) {
				cumulative_bytes = cumulative_bytes.saturating_add(actual_size);
				kept.push(BackupRecord {
					size_bytes: actual_size,
					..record
				});
				continue;
			}

			let freed = remove_path_counting(&dir_path);
			report.removed_backups += 1;
			report.freed_bytes = report.freed_bytes.saturating_add(freed);
		}

		self.state.backups = kept;
	}

	fn remove_orphan_backups(
		&self,
		backups_root: &Path,
		protected_backup: Option<&str>,
		report: &mut CleanupReport,
	) {
		let Ok(entries) = fs::read_dir(backups_root) else {
			return;
		};
		let tracked_dirs: std::collections::HashSet<&str> = self
			.state
			.backups
			.iter()
			.map(|b| b.directory.as_str())
			.collect();

		for entry in entries.flatten() {
			let name = entry.file_name().to_string_lossy().into_owned();

			if tracked_dirs.contains(name.as_str()) || protected_backup == Some(name.as_str()) {
				continue;
			}

			let freed = remove_path_counting(&entry.path());
			report.removed_backups += 1;
			report.freed_bytes = report.freed_bytes.saturating_add(freed);
		}
	}

	fn cleanup_side_by_side_old(&self, report: &mut CleanupReport) {
		let Some(live) = self.installed_binary.as_ref() else {
			return;
		};
		let (Some(parent), Some(stem)) = (live.parent(), live.file_name().and_then(|s| s.to_str()))
		else {
			return;
		};
		let Ok(entries) = fs::read_dir(parent) else {
			return;
		};
		let prefix = format!("{stem}.");

		for entry in entries.flatten() {
			let name = entry.file_name().to_string_lossy().into_owned();

			if !name.starts_with(&prefix) || !has_ascii_extension(Path::new(&name), "old") {
				continue;
			}

			let freed = remove_path_counting(&entry.path());

			if freed > 0 || !entry.path().exists() {
				report.removed_temp_files += 1;
				report.freed_bytes = report.freed_bytes.saturating_add(freed);
			}
		}
	}

	fn persist(&self) -> Result<(), Error> {
		let bytes = serde_json::to_vec_pretty(&self.state)
			.map_err(|error| Error::Native(format!("serialize updater state: {error}")))?;
		let tmp = self
			.root
			.join(format!("state.json.tmp.{}", std::process::id()));
		{
			let mut file = fs::File::create(&tmp)
				.map_err(|error| Error::Native(format!("create temp updater state: {error}")))?;
			file.write_all(&bytes)
				.map_err(|error| Error::Native(format!("write temp updater state: {error}")))?;
			let _ = file.sync_all();
		}
		fs::rename(&tmp, self.root.join("state.json"))
			.map_err(|error| Error::Native(format!("commit updater state: {error}")))?;
		Ok(())
	}
}

pub(crate) fn sanitize_segment(raw: &str) -> String {
	let sanitized: String = raw
		.chars()
		.map(|ch| {
			if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
				ch
			} else {
				'_'
			}
		})
		.collect();

	if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
		"release".to_owned()
	} else {
		sanitized
	}
}

pub(crate) fn path_size(path: &Path) -> u64 {
	let Ok(meta) = fs::symlink_metadata(path) else {
		return 0;
	};

	if meta.file_type().is_symlink() || meta.is_file() {
		return meta.len();
	}

	if meta.is_dir() {
		let mut total = 0u64;

		if let Ok(entries) = fs::read_dir(path) {
			for entry in entries.flatten() {
				total = total.saturating_add(path_size(&entry.path()));
			}
		}

		return total;
	}

	0
}

fn remove_path_counting(path: &Path) -> u64 {
	let size = path_size(path);
	let Ok(meta) = fs::symlink_metadata(path) else {
		return 0;
	};
	let result = if meta.is_dir() && !meta.file_type().is_symlink() {
		fs::remove_dir_all(path)
	} else {
		fs::remove_file(path)
	};

	if result.is_ok() { size } else { 0 }
}

fn now_unix() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |d| d.as_secs())
}

fn has_ascii_extension(path: &Path, expected: &str) -> bool {
	path.extension()
		.and_then(|ext| ext.to_str())
		.is_some_and(|ext| ext.eq_ignore_ascii_case(expected))
}

fn entry_age_exceeds(entry: &fs::DirEntry, now: SystemTime, max_age: Duration) -> bool {
	entry
		.metadata()
		.ok()
		.and_then(|meta| meta.modified().ok())
		.and_then(|mtime| now.duration_since(mtime).ok())
		.is_some_and(|age| age >= max_age)
}
