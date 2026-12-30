//! Cryptographic manifest/artifact signing (Ed25519), hardware-accelerated
//! streaming SHA-256 verification, and per-platform OS code-signature policy
//! enforcement.
//!
//! By default, signed updates are **required** on macOS and Windows and
//! **optional** on Linux (and always verified whenever a signature or trusted
//! public key is configured).

use std::fmt::Write as _;
#[cfg(not(target_arch = "wasm32"))]
use std::fs::File;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

use ed25519_dalek::Signature;
use ed25519_dalek::Signer;
use ed25519_dalek::SigningKey;
use ed25519_dalek::VerifyingKey;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;

use crate::Error;
use crate::feed::IntegrityVerifier;
use crate::feed::ReleaseManifest;
use crate::feed::TargetPlatformId;

/// Domain separation prefix for signed release manifests.
pub const MANIFEST_SIGNATURE_DOMAIN: &[u8] = b"leptoskit-updater-manifest-v1:";
/// Domain separation prefix for signed artifact SHA-256 digests.
pub const ARTIFACT_SIGNATURE_DOMAIN: &[u8] = b"leptoskit-updater-artifact-v1:";

/// Streaming buffer size for file SHA-256 hashing (64 KiB).
#[cfg(not(target_arch = "wasm32"))]
const HASH_CHUNK_BYTES: usize = 64 * 1024;

/// Computes the lowercase hex SHA-256 digest of an in-memory byte slice using
/// hardware-accelerated `sha2`.
#[must_use]
pub fn sha256_hex(data: &[u8]) -> String {
	let digest = Sha256::digest(data);
	encode_hex(&digest)
}

/// Computes the lowercase hex SHA-256 digest and byte length of a file on disk
/// using constant 64 KiB RAM streaming I/O.
///
/// # Errors
///
/// Returns [`Error::Native`] on filesystem I/O failure.
#[cfg(not(target_arch = "wasm32"))]
pub fn sha256_file(path: &Path) -> Result<(String, u64), Error> {
	let mut file = File::open(path)
		.map_err(|error| Error::Native(format!("open {} for sha256: {error}", path.display())))?;
	let mut hasher = Sha256::new();
	let mut buf = vec![0u8; HASH_CHUNK_BYTES].into_boxed_slice();
	let mut total = 0u64;

	loop {
		let read = file
			.read(&mut buf)
			.map_err(|error| Error::Native(format!("read {}: {error}", path.display())))?;

		if read == 0 {
			break;
		}

		hasher.update(&buf[..read]);
		total = total.saturating_add(read as u64);
	}

	let digest = hasher.finalize();
	Ok((encode_hex(&digest), total))
}

fn encode_hex(bytes: &[u8]) -> String {
	let mut out = String::with_capacity(bytes.len() * 2);

	for byte in bytes {
		let _ = write!(&mut out, "{byte:02x}");
	}

	out
}

/// Whether cryptographic and OS signatures are required or optional on a given
/// desktop operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformSigningPolicy {
	/// Updates MUST carry valid cryptographic signatures (and pass OS code
	/// signature verification where supported).
	Required,
	/// Signed updates are verified when signatures/keys are present; unsigned
	/// updates are permitted when no signature is attached.
	Optional,
}

/// Per-OS signing policy for native desktop auto-updates.
///
/// Defaults to **required on macOS and Windows** and **optional on Linux**.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SigningPolicy {
	/// Policy for macOS (`macos-aarch64`, `macos-x86_64`, `macos-universal`).
	pub macos: PlatformSigningPolicy,
	/// Policy for Windows (`windows-x86_64`, `windows-aarch64`).
	pub windows: PlatformSigningPolicy,
	/// Policy for Linux (`linux-x86_64`, `linux-aarch64`).
	pub linux: PlatformSigningPolicy,
}

impl Default for SigningPolicy {
	fn default() -> Self {
		Self {
			macos: PlatformSigningPolicy::Required,
			windows: PlatformSigningPolicy::Required,
			linux: PlatformSigningPolicy::Optional,
		}
	}
}

impl SigningPolicy {
	/// Policy that requires signatures on every desktop platform, including Linux.
	#[must_use]
	pub const fn strict_all() -> Self {
		Self {
			macos: PlatformSigningPolicy::Required,
			windows: PlatformSigningPolicy::Required,
			linux: PlatformSigningPolicy::Required,
		}
	}

