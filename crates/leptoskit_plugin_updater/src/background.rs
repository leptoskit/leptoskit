//! Ergonomic Electron-class background [`AutoUpdater`] with LeptosKit Cloud
//! and custom server support, forced background updates, automatic old-version
//! cleanup, and non-blocking `AsyncPlugin` integration.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;

use serde::Deserialize;
use serde::Serialize;

use crate::Backend;
use crate::Error;
use crate::Status;
use crate::feed::ReleaseManifest;
use crate::feed::TargetPlatformId;
use crate::feed::UpdateChannel;
use crate::feed::UpdateMode;
use crate::feed::UpdatePolicy;
use crate::feed::is_newer_version;
use crate::http::DownloadedArtifact;
use crate::http::HttpFeedClient;
use crate::http::UpdateSource;
use crate::http::deterministic_bucket;
use crate::install::DefaultPlatformInstaller;
use crate::install::InstallRequest;
use crate::install::PlatformInstaller;
use crate::install::current_install_target;
use crate::signing::Ed25519Verifier;
use crate::signing::SigningPolicy;
use crate::staging::CleanupReport;
use crate::staging::RetentionPolicy;
use crate::staging::VersionStore;

/// Events emitted by [`AutoUpdater`] to drive UI banners ("This app is ready
/// to update!"), download progress bars, and forced restart notifications.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateEvent {
	/// Checked the update server and confirmed the app is current.
	UpToDate,
	/// A verified update is available.
	Available {
		/// Semantic version of the available release.
		version: String,
		/// Optional release notes.
		notes: Option<String>,
		/// True when the release is mandatory (or below `minimum_version`).
		mandatory: bool,
	},
	/// Streaming download progress.
	DownloadProgress {
		/// Bytes downloaded so far.
		received: u64,
		/// Total expected bytes, when known.
		total: Option<u64>,
	},
	/// Update downloaded (or delta-patched), verified, and ready to install.
	Ready {
		/// Semantic version ready to swap in.
		version: String,
		/// True when the release is mandatory.
		mandatory: bool,
		/// True when reconstructed via compact `LKD2` binary delta.
		used_delta: bool,
		/// Network bytes actually transferred.
		bytes_transferred: u64,
	},
	/// Atomic replacement and restart is starting now (e.g. mandatory or
	/// `ForceBackground` update).
	Applying {
		/// Semantic version being activated.
		version: String,
	},
	/// Old versions / temp staging files were cleaned up.
	CleanedUp(CleanupReport),
	/// An update check, download, or install failed.
	Failed {
		/// Bounded error summary.
		message: String,
	},
}

type EventCallback = Arc<dyn Fn(UpdateEvent) + Send + Sync>;
type BeforeRestartCallback = Arc<dyn Fn(&str) + Send + Sync>;

/// Builder for [`AutoUpdater`].
pub struct AutoUpdaterBuilder {
	current_version: String,
	store_dir: PathBuf,
	source: Option<UpdateSource>,
	target: Option<TargetPlatformId>,
	install_target: Option<PathBuf>,
	policy: UpdatePolicy,
	retention: RetentionPolicy,
	public_keys: Vec<String>,
	machine_bucket: Option<u8>,
	installer: Option<Arc<dyn PlatformInstaller>>,
	on_event: Option<EventCallback>,
	on_before_restart: Option<BeforeRestartCallback>,
	relaunch_on_install: bool,
	relaunch_args: Vec<String>,
}

impl std::fmt::Debug for AutoUpdaterBuilder {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("AutoUpdaterBuilder")
			.field("current_version", &self.current_version)
			.field("store_dir", &self.store_dir)
			.field("source", &self.source)
			.field("policy", &self.policy)
			.finish_non_exhaustive()
	}
}

impl AutoUpdaterBuilder {
	/// Points the updater at the built-in **LeptosKit Cloud** update feed.
	#[must_use]
	pub fn cloud(
		mut self,
		origin: impl Into<String>,
		org: impl Into<String>,
		project: impl Into<String>,
		env: impl Into<String>,
	) -> Self {
		self.source = Some(UpdateSource::Cloud {
			origin: origin.into(),
			org: org.into(),
			project: project.into(),
			env: env.into(),
		});
		self
	}

	/// Points the updater at a **custom / self-hosted** update server or CDN.
	#[must_use]
	pub fn server(mut self, url: impl Into<String>) -> Self {
		self.source = Some(UpdateSource::Custom { url: url.into() });
		self
	}

