//! Built-in OCI image builder (`leptoskit-cloud-worker build-app`).
//!
//! Ships a default build pipeline so a `leptoskit-cloud-worker` build worker
//! works out of the box without an operator-authored shell script:
//!
//! 1. Reads [`BuildRequest`] from `LEPTOSKIT_BUILD_INPUT`.
//! 2. Ensures a regular, non-symlink `Dockerfile` exists in
//!    `LEPTOSKIT_BUILD_SOURCE`, generating one via `lk generate deploy --target
//!    docker` (or a standard `LeptosKit` multi-stage fallback when `lk` is
//!    unavailable) if the repository doesn't commit its own.
//! 3. Builds and pushes the OCI image to `request.image_repository` using
//!    rootless `BuildKit` (`buildctl-daemonless.sh` / `buildctl`) or `docker
//!    buildx build --push`, importing persistent `BuildKit` cache layers only
//!    when `index.json` exists and rotating exports atomically on success.
//! 4. Extracts the immutable `sha256:…` digest from `BuildKit`'s bounded
//!    metadata file and writes [`BuildOutcome`] JSON to
//!    `LEPTOSKIT_BUILD_OUTPUT`.

use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::time::Instant;

use leptoskit_cloud::archive::Digest;
use leptoskit_cloud::deployments::BuildStep;
use leptoskit_cloud::workers::BuildOutcome;
use leptoskit_cloud::workers::BuildServerOutput;
use leptoskit_cloud::workers::BuiltImage;
use leptoskit_cloud::workers::OffloadedWebAssets;
use leptoskit_cloud::workers::ProcessFacts;
use leptoskit_cloud::workers::WebAssets;
use sha2::Digest as _;
use tokio::io::AsyncReadExt as _;

use crate::command::BuildRequest;

/// Default HTTP port aligned with `lk generate deploy --target docker`.
pub const DEFAULT_APP_PORT: u16 = 3000;

/// Default URL prefix under which static web assets are served when offloaded.
pub const DEFAULT_WEB_ASSETS_PREFIX: &str = "/pkg";

/// The most of one project's `BuildKit` cache that is kept, in MiB, when
/// `--build-cache-max-mib` is not given. Every layer of a Dockerfile is
/// exported, so one build with a large layer can fill the volume every
/// organisation's builds share: a fifth of the 40 GiB the platform gives a
/// build worker leaves room for four more such projects.
pub const DEFAULT_CACHE_MAX_MIB: u64 = 8 * 1024;

/// Maximum metadata file size accepted from `BuildKit` / `docker buildx`.
const MAX_METADATA_BYTES: u64 = 1024 * 1024;

/// Which container image builder backend `build-app` invokes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum BuilderBackend {
	/// Prefer rootless `buildctl-daemonless.sh`, then `buildctl`, then
	/// `docker`.
	#[default]
	Auto,
	/// Rootless `BuildKit` (`buildctl-daemonless.sh` or `buildctl`).
	Buildctl,
	/// Docker Buildx (`docker buildx build --push`).
	Docker,
}

/// Arguments for the built-in `leptoskit-cloud-worker build-app` subcommand.
#[derive(Clone, Debug, clap::Args)]
pub struct BuildAppArgs {
	/// Path to the `BuildRequest` JSON file (defaults to
	/// `LEPTOSKIT_BUILD_INPUT`).
	#[arg(long, env = "LEPTOSKIT_BUILD_INPUT")]
	pub input: PathBuf,
	/// Path where `BuildOutcome` JSON is written (defaults to
	/// `LEPTOSKIT_BUILD_OUTPUT`).
	#[arg(long, env = "LEPTOSKIT_BUILD_OUTPUT")]
	pub output: PathBuf,
	/// Source directory to build (defaults to `LEPTOSKIT_BUILD_SOURCE` or `.`).
	#[arg(long, env = "LEPTOSKIT_BUILD_SOURCE")]
	pub source: Option<PathBuf>,
	/// Persistent cache directory (defaults to `LEPTOSKIT_BUILD_CACHE_DIR`).
	#[arg(long, env = "LEPTOSKIT_BUILD_CACHE_DIR")]
	pub cache_dir: Option<PathBuf>,
	/// The most of this project's `BuildKit` cache that is kept, in MiB. An
	/// export larger than it is removed once the build has succeeded: the
	/// build's result doesn't change, and its next build is only slower.
	#[arg(
		long,
		env = "LEPTOSKIT_BUILD_CACHE_MAX_MIB",
		default_value_t = DEFAULT_CACHE_MAX_MIB
	)]
	pub cache_max_mib: u64,
	/// Container builder backend to invoke.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_BUILDER_BACKEND",
		value_enum,
		default_value_t = BuilderBackend::Auto
	)]
	pub backend: BuilderBackend,
	/// Path to the `lk` / `leptoskit` CLI used to generate a Dockerfile when
	/// the project does not include one.
	#[arg(long, env = "LEPTOSKIT_CLOUD_BUILDER_LK_BIN", default_value = "lk")]
	pub lk_bin: PathBuf,
	/// Optional target OCI platform (e.g. `linux/amd64` or `linux/arm64`).
	#[arg(long, env = "LEPTOSKIT_CLOUD_BUILDER_PLATFORM")]
	pub platform: Option<String>,
	/// Push to an HTTP (non-TLS) cluster-local registry such as Zot.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_BUILDER_INSECURE_REGISTRY",
		default_value_t = false
	)]
	pub insecure_registry: bool,
	/// Port the app server listens on inside the container (default 3000).
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_BUILDER_PORT",
		default_value_t = DEFAULT_APP_PORT
	)]
	pub port: u16,
	/// Optional external sandbox runner executable (for example a
	/// `Firecracker`, `Kata`, or `bwrap` wrapper) invoked directly without
	/// shell interpolation as `<sandbox_runner> <builder_program>
	/// <builder_args...>`.
	#[arg(long, env = "LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER")]
	pub sandbox_runner: Option<PathBuf>,
	/// Optional OCI registry `BuildKit` cache reference (for example
	/// `registry.example.com/leptoskit/cache:org-app`).
	#[arg(long, env = "LEPTOSKIT_BUILD_CACHE_REGISTRY_REF")]
	pub cache_registry_ref: Option<String>,
	/// Optional S3/R2 bucket for remote `BuildKit` layer caching. Must be set
	/// alongside `--cache-s3-endpoint` and `--cache-s3-region`.
	#[arg(long, env = "LEPTOSKIT_BUILD_CACHE_S3_BUCKET")]
	pub cache_s3_bucket: Option<String>,
	/// Optional HTTPS S3/R2 endpoint URL for remote `BuildKit` layer caching.
	#[arg(long, env = "LEPTOSKIT_BUILD_CACHE_S3_ENDPOINT")]
	pub cache_s3_endpoint: Option<String>,
	/// Optional S3/R2 signing region for remote `BuildKit` layer caching.
	#[arg(long, env = "LEPTOSKIT_BUILD_CACHE_S3_REGION")]
	pub cache_s3_region: Option<String>,
	/// Optional directory containing static web assets (such as
	/// `target/site/pkg`) to hash into a deterministic manifest for
	/// CDN/object-storage offload.
	#[arg(long, env = "LEPTOSKIT_BUILD_WEB_ASSETS_DIR")]
	pub web_assets_dir: Option<PathBuf>,
	/// Optional staging directory where content-addressed static asset blobs
	/// (`blobs/sha256/<hash>`) and `manifest.json` are written for offload.
	#[arg(long, env = "LEPTOSKIT_BUILD_WEB_ASSETS_STAGING_DIR")]
	pub web_assets_staging_dir: Option<PathBuf>,
	/// Public URL prefix served by the edge for offloaded static web assets
	/// (default `/pkg`).
	#[arg(
		long,
		env = "LEPTOSKIT_BUILD_WEB_ASSETS_PREFIX",
		default_value = DEFAULT_WEB_ASSETS_PREFIX
	)]
	pub web_assets_prefix: String,
}

