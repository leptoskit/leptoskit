//! <!-- {=p_updaterSummary|trim|linePrefix:"//! ":true} -->
//!
//! Full native desktop auto-updater for macOS, Windows, and Linux, matching and extending Electron's `autoUpdater`, with automatic `native.plugins = ["updater"]` host registration from `[updater]` in `leptoskit.toml`:
//!
//! - Built-in **LeptosKit Cloud** update feeds (`/_leptoskit/updates/...`) and configurable **self-hosted** update servers (`updater_router` / `lk updater serve`) or CDNs.
//! - User-prompted updates (`UpdateMode::Prompt`), **forced / mandatory background updates** (`UpdateMode::ForceBackground` or `mandatory: true`) that download, atomically replace, and restart at runtime, and `InstallOnQuit`.
//! - Per-OS signing policies (**signed required on macOS and Windows** via Ed25519 + `codesign` / Authenticode; **optional/configurable on Linux**).
//! - Constant-memory (64 KiB RAM) streaming downloads with HTTP `Range` resume and **`LKD2` binary delta patching**.
//! - Crash-safe atomic replacement, rollback tracking, and **automatic cleanup of old versions** (`RetentionPolicy` & `VersionStore::cleanup`).
//!
//! <!-- {/p_updaterSummary} -->

use leptoskit_bridge::Bytes;
use leptoskit_bridge::Error as BridgeError;
use leptoskit_bridge::MethodId;
use leptoskit_bridge::Plugin;
use leptoskit_bridge::codec::Decoder;
use leptoskit_bridge::codec::Encoder;

#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub mod background;
pub mod feed;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub mod http;
#[cfg(not(target_arch = "wasm32"))]
pub mod install;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod server;
pub mod signing;
#[cfg(not(target_arch = "wasm32"))]
pub mod staging;

#[cfg(all(feature = "async-host", not(target_arch = "wasm32")))]
pub use background::AsyncUpdaterPlugin;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use background::AutoUpdater;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use background::AutoUpdaterBuilder;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use background::UpdateEvent;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use background::UpdaterPluginOptions;
#[cfg(all(feature = "async-host", not(target_arch = "wasm32")))]
pub use background::from_config;
pub use feed::ArtifactFormat;
pub use feed::DeltaArtifact;
pub use feed::FeedBackend;
pub use feed::FeedTransport;
pub use feed::IntegrityVerifier;
pub use feed::PlatformArtifact;
pub use feed::ReleaseManifest;
pub use feed::SemVer;
pub use feed::Sha256OnlyVerifier;
pub use feed::TargetPlatformId;
pub use feed::UpdateChannel;
pub use feed::UpdateMode;
pub use feed::UpdatePolicy;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use http::DownloadedArtifact;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use http::HttpFeedClient;

#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use http::ProgressTracker;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use http::UpdateSource;
#[cfg(not(target_arch = "wasm32"))]
pub use install::DefaultPlatformInstaller;
#[cfg(not(target_arch = "wasm32"))]
pub use install::InstallOutcome;
#[cfg(not(target_arch = "wasm32"))]
pub use install::InstallRequest;
#[cfg(not(target_arch = "wasm32"))]
pub use install::PlatformInstaller;
#[cfg(not(target_arch = "wasm32"))]
pub use install::UPDATED_FROM_ENV;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub use server::NativeReleaseStore;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub use server::PublishArtifactInput;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub use server::PublishReleaseOptions;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub use server::updater_router;
#[cfg(not(target_arch = "wasm32"))]
pub use signing::DefaultOsSignatureVerifier;
pub use signing::Ed25519Verifier;
#[cfg(not(target_arch = "wasm32"))]
pub use signing::NoopOsSignatureVerifier;
pub use signing::OsSignatureStatus;
#[cfg(not(target_arch = "wasm32"))]
pub use signing::OsSignatureVerifier;
pub use signing::PlatformSigningPolicy;
pub use signing::SignedReleaseManifest;
pub use signing::SigningPolicy;
pub use signing::UpdaterSigningKey;
#[cfg(not(target_arch = "wasm32"))]
pub use staging::BackupRecord;
#[cfg(not(target_arch = "wasm32"))]
pub use staging::CleanupReport;
#[cfg(not(target_arch = "wasm32"))]
pub use staging::PendingTrial;
#[cfg(not(target_arch = "wasm32"))]
pub use staging::RetentionPolicy;
#[cfg(not(target_arch = "wasm32"))]
pub use staging::VersionStore;