	/// Configures an explicit [`UpdateSource`].
	#[must_use]
	pub fn source(mut self, source: UpdateSource) -> Self {
		self.source = Some(source);
		self
	}

	/// Selects the subscribed release channel (defaults to `Stable`).
	#[must_use]
	pub fn channel(mut self, channel: UpdateChannel) -> Self {
		self.policy.channel = channel;
		self
	}

	/// Selects update mode (`Prompt`, `ForceBackground`, or `InstallOnQuit`).
	#[must_use]
	pub fn mode(mut self, mode: UpdateMode) -> Self {
		self.policy.mode = mode;
		if matches!(
			mode,
			UpdateMode::ForceBackground | UpdateMode::InstallOnQuit
		) {
			self.policy.auto_download = true;
		}
		self
	}

	/// Configures the full [`UpdatePolicy`].
	#[must_use]
	pub fn policy(mut self, policy: UpdatePolicy) -> Self {
		self.policy = policy;
		self
	}

	/// Configures per-OS [`SigningPolicy`] (default: macOS & Windows required,
	/// Linux optional).
	#[must_use]
	pub fn signing(mut self, signing: SigningPolicy) -> Self {
		self.policy.signing = signing;
		self
	}

	/// Configures trusted hex-encoded Ed25519 verifying public keys.
	#[must_use]
	pub fn public_keys<I, S>(mut self, keys: I) -> Self
	where
		I: IntoIterator<Item = S>,
		S: Into<String>,
	{
		self.public_keys = keys.into_iter().map(Into::into).collect();
		self
	}

	/// Configures automatic old-version cleanup and cache retention.
	#[must_use]
	pub fn retention(mut self, retention: RetentionPolicy) -> Self {
		self.retention = retention;
		self
	}

	/// Overrides the target platform (defaults to [`TargetPlatformId::current`]).
	#[must_use]
	pub fn target(mut self, target: TargetPlatformId) -> Self {
		self.target = Some(target);
		self
	}

	/// Overrides the live binary/bundle path replaced during install (defaults
	/// to the running executable or `.app` bundle).
	#[must_use]
	pub fn install_target(mut self, path: impl Into<PathBuf>) -> Self {
		self.install_target = Some(path.into());
		self
	}

	/// Overrides the deterministic staged-rollout bucket (`0..100`).
	#[must_use]
	pub fn machine_bucket(mut self, bucket: u8) -> Self {
		self.machine_bucket = Some(bucket % 100);
		self
	}

	/// Allows cleartext `http://` update URLs (development & local tests only).
	#[must_use]
	pub fn allow_http(mut self, allow: bool) -> Self {
		self.policy.allow_http = allow;
		self
	}

	/// Configures a custom [`PlatformInstaller`].
	#[must_use]
	pub fn installer(mut self, installer: impl PlatformInstaller + 'static) -> Self {
		self.installer = Some(Arc::new(installer));
		self
	}

	/// Controls whether [`AutoUpdater::install_and_restart`] spawns the updated
	/// process (default `true`; set `false` for dry-run / headless tests).
	#[must_use]
	pub fn relaunch_on_install(mut self, relaunch: bool) -> Self {
		self.relaunch_on_install = relaunch;
		self
	}

	/// Command-line arguments forwarded to the newly relaunched process after
	/// an atomic swap.
	#[must_use]
	pub fn relaunch_args<I, S>(mut self, args: I) -> Self
	where
		I: IntoIterator<Item = S>,
		S: Into<String>,
	{
		self.relaunch_args = args.into_iter().map(Into::into).collect();
		self
	}

	/// Registers a listener for [`UpdateEvent`] notifications.
	#[must_use]
	pub fn on_event(mut self, callback: impl Fn(UpdateEvent) + Send + Sync + 'static) -> Self {
		self.on_event = Some(Arc::new(callback));
		self
	}

	/// Registers a callback invoked right after an update is swapped and
	/// relaunched (so the desktop host can exit cleanly at runtime).
	#[must_use]
	pub fn on_before_restart(mut self, callback: impl Fn(&str) + Send + Sync + 'static) -> Self {
		self.on_before_restart = Some(Arc::new(callback));
		self
	}

