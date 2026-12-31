//! Durable native bundle selection. A downloaded release is a trial until the
//! host confirms its first attached frame. Use one owner on a serialized worker
//! per directory; no UI/interpreter pointer belongs on that worker.
//!
//! An [`UpdateConfiguration`] with a `provenance` policy also requires [source
//! approvals](crate::provenance): a release is staged only with enough of
//! them, they are stored next to it, and they are verified again every time
//! the release is loaded, so a release whose stored approvals no longer
//! verify never launches. The store-shipped baseline is part of the installed
//! host, trusted through its store distribution like the policy itself, and
//! needs no approvals. Only the registry's approvals file counts; a file in
//! the bundle, whatever its name, is just a bundle file.

mod governance;
mod ownership;
mod track;

pub use track::NativeTrack;
pub use track::native_distribution_allowed;

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use semver::Version;
use serde::Deserialize;
use serde::Serialize;

use crate::BundleManifest;
use crate::CodePushClient;
use crate::CodePushError;
use crate::ReleaseSignature;
use crate::Transport;
use crate::TrustedKeys;
use crate::UpdatePlan;
use crate::capability::ContractCompatibility;
use crate::durable::is_temporary;
use crate::durable::sync_directory;
use crate::durable::write_atomically;
use crate::hash_bytes;
use crate::layout::RegistryIndex;
use crate::manifest::Container;
use crate::provenance::MAX_APPROVALS_BYTES;
use crate::provenance::ProvenanceConfiguration;
use crate::provenance::ProvenancePolicy;
use crate::provenance::ReleaseApprovals;
use crate::read_container;
pub use crate::store::CleanupReport;
use crate::store::dir_size;

/// Maximum HTTP response and decompressed native bundle size (32 MiB).
pub const MAX_BUNDLE_BYTES: u64 = crate::manifest::MAX_CONTAINER_BYTES;

/// The approvals stored next to an installed release, under a provenance
/// policy. It lives outside the bundle's files, which are never consulted.
const APPROVALS_FILE: &str = "approvals.json";

pub use crate::capability::RuntimeContract;

/// How a host activates a verified staged `CodePush` bundle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivationMode {
	/// Swap the Wasm guest in place without restarting the native application
	/// (preserving the native window and diffing unchanged widgets).
	#[serde(alias = "in-app")]
	InApp,
	/// Stage silently in the background and activate on the next cold start.
	#[default]
	#[serde(alias = "next-launch")]
	NextLaunch,
	/// Stage in the background and request an immediate restart / forced reload
	/// when a mandatory update arrives.
	#[serde(alias = "force-restart")]
	ForceRestart,
}

/// Store-shell configuration. Downloaded code cannot replace these trust pins.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateConfiguration {
	/// Whether registry access is enabled.
	pub enabled: bool,
	/// Expected app identity.
	pub app: String,
	/// Expected release channel.
	pub channel: String,
	/// Store-owned baseline, absent for legacy channels.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub track: Option<NativeTrack>,
	/// Registry base URL.
	pub server: String,
	/// Trusted ed25519 public keys, hex encoded.
	pub public_keys: Vec<String>,
	/// ABI, shell identity, and plugins supported by the store shell.
	pub runtime: RuntimeContract,
	/// Explicit development-only permission to use cleartext HTTP.
	pub allow_http: bool,
	/// Independent source approvals every downloaded release must carry. When
	/// absent, a publisher signature is enough. The store-shipped baseline
	/// never needs approvals.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub provenance: Option<ProvenanceConfiguration>,
	/// Optional host activation mode (`in_app`, `next_launch`, or
	/// `force_restart`). When absent, non-strict desktop builds default to
	/// `in_app` and strict tracks default to `next_launch`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub activation: Option<ActivationMode>,
}

impl UpdateConfiguration {
	/// Parses an `UpdateConfiguration` from UTF-8 JSON bytes (`codepush.json`).
	pub fn from_json(bytes: &[u8]) -> Result<Self, CodePushError> {
		serde_json::from_slice(bytes)
			.map_err(|error| activation(format!("update configuration: {error}")))
	}

	/// Effective activation mode for this configuration.
	#[must_use]
	pub fn effective_activation(&self) -> ActivationMode {
		self.activation.unwrap_or_else(|| {
			if self.track.is_some() {
				ActivationMode::NextLaunch
			} else {
				ActivationMode::InApp
			}
		})
	}
}

/// Executable bytes and a generation-bound activation receipt.
#[derive(Debug)]
pub struct LaunchBundle {
	/// The manifest's verified entry module.
	pub wasm: Vec<u8>,
	/// Identity returned to the native worker for confirmation/rejection.
	pub metadata: LaunchMetadata,
}

/// Metadata is separate from Wasm bytes across native FFI boundaries.
#[derive(Debug, Clone, Serialize)]
pub struct LaunchMetadata {
	/// Opaque receipt; callbacks from older launches cannot confirm a new one.
	pub receipt: String,
	/// Selected release version.
	pub version: Version,
	/// Selected release build.
	pub build: u64,
	/// True until this downloaded release receives its first healthy frame.
	pub candidate: bool,
}

/// Result of checking and staging, without activating the guest.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateReport {
	/// Whether a compatible update is ready to launch.
	pub status: UpdateStatus,
	/// Current or staged release version.
	pub version: Version,
	/// Current or staged release build.
	pub build: u64,
	/// Whether the release's signed capability contract was verified against
	/// this host, has unresolved legacy plugin availability, or predates
	/// versioned contracts. This does not attest to runtime behavior.
	pub contract: ContractCompatibility,
}

/// Serialized as `current` or `staged` for both mobile and desktop hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateStatus {
	/// No newer usable release is staged.
	Current,
	/// A verified candidate is ready for explicit activation.
	Staged,
}

/// How many rejected releases to remember. A registry only re-offers its
/// newest release, so only recency matters, and the oldest remembered
/// rejection names a release the device will never be offered again.
const MAX_REJECTED: usize = 64;

/// The version floor's file, kept apart from `state.json` and the releases so
/// that losing either never lowers it.
const FLOOR_FILE: &str = "floor.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
	format: u32,
	embedded: String,
	confirmed: Option<String>,
	candidate: Option<Candidate>,
	generation: u64,
	rejected: Vec<String>,
	launch: Option<Receipt>,
	/// A copy of `floor.json`, so damage to either file keeps the floor.
	#[serde(default)]
	floor: Option<Floor>,
	/// Commits the local identity, signed policy and protected-work state together.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	rollout_hash: Option<String>,
	/// Last `ETag` observed for `index.json` on a settled non-governed poll,
	/// letting a cold restart send `If-None-Match` and accept `304`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	index_etag: Option<String>,
	/// SHA-256 fingerprint of the registry target and trust policy that
	/// authenticated `index_etag`; cleared when any part of that scope changes.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	index_etag_scope: Option<String>,
}

/// The newest release ever confirmed on this store build, or the store
/// baseline. Nothing at or below it is installed, even when the confirmed
/// release can no longer be read: an older release stays validly signed
/// forever, so a stale or hostile index could otherwise roll the device back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Floor {
	format: u32,
	/// The store baseline it applies to. A new store build ships its own
	/// baseline and starts a new floor.
	embedded: String,
	version: Version,
	build: u64,
}