/// Empty request -> current installed version UTF-8.
pub const CURRENT_VERSION: MethodId = MethodId(0);
/// Empty request -> versioned [`Status`] after a check.
pub const CHECK: MethodId = MethodId(1);
/// Empty request -> versioned [`Status`] after starting/finishing a download.
pub const DOWNLOAD: MethodId = MethodId(2);
/// Empty request -> empty success after requesting install and restart.
pub const INSTALL: MethodId = MethodId(3);
/// Empty request -> last known versioned [`Status`].
pub const STATUS: MethodId = MethodId(4);
/// Empty request -> encoded cleanup summary after pruning old versions.
pub const CLEANUP: MethodId = MethodId(5);
/// Maximum UTF-8 length for version and notes fields.
pub const MAX_TEXT_BYTES: usize = 4096;

/// Wire-portable cleanup summary returned over the plugin bridge (`CLEANUP`).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CleanupSummary {
	/// Number of old backup versions removed.
	pub removed_backups: u64,
	/// Number of obsolete staging directories removed.
	pub removed_staging: u64,
	/// Number of temporary/orphaned files removed.
	pub removed_temp_files: u64,
	/// Total disk space reclaimed in bytes.
	pub freed_bytes: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl From<&CleanupReport> for CleanupSummary {
	fn from(report: &CleanupReport) -> Self {
		Self {
			removed_backups: report.removed_backups as u64,
			removed_staging: report.removed_staging as u64,
			removed_temp_files: report.removed_temp_files as u64,
			freed_bytes: report.freed_bytes,
		}
	}
}

impl CleanupSummary {
	/// Wire version 1 encoding.
	pub fn encode(&self) -> Result<Bytes, BridgeError> {
		let mut output = Encoder::with_capacity(40);
		output.u32(1);
		encode_u64(&mut output, self.removed_backups);
		encode_u64(&mut output, self.removed_staging);
		encode_u64(&mut output, self.removed_temp_files);
		encode_u64(&mut output, self.freed_bytes);
		Ok(output.finish())
	}

	/// Wire version 1 decoding.
	pub fn decode(bytes: &[u8]) -> Result<Self, BridgeError> {
		let mut input = Decoder::new(bytes);

		if input.u32()? != 1 {
			return Err(BridgeError::InvalidArgument);
		}

		let summary = Self {
			removed_backups: decode_u64(&mut input)?,
			removed_staging: decode_u64(&mut input)?,
			removed_temp_files: decode_u64(&mut input)?,
			freed_bytes: decode_u64(&mut input)?,
		};
		input.finish()?;
		Ok(summary)
	}
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn encode_cleanup_report(report: &CleanupReport) -> Result<Bytes, BridgeError> {
	CleanupSummary::from(report).encode()
}

/// Progress and availability reported by an updater backend.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Status {
	/// No newer release is available.
	UpToDate,
	/// A newer release can be downloaded.
	Available {
		/// Feed version string.
		version: String,
		/// Optional release notes (multi-line text permitted).
		notes: Option<String>,
		/// True when the release is mandatory (or below `minimum_version`).
		#[serde(default)]
		mandatory: bool,
	},
	/// A download is in progress.
	Downloading {
		/// Bytes received so far.
		received: u64,
		/// Total bytes when the feed reports a size.
		total: Option<u64>,
	},
	/// A downloaded update is ready to install.
	Ready {
		/// Version that will be installed.
		version: String,
		/// True when the release is mandatory.
		#[serde(default)]
		mandatory: bool,
	},
	/// Atomic replacement and restart is currently in progress.
	Applying {
		/// Version being installed.
		version: String,
	},
	/// The backend failed; message is for logs, not raw UI.
	Failed {
		/// Bounded error summary.
		message: String,
	},
}