	/// Resolves the signing policy for `target`.
	#[must_use]
	pub const fn for_target(self, target: TargetPlatformId) -> PlatformSigningPolicy {
		match target {
			TargetPlatformId::MacosAarch64
			| TargetPlatformId::MacosX86_64
			| TargetPlatformId::MacosUniversal => self.macos,
			TargetPlatformId::WindowsX86_64 | TargetPlatformId::WindowsAarch64 => self.windows,
			TargetPlatformId::LinuxX86_64 | TargetPlatformId::LinuxAarch64 => self.linux,
		}
	}

	/// Returns `true` when `target` requires a verified signature.
	#[must_use]
	pub const fn requires_signature(self, target: TargetPlatformId) -> bool {
		matches!(self.for_target(target), PlatformSigningPolicy::Required)
	}
}

/// Ed25519 release signing key used by build pipelines, `lk updater release`,
/// and self-hosted update servers.
#[derive(Clone)]
pub struct UpdaterSigningKey {
	inner: SigningKey,
}

impl std::fmt::Debug for UpdaterSigningKey {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("UpdaterSigningKey")
			.field("public_key_hex", &self.public_key_hex())
			.finish_non_exhaustive()
	}
}

impl UpdaterSigningKey {
	/// Generates a fresh Ed25519 signing key from OS randomness.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] if OS randomness is unavailable.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn generate() -> Result<Self, Error> {
		let mut seed = [0u8; 32];
		getrandom::fill(&mut seed)
			.map_err(|error| Error::Native(format!("generate ed25519 key: {error}")))?;
		Ok(Self::from_seed(&seed))
	}

	/// Constructs a signing key deterministically from a 32-byte Ed25519 seed.
	#[must_use]
	pub fn from_seed(seed: &[u8; 32]) -> Self {
		Self {
			inner: SigningKey::from_bytes(seed),
		}
	}

	/// Parses a 64-character hex-encoded 32-byte Ed25519 private seed.
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] on malformed hex or wrong length.
	pub fn from_hex(secret_hex: &str) -> Result<Self, Error> {
		let bytes = hex::decode(secret_hex.trim()).map_err(|_| Error::InvalidArgument)?;
		let seed: [u8; 32] = bytes.try_into().map_err(|_| Error::InvalidArgument)?;
		Ok(Self::from_seed(&seed))
	}

	/// Hex-encoded 32-byte private seed.
	#[must_use]
	pub fn secret_hex(&self) -> String {
		hex::encode(self.inner.to_bytes())
	}

	/// Hex-encoded 32-byte public verifying key (64 lowercase hex characters).
	#[must_use]
	pub fn public_key_hex(&self) -> String {
		hex::encode(self.inner.verifying_key().to_bytes())
	}

	/// Signs an artifact's SHA-256 hex digest with domain separation and returns
	/// a 128-character lowercase hex Ed25519 signature.
	#[must_use]
	pub fn sign_sha256(&self, sha256_hex: &str) -> String {
		let normalized = sha256_hex.trim().to_ascii_lowercase();
		let mut message = Vec::with_capacity(ARTIFACT_SIGNATURE_DOMAIN.len() + normalized.len());
		message.extend_from_slice(ARTIFACT_SIGNATURE_DOMAIN);
		message.extend_from_slice(normalized.as_bytes());
		let sig = self.inner.sign(&message);
		hex::encode(sig.to_bytes())
	}

	/// Signs raw payload bytes by hashing them first and signing the digest.
	#[must_use]
	pub fn sign_bytes(&self, payload: &[u8]) -> String {
		self.sign_sha256(&sha256_hex(payload))
	}

	/// Signs a [`ReleaseManifest`] envelope with domain separation.
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] if the manifest cannot be serialized.
	pub fn sign_manifest(&self, manifest: ReleaseManifest) -> Result<SignedReleaseManifest, Error> {
		let canonical = canonical_manifest_bytes(&manifest)?;
		let mut message = Vec::with_capacity(MANIFEST_SIGNATURE_DOMAIN.len() + canonical.len());
		message.extend_from_slice(MANIFEST_SIGNATURE_DOMAIN);
		message.extend_from_slice(&canonical);
		let signature = hex::encode(self.inner.sign(&message).to_bytes());
		Ok(SignedReleaseManifest {
			manifest,
			signature: Some(signature),
			key_id: Some(self.public_key_hex()),
		})
	}
}