impl Floor {
	fn of(manifest: &BundleManifest, embedded: &str) -> Self {
		Self {
			format: 1,
			embedded: embedded.to_owned(),
			version: manifest.version.clone(),
			build: manifest.build,
		}
	}

	fn order(&self) -> (&Version, u64) {
		(&self.version, self.build)
	}
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
enum Candidate {
	Ready { release: String },
	Trying { release: String },
}

impl Candidate {
	fn release(&self) -> &str {
		match self {
			Self::Ready { release } | Self::Trying { release } => release,
		}
	}
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
	id: String,
	release: Option<String>,
	resolution: Resolution,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Resolution {
	Pending,
	Confirmed,
	Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
	len: u64,
	modified: Option<SystemTime>,
}

impl FileStamp {
	fn from_path(path: &Path) -> Result<Self, std::io::Error> {
		let metadata = fs::metadata(path)?;
		Ok(Self {
			len: metadata.len(),
			modified: metadata.modified().ok(),
		})
	}
}

#[derive(Debug, Clone)]
struct VerifiedReleaseInfo {
	manifest: BundleManifest,
	contract: ContractCompatibility,
	container_hash: String,
}

#[derive(Debug, Clone)]
struct CachedRelease {
	lkb_stamp: FileStamp,
	sig_stamp: FileStamp,
	approvals_stamp: Option<FileStamp>,
	info: VerifiedReleaseInfo,
}

/// Cryptographically keyed cache entry for an already-verified on-disk
/// release. Any byte change to `release.lkb`, `release.sig`, or `approvals.json`
/// changes its SHA-256 fingerprint and invalidates the cache immediately.
struct CachedContainer {
	container_sha256: String,
	signature_sha256: String,
	approvals_sha256: Option<String>,
	container: Container,
	contract: ContractCompatibility,
}

/// Owns durable selection and authenticated offline releases. Methods block;
/// callers must keep this owner on their serialized background worker.
/// A lifetime file lock prevents other owners from opening the same directory.
pub struct InstalledBundles {
	directory: PathBuf,
	embedded: Vec<u8>,
	embedded_info: VerifiedReleaseInfo,
	embedded_verified: (Container, ContractCompatibility),
	config: UpdateConfiguration,
	keys: Option<TrustedKeys>,
	provenance: Option<ProvenancePolicy>,
	state: State,
	floor: Floor,
	recovery: Option<String>,
	// The old native screen remains alive until the confirmation result
	// returns. Permit that one live handoff to reject even if its disk commit
	// won the race.
	just_confirmed: Option<(String, Option<String>)>,
	cold_start: bool,
	verified_cache: HashMap<String, CachedRelease>,
	loaded_cache: Mutex<HashMap<String, CachedContainer>>,
	cached_index: Option<(String, RegistryIndex)>,
	#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
	http_transport: Option<HttpTransport>,
	#[cfg(test)]
	load_count: std::sync::atomic::AtomicUsize,
	_directory_lock: fs::File,
}

impl InstalledBundles {
	/// Opens installed state, rejects interrupted trials, and revalidates
	/// stored artifacts. Corrupt/incompatible installed state recovers to the
	/// trusted store baseline and exposes a diagnostic through
	/// `recovery_diagnostic`.
	///
	/// Returns an error if another owner holds this directory. Drop that owner
	/// before retrying; a failed open never recovers or prunes its live state.
	pub fn open(
		directory: &Path,
		embedded: &[u8],
		config: UpdateConfiguration,
	) -> Result<Self, CodePushError> {
		let keys = if config.enabled || !config.public_keys.is_empty() {
			Some(TrustedKeys::from_hex(&config.public_keys)?)
		} else {
			None
		};

		let provenance = provenance_policy(&config, keys.as_ref())?;

		let baseline_validated = validate_container(embedded, &config)?;
		let baseline = baseline_validated.container;
		let baseline_contract = baseline_validated.contract;
		let embedded_info = VerifiedReleaseInfo {
			manifest: baseline.manifest.clone(),
			contract: baseline_contract,
			container_hash: hash_bytes(embedded),
		};

		if let Some(track) = &config.track {
			track.verify_pin(&config)?;

			if baseline.manifest.version != track.native_version || baseline.manifest.build != 0 {
				return Err(activation(
					"embedded guest must match the native version at guest build 0",
				));
			}
		}

		let baseline_hash = baseline.manifest.bundle_hash();
		let directory_lock = ownership::acquire(directory)?;
		fs::create_dir_all(directory.join("releases"))?;

		let (state, state_recovery) = read_state(directory)?;
		let empty_selector = state.is_none() && state_recovery.is_none();
		let state = state.unwrap_or_else(|| initial_state(&baseline_hash));
		let mut recovery = state_recovery;

		// A floor that can't be read is unknown, not absent: opening fails
		// rather than accept a release below it. A damaged one falls back to
		// the copy in the selector and the confirmed release.
		let (stored_floor, floor_recovery) = read_floor(directory)?;

		if floor_recovery.is_some() {
			recovery = floor_recovery;
		}

		// Floors recorded for another store build no longer apply.
		let recorded: Vec<Floor> = stored_floor
			.iter()
			.chain(&state.floor)
			.filter(|floor| floor.embedded == baseline_hash)
			.cloned()
			.collect();

		let baseline_manifest = baseline.manifest.clone();
		let mut installed = Self {
			directory: directory.to_owned(),
			embedded: embedded.to_vec(),
			embedded_info,
			embedded_verified: (baseline, baseline_contract),
			config,
			keys,
			provenance,
			state,
			floor: Floor::of(&baseline_manifest, &baseline_hash),
			recovery,
			just_confirmed: None,
			cold_start: true,
			verified_cache: HashMap::new(),
			loaded_cache: Mutex::new(HashMap::new()),
			cached_index: None,
			#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
			http_transport: None,
			#[cfg(test)]
			load_count: std::sync::atomic::AtomicUsize::new(0),
			_directory_lock: directory_lock,
		};
		// A new store build is the newest trusted code even when it keeps the
		// app version: downloads made for the previous build no longer apply.
		if installed.state.embedded != baseline_hash {
			installed.state.confirmed = None;
			installed.state.candidate = None;
			installed.state.launch = None;
			// The new build may support releases the previous one could not
			// run; one that still fails is rejected again.
			installed.state.rejected.clear();
			installed.clear_index_etag();
		} else if installed.state.index_etag.is_some()
			&& installed.state.index_etag_scope.as_deref()
				!= Some(config_etag_scope(&installed.config).as_str())
		{
			installed.clear_index_etag();
		}

		let new_install = empty_selector && stored_floor.is_none() && installed.recovery.is_none();
		let new_build = installed.state.embedded != baseline_hash
			&& stored_floor
				.as_ref()
				.is_some_and(|floor| floor.embedded == installed.state.embedded);
		installed.recover(&baseline_manifest, recorded);
		installed.state.embedded = baseline_hash;

		if installed.config.track.is_some() {
			installed.open_rollout(new_install, new_build)?;
		}

		if stored_floor.as_ref() != Some(&installed.floor) {
			installed.write_floor()?;
		}

		installed.persist()?;
		installed.prune()?;

		Ok(installed)
	}

	/// Last recovery reason, retained for host status/logging after
	/// open/launch.
	pub fn recovery_diagnostic(&self) -> Option<&str> {
		self.recovery.as_deref()
	}