/// Validated S3-compatible remote `BuildKit` cache target (e.g. Cloudflare R2
/// or Backblaze B2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3BuildCache {
	pub bucket: String,
	pub endpoint_url: String,
	pub region: String,
	pub name: String,
}

/// Validated remote `BuildKit` cache configuration (OCI registry and/or S3/R2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteCache {
	pub registry_ref: Option<String>,
	pub s3: Option<S3BuildCache>,
}

/// Final `(program, args)` invocation passed directly to `Command::new` with
/// zero shell interpolation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandInvocation {
	pub program: PathBuf,
	pub args: Vec<String>,
}

/// One content-addressed static web asset file discovered for edge offload.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WebAssetEntry {
	/// Relative POSIX path under the assets directory (e.g. `app.wasm`).
	pub path: String,
	/// Lowercase SHA-256 hex digest of the file contents.
	pub sha256: String,
	/// Content-addressed blob path (e.g. `blobs/sha256/<hex>`).
	pub blob: String,
	/// File size in bytes.
	pub bytes: u64,
}

/// Deterministic manifest describing static web assets staged for edge/CDN
/// offload.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WebAssetManifest {
	/// Public URL prefix served by the edge (for example `/pkg`).
	pub prefix: String,
	/// Sorted static asset entries.
	pub files: Vec<WebAssetEntry>,
	/// Combined size of all static asset files, in bytes.
	pub total_bytes: u64,
}

/// Wraps `(program, args)` under an optional external sandbox runner
/// (`<runner> <program> <args...>`). Never invokes a shell.
#[must_use]
pub fn wrap_with_sandbox_runner(
	sandbox_runner: Option<&Path>,
	program: &Path,
	args: Vec<String>,
) -> CommandInvocation {
	if let Some(runner) = sandbox_runner {
		let mut wrapped = Vec::with_capacity(args.len() + 1);
		wrapped.push(program.to_string_lossy().into_owned());
		wrapped.extend(args);
		CommandInvocation {
			program: runner.to_path_buf(),
			args: wrapped,
		}
	} else {
		CommandInvocation {
			program: program.to_path_buf(),
			args,
		}
	}
}

/// Runs the built-in OCI app builder. Always attempts to write a structured
/// [`BuildOutcome`] JSON to `args.output` so the worker reports actionable
/// step timings and error messages back to the control plane.
///
/// # Errors
///
/// Returns an error string when the build fails or `args.output` cannot be
/// written.
pub async fn run(args: BuildAppArgs) -> Result<(), String> {
	let input_bytes = tokio::fs::read(&args.input)
		.await
		.map_err(|error| format!("couldn't read {}: {error}", args.input.display()))?;
	let request: BuildRequest = serde_json::from_slice(&input_bytes)
		.map_err(|error| format!("invalid build input JSON: {error}"))?;
	let source = args
		.source
		.clone()
		.unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

	let mut steps = Vec::new();
	let outcome = match build_and_push(&args, &request, &source, &mut steps).await {
		Ok(output) => BuildOutcome::Succeeded(output),
		Err(reason) => BuildOutcome::Failed { reason, steps },
	};

	let encoded = serde_json::to_vec_pretty(&outcome)
		.map_err(|error| format!("couldn't serialize build outcome: {error}"))?;
	tokio::fs::write(&args.output, encoded)
		.await
		.map_err(|error| format!("couldn't write {}: {error}", args.output.display()))?;

	match outcome {
		BuildOutcome::Succeeded(_) => Ok(()),
		BuildOutcome::Failed { reason, .. } => Err(reason),
		BuildOutcome::Stopped => Err("build stopped".to_owned()),
	}
}

/// Resolved local `BuildKit` cache paths for one build invocation.
#[derive(Debug, Clone)]
struct CachePlan {
	live_dir: PathBuf,
	import_existing: bool,
	export_temp: PathBuf,
	/// The most of the cache that is kept, in bytes.
	max_bytes: u64,
}

/// Validated inputs for a single container image build invocation.
struct BuildContext<'a> {
	source: &'a Path,
	dockerfile: PathBuf,
	push_tag: String,
	platform: Option<&'a str>,
	insecure_registry: bool,
	metadata_path: &'a Path,
	cache: Option<&'a CachePlan>,
	remote_cache: &'a RemoteCache,
	sandbox_runner: Option<&'a Path>,
}

async fn build_and_push(
	args: &BuildAppArgs,
	request: &BuildRequest,
	source: &Path,
	steps: &mut Vec<BuildStep>,
) -> Result<BuildServerOutput, String> {
	let push_tag = format!(
		"{}:d-{}",
		request.image_repository, request.deployment.number
	);
	let cache_scope = format!(
		"{}-{}",
		sanitize_cache_id(&request.deployment.organization),
		sanitize_cache_id(&request.deployment.project),
	);
	let remote_cache = validate_inputs(args, source, &push_tag, &cache_scope)?;
	let dockerfile = ensure_dockerfile(args, request, source, steps).await?;
	let resolved = resolve_backend(args.backend)?;

	if matches!(resolved, ResolvedBackend::Docker) && args.insecure_registry {
		return Err(
			"--insecure-registry requires the buildctl backend; configure an insecure registry in \
			 Docker Buildx's buildkitd config instead"
				.to_owned(),
		);
	}

	let metadata_file = tempfile::Builder::new()
		.prefix("lk-build-meta-")
		.suffix(".json")
		.tempfile()
		.map_err(|error| format!("couldn't create build metadata temp file: {error}"))?;
	let cache = prepare_cache_plan(
		args.cache_dir.as_deref(),
		request.deployment.number,
		args.cache_max_mib.saturating_mul(1024 * 1024),
	)
	.await?;

	let ctx = BuildContext {
		source,
		dockerfile,
		push_tag,
		platform: args.platform.as_deref(),
		insecure_registry: args.insecure_registry,
		metadata_path: metadata_file.path(),
		cache: cache.as_ref(),
		remote_cache: &remote_cache,
		sandbox_runner: args.sandbox_runner.as_deref(),
	};

	let build_started = Instant::now();
	let status = invoke_backend(&resolved, &ctx).await?;
	steps.push(BuildStep {
		name: "container build & push".to_owned(),
		millis: elapsed_millis(build_started),
		cached_percent: None,
	});

	if !status.success() {
		cleanup_cache_export(cache.as_ref()).await;

		return Err(describe_exit_status(status));
	}

	rotate_cache_export(cache.as_ref()).await;
	let digest = read_metadata_digest(metadata_file.path()).await?;

	let web_assets = if let Some(raw_assets_dir) = &args.web_assets_dir {
		let assets_dir = resolve_assets_dir(source, raw_assets_dir)?;
		let staging_dir = args.web_assets_staging_dir.clone();
		let prefix = validate_web_assets_prefix(&args.web_assets_prefix)?;
		let assets_started = Instant::now();
		let offloaded = tokio::task::spawn_blocking(move || {
			collect_and_stage_web_assets(&assets_dir, staging_dir.as_deref(), &prefix)
		})
		.await
		.map_err(|error| format!("static web assets staging task failed: {error}"))??;
		steps.push(BuildStep {
			name: "stage static web assets".to_owned(),
			millis: elapsed_millis(assets_started),
			cached_percent: None,
		});
		Some(offloaded)
	} else {
		Some(WebAssets::InImage {
			path: "/app/dist".to_owned(),
		})
	};

	Ok(build_server_output_with_assets(
		request,
		digest,
		args.port,
		steps.clone(),
		web_assets,
	))
}