impl Status {
	/// Wire version 2 status encoding (also decodable alongside v1 frames).
	pub fn encode(&self) -> Result<Bytes, BridgeError> {
		let mut output = Encoder::with_capacity(64);
		output.u32(2);

		match self {
			Self::UpToDate => output.u32(1),
			Self::Available {
				version,
				notes,
				mandatory,
			} => {
				validate_text(version)?;
				output.u32(2);
				output.bytes(version.as_bytes())?;
				match notes {
					None => output.u32(0),
					Some(text) => {
						validate_text(text)?;
						output.u32(1);
						output.bytes(text.as_bytes())?;
					}
				}

				output.u32(u32::from(*mandatory));
			}
			Self::Downloading { received, total } => {
				output.u32(3);
				encode_u64(&mut output, *received);
				match total {
					None => {
						output.u32(0);
						encode_u64(&mut output, 0);
					}
					Some(value) => {
						output.u32(1);
						encode_u64(&mut output, *value);
					}
				}
			}
			Self::Ready { version, mandatory } => {
				validate_text(version)?;
				output.u32(4);
				output.bytes(version.as_bytes())?;
				output.u32(u32::from(*mandatory));
			}
			Self::Failed { message } => {
				validate_text(message)?;
				output.u32(5);
				output.bytes(message.as_bytes())?;
			}
			Self::Applying { version } => {
				validate_text(version)?;
				output.u32(6);
				output.bytes(version.as_bytes())?;
			}
		}

		Ok(output.finish())
	}

	/// Decodes a versioned status (supports wire v1 and v2) and rejects
	/// trailing bytes.
	pub fn decode(bytes: &[u8]) -> Result<Self, BridgeError> {
		let mut input = Decoder::new(bytes);
		let wire_version = input.u32()?;

		if wire_version != 1 && wire_version != 2 {
			return Err(BridgeError::InvalidArgument);
		}

		let status = match input.u32()? {
			1 => Self::UpToDate,
			2 => {
				let version = owned_text(input.string()?)?;
				let notes = match input.u32()? {
					0 => None,
					1 => Some(owned_text(input.string()?)?),
					_ => return Err(BridgeError::InvalidArgument),
				};
				let mandatory = if wire_version >= 2 {
					match input.u32()? {
						0 => false,
						1 => true,
						_ => return Err(BridgeError::InvalidArgument),
					}
				} else {
					false
				};

				Self::Available {
					version,
					notes,
					mandatory,
				}
			}
			3 => {
				let received = decode_u64(&mut input)?;
				let total = match input.u32()? {
					0 => {
						let _ = decode_u64(&mut input)?;
						None
					}
					1 => Some(decode_u64(&mut input)?),
					_ => return Err(BridgeError::InvalidArgument),
				};

				Self::Downloading { received, total }
			}
			4 => {
				let version = owned_text(input.string()?)?;
				let mandatory = if wire_version >= 2 {
					match input.u32()? {
						0 => false,
						1 => true,
						_ => return Err(BridgeError::InvalidArgument),
					}
				} else {
					false
				};

				Self::Ready { version, mandatory }
			}
			5 => Self::Failed {
				message: owned_text(input.string()?)?,
			},

			6 if wire_version >= 2 => Self::Applying {
				version: owned_text(input.string()?)?,
			},
			_ => return Err(BridgeError::InvalidArgument),
		};

		input.finish()?;
		Ok(status)
	}
}

fn encode_u64(output: &mut Encoder, value: u64) {
	output.u32((value >> 32) as u32);
	output.u32(value as u32);
}

fn decode_u64(input: &mut Decoder<'_>) -> Result<u64, BridgeError> {
	let hi = u64::from(input.u32()?);
	let lo = u64::from(input.u32()?);
	Ok((hi << 32) | lo)
}

/// Host-supplied native update implementation.
pub trait Backend: Send {
	/// Currently installed application version.
	fn current_version(&self) -> &str;
	/// Asks the feed whether an update exists.
	fn check(&mut self) -> Result<Status, Error>;
	/// Downloads the available update, or continues an in-progress download.
	fn download(&mut self) -> Result<Status, Error>;
	/// Installs a ready update and requests process restart.
	fn install_and_restart(&mut self) -> Result<(), Error>;
	/// Removes superseded versions and temporary staging files.
	#[cfg(not(target_arch = "wasm32"))]
	fn cleanup(&mut self) -> Result<CleanupReport, Error> {
		Ok(CleanupReport::default())
	}
}