	/// Revalidates executable identity and durably marks a trial before handing
	/// bytes to the host. Starting another launch abandons an unconfirmed
	/// trial. On strict native tracks only the first launch after opening
	/// may try a candidate, subject to a fresh offline authorization.
	///
	/// If the selected release is damaged, the next working release runs instead.
	pub fn launch(&mut self) -> Result<LaunchBundle, CodePushError> {
		self.just_confirmed = None;

		if let Some(Candidate::Trying { release }) = self.state.candidate.clone() {
			self.recovery = Some("unconfirmed trial recovered to working release".to_owned());
			self.reject_release(release);
		}

		let cold_start = std::mem::take(&mut self.cold_start);
		let may_try = if self.config.track.is_none() {
			true
		} else if cold_start && self.state.candidate.is_some() {
			self.authorized_trial().unwrap_or_else(|error| {
				self.recovery = Some(format!("rollout blocked trial: {error}"));
				false
			})
		} else {
			false
		};

		let (release, parsed) = loop {
			let release = self
				.state
				.candidate
				.as_ref()
				.filter(|_| may_try)
				.map(|candidate| candidate.release().to_owned())
				.or_else(|| self.state.confirmed.clone());
			// The store baseline was verified at `open`; only stored releases
			// can have been damaged since.
			match (self.load(release.as_deref()), release) {
				(Err(error), Some(damaged)) => self.forget_damaged(&damaged, &error),
				(loaded, release) => break (release, loaded?.1),
			}
		};

		let candidate = may_try && self.state.candidate.is_some();

		let wasm = entry_of(&parsed)?.to_vec();
		self.state.generation = self
			.state
			.generation
			.checked_add(1)
			.ok_or_else(|| activation("launch generation exhausted"))?;
		let receipt = format!(
			"{}:{}:{}",
			self.state.embedded,
			self.state.generation,
			parsed.manifest.bundle_hash()
		);
		self.state.launch = Some(Receipt {
			id: receipt.clone(),
			release: release.clone(),
			resolution: Resolution::Pending,
		});

		if candidate {
			self.state.candidate = release.map(|release| Candidate::Trying { release });
		}

		self.persist()?;

		Ok(LaunchBundle {
			wasm,
			metadata: LaunchMetadata {
				receipt,
				version: parsed.manifest.version,
				build: parsed.manifest.build,
				candidate,
			},
		})
	}

	/// Starts a verified staged candidate for an **in-app hot refresh** without
	/// restarting the native process (for example on macOS, Linux, and Windows
	/// desktop hosts calling `WasmHost::replace_guest`).
	///
	/// Returns `Ok(None)` when no eligible staged candidate is waiting. On
	/// strict tracks, checks offline rollout authorization before issuing the
	/// trial receipt. If the new guest fails to render its first healthy frame,
	/// call [`Self::reject`] with the returned receipt and keep or restore the
	/// previously running guest.
	pub fn launch_staged_in_app(&mut self) -> Result<Option<LaunchBundle>, CodePushError> {
		let Some(Candidate::Ready { release }) = self.state.candidate.clone() else {
			return Ok(None);
		};

		if self.config.track.is_some() && !self.authorized_trial()? {
			return Ok(None);
		}

		let parsed = match self.load(Some(&release)) {
			Ok((_, parsed, _)) => parsed,
			Err(error) => {
				self.forget_damaged(&release, &error);
				self.persist()?;
				return Ok(None);
			}
		};

		let wasm = entry_of(&parsed)?.to_vec();
		self.state.generation = self
			.state
			.generation
			.checked_add(1)
			.ok_or_else(|| activation("launch generation exhausted"))?;
		let receipt = format!(
			"{}:{}:{}",
			self.state.embedded,
			self.state.generation,
			parsed.manifest.bundle_hash()
		);
		self.state.launch = Some(Receipt {
			id: receipt.clone(),
			release: Some(release.clone()),
			resolution: Resolution::Pending,
		});
		self.state.candidate = Some(Candidate::Trying { release });
		self.persist()?;

		Ok(Some(LaunchBundle {
			wasm,
			metadata: LaunchMetadata {
				receipt,
				version: parsed.manifest.version,
				build: parsed.manifest.build,
				candidate: true,
			},
		}))
	}

	/// Promotes only this generation after native first-frame success.
	pub fn confirm(&mut self, receipt: &str) -> Result<(), CodePushError> {
		let launch = self.receipt(receipt, Resolution::Confirmed)?;

		if launch.resolution == Resolution::Confirmed {
			return Ok(());
		}

		let (_, parsed, _) = self.load(launch.release.as_deref())?;
		let release = launch.release.clone();
		let confirms_trial = self.state.candidate.as_ref().is_some_and(|candidate| {
			matches!(candidate, Candidate::Trying { .. })
				&& release.as_deref() == Some(candidate.release())
		});

		if confirms_trial {
			if self.config.track.is_some() && !self.authorized_trial()? {
				return Err(activation("trial is no longer authorized"));
			}

			// Raised before the selection, so a crash in between leaves a
			// floor that is too high, never one that is too low.
			self.raise_floor(&parsed.manifest)?;
			self.just_confirmed = Some((receipt.to_owned(), self.state.confirmed.clone()));
			self.state.confirmed = release;
			self.state.candidate = None;
		}

		self.state
			.launch
			.as_mut()
			.expect("receipt checked")
			.resolution = Resolution::Confirmed;
		self.persist()
	}

	/// Removes superseded releases and orphaned temporary files from this
	/// device's `CodePush` store, reclaiming disk space once no live rollback
	/// still requires the previously confirmed bundle.
	pub fn cleanup(&mut self) -> Result<CleanupReport, CodePushError> {
		self.just_confirmed = None;
		self.prune_with_report()
	}

	/// Rejects a failed trial while preserving the last working release. The
	/// caller then invokes `launch` to obtain the verified fallback.
	pub fn reject(&mut self, receipt: &str) -> Result<(), CodePushError> {
		if self
			.just_confirmed
			.as_ref()
			.is_some_and(|(id, _)| id == receipt)
		{
			let launch = self.receipt(receipt, Resolution::Confirmed)?;
			let release = launch
				.release
				.clone()
				.ok_or_else(|| activation("confirmed trial has no release"))?;
			let (_, previous) = self
				.just_confirmed
				.take()
				.expect("matching live confirmation");
			self.state.confirmed = previous;
			self.reject_release(release);
			self.state
				.launch
				.as_mut()
				.expect("receipt checked")
				.resolution = Resolution::Rejected;

			return self.persist();
		}

		let launch = self.receipt(receipt, Resolution::Rejected)?;

		if launch.resolution == Resolution::Rejected {
			return Ok(());
		}

		let release = launch.release.clone();
		let is_trial = self
			.state
			.candidate
			.as_ref()
			.is_some_and(|candidate| release.as_deref() == Some(candidate.release()));

		if !is_trial {
			return Err(activation(
				"the working baseline failed; no earlier trial to recover",
			));
		}

		if let Some(release) = release {
			self.reject_release(release);
		}

		self.state
			.launch
			.as_mut()
			.expect("receipt checked")
			.resolution = Resolution::Rejected;
		self.persist()
	}

	/// Checks through the bounded HTTPS transport. Run exclusively off the UI
	/// thread. Disabled configurations never contact the registry.
	#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
	pub fn sync(&mut self) -> Result<UpdateReport, CodePushError> {
		let mut transport = self
			.http_transport
			.take()
			.unwrap_or_else(|| HttpTransport::new(self.config.allow_http));
		let result = self.sync_with(&mut transport);
		self.http_transport = Some(transport);
		result
	}