	/// Builds the [`AutoUpdater`].
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] or [`Error::Native`] when the source,
	/// keys, target platform, or local store directory is invalid.
	pub fn build(self) -> Result<AutoUpdater, Error> {
		let source = self.source.ok_or(Error::InvalidArgument)?;
		let target = self
			.target
			.or_else(TargetPlatformId::current)
			.ok_or(Error::Unavailable)?;
		let verifier = Ed25519Verifier::from_hex_keys(&self.public_keys)?;

		let install_target = match self.install_target {
			Some(path) => path,
			None => current_install_target()?,
		};

		let store =
			VersionStore::open(&self.store_dir)?.with_installed_binary(install_target.clone());
		let bucket = self
			.machine_bucket
			.unwrap_or_else(|| deterministic_bucket(&self.store_dir.to_string_lossy()));
		let client = HttpFeedClient::new(source, self.policy.allow_http);

		let installer = self
			.installer
			.unwrap_or_else(|| Arc::new(DefaultPlatformInstaller::default()));

		Ok(AutoUpdater {
			inner: Arc::new(AutoUpdaterInner {
				current_version: self.current_version,
				target,
				install_target,
				machine_bucket: bucket,
				policy: self.policy,
				retention: self.retention,
				verifier,
				client,
				installer,
				on_event: self.on_event,
				on_before_restart: self.on_before_restart,
				relaunch_on_install: self.relaunch_on_install,
				relaunch_args: self.relaunch_args,
				state: Mutex::new(UpdaterState {
					store,
					status: Status::UpToDate,
					pending_manifest: None,
					staged: None,
					downloading: false,
				}),
				stop: AtomicBool::new(false),
			}),
			worker: Mutex::new(None),
		})
	}
}

struct UpdaterState {
	store: VersionStore,
	status: Status,
	pending_manifest: Option<ReleaseManifest>,
	staged: Option<(ReleaseManifest, DownloadedArtifact)>,
	downloading: bool,
}

struct AutoUpdaterInner {
	current_version: String,
	target: TargetPlatformId,
	install_target: PathBuf,
	machine_bucket: u8,
	policy: UpdatePolicy,
	retention: RetentionPolicy,
	verifier: Ed25519Verifier,
	client: HttpFeedClient,
	installer: Arc<dyn PlatformInstaller>,
	on_event: Option<EventCallback>,
	on_before_restart: Option<BeforeRestartCallback>,
	relaunch_on_install: bool,
	relaunch_args: Vec<String>,
	state: Mutex<UpdaterState>,
	stop: AtomicBool,
}

impl AutoUpdaterInner {
	fn emit(&self, event: UpdateEvent) {
		if let Some(cb) = &self.on_event {
			cb(event);
		}
	}

	fn set_status(&self, status: Status) {
		if let Ok(mut guard) = self.state.lock() {
			guard.status = status;
		}
	}

	fn confirm_and_cleanup(&self) -> Result<CleanupReport, Error> {
		let report = {
			let mut guard = self
				.state
				.lock()
				.map_err(|_| Error::Native("updater state lock poisoned".into()))?;
			guard
				.store
				.confirm_running_version(&self.current_version, &self.retention)?
		};

		if report.freed_bytes > 0
			|| report.removed_backups > 0
			|| report.removed_staging > 0
			|| report.removed_temp_files > 0
		{
			self.emit(UpdateEvent::CleanedUp(report.clone()));
		}
		Ok(report)
	}

	fn cleanup(&self) -> Result<CleanupReport, Error> {
		let report = {
			let mut guard = self
				.state
				.lock()
				.map_err(|_| Error::Native("updater state lock poisoned".into()))?;
			guard.store.cleanup(&self.retention)?
		};
		self.emit(UpdateEvent::CleanedUp(report.clone()));
		Ok(report)
	}

	fn status(&self) -> Status {
		let Ok(guard) = self.state.lock() else {
			return Status::Failed {
				message: "updater state lock poisoned".into(),
			};
		};

		if guard.downloading {
			let (received, total) = self.client.progress().snapshot();

			return Status::Downloading { received, total };
		}

		guard.status.clone()
	}