/// Errors from backends and argument validation.
#[derive(Debug, thiserror::Error)]
pub enum Error {
	/// No updater backend is configured for this target.
	#[error("native updater is unavailable")]
	Unavailable,
	/// Invalid version text or bridge payload.
	#[error("invalid updater argument")]
	InvalidArgument,
	/// Backend refused or failed an operation.
	#[error("updater operation failed: {0}")]
	Native(String),
}

impl From<Error> for BridgeError {
	fn from(error: Error) -> Self {
		match error {
			Error::Unavailable => Self::Unavailable,
			Error::InvalidArgument => Self::InvalidArgument,
			Error::Native(_) => Self::Native,
		}
	}
}

/// Placeholder backend that keeps unsupported hosts compiling.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnavailableBackend;

impl Backend for UnavailableBackend {
	#[allow(clippy::unnecessary_literal_bound)]
	fn current_version(&self) -> &str {
		"0.0.0"
	}

	fn check(&mut self) -> Result<Status, Error> {
		Err(Error::Unavailable)
	}

	fn download(&mut self) -> Result<Status, Error> {
		Err(Error::Unavailable)
	}

	fn install_and_restart(&mut self) -> Result<(), Error> {
		Err(Error::Unavailable)
	}
}

/// In-memory backend for tests and host scaffolding before a real feed exists.
#[derive(Debug, Clone)]
pub struct MemoryBackend {
	current: String,
	available: Option<(String, Option<String>)>,
	mandatory: bool,
	downloaded: bool,
	status: Status,
}

impl MemoryBackend {
	/// Creates a backend reporting `current` with an optional available update.
	pub fn new(
		current: impl Into<String>,
		available: Option<(String, Option<String>)>,
	) -> Result<Self, Error> {
		let current = current.into();
		validate_text(&current).map_err(|_| Error::InvalidArgument)?;

		if let Some((version, notes)) = &available {
			validate_text(version).map_err(|_| Error::InvalidArgument)?;

			if let Some(notes) = notes {
				validate_text(notes).map_err(|_| Error::InvalidArgument)?;
			}
		}

		Ok(Self {
			current,
			available,
			mandatory: false,
			downloaded: false,
			status: Status::UpToDate,
		})
	}

	/// Marks the simulated update as mandatory.
	#[must_use]
	pub const fn with_mandatory(mut self, mandatory: bool) -> Self {
		self.mandatory = mandatory;
		self
	}
}

impl Backend for MemoryBackend {
	fn current_version(&self) -> &str {
		&self.current
	}

	fn check(&mut self) -> Result<Status, Error> {
		self.status = match &self.available {
			None => Status::UpToDate,
			Some((version, notes)) => Status::Available {
				version: version.clone(),
				notes: notes.clone(),
				mandatory: self.mandatory,
			},
		};

		Ok(self.status.clone())
	}

	fn download(&mut self) -> Result<Status, Error> {
		let Some((version, _)) = &self.available else {
			self.status = Status::UpToDate;

			return Ok(self.status.clone());
		};
		self.downloaded = true;
		self.status = Status::Ready {
			version: version.clone(),
			mandatory: self.mandatory,
		};
		Ok(self.status.clone())
	}

	fn install_and_restart(&mut self) -> Result<(), Error> {
		if !self.downloaded {
			return Err(Error::Native("no downloaded update is ready".into()));
		}

		Ok(())
	}
}

/// Bridge-facing updater that owns a host backend.
pub struct Updater {
	backend: Box<dyn Backend>,
	status: Status,
}

impl std::fmt::Debug for Updater {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Updater")
			.field("current_version", &self.backend.current_version())
			.field("status", &self.status)
			.finish_non_exhaustive()
	}
}