/// A [`ReleaseManifest`] paired with an optional detached Ed25519 signature
/// over the canonical manifest JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedReleaseManifest {
	/// The underlying release manifest.
	#[serde(flatten)]
	pub manifest: ReleaseManifest,
	/// Detached Ed25519 signature over `MANIFEST_SIGNATURE_DOMAIN || canonical_json`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub signature: Option<String>,
	/// Optional hex-encoded public key hint of the signer.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub key_id: Option<String>,
}

impl SignedReleaseManifest {
	/// Wraps an unsigned manifest (valid only on platforms whose
	/// [`PlatformSigningPolicy`] is [`PlatformSigningPolicy::Optional`]).
	#[must_use]
	pub const fn unsigned(manifest: ReleaseManifest) -> Self {
		Self {
			manifest,
			signature: None,
			key_id: None,
		}
	}
}

/// Produces deterministic compact JSON bytes for manifest signing/verification.
///
/// # Errors
///
/// Returns [`Error::InvalidArgument`] if serialization fails.
pub fn canonical_manifest_bytes(manifest: &ReleaseManifest) -> Result<Vec<u8>, Error> {
	serde_json::to_vec(manifest).map_err(|_| Error::InvalidArgument)
}

/// Multi-key Ed25519 verifier supporting seamless key rotation.
///
/// Verifies both [`SignedReleaseManifest`] envelopes and artifact signatures
/// using `ed25519_dalek::VerifyingKey::verify_strict`.
#[derive(Debug, Clone, Default)]
pub struct Ed25519Verifier {
	keys: Vec<VerifyingKey>,
}

impl Ed25519Verifier {
	/// Builds a verifier from hex-encoded 32-byte Ed25519 public keys.
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] if any key is malformed.
	pub fn from_hex_keys<I, S>(keys: I) -> Result<Self, Error>
	where
		I: IntoIterator<Item = S>,
		S: AsRef<str>,
	{
		let mut parsed = Vec::new();

		for key in keys {
			let raw = hex::decode(key.as_ref().trim()).map_err(|_| Error::InvalidArgument)?;
			let arr: [u8; 32] = raw.try_into().map_err(|_| Error::InvalidArgument)?;
			let vk = VerifyingKey::from_bytes(&arr).map_err(|_| Error::InvalidArgument)?;
			parsed.push(vk);
		}

		Ok(Self { keys: parsed })
	}

	/// Returns `true` when at least one trusted verifying key is loaded.
	#[must_use]
	pub fn has_keys(&self) -> bool {
		!self.keys.is_empty()
	}

	/// Verifies a hex or base64 Ed25519 signature over `message`.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] when no trusted key verifies the signature.
	pub fn verify_message(&self, message: &[u8], signature: &str) -> Result<(), Error> {
		if self.keys.is_empty() {
			return Err(Error::Native(
				"no trusted Ed25519 public keys are configured".into(),
			));
		}

		let sig = decode_signature(signature)?;

		for key in &self.keys {
			if key.verify_strict(message, &sig).is_ok() {
				return Ok(());
			}
		}

		Err(Error::Native(
			"Ed25519 signature did not verify against any trusted key".into(),
		))
	}

	/// Verifies a detached signature over a SHA-256 hex digest (constant-memory
	/// friendly — no need to load the full artifact into RAM).
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] on verification failure.
	pub fn verify_digest_signature(&self, sha256_hex: &str, signature: &str) -> Result<(), Error> {
		let normalized = sha256_hex.trim().to_ascii_lowercase();
		let mut message = Vec::with_capacity(ARTIFACT_SIGNATURE_DOMAIN.len() + normalized.len());
		message.extend_from_slice(ARTIFACT_SIGNATURE_DOMAIN);
		message.extend_from_slice(normalized.as_bytes());
		self.verify_message(&message, signature)
	}

	/// Verifies a [`SignedReleaseManifest`] envelope according to `policy`.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] if a required signature is missing or invalid.
	pub fn verify_manifest(
		&self,
		signed: &SignedReleaseManifest,
		policy: PlatformSigningPolicy,
	) -> Result<(), Error> {
		match signed.signature.as_deref() {
			Some(sig) => {
				let canonical = canonical_manifest_bytes(&signed.manifest)?;
				let mut message =
					Vec::with_capacity(MANIFEST_SIGNATURE_DOMAIN.len() + canonical.len());
				message.extend_from_slice(MANIFEST_SIGNATURE_DOMAIN);
				message.extend_from_slice(&canonical);
				self.verify_message(&message, sig)
			}

			None => match policy {
				PlatformSigningPolicy::Required => Err(Error::Native(
					"release manifest is missing required Ed25519 signature".into(),
				)),
				PlatformSigningPolicy::Optional => {
					if self.has_keys() {
						Err(Error::Native(
							"release manifest is unsigned, but trusted public keys are configured"
								.into(),
						))
					} else {
						Ok(())
					}
				}
			},
		}
	}
}

