//! Signed desktop release feed, `SemVer` 2.0.0 comparison, staged rollout
//! gating, streaming SHA-256 & Ed25519 verification, binary delta descriptors,
//! and [`FeedBackend`] for [`crate::Updater`].
//!
//! Desktop apps ship native executables/bundles via signed update manifests
//! (hosted by LeptosKit Cloud or any self-hosted server/CDN). [`FeedBackend`]
//! enforces HTTPS URLs (unless explicitly configured for local development),
//! channel policies, `SemVer` 2.0.0 ordering, rollout eligibility, per-OS signing
//! policies (required on macOS & Windows by default; optional on Linux), and
//! SHA-256 + Ed25519 verification before staging an update.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::Deserialize;
use serde::Serialize;

use crate::Backend;
use crate::Error;
use crate::Status;
use crate::signing::PlatformSigningPolicy;
use crate::signing::SignedReleaseManifest;
use crate::signing::SigningPolicy;
pub use crate::signing::sha256_hex;

/// Release stream a desktop app subscribes to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum UpdateChannel {
	/// Production stable channel.
	Stable,
	/// Pre-release beta channel.
	Beta,
	/// Nightly / canary channel.
	Canary,
	/// Custom channel name (ASCII letters, digits, `-`, `_`).
	Custom(String),
}

impl UpdateChannel {
	/// Parses a channel name (`"stable"`, `"beta"`, `"canary"`, or custom).
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] if the channel name is empty,
	/// longer than 64 bytes, or contains invalid characters.
	pub fn parse(name: &str) -> Result<Self, Error> {
		let trimmed = name.trim();

		if trimmed.is_empty() || trimmed.len() > 64 {
			return Err(Error::InvalidArgument);
		}

		if !trimmed
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
		{
			return Err(Error::InvalidArgument);
		}
		Ok(match trimmed {
			"stable" => Self::Stable,
			"beta" => Self::Beta,
			"canary" => Self::Canary,
			other => Self::Custom(other.to_owned()),
		})
	}

	/// Wire/feed string representation.
	#[must_use]
	pub fn as_str(&self) -> &str {
		match self {
			Self::Stable => "stable",
			Self::Beta => "beta",
			Self::Canary => "canary",
			Self::Custom(name) => name,
		}
	}
}

impl From<UpdateChannel> for String {
	fn from(channel: UpdateChannel) -> Self {
		channel.as_str().to_owned()
	}
}

impl TryFrom<String> for UpdateChannel {
	type Error = Error;

	fn try_from(value: String) -> Result<Self, Self::Error> {
		Self::parse(&value)
	}
}

/// Desktop target architecture key in a [`ReleaseManifest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum TargetPlatformId {
	/// Apple Silicon macOS (`aarch64-apple-darwin`).
	#[serde(rename = "macos-aarch64")]
	MacosAarch64,
	/// Intel macOS (`x86_64-apple-darwin`).
	#[serde(rename = "macos-x86_64")]
	MacosX86_64,
	/// Universal macOS bundle (`universal-apple-darwin`).
	#[serde(rename = "macos-universal")]
	MacosUniversal,
	/// 64-bit x86 Windows (`x86_64-pc-windows-msvc`).
	#[serde(rename = "windows-x86_64")]
	WindowsX86_64,
	/// 64-bit ARM Windows (`aarch64-pc-windows-msvc`).
	#[serde(rename = "windows-aarch64")]
	WindowsAarch64,
	/// 64-bit x86 Linux (`x86_64-unknown-linux-gnu`).
	#[serde(rename = "linux-x86_64")]
	LinuxX86_64,
	/// 64-bit ARM Linux (`aarch64-unknown-linux-gnu`).
	#[serde(rename = "linux-aarch64")]
	LinuxAarch64,
}