	/// Checks via an injected transport, sharing all trust and activation
	/// rules. Downloads remain candidates until explicitly launched and
	/// confirmed.
	///
	/// A release that failed activation on this device is never downloaded
	/// again: while the registry still offers it, the check reports the
	/// working release as current, having fetched only the channel index.
	pub fn sync_with(
		&mut self,
		transport: &mut impl Transport,
	) -> Result<UpdateReport, CodePushError> {
		self.just_confirmed = None;

		if self.config.track.is_none()
			&& let Some(Candidate::Ready { release }) = self.state.candidate.clone()
		{
			let staged = self.load_poll_info(Some(&release))?;
			return Ok(report(
				UpdateStatus::Staged,
				staged.manifest,
				staged.contract,
			));
		}

		let confirmed = self.state.confirmed.clone();
		let current = self.load_poll_info(confirmed.as_deref())?;

		if !self.config.enabled {
			return Ok(report(
				UpdateStatus::Current,
				current.manifest,
				current.contract,
			));
		}

		if matches!(self.state.candidate, Some(Candidate::Trying { .. })) {
			return Err(activation(
				"confirm or reject the outstanding trial before checking",
			));
		}

		self.prune()?;

		let mut client = self.build_client(transport, &current)?;
		let offer = if self.config.track.is_some() {
			self.governed_offer(&mut client, &current.manifest)?
		} else {
			match client.check()? {
				UpdatePlan::Available(offer) => Some(*offer),
				UpdatePlan::UpToDate => None,
			}
		};

		let observed_etag = client.index_etag().map(str::to_owned);
		if let Some(cached) = client.take_cached_index() {
			self.cached_index = Some(cached);
		} else if observed_etag.is_none() {
			self.cached_index = None;
		}

		let Some(offer) = offer else {
			self.save_settled_etag(observed_etag)?;
			return Ok(report(
				UpdateStatus::Current,
				current.manifest,
				current.contract,
			));
		};
		// The client compared the offer with the release that runs, which is
		// the store baseline when the confirmed release couldn't be read.
		if release_order(&offer.manifest) <= self.floor.order() {
			self.save_settled_etag(observed_etag)?;
			return Ok(report(
				UpdateStatus::Current,
				current.manifest,
				current.contract,
			));
		}

		// The container must carry exactly the offered manifest, so its hash
		// is the release's identifier before a byte of it is downloaded.
		if self.state.rejected.contains(&offer.manifest.bundle_hash()) {
			self.save_settled_etag(observed_etag)?;
			return Ok(report(
				UpdateStatus::Current,
				current.manifest,
				current.contract,
			));
		}

		let offered = offer.manifest.bundle_hash();

		if let Some(Candidate::Ready { release }) = self.state.candidate.clone() {
			let staged = self.load_poll_info(Some(&release))?;
			self.save_settled_etag(observed_etag)?;
			return Ok(report(
				UpdateStatus::Staged,
				staged.manifest,
				staged.contract,
			));
		}

		if offer.delta_url.is_some() || offer.binary_delta_url.is_some() {
			let base_bytes = self.read_container_bytes(self.state.confirmed.as_deref())?;
			client.set_current_container(base_bytes);
		}

		let (download, parsed) = client.download_offer_parsed(offer)?;

		if self.config.track.is_some() {
			self.verify_stage(&current.manifest, &offered)?;
		}

		let validated = match validate_parsed_container(parsed, &self.config) {
			Ok(validated) => validated,
			Err(error) => {
				// The signed container fails the same way on every check, and
				// would be downloaded again each time while it stays the
				// channel's newest release.
				self.reject_release(offered);
				self.set_index_etag(observed_etag);
				self.persist()?;
				return Err(error);
			}
		};

		self.stage_downloaded_release(&download, validated, observed_etag)
	}

	fn stage_downloaded_release(
		&mut self,
		download: &crate::client::VerifiedDownload,
		validated: ValidatedBundle,
		observed_etag: Option<String>,
	) -> Result<UpdateReport, CodePushError> {
		let parsed = validated.container;
		let contract = validated.contract;
		let id = parsed.manifest.bundle_hash();

		let release_dir = self.release_directory(&id)?;
		fs::create_dir_all(&release_dir)?;
		let sig_bytes = serde_json::to_vec(&download.signature)?;
		let approvals_bytes = download
			.approvals
			.as_ref()
			.map(ReleaseApprovals::to_vec)
			.transpose()?;

		write_atomically(&release_dir.join("release.lkb"), &download.container)?;
		write_atomically(&release_dir.join("release.sig"), &sig_bytes)?;

		if let Some(bytes) = &approvals_bytes {
			write_atomically(&release_dir.join(APPROVALS_FILE), bytes)?;
		}

		sync_directory(&self.directory.join("releases"))?;
		self.cache_verified_release(&id, &download.container, &parsed.manifest, contract);

		if let Ok(mut cache) = self.loaded_cache.lock() {
			cache.insert(
				id.clone(),
				CachedContainer {
					container_sha256: hash_bytes(&download.container),
					signature_sha256: hash_bytes(&sig_bytes),
					approvals_sha256: approvals_bytes.as_deref().map(hash_bytes),
					container: parsed.clone(),
					contract,
				},
			);
		}

		self.state.candidate = Some(Candidate::Ready { release: id });
		self.set_index_etag(observed_etag);
		self.persist()?;

		Ok(report(UpdateStatus::Staged, parsed.manifest, contract))
	}

	fn build_client<'a, T: Transport>(
		&self,
		transport: &'a mut T,
		current: &VerifiedReleaseInfo,
	) -> Result<CodePushClient<&'a mut T>, CodePushError> {
		let keys = self
			.keys
			.clone()
			.ok_or_else(|| activation("no update trust keys"))?;
		let mut client = CodePushClient::new(
			transport,
			&self.config.server,
			&self.config.app,
			&self.config.channel,
			current.manifest.version.clone(),
			current.manifest.build,
			Vec::new(),
			keys,
		)
		.with_max_container_bytes(MAX_BUNDLE_BYTES)
		.with_current_container_hash(current.container_hash.clone());

		if let Some(track) = &self.config.track {
			client = client.with_native_track(track.clone());
		}

		if let Some(policy) = &self.provenance {
			client = client.with_provenance(policy.clone());
		}

		if let Some((etag, cached)) = self.cached_index.clone() {
			client = client.with_cached_index(etag, cached);
		} else if self.config.track.is_none()
			&& let Some(etag) = self.state.index_etag.clone()
		{
			client = client.with_index_etag(etag);
		}

		Ok(client)
	}

	fn clear_index_etag(&mut self) {
		self.state.index_etag = None;
		self.state.index_etag_scope = None;
	}

	fn set_index_etag(&mut self, etag: Option<String>) {
		if self.config.track.is_some() {
			return;
		}

		self.state.index_etag_scope = etag.as_ref().map(|_| config_etag_scope(&self.config));
		self.state.index_etag = etag;
	}

	fn save_settled_etag(&mut self, etag: Option<String>) -> Result<(), CodePushError> {
		if self.config.track.is_some() {
			return Ok(());
		}

		let scope = etag.as_ref().map(|_| config_etag_scope(&self.config));
		if self.state.index_etag != etag || self.state.index_etag_scope != scope {
			self.state.index_etag = etag;
			self.state.index_etag_scope = scope;
			self.persist()?;
		}

		Ok(())
	}