	fn check(&self) -> Result<Status, Error> {
		let signing_policy = self.policy.signing_policy_for(self.target);
		let signed = self.client.fetch_signed_manifest(
			&self.policy.channel,
			self.target,
			Some(&self.current_version),
			&self.verifier,
			signing_policy,
		)?;

		let Some(signed) = signed else {
			self.set_status(Status::UpToDate);
			self.emit(UpdateEvent::UpToDate);

			return Ok(Status::UpToDate);
		};
		let manifest = signed.manifest;

		if manifest.channel != self.policy.channel
			|| !manifest.is_eligible_for_rollout(self.machine_bucket)
		{
			self.set_status(Status::UpToDate);
			self.emit(UpdateEvent::UpToDate);

			return Ok(Status::UpToDate);
		}

		let parsed = crate::feed::SemVer::parse(&manifest.version)?;

		if parsed.is_prerelease() && !self.policy.allow_prerelease {
			self.set_status(Status::UpToDate);
			self.emit(UpdateEvent::UpToDate);

			return Ok(Status::UpToDate);
		}

		if !is_newer_version(&self.current_version, &manifest.version)? {
			self.set_status(Status::UpToDate);
			self.emit(UpdateEvent::UpToDate);

			return Ok(Status::UpToDate);
		}

		if manifest.artifact_for(self.target).is_none() {
			self.set_status(Status::UpToDate);
			self.emit(UpdateEvent::UpToDate);

			return Ok(Status::UpToDate);
		}

		let rejected = self
			.state
			.lock()
			.map_err(|_| Error::Native("updater state lock poisoned".into()))?
			.store
			.is_rejected(&manifest.version);

		if rejected {
			self.set_status(Status::UpToDate);
			self.emit(UpdateEvent::UpToDate);

			return Ok(Status::UpToDate);
		}

		let mandatory = manifest.is_mandatory_for(&self.current_version)?;
		let status = Status::Available {
			version: manifest.version.clone(),
			notes: manifest.notes.clone(),
			mandatory,
		};

		{
			let mut guard = self
				.state
				.lock()
				.map_err(|_| Error::Native("updater state lock poisoned".into()))?;
			guard.pending_manifest = Some(manifest.clone());
			guard.status = status.clone();
		}

		self.emit(UpdateEvent::Available {
			version: manifest.version,
			notes: manifest.notes,
			mandatory,
		});
		Ok(status)
	}

	fn download(&self) -> Result<Status, Error> {
		let (manifest, downloads_dir) = {
			let mut guard = self
				.state
				.lock()
				.map_err(|_| Error::Native("updater state lock poisoned".into()))?;
			let Some(manifest) = guard.pending_manifest.clone() else {
				return Ok(guard.status.clone());
			};
			guard.downloading = true;
			(manifest, guard.store.downloads_dir())
		};

		let Some(artifact) = manifest.artifact_for(self.target).cloned() else {
			self.finish_downloading(None);

			return Err(Error::Unavailable);
		};

		let signing_policy = self.policy.signing_policy_for(self.target);
		let base_file = self
			.install_target
			.is_file()
			.then_some(self.install_target.as_path());
		let download_result = self.client.download_verified_to_disk(
			&artifact,
			&downloads_dir,
			base_file,
			&self.verifier,
			signing_policy,
		);

		match download_result {
			Ok(downloaded) => {
				let mandatory = manifest.is_mandatory_for(&self.current_version)?;
				let status = Status::Ready {
					version: manifest.version.clone(),
					mandatory,
				};
				let (received, total) = self.client.progress().snapshot();
				self.emit(UpdateEvent::DownloadProgress { received, total });

				{
					let mut guard = self
						.state
						.lock()
						.map_err(|_| Error::Native("updater state lock poisoned".into()))?;
					guard.downloading = false;
					guard.staged = Some((manifest.clone(), downloaded.clone()));
					guard.status = status.clone();
				}

				self.emit(UpdateEvent::Ready {
					version: manifest.version,
					mandatory,
					used_delta: downloaded.used_delta,
					bytes_transferred: downloaded.bytes_transferred,
				});
				Ok(status)
			}
			Err(error) => {
				let message = error.to_string();
				let failed = Status::Failed {
					message: message.clone(),
				};
				self.finish_downloading(Some(failed.clone()));
				self.emit(UpdateEvent::Failed { message });
				Ok(failed)
			}
		}
	}

	fn finish_downloading(&self, next_status: Option<Status>) {
		if let Ok(mut guard) = self.state.lock() {
			guard.downloading = false;

			if let Some(status) = next_status {
				guard.status = status;
			}
		}
	}