impl IntegrityVerifier for Ed25519Verifier {
	fn verify_signature(&self, payload: &[u8], signature: &str) -> Result<(), Error> {
		let digest = sha256_hex(payload);
		self.verify_digest_signature(&digest, signature)
	}

	fn verify_digest_signature(&self, sha256_hex: &str, signature: &str) -> Result<(), Error> {
		Self::verify_digest_signature(self, sha256_hex, signature)
	}

	fn verify_manifest(
		&self,
		signed: &SignedReleaseManifest,
		policy: PlatformSigningPolicy,
	) -> Result<(), Error> {
		Self::verify_manifest(self, signed, policy)
	}
}

fn decode_signature(signature: &str) -> Result<Signature, Error> {
	use base64::Engine as _;

	let trimmed = signature.trim();
	let bytes = if trimmed.len() == 128 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
		hex::decode(trimmed).map_err(|_| Error::Native("invalid hex Ed25519 signature".into()))?
	} else {
		base64::engine::general_purpose::STANDARD
			.decode(trimmed)
			.map_err(|_| Error::Native("invalid Ed25519 signature encoding".into()))?
	};

	let arr: [u8; 64] = bytes
		.try_into()
		.map_err(|_| Error::Native("Ed25519 signature must be 64 bytes".into()))?;
	Ok(Signature::from_bytes(&arr))
}

/// Outcome of native OS code-signature verification (macOS `codesign` /
/// Windows Authenticode / Linux optional).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OsSignatureStatus {
	/// Native OS signature passed verification.
	Verified {
		/// Signer identity or Team ID when reported by the OS tool.
		signer: Option<String>,
	},
	/// OS signature was not required by policy (e.g. Linux `Optional`).
	NotRequired,
}

/// Verifies platform-native executable/bundle signatures (macOS `codesign`,
/// Windows Authenticode) prior to atomic swap.
#[cfg(not(target_arch = "wasm32"))]
pub trait OsSignatureVerifier: Send + Sync {
	/// Verifies the staged artifact at `path` for `target` under `policy`.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] when a required OS signature fails verification.
	fn verify_native_binary(
		&self,
		path: &Path,
		target: TargetPlatformId,
		policy: PlatformSigningPolicy,
	) -> Result<OsSignatureStatus, Error>;
}

/// Default OS signature verifier using macOS `codesign` and Windows
/// Authenticode (`Get-AuthenticodeSignature`), and permitting unsigned Linux
/// binaries when `PlatformSigningPolicy::Optional`.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Default)]
pub struct DefaultOsSignatureVerifier {
	/// Optional Apple Team Identifier pinned for macOS updates.
	pub expected_macos_team_id: Option<String>,
	/// Optional Authenticode subject substring or certificate thumbprint for
	/// Windows updates.
	pub expected_windows_publisher: Option<String>,
}

#[cfg(not(target_arch = "wasm32"))]
impl OsSignatureVerifier for DefaultOsSignatureVerifier {
	fn verify_native_binary(
		&self,
		path: &Path,
		target: TargetPlatformId,
		policy: PlatformSigningPolicy,
	) -> Result<OsSignatureStatus, Error> {
		match target {
			TargetPlatformId::LinuxX86_64 | TargetPlatformId::LinuxAarch64 => {
				// Linux packages rely on Ed25519 manifest + artifact signatures;
				// there is no mandatory OS-level binary codesign gate.
				Ok(OsSignatureStatus::NotRequired)
			}
			TargetPlatformId::MacosAarch64
			| TargetPlatformId::MacosX86_64
			| TargetPlatformId::MacosUniversal => {
				if policy == PlatformSigningPolicy::Optional {
					return Ok(OsSignatureStatus::NotRequired);
				}

				verify_macos_codesign(path, self.expected_macos_team_id.as_deref())
			}
			TargetPlatformId::WindowsX86_64 | TargetPlatformId::WindowsAarch64 => {
				if policy == PlatformSigningPolicy::Optional {
					return Ok(OsSignatureStatus::NotRequired);
				}

				verify_windows_authenticode(path, self.expected_windows_publisher.as_deref())
			}
		}
	}
}