impl TargetPlatformId {
	/// Canonical feed key name.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::MacosAarch64 => "macos-aarch64",
			Self::MacosX86_64 => "macos-x86_64",
			Self::MacosUniversal => "macos-universal",
			Self::WindowsX86_64 => "windows-x86_64",
			Self::WindowsAarch64 => "windows-aarch64",
			Self::LinuxX86_64 => "linux-x86_64",
			Self::LinuxAarch64 => "linux-aarch64",
		}
	}

	/// Parses a canonical target platform key.
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] if the key is unrecognized.
	pub fn parse(name: &str) -> Result<Self, Error> {
		match name.trim() {
			"macos-aarch64" => Ok(Self::MacosAarch64),
			"macos-x86_64" => Ok(Self::MacosX86_64),
			"macos-universal" => Ok(Self::MacosUniversal),
			"windows-x86_64" => Ok(Self::WindowsX86_64),
			"windows-aarch64" => Ok(Self::WindowsAarch64),
			"linux-x86_64" => Ok(Self::LinuxX86_64),
			"linux-aarch64" => Ok(Self::LinuxAarch64),
			_ => Err(Error::InvalidArgument),
		}
	}

	/// Operating system family (`"macos"`, `"windows"`, or `"linux"`).
	#[must_use]
	pub const fn os(self) -> &'static str {
		match self {
			Self::MacosAarch64 | Self::MacosX86_64 | Self::MacosUniversal => "macos",
			Self::WindowsX86_64 | Self::WindowsAarch64 => "windows",
			Self::LinuxX86_64 | Self::LinuxAarch64 => "linux",
		}
	}

	/// Current compile-time desktop target, or `None` on non-desktop hosts.
	#[must_use]
	pub const fn current() -> Option<Self> {
		#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
		{
			Some(Self::MacosAarch64)
		}
		#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
		{
			Some(Self::MacosX86_64)
		}
		#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
		{
			Some(Self::WindowsX86_64)
		}
		#[cfg(all(target_os = "windows", target_arch = "aarch64"))]
		{
			Some(Self::WindowsAarch64)
		}
		#[cfg(all(target_os = "linux", not(target_env = "ohos"), target_arch = "x86_64"))]
		{
			Some(Self::LinuxX86_64)
		}
		#[cfg(all(target_os = "linux", not(target_env = "ohos"), target_arch = "aarch64"))]
		{
			Some(Self::LinuxAarch64)
		}
		#[cfg(not(any(
			all(target_os = "macos", target_arch = "aarch64"),
			all(target_os = "macos", target_arch = "x86_64"),
			all(target_os = "windows", target_arch = "x86_64"),
			all(target_os = "windows", target_arch = "aarch64"),
			all(target_os = "linux", not(target_env = "ohos"), target_arch = "x86_64"),
			all(target_os = "linux", not(target_env = "ohos"), target_arch = "aarch64"),
		)))]
		{
			None
		}
	}
}

/// Package/installer format of a downloadable native desktop artifact.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactFormat {
	/// Standalone executable binary (Linux ELF / Windows `.exe`).
	#[default]
	Binary,
	/// Gzipped tar archive containing an executable or macOS `.app` bundle.
	TarGz,
	/// Zipped macOS `.app` bundle or portable Windows archive.
	Zip,
	/// macOS disk image (`.dmg`).
	Dmg,
	/// Windows executable binary (`.exe`).
	Exe,
	/// Windows MSI installer.
	Msi,
	/// Windows MSIX package.
	Msix,
	/// Linux portable `AppImage`.
	AppImage,
	/// Debian/Ubuntu package (`.deb`).
	Deb,
	/// RPM package (`.rpm`).
	Rpm,
}

impl ArtifactFormat {
	/// Infers the format from a filename or URL path extension.
	#[must_use]
	pub fn infer_from_name(name: &str) -> Self {
		let lower = name.to_ascii_lowercase();

		if lower.ends_with(".tar.gz") {
			return Self::TarGz;
		}

		let ext = std::path::Path::new(&lower)
			.extension()
			.and_then(|e| e.to_str());

		match ext {
			Some("tgz") => Self::TarGz,
			Some("zip") => Self::Zip,
			Some("dmg") => Self::Dmg,
			Some("exe") => Self::Exe,
			Some("msi") => Self::Msi,
			Some("msix") => Self::Msix,
			Some("appimage") => Self::AppImage,
			Some("deb") => Self::Deb,
			Some("rpm") => Self::Rpm,
			_ => Self::Binary,
		}
	}
}

/// Parsed semantic version (`MAJOR.MINOR.PATCH[-PRERELEASE]`) with full
/// `SemVer` 2.0.0 numeric pre-release ordering (`beta.2 < beta.10`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
	/// Major version number.
	pub major: u64,
	/// Minor version number.
	pub minor: u64,
	/// Patch version number.
	pub patch: u64,
	/// Optional pre-release label (for example `"beta.1"`).
	pub pre: Option<String>,
	parsed: semver::Version,
}

