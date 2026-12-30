//! High-performance streaming HTTPS transport with HTTP `Range` resume,
//! constant-memory 64 KiB `LKD2` binary delta patching, live progress
//! tracking, and built-in LeptosKit Cloud or self-hosted server URL resolution.

use std::fs::File;
use std::fs::OpenOptions;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use sha2::Digest;
use sha2::Sha256;

use crate::Error;
use crate::feed::DeltaArtifact;
use crate::feed::PlatformArtifact;
use crate::feed::TargetPlatformId;
use crate::feed::UpdateChannel;
use crate::signing::Ed25519Verifier;
use crate::signing::PlatformSigningPolicy;
use crate::signing::SignedReleaseManifest;
use crate::signing::sha256_file;

/// Streaming network/file chunk size (64 KiB constant memory footprint).
const STREAM_CHUNK_BYTES: usize = 64 * 1024;
/// Maximum JSON manifest size (2 MiB).
const MAX_MANIFEST_BYTES: usize = 2 * 1024 * 1024;
/// Maximum binary delta size (256 MiB).
const MAX_DELTA_BYTES: u64 = 256 * 1024 * 1024;

/// Where native desktop updates are fetched from: either **LeptosKit Cloud**
/// or any **custom / self-hosted** update server or static CDN.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum UpdateSource {
	/// Built-in LeptosKit Cloud update feed:
	/// `{origin}/_leptoskit/updates/{org}/{project}/{env}`.
	Cloud {
		/// Cloud control-plane or CDN origin (e.g. `"https://cloud.leptoskit.dev"`).
		origin: String,
		/// Organization slug.
		org: String,
		/// Project slug.
		project: String,
		/// Environment name (e.g. `"production"`, `"staging"`).
		env: String,
	},
	/// Self-hosted update server or static bucket URL
	/// (e.g. `"https://updates.example.com"`).
	Custom {
		/// Base URL serving `/{channel}/manifest.json` and artifact/delta files.
		url: String,
	},
}

impl UpdateSource {
	/// Resolves the normalized base URL without a trailing slash.
	#[must_use]
	pub fn base_url(&self) -> String {
		match self {
			Self::Cloud {
				origin,
				org,
				project,
				env,
			} => format!(
				"{}/_leptoskit/updates/{}/{}/{}",
				origin.trim_end_matches('/'),
				org.trim_matches('/'),
				project.trim_matches('/'),
				env.trim_matches('/'),
			),
			Self::Custom { url } => url.trim_end_matches('/').to_owned(),
		}
	}

	/// URL for a channel's signed manifest (`{base}/{channel}/manifest.json`).
	#[must_use]
	pub fn manifest_url(&self, channel: &UpdateChannel) -> String {
		format!("{}/{}/manifest.json", self.base_url(), channel.as_str())
	}

	/// URL for the Electron-style check endpoint
	/// (`{base}/{channel}/check/{target}/{current_version}`).
	#[must_use]
	pub fn check_url(
		&self,
		channel: &UpdateChannel,
		target: TargetPlatformId,
		current_version: &str,
	) -> String {
		format!(
			"{}/{}/check/{}/{}",
			self.base_url(),
			channel.as_str(),
			target.as_str(),
			current_version
		)
	}
}

/// Lock-free progress counter shared between the streaming download worker and
/// UI/status callers.
#[derive(Debug, Default)]
pub struct ProgressTracker {
	received: AtomicU64,
	total: AtomicU64,
}

impl ProgressTracker {
	/// Resets counters for a new transfer.
	pub fn reset(&self, total: Option<u64>) {
		self.received.store(0, Ordering::Release);
		self.total.store(total.unwrap_or(0), Ordering::Release);
	}

	/// Records bytes written so far.
	pub fn set_received(&self, bytes: u64) {
		self.received.store(bytes, Ordering::Release);
	}