/// Test/development verifier that skips OS-level codesign checks (still relies
/// on Ed25519 manifest and artifact signature verification).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopOsSignatureVerifier;

#[cfg(not(target_arch = "wasm32"))]
impl OsSignatureVerifier for NoopOsSignatureVerifier {
	fn verify_native_binary(
		&self,
		_path: &Path,
		_target: TargetPlatformId,
		_policy: PlatformSigningPolicy,
	) -> Result<OsSignatureStatus, Error> {
		Ok(OsSignatureStatus::NotRequired)
	}
}

#[cfg(not(target_arch = "wasm32"))]
fn verify_macos_codesign(
	path: &Path,
	expected_team_id: Option<&str>,
) -> Result<OsSignatureStatus, Error> {
	if !cfg!(target_os = "macos") {
		return Err(Error::Native(
			"macOS codesign verification can only run on macOS".into(),
		));
	}

	let verify = std::process::Command::new("codesign")
		.args(["--verify", "--deep", "--strict"])
		.arg(path)
		.output()
		.map_err(|error| Error::Native(format!("invoke codesign --verify: {error}")))?;

	if !verify.status.success() {
		let stderr = String::from_utf8_lossy(&verify.stderr);
		return Err(Error::Native(format!(
			"macOS codesign verification failed for {}: {}",
			path.display(),
			stderr.trim()
		)));
	}

	let info = std::process::Command::new("codesign")
		.args(["-dv"])
		.arg(path)
		.output()
		.map_err(|error| Error::Native(format!("invoke codesign -dv: {error}")))?;
	let combined = format!(
		"{}\n{}",
		String::from_utf8_lossy(&info.stdout),
		String::from_utf8_lossy(&info.stderr)
	);
	let team_id = combined
		.lines()
		.find_map(|line| line.strip_prefix("TeamIdentifier="))
		.map(str::trim)
		.filter(|id| !id.is_empty() && *id != "not set")
		.map(str::to_owned);

	if let Some(expected) = expected_team_id {
		match team_id.as_deref() {
			Some(actual) if actual == expected => {}
			other => {
				return Err(Error::Native(format!(
					"macOS TeamIdentifier mismatch: expected {expected}, got {other:?}"
				)));
			}
		}
	}

	Ok(OsSignatureStatus::Verified { signer: team_id })
}

#[cfg(not(target_arch = "wasm32"))]
fn verify_windows_authenticode(
	path: &Path,
	expected_publisher: Option<&str>,
) -> Result<OsSignatureStatus, Error> {
	if !cfg!(target_os = "windows") {
		return Err(Error::Native(
			"Windows Authenticode verification can only run on Windows".into(),
		));
	}

	// Pass the path via an environment variable so arbitrary filenames cannot
	// inject PowerShell syntax.
	let script = r#"
$sig = Get-AuthenticodeSignature -LiteralPath $env:LK_VERIFY_PATH
if ($null -eq $sig -or $sig.Status -ne 'Valid') {
    $status = if ($null -eq $sig) { 'Missing' } else { $sig.Status.ToString() }
    Write-Error "Authenticode status: $status"
    exit 1
}
Write-Output ($sig.SignerCertificate.Thumbprint + '|' + $sig.SignerCertificate.Subject)
"#;
	let output = std::process::Command::new("powershell")
		.args(["-NoProfile", "-NonInteractive", "-Command", script])
		.env("LK_VERIFY_PATH", path)
		.output()
		.map_err(|error| Error::Native(format!("invoke Authenticode verifier: {error}")))?;

	if !output.status.success() {
		let stderr = String::from_utf8_lossy(&output.stderr);
		return Err(Error::Native(format!(
			"Windows Authenticode verification failed for {}: {}",
			path.display(),
			stderr.trim()
		)));
	}

	let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();

	if let Some(expected) = expected_publisher
		&& !stdout
			.to_ascii_lowercase()
			.contains(&expected.to_ascii_lowercase())
	{
		return Err(Error::Native(format!(
			"Windows Authenticode publisher mismatch: expected {expected}, got {stdout}"
		)));
	}

	Ok(OsSignatureStatus::Verified {
		signer: (!stdout.is_empty()).then_some(stdout),
	})
}