impl SemVer {
	/// Parses a `MAJOR.MINOR.PATCH[-PRE][+BUILD]` string (ignoring build
	/// metadata per `SemVer` 2.0.0 precedence).
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] when the string is not valid
	/// `SemVer`.
	pub fn parse(input: &str) -> Result<Self, Error> {
		let trimmed = input.trim();
		let normalized = trimmed.strip_prefix('v').unwrap_or(trimmed);
		let mut parsed = semver::Version::parse(normalized).map_err(|_| Error::InvalidArgument)?;
		// Build metadata has no precedence in SemVer 2.0.0.
		parsed.build = semver::BuildMetadata::EMPTY;
		let pre = (!parsed.pre.is_empty()).then(|| parsed.pre.to_string());
		Ok(Self {
			major: parsed.major,
			minor: parsed.minor,
			patch: parsed.patch,
			pre,
			parsed,
		})
	}

	/// True when this version carries a pre-release tag.
	#[must_use]
	pub const fn is_prerelease(&self) -> bool {
		self.pre.is_some()
	}
}

impl Ord for SemVer {
	fn cmp(&self, other: &Self) -> Ordering {
		self.parsed.cmp(&other.parsed)
	}
}

impl PartialOrd for SemVer {
	fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
		Some(self.cmp(other))
	}
}

/// Returns `true` when `candidate` is strictly newer than `current`.
///
/// # Errors
///
/// Returns [`Error::InvalidArgument`] if either string is not valid `SemVer`.
pub fn is_newer_version(current: &str, candidate: &str) -> Result<bool, Error> {
	Ok(SemVer::parse(candidate)? > SemVer::parse(current)?)
}

/// Compact `LKD2` binary delta patch from a known base artifact SHA-256 to a
/// newer [`PlatformArtifact`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeltaArtifact {
	/// Lowercase hex SHA-256 digest of the installed base artifact this patch
	/// applies to.
	pub base_sha256: String,
	/// HTTPS URL (or development HTTP URL) for the `.lkdelta` patch.
	pub url: String,
	/// Lowercase hex SHA-256 digest of the `.lkdelta` file itself.
	pub sha256_hex: String,
	/// Byte length of the `.lkdelta` file.
	pub size_bytes: u64,
	/// Optional detached Ed25519 signature over the delta SHA-256 digest.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub signature: Option<String>,
}

impl DeltaArtifact {
	/// Validates the delta URL, hashes, and non-zero byte length.
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] if any field is malformed.
	pub fn validate_with_http(&self, allow_http: bool) -> Result<(), Error> {
		validate_url(&self.url, allow_http)?;
		validate_sha256_hex(&self.base_sha256)?;
		validate_sha256_hex(&self.sha256_hex)?;

		if self.size_bytes == 0 {
			return Err(Error::InvalidArgument);
		}

		Ok(())
	}
}

/// One downloadable platform installer / archive in a [`ReleaseManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformArtifact {
	/// Download HTTPS URL (or HTTP when explicitly permitted in development).
	pub url: String,
	/// Expected lowercase hex SHA-256 digest (64 hex characters).
	pub sha256_hex: String,
	/// Expected size in bytes (must be positive).
	pub size_bytes: u64,
	/// Optional detached cryptographic signature (Ed25519 hex/base64 over SHA-256).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub signature: Option<String>,
	/// Artifact packaging format (inferred from URL/filename if omitted).
	#[serde(default)]
	pub format: ArtifactFormat,
	/// Suggested local filename for staging.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub filename: Option<String>,
	/// Indicates whether the binary/bundle carries an OS-native code signature
	/// (Apple Developer ID / notarization on macOS, Authenticode on Windows).
	#[serde(default)]
	pub os_signed: bool,
	/// Optional `LKD2` binary delta patches keyed by installed base SHA-256.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub deltas: Vec<DeltaArtifact>,
}

impl PlatformArtifact {
	/// Constructs a [`PlatformArtifact`] with sensible defaults, inferring
	/// [`ArtifactFormat`] from `url`.
	#[must_use]
	pub fn new(url: impl Into<String>, sha256_hex: impl Into<String>, size_bytes: u64) -> Self {
		let url = url.into();
		let format = ArtifactFormat::infer_from_name(&url);
		Self {
			url,
			sha256_hex: sha256_hex.into(),
			size_bytes,
			signature: None,
			format,
			filename: None,
			os_signed: false,
			deltas: Vec::new(),
		}
	}