	/// Reads `(received, total)`.
	#[must_use]
	pub fn snapshot(&self) -> (u64, Option<u64>) {
		let received = self.received.load(Ordering::Acquire);
		let total = self.total.load(Ordering::Acquire);
		(received, (total > 0).then_some(total))
	}
}

/// Result of downloading (or delta-patching) a verified native artifact to disk.
#[derive(Debug, Clone)]
pub struct DownloadedArtifact {
	/// Local path to the verified artifact file.
	pub path: PathBuf,
	/// Verified lowercase hex SHA-256 digest of the reconstructed artifact.
	pub sha256_hex: String,
	/// Verified byte length.
	pub size_bytes: u64,
	/// True when reconstructed from a compact `LKD2` binary delta rather than
	/// downloading the full installer.
	pub used_delta: bool,
	/// Total bytes transferred over the network (much smaller than `size_bytes`
	/// when `used_delta` is true).
	pub bytes_transferred: u64,
}

/// Streaming HTTPS client for native desktop updates.
pub struct HttpFeedClient {
	source: UpdateSource,
	allow_http: bool,
	agent: ureq::Agent,
	progress: Arc<ProgressTracker>,
}

impl std::fmt::Debug for HttpFeedClient {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("HttpFeedClient")
			.field("source", &self.source)
			.field("allow_http", &self.allow_http)
			.finish_non_exhaustive()
	}
}

impl HttpFeedClient {
	/// Builds a streaming HTTPS client configured with Mozilla `WebPKI` roots
	/// and bounded timeouts.
	#[must_use]
	pub fn new(source: UpdateSource, allow_http: bool) -> Self {
		let tls = ureq::tls::TlsConfig::builder()
			.provider(ureq::tls::TlsProvider::Rustls)
			.root_certs(ureq::tls::RootCerts::WebPki)
			.build();
		let config = ureq::Agent::config_builder()
			.tls_config(tls)
			.timeout_connect(Some(Duration::from_secs(15)))
			.timeout_recv_response(Some(Duration::from_secs(30)))
			.http_status_as_error(false)
			.build();
		Self {
			source,
			allow_http,
			agent: ureq::Agent::new_with_config(config),
			progress: Arc::new(ProgressTracker::default()),
		}
	}

	/// Shared lock-free download progress tracker.
	#[must_use]
	pub fn progress(&self) -> Arc<ProgressTracker> {
		Arc::clone(&self.progress)
	}

	/// Fetches and cryptographically verifies the signed release manifest for
	/// `channel`.
	///
	/// First queries the lightweight `check` endpoint when `current_version`
	/// is supplied (`204 No Content` immediately returns `Ok(None)`), falling
	/// back to `/{channel}/manifest.json` on static CDNs that return `404`.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] on network, decoding, or signature failure.
	pub fn fetch_signed_manifest(
		&self,
		channel: &UpdateChannel,
		target: TargetPlatformId,
		current_version: Option<&str>,
		verifier: &Ed25519Verifier,
		signing_policy: PlatformSigningPolicy,
	) -> Result<Option<SignedReleaseManifest>, Error> {
		if let Some(current) = current_version {
			let check_url = self.source.check_url(channel, target, current);
			self.check_scheme(&check_url)?;

			if let Ok(mut response) = self.agent.get(&check_url).call() {
				let status = response.status().as_u16();

				if status == 204 {
					return Ok(None);
				}

				if status == 200 {
					let signed = decode_manifest_response(&mut response)?;

					signed.manifest.validate_with_http(self.allow_http)?;
					verifier.verify_manifest(&signed, signing_policy)?;

					return Ok(Some(signed));
				}

				// Fall through to static `{channel}/manifest.json` on 404/405.
				if status != 404 && status != 405 {
					return Err(Error::Native(format!(
						"update check endpoint returned HTTP {status}"
					)));
				}
			}
		}

		let manifest_url = self.source.manifest_url(channel);
		self.check_scheme(&manifest_url)?;
		let mut response = self
			.agent
			.get(&manifest_url)
			.call()
			.map_err(|error| Error::Native(format!("fetch manifest: {error}")))?;
		let status = response.status().as_u16();

		if status == 204 || status == 404 {
			return Ok(None);
		}

		if status != 200 {
			return Err(Error::Native(format!(
				"manifest endpoint returned HTTP {status}"
			)));
		}

		let signed = decode_manifest_response(&mut response)?;
		signed.manifest.validate_with_http(self.allow_http)?;
		verifier.verify_manifest(&signed, signing_policy)?;
		Ok(Some(signed))
	}

