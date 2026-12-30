//! Self-hostable native auto-update server (`updater_router`) and filesystem
//! [`NativeReleaseStore`] with automatic `LKD2` binary delta generation,
//! Ed25519 signing, HTTP `Range` serving, and automatic old-release pruning.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::Path as AxumPath;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;

use crate::Error;
use crate::feed::ArtifactFormat;
use crate::feed::DeltaArtifact;
use crate::feed::PlatformArtifact;
use crate::feed::ReleaseManifest;
use crate::feed::TargetPlatformId;
use crate::feed::UpdateChannel;
use crate::feed::is_newer_version;
use crate::signing::PlatformSigningPolicy;
use crate::signing::SignedReleaseManifest;
use crate::signing::SigningPolicy;
use crate::signing::UpdaterSigningKey;
use crate::signing::sha256_file;
use crate::staging::CleanupReport;
use crate::staging::RetentionPolicy;
use crate::staging::path_size;
use crate::staging::sanitize_segment;

/// Input describing one platform binary/archive to publish into a
/// [`NativeReleaseStore`].
#[derive(Debug, Clone)]
pub struct PublishArtifactInput {
	/// Target desktop architecture.
	pub target: TargetPlatformId,
	/// Path to the built binary, `.app.tar.gz`, `.exe`, `.AppImage`, etc.
	pub file_path: PathBuf,
	/// Optional override for the artifact format (inferred from filename if `None`).
	pub format: Option<ArtifactFormat>,
	/// Whether the binary/bundle carries a valid OS-native code signature.
	pub os_signed: bool,
}

/// Options for publishing a multi-platform desktop release into
/// [`NativeReleaseStore`].
#[derive(Debug, Clone)]
pub struct PublishReleaseOptions {
	/// Release `SemVer` string (e.g. `"2.0.0"`).
	pub version: String,
	/// Target channel (`Stable`, `Beta`, `Canary`, or custom).
	pub channel: UpdateChannel,
	/// Optional release notes.
	pub notes: Option<String>,
	/// Whether clients should force-update immediately.
	pub mandatory: bool,
	/// Optional minimum required version (older versions auto-force).
	pub minimum_version: Option<String>,
	/// Optional staged rollout percentage (`0..=100`).
	pub rollout_percent: Option<u8>,
	/// Public base URL that clients will download artifacts/deltas from
	/// (e.g. `"https://updates.example.com"`).
	pub public_base_url: String,
	/// Allow cleartext `http://` in generated URLs (local dev/tests only).
	pub allow_http: bool,
	/// Generate compact `LKD2` binary delta patches against the previous
	/// release on this channel for each target (default `true`).
	pub generate_deltas: bool,
	/// Signing policy enforced at publish time (defaults to macOS & Windows
	/// signed, Linux optional).
	pub signing_policy: SigningPolicy,
}

impl PublishReleaseOptions {
	/// Creates default release options for `version`, `channel`, and `public_base_url`.
	#[must_use]
	pub fn new(
		version: impl Into<String>,
		channel: UpdateChannel,
		public_base_url: impl Into<String>,
	) -> Self {
		Self {
			version: version.into(),
			channel,
			notes: None,
			mandatory: false,
			minimum_version: None,
			rollout_percent: None,
			public_base_url: public_base_url.into(),
			allow_http: false,
			generate_deltas: true,
			signing_policy: SigningPolicy::default(),
		}
	}
}

/// Filesystem-backed release store powering self-hosted [`updater_router`]
/// instances and `lk updater release` / `lk updater serve` / `lk updater prune`.
///
/// Directory layout:
/// ```text
/// <root>/
///   <channel>/
///     manifest.json                 # Active signed release manifest
///     releases/
///       <version>/
///         manifest.json             # Archived signed manifest
///         artifacts/<target>/<file> # Platform installer/binary
///         deltas/<target>/<base_sha256>.lkdelta
/// ```
#[derive(Debug, Clone)]
pub struct NativeReleaseStore {
	root: PathBuf,
}

impl NativeReleaseStore {
	/// Opens or creates a release store at `root`.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] if the directory cannot be created.
	pub fn open(root: impl AsRef<Path>) -> Result<Self, Error> {
		let root = root.as_ref().to_path_buf();
		fs::create_dir_all(&root)
			.map_err(|error| Error::Native(format!("create release store dir: {error}")))?;
		Ok(Self { root })
	}