	/// Attaches an Ed25519 detached signature.
	#[must_use]
	pub fn with_signature(mut self, signature: impl Into<String>) -> Self {
		self.signature = Some(signature.into());
		self
	}

	/// Finds a binary delta patch matching the currently installed artifact's
	/// SHA-256 digest.
	#[must_use]
	pub fn delta_for_base(&self, base_sha256: &str) -> Option<&DeltaArtifact> {
		self.deltas
			.iter()
			.find(|delta| delta.base_sha256.eq_ignore_ascii_case(base_sha256))
	}

	/// Validates HTTPS URL, 64-char hex SHA-256, non-zero size, and all deltas.
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] if any field is malformed.
	pub fn validate(&self) -> Result<(), Error> {
		self.validate_with_http(false)
	}

	/// Validates the artifact, optionally permitting cleartext HTTP for local
	/// development/testing.
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] if any field is malformed.
	pub fn validate_with_http(&self, allow_http: bool) -> Result<(), Error> {
		validate_url(&self.url, allow_http)?;
		validate_sha256_hex(&self.sha256_hex)?;

		if self.size_bytes == 0 {
			return Err(Error::InvalidArgument);
		}

		for delta in &self.deltas {
			delta.validate_with_http(allow_http)?;
		}

		Ok(())
	}
}

/// Signed desktop release manifest returned by an update server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifest {
	/// Release `SemVer` string (e.g. `"2.1.0"`).
	pub version: String,
	/// Target release channel.
	pub channel: UpdateChannel,
	/// Optional human-readable release notes (multi-line Markdown/text allowed).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub notes: Option<String>,
	/// Whether the host should force-download and apply/restart at runtime.
	#[serde(default)]
	pub mandatory: bool,
	/// Optional minimum supported version: any client below this version treats
	/// this update as mandatory automatically.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub minimum_version: Option<String>,
	/// Optional staged rollout percentage (`0..=100`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub rollout_percent: Option<u8>,
	/// Optional Unix timestamp when this release was published.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub published_unix: Option<u64>,
	/// Per-architecture artifacts.
	pub artifacts: BTreeMap<TargetPlatformId, PlatformArtifact>,
}

impl ReleaseManifest {
	/// Validates version format, rollout percentage, and every artifact
	/// (enforcing HTTPS URLs).
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] on invalid fields.
	pub fn validate(&self) -> Result<(), Error> {
		self.validate_with_http(false)
	}

	/// Validates version format, minimum version, rollout percentage, and every
	/// artifact, optionally allowing HTTP URLs for local development.
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] on invalid fields.
	pub fn validate_with_http(&self, allow_http: bool) -> Result<(), Error> {
		let _ = SemVer::parse(&self.version)?;

		if let Some(min) = &self.minimum_version {
			let _ = SemVer::parse(min)?;
		}

		if let Some(percent) = self.rollout_percent
			&& percent > 100
		{
			return Err(Error::InvalidArgument);
		}

		if self.artifacts.is_empty() {
			return Err(Error::InvalidArgument);
		}

		for artifact in self.artifacts.values() {
			artifact.validate_with_http(allow_http)?;
		}

		Ok(())
	}

	/// Looks up the best artifact for `target` (falling back to
	/// [`TargetPlatformId::MacosUniversal`] on macOS targets).
	#[must_use]
	pub fn artifact_for(&self, target: TargetPlatformId) -> Option<&PlatformArtifact> {
		self.artifacts.get(&target).or_else(|| {
			matches!(
				target,
				TargetPlatformId::MacosAarch64 | TargetPlatformId::MacosX86_64
			)
			.then(|| self.artifacts.get(&TargetPlatformId::MacosUniversal))
			.flatten()
		})
	}

	/// Checks whether a machine in deterministic bucket `0..100` is eligible
	/// for this release's staged rollout.
	#[must_use]
	pub fn is_eligible_for_rollout(&self, machine_bucket: u8) -> bool {
		let rollout = self.rollout_percent.unwrap_or(100);
		machine_bucket < rollout
	}

	/// Returns `true` when this update must be forced (either because
	/// `manifest.mandatory` is true or `current_version < minimum_version`).
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] if `current_version` or
	/// `minimum_version` is not valid `SemVer`.
	pub fn is_mandatory_for(&self, current_version: &str) -> Result<bool, Error> {
		if self.mandatory {
			return Ok(true);
		}

		if let Some(min) = &self.minimum_version {
			return Ok(SemVer::parse(current_version)? < SemVer::parse(min)?);
		}

		Ok(false)
	}
}