	/// Downloads `artifact` into `downloads_dir` using **streaming 64 KiB I/O**.
	///
	/// When `current_base_file` is provided and the manifest offers a matching
	/// `LKD2` binary [`DeltaArtifact`], this downloads the compact `.lkdelta`
	/// patch and reconstructs the target binary locally in **64 KiB constant
	/// RAM** via `leptoskit_codepush::delta::apply_binary_delta_streaming`,
	/// transparently falling back to full resumable download if the delta fails.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] on network, hash, or signature failure.
	pub fn download_verified_to_disk(
		&self,
		artifact: &PlatformArtifact,
		downloads_dir: &Path,
		current_base_file: Option<&Path>,
		verifier: &Ed25519Verifier,
		signing_policy: PlatformSigningPolicy,
	) -> Result<DownloadedArtifact, Error> {
		artifact.validate_with_http(self.allow_http)?;
		std::fs::create_dir_all(downloads_dir)
			.map_err(|error| Error::Native(format!("create downloads dir: {error}")))?;

		let filename = artifact
			.filename
			.clone()
			.or_else(|| {
				artifact
					.url
					.rsplit('/')
					.next()
					.filter(|s| !s.is_empty())
					.map(str::to_owned)
			})
			.unwrap_or_else(|| format!("{}.bin", &artifact.sha256_hex[..12]));
		let final_path = downloads_dir.join(crate::staging::sanitize_segment(&filename));

		// Fast path: already downloaded and verified on disk.
		if final_path.is_file()
			&& let Ok((existing_sha, existing_len)) = sha256_file(&final_path)
			&& existing_len == artifact.size_bytes
			&& existing_sha.eq_ignore_ascii_case(&artifact.sha256_hex)
		{
			verify_artifact_signature(artifact, &existing_sha, verifier, signing_policy)?;
			self.progress.reset(Some(artifact.size_bytes));
			self.progress.set_received(artifact.size_bytes);
			return Ok(DownloadedArtifact {
				path: final_path,
				sha256_hex: existing_sha,
				size_bytes: existing_len,
				used_delta: false,
				bytes_transferred: 0,
			});
		}

		// Delta fast path: stream compact `.lkdelta` and patch in 64 KiB RAM.
		if !artifact.deltas.is_empty()
			&& let Some(base_path) = current_base_file.filter(|p| p.is_file())
			&& let Ok((base_sha, base_len)) = sha256_file(base_path)
			&& let Some(delta) = artifact.delta_for_base(&base_sha)
			&& let Ok(downloaded) = self.try_delta_patch(
				artifact,
				delta,
				base_path,
				base_len,
				&base_sha,
				downloads_dir,
				&final_path,
				verifier,
				signing_policy,
			) {
			return Ok(downloaded);
		}

		// Full streaming download with HTTP Range resume.
		let part_path = final_path.with_extension("part");
		let transferred = self.stream_to_file_resumable(
			&artifact.url,
			&part_path,
			artifact.size_bytes,
			Some(artifact.size_bytes),
		)?;
		let (actual_sha, actual_size) = sha256_file(&part_path)?;

		if actual_size != artifact.size_bytes
			|| !actual_sha.eq_ignore_ascii_case(&artifact.sha256_hex)
		{
			let _ = std::fs::remove_file(&part_path);
			return Err(Error::Native(
				"downloaded artifact failed size or SHA-256 verification".into(),
			));
		}

		verify_artifact_signature(artifact, &actual_sha, verifier, signing_policy)?;
		std::fs::rename(&part_path, &final_path)
			.map_err(|error| Error::Native(format!("commit downloaded artifact: {error}")))?;

		Ok(DownloadedArtifact {
			path: final_path,
			sha256_hex: actual_sha,
			size_bytes: actual_size,
			used_delta: false,
			bytes_transferred: transferred,
		})
	}