	fn install_and_restart(&self, relaunch_override: Option<bool>) -> Result<(), Error> {
		let (manifest, downloaded) = {
			let mut guard = self
				.state
				.lock()
				.map_err(|_| Error::Native("updater state lock poisoned".into()))?;
			let Some((manifest, downloaded)) = guard.staged.clone() else {
				return Err(Error::Native("no downloaded update is ready".into()));
			};
			guard.status = Status::Applying {
				version: manifest.version.clone(),
			};
			(manifest, downloaded)
		};

		let Some(artifact) = manifest.artifact_for(self.target) else {
			return Err(Error::Unavailable);
		};

		self.emit(UpdateEvent::Applying {
			version: manifest.version.clone(),
		});

		let request = InstallRequest {
			target: self.target,
			current_version: self.current_version.clone(),
			target_version: manifest.version.clone(),
			format: artifact.format,
			artifact_path: downloaded.path,
			install_target: self.install_target.clone(),
			signing_policy: self.policy.signing_policy_for(self.target),
			relaunch: relaunch_override.unwrap_or(self.relaunch_on_install),
			relaunch_args: self.relaunch_args.clone(),
		};

		let outcome = {
			let mut guard = self
				.state
				.lock()
				.map_err(|_| Error::Native("updater state lock poisoned".into()))?;
			let result = self.installer.install(&request, &mut guard.store);
			if result.is_ok() {
				guard.staged = None;

				if self.retention.auto_cleanup {
					let _ = guard.store.cleanup(&self.retention);
				}
			}

			result
		}?;

		if outcome.relaunched
			&& let Some(cb) = &self.on_before_restart
		{
			cb(&manifest.version);
		}
		Ok(())
	}

	/// Runs one full background policy cycle:
	/// - Always checks for updates.
	/// - In `ForceBackground` mode (or when `mandatory == true`): downloads in
	///   the background, verifies signatures, swaps atomically, and restarts!
	/// - In `InstallOnQuit` or `auto_download`: downloads silently to `Ready`.
	/// - In `Prompt` mode (non-mandatory): emits `Available` and waits for user.
	fn run_policy_cycle(&self) -> Result<Status, Error> {
		let status = self.check()?;
		let Status::Available { mandatory, .. } = status else {
			return Ok(status);
		};

		let force_now = mandatory || self.policy.mode == UpdateMode::ForceBackground;
		let should_download =
			force_now || self.policy.auto_download || self.policy.mode == UpdateMode::InstallOnQuit;

		if !should_download {
			return Ok(status);
		}

		let downloaded = self.download()?;

		if force_now && matches!(downloaded, Status::Ready { .. }) {
			self.install_and_restart(None)?;
		}

		Ok(self.status())
	}
}

enum WorkerCommand {
	CheckPolicy,
	Shutdown,
}

/// High-level native desktop auto-updater (Electron `autoUpdater` equivalent)
/// with built-in LeptosKit Cloud & custom server support, background forced
/// updates, streaming `LKD2` binary delta patching, and automatic old-version
/// cleanup.
pub struct AutoUpdater {
	inner: Arc<AutoUpdaterInner>,
	worker: Mutex<Option<(mpsc::Sender<WorkerCommand>, std::thread::JoinHandle<()>)>>,
}

impl std::fmt::Debug for AutoUpdater {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("AutoUpdater")
			.field("current_version", &self.inner.current_version)
			.field("target", &self.inner.target)
			.field("status", &self.status())
			.finish_non_exhaustive()
	}
}

impl AutoUpdater {
	/// Starts constructing an [`AutoUpdater`] for the running application.
	#[must_use]
	pub fn builder(
		current_version: impl Into<String>,
		store_dir: impl Into<PathBuf>,
	) -> AutoUpdaterBuilder {
		AutoUpdaterBuilder {
			current_version: current_version.into(),
			store_dir: store_dir.into(),
			source: None,
			target: None,
			install_target: None,
			policy: UpdatePolicy::default(),
			retention: RetentionPolicy::default(),
			public_keys: Vec::new(),
			machine_bucket: None,
			installer: None,
			on_event: None,
			on_before_restart: None,
			relaunch_on_install: true,
			relaunch_args: Vec::new(),
		}
	}

	/// Confirms the running version after startup and runs automatic cleanup
	/// of old versions / Windows `.old` files / stale `.part` downloads.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] on persistence failure.
	pub fn confirm_and_cleanup(&self) -> Result<CleanupReport, Error> {
		self.inner.confirm_and_cleanup()
	}