impl Updater {
	/// Wraps a backend. Prefer [`AutoUpdater`] in production hosts.
	#[must_use]
	pub fn new(backend: impl Backend + 'static) -> Self {
		Self {
			backend: Box::new(backend),
			status: Status::UpToDate,
		}
	}

	/// Currently installed version from the backend.
	#[must_use]
	pub fn current_version(&self) -> &str {
		self.backend.current_version()
	}

	/// Last status produced by check/download.
	#[must_use]
	pub fn status(&self) -> &Status {
		&self.status
	}

	/// Asks the backend for update availability.
	pub fn check(&mut self) -> Result<&Status, Error> {
		self.status = self.backend.check()?;
		Ok(&self.status)
	}

	/// Downloads through the backend.
	pub fn download(&mut self) -> Result<&Status, Error> {
		self.status = self.backend.download()?;
		Ok(&self.status)
	}

	/// Installs and requests restart through the backend.
	pub fn install_and_restart(&mut self) -> Result<(), Error> {
		self.backend.install_and_restart()
	}

	/// Cleans up superseded native versions and stale staging files.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn cleanup(&mut self) -> Result<CleanupReport, Error> {
		self.backend.cleanup()
	}
}

impl Plugin for Updater {
	fn name(&self) -> &'static str {
		"updater"
	}

	fn methods(&self) -> &'static [MethodId] {
		&[CURRENT_VERSION, CHECK, DOWNLOAD, INSTALL, STATUS, CLEANUP]
	}

	fn invoke(&mut self, method: MethodId, payload: Bytes) -> Result<Bytes, BridgeError> {
		if !payload.is_empty() {
			return Err(BridgeError::InvalidArgument);
		}

		match method {
			CURRENT_VERSION => {
				let version = self.current_version();
				validate_text(version)?;
				let mut output = Encoder::with_capacity(version.len() + 4);
				output.bytes(version.as_bytes())?;
				Ok(output.finish())
			}
			CHECK => {
				self.check()?;
				self.status.encode()
			}
			DOWNLOAD => {
				self.download()?;
				self.status.encode()
			}
			INSTALL => {
				self.install_and_restart()?;
				Ok(Bytes::new())
			}
			STATUS => self.status.encode(),
			CLEANUP => {
				#[cfg(not(target_arch = "wasm32"))]
				{
					let report = self.cleanup()?;
					encode_cleanup_report(&report)
				}
				#[cfg(target_arch = "wasm32")]
				{
					CleanupSummary::default().encode()
				}
			}
			_ => Err(BridgeError::Unavailable),
		}
	}
}

/// Validates version/notes text while permitting standard whitespace (`\n`,
/// `\r`, `\t`) for multi-line release notes and rejecting NUL / control bytes.
pub(crate) fn validate_text(value: &str) -> Result<(), BridgeError> {
	if value.is_empty()
		|| value.len() > MAX_TEXT_BYTES
		|| value
			.chars()
			.any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
	{
		Err(BridgeError::InvalidArgument)
	} else {
		Ok(())
	}
}

fn owned_text(value: &str) -> Result<String, BridgeError> {
	validate_text(value)?;
	Ok(value.to_owned())
}

#[cfg(all(feature = "guest", target_arch = "wasm32"))]
pub mod guest {
	use super::*;

	/// Cached Wasm guest client for the native desktop auto-updater.
	#[derive(Debug, Clone, Copy)]
	pub struct UpdaterClient(leptoskit_bridge::guest::Client);

	impl UpdaterClient {
		/// Resolves the registered updater plugin once.
		pub fn new() -> Result<Self, BridgeError> {
			leptoskit_bridge::guest::Client::new("updater").map(Self)
		}

		/// Reads the installed application version.
		pub async fn current_version(self) -> Result<String, BridgeError> {
			let bytes = self.0.call(CURRENT_VERSION, &[])?.await?;
			let mut input = Decoder::new(&bytes);
			let version = owned_text(input.string()?)?;
			input.finish()?;
			Ok(version)
		}

		/// Checks the configured update server (LeptosKit Cloud or custom) for
		/// a newer release.
		pub async fn check(self) -> Result<Status, BridgeError> {
			Status::decode(&self.0.call(CHECK, &[])?.await?)
		}