	#[allow(clippy::too_many_arguments)]
	fn try_delta_patch(
		&self,
		artifact: &PlatformArtifact,
		delta: &DeltaArtifact,
		base_path: &Path,
		base_len: u64,
		base_sha: &str,
		downloads_dir: &Path,
		final_path: &Path,
		verifier: &Ed25519Verifier,
		signing_policy: PlatformSigningPolicy,
	) -> Result<DownloadedArtifact, Error> {
		if delta.size_bytes > MAX_DELTA_BYTES {
			return Err(Error::Native("delta exceeds size limit".into()));
		}

		let delta_part = downloads_dir.join(format!("{}.lkdelta.part", &delta.sha256_hex[..16]));
		let transferred = self.stream_to_file_resumable(
			&delta.url,
			&delta_part,
			delta.size_bytes,
			Some(delta.size_bytes),
		)?;
		let (delta_sha, delta_len) = sha256_file(&delta_part)?;

		if delta_len != delta.size_bytes || !delta_sha.eq_ignore_ascii_case(&delta.sha256_hex) {
			let _ = std::fs::remove_file(&delta_part);

			return Err(Error::Native("delta hash mismatch".into()));
		}

		if let Some(sig) = delta.signature.as_deref() {
			verifier.verify_digest_signature(&delta_sha, sig)?;
		}

		let patched_tmp = final_path.with_extension("patched.tmp");
		let mut base_file = File::open(base_path)
			.map_err(|error| Error::Native(format!("open base binary for delta: {error}")))?;
		let delta_file = File::open(&delta_part)
			.map_err(|error| Error::Native(format!("open delta file: {error}")))?;
		let mut out_file = File::create(&patched_tmp)
			.map_err(|error| Error::Native(format!("create patched artifact: {error}")))?;

		let patch_result = leptoskit_codepush::delta::apply_binary_delta_streaming(
			&mut base_file,
			base_len,
			Some(base_sha),
			delta_file,
			&mut out_file,
			artifact.size_bytes,
		);
		let _ = std::fs::remove_file(&delta_part);

		let summary = match patch_result {
			Ok(summary) => summary,
			Err(error) => {
				let _ = std::fs::remove_file(&patched_tmp);
				return Err(Error::Native(format!("delta patch failed: {error}")));
			}
		};

		let _ = out_file.sync_all();
		drop(out_file);

		if summary.target_bytes != artifact.size_bytes
			|| !summary
				.target_hash
				.eq_ignore_ascii_case(&artifact.sha256_hex)
		{
			let _ = std::fs::remove_file(&patched_tmp);

			return Err(Error::Native("reconstructed binary digest mismatch".into()));
		}

		verify_artifact_signature(artifact, &summary.target_hash, verifier, signing_policy)?;
		std::fs::rename(&patched_tmp, final_path)
			.map_err(|error| Error::Native(format!("commit patched artifact: {error}")))?;

		Ok(DownloadedArtifact {
			path: final_path.to_path_buf(),
			sha256_hex: summary.target_hash,
			size_bytes: summary.target_bytes,
			used_delta: true,
			bytes_transferred: transferred,
		})
	}