	/// Starts the non-blocking background auto-update thread.
	///
	/// Immediately confirms the booted version, cleans up old versions, runs an
	/// initial update check, and repeats on `policy.auto_check_interval_secs`.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] if the worker thread cannot be spawned.
	pub fn start_background(&self) -> Result<(), Error> {
		let mut guard = self
			.worker
			.lock()
			.map_err(|_| Error::Native("updater worker lock poisoned".into()))?;

		if guard.is_some() {
			return Ok(());
		}

		let (tx, rx) = mpsc::channel();
		let inner = Arc::clone(&self.inner);
		let interval = inner
			.policy
			.auto_check_interval_secs
			.map(Duration::from_secs);

		let handle = std::thread::Builder::new()
			.name("leptoskit-auto-updater".into())
			.spawn(move || {
				// Confirm healthy startup and reclaim old versions first.
				let _ = inner.confirm_and_cleanup();
				if !inner.stop.load(Ordering::Acquire) {
					let _ = inner.run_policy_cycle();
				}

				loop {
					if inner.stop.load(Ordering::Acquire) {
						break;
					}
					let cmd = match interval {
						Some(duration) => match rx.recv_timeout(duration) {
							Ok(cmd) => cmd,
							Err(mpsc::RecvTimeoutError::Timeout) => WorkerCommand::CheckPolicy,
							Err(mpsc::RecvTimeoutError::Disconnected) => break,
						},
						None => match rx.recv() {
							Ok(cmd) => cmd,
							Err(_) => break,
						},
					};
					match cmd {
						WorkerCommand::CheckPolicy => {
							if let Err(error) = inner.run_policy_cycle() {
								inner.emit(UpdateEvent::Failed {
									message: error.to_string(),
								});
							}
						}
						WorkerCommand::Shutdown => break,
					}
				}
			})
			.map_err(|error| Error::Native(format!("spawn updater thread: {error}")))?;

		*guard = Some((tx, handle));
		Ok(())
	}

	/// Triggers an immediate asynchronous background check on the worker thread.
	pub fn trigger_background_check(&self) {
		if let Ok(guard) = self.worker.lock()
			&& let Some((tx, _)) = guard.as_ref()
		{
			let _ = tx.send(WorkerCommand::CheckPolicy);
		}
	}

	/// Runs one synchronous policy cycle (`check`, and auto-download / forced
	/// apply if policy or manifest demands it).
	///
	/// # Errors
	///
	/// Returns [`Error`] on transport, verification, or install failure.
	pub fn check_and_apply_policy(&self) -> Result<Status, Error> {
		self.inner.run_policy_cycle()
	}

	/// Installs a downloaded update without relaunching (intended for
	/// `UpdateMode::InstallOnQuit` during application shutdown).
	///
	/// # Errors
	///
	/// Returns [`Error`] if installation fails.
	pub fn install_on_quit(&self) -> Result<(), Error> {
		let has_staged = self
			.inner
			.state
			.lock()
			.is_ok_and(|guard| guard.staged.is_some());

		if has_staged {
			self.inner.install_and_restart(Some(false))?;
		}

		Ok(())
	}

	/// Live status snapshot (including live streaming download byte counts).
	#[must_use]
	pub fn status(&self) -> Status {
		self.inner.status()
	}

	/// Stops the background worker thread cleanly.
	pub fn stop(&self) {
		self.inner.stop.store(true, Ordering::Release);

		if let Ok(mut guard) = self.worker.lock()
			&& let Some((tx, handle)) = guard.take()
		{
			let _ = tx.send(WorkerCommand::Shutdown);
			let _ = handle.join();
		}
	}
}

impl Drop for AutoUpdater {
	fn drop(&mut self) {
		self.stop();
	}
}

impl Backend for AutoUpdater {
	fn current_version(&self) -> &str {
		&self.inner.current_version
	}

	fn check(&mut self) -> Result<Status, Error> {
		self.inner.check()
	}

	fn download(&mut self) -> Result<Status, Error> {
		self.inner.download()
	}

	fn install_and_restart(&mut self) -> Result<(), Error> {
		self.inner.install_and_restart(None)
	}

	fn cleanup(&mut self) -> Result<CleanupReport, Error> {
		self.inner.cleanup()
	}
}