		/// Downloads and verifies the available update in the background.
		pub async fn download(self) -> Result<Status, BridgeError> {
			Status::decode(&self.0.call(DOWNLOAD, &[])?.await?)
		}

		/// Atomically replaces the installed binary/bundle and restarts the app.
		pub async fn install_and_restart(self) -> Result<(), BridgeError> {
			let _ = self.0.call(INSTALL, &[])?.await?;
			Ok(())
		}

		/// Reads the latest updater status (including live download progress).
		pub async fn status(self) -> Result<Status, BridgeError> {
			Status::decode(&self.0.call(STATUS, &[])?.await?)
		}

		/// Prunes superseded backups and temporary staging files on disk.
		pub async fn cleanup(self) -> Result<CleanupSummary, BridgeError> {
			CleanupSummary::decode(&self.0.call(CLEANUP, &[])?.await?)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn memory_backend_check_download_install() {
		let mut updater = Updater::new(
			MemoryBackend::new(
				"1.0.0",
				Some((
					"1.1.0".into(),
					Some("Fixes:\n- Faster OTA\n- Cleanup".into()),
				)),
			)
			.unwrap()
			.with_mandatory(true),
		);
		assert_eq!(updater.current_version(), "1.0.0");
		assert!(matches!(
			updater.check().unwrap(),
			Status::Available { version, mandatory: true, .. } if version == "1.1.0"
		));
		assert!(matches!(
			updater.download().unwrap(),
			Status::Ready { version, mandatory: true } if version == "1.1.0"
		));
		updater.install_and_restart().unwrap();
		let encoded = updater.status().encode().unwrap();
		assert_eq!(Status::decode(&encoded).unwrap(), updater.status().clone());
	}

	#[test]
	fn unavailable_backend_keeps_targets_compiling() {
		let mut updater = Updater::new(UnavailableBackend);
		assert_eq!(
			updater.invoke(CHECK, Bytes::new()),
			Err(BridgeError::Unavailable)
		);
		assert_eq!(
			updater.invoke(CURRENT_VERSION, Bytes::from_static(b"x")),
			Err(BridgeError::InvalidArgument)
		);
	}

	#[test]
	fn status_wire_rejects_trailing_bytes() {
		let status = Status::UpToDate.encode().unwrap();
		let mut bad = status.to_vec();
		bad.push(0);
		assert!(Status::decode(&bad).is_err());
	}

	#[test]
	fn status_variants_round_trip_including_v1_compat_and_cleanup_summary() {
		let available = Status::Available {
			version: "2.0.0".into(),
			notes: Some("Line 1\nLine 2\tOK".into()),
			mandatory: true,
		};
		assert_eq!(
			Status::decode(&available.encode().unwrap()).unwrap(),
			available
		);
		let available_none = Status::Available {
			version: "2.0.0".into(),
			notes: None,
			mandatory: false,
		};
		assert_eq!(
			Status::decode(&available_none.encode().unwrap()).unwrap(),
			available_none
		);
		let downloading = Status::Downloading {
			received: (1u64 << 33) | 7,
			total: Some((1u64 << 40) | 9),
		};
		assert_eq!(
			Status::decode(&downloading.encode().unwrap()).unwrap(),
			downloading
		);
		let downloading_unknown = Status::Downloading {
			received: 12,
			total: None,
		};
		assert_eq!(
			Status::decode(&downloading_unknown.encode().unwrap()).unwrap(),
			downloading_unknown
		);

		let failed = Status::Failed {
			message: "boom".into(),
		};
		assert_eq!(Status::decode(&failed.encode().unwrap()).unwrap(), failed);
		let ready = Status::Ready {
			version: "3.0.0".into(),
			mandatory: true,
		};
		assert_eq!(Status::decode(&ready.encode().unwrap()).unwrap(), ready);
		let applying = Status::Applying {
			version: "3.0.0".into(),
		};
		assert_eq!(
			Status::decode(&applying.encode().unwrap()).unwrap(),
			applying
		);

		// Wire v1 backward compatibility: Available without mandatory flag decodes as mandatory=false.
		let mut v1 = Encoder::with_capacity(32);
		v1.u32(1);
		v1.u32(2);
		v1.bytes(b"2.0.0").unwrap();
		v1.u32(0);
		assert_eq!(
			Status::decode(&v1.finish()).unwrap(),
			Status::Available {
				version: "2.0.0".into(),
				notes: None,
				mandatory: false,
			}
		);

		let summary = CleanupSummary {
			removed_backups: 3,
			removed_staging: 1,
			removed_temp_files: 4,
			freed_bytes: 128 * 1024 * 1024,
		};
		assert_eq!(
			CleanupSummary::decode(&summary.encode().unwrap()).unwrap(),
			summary
		);

		// Reject invalid control characters (NUL / SOH) while allowing newlines/tabs.
		assert!(
			MemoryBackend::new("1.0.0", Some(("2.0.0".into(), Some("\u{0001}".into())))).is_err()
		);
		assert!(MemoryBackend::new("", None).is_err());
	}

	#[cfg(all(feature = "http", feature = "server", not(target_arch = "wasm32")))]
	#[tokio::test]
	#[allow(clippy::too_many_lines)]
	async fn end_to_end_signed_delta_background_forced_update_swap_and_cleanup() {
		use std::sync::Arc;
		use std::sync::Mutex;

		let tmp = tempfile::tempdir().unwrap();
		let store_root = tmp.path().join("server_store");
		let client_dir = tmp.path().join("client_updater");
		let live_dir = tmp.path().join("installed_app");
		std::fs::create_dir_all(&live_dir).unwrap();

		// Create realistic 512 KiB v1 binary and v2 binary with 4 KiB changed.
		let mut v1_bin = vec![0x5Au8; 512 * 1024];

		for (i, byte) in v1_bin.iter_mut().enumerate() {
			*byte = ((i * 31) ^ (i >> 7)) as u8;
		}

		let mut v2_bin = v1_bin.clone();

		for byte in &mut v2_bin[100_000..104_096] {
			*byte ^= 0xFF;
		}

		let v1_src = tmp.path().join("my-app-v1");
		let v2_src = tmp.path().join("my-app-v2");
		std::fs::write(&v1_src, &v1_bin).unwrap();
		std::fs::write(&v2_src, &v2_bin).unwrap();

		// Install v1 as the live running binary + plant an old `.old` leftover.
		let live_bin = live_dir.join("my-app");
		std::fs::write(&live_bin, &v1_bin).unwrap();
		let stale_old = live_dir.join("my-app.0.9.0.old");
		std::fs::write(&stale_old, b"stale windows/linux leftover").unwrap();

		let signing_key = UpdaterSigningKey::from_seed(&[42u8; 32]);
		let release_store = NativeReleaseStore::open(&store_root).unwrap();

		// Bind ephemeral Axum server.
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let addr = listener.local_addr().unwrap();
		let base_url = format!("http://{addr}");
		let router = updater_router(release_store.clone());
		let server_task = tokio::spawn(async move {
			axum::serve(listener, router).await.unwrap();
		});

		// Publish v1.0.0 then mandatory v2.0.0 (which auto-generates an LKD2 delta!).
		let mut opts1 = PublishReleaseOptions::new("1.0.0", UpdateChannel::Stable, &base_url);
		opts1.allow_http = true;
		release_store
			.publish(
				&opts1,
				&[PublishArtifactInput {
					target: TargetPlatformId::LinuxX86_64,
					file_path: v1_src,
					format: Some(ArtifactFormat::Binary),
					os_signed: false,
				}],
				Some(&signing_key),
			)
			.unwrap();

		let mut opts2 = PublishReleaseOptions::new("2.0.0", UpdateChannel::Stable, &base_url);
		opts2.allow_http = true;
		opts2.mandatory = true;
		opts2.notes = Some("Critical security fix\nFast binary delta!".into());
		let signed_v2 = release_store
			.publish(
				&opts2,
				&[PublishArtifactInput {
					target: TargetPlatformId::LinuxX86_64,
					file_path: v2_src,
					format: Some(ArtifactFormat::Binary),
					os_signed: false,
				}],
				Some(&signing_key),
			)
			.unwrap();

		// Verify LKD2 delta was generated and is tiny compared to 512 KiB!
		let v2_art = signed_v2
			.manifest
			.artifact_for(TargetPlatformId::LinuxX86_64)
			.unwrap();
		assert_eq!(v2_art.deltas.len(), 1);
		assert!(
			v2_art.deltas[0].size_bytes < 16 * 1024,
			"expected tiny LKD2 delta, got {} bytes",
			v2_art.deltas[0].size_bytes
		);

		let events: Arc<Mutex<Vec<UpdateEvent>>> = Arc::new(Mutex::new(Vec::new()));
		let events_clone = Arc::clone(&events);

		// Run AutoUpdater in ForceBackground mode targeting LinuxX86_64.
		let updater = AutoUpdater::builder("1.0.0", &client_dir)
			.server(&base_url)
			.channel(UpdateChannel::Stable)
			.target(TargetPlatformId::LinuxX86_64)
			.install_target(&live_bin)
			.mode(UpdateMode::ForceBackground)
			.public_keys([signing_key.public_key_hex()])
			.signing(SigningPolicy::strict_all())
			.retention(RetentionPolicy {
				retain_previous_versions: 1,
				max_cache_bytes: 64 * 1024 * 1024,
				max_staging_age_secs: 0,
				auto_cleanup: true,
			})
			.installer(DefaultPlatformInstaller::with_os_verifier(
				NoopOsSignatureVerifier,
			))
			.relaunch_on_install(false)
			.allow_http(true)
			.on_event(move |event| {
				events_clone.lock().unwrap().push(event);
			})
			.build()
			.unwrap();

		// Execute policy cycle off the tokio worker via spawn_blocking.
		let updater = Arc::new(updater);
		let u_run = Arc::clone(&updater);
		tokio::task::spawn_blocking(move || {
			let startup_cleanup = u_run.confirm_and_cleanup().unwrap();
			assert!(startup_cleanup.removed_temp_files >= 1);
			u_run.check_and_apply_policy().unwrap();
		})
		.await
		.unwrap();

		// Stale .old file was automatically deleted!
		assert!(!stale_old.exists());
		// Live binary was atomically replaced with exact v2 bytes!
		assert_eq!(std::fs::read(&live_bin).unwrap(), v2_bin);

		// Verify delta path was taken (transferred < 16 KiB for a 512 KiB binary!).
		let recorded = events.lock().unwrap().clone();
		assert!(recorded.iter().any(|e| matches!(
			e,
			UpdateEvent::Ready {
				version,
				mandatory: true,
				used_delta: true,
				bytes_transferred
			} if version == "2.0.0" && *bytes_transferred < 16 * 1024
		)));
		assert!(recorded.iter().any(|e| matches!(
			e,
			UpdateEvent::Applying { version } if version == "2.0.0"
		)));

		// Boot v2 with retain_previous_versions = 0 -> confirm_and_cleanup deletes v1 backup!
		let mut store = VersionStore::open(&client_dir)
			.unwrap()
			.with_installed_binary(live_bin);
		assert!(store.pending_trial().is_some());
		let post_boot = store
			.confirm_running_version(
				"2.0.0",
				&RetentionPolicy {
					retain_previous_versions: 0,
					max_cache_bytes: 64 * 1024 * 1024,
					max_staging_age_secs: 0,
					auto_cleanup: true,
				},
			)
			.unwrap();
		assert!(store.pending_trial().is_none());
		assert_eq!(post_boot.removed_backups, 1);
		assert!(post_boot.freed_bytes >= 512 * 1024);

		// Server-side pruning removes v1 release while keeping active v2.
		let server_pruned = release_store
			.prune(
				&UpdateChannel::Stable,
				&RetentionPolicy {
					retain_previous_versions: 0,
					..RetentionPolicy::default()
				},
			)
			.unwrap();
		assert_eq!(server_pruned.removed_backups, 1);
		assert!(server_pruned.freed_bytes >= 512 * 1024);
		assert!(
			release_store
				.latest_manifest(&UpdateChannel::Stable)
				.unwrap()
				.is_some()
		);

		server_task.abort();
	}
}