/// How the host handles discovered native updates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateMode {
	/// Notify the user ("This app is ready to update") and wait for explicit
	/// approval to download/restart (mandatory releases still force-update).
	#[default]
	Prompt,
	/// Download silently in the background, replace the binary/bundle
	/// atomically, and restart the app at runtime.
	ForceBackground,
	/// Download silently in the background and install cleanly when the user
	/// quits the app.
	InstallOnQuit,
}

/// Host auto-update policy (mirrors and extends Electron `autoUpdater` settings).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)]
pub struct UpdatePolicy {
	/// Release channel to follow.
	pub channel: UpdateChannel,
	/// Update interaction mode (`Prompt`, `ForceBackground`, or `InstallOnQuit`).
	pub mode: UpdateMode,
	/// Optional automatic background check interval in seconds.
	pub auto_check_interval_secs: Option<u64>,
	/// Automatically download once a newer release is discovered.
	pub auto_download: bool,
	/// Apply a staged update automatically when the user quits the app.
	pub install_on_quit: bool,
	/// Allow pre-release versions (`1.2.0-beta.1`) on the subscribed channel.
	pub allow_prerelease: bool,
	/// Legacy global signature flag; combined with [`Self::signing`] per OS.
	/// When `signing` is customized, per-OS signing policy takes precedence.
	pub require_signature: bool,
	/// Per-OS signing policy (defaults to required on macOS & Windows, optional
	/// on Linux).
	pub signing: SigningPolicy,
	/// Explicit development-only permission to allow cleartext `http://` feeds.
	pub allow_http: bool,
}

impl Default for UpdatePolicy {
	fn default() -> Self {
		Self {
			channel: UpdateChannel::Stable,
			mode: UpdateMode::Prompt,
			auto_check_interval_secs: Some(3600),
			auto_download: false,
			install_on_quit: true,
			allow_prerelease: false,
			require_signature: true,
			signing: SigningPolicy::default(),
			allow_http: false,
		}
	}
}

impl UpdatePolicy {
	/// Effective signing policy for `target`, honoring both per-OS
	/// [`Self::signing`] and explicit `require_signature = false` overrides.
	#[must_use]
	pub fn signing_policy_for(&self, target: TargetPlatformId) -> PlatformSigningPolicy {
		if !self.require_signature {
			return PlatformSigningPolicy::Optional;
		}

		self.signing.for_target(target)
	}
}

/// Verifies downloaded artifact hashes and signatures before staging.
pub trait IntegrityVerifier: Send {
	/// Verifies the artifact's SHA-256 digest matches `expected_hex`.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] on digest mismatch.
	fn verify_sha256(&self, payload: &[u8], expected_hex: &str) -> Result<(), Error> {
		let actual = sha256_hex(payload);

		if actual.eq_ignore_ascii_case(expected_hex) {
			Ok(())
		} else {
			Err(Error::Native("SHA-256 digest mismatch".into()))
		}
	}

	/// Verifies the detached signature over `payload`.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] or [`Error::Unavailable`] when the signature
	/// cannot be verified.
	fn verify_signature(&self, payload: &[u8], signature: &str) -> Result<(), Error>;

	/// Verifies a detached signature over an already-computed SHA-256 hex
	/// digest (used by streaming disk downloads so 100+ MiB installers never
	/// need to be loaded into RAM).
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] or [`Error::Unavailable`] on failure.
	fn verify_digest_signature(&self, sha256_hex: &str, signature: &str) -> Result<(), Error> {
		self.verify_signature(sha256_hex.as_bytes(), signature)
	}

	/// Verifies a [`SignedReleaseManifest`] envelope according to `policy`.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] when a required manifest signature is missing
	/// or invalid.
	fn verify_manifest(
		&self,
		signed: &SignedReleaseManifest,
		policy: PlatformSigningPolicy,
	) -> Result<(), Error> {
		match (signed.signature.as_deref(), policy) {
			(Some(sig), _) => {
				let bytes = crate::signing::canonical_manifest_bytes(&signed.manifest)?;
				self.verify_signature(&bytes, sig)
			}
			(None, PlatformSigningPolicy::Optional) => Ok(()),
			(None, PlatformSigningPolicy::Required) => Err(Error::Native(
				"release manifest is missing required signature".into(),
			)),
		}
	}
}