	/// Root directory of the store.
	#[must_use]
	pub fn root(&self) -> &Path {
		&self.root
	}

	/// Publishes a new desktop release, computing streaming SHA-256 hashes,
	/// generating `LKD2` binary delta patches against the previous release per
	/// target, signing artifacts and manifest with `signing_key`, and enforcing
	/// per-OS signing policies.
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidArgument`] or [`Error::Native`] if validation,
	/// signing, delta generation, or filesystem I/O fails.
	pub fn publish(
		&self,
		options: &PublishReleaseOptions,
		artifacts: &[PublishArtifactInput],
		signing_key: Option<&UpdaterSigningKey>,
	) -> Result<SignedReleaseManifest, Error> {
		if artifacts.is_empty() {
			return Err(Error::InvalidArgument);
		}

		let _ = crate::feed::SemVer::parse(&options.version)?;

		if let Some(min) = &options.minimum_version {
			let _ = crate::feed::SemVer::parse(min)?;
		}

		let channel_dir = self.channel_dir(&options.channel);
		let previous_manifest = self.latest_manifest(&options.channel).ok().flatten();
		let version_seg = sanitize_segment(&options.version);
		let release_dir = channel_dir.join("releases").join(&version_seg);
		fs::create_dir_all(&release_dir)
			.map_err(|error| Error::Native(format!("create release dir: {error}")))?;

		let base_url = options.public_base_url.trim_end_matches('/');
		let mut manifest_artifacts = BTreeMap::new();

		for input in artifacts {
			let policy = options.signing_policy.for_target(input.target);

			if policy == PlatformSigningPolicy::Required && signing_key.is_none() {
				return Err(Error::Native(format!(
					"target {} requires a signed release, but no Ed25519 signing key was supplied",
					input.target.as_str()
				)));
			}

			let target_str = input.target.as_str();
			let filename = input
				.file_path
				.file_name()
				.and_then(|s| s.to_str())
				.map(sanitize_segment)
				.ok_or(Error::InvalidArgument)?;
			let format = input
				.format
				.unwrap_or_else(|| ArtifactFormat::infer_from_name(&filename));

			let artifact_dir = release_dir.join("artifacts").join(target_str);
			fs::create_dir_all(&artifact_dir)
				.map_err(|error| Error::Native(format!("create artifact dir: {error}")))?;
			let dest_file = artifact_dir.join(&filename);
			fs::copy(&input.file_path, &dest_file)
				.map_err(|error| Error::Native(format!("copy artifact file: {error}")))?;

			let (sha256, size_bytes) = sha256_file(&dest_file)?;
			let signature = signing_key.map(|key| key.sign_sha256(&sha256));

			// Generate compact LKD2 binary delta against the previous release's
			// artifact for this target when smaller than the full binary.
			let mut deltas = Vec::new();

			if options.generate_deltas
				&& let Some(prev) = previous_manifest.as_ref()
				&& let Some(prev_artifact) = prev.manifest.artifacts.get(&input.target)
				&& !prev_artifact.sha256_hex.eq_ignore_ascii_case(&sha256)
				&& let Some(prev_file) = self.find_artifact_file(
					&options.channel,
					&prev.manifest.version,
					input.target,
					prev_artifact,
				) && let Ok(delta_entry) = build_delta_entry(
				&prev_file,
				&prev_artifact.sha256_hex,
				&dest_file,
				&sha256,
				&release_dir.join("deltas").join(target_str),
				&format!(
					"{base_url}/{}/{version_seg}/deltas/{target_str}/{}.lkdelta",
					options.channel.as_str(),
					prev_artifact.sha256_hex
				),
				signing_key,
			) {
				deltas.push(delta_entry);
			}

			let artifact_url = format!(
				"{base_url}/{}/{version_seg}/artifacts/{target_str}/{filename}",
				options.channel.as_str()
			);
			manifest_artifacts.insert(
				input.target,
				PlatformArtifact {
					url: artifact_url,
					sha256_hex: sha256,
					size_bytes,
					signature,
					format,
					filename: Some(filename),
					os_signed: input.os_signed,
					deltas,
				},
			);
		}

		let now = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map_or(0, |d| d.as_secs());
		let manifest = ReleaseManifest {
			version: options.version.clone(),
			channel: options.channel.clone(),
			notes: options.notes.clone(),
			mandatory: options.mandatory,
			minimum_version: options.minimum_version.clone(),
			rollout_percent: options.rollout_percent,
			published_unix: Some(now),
			artifacts: manifest_artifacts,
		};
		manifest.validate_with_http(options.allow_http)?;

		let signed = match signing_key {
			Some(key) => key.sign_manifest(manifest)?,
			None => SignedReleaseManifest::unsigned(manifest),
		};

		let json = serde_json::to_vec_pretty(&signed)
			.map_err(|error| Error::Native(format!("encode signed manifest: {error}")))?;
		write_atomic(&release_dir.join("manifest.json"), &json)?;
		write_atomic(&channel_dir.join("manifest.json"), &json)?;

		Ok(signed)
	}

	/// Reads the active [`SignedReleaseManifest`] for `channel`.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] on malformed JSON or I/O error.
	pub fn latest_manifest(
		&self,
		channel: &UpdateChannel,
	) -> Result<Option<SignedReleaseManifest>, Error> {
		let path = self.channel_dir(channel).join("manifest.json");

		if !path.is_file() {
			return Ok(None);
		}

		let bytes = fs::read(&path)
			.map_err(|error| Error::Native(format!("read channel manifest: {error}")))?;
		let signed = serde_json::from_slice(&bytes)
			.map_err(|error| Error::Native(format!("decode channel manifest: {error}")))?;
		Ok(Some(signed))
	}

	/// Lists all archived releases on `channel`, sorted newest first.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] on I/O failure.
	pub fn list_releases(
		&self,
		channel: &UpdateChannel,
	) -> Result<Vec<SignedReleaseManifest>, Error> {
		let releases_dir = self.channel_dir(channel).join("releases");

		if !releases_dir.is_dir() {
			return Ok(Vec::new());
		}

		let mut releases = Vec::new();

		for entry in fs::read_dir(&releases_dir)
			.map_err(|error| Error::Native(format!("list releases dir: {error}")))?
		{
			let entry = entry.map_err(|error| Error::Native(format!("read entry: {error}")))?;
			let manifest_path = entry.path().join("manifest.json");

			if manifest_path.is_file()
				&& let Ok(bytes) = fs::read(&manifest_path)
				&& let Ok(signed) = serde_json::from_slice::<SignedReleaseManifest>(&bytes)
			{
				releases.push(signed);
			}
		}
		releases.sort_by(|a, b| {
			let va = crate::feed::SemVer::parse(&a.manifest.version).ok();
			let vb = crate::feed::SemVer::parse(&b.manifest.version).ok();
			vb.cmp(&va)
		});
		Ok(releases)
	}

	/// Prunes old archived releases and deltas on `channel` according to
	/// `policy`, always preserving the active release and at least
	/// `policy.retain_previous_versions` prior releases.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] on filesystem I/O failure.
	pub fn prune(
		&self,
		channel: &UpdateChannel,
		policy: &RetentionPolicy,
	) -> Result<CleanupReport, Error> {
		let active_version = self
			.latest_manifest(channel)?
			.map(|s| sanitize_segment(&s.manifest.version));
		let releases = self.list_releases(channel)?;
		let releases_dir = self.channel_dir(channel).join("releases");
		let keep_total = policy.retain_previous_versions.saturating_add(1);

		let mut report = CleanupReport::default();
		let mut kept_count = 0usize;
		let mut kept_bytes = 0u64;

		for release in releases {
			let seg = sanitize_segment(&release.manifest.version);
			let dir = releases_dir.join(&seg);
			let size = path_size(&dir);
			let is_active = active_version.as_deref() == Some(seg.as_str());

			let within_count = kept_count < keep_total;
			let within_budget = policy.max_cache_bytes == 0
				|| kept_bytes.saturating_add(size) <= policy.max_cache_bytes;

			if is_active || (within_count && within_budget) {
				kept_count += 1;
				kept_bytes = kept_bytes.saturating_add(size);
			} else if dir.exists() && fs::remove_dir_all(&dir).is_ok() {
				report.removed_backups += 1;
				report.freed_bytes = report.freed_bytes.saturating_add(size);
			}
		}

		Ok(report)
	}

	fn channel_dir(&self, channel: &UpdateChannel) -> PathBuf {
		self.root.join(sanitize_segment(channel.as_str()))
	}

	fn artifact_path(
		&self,
		channel: &UpdateChannel,
		version: &str,
		target: TargetPlatformId,
		filename: &str,
	) -> PathBuf {
		self.channel_dir(channel)
			.join("releases")
			.join(sanitize_segment(version))
			.join("artifacts")
			.join(target.as_str())
			.join(sanitize_segment(filename))
	}

	fn delta_path(
		&self,
		channel: &UpdateChannel,
		version: &str,
		target: TargetPlatformId,
		delta_file: &str,
	) -> PathBuf {
		self.channel_dir(channel)
			.join("releases")
			.join(sanitize_segment(version))
			.join("deltas")
			.join(target.as_str())
			.join(sanitize_segment(delta_file))
	}

	fn find_artifact_file(
		&self,
		channel: &UpdateChannel,
		version: &str,
		target: TargetPlatformId,
		artifact: &PlatformArtifact,
	) -> Option<PathBuf> {
		let name = artifact
			.filename
			.as_deref()
			.or_else(|| artifact.url.rsplit('/').next())?;
		let path = self.artifact_path(channel, version, target, name);
		path.is_file().then_some(path)
	}
}

fn build_delta_entry(
	base_file: &Path,
	base_sha256: &str,
	target_file: &Path,
	target_sha256: &str,
	deltas_dir: &Path,
	delta_url: &str,
	signing_key: Option<&UpdaterSigningKey>,
) -> Result<DeltaArtifact, Error> {
	let base_bytes = fs::read(base_file)
		.map_err(|error| Error::Native(format!("read base binary for delta: {error}")))?;
	let target_bytes = fs::read(target_file)
		.map_err(|error| Error::Native(format!("read target binary for delta: {error}")))?;

	let delta = leptoskit_codepush::delta::create_delta_with_hashes(
		&base_bytes,
		&target_bytes,
		base_sha256.to_owned(),
		target_sha256.to_owned(),
	);
	let wire = delta
		.encode_binary()
		.map_err(|error| Error::Native(format!("encode LKD2 binary delta: {error}")))?;

	// Only publish the delta when it actually saves bandwidth (< 85% of full).
	if wire.len() as u64 >= (target_bytes.len() as u64 * 85) / 100 {
		return Err(Error::Native(
			"delta is not smaller than full artifact".into(),
		));
	}

	fs::create_dir_all(deltas_dir)
		.map_err(|error| Error::Native(format!("create deltas dir: {error}")))?;
	let delta_path = deltas_dir.join(format!("{}.lkdelta", sanitize_segment(base_sha256)));
	write_atomic(&delta_path, &wire)?;

	let delta_sha = crate::signing::sha256_hex(&wire);
	let signature = signing_key.map(|key| key.sign_sha256(&delta_sha));

	Ok(DeltaArtifact {
		base_sha256: base_sha256.to_owned(),
		url: delta_url.to_owned(),
		sha256_hex: delta_sha,
		size_bytes: wire.len() as u64,
		signature,
	})
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Error> {
	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent)
			.map_err(|error| Error::Native(format!("create parent dir: {error}")))?;
	}

	let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
	fs::write(&tmp, bytes).map_err(|error| Error::Native(format!("write temp file: {error}")))?;
	fs::rename(&tmp, path)
		.map_err(|error| Error::Native(format!("commit file {}: {error}", path.display())))?;
	Ok(())
}

/// Builds a self-hostable Axum [`Router`] serving signed desktop auto-update
/// manifests, Electron-style `/check/{target}/{current_version}` probes,
/// resumable `Range` artifact downloads, and `LKD2` binary delta patches.
///
/// Mount at any prefix (for example `/updates`) or standalone:
/// - `GET /{channel}/manifest.json`
/// - `GET /{channel}/check/{target}/{current_version}`
/// - `GET /{channel}/{version}/artifacts/{target}/{filename}`
/// - `GET /{channel}/{version}/deltas/{target}/{filename}`
pub fn updater_router(store: NativeReleaseStore) -> Router {
	Router::new()
		.route("/{channel}/manifest.json", get(get_manifest))
		.route(
			"/{channel}/check/{target}/{current_version}",
			get(check_update),
		)
		.route(
			"/{channel}/{version}/artifacts/{target}/{filename}",
			get(get_artifact),
		)
		.route(
			"/{channel}/{version}/deltas/{target}/{filename}",
			get(get_delta),
		)
		.with_state(Arc::new(store))
}

async fn get_manifest(
	State(store): State<Arc<NativeReleaseStore>>,
	AxumPath(channel): AxumPath<String>,
) -> Response {
	let Ok(channel) = UpdateChannel::parse(&channel) else {
		return StatusCode::BAD_REQUEST.into_response();
	};

	match store.latest_manifest(&channel) {
		Ok(Some(signed)) => (
			StatusCode::OK,
			[(header::CACHE_CONTROL, "public, max-age=60")],
			Json(signed),
		)
			.into_response(),
		Ok(None) => StatusCode::NOT_FOUND.into_response(),
		Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
	}
}

async fn check_update(
	State(store): State<Arc<NativeReleaseStore>>,
	AxumPath((channel, target, current_version)): AxumPath<(String, String, String)>,
) -> Response {
	let (Ok(channel), Ok(target)) = (
		UpdateChannel::parse(&channel),
		TargetPlatformId::parse(&target),
	) else {
		return StatusCode::BAD_REQUEST.into_response();
	};

	if crate::feed::SemVer::parse(&current_version).is_err() {
		return StatusCode::BAD_REQUEST.into_response();
	}

	let Ok(Some(signed)) = store.latest_manifest(&channel) else {
		return StatusCode::NO_CONTENT.into_response();
	};
	let newer = is_newer_version(&current_version, &signed.manifest.version).unwrap_or(false);

	if !newer || signed.manifest.artifact_for(target).is_none() {
		return StatusCode::NO_CONTENT.into_response();
	}

	(
		StatusCode::OK,
		[(header::CACHE_CONTROL, "public, max-age=60")],
		Json(signed),
	)
		.into_response()
}

async fn get_artifact(
	State(store): State<Arc<NativeReleaseStore>>,
	AxumPath((channel, version, target, filename)): AxumPath<(String, String, String, String)>,
	headers: HeaderMap,
) -> Response {
	let (Ok(channel), Ok(target)) = (
		UpdateChannel::parse(&channel),
		TargetPlatformId::parse(&target),
	) else {
		return StatusCode::BAD_REQUEST.into_response();
	};
	let path = store.artifact_path(&channel, &version, target, &filename);
	serve_file_with_range(&path, &headers)
}

async fn get_delta(
	State(store): State<Arc<NativeReleaseStore>>,
	AxumPath((channel, version, target, filename)): AxumPath<(String, String, String, String)>,
	headers: HeaderMap,
) -> Response {
	let (Ok(channel), Ok(target)) = (
		UpdateChannel::parse(&channel),
		TargetPlatformId::parse(&target),
	) else {
		return StatusCode::BAD_REQUEST.into_response();
	};
	let path = store.delta_path(&channel, &version, target, &filename);
	serve_file_with_range(&path, &headers)
}

fn serve_file_with_range(path: &Path, headers: &HeaderMap) -> Response {
	let Ok(bytes) = fs::read(path) else {
		return StatusCode::NOT_FOUND.into_response();
	};
	let total = bytes.len();

	if let Some(range_val) = headers
		.get(header::RANGE)
		.and_then(|v| v.to_str().ok())
		.and_then(|s| s.strip_prefix("bytes="))
		&& let Some((start_str, end_str)) = range_val.split_once('-')
		&& let Ok(start) = start_str.parse::<usize>()
	{
		if start >= total {
			return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
		}
		let end = if end_str.is_empty() {
			total - 1
		} else {
			end_str.parse::<usize>().unwrap_or(total - 1).min(total - 1)
		};

		if start <= end {
			let slice = bytes[start..=end].to_vec();
			let mut response = Response::new(Body::from(slice));
			*response.status_mut() = StatusCode::PARTIAL_CONTENT;
			let resp_headers = response.headers_mut();
			resp_headers.insert(
				header::CONTENT_TYPE,
				HeaderValue::from_static("application/octet-stream"),
			);
			resp_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
			resp_headers.insert(
				header::CACHE_CONTROL,
				HeaderValue::from_static("public, max-age=31536000, immutable"),
			);

			if let Ok(val) = HeaderValue::from_str(&format!("bytes {start}-{end}/{total}")) {
				resp_headers.insert(header::CONTENT_RANGE, val);
			}

			return response;
		}
	}

	let mut response = Response::new(Body::from(bytes));
	*response.status_mut() = StatusCode::OK;
	let resp_headers = response.headers_mut();
	resp_headers.insert(
		header::CONTENT_TYPE,
		HeaderValue::from_static("application/octet-stream"),
	);
	resp_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
	resp_headers.insert(
		header::CACHE_CONTROL,
		HeaderValue::from_static("public, max-age=31536000, immutable"),
	);
	response
}