	fn read_container_bytes(&self, id: Option<&str>) -> Result<Vec<u8>, CodePushError> {
		let Some(id) = id else {
			return Ok(self.embedded.clone());
		};
		let directory = self.release_directory(id)?;
		Ok(fs::read(directory.join("release.lkb"))?)
	}

	fn receipt(&self, id: &str, resolution: Resolution) -> Result<&Receipt, CodePushError> {
		let receipt = self
			.state
			.launch
			.as_ref()
			.filter(|launch| launch.id == id)
			.ok_or_else(|| activation("stale launch receipt"))?;

		if receipt.resolution != Resolution::Pending && receipt.resolution != resolution {
			return Err(activation("launch receipt already resolved differently"));
		}

		Ok(receipt)
	}

	fn reject_release(&mut self, release: String) {
		if !self.state.rejected.contains(&release) {
			// The list is bounded: state a publisher cannot shrink is state
			// a device carries forever, and the oldest entry is the one the
			// registry can no longer offer.
			if self.state.rejected.len() >= MAX_REJECTED {
				self.state.rejected.remove(0);
			}

			self.state.rejected.push(release);
		}

		self.state.candidate = None;
		self.clear_index_etag();
	}

	/// Drops a stored release that failed verification at launch: a damaged
	/// candidate is rejected, a damaged confirmed release falls back to the
	/// store baseline.
	fn forget_damaged(&mut self, release: &str, error: &CodePushError) {
		self.recovery = Some(format!("installed release rejected: {error}"));
		self.verified_cache.remove(release);
		if let Ok(mut cache) = self.loaded_cache.lock() {
			cache.remove(release);
		}
		self.clear_index_etag();
		let is_candidate = self
			.state
			.candidate
			.as_ref()
			.is_some_and(|candidate| candidate.release() == release);

		if is_candidate {
			self.reject_release(release.to_owned());
		} else {
			self.state.confirmed = None;
		}
	}

	/// Selects the releases to run and the version floor: the highest of the
	/// `recorded` floors, the confirmed release, and the store baseline.
	fn recover(&mut self, baseline: &BundleManifest, recorded: Vec<Floor>) {
		if let Some(Candidate::Trying { release }) = self.state.candidate.clone() {
			self.recovery = Some("unconfirmed trial recovered to working release".to_owned());
			self.reject_release(release);
			self.state.launch = None;
		}

		// The release a candidate must beat; each stored release is read once.
		let mut working = baseline.clone();

		if let Some(id) = self.state.confirmed.clone() {
			match self.load(Some(&id)) {
				Ok((bytes, parsed, contract))
					if release_order(&parsed.manifest) > release_order(baseline)
						&& (self.config.track.is_none()
							|| recorded
								.iter()
								.any(|floor| floor.order() >= release_order(&parsed.manifest))) =>
				{
					self.cache_verified_release(&id, &bytes, &parsed.manifest, contract);
					working = parsed.manifest;
				}

				Ok(_) => {
					self.state.confirmed = None;
					self.state.launch = None;
					self.clear_index_etag();
				}
				Err(error) => {
					self.recovery = Some(format!("installed release rejected: {error}"));
					self.state.confirmed = None;
					self.state.launch = None;
					self.clear_index_etag();
				}
			}
		}

		// The confirmed release may have failed to read for a reason that
		// passes, so it never lowers the floor.
		self.floor = Floor::of(&working, &self.floor.embedded);

		for floor in recorded {
			if floor.order() > self.floor.order() {
				self.floor = floor;
			}
		}

		self.state.floor = Some(self.floor.clone());

		if let Some(candidate) = self.state.candidate.clone() {
			let candidate_id = candidate.release();
			match self.load(Some(candidate_id)) {
				Ok((bytes, parsed, contract))
					if release_order(&parsed.manifest) > self.floor.order() =>
				{
					self.cache_verified_release(candidate_id, &bytes, &parsed.manifest, contract);
				}
				Ok(_) => {
					self.state.candidate = None;
					self.clear_index_etag();
				}
				Err(error) => {
					self.recovery = Some(format!("staged release rejected: {error}"));
					self.reject_release(candidate_id.to_owned());
				}
			}
		}
	}

	fn release_directory(&self, id: &str) -> Result<PathBuf, CodePushError> {
		if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
			return Err(activation("invalid installed release identifier"));
		}