/// Default SHA-256 verifier. Rejects signature checks unless a host supplies a
/// real verifier (such as [`crate::signing::Ed25519Verifier`]).
#[derive(Debug, Default, Clone, Copy)]
pub struct Sha256OnlyVerifier;

impl IntegrityVerifier for Sha256OnlyVerifier {
	fn verify_signature(&self, _payload: &[u8], _signature: &str) -> Result<(), Error> {
		Err(Error::Unavailable)
	}
}

/// Host network/disk transport used by [`FeedBackend`].
pub trait FeedTransport: Send {
	/// Fetches the latest manifest for `channel`, or `None` if unavailable.
	fn fetch_manifest(&mut self, channel: &UpdateChannel)
	-> Result<Option<ReleaseManifest>, Error>;

	/// Downloads the raw installer/archive bytes for `artifact`.
	fn download_artifact(&mut self, artifact: &PlatformArtifact) -> Result<Vec<u8>, Error>;

	/// Stages and launches the verified update installer for `version`.
	fn stage_and_install(&mut self, version: &str, bytes: &[u8]) -> Result<(), Error>;
}

/// Production-shaped [`Backend`] driven by a [`FeedTransport`],
/// [`UpdatePolicy`], and [`IntegrityVerifier`].
pub struct FeedBackend<T, V> {
	current_version: String,
	target: TargetPlatformId,
	machine_bucket: u8,
	policy: UpdatePolicy,
	transport: T,
	verifier: V,
	pending_manifest: Option<ReleaseManifest>,
	downloaded: Option<(String, Vec<u8>)>,
}

impl<T, V> FeedBackend<T, V> {
	/// Creates a feed-driven desktop updater backend.
	#[must_use]
	pub fn new(
		current_version: impl Into<String>,
		target: TargetPlatformId,
		policy: UpdatePolicy,
		transport: T,
		verifier: V,
	) -> Self {
		Self {
			current_version: current_version.into(),
			target,
			machine_bucket: 0,
			policy,
			transport,
			verifier,
			pending_manifest: None,
			downloaded: None,
		}
	}

	/// Active update policy.
	#[must_use]
	pub const fn policy(&self) -> &UpdatePolicy {
		&self.policy
	}

	/// Sets the deterministic rollout bucket (`0..100`) for staged rollouts.
	#[must_use]
	pub const fn with_machine_bucket(mut self, bucket: u8) -> Self {
		self.machine_bucket = bucket % 100;
		self
	}
}

impl<T: FeedTransport, V: IntegrityVerifier> Backend for FeedBackend<T, V> {
	fn current_version(&self) -> &str {
		&self.current_version
	}

	fn check(&mut self) -> Result<Status, Error> {
		let Some(manifest) = self.transport.fetch_manifest(&self.policy.channel)? else {
			return Ok(Status::UpToDate);
		};
		manifest.validate_with_http(self.policy.allow_http)?;

		if manifest.channel != self.policy.channel {
			return Ok(Status::UpToDate);
		}

		if !manifest.is_eligible_for_rollout(self.machine_bucket) {
			return Ok(Status::UpToDate);
		}

		let parsed = SemVer::parse(&manifest.version)?;

		if parsed.is_prerelease() && !self.policy.allow_prerelease {
			return Ok(Status::UpToDate);
		}

		if !is_newer_version(&self.current_version, &manifest.version)? {
			return Ok(Status::UpToDate);
		}

		if manifest.artifact_for(self.target).is_none() {
			return Ok(Status::UpToDate);
		}

		let mandatory = manifest.is_mandatory_for(&self.current_version)?;
		let status = Status::Available {
			version: manifest.version.clone(),
			notes: manifest.notes.clone(),
			mandatory,
		};
		self.pending_manifest = Some(manifest);
		Ok(status)
	}