fn validate_inputs(
	args: &BuildAppArgs,
	source: &Path,
	push_tag: &str,
	cache_scope: &str,
) -> Result<RemoteCache, String> {
	if args.port == 0 {
		return Err("builder port must be non-zero".to_owned());
	}

	validate_csv_safe("image tag", push_tag)?;
	validate_csv_safe("source path", &source.to_string_lossy())?;

	if let Some(platform) = &args.platform {
		validate_platform(platform)?;
	}

	if let Some(cache_dir) = &args.cache_dir {
		validate_csv_safe("cache path", &cache_dir.to_string_lossy())?;
	}

	if let Some(runner) = &args.sandbox_runner {
		validate_sandbox_runner(runner)?;
	}

	if args.web_assets_dir.is_some() {
		validate_web_assets_prefix(&args.web_assets_prefix)?;
	}

	resolve_remote_cache(args, cache_scope)
}

fn validate_sandbox_runner(runner: &Path) -> Result<(), String> {
	let raw = runner.to_string_lossy();
	if raw.trim().is_empty()
		|| raw
			.chars()
			.any(|character| character.is_control() || character == '\0')
	{
		return Err("sandbox runner path must be non-empty without control characters".to_owned());
	}

	Ok(())
}

fn validate_registry_cache_ref(value: &str) -> Result<String, String> {
	validate_csv_safe("cache registry reference", value)?;
	let valid = !value.is_empty()
		&& value.len() <= 255
		&& value.bytes().all(|byte| {
			byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'/' | b':' | b'@')
		});
	if !valid {
		return Err(format!(
			"invalid cache registry reference `{value}` (expected OCI reference without \
			 whitespace)"
		));
	}

	Ok(value.to_owned())
}

fn validate_s3_bucket(bucket: &str) -> Result<String, String> {
	validate_csv_safe("S3 cache bucket", bucket)?;
	let valid = (3..=63).contains(&bucket.len())
		&& !bucket.starts_with(['-', '.'])
		&& !bucket.ends_with(['-', '.'])
		&& bucket.bytes().all(|byte| {
			byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'.')
		});
	if !valid {
		return Err(format!(
			"invalid S3 cache bucket `{bucket}` (expected 3..=63 lowercase \
			 alphanumeric/hyphen/dot characters)"
		));
	}

	Ok(bucket.to_owned())
}

fn validate_s3_endpoint(endpoint: &str) -> Result<String, String> {
	validate_csv_safe("S3 cache endpoint", endpoint)?;
	let parsed = url::Url::parse(endpoint)
		.map_err(|_| format!("invalid S3 cache endpoint URL `{endpoint}`"))?;
	let is_loopback = parsed
		.host_str()
		.is_some_and(|host| matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]"));
	let scheme_ok = parsed.scheme() == "https" || (parsed.scheme() == "http" && is_loopback);
	if !scheme_ok
		|| parsed.host_str().is_none()
		|| !parsed.username().is_empty()
		|| parsed.password().is_some()
		|| parsed.query().is_some()
		|| parsed.fragment().is_some()
	{
		return Err(format!(
			"S3 cache endpoint `{endpoint}` must be an HTTPS URL without embedded credentials, \
			 query, or fragment"
		));
	}

	Ok(endpoint.trim_end_matches('/').to_owned())
}

fn validate_s3_region(region: &str) -> Result<String, String> {
	validate_csv_safe("S3 cache region", region)?;
	let valid = !region.is_empty()
		&& region.len() <= 64
		&& region
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
	if !valid {
		return Err(format!(
			"invalid S3 cache region `{region}` (expected alphanumeric/hyphen identifier)"
		));
	}

	Ok(region.to_owned())
}

fn resolve_remote_cache(args: &BuildAppArgs, cache_scope: &str) -> Result<RemoteCache, String> {
	let registry_ref = args
		.cache_registry_ref
		.as_deref()
		.map(validate_registry_cache_ref)
		.transpose()?;
	let any_s3 = args.cache_s3_bucket.is_some()
		|| args.cache_s3_endpoint.is_some()
		|| args.cache_s3_region.is_some();
	let s3 = if any_s3 {
		let bucket = args.cache_s3_bucket.as_deref().ok_or_else(|| {
			"S3 remote build cache requires --cache-s3-bucket, --cache-s3-endpoint, and \
			 --cache-s3-region"
				.to_owned()
		})?;
		let endpoint = args.cache_s3_endpoint.as_deref().ok_or_else(|| {
			"S3 remote build cache requires --cache-s3-bucket, --cache-s3-endpoint, and \
			 --cache-s3-region"
				.to_owned()
		})?;
		let region = args.cache_s3_region.as_deref().ok_or_else(|| {
			"S3 remote build cache requires --cache-s3-bucket, --cache-s3-endpoint, and \
			 --cache-s3-region"
				.to_owned()
		})?;
		let name = sanitize_cache_id(cache_scope);
		validate_csv_safe("S3 cache scope", &name)?;
		Some(S3BuildCache {
			bucket: validate_s3_bucket(bucket)?,
			endpoint_url: validate_s3_endpoint(endpoint)?,
			region: validate_s3_region(region)?,
			name,
		})
	} else {
		None
	};

	Ok(RemoteCache { registry_ref, s3 })
}

fn validate_web_assets_prefix(prefix: &str) -> Result<String, String> {
	if prefix.is_empty()
		|| !prefix.starts_with('/')
		|| prefix.contains("..")
		|| prefix
			.chars()
			.any(|c| c.is_control() || c.is_whitespace() || matches!(c, '?' | '#'))
	{
		return Err(format!(
			"invalid web assets URL prefix `{prefix}` (expected a path starting with `/`)"
		));
	}

	let normalized = if prefix == "/" {
		"/".to_owned()
	} else {
		prefix.trim_end_matches('/').to_owned()
	};
	Ok(normalized)
}

fn resolve_assets_dir(source: &Path, raw: &Path) -> Result<PathBuf, String> {
	if raw.is_absolute() {
		return Ok(raw.to_path_buf());
	}

	for component in raw.components() {
		if matches!(component, Component::ParentDir) {
			return Err(format!(
				"relative web assets directory `{}` must not traverse outside the source tree",
				raw.display()
			));
		}
	}

	Ok(source.join(raw))
}