		Ok(self.directory.join("releases").join(id))
	}

	fn release_stamps(
		&self,
		id: &str,
	) -> Result<Option<(FileStamp, FileStamp, Option<FileStamp>)>, CodePushError> {
		let directory = self.release_directory(id)?;
		let Ok(lkb_stamp) = FileStamp::from_path(&directory.join("release.lkb")) else {
			return Ok(None);
		};
		let Ok(sig_stamp) = FileStamp::from_path(&directory.join("release.sig")) else {
			return Ok(None);
		};
		let approvals_stamp = if self.provenance.is_some() {
			let Ok(stamp) = FileStamp::from_path(&directory.join(APPROVALS_FILE)) else {
				return Ok(None);
			};
			Some(stamp)
		} else {
			None
		};

		if lkb_stamp.modified.is_none()
			|| sig_stamp.modified.is_none()
			|| approvals_stamp.is_some_and(|stamp| stamp.modified.is_none())
		{
			return Ok(None);
		}

		Ok(Some((lkb_stamp, sig_stamp, approvals_stamp)))
	}

	fn cache_verified_release(
		&mut self,
		id: &str,
		bytes: &[u8],
		manifest: &BundleManifest,
		contract: ContractCompatibility,
	) {
		if let Ok(Some((lkb_stamp, sig_stamp, approvals_stamp))) = self.release_stamps(id) {
			self.verified_cache.insert(
				id.to_owned(),
				CachedRelease {
					lkb_stamp,
					sig_stamp,
					approvals_stamp,
					info: VerifiedReleaseInfo {
						manifest: manifest.clone(),
						contract,
						container_hash: hash_bytes(bytes),
					},
				},
			);
		}
	}

	fn cached_poll_info(&self, id: &str) -> Result<Option<VerifiedReleaseInfo>, CodePushError> {
		let Some(cached) = self.verified_cache.get(id) else {
			return Ok(None);
		};
		let Some((lkb_stamp, sig_stamp, approvals_stamp)) = self.release_stamps(id)? else {
			return Ok(None);
		};

		if cached.lkb_stamp == lkb_stamp
			&& cached.sig_stamp == sig_stamp
			&& cached.approvals_stamp == approvals_stamp
		{
			return Ok(Some(cached.info.clone()));
		}

		Ok(None)
	}

	/// Returns verified release metadata for update polling, reusing the
	/// cached result when the on-disk `(len, mtime)` stamps match the last
	/// verification so unchanged bundles are not re-gunzipped on every poll.
	fn load_poll_info(&mut self, id: Option<&str>) -> Result<VerifiedReleaseInfo, CodePushError> {
		let Some(id) = id else {
			return Ok(self.embedded_info.clone());
		};

		if let Some(info) = self.cached_poll_info(id)? {
			return Ok(info);
		}

		let (bytes, parsed, contract) = self.load(Some(id))?;
		self.cache_verified_release(id, &bytes, &parsed.manifest, contract);
		Ok(VerifiedReleaseInfo {
			manifest: parsed.manifest,
			contract,
			container_hash: hash_bytes(&bytes),
		})
	}

	fn load(
		&self,
		id: Option<&str>,
	) -> Result<(Vec<u8>, Container, ContractCompatibility), CodePushError> {
		#[cfg(test)]
		self.load_count
			.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

		let Some(id) = id else {
			return Ok((
				self.embedded.clone(),
				self.embedded_verified.0.clone(),
				self.embedded_verified.1,
			));
		};
		let directory = self.release_directory(id)?;
		let bytes = fs::read(directory.join("release.lkb"))?;
		let sig_bytes = fs::read(directory.join("release.sig"))?;
		let approvals_bytes = if self.provenance.is_some() {
			Some(read_bounded(
				&directory.join(APPROVALS_FILE),
				MAX_APPROVALS_BYTES,
			)?)
		} else {
			None
		};

		let container_sha256 = hash_bytes(&bytes);
		let signature_sha256 = hash_bytes(&sig_bytes);
		let approvals_sha256 = approvals_bytes.as_deref().map(hash_bytes);

		if let Ok(cache) = self.loaded_cache.lock()
			&& let Some(cached) = cache.get(id)
			&& cached.container_sha256 == container_sha256
			&& cached.signature_sha256 == signature_sha256
			&& cached.approvals_sha256 == approvals_sha256
		{
			return Ok((bytes, cached.container.clone(), cached.contract));
		}

		let validated = validate_container(&bytes, &self.config)?;
		let parsed = validated.container;
		let contract = validated.contract;
		let signature: ReleaseSignature = serde_json::from_slice(&sig_bytes)?;
		self.keys
			.as_ref()
			.ok_or_else(|| activation("installed release has no trusted key"))?
			.verify(&parsed.manifest, Some(&signature))?;

		if parsed.manifest.bundle_hash() != id {
			return Err(activation(
				"installed release identifier does not match signed container",
			));
		}

		if let (Some(policy), Some(raw_approvals)) = (&self.provenance, approvals_bytes.as_deref())
		{
			let approvals = ReleaseApprovals::from_slice(raw_approvals)?;
			policy.verify(&parsed.manifest, &approvals.approvals)?;
		}

		if let Ok(mut cache) = self.loaded_cache.lock() {
			cache.insert(
				id.to_owned(),
				CachedContainer {
					container_sha256,
					signature_sha256,
					approvals_sha256,
					container: parsed.clone(),
					contract,
				},
			);
		}

		Ok((bytes, parsed, contract))
	}

	/// Removes stored releases that can never run again: everything except the
	/// confirmed release and the staged or trying candidate. Callers run it
	/// only when no live rollback still needs the previously confirmed release.
	///
	/// Also removes the temporary files of selector writes a crash
	/// interrupted. This owner is the directory's only writer, so none of
	/// them is still being written.
	fn prune(&mut self) -> Result<(), CodePushError> {
		self.prune_with_report().map(|_| ())
	}

	fn prune_with_report(&mut self) -> Result<CleanupReport, CodePushError> {
		let mut report = CleanupReport::default();

		for entry in fs::read_dir(&self.directory)? {
			let entry = entry?;
			let interrupted = entry.file_name().to_str().is_some_and(is_temporary);

			if interrupted && entry.file_type()?.is_file() {
				let path = entry.path();
				let bytes = dir_size(&path);
				fs::remove_file(&path)?;
				report.removed_temp_files += 1;
				report.bytes_reclaimed = report.bytes_reclaimed.saturating_add(bytes);
			}
		}

		let keep = [
			self.state.confirmed.as_deref(),
			self.state.candidate.as_ref().map(Candidate::release),
		];

		for entry in fs::read_dir(self.directory.join("releases"))? {
			let entry = entry?;
			let name = entry.file_name();
			let name_str = name.to_str();

			if keep.contains(&name_str) {
				continue;
			}

			let path = entry.path();
			let bytes = dir_size(&path);

			if entry.file_type()?.is_dir() {
				fs::remove_dir_all(&path)?;
				report.removed_releases += 1;
			} else {
				fs::remove_file(&path)?;
				report.removed_temp_files += 1;
			}

			report.bytes_reclaimed = report.bytes_reclaimed.saturating_add(bytes);

			if let (Some(id), Ok(mut cache)) = (name_str, self.loaded_cache.lock()) {
				cache.remove(id);
			}
		}

		self.verified_cache
			.retain(|id, _| keep.contains(&Some(id.as_str())));

		Ok(report)
	}

	/// Raises the floor to `manifest` if it is newer; the floor never falls on
	/// the same store build.
	fn raise_floor(&mut self, manifest: &BundleManifest) -> Result<(), CodePushError> {
		if release_order(manifest) <= self.floor.order() {
			return Ok(());
		}

		let raised = Floor::of(manifest, &self.floor.embedded);
		let previous = std::mem::replace(&mut self.floor, raised);

		if let Err(error) = self.write_floor() {
			self.floor = previous;

			return Err(error);
		}

		self.state.floor = Some(self.floor.clone());
		Ok(())
	}

	fn write_floor(&self) -> Result<(), CodePushError> {
		write_atomically(
			&self.directory.join(FLOOR_FILE),
			&serde_json::to_vec(&self.floor)?,
		)?;
		Ok(())
	}

	fn persist(&self) -> Result<(), CodePushError> {
		write_atomically(
			&self.directory.join("state.json"),
			&serde_json::to_vec(&self.state)?,
		)?;
		Ok(())
	}
}

/// Reads at most `limit + 1` bytes of `path`, so an oversized file is
/// refused by its parser rather than read whole.
fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, CodePushError> {
	use std::io::Read;

	let mut bytes = Vec::new();
	fs::File::open(path)?
		.take(limit.saturating_add(1))
		.read_to_end(&mut bytes)?;
	Ok(bytes)
}

/// The configuration's provenance policy. Approvers are a second trust
/// root, so a key that is also a publisher key, which could approve its own
/// releases, is refused.
fn provenance_policy(
	config: &UpdateConfiguration,
	publishers: Option<&TrustedKeys>,
) -> Result<Option<ProvenancePolicy>, CodePushError> {
	let Some(configuration) = &config.provenance else {
		return Ok(None);
	};
	let policy = ProvenancePolicy::from_configuration(configuration)?;
	let shared = publishers.and_then(|publishers| {
		policy
			.approvers()
			.iter()
			.find(|key| publishers.contains(key))
	});

	if let Some(shared) = shared {
		return Err(CodePushError::InvalidProvenance(format!(
			"{} is both a publisher key and an approver key",
			shared.to_hex()
		)));
	}

	Ok(Some(policy))
}

fn initial_state(embedded: &str) -> State {
	State {
		format: 1,
		embedded: embedded.to_owned(),
		confirmed: None,
		candidate: None,
		generation: 0,
		rejected: Vec::new(),
		launch: None,
		floor: None,
		rollout_hash: None,
		index_etag: None,
		index_etag_scope: None,
	}
}

fn config_etag_scope(config: &UpdateConfiguration) -> String {
	let encoded = serde_json::to_vec(&(
		&config.server,
		&config.app,
		&config.channel,
		&config.public_keys,
		&config.provenance,
	))
	.expect("update configuration scope is serializable");
	hash_bytes(&encoded)
}