	fn download(&mut self) -> Result<Status, Error> {
		let Some(manifest) = self.pending_manifest.clone() else {
			return Ok(Status::UpToDate);
		};
		let Some(artifact) = manifest.artifact_for(self.target).cloned() else {
			return Err(Error::Unavailable);
		};
		let payload = self.transport.download_artifact(&artifact)?;

		if payload.len() as u64 != artifact.size_bytes {
			return Ok(Status::Failed {
				message: "downloaded artifact size did not match manifest".into(),
			});
		}

		if self
			.verifier
			.verify_sha256(&payload, &artifact.sha256_hex)
			.is_err()
		{
			return Ok(Status::Failed {
				message: "downloaded artifact SHA-256 verification failed".into(),
			});
		}

		let signing_policy = self.policy.signing_policy_for(self.target);

		match (artifact.signature.as_deref(), signing_policy) {
			(Some(signature), _) => {
				if self.verifier.verify_signature(&payload, signature).is_err() {
					return Ok(Status::Failed {
						message: "downloaded artifact signature verification failed".into(),
					});
				}
			}
			(None, PlatformSigningPolicy::Required) => {
				return Ok(Status::Failed {
					message: format!(
						"update manifest artifact for {} is missing a required signature",
						self.target.as_str()
					),
				});
			}
			(None, PlatformSigningPolicy::Optional) => {}
		}

		let mandatory = manifest.is_mandatory_for(&self.current_version)?;
		let version = manifest.version.clone();
		self.downloaded = Some((version.clone(), payload));
		Ok(Status::Ready { version, mandatory })
	}

	fn install_and_restart(&mut self) -> Result<(), Error> {
		// Keep `self.downloaded` intact if staging fails so the host can retry
		// without re-downloading a large native binary.
		let Some((version, bytes)) = self.downloaded.as_ref() else {
			return Err(Error::Native("no downloaded update is ready".into()));
		};
		self.transport.stage_and_install(version, bytes)?;
		self.downloaded = None;
		Ok(())
	}
}

fn validate_url(url: &str, allow_http: bool) -> Result<(), Error> {
	if let Some(rest) = url.strip_prefix("https://")
		&& !rest.is_empty()
	{
		return Ok(());
	}

	if allow_http
		&& let Some(rest) = url.strip_prefix("http://")
		&& !rest.is_empty()
	{
		return Ok(());
	}
	Err(Error::InvalidArgument)
}