/// JSON options accepted by [`from_config`] when registering the updater via
/// `native.plugins = ["updater"]` and `[native.plugin-options.updater]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdaterPluginOptions {
	/// Currently installed version (defaults to `CARGO_PKG_VERSION` / `"0.1.0"`).
	pub current_version: String,
	/// Provider: `"cloud"` or `"custom"`.
	pub provider: String,
	/// Custom update server URL (when `provider == "custom"`), or LeptosKit
	/// Cloud origin (when `provider == "cloud"`).
	pub server: String,
	/// LeptosKit Cloud organization slug (when `provider == "cloud"`).
	pub org: Option<String>,
	/// LeptosKit Cloud project slug (when `provider == "cloud"`).
	pub project: Option<String>,
	/// LeptosKit Cloud environment slug (defaults to `"production"`).
	pub env: Option<String>,
	/// Subscribed release channel (defaults to `"stable"`).
	pub channel: UpdateChannel,
	/// Update behavior (`"prompt"`, `"force_background"`, `"install_on_quit"`).
	pub mode: UpdateMode,
	/// Optional override for downloading available updates in the background
	/// even when `mode == "prompt"`.
	pub auto_download: Option<bool>,
	/// Optional override for swapping a downloaded update on quit.
	pub install_on_quit: Option<bool>,
	/// Background check interval in seconds.
	pub auto_check_interval_secs: Option<u64>,
	/// Allow pre-release versions.
	pub allow_prerelease: bool,
	/// Trusted Ed25519 verifying public keys (64-char hex).
	pub public_keys: Vec<String>,
	/// Per-OS signing policy (macOS & Windows required by default, Linux optional).
	pub signing: SigningPolicy,
	/// Retention & automatic old-version cleanup policy.
	pub retention: RetentionPolicy,
	/// Optional override for local updater staging/backup directory.
	pub staging_dir: Option<PathBuf>,
	/// Development-only cleartext HTTP allowance.
	pub allow_http: bool,
}

impl Default for UpdaterPluginOptions {
	fn default() -> Self {
		Self {
			current_version: "0.1.0".into(),
			provider: "custom".into(),
			server: String::new(),
			org: None,
			project: None,
			env: None,
			channel: UpdateChannel::Stable,
			mode: UpdateMode::Prompt,
			auto_download: None,
			install_on_quit: None,
			auto_check_interval_secs: Some(3600),
			allow_prerelease: false,
			public_keys: Vec::new(),
			signing: SigningPolicy::default(),
			retention: RetentionPolicy::default(),
			staging_dir: None,
			allow_http: false,
		}
	}
}

/// Non-blocking `AsyncPlugin` wrapper registered automatically by desktop hosts
/// when `native.plugins = ["updater"]`.
#[cfg(feature = "async-host")]
pub struct AsyncUpdaterPlugin {
	updater: Arc<AutoUpdater>,
}

#[cfg(feature = "async-host")]
impl AsyncUpdaterPlugin {
	/// Wraps an [`AutoUpdater`] as an [`leptoskit_bridge::async_host::AsyncPlugin`].
	#[must_use]
	pub fn new(updater: AutoUpdater) -> Self {
		Self {
			updater: Arc::new(updater),
		}
	}
}

#[cfg(feature = "async-host")]
impl leptoskit_bridge::async_host::AsyncPlugin for AsyncUpdaterPlugin {
	fn name(&self) -> &'static str {
		"updater"
	}

	fn methods(&self) -> &'static [leptoskit_bridge::MethodId] {
		&[
			crate::CURRENT_VERSION,
			crate::CHECK,
			crate::DOWNLOAD,
			crate::INSTALL,
			crate::STATUS,
			crate::CLEANUP,
		]
	}

	fn reply_limit(
		&self,
		_method: leptoskit_bridge::MethodId,
	) -> Result<usize, leptoskit_bridge::Error> {
		Ok(crate::MAX_TEXT_BYTES * 2 + 256)
	}

	fn invoke(
		&self,
		method: leptoskit_bridge::MethodId,
		payload: leptoskit_bridge::Bytes,
		cancellation: leptoskit_bridge::async_host::CancellationToken,
	) -> leptoskit_bridge::async_host::PluginFuture<'_> {
		let updater = Arc::clone(&self.updater);
		Box::pin(async move {
			if cancellation.is_cancelled() {
				return Err(leptoskit_bridge::Error::Cancelled);
			}
			if !payload.is_empty() {
				return Err(leptoskit_bridge::Error::InvalidArgument);
			}

			let inner = Arc::clone(&updater.inner);
			let bytes = tokio::task::spawn_blocking(move || match method {
				crate::CURRENT_VERSION => {
					let version = inner.current_version.as_str();
					crate::validate_text(version)?;
					let mut out =
						leptoskit_bridge::codec::Encoder::with_capacity(version.len() + 4);
					out.bytes(version.as_bytes())?;
					Ok(out.finish())
				}
				crate::CHECK => {
					let status = inner.check()?;
					status.encode()
				}
				crate::DOWNLOAD => {
					let status = inner.download()?;
					status.encode()
				}
				crate::INSTALL => {
					inner.install_and_restart(None)?;
					Ok(leptoskit_bridge::Bytes::new())
				}
				crate::STATUS => inner.status().encode(),
				crate::CLEANUP => {
					let report = inner.cleanup()?;
					crate::encode_cleanup_report(&report)
				}
				_ => Err(leptoskit_bridge::Error::Unavailable),
			})
			.await
			.map_err(|_| leptoskit_bridge::Error::Native)??;

			Ok(leptoskit_bridge::Reply::from(bytes))
		})
	}

	fn shutdown(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + '_>> {
		let updater = Arc::clone(&self.updater);
		Box::pin(async move {
			let _ = tokio::task::spawn_blocking(move || {
				updater.stop();
			})
			.await;
		})
	}
}