fn read_state(directory: &Path) -> Result<(Option<State>, Option<String>), CodePushError> {
	match fs::read(directory.join("state.json")) {
		Ok(bytes) => Ok(match serde_json::from_slice::<State>(&bytes) {
			Ok(state) if state.format == 1 => (Some(state), None),
			parsed => (
				None,
				Some(format!("discarded invalid installed selector: {parsed:?}")),
			),
		}),

		Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((None, None)),
		Err(error) => Err(error.into()),
	}
}

fn read_floor(directory: &Path) -> Result<(Option<Floor>, Option<String>), CodePushError> {
	match fs::read(directory.join(FLOOR_FILE)) {
		Ok(bytes) => Ok(match serde_json::from_slice::<Floor>(&bytes) {
			Ok(floor) if floor.format == 1 => (Some(floor), None),
			parsed => (
				None,
				Some(format!("discarded invalid version floor: {parsed:?}")),
			),
		}),

		Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((None, None)),
		Err(error) => Err(error.into()),
	}
}

fn release_order(manifest: &BundleManifest) -> (&Version, u64) {
	(&manifest.version, manifest.build)
}

fn report(
	status: UpdateStatus,
	manifest: BundleManifest,
	contract: ContractCompatibility,
) -> UpdateReport {
	UpdateReport {
		status,
		version: manifest.version,
		build: manifest.build,
		contract,
	}
}

pub(crate) fn activation(message: impl Into<String>) -> CodePushError {
	CodePushError::Activation(message.into())
}

/// The verified entry module of a trusted store-shipped container, for a host
/// that runs it without the update store: updates are disabled, or the store
/// cannot open. Every file hash is checked and the same size bounds apply.
pub fn entry_module(container: &[u8]) -> Result<Vec<u8>, CodePushError> {
	let parsed = parse_bounded(container)?;
	Ok(entry_of(&parsed)?.to_vec())
}

/// Parses a container after checking its size and declared expansion, so a
/// hostile manifest cannot make the parser allocate past the native bound.
fn parse_bounded(bytes: &[u8]) -> Result<Container, CodePushError> {
	if bytes.len() as u64 > MAX_BUNDLE_BYTES {
		return Err(activation("container exceeds 32 MiB"));
	}

	// Inspect declared expansion before the shared parser allocates file
	// contents.
	let (manifest, _) = crate::manifest::container_manifest(bytes)?;
	let total = manifest
		.files
		.iter()
		.try_fold(0_u64, |sum, file| sum.checked_add(file.size));

	if total.is_none_or(|size| size > MAX_BUNDLE_BYTES) {
		return Err(activation("expanded bundle exceeds 32 MiB"));
	}

	read_container(bytes)
}

/// The bundle's entry module, which must be WebAssembly version 1.
fn entry_of(parsed: &Container) -> Result<&[u8], CodePushError> {
	let entry = parsed
		.files
		.iter()
		.find(|(path, _)| path == &parsed.manifest.entry)
		.ok_or_else(|| activation("bundle entry is missing"))?;

	if !entry.1.starts_with(b"\0asm\x01\0\0\0") {
		return Err(activation(
			"bundle entry is not a WebAssembly version 1 module",
		));
	}

	Ok(&entry.1)
}

/// A container that passed its target and native contract checks.
struct ValidatedBundle {
	container: Container,
	contract: ContractCompatibility,
}

fn validate_container(
	bytes: &[u8],
	config: &UpdateConfiguration,
) -> Result<ValidatedBundle, CodePushError> {
	config.runtime.validate_host()?;
	let parsed = parse_bounded(bytes)?;
	validate_parsed_container(parsed, config)
}

fn validate_parsed_container(
	parsed: Container,
	config: &UpdateConfiguration,
) -> Result<ValidatedBundle, CodePushError> {
	config.runtime.validate_host()?;
	config.verify_target(&parsed.manifest)?;

	let descriptor = parsed
		.files
		.iter()
		.find(|(path, _)| path == "runtime.json")
		.ok_or_else(|| activation("native bundle is missing runtime.json"))?;
	let runtime: RuntimeContract = serde_json::from_slice(&descriptor.1)?;

	// The guest's requirements are signed with the bundle. The host
	// descriptor comes only from this store build's configuration; any
	// capability fields in the downloaded descriptor are rejected.
	let contract = config.verify_guest(&runtime)?;
	entry_of(&parsed)?;
	Ok(ValidatedBundle {
		container: parsed,
		contract,
	})
}

/// Blocking HTTP transport with no redirects and bodies capped at
/// [`MAX_BUNDLE_BYTES`]. Connecting has 15 s and the response head 30 s; a
/// whole request, body included, has 10 minutes. A 404 is
/// [`CodePushError::NotFound`], which a static registry uses for "no release
/// yet". HTTPS is required unless development opts in.
///
/// Reuses a pooled `ureq::Agent` across requests, negotiates `gzip` transfer
/// compression with bounded decompression, and supports conditional
/// `If-None-Match` / `304 Not Modified` polling.
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub struct HttpTransport {
	agent: ureq::Agent,
	allow_http: bool,
}

#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
impl HttpTransport {
	/// Builds a transport for a serialized background worker.
	pub fn new(allow_http: bool) -> Self {
		let config = ureq::Agent::config_builder()
			.max_redirects(0)
			// Status codes are classified below: a 404 is how a static registry
			// says a channel has no release (or a delta does not exist).
			.http_status_as_error(false)
			// Reuse TCP and TLS sessions across repeated polls and downloads.
			.max_idle_connections_per_host(4)
			// Fail fast on an unreachable registry, but give a large bundle on a
			// slow link time to arrive. The overall bound keeps the worker free
			// for the next request.
			.timeout_connect(Some(std::time::Duration::from_secs(15)))
			.timeout_recv_response(Some(std::time::Duration::from_secs(30)))
			.timeout_global(Some(std::time::Duration::from_mins(10)))
			.build();
		Self {
			agent: config.into(),
			allow_http,
		}
	}
}

#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
impl Transport for HttpTransport {
	fn fetch(&mut self, url: &str) -> Result<Vec<u8>, CodePushError> {
		self.fetch_within(url, MAX_BUNDLE_BYTES)
	}

	fn fetch_within(&mut self, url: &str, max_bytes: u64) -> Result<Vec<u8>, CodePushError> {
		match self.fetch_if_modified(url, max_bytes, None)? {
			crate::FetchOutcome::Modified { body, .. } => Ok(body),
			crate::FetchOutcome::NotModified => Err(CodePushError::Transport(
				"HTTP 304 Not Modified without If-None-Match".to_owned(),
			)),
		}
	}