/// Discovers static web assets under `assets_dir`, hashes every regular file
/// with SHA-256 into a deterministic [`WebAssetManifest`], optionally writes
/// content-addressed blobs and `manifest.json` into `staging_dir`, and returns
/// [`WebAssets::Offloaded`].
///
/// Rejects symlinks to prevent an untrusted repository from exfiltrating files
/// outside its build tree.
///
/// # Errors
///
/// Returns an error string if `assets_dir` is missing or a symlink, contains a
/// symlink, or cannot be read/staged.
pub fn collect_and_stage_web_assets(
	assets_dir: &Path,
	staging_dir: Option<&Path>,
	prefix: &str,
) -> Result<WebAssets, String> {
	let prefix = validate_web_assets_prefix(prefix)?;
	let root_meta = std::fs::symlink_metadata(assets_dir).map_err(|error| {
		format!(
			"couldn't inspect web assets directory `{}`: {error}",
			assets_dir.display()
		)
	})?;
	if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
		return Err(format!(
			"web assets directory `{}` must be a regular directory, not a symlink or file",
			assets_dir.display()
		));
	}

	let mut files = Vec::new();
	let mut stack = vec![assets_dir.to_path_buf()];
	let mut staged_blobs: Vec<(PathBuf, String)> = Vec::new();

	while let Some(dir) = stack.pop() {
		let entries = std::fs::read_dir(&dir)
			.map_err(|error| format!("couldn't read `{}`: {error}", dir.display()))?;
		for entry in entries {
			let entry = entry
				.map_err(|error| format!("couldn't read entry in `{}`: {error}", dir.display()))?;
			let path = entry.path();
			let meta = std::fs::symlink_metadata(&path)
				.map_err(|error| format!("couldn't stat `{}`: {error}", path.display()))?;
			let file_type = meta.file_type();
			if file_type.is_symlink() {
				return Err(format!(
					"web assets directory must not contain symlinks: `{}`",
					path.display()
				));
			}
			if file_type.is_dir() {
				stack.push(path);
			} else if file_type.is_file() {
				let bytes = std::fs::read(&path)
					.map_err(|error| format!("couldn't read `{}`: {error}", path.display()))?;
				let sha256 = hex::encode(sha2::Sha256::digest(&bytes));
				let rel = path
					.strip_prefix(assets_dir)
					.map_err(|_| "web asset escaped root directory".to_owned())?;
				let rel_posix = rel
					.components()
					.map(|component| component.as_os_str().to_string_lossy().into_owned())
					.collect::<Vec<_>>()
					.join("/");
				let blob = format!("blobs/sha256/{sha256}");
				staged_blobs.push((path, sha256.clone()));
				files.push(WebAssetEntry {
					path: rel_posix,
					sha256,
					blob,
					bytes: bytes.len() as u64,
				});
			}
		}
	}

	files.sort_by(|left, right| left.path.cmp(&right.path));
	let total_bytes: u64 = files.iter().map(|entry| entry.bytes).sum();
	let file_count = files.len() as u64;
	let manifest = WebAssetManifest {
		prefix: prefix.clone(),
		files,
		total_bytes,
	};
	let manifest_bytes = serde_json::to_vec_pretty(&manifest)
		.map_err(|error| format!("couldn't serialize web asset manifest: {error}"))?;
	let manifest_digest = format!(
		"sha256:{}",
		hex::encode(sha2::Sha256::digest(&manifest_bytes))
	);

	if let Some(stage) = staging_dir {
		let blobs_dir = stage.join("blobs/sha256");
		std::fs::create_dir_all(&blobs_dir).map_err(|error| {
			format!(
				"couldn't create web asset staging directory `{}`: {error}",
				blobs_dir.display()
			)
		})?;
		for (source_path, sha256) in staged_blobs {
			let dest = blobs_dir.join(sha256);
			if !dest.exists() {
				std::fs::copy(&source_path, &dest).map_err(|error| {
					format!(
						"couldn't stage `{}` to `{}`: {error}",
						source_path.display(),
						dest.display()
					)
				})?;
			}
		}
		std::fs::write(stage.join("manifest.json"), &manifest_bytes).map_err(|error| {
			format!(
				"couldn't write web asset manifest to `{}`: {error}",
				stage.display()
			)
		})?;
	}

	Ok(WebAssets::Offloaded(Box::new(OffloadedWebAssets {
		prefix,
		manifest_digest,
		file_count,
		total_bytes,
		location: staging_dir.map(|path| path.display().to_string()),
	})))
}

fn validate_csv_safe(label: &str, value: &str) -> Result<(), String> {
	if value.is_empty()
		|| value
			.chars()
			.any(|character| matches!(character, ',' | '\n' | '\r' | '\0'))
	{
		return Err(format!(
			"{label} contains forbidden characters (comma or control byte)"
		));
	}

	Ok(())
}

fn validate_platform(platform: &str) -> Result<(), String> {
	validate_csv_safe("platform", platform)?;
	let parts: Vec<&str> = platform.split('/').collect();
	let valid = (2..=3).contains(&parts.len())
		&& parts.iter().all(|part| {
			!part.is_empty()
				&& part
					.bytes()
					.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
		});

	if !valid {
		return Err(format!(
			"invalid OCI platform `{platform}` (expected `os/arch`, e.g. `linux/amd64`)"
		));
	}

	Ok(())
}

async fn prepare_cache_plan(
	cache_dir: Option<&Path>,
	deployment_number: u64,
	max_bytes: u64,
) -> Result<Option<CachePlan>, String> {
	let Some(root) = cache_dir else {
		return Ok(None);
	};

	let live_dir = root.join("buildkit");
	let export_temp = root.join(format!(
		"buildkit-export-{}-{deployment_number}",
		std::process::id()
	));
	tokio::fs::create_dir_all(root)
		.await
		.map_err(|error| format!("couldn't prepare build cache directory: {error}"))?;
	let _ = tokio::fs::remove_dir_all(&export_temp).await;
	let import_existing = live_dir.join("index.json").is_file();

	Ok(Some(CachePlan {
		live_dir,
		import_existing,
		export_temp,
		max_bytes,
	}))
}

async fn cleanup_cache_export(cache: Option<&CachePlan>) {
	if let Some(plan) = cache {
		let _ = tokio::fs::remove_dir_all(&plan.export_temp).await;
	}
}

/// Whether `directory` holds more of the cache than `plan` keeps, or a
/// size that can't be known: one that can't is never what keeps an export
/// on the volume. A directory that isn't there holds nothing.
async fn too_large(plan: &CachePlan, directory: &Path) -> bool {
	let (directory, max_bytes) = (directory.to_owned(), plan.max_bytes);

	tokio::task::spawn_blocking(move || {
		std::fs::symlink_metadata(&directory).is_ok()
			&& crate::run::bytes_under(&directory).is_none_or(|bytes| bytes > max_bytes)
	})
	.await
	.unwrap_or(true)
}

/// Throws `directory` away, with whatever a build made unreadable in it.
async fn discard(directory: &Path) {
	let directory = directory.to_owned();

	let _ = tokio::task::spawn_blocking(move || crate::run::remove_all(&directory)).await;
}

/// Promotes a freshly exported local `BuildKit` cache into `live_dir` with a
/// two-step rename (`live_dir -> backup`, `export_temp -> live_dir`) so a
/// failed or incomplete build never corrupts the last good cache and a failed
/// second rename rolls back to `backup`. An export too large to keep is
/// thrown away instead: by now the build has succeeded, and its cache is only
/// a saving for the next build.
async fn rotate_cache_export(cache: Option<&CachePlan>) {
	let Some(plan) = cache else {
		return;
	};

	if !plan.export_temp.join("index.json").is_file() {
		let _ = tokio::fs::remove_dir_all(&plan.export_temp).await;

		return;
	}

	if too_large(plan, &plan.export_temp).await {
		discard(&plan.export_temp).await;

		// Nor may what an earlier build kept stay, if a larger maximum
		// let it grow past this one.
		if too_large(plan, &plan.live_dir).await {
			discard(&plan.live_dir).await;
		}

		return;
	}

	let backup = plan.live_dir.with_extension("old");
	let _ = tokio::fs::remove_dir_all(&backup).await;
	let had_live = plan.live_dir.exists();

	if had_live && tokio::fs::rename(&plan.live_dir, &backup).await.is_err() {
		let _ = tokio::fs::remove_dir_all(&plan.export_temp).await;

		return;
	}

	if tokio::fs::rename(&plan.export_temp, &plan.live_dir)
		.await
		.is_ok()
	{
		let _ = tokio::fs::remove_dir_all(&backup).await;
	} else if had_live {
		let _ = tokio::fs::rename(&backup, &plan.live_dir).await;
	}
}

fn push_remote_cache_args(
	args: &mut Vec<String>,
	remote: &RemoteCache,
	import_flag: &str,
	export_flag: &str,
	insecure_registry: bool,
) {
	if let Some(registry_ref) = &remote.registry_ref {
		let mut import_spec = format!("type=registry,ref={registry_ref}");
		let mut export_spec = format!("type=registry,ref={registry_ref},mode=max");
		if insecure_registry {
			import_spec.push_str(",registry.insecure=true");
			export_spec.push_str(",registry.insecure=true");
		}
		args.push(import_flag.to_owned());
		args.push(import_spec);
		args.push(export_flag.to_owned());
		args.push(export_spec);
	}

	if let Some(s3) = &remote.s3 {
		let base = format!(
			"type=s3,region={},bucket={},endpoint_url={},name={},use_path_style=true",
			s3.region, s3.bucket, s3.endpoint_url, s3.name
		);
		args.push(import_flag.to_owned());
		args.push(base.clone());
		args.push(export_flag.to_owned());
		args.push(format!("{base},mode=max"));
	}
}