/// Factory called by generated desktop registrants when `native.plugins = ["updater"]`.
///
/// # Errors
///
/// Returns [`leptoskit_bridge::Error`] if the JSON options are invalid or the
/// updater store cannot be opened.
#[cfg(feature = "async-host")]
pub fn from_config(options_json: &str) -> Result<AsyncUpdaterPlugin, leptoskit_bridge::Error> {
	let options: UpdaterPluginOptions = if options_json.trim().is_empty() {
		UpdaterPluginOptions::default()
	} else {
		serde_json::from_str(options_json).map_err(|_| leptoskit_bridge::Error::InvalidArgument)?
	};

	let source = if options.provider.eq_ignore_ascii_case("cloud") {
		let origin = if options.server.trim().is_empty() {
			"https://cloud.leptoskit.dev".to_owned()
		} else {
			options.server
		};

		UpdateSource::Cloud {
			origin,
			org: options
				.org
				.filter(|s| !s.trim().is_empty())
				.ok_or(leptoskit_bridge::Error::InvalidArgument)?,
			project: options
				.project
				.filter(|s| !s.trim().is_empty())
				.ok_or(leptoskit_bridge::Error::InvalidArgument)?,
			env: options
				.env
				.filter(|s| !s.trim().is_empty())
				.unwrap_or_else(|| "production".to_owned()),
		}
	} else {
		if options.server.trim().is_empty() {
			return Err(leptoskit_bridge::Error::InvalidArgument);
		}

		UpdateSource::Custom {
			url: options.server,
		}
	};

	let store_dir = options
		.staging_dir
		.unwrap_or_else(default_updater_store_dir);
	let mode_auto_download = matches!(
		options.mode,
		UpdateMode::ForceBackground | UpdateMode::InstallOnQuit
	);
	let auto_download = mode_auto_download || options.auto_download.unwrap_or(false);
	let install_on_quit =
		options.mode == UpdateMode::InstallOnQuit || options.install_on_quit.unwrap_or(false);
	let policy = UpdatePolicy {
		channel: options.channel,
		mode: options.mode,
		auto_check_interval_secs: options.auto_check_interval_secs,
		auto_download,
		install_on_quit,
		allow_prerelease: options.allow_prerelease,
		require_signature: true,
		signing: options.signing,
		allow_http: options.allow_http,
	};

	let updater = AutoUpdater::builder(options.current_version, store_dir)
		.source(source)
		.policy(policy)
		.public_keys(options.public_keys)
		.retention(options.retention)
		.build()
		.map_err(leptoskit_bridge::Error::from)?;

	let _ = updater.start_background();
	Ok(AsyncUpdaterPlugin::new(updater))
}

#[cfg(feature = "async-host")]
fn default_updater_store_dir() -> PathBuf {
	#[cfg(target_os = "macos")]
	{
		if let Some(home) = std::env::var_os("HOME") {
			return PathBuf::from(home).join("Library/Application Support/LeptosKitUpdater");
		}
	}
	#[cfg(target_os = "windows")]
	{
		if let Some(base) = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("APPDATA"))
		{
			return PathBuf::from(base).join("LeptosKitUpdater");
		}
	}
	#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
	{
		if let Some(base) = std::env::var_os("XDG_DATA_HOME")
			.filter(|v| !v.is_empty())
			.map(PathBuf::from)
			.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
		{
			return base.join("leptoskit-updater");
		}
	}
	std::env::temp_dir().join("leptoskit-updater")
}