	fn fetch_if_modified(
		&mut self,
		url: &str,
		max_bytes: u64,
		if_none_match: Option<&str>,
	) -> Result<crate::FetchOutcome, CodePushError> {
		let secure = url.starts_with("https://");
		let development = self.allow_http && url.starts_with("http://");

		if !(secure || development) {
			return Err(CodePushError::Transport(
				"HTTPS is required; enable allow_http only for development".to_owned(),
			));
		}

		let mut request = self
			.agent
			.get(url)
			.header(ureq::http::header::ACCEPT_ENCODING, "gzip");

		if let Some(etag) = if_none_match {
			request = request.header(ureq::http::header::IF_NONE_MATCH, etag);
		}

		let mut response = request
			.call()
			.map_err(|error| CodePushError::Transport(error.to_string()))?;

		let status = response.status();

		if status == ureq::http::StatusCode::NOT_MODIFIED {
			return Ok(crate::FetchOutcome::NotModified);
		}

		if status == ureq::http::StatusCode::NOT_FOUND {
			return Err(CodePushError::NotFound(url.to_owned()));
		}

		if !status.is_success() {
			return Err(CodePushError::Transport(format!("HTTP {status}")));
		}

		let etag = response
			.headers()
			.get(ureq::http::header::ETAG)
			.and_then(|value| value.to_str().ok())
			.map(str::trim)
			.filter(|value| !value.is_empty())
			.map(str::to_owned);

		let content_encoding = response
			.headers()
			.get(ureq::http::header::CONTENT_ENCODING)
			.and_then(|value| value.to_str().ok())
			.map(|value| value.trim().to_ascii_lowercase());

		let limit = max_bytes.min(MAX_BUNDLE_BYTES);
		let body = read_http_body(&mut response, content_encoding.as_deref(), limit)?;

		Ok(crate::FetchOutcome::Modified { body, etag })
	}
}

#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
fn read_http_body(
	response: &mut ureq::http::Response<ureq::Body>,
	content_encoding: Option<&str>,
	limit: u64,
) -> Result<Vec<u8>, CodePushError> {
	use std::io::Read as _;

	match content_encoding {
		None | Some("" | "identity") => response
			.body_mut()
			.with_config()
			.limit(limit)
			.read_to_vec()
			.map_err(|error| CodePushError::Transport(error.to_string())),
		Some("gzip" | "x-gzip") => {
			// Bound both compressed wire bytes (with headroom for worst-case
			// gzip framing on incompressible data) and decompressed output so
			// a gzip bomb cannot exhaust bandwidth or memory.
			let wire_limit = limit.saturating_add(limit / 1024).saturating_add(1024);
			let probe = limit.saturating_add(1);
			let wire = response.body_mut().with_config().limit(wire_limit).reader();
			let mut decoder = flate2::read::GzDecoder::new(wire).take(probe);
			let mut out = Vec::new();
			decoder.read_to_end(&mut out).map_err(|error| {
				CodePushError::Transport(format!("gzip decode failed: {error}"))
			})?;

			if out.len() as u64 > limit {
				return Err(CodePushError::Transport(format!(
					"decompressed response exceeds {limit} byte limit"
				)));
			}

			// Consume any trailing chunked-transfer terminator so `ureq` can
			// return the connection to its keep-alive pool.
			let mut trailing = decoder.into_inner().into_inner().take(64);
			let _ = std::io::copy(&mut trailing, &mut std::io::sink());
			Ok(out)
		}
		Some(other) => Err(CodePushError::Transport(format!(
			"unsupported Content-Encoding {other:?}"
		))),
	}
}

#[cfg(test)]
mod tests {
	use std::sync::atomic::Ordering;

	use super::*;
	use crate::ChannelIndex;
	use crate::ReleaseSigningKey;
	use crate::bundle_directory_as;
	use crate::layout::INDEX_FORMAT_VERSION;

	const BASELINE_WASM: &[u8] = b"\0asm\x01\0\0\0";
	const NEXT_WASM: &[u8] = b"\0asm\x01\0\0\0\0\x03\x01v2";

	fn test_contract() -> RuntimeContract {
		RuntimeContract {
			abi: 1,
			shell: "cache-shell-v1".to_owned(),
			plugins: Vec::new(),
			format_version: None,
			requirements: None,
			host: None,
		}
	}

	fn make_bundle(build: u64, wasm: &[u8]) -> Vec<u8> {
		let temp = tempfile::tempdir().expect("tempdir");
		let source = temp.path().join("src");
		let output = temp.path().join("app.lkb");
		fs::create_dir(&source).expect("src");
		fs::write(source.join("app.wasm"), wasm).expect("wasm");
		fs::write(
			source.join("runtime.json"),
			serde_json::to_vec(&test_contract()).expect("runtime"),
		)
		.expect("runtime");
		bundle_directory_as(
			&source,
			&output,
			"app",
			"production",
			Version::new(1, 0, 0),
			build,
		)
		.expect("bundle");
		fs::read(output).expect("read bundle")
	}

	#[test]
	fn polling_reuses_verified_bundle_cache_until_files_change_or_launch() {
		struct StaticIndex {
			index_bytes: Vec<u8>,
			container: Vec<u8>,
		}

		impl Transport for StaticIndex {
			fn fetch(&mut self, url: &str) -> Result<Vec<u8>, CodePushError> {
				if url.ends_with("/index.json") {
					return Ok(self.index_bytes.clone());
				}

				if url.contains("/deltas/") {
					return Err(CodePushError::NotFound(url.to_owned()));
				}

				Ok(self.container.clone())
			}
		}

		let signer = ReleaseSigningKey::from_seed(&[0x55; 32]);
		let baseline = make_bundle(0, BASELINE_WASM);
		let v1 = make_bundle(1, NEXT_WASM);
		let parsed_v1 = read_container(&v1).expect("parse v1");
		let index = ChannelIndex {
			format_version: INDEX_FORMAT_VERSION,
			signature: Some(signer.sign(&parsed_v1.manifest)),
			manifest: parsed_v1.manifest.clone(),
		};
		let mut transport = StaticIndex {
			index_bytes: serde_json::to_vec(&index).expect("index json"),
			container: v1,
		};

		let dir = tempfile::tempdir().expect("installed dir");
		let config = UpdateConfiguration {
			enabled: true,
			app: "app".to_owned(),
			channel: "production".to_owned(),
			track: None,
			server: "https://updates.example".to_owned(),
			public_keys: vec![signer.public_key().to_hex()],
			runtime: test_contract(),
			allow_http: false,
			provenance: None,
			activation: None,
		};

		let mut installed = InstalledBundles::open(dir.path(), &baseline, config).expect("open");
		assert_eq!(
			installed.sync_with(&mut transport).expect("stage").status,
			UpdateStatus::Staged
		);
		let launch = installed.launch().expect("launch");
		installed
			.confirm(&launch.metadata.receipt)
			.expect("confirm");

		// Confirming v1 leaves its verified stamp cached; repeated polls do not
		// call `load()` (no re-gunzip or SHA-256 of the installed `.lkb`).
		let loads_before_polls = installed.load_count.load(Ordering::Relaxed);
		for _ in 0..3 {
			let report = installed.sync_with(&mut transport).expect("poll");
			assert_eq!(report.status, UpdateStatus::Current);
		}
		assert_eq!(
			installed.load_count.load(Ordering::Relaxed),
			loads_before_polls,
			"repeated polls must reuse cached verified metadata when file stamps are unchanged"
		);

		// Activation (`launch`) always re-verifies from disk.
		let relaunch = installed.launch().expect("relaunch");
		assert_eq!(relaunch.wasm, NEXT_WASM);
		assert!(
			installed.load_count.load(Ordering::Relaxed) > loads_before_polls,
			"launch must always perform full disk verification"
		);

		// Tampering with the installed `.lkb` (changing its size/mtime) misses
		// the poll cache and fails closed instead of trusting stale metadata.
		let v1_id = parsed_v1.manifest.bundle_hash();
		fs::write(
			dir.path().join("releases").join(v1_id).join("release.lkb"),
			b"corrupted",
		)
		.expect("tamper");
		assert!(installed.sync_with(&mut transport).is_err());
	}
}