fn validate_sha256_hex(hex: &str) -> Result<(), Error> {
	if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
		Ok(())
	} else {
		Err(Error::InvalidArgument)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::Updater;
	use crate::signing::Ed25519Verifier;
	use crate::signing::UpdaterSigningKey;

	struct MockTransport {
		manifest: Option<ReleaseManifest>,
		bytes: Vec<u8>,
		installed_version: Option<String>,
		fail_install: bool,
	}

	impl FeedTransport for MockTransport {
		fn fetch_manifest(
			&mut self,
			_channel: &UpdateChannel,
		) -> Result<Option<ReleaseManifest>, Error> {
			Ok(self.manifest.clone())
		}

		fn download_artifact(&mut self, _artifact: &PlatformArtifact) -> Result<Vec<u8>, Error> {
			Ok(self.bytes.clone())
		}

		fn stage_and_install(&mut self, version: &str, _bytes: &[u8]) -> Result<(), Error> {
			if self.fail_install {
				return Err(Error::Native("transient disk error".into()));
			}

			self.installed_version = Some(version.to_owned());
			Ok(())
		}
	}

	#[test]
	fn sha256_matches_nist_vectors() {
		assert_eq!(
			sha256_hex(b""),
			"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
		);
		assert_eq!(
			sha256_hex(b"abc"),
			"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
		);
	}

	#[test]
	fn semver_ordering_handles_numeric_prereleases() {
		assert!(is_newer_version("1.0.0", "1.0.1").unwrap());
		assert!(is_newer_version("1.0.0-beta.1", "1.0.0").unwrap());
		assert!(is_newer_version("1.0.0-beta.2", "1.0.0-beta.10").unwrap());
		assert!(!is_newer_version("1.0.0-beta.10", "1.0.0-beta.2").unwrap());
		assert!(!is_newer_version("2.0.0", "1.9.9").unwrap());
		assert!(is_newer_version("invalid", "1.0.0").is_err());
	}

	#[test]
	fn feed_backend_enforces_macos_windows_signing_and_allows_unsigned_linux_by_default() {
		let key = UpdaterSigningKey::from_seed(&[11u8; 32]);
		let verifier = Ed25519Verifier::from_hex_keys([key.public_key_hex()]).unwrap();
		let payload = b"installer-bytes-v2".to_vec();
		let digest = sha256_hex(&payload);
		let signature = key.sign_sha256(&digest);

		let mut artifacts = BTreeMap::new();
		artifacts.insert(
			TargetPlatformId::MacosUniversal,
			PlatformArtifact::new(
				"https://releases.example.com/app-2.0.0.tar.gz",
				digest.clone(),
				payload.len() as u64,
			)
			.with_signature(signature),
		);
		artifacts.insert(
			TargetPlatformId::WindowsX86_64,
			PlatformArtifact::new(
				"https://releases.example.com/app-2.0.0.exe",
				digest.clone(),
				payload.len() as u64,
			), // intentionally unsigned!
		);
		artifacts.insert(
			TargetPlatformId::LinuxX86_64,
			PlatformArtifact::new(
				"https://releases.example.com/app-2.0.0.AppImage",
				digest,
				payload.len() as u64,
			), // intentionally unsigned (Linux default Optional)
		);
		let manifest = ReleaseManifest {
			version: "2.0.0".into(),
			channel: UpdateChannel::Stable,
			notes: Some("Line 1\nLine 2\tindented".into()),
			mandatory: false,
			minimum_version: Some("1.5.0".into()),
			rollout_percent: Some(50),
			published_unix: Some(1_760_000_000),
			artifacts,
		};

		// Signed macOS manifest verifies and marks mandatory because 1.0.0 < 1.5.0.
		let backend_mac = FeedBackend::new(
			"1.0.0",
			TargetPlatformId::MacosAarch64,
			UpdatePolicy::default(),
			MockTransport {
				manifest: Some(manifest.clone()),
				bytes: payload.clone(),
				installed_version: None,
				fail_install: false,
			},
			verifier.clone(),
		)
		.with_machine_bucket(10);
		let mut mac_updater = Updater::new(backend_mac);
		assert_eq!(
			mac_updater.check().unwrap(),
			&Status::Available {
				version: "2.0.0".into(),
				notes: Some("Line 1\nLine 2\tindented".into()),
				mandatory: true,
			}
		);
		assert_eq!(
			mac_updater.download().unwrap(),
			&Status::Ready {
				version: "2.0.0".into(),
				mandatory: true,
			}
		);
		mac_updater.install_and_restart().unwrap();

		// Unsigned Windows binary MUST fail under default policy.
		let backend_win = FeedBackend::new(
			"1.6.0",
			TargetPlatformId::WindowsX86_64,
			UpdatePolicy::default(),
			MockTransport {
				manifest: Some(manifest.clone()),
				bytes: payload.clone(),
				installed_version: None,
				fail_install: false,
			},
			verifier.clone(),
		)
		.with_machine_bucket(10);
		let mut win_updater = Updater::new(backend_win);
		assert!(matches!(
			win_updater.check().unwrap(),
			Status::Available {
				mandatory: false,
				..
			}
		));
		assert!(matches!(
			win_updater.download().unwrap(),
			Status::Failed { message } if message.contains("missing a required signature")
		));

		// Unsigned Linux binary SUCCEEDS under default policy (Optional on Linux).
		let backend_linux = FeedBackend::new(
			"1.6.0",
			TargetPlatformId::LinuxX86_64,
			UpdatePolicy::default(),
			MockTransport {
				manifest: Some(manifest.clone()),
				bytes: payload.clone(),
				installed_version: None,
				fail_install: false,
			},
			verifier.clone(),
		)
		.with_machine_bucket(10);
		let mut linux_updater = Updater::new(backend_linux);
		linux_updater.check().unwrap();
		assert_eq!(
			linux_updater.download().unwrap(),
			&Status::Ready {
				version: "2.0.0".into(),
				mandatory: false,
			}
		);

		// Failed install keeps downloaded payload so retry succeeds.
		let mut retry_backend = FeedBackend::new(
			"1.6.0",
			TargetPlatformId::LinuxX86_64,
			UpdatePolicy::default(),
			MockTransport {
				manifest: Some(manifest),
				bytes: payload,
				installed_version: None,
				fail_install: true,
			},
			verifier,
		)
		.with_machine_bucket(10);
		retry_backend.check().unwrap();
		retry_backend.download().unwrap();
		assert!(retry_backend.install_and_restart().is_err());
		retry_backend.transport.fail_install = false;
		retry_backend.install_and_restart().unwrap();
		assert_eq!(
			retry_backend.transport.installed_version.as_deref(),
			Some("2.0.0")
		);
	}
}