fn buildctl_invocation(program: &Path, ctx: &BuildContext<'_>) -> CommandInvocation {
	let filename = ctx
		.dockerfile
		.file_name()
		.and_then(|name| name.to_str())
		.unwrap_or("Dockerfile");
	let mut args = vec![
		"build".to_owned(),
		"--frontend".to_owned(),
		"dockerfile.v0".to_owned(),
		"--local".to_owned(),
		format!("context={}", ctx.source.display()),
		"--local".to_owned(),
		format!(
			"dockerfile={}",
			ctx.dockerfile.parent().unwrap_or(ctx.source).display()
		),
		"--opt".to_owned(),
		format!("filename={filename}"),
		"--metadata-file".to_owned(),
		ctx.metadata_path.display().to_string(),
	];

	if let Some(platform) = ctx.platform {
		args.push("--opt".to_owned());
		args.push(format!("platform={platform}"));
	}

	let mut output_spec = format!("type=image,name={},push=true", ctx.push_tag);
	if ctx.insecure_registry {
		output_spec.push_str(",registry.insecure=true");
	}
	args.push("--output".to_owned());
	args.push(output_spec);

	if let Some(cache) = ctx.cache {
		if cache.import_existing {
			args.push("--import-cache".to_owned());
			args.push(format!("type=local,src={}", cache.live_dir.display()));
		}

		args.push("--export-cache".to_owned());
		args.push(format!(
			"type=local,dest={},mode=max",
			cache.export_temp.display()
		));
	}

	push_remote_cache_args(
		&mut args,
		ctx.remote_cache,
		"--import-cache",
		"--export-cache",
		ctx.insecure_registry,
	);

	wrap_with_sandbox_runner(ctx.sandbox_runner, program, args)
}

fn docker_buildx_invocation(ctx: &BuildContext<'_>) -> CommandInvocation {
	let mut args = vec![
		"buildx".to_owned(),
		"build".to_owned(),
		"--push".to_owned(),
		"--file".to_owned(),
		ctx.dockerfile.display().to_string(),
		"--tag".to_owned(),
		ctx.push_tag.clone(),
		"--metadata-file".to_owned(),
		ctx.metadata_path.display().to_string(),
	];

	if let Some(platform) = ctx.platform {
		args.push("--platform".to_owned());
		args.push(platform.to_owned());
	}

	if let Some(cache) = ctx.cache {
		if cache.import_existing {
			args.push("--cache-from".to_owned());
			args.push(format!("type=local,src={}", cache.live_dir.display()));
		}

		args.push("--cache-to".to_owned());
		args.push(format!(
			"type=local,dest={},mode=max",
			cache.export_temp.display()
		));
	}

	push_remote_cache_args(
		&mut args,
		ctx.remote_cache,
		"--cache-from",
		"--cache-to",
		false,
	);

	args.push(ctx.source.display().to_string());

	wrap_with_sandbox_runner(ctx.sandbox_runner, Path::new("docker"), args)
}

async fn invoke_backend(
	backend: &ResolvedBackend,
	ctx: &BuildContext<'_>,
) -> Result<ExitStatus, String> {
	let invocation = match backend {
		ResolvedBackend::Buildctl(program) => buildctl_invocation(program, ctx),
		ResolvedBackend::Docker => docker_buildx_invocation(ctx),
	};
	tokio::process::Command::new(&invocation.program)
		.kill_on_drop(true)
		.args(&invocation.args)
		.current_dir(ctx.source)
		.status()
		.await
		.map_err(|error| format!("couldn't run {}: {error}", invocation.program.display()))
}

async fn read_metadata_digest(path: &Path) -> Result<Digest, String> {
	let file = tokio::fs::File::open(path)
		.await
		.map_err(|error| format!("container builder did not write metadata file: {error}"))?;
	let mut bytes = Vec::new();
	file.take(MAX_METADATA_BYTES + 1)
		.read_to_end(&mut bytes)
		.await
		.map_err(|error| format!("couldn't read build metadata file: {error}"))?;

	if bytes.len() as u64 > MAX_METADATA_BYTES {
		return Err("container builder metadata file exceeded 1 MiB limit".to_owned());
	}

	extract_digest_from_metadata(&bytes)
}

fn describe_exit_status(status: ExitStatus) -> String {
	match status.code() {
		Some(code) => format!("container build exited with status {code}"),
		None => "container build was terminated by a signal".to_owned(),
	}
}