	fn stream_to_file_resumable(
		&self,
		url: &str,
		part_path: &Path,
		max_bytes: u64,
		expected_total: Option<u64>,
	) -> Result<u64, Error> {
		self.check_scheme(url)?;
		let existing = std::fs::metadata(part_path).map_or(0, |m| m.len());
		let resume_offset = if existing > 0 && existing < max_bytes {
			existing
		} else {
			0
		};

		let mut request = self.agent.get(url);

		if resume_offset > 0 {
			request = request.header("Range", &format!("bytes={resume_offset}-"));
		}

		let mut response = request
			.call()
			.map_err(|error| Error::Native(format!("download {url}: {error}")))?;
		let status = response.status().as_u16();

		let (mut file, mut written) = if status == 206 && resume_offset > 0 {
			let file = OpenOptions::new()
				.append(true)
				.open(part_path)
				.map_err(|error| Error::Native(format!("reopen .part file: {error}")))?;
			(file, resume_offset)
		} else if status == 200 {
			let file = File::create(part_path)
				.map_err(|error| Error::Native(format!("create .part file: {error}")))?;
			(file, 0u64)
		} else {
			return Err(Error::Native(format!(
				"download endpoint returned HTTP {status}"
			)));
		};

		self.progress.reset(expected_total);
		self.progress.set_received(written);

		let mut reader = response.body_mut().as_reader();
		let mut buf = vec![0u8; STREAM_CHUNK_BYTES].into_boxed_slice();
		let mut transferred = 0u64;

		loop {
			let read = reader
				.read(&mut buf)
				.map_err(|error| Error::Native(format!("read response stream: {error}")))?;

			if read == 0 {
				break;
			}

			written = written.saturating_add(read as u64);
			transferred = transferred.saturating_add(read as u64);

			if written > max_bytes {
				return Err(Error::Native(
					"download exceeded declared artifact size".into(),
				));
			}

			file.write_all(&buf[..read])
				.map_err(|error| Error::Native(format!("write download chunk: {error}")))?;

			self.progress.set_received(written);
		}

		let _ = file.sync_all();
		Ok(transferred)
	}

	fn check_scheme(&self, url: &str) -> Result<(), Error> {
		if url.starts_with("https://") || (self.allow_http && url.starts_with("http://")) {
			Ok(())
		} else {
			Err(Error::Native(format!(
				"refusing non-HTTPS update URL: {url}"
			)))
		}
	}
}

fn decode_manifest_response(
	response: &mut ureq::http::Response<ureq::Body>,
) -> Result<SignedReleaseManifest, Error> {
	let mut bytes = Vec::new();
	let mut reader = response
		.body_mut()
		.as_reader()
		.take((MAX_MANIFEST_BYTES + 1) as u64);
	reader
		.read_to_end(&mut bytes)
		.map_err(|error| Error::Native(format!("read manifest body: {error}")))?;

	if bytes.len() > MAX_MANIFEST_BYTES {
		return Err(Error::Native("release manifest exceeds 2 MiB limit".into()));
	}

	serde_json::from_slice(&bytes)
		.map_err(|error| Error::Native(format!("decode release manifest JSON: {error}")))
}

fn verify_artifact_signature(
	artifact: &PlatformArtifact,
	sha256: &str,
	verifier: &Ed25519Verifier,
	policy: PlatformSigningPolicy,
) -> Result<(), Error> {
	match (artifact.signature.as_deref(), policy) {
		(Some(sig), _) => verifier.verify_digest_signature(sha256, sig),
		(None, PlatformSigningPolicy::Required) => Err(Error::Native(
			"update artifact is missing required Ed25519 signature".into(),
		)),
		(None, PlatformSigningPolicy::Optional) => {
			if verifier.has_keys() {
				Err(Error::Native(
					"update artifact is unsigned, but trusted Ed25519 keys are configured".into(),
				))
			} else {
				Ok(())
			}
		}
	}
}

/// Computes a deterministic rollout bucket `0..100` from a stable machine or
/// installation identifier (e.g. store path or machine UUID).
#[must_use]
pub fn deterministic_bucket(seed: &str) -> u8 {
	let digest = Sha256::digest(seed.as_bytes());
	let value = u32::from_le_bytes([digest[0], digest[1], digest[2], digest[3]]);
	(value % 100) as u8
}