fn elapsed_millis(started: Instant) -> u64 {
	u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

async fn ensure_dockerfile(
	args: &BuildAppArgs,
	request: &BuildRequest,
	source: &Path,
	steps: &mut Vec<BuildStep>,
) -> Result<PathBuf, String> {
	let existing = source.join("Dockerfile");

	if let Ok(meta) = tokio::fs::symlink_metadata(&existing).await {
		if meta.file_type().is_file() {
			return Ok(existing);
		}

		return Err(
			"repository Dockerfile must be a regular file, not a symlink or directory".to_owned(),
		);
	}

	let started = Instant::now();
	let generated = tokio::process::Command::new(&args.lk_bin)
		.kill_on_drop(true)
		.args(["generate", "deploy", "--target", "docker"])
		.current_dir(source)
		.status()
		.await;
	let millis = elapsed_millis(started);

	if let Ok(status) = generated
		&& status.success()
		&& tokio::fs::symlink_metadata(&existing)
			.await
			.is_ok_and(|meta| meta.file_type().is_file())
	{
		steps.push(BuildStep {
			name: "lk generate deploy --target docker".to_owned(),
			millis,
			cached_percent: None,
		});

		return Ok(existing);
	}

	let locked = source.join("Cargo.lock").is_file();
	let cache_scope = format!(
		"{}-{}",
		sanitize_cache_id(&request.deployment.organization),
		sanitize_cache_id(&request.deployment.project),
	);
	let fallback = render_fallback_dockerfile(&request.toolchain, args.port, locked, &cache_scope);
	tokio::fs::write(&existing, fallback)
		.await
		.map_err(|error| format!("couldn't write fallback Dockerfile: {error}"))?;
	steps.push(BuildStep {
		name: "generate default Dockerfile".to_owned(),
		millis,
		cached_percent: None,
	});

	Ok(existing)
}

fn sanitize_cache_id(raw: &str) -> String {
	let cleaned: String = raw
		.chars()
		.filter(|character| character.is_ascii_alphanumeric() || *character == '-')
		.take(32)
		.collect();

	if cleaned.is_empty() {
		"app".to_owned()
	} else {
		cleaned
	}
}

#[derive(Debug, PartialEq, Eq)]
enum ResolvedBackend {
	Buildctl(PathBuf),
	Docker,
}

fn resolve_backend(requested: BuilderBackend) -> Result<ResolvedBackend, String> {
	match requested {
		BuilderBackend::Buildctl => {
			find_on_path("buildctl-daemonless.sh")
				.or_else(|| find_on_path("buildctl"))
				.map(ResolvedBackend::Buildctl)
				.ok_or_else(|| "buildctl-daemonless.sh / buildctl not found on PATH".to_owned())
		}
		BuilderBackend::Docker => {
			find_on_path("docker")
				.map(|_| ResolvedBackend::Docker)
				.ok_or_else(|| "docker not found on PATH".to_owned())
		}
		BuilderBackend::Auto => {
			find_on_path("buildctl-daemonless.sh")
				.or_else(|| find_on_path("buildctl"))
				.map(ResolvedBackend::Buildctl)
				.or_else(|| find_on_path("docker").map(|_| ResolvedBackend::Docker))
				.ok_or_else(|| {
					"no OCI image builder found on PATH (install rootless buildkit \
					 `buildctl-daemonless.sh` / `buildctl`, or `docker buildx`, or supply \
					 --build-command)"
						.to_owned()
				})
		}
	}
}

fn find_on_path(binary: &str) -> Option<PathBuf> {
	let path_var = std::env::var_os("PATH")?;

	std::env::split_paths(&path_var)
		.map(|dir| dir.join(binary))
		.find(|candidate| candidate.is_file())
}

/// Parses a `BuildKit` / `docker buildx` `--metadata-file` JSON document and
/// extracts the pushed image's `sha256:…` digest.
///
/// # Errors
///
/// Returns an error if the JSON is malformed, omits `containerimage.digest`,
/// or contains an invalid digest.
pub fn extract_digest_from_metadata(bytes: &[u8]) -> Result<Digest, String> {
	let value: serde_json::Value = serde_json::from_slice(bytes)
		.map_err(|error| format!("invalid build metadata JSON: {error}"))?;
	let raw = value
		.get("containerimage.digest")
		.and_then(serde_json::Value::as_str)
		.ok_or_else(|| "build metadata JSON is missing `containerimage.digest`".to_owned())?;

	raw.parse::<Digest>()
		.map_err(|error| format!("invalid image digest `{raw}` in build metadata: {error}"))
}

/// Constructs the [`BuildServerOutput`] for a built image from `request`,
/// defaulting web assets to `InImage { path: "/app/dist" }`.
#[must_use]
pub fn build_server_output(
	request: &BuildRequest,
	digest: Digest,
	port: u16,
	steps: Vec<BuildStep>,
) -> BuildServerOutput {
	build_server_output_with_assets(
		request,
		digest,
		port,
		steps,
		Some(WebAssets::InImage {
			path: "/app/dist".to_owned(),
		}),
	)
}

/// Constructs the [`BuildServerOutput`] for a built image with an explicit
/// `web_assets` payload (in-image or offloaded static assets).
#[must_use]
pub fn build_server_output_with_assets(
	request: &BuildRequest,
	digest: Digest,
	port: u16,
	steps: Vec<BuildStep>,
	web_assets: Option<WebAssets>,
) -> BuildServerOutput {
	let mut processes = vec![ProcessFacts {
		name: "app".to_owned(),
		image: None,
		command: Vec::new(),
		args: Vec::new(),
		port,
		ready_path: "/readyz".to_owned(),
		live_path: "/healthz".to_owned(),
	}];

	for (name, service) in &request.app.services {
		// One that runs elsewhere, or that the cloud serves itself, is no
		// process of the app's.
		if service.remote || service.hosted.is_some() {
			continue;
		}

		processes.push(ProcessFacts {
			name: name.clone(),
			image: None,
			command: Vec::new(),
			args: Vec::new(),
			port,
			ready_path: "/readyz".to_owned(),
			live_path: "/healthz".to_owned(),
		});
	}

	BuildServerOutput {
		image: BuiltImage {
			repository: request.image_repository.clone(),
			digest,
		},
		processes,
		web_assets,
		migrations: Vec::new(),
		steps,
	}
}

fn builder_image_for_toolchain(toolchain: &str) -> String {
	let trimmed = toolchain.trim();

	if trimmed.is_empty() || trimmed == "stable" {
		return "rust:1-bookworm".to_owned();
	}

	if trimmed
		.bytes()
		.all(|byte| byte.is_ascii_digit() || byte == b'.')
		&& trimmed.contains('.')
	{
		return format!("rust:{trimmed}-bookworm");
	}

	"rustlang/rust:nightly-bookworm".to_owned()
}

/// Generates a minimal multi-stage Rust/LeptosKit Dockerfile when a project
/// does not commit its own and `lk generate deploy` is unavailable.
#[must_use]
pub fn render_fallback_dockerfile(
	toolchain: &str,
	port: u16,
	locked: bool,
	cache_scope: &str,
) -> String {
	let image_tag = builder_image_for_toolchain(toolchain);
	let lock_flag = if locked { " --locked" } else { "" };
	let scope = sanitize_cache_id(cache_scope);

	format!(
		"# syntax=docker/dockerfile:1\nFROM {image_tag} AS builder\nWORKDIR /src\nCOPY . .\nRUN \
		 --mount=type=cache,id=cargo-{scope},target=/usr/local/cargo/registry \
		 \\\n\t--mount=type=cache,id=target-{scope},target=/src/target \\\n\tBIN=$(cargo build \
		 --release{lock_flag} --message-format=json \\\n\t| sed -n \
		 's/.*\"executable\":\"\\([^\"]*\\)\".*/\\1/p' | tail -n 1) \\\n\t&& test -n \"$BIN\" && \
		 cp \"$BIN\" /usr/local/bin/server\n\nFROM debian:bookworm-slim\nRUN apt-get update && \
		 apt-get install -y --no-install-recommends ca-certificates \\\n\t&& rm -rf \
		 /var/lib/apt/lists/*\nCOPY --from=builder /usr/local/bin/server \
		 /usr/local/bin/server\nUSER 65532:65532\nENV PORT={port} LEPTOS_SITE_ADDR=0.0.0.0:{port} \
		 LEPTOS_SITE_ROOT=/app/dist\nEXPOSE {port}\nENTRYPOINT [\"/usr/local/bin/server\"]\n"
	)
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeMap;

	use leptoskit_cloud::deployments::AppFacts;
	use leptoskit_cloud::deployments::ServiceFacts;
	use leptoskit_cloud::workers::DeploymentRef;

	use super::*;

	const CUSTOM_PORT: u16 = 8080;

	/// The most of the cache a plan of the tests keeps: a kibibyte.
	const MAX: u64 = 1024;

	fn sample_args(dir: &Path) -> BuildAppArgs {
		BuildAppArgs {
			input: dir.join("in.json"),
			output: dir.join("out.json"),
			source: Some(dir.to_path_buf()),
			cache_dir: None,
			cache_max_mib: DEFAULT_CACHE_MAX_MIB,
			backend: BuilderBackend::Auto,
			lk_bin: PathBuf::from("lk"),
			platform: None,
			insecure_registry: false,
			port: DEFAULT_APP_PORT,
			sandbox_runner: None,
			cache_registry_ref: None,
			cache_s3_bucket: None,
			cache_s3_endpoint: None,
			cache_s3_region: None,
			web_assets_dir: None,
			web_assets_staging_dir: None,
			web_assets_prefix: DEFAULT_WEB_ASSETS_PREFIX.to_owned(),
		}
	}

	/// A cache of `bytes` in all, as `BuildKit` writes one: an index and
	/// a layer.
	async fn a_cache(directory: &Path, bytes: u64) {
		tokio::fs::create_dir_all(directory.join("blobs/sha256"))
			.await
			.expect("mkdir");
		tokio::fs::write(directory.join("index.json"), b"{}")
			.await
			.expect("write");
		tokio::fs::write(
			directory.join("blobs/sha256/layer"),
			vec![0_u8; (bytes - 2) as usize],
		)
		.await
		.expect("a layer");
	}

	/// The plan of the `deployment`'s build for a cache of [`MAX`] at most.
	async fn the_plan(dir: &Path, deployment: u64) -> CachePlan {
		prepare_cache_plan(Some(dir), deployment, MAX)
			.await
			.expect("plan")
			.expect("some")
	}

	fn sample_request() -> BuildRequest {
		let mut services = BTreeMap::new();
		services.insert(
			"api".to_owned(),
			ServiceFacts {
				remote: false,
				public: true,
				isolated: false,
				database: false,
				..ServiceFacts::default()
			},
		);
		services.insert(
			"notifications".to_owned(),
			ServiceFacts {
				public: true,
				hosted: Some(leptoskit_cloud::deployments::HostedService::Notifications),
				..ServiceFacts::default()
			},
		);
		services.insert(
			"external".to_owned(),
			ServiceFacts {
				remote: true,
				public: false,
				isolated: false,
				database: false,
				..ServiceFacts::default()
			},
		);

		BuildRequest {
			deployment: DeploymentRef {
				organization: "ana".to_owned(),
				project: "notes".to_owned(),
				environment: "production".to_owned(),
				number: 7,
			},
			digest: Digest::of(b"source"),
			toolchain: "stable".to_owned(),
			targets: vec!["server".to_owned(), "web".to_owned()],
			image_repository: "zot.registry.svc.cluster.local:5000/ana/notes".to_owned(),
			app: AppFacts {
				database: None,
				live: false,
				services,
			},
		}
	}

	#[test]
	fn extracts_digest_from_buildkit_metadata_json() {
		let digest = Digest::of(b"oci-manifest");
		let json = format!(r#"{{"containerimage.digest":"{}"}}"#, digest.as_str());

		assert_eq!(
			extract_digest_from_metadata(json.as_bytes()).expect("parses"),
			digest
		);
		assert!(extract_digest_from_metadata(b"{}").is_err());
		assert!(
			extract_digest_from_metadata(br#"{"containerimage.digest":"not-a-digest"}"#).is_err()
		);
	}

	#[test]
	fn build_server_output_includes_app_and_local_services_only() {
		// Neither a remote service nor one the cloud hosts is built.
		let request = sample_request();
		let digest = Digest::of(b"image");
		let output = build_server_output(&request, digest.clone(), DEFAULT_APP_PORT, Vec::new());

		assert_eq!(output.image.repository, request.image_repository);
		assert_eq!(output.image.digest, digest);

		let names: Vec<&str> = output
			.processes
			.iter()
			.map(|process| process.name.as_str())
			.collect();

		assert_eq!(names, vec!["app", "api"]);
		assert_eq!(output.processes[0].port, DEFAULT_APP_PORT);
		assert_eq!(output.processes[0].ready_path, "/readyz");
		assert_eq!(output.processes[0].live_path, "/healthz");
	}

	#[test]
	fn fallback_dockerfile_maps_toolchains_locks_and_scopes_cache_ids() {
		let stable = render_fallback_dockerfile("stable", DEFAULT_APP_PORT, true, "ana-notes");

		assert!(stable.contains("FROM rust:1-bookworm AS builder"));
		assert!(stable.contains("cargo build --release --locked --message-format=json"));
		assert!(stable.contains("id=cargo-ana-notes"));
		assert!(stable.contains("LEPTOS_SITE_ADDR=0.0.0.0:3000"));
		assert!(stable.contains("USER 65532:65532"));

		let pinned = render_fallback_dockerfile("1.86.0", CUSTOM_PORT, false, "org-app");
		assert!(pinned.contains("FROM rust:1.86.0-bookworm AS builder"));
		assert!(!pinned.contains("--locked"));

		let nightly = render_fallback_dockerfile("nightly-2026-10-21", DEFAULT_APP_PORT, true, "a");
		assert!(nightly.contains("FROM rustlang/rust:nightly-bookworm AS builder"));
	}

	#[test]
	fn validates_platforms_and_rejects_csv_injection() {
		assert!(validate_platform("linux/amd64").is_ok());
		assert!(validate_platform("linux/arm/v7").is_ok());
		assert!(validate_platform("linux/amd64,output=bad").is_err());
		assert!(validate_platform("linux").is_err());
		assert!(validate_csv_safe("tag", "repo:tag,push=false").is_err());
	}

	#[test]
	fn sandbox_runner_and_remote_cache_build_command_args_safely() {
		let dir = tempfile::tempdir().expect("tempdir");
		let mut args = sample_args(dir.path());
		args.sandbox_runner = Some(PathBuf::from("/usr/local/bin/lk-microvm-run"));
		args.cache_registry_ref = Some("registry.example.com/cache:ana-notes".to_owned());
		args.cache_s3_bucket = Some("lk-build-cache".to_owned());
		args.cache_s3_endpoint = Some("https://r2.example.com/".to_owned());
		args.cache_s3_region = Some("auto".to_owned());

		let remote = validate_inputs(
			&args,
			dir.path(),
			"registry.example.com/ana/notes:d-7",
			"ana-notes",
		)
		.expect("valid remote cache");
		assert_eq!(
			remote.registry_ref.as_deref(),
			Some("registry.example.com/cache:ana-notes")
		);
		let s3 = remote.s3.as_ref().expect("s3 cache");
		assert_eq!(s3.endpoint_url, "https://r2.example.com");

		let ctx = BuildContext {
			source: dir.path(),
			dockerfile: dir.path().join("Dockerfile"),
			push_tag: "registry.example.com/ana/notes:d-7".to_owned(),
			platform: Some("linux/amd64"),
			insecure_registry: false,
			metadata_path: Path::new("/tmp/meta.json"),
			cache: None,
			remote_cache: &remote,
			sandbox_runner: args.sandbox_runner.as_deref(),
		};

		let buildctl = buildctl_invocation(Path::new("/usr/bin/buildctl"), &ctx);
		assert_eq!(
			buildctl.program,
			PathBuf::from("/usr/local/bin/lk-microvm-run")
		);
		assert_eq!(buildctl.args[0], "/usr/bin/buildctl");
		assert!(buildctl.args.windows(2).any(|w| {
			w == [
				"--import-cache",
				"type=registry,ref=registry.example.com/cache:ana-notes",
			]
		}));
		assert!(buildctl.args.windows(2).any(|w| {
			w == [
				"--export-cache",
				"type=registry,ref=registry.example.com/cache:ana-notes,mode=max",
			]
		}));
		assert!(buildctl.args.windows(2).any(|w| {
			w == [
				"--import-cache",
				"type=s3,region=auto,bucket=lk-build-cache,endpoint_url=https://r2.example.com,name=ana-notes,use_path_style=true",
			]
		}));
		assert!(buildctl.args.windows(2).any(|w| {
			w == [
				"--export-cache",
				"type=s3,region=auto,bucket=lk-build-cache,endpoint_url=https://r2.example.com,name=ana-notes,use_path_style=true,mode=max",
			]
		}));

		let docker = docker_buildx_invocation(&ctx);
		assert_eq!(
			docker.program,
			PathBuf::from("/usr/local/bin/lk-microvm-run")
		);
		assert_eq!(docker.args[0], "docker");
		assert!(docker.args.windows(2).any(|w| {
			w == [
				"--cache-from",
				"type=s3,region=auto,bucket=lk-build-cache,endpoint_url=https://r2.example.com,name=ana-notes,use_path_style=true",
			]
		}));
		assert!(docker.args.windows(2).any(|w| {
			w == [
				"--cache-to",
				"type=registry,ref=registry.example.com/cache:ana-notes,mode=max",
			]
		}));
	}

	#[test]
	fn remote_cache_and_sandbox_validation_rejects_malformed_inputs() {
		let dir = tempfile::tempdir().expect("tempdir");

		// Incomplete S3 triple fails.
		let mut partial_s3 = sample_args(dir.path());
		partial_s3.cache_s3_bucket = Some("lk-cache".to_owned());
		assert!(validate_inputs(&partial_s3, dir.path(), "repo:d-1", "a-b").is_err());

		// Non-HTTPS remote S3 endpoint fails.
		let mut http_s3 = sample_args(dir.path());
		http_s3.cache_s3_bucket = Some("lk-cache".to_owned());
		http_s3.cache_s3_endpoint = Some("http://r2.example.com".to_owned());
		http_s3.cache_s3_region = Some("auto".to_owned());
		assert!(validate_inputs(&http_s3, dir.path(), "repo:d-1", "a-b").is_err());

		// CSV injection in registry ref fails.
		let mut bad_reg = sample_args(dir.path());
		bad_reg.cache_registry_ref = Some("registry.example.com/cache,mode=min".to_owned());
		assert!(validate_inputs(&bad_reg, dir.path(), "repo:d-1", "a-b").is_err());

		// Control character in sandbox runner fails.
		let mut bad_runner = sample_args(dir.path());
		bad_runner.sandbox_runner = Some(PathBuf::from("/bin/run\nrm"));
		assert!(validate_inputs(&bad_runner, dir.path(), "repo:d-1", "a-b").is_err());

		// Bad web assets prefix fails.
		assert!(validate_web_assets_prefix("pkg").is_err());
		assert!(validate_web_assets_prefix("/pkg/../etc").is_err());
		assert!(validate_web_assets_prefix("/pkg?x=1").is_err());
	}

	#[test]
	fn static_web_assets_are_hashed_deterministically_staged_and_symlink_safe() {
		let dir = tempfile::tempdir().expect("tempdir");
		let assets = dir.path().join("pkg");
		let sub = assets.join("chunks");
		std::fs::create_dir_all(&sub).expect("mkdir");
		std::fs::write(assets.join("app.wasm"), b"wasm-bytes").expect("write wasm");
		std::fs::write(assets.join("app.js"), b"export const ok = true;").expect("write js");
		std::fs::write(sub.join("chunk.css"), b"body{margin:0}").expect("write css");

		let stage_a = dir.path().join("stage-a");
		let stage_b = dir.path().join("stage-b");
		let first =
			collect_and_stage_web_assets(&assets, Some(&stage_a), "/pkg/").expect("stage first");
		let second =
			collect_and_stage_web_assets(&assets, Some(&stage_b), "/pkg").expect("stage second");

		let WebAssets::Offloaded(first_offloaded) = first else {
			panic!("expected Offloaded");
		};
		let WebAssets::Offloaded(second_offloaded) = second else {
			panic!("expected Offloaded");
		};

		assert_eq!(first_offloaded.prefix, "/pkg");
		assert_eq!(
			first_offloaded.manifest_digest,
			second_offloaded.manifest_digest
		);
		assert!(first_offloaded.manifest_digest.starts_with("sha256:"));
		assert_eq!(first_offloaded.file_count, 3);
		assert_eq!(
			first_offloaded.total_bytes,
			(b"wasm-bytes".len() + b"export const ok = true;".len() + b"body{margin:0}".len())
				as u64
		);
		assert_eq!(
			first_offloaded.location.as_deref(),
			Some(stage_a.to_str().unwrap())
		);

		let manifest: WebAssetManifest = serde_json::from_slice(
			&std::fs::read(stage_a.join("manifest.json")).expect("manifest.json"),
		)
		.expect("parse manifest");
		assert_eq!(
			manifest
				.files
				.iter()
				.map(|f| f.path.as_str())
				.collect::<Vec<_>>(),
			vec!["app.js", "app.wasm", "chunks/chunk.css"]
		);
		for entry in &manifest.files {
			assert!(
				stage_a.join(&entry.blob).is_file(),
				"missing {}",
				entry.blob
			);
		}

		// Symlinks inside the assets directory are rejected to prevent
		// exfiltration.
		#[cfg(unix)]
		{
			let secret = dir.path().join("secret.txt");
			std::fs::write(&secret, b"top-secret").expect("secret");
			std::os::unix::fs::symlink(&secret, assets.join("leak.txt")).expect("symlink");
			let err = collect_and_stage_web_assets(&assets, None, "/pkg")
				.expect_err("must reject symlink");
			assert!(err.contains("symlink"), "{err}");
		}

		// Relative path traversal outside source is rejected.
		assert!(resolve_assets_dir(dir.path(), Path::new("../outside")).is_err());
	}

	#[tokio::test]
	async fn cache_plan_imports_only_when_index_json_exists_and_rotates_atomically() {
		let dir = tempfile::tempdir().expect("tempdir");
		let initial = prepare_cache_plan(Some(dir.path()), 1, MAX)
			.await
			.expect("plan")
			.expect("some");
		assert!(!initial.import_existing);

		// Simulate BuildKit exporting cache to export_temp.
		tokio::fs::create_dir_all(&initial.export_temp)
			.await
			.expect("mkdir");
		tokio::fs::write(initial.export_temp.join("index.json"), b"{}")
			.await
			.expect("write");
		rotate_cache_export(Some(&initial)).await;

		assert!(dir.path().join("buildkit/index.json").is_file());
		assert!(!initial.export_temp.exists());

		let second = prepare_cache_plan(Some(dir.path()), 2, MAX)
			.await
			.expect("plan")
			.expect("some");
		assert!(second.import_existing);
	}

	#[tokio::test]
	async fn an_export_larger_than_the_maximum_is_not_kept() {
		let dir = tempfile::tempdir().expect("tempdir");

		// One byte over the maximum, after a build that succeeded.
		let plan = the_plan(dir.path(), 1).await;
		a_cache(&plan.export_temp, MAX + 1).await;
		rotate_cache_export(Some(&plan)).await;
		assert!(!plan.live_dir.exists(), "the export was kept");
		assert!(!plan.export_temp.exists(), "the export was left behind");

		// The maximum itself is kept.
		let plan = the_plan(dir.path(), 2).await;
		a_cache(&plan.export_temp, MAX).await;
		rotate_cache_export(Some(&plan)).await;
		assert!(plan.live_dir.join("index.json").is_file());
		assert!(!plan.export_temp.exists());
	}

	#[tokio::test]
	async fn the_cache_kept_before_stays_while_it_is_within_the_maximum() {
		let dir = tempfile::tempdir().expect("tempdir");
		// An earlier build's cache, within the maximum.
		a_cache(&dir.path().join("buildkit"), MAX / 2).await;

		// This build's is too large to keep. The build has succeeded, and
		// the earlier cache is still a saving for the next build.
		let plan = the_plan(dir.path(), 1).await;
		a_cache(&plan.export_temp, MAX * 2).await;
		rotate_cache_export(Some(&plan)).await;

		assert_eq!(
			crate::run::bytes_under(&plan.live_dir),
			Some(MAX / 2),
			"what stays isn't the cache kept before"
		);
		assert!(!plan.export_temp.exists());
	}

	#[tokio::test]
	async fn a_cache_kept_before_that_is_over_the_maximum_goes_too() {
		let dir = tempfile::tempdir().expect("tempdir");
		// Kept by an earlier build, under a larger maximum.
		a_cache(&dir.path().join("buildkit"), MAX * 4).await;

		let plan = the_plan(dir.path(), 1).await;
		a_cache(&plan.export_temp, MAX * 2).await;
		rotate_cache_export(Some(&plan)).await;

		assert_eq!(crate::run::bytes_under(dir.path()), Some(0));
	}

	#[tokio::test]
	async fn an_export_whose_size_cannot_be_known_is_not_kept() {
		use std::os::unix::fs::PermissionsExt as _;

		// Root reads what a build made unreadable, so for it the size is
		// known, and the export within the maximum: nothing to see here.
		if rustix::process::geteuid().as_raw() == 0 {
			return;
		}

		let dir = tempfile::tempdir().expect("tempdir");
		let plan = the_plan(dir.path(), 1).await;
		a_cache(&plan.export_temp, MAX / 2).await;
		let hidden = plan.export_temp.join("blobs");
		tokio::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(0o000))
			.await
			.expect("unreadable");

		rotate_cache_export(Some(&plan)).await;

		assert!(!plan.live_dir.exists(), "the export was kept");
	}

	#[tokio::test]
	async fn ensure_dockerfile_rejects_symlink() {
		let dir = tempfile::tempdir().expect("tempdir");
		let outside = dir.path().join("outside");
		tokio::fs::write(&outside, b"FROM scratch\n")
			.await
			.expect("write");
		#[cfg(unix)]
		std::os::unix::fs::symlink(&outside, dir.path().join("Dockerfile")).expect("symlink");

		let args = sample_args(dir.path());
		let mut steps = Vec::new();
		let err = ensure_dockerfile(&args, &sample_request(), dir.path(), &mut steps)
			.await
			.expect_err("must reject symlink Dockerfile");
		assert!(err.contains("symlink"), "{err}");
	}
}
