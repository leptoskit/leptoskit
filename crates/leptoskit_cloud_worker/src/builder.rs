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
//! 3. Builds the OCI image using rootless `BuildKit` (`buildctl-daemonless.sh`
//!    / `buildctl`) or `docker buildx build`, importing persistent `BuildKit`
//!    cache layers only when `index.json` exists and rotating exports
//!    atomically on success. The image is written to `request.image_layout`,
//!    for the worker to hand over, or without one pushed to
//!    `request.image_repository`.
//! 4. Extracts the immutable `sha256:…` digest from `BuildKit`'s bounded
//!    metadata file and writes [`BuildOutcome`] JSON to
//!    `LEPTOSKIT_BUILD_OUTPUT`.

use std::ffi::OsString;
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
	/// The socket of a `serve-builds` process, to build with a `BuildKit`
	/// daemon of its own that runs in that process's container instead of
	/// this one. The project's cache is then that process's to keep, and
	/// `--cache-dir` isn't used.
	#[arg(long, conflicts_with = "sandbox_runner")]
	pub daemon: Option<PathBuf>,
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
	/// Optional sandbox profile (`rootless-buildkit`, `hardened-container`,
	/// or `external-microvm`). When set to `external-microvm`,
	/// `--sandbox-runner` is mandatory so builds fail closed instead of
	/// silently downgrading to unisolated execution.
	#[arg(long, env = "LEPTOSKIT_CLOUD_BUILDER_SANDBOX_PROFILE")]
	pub sandbox_profile: Option<String>,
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
	/// Optional S3/R2 bucket to upload staged content-addressed static web
	/// assets to via AWS `SigV4` (`HEAD` dedup + immutable `PUT`). Must be set
	/// alongside `--web-assets-s3-endpoint` and `--web-assets-s3-region`.
	#[arg(long, env = "LEPTOSKIT_BUILD_WEB_ASSETS_S3_BUCKET")]
	pub web_assets_s3_bucket: Option<String>,
	/// Optional HTTPS S3/R2 endpoint URL for static web asset uploads.
	#[arg(long, env = "LEPTOSKIT_BUILD_WEB_ASSETS_S3_ENDPOINT")]
	pub web_assets_s3_endpoint: Option<String>,
	/// Optional S3/R2 signing region for static web asset uploads.
	#[arg(long, env = "LEPTOSKIT_BUILD_WEB_ASSETS_S3_REGION")]
	pub web_assets_s3_region: Option<String>,
	/// Optional object-key prefix under the S3/R2 web assets bucket.
	#[arg(long, env = "LEPTOSKIT_BUILD_WEB_ASSETS_S3_PREFIX")]
	pub web_assets_s3_prefix: Option<String>,
	/// Enable verified build mode: emit OCI provenance attestations on push
	/// and attach a DSSE-signed SLSA v1 `VerificationBundle` to the build
	/// output. Fails closed unless `--witness-key-file` is provided.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_BUILDER_VERIFIED",
		default_value_t = false
	)]
	pub verified: bool,
	/// Path to a 32-byte raw or 64-hex Ed25519 signing key file used to sign
	/// in-toto SLSA v1 provenance bundles in verified build mode.
	#[arg(long, env = "LEPTOSKIT_CLOUD_BUILDER_WITNESS_KEY_FILE")]
	pub witness_key_file: Option<PathBuf>,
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
	/// Where to write the image instead of pushing it.
	image_layout: Option<&'a Path>,
	platform: Option<&'a str>,
	insecure_registry: bool,
	verified: bool,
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
	let started_on = chrono::Utc::now();
	let push_tag = format!(
		"{}:d-{}",
		request.image_repository, request.deployment.number
	);
	let cache_scope = cache_scope(request);
	let remote_cache = validate_inputs(args, source, &push_tag, &cache_scope)?;
	let witness_key = load_build_witness_key(args)?;

	if let Some(layout) = &request.image_layout {
		validate_csv_safe("image layout path", &layout.to_string_lossy())?;
	}

	let resolved_dockerfile = ensure_dockerfile(args, request, source, steps).await?;
	let has_service_binaries = resolved_dockerfile.has_service_binaries;
	let dockerfile = resolved_dockerfile.path;
	number_user(&dockerfile).await?;
	let resolved = resolve_backend(args.backend, args.daemon.is_some())?;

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
	// A daemon that keeps its state needs no copy of its cache beside it, and
	// an exported one leaves out the cache mounts, where a Rust build's
	// compiled dependencies are.
	let cache = prepare_cache_plan(
		args.cache_dir
			.as_deref()
			.filter(|_| args.daemon.is_none() && !resolved.starts_a_daemon()),
		request.deployment.number,
		args.cache_max_mib.saturating_mul(1024 * 1024),
	)
	.await?;

	let ctx = BuildContext {
		source,
		dockerfile,
		push_tag,
		image_layout: request.image_layout.as_deref(),
		platform: args.platform.as_deref(),
		insecure_registry: args.insecure_registry,
		verified: args.verified,
		metadata_path: metadata_file.path(),
		cache: cache.as_ref(),
		remote_cache: &remote_cache,
		sandbox_runner: args.sandbox_runner.as_deref(),
	};

	let daemon = start_daemon(&resolved, args, request).await?;
	let build_started = Instant::now();
	let status = invoke_backend(&resolved, daemon.as_ref(), &ctx).await?;
	steps.push(BuildStep {
		name: if request.image_layout.is_some() {
			"container build".to_owned()
		} else {
			"container build & push".to_owned()
		},

		millis: elapsed_millis(build_started),
		cached_percent: None,
	});

	if !status.success() {
		cleanup_cache_export(cache.as_ref()).await;

		return Err(describe_exit_status(status));
	}

	rotate_cache_export(cache.as_ref()).await;
	let digest = read_metadata_digest(metadata_file.path()).await?;

	let web_assets_s3 = resolve_web_assets_s3(args)?;
	let extracted;
	let assets_dir = if let Some(dir) = &args.web_assets_dir {
		Some(resolve_assets_dir(source, dir)?)
	} else if web_assets_s3.is_some() && request.targets.iter().any(|target| target == "web") {
		extracted = extract_image_assets(
			&resolved,
			daemon.as_ref(),
			&ctx,
			&request.image_repository,
			&digest,
		)
		.await?;
		Some(extracted.path().join("pkg"))
	} else {
		None
	};
	let web_assets = if let Some(assets_dir) = assets_dir {
		Some(stage_and_upload_web_assets(args, assets_dir, web_assets_s3, steps).await?)
	} else {
		Some(WebAssets::InImage {
			path: "/app/dist".to_owned(),
		})
	};

	let mut output = build_server_output_for_processes(
		request,
		digest.clone(),
		args.port,
		steps.clone(),
		web_assets,
		has_service_binaries,
	);
	attach_verification_bundle(
		&mut output,
		request,
		&digest,
		started_on,
		witness_key.as_ref(),
	)?;

	Ok(output)
}

async fn stage_and_upload_web_assets(
	args: &BuildAppArgs,
	assets_dir: PathBuf,
	web_assets_s3: Option<crate::s3::S3Target>,
	steps: &mut Vec<BuildStep>,
) -> Result<WebAssets, String> {
	let temp_stage = if web_assets_s3.is_some() && args.web_assets_staging_dir.is_none() {
		Some(
			tempfile::Builder::new()
				.prefix("lk-web-assets-")
				.tempdir()
				.map_err(|error| {
					format!("couldn't create temporary web assets staging dir: {error}")
				})?,
		)
	} else {
		None
	};

	let staging_dir = args
		.web_assets_staging_dir
		.clone()
		.or_else(|| temp_stage.as_ref().map(|dir| dir.path().to_path_buf()));
	let prefix = validate_web_assets_prefix(&args.web_assets_prefix)?;
	let assets_started = Instant::now();
	let stage_for_task = staging_dir.clone();
	let mut offloaded = tokio::task::spawn_blocking(move || {
		collect_and_stage_web_assets(&assets_dir, stage_for_task.as_deref(), &prefix)
	})
	.await
	.map_err(|error| format!("static web assets staging task failed: {error}"))??;
	steps.push(BuildStep {
		name: "stage static web assets".to_owned(),
		millis: elapsed_millis(assets_started),
		cached_percent: None,
	});

	if let (Some(target), Some(stage)) = (web_assets_s3, staging_dir.as_deref()) {
		let upload_started = Instant::now();
		let credentials = crate::s3::S3Credentials::from_env()?;
		let client = crate::s3::S3Client::new(target, credentials)?;
		let summary =
			upload_staged_web_assets(&client, stage, DEFAULT_WEB_ASSETS_UPLOAD_CONCURRENCY).await?;
		steps.push(BuildStep {
			name: "upload static web assets".to_owned(),
			millis: elapsed_millis(upload_started),
			cached_percent: None,
		});

		if let WebAssets::Offloaded(info) = &mut offloaded {
			info.location = Some(summary.location);
		}
	}

	Ok(offloaded)
}

fn load_build_witness_key(
	args: &BuildAppArgs,
) -> Result<Option<ed25519_dalek::SigningKey>, String> {
	if !args.verified {
		return Ok(None);
	}

	let key_path = args.witness_key_file.as_deref().ok_or_else(|| {
		"--verified requires --witness-key-file / LEPTOSKIT_CLOUD_BUILDER_WITNESS_KEY_FILE"
			.to_owned()
	})?;

	crate::provenance::load_witness_signing_key(key_path).map(Some)
}

fn attach_verification_bundle(
	output: &mut BuildServerOutput,
	request: &BuildRequest,
	digest: &Digest,
	started_on: chrono::DateTime<chrono::Utc>,
	witness_key: Option<&ed25519_dalek::SigningKey>,
) -> Result<(), String> {
	let Some(key) = witness_key else {
		return Ok(());
	};

	let bundle = crate::provenance::build_verification_bundle(
		request,
		digest,
		output.web_assets.as_ref(),
		leptoskit_cloud::verify::CloudVerificationMode::Witnessed,
		false,
		crate::provenance::DEFAULT_BUILDER_ID,
		started_on,
		chrono::Utc::now(),
		key,
	)?;
	output.verification = Some(Box::new(bundle));

	Ok(())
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

	if args.verified && args.witness_key_file.is_none() {
		return Err(
			"--verified requires --witness-key-file / LEPTOSKIT_CLOUD_BUILDER_WITNESS_KEY_FILE"
				.to_owned(),
		);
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

	validate_sandbox_profile(
		args.sandbox_profile.as_deref(),
		args.sandbox_runner.as_deref(),
	)?;

	if args.web_assets_dir.is_some() {
		validate_web_assets_prefix(&args.web_assets_prefix)?;
	}

	let _ = resolve_web_assets_s3(args)?;

	resolve_remote_cache(args, cache_scope)
}

fn validate_sandbox_profile(
	profile: Option<&str>,
	sandbox_runner: Option<&Path>,
) -> Result<(), String> {
	let Some(profile) = profile.map(str::trim).filter(|value| !value.is_empty()) else {
		return Ok(());
	};

	match profile {
		"rootless-buildkit" | "hardened-container" => Ok(()),
		"external-microvm" => {
			if sandbox_runner.is_none() {
				return Err(
					"sandbox profile `external-microvm` requires --sandbox-runner / \
					 LEPTOSKIT_CLOUD_BUILDER_SANDBOX_RUNNER"
						.to_owned(),
				);
			}

			Ok(())
		}
		other => Err(format!(
			"unknown sandbox profile `{other}` (expected `rootless-buildkit`, \
			 `hardened-container`, or `external-microvm`)"
		)),
	}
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
		let name = cache_id_characters(cache_scope);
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

	let path = source.join(raw);
	let root = source
		.canonicalize()
		.map_err(|error| format!("couldn't resolve source: {error}"))?;

	if !path
		.canonicalize()
		.is_ok_and(|target| target.starts_with(root))
	{
		return Err("web assets directory is missing or outside the source tree".into());
	}
	Ok(path)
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

/// Default concurrent S3/R2 `HEAD`/`PUT` operations during static web-asset
/// offload.
pub const DEFAULT_WEB_ASSETS_UPLOAD_CONCURRENCY: usize = 8;

/// Immutable caching header attached to every content-addressed web asset
/// uploaded to object storage / CDN.
pub const IMMUTABLE_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";

/// Summary returned by [`upload_staged_web_assets`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebAssetsUploadSummary {
	/// Number of objects uploaded via `PUT` (including `manifest.json`).
	pub uploaded: usize,
	/// Number of objects skipped because `HEAD` already reported a matching
	/// object with identical byte length.
	pub skipped: usize,
	/// S3 object key of the uploaded immutable manifest.
	pub manifest_key: String,
	/// Credential-free `s3://<bucket>/<manifest_key>` location.
	pub location: String,
}

fn resolve_web_assets_s3(args: &BuildAppArgs) -> Result<Option<crate::s3::S3Target>, String> {
	let any_s3 = args.web_assets_s3_bucket.is_some()
		|| args.web_assets_s3_endpoint.is_some()
		|| args.web_assets_s3_region.is_some()
		|| args.web_assets_s3_prefix.is_some();

	if !any_s3 {
		return Ok(None);
	}

	let bucket = args.web_assets_s3_bucket.as_deref().ok_or_else(|| {
		"S3 web assets upload requires --web-assets-s3-bucket, --web-assets-s3-endpoint, and \
		 --web-assets-s3-region"
			.to_owned()
	})?;
	let endpoint = args.web_assets_s3_endpoint.as_deref().ok_or_else(|| {
		"S3 web assets upload requires --web-assets-s3-bucket, --web-assets-s3-endpoint, and \
		 --web-assets-s3-region"
			.to_owned()
	})?;
	let region = args.web_assets_s3_region.as_deref().ok_or_else(|| {
		"S3 web assets upload requires --web-assets-s3-bucket, --web-assets-s3-endpoint, and \
		 --web-assets-s3-region"
			.to_owned()
	})?;

	let prefix = match args.web_assets_s3_prefix.as_deref() {
		Some(raw) => crate::s3::validate_prefix("web assets S3 prefix", raw)?,
		None => None,
	};

	Ok(Some(crate::s3::S3Target {
		bucket: crate::s3::validate_bucket("web assets S3 bucket", bucket)?,
		endpoint: crate::s3::validate_endpoint("web assets S3 endpoint", endpoint)?,
		region: crate::s3::validate_region("web assets S3 region", region)?,
		prefix,
	}))
}

/// Determines the HTTP `Content-Type` and optional `Content-Encoding` (`br` or
/// `gzip` for pre-compressed `.br` / `.gz` companions) for a static web asset
/// path.
#[must_use]
pub fn content_type_and_encoding(path: &str) -> (&'static str, Option<&'static str>) {
	let lower = path.to_ascii_lowercase();
	let (inner, encoding) = if let Some(stripped) = lower.strip_suffix(".br") {
		(stripped, Some("br"))
	} else if let Some(stripped) = lower.strip_suffix(".gz") {
		(stripped, Some("gzip"))
	} else {
		(lower.as_str(), None)
	};

	let extension = inner.rsplit_once('.').map_or("", |(_, ext)| ext);

	let content_type = match extension {
		"wasm" => "application/wasm",
		"js" | "mjs" => "text/javascript; charset=utf-8",
		"css" => "text/css; charset=utf-8",
		"html" | "htm" => "text/html; charset=utf-8",
		"svg" => "image/svg+xml",
		"png" => "image/png",
		"jpg" | "jpeg" => "image/jpeg",
		"webp" => "image/webp",
		"avif" => "image/avif",
		"woff2" => "font/woff2",
		"json" | "map" => "application/json",
		"txt" => "text/plain; charset=utf-8",
		_ => "application/octet-stream",
	};

	(content_type, encoding)
}

/// Uploads content-addressed web assets staged in `staging_dir`
/// (`manifest.json` and `blobs/sha256/<hash>`) to an S3/R2 bucket using AWS
/// `SigV4`.
///
/// For each unique content-addressed blob and the manifest, issues a `HEAD`
/// check first and skips `PUT` when the object is already present with the
/// exact expected byte length. Uploads run concurrently up to
/// `max_concurrency` (clamped to `>= 1`) with
/// `Cache-Control: public, max-age=31536000, immutable` and accurate
/// `Content-Type` / `Content-Encoding`.
///
/// # Errors
///
/// Returns an error if `manifest.json` or any staged blob cannot be read, or
/// if any S3 `HEAD` or `PUT` fails.
pub async fn upload_staged_web_assets(
	client: &crate::s3::S3Client,
	staging_dir: &Path,
	max_concurrency: usize,
) -> Result<WebAssetsUploadSummary, String> {
	let manifest_path = staging_dir.join("manifest.json");
	let manifest_bytes = tokio::fs::read(&manifest_path).await.map_err(|error| {
		format!(
			"couldn't read staged web asset manifest `{}`: {error}",
			manifest_path.display()
		)
	})?;
	let manifest: WebAssetManifest = serde_json::from_slice(&manifest_bytes)
		.map_err(|error| format!("invalid staged web asset manifest JSON: {error}"))?;
	let manifest_hex = hex::encode(sha2::Sha256::digest(&manifest_bytes));

	struct StagedBlobUpload {
		digest: String,
		key: String,
		local_path: PathBuf,
		expected_bytes: u64,
		content_type: &'static str,
		content_encoding: Option<&'static str>,
	}

	// Deduplicate by content-addressed blob key while preserving deterministic
	// order and accurate MIME metadata from the asset path.
	let mut upload_items: Vec<StagedBlobUpload> = Vec::new();

	for entry in &manifest.files {
		if entry.sha256.len() != 64
			|| !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit())
			|| entry.blob != format!("blobs/sha256/{}", entry.sha256)
			|| entry.path.split('/').any(|part| {
				part.is_empty()
					|| part == "."
					|| part == ".."
					|| part.contains(['\\', '?', '#'])
					|| part.chars().any(char::is_control)
			}) {
			return Err("invalid staged asset path or digest".into());
		}
		let local_path = staging_dir.join(&entry.blob);
		let key = client.prefixed_key(&format!("assets/{manifest_hex}/{}", entry.path));
		let (content_type, content_encoding) = content_type_and_encoding(&entry.path);
		upload_items.push(StagedBlobUpload {
			digest: entry.sha256.clone(),
			key,
			local_path,
			expected_bytes: entry.bytes,
			content_type,
			content_encoding,
		});
	}

	let permits = std::sync::Arc::new(tokio::sync::Semaphore::new(
		max_concurrency.clamp(1, DEFAULT_WEB_ASSETS_UPLOAD_CONCURRENCY),
	));
	let mut tasks = tokio::task::JoinSet::new();

	for item in upload_items {
		let permit = std::sync::Arc::clone(&permits)
			.acquire_owned()
			.await
			.map_err(|_| "web assets upload semaphore closed".to_owned())?;
		let client = client.clone();
		tasks.spawn(async move {
			let _permit = permit;
			if let Some(existing) = client.head_object(&item.key).await?
				&& existing == item.expected_bytes
			{
				return Ok::<bool, String>(false);
			}
			let body = tokio::fs::read(&item.local_path).await.map_err(|error| {
				format!(
					"couldn't read staged blob `{}`: {error}",
					item.local_path.display()
				)
			})?;
			if hex::encode(sha2::Sha256::digest(&body)) != item.digest {
				return Err("staged asset changed before upload".to_owned());
			}

			client
				.put_object(
					&item.key,
					body,
					Some(item.content_type),
					Some(IMMUTABLE_CACHE_CONTROL),
					item.content_encoding,
				)
				.await?;
			Ok(true)
		});
	}

	let mut uploaded = 0_usize;
	let mut skipped = 0_usize;

	while let Some(joined) = tasks.join_next().await {
		let did_upload =
			joined.map_err(|error| format!("web asset upload task panicked: {error}"))??;

		if did_upload {
			uploaded += 1;
		} else {
			skipped += 1;
		}
	}

	// Upload the immutable manifest last so it only becomes visible once every
	// referenced blob is present in object storage.
	let manifest_key = client.prefixed_key(&format!("manifests/{manifest_hex}.json"));
	let manifest_len = manifest_bytes.len() as u64;

	if let Some(existing) = client.head_object(&manifest_key).await?
		&& existing == manifest_len
	{
		skipped += 1;
	} else {
		client
			.put_object(
				&manifest_key,
				manifest_bytes,
				Some("application/json"),
				Some(IMMUTABLE_CACHE_CONTROL),
				None,
			)
			.await?;
		uploaded += 1;
	}

	let location = client.s3_uri(&manifest_key);
	Ok(WebAssetsUploadSummary {
		uploaded,
		skipped,
		manifest_key,
		location,
	})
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

/// The output that writes an image to the directory `layout` as an OCI image
/// layout.
fn layout_output(layout: &Path) -> String {
	format!("type=oci,tar=false,dest={}", layout.display())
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

	let mut output_spec = ctx.image_layout.map_or_else(
		|| format!("type=image,name={},push=true", ctx.push_tag),
		layout_output,
	);

	if ctx.insecure_registry && ctx.image_layout.is_none() {
		output_spec.push_str(",registry.insecure=true");
	}

	if ctx.verified && ctx.image_layout.is_none() {
		args.push("--opt".to_owned());
		args.push("attest:provenance=mode=max".to_owned());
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
		"--file".to_owned(),
		ctx.dockerfile.display().to_string(),
		"--metadata-file".to_owned(),
		ctx.metadata_path.display().to_string(),
	];

	if let Some(layout) = ctx.image_layout {
		// One image, and not an index of it and its attestations: what
		// Buildx makes unless it is told not to.
		args.extend([
			"--provenance=false".to_owned(),
			"--sbom=false".to_owned(),
			"--output".to_owned(),
			layout_output(layout),
		]);
	} else {
		if ctx.verified {
			args.push("--provenance=mode=max".to_owned());
		}

		args.extend([
			"--push".to_owned(),
			"--tag".to_owned(),
			ctx.push_tag.clone(),
		]);
	}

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

/// The frontends a tenant's `# syntax=` line may name. A frontend is a
/// program `BuildKit` runs with its own API at hand, so one a tenant wrote is
/// a wider door than any step of a Dockerfile; Docker's own are the syntax
/// everyone's Dockerfile is written in.
const FRONTENDS: &str = "docker/dockerfile";

/// How many times `buildctl-daemonless.sh` asks whether its daemon answers.
/// It waits a little longer each time: 40 is about twenty seconds.
const DAEMON_RETRIES: &str = "40";

/// What `buildctl` finds its `BuildKit` daemon with, and what goes with it.
#[derive(Debug)]
struct Daemon {
	env: Vec<(&'static str, OsString)>,
	_held: Held,
}

/// What lasts as long as a [`Daemon`].
#[derive(Debug)]
enum Held {
	/// The directory of one `buildctl-daemonless.sh` starts.
	Directory { _own: tempfile::TempDir },
	/// The use of one that runs in another container.
	Lease { _own: crate::daemon::Lease },
}

impl Daemon {
	/// The daemon `backend` starts itself, or none when it talks to one that
	/// already runs. It keeps its state in `kept`, up to `max_mib` of it. The
	/// worker clears a build's environment, so nothing the image sets for the
	/// daemon would reach it.
	fn prepare(
		backend: &ResolvedBackend,
		kept: Option<&Path>,
		max_mib: u64,
	) -> Result<Option<Self>, String> {
		if !backend.starts_a_daemon() {
			return Ok(None);
		}

		// In `/tmp` and not the build's own directory: a socket's path may
		// hold 107 bytes, and the script splits its flags at spaces.
		let directory = tempfile::Builder::new()
			.prefix("lk-buildkit-")
			.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
			.tempdir_in("/tmp")
			.map_err(|error| format!("couldn't make BuildKit's directory: {error}"))?;
		let config = write_daemon_config(directory.path(), kept, max_mib)?;

		Ok(Some(Self {
			env: vec![
				(
					"BUILDKITD_FLAGS",
					format!("--config {}", config.display()).into(),
				),
				("BUILDCTL_CONNECT_RETRIES_MAX", DAEMON_RETRIES.into()),
				// Where the daemon's socket goes.
				("XDG_RUNTIME_DIR", directory.path().into()),
				// Rootless, `BuildKit` keeps its state under `HOME` only for a
				// user it can name.
				("USER", "buildkit".into()),
			],
			_held: Held::Directory { _own: directory },
		}))
	}

	/// Whether the daemon starts. State a worker was killed over may not
	/// open again, and would then fail every later build of its project.
	async fn starts(&self, backend: &ResolvedBackend) -> bool {
		let ResolvedBackend::Buildctl(program) = backend else {
			return true;
		};

		tokio::process::Command::new(program)
			.args(["debug", "workers"])
			.envs(daemon_env(Some(self)))
			.stdin(std::process::Stdio::null())
			.stdout(std::process::Stdio::null())
			.kill_on_drop(true)
			.status()
			.await
			.is_ok_and(|status| status.success())
	}
}

/// Where a project's daemon keeps its layers and cache mounts from one build
/// to the next: in the project's own cache directory, which no other
/// project's build is given. A cache mount is named by its path alone, so
/// two projects that shared a daemon's state would share their mounts.
pub(crate) fn prepare_daemon_state(cache_dir: &Path) -> Result<PathBuf, String> {
	let kept = cache_dir.join("buildkitd");
	crate::state::private_directory(&kept)
		.map_err(|error| format!("couldn't make BuildKit's state directory: {error}"))?;

	Ok(kept)
}

/// The daemon `resolved` builds with, on its project's state from the
/// builds before when there is any that still opens.
async fn start_daemon(
	resolved: &ResolvedBackend,
	args: &BuildAppArgs,
	request: &BuildRequest,
) -> Result<Option<Daemon>, String> {
	if let Some(socket) = &args.daemon {
		let cache = crate::command::cache_names(&request.deployment, request.tenant.as_ref());
		let lease = crate::daemon::Lease::take(socket, cache, args.cache_max_mib).await?;

		return Ok(Some(Daemon {
			env: vec![("BUILDKIT_HOST", lease.host.clone().into())],
			_held: Held::Lease { _own: lease },
		}));
	}

	if !resolved.starts_a_daemon() {
		return Ok(None);
	}

	let kept = args
		.cache_dir
		.as_deref()
		.map(prepare_daemon_state)
		.transpose()?;
	let daemon = Daemon::prepare(resolved, kept.as_deref(), args.cache_max_mib)?;

	if let (Some(kept), Some(started)) = (&kept, &daemon)
		&& !started.starts(resolved).await
	{
		eprintln!("the project's build cache doesn't open; building without it");
		let stale = kept.clone();
		tokio::task::spawn_blocking(move || crate::run::remove_all(&stale))
			.await
			.map_err(|error| error.to_string())?
			.map_err(|error| format!("couldn't delete the stale build cache: {error}"))?;
		prepare_daemon_state(kept.parent().unwrap_or(kept))?;
	}

	Ok(daemon)
}

fn daemon_env(daemon: Option<&Daemon>) -> impl Iterator<Item = (&'static str, &OsString)> {
	daemon
		.into_iter()
		.flat_map(|daemon| daemon.env.iter().map(|(name, value)| (*name, value)))
}

/// Writes [`daemon_config`] for this container into `directory`.
pub(crate) fn write_daemon_config(
	directory: &Path,
	kept: Option<&Path>,
	max_mib: u64,
) -> Result<PathBuf, String> {
	let config = directory.join("buildkitd.toml");
	let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
	std::fs::write(
		&config,
		daemon_config(kept, max_mib, proc_is_masked(&mounts))?,
	)
	.map_err(|error| format!("couldn't write BuildKit's configuration: {error}"))?;

	Ok(config)
}

/// `buildkitd`'s configuration. A step of a build runs in a PID namespace of
/// its own unless this container's `/proc` is masked, when the kernel won't
/// let the daemon mount another: the worker then ends what a build leaves.
fn daemon_config(
	kept: Option<&Path>,
	max_mib: u64,
	proc_is_masked: bool,
) -> Result<String, String> {
	#[derive(serde::Serialize)]
	#[serde(rename_all = "camelCase")]
	struct Oci {
		no_process_sandbox: bool,
		gc: bool,
		reserved_space: &'static str,
		max_used_space: String,
	}

	let oci = Oci {
		no_process_sandbox: proc_is_masked,
		gc: true,
		reserved_space: "0MB",
		max_used_space: format!("{max_mib}MB"),
	};
	let mut config = serde_json::json!({
		"worker": {"oci": oci},
		"frontend": {"gateway.v0": {"allowedRepositories": [FRONTENDS]}},
	});

	if let Some(kept) = kept {
		config["root"] = kept
			.to_str()
			.ok_or("the build cache directory's path isn't UTF-8")?
			.into();
	}

	toml::to_string(&config).map_err(|error| error.to_string())
}

/// Whether anything is mounted over a part of `/proc`, as a container
/// runtime does to hide it, from the text of `/proc/self/mountinfo`.
fn proc_is_masked(mountinfo: &str) -> bool {
	mountinfo
		.lines()
		.filter_map(|line| line.split(' ').nth(4))
		.any(|mounted_at| mounted_at.starts_with("/proc/"))
}

async fn invoke_backend(
	backend: &ResolvedBackend,
	daemon: Option<&Daemon>,
	ctx: &BuildContext<'_>,
) -> Result<ExitStatus, String> {
	let invocation = match backend {
		ResolvedBackend::Buildctl(program) => buildctl_invocation(program, ctx),
		ResolvedBackend::Docker => docker_buildx_invocation(ctx),
	};

	tokio::process::Command::new(&invocation.program)
		.kill_on_drop(true)
		.args(&invocation.args)
		.envs(daemon_env(daemon))
		.current_dir(ctx.source)
		.status()
		.await
		.map_err(|error| format!("couldn't run {}: {error}", invocation.program.display()))
}

/// Exports only the built web package from the immutable image selected by
/// `BuildKit`.
async fn extract_image_assets(
	backend: &ResolvedBackend,
	daemon: Option<&Daemon>,
	ctx: &BuildContext<'_>,
	repository: &str,
	digest: &Digest,
) -> Result<tempfile::TempDir, String> {
	if repository.is_empty()
		|| !repository.bytes().all(|byte| {
			byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/' | b':')
		}) {
		return Err("invalid build image repository".into());
	}
	let workspace = tempfile::tempdir().map_err(|error| error.to_string())?;
	let context = workspace.path().join("context");
	let output = workspace.path().join("pkg");
	tokio::fs::create_dir(&context)
		.await
		.map_err(|error| error.to_string())?;
	// An image in a layout is named by the context below, and one that was
	// pushed by where it is.
	let built = if ctx.image_layout.is_some() {
		"built-image".to_owned()
	} else {
		format!("{repository}@{digest}")
	};

	tokio::fs::write(
		context.join("Dockerfile"),
		format!("FROM {built} AS built\nFROM scratch\nCOPY --from=built /app/dist/pkg/ /\n"),
	)
	.await
	.map_err(|error| error.to_string())?;

	let (program, mut args) = match backend {
		ResolvedBackend::Buildctl(path) => (
			path.as_path(),
			vec![
				"build".into(),
				"--frontend".into(),
				"dockerfile.v0".into(),
				"--local".into(),
				format!("context={}", context.display()),
				"--local".into(),
				format!("dockerfile={}", context.display()),
			],
		),
		ResolvedBackend::Docker => (Path::new("docker"), vec!["buildx".into(), "build".into()]),
	};

	if let Some(layout) = ctx.image_layout {
		match backend {
			ResolvedBackend::Buildctl(_) => args.extend([
				"--oci-layout".into(),
				format!("built-layout={}", layout.display()),
				"--opt".into(),
				format!("context:built-image=oci-layout://built-layout@{digest}"),
			]),
			ResolvedBackend::Docker => args.extend([
				"--build-context".into(),
				format!("built-image=oci-layout://{}@{digest}", layout.display()),
			]),
		}
	}

	if let Some(platform) = ctx.platform {
		match backend {
			ResolvedBackend::Buildctl(_) => {
				args.extend(["--opt".into(), format!("platform={platform}")]);
			}
			ResolvedBackend::Docker => args.extend(["--platform".into(), platform.into()]),
		}
	}

	args.extend([
		"--output".into(),
		format!("type=local,dest={}", output.display()),
	]);

	if matches!(backend, ResolvedBackend::Docker) {
		args.push(context.display().to_string());
	}

	let command = wrap_with_sandbox_runner(ctx.sandbox_runner, program, args);
	let status = tokio::process::Command::new(command.program)
		.kill_on_drop(true)
		.args(command.args)
		.envs(daemon_env(daemon))
		.current_dir(&context)
		.status()
		.await
		.map_err(|error| format!("couldn't export web assets: {error}"))?;

	if !status.success() {
		return Err(format!("web asset export failed: {status}"));
	}

	Ok(workspace)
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

#[derive(Debug)]
struct ResolvedDockerfile {
	path: PathBuf,
	has_service_binaries: bool,
}

fn resolve_source_rel_path(source: &Path, label: &str, raw: &str) -> Result<PathBuf, String> {
	if raw.is_empty()
		|| raw.starts_with('/')
		|| raw.as_bytes().get(1).is_some_and(|second| *second == b':')
		|| raw.contains(['\\', ',', '\0'])
		|| raw.chars().any(char::is_control)
		|| raw
			.split('/')
			.any(|segment| segment.is_empty() || segment == "." || segment == "..")
	{
		return Err(format!(
			"{label} `{raw}` must be a relative path inside the source archive"
		));
	}

	let mut current = source.to_path_buf();

	for segment in raw.split('/') {
		current.push(segment);

		if let Ok(meta) = std::fs::symlink_metadata(&current)
			&& meta.file_type().is_symlink()
		{
			return Err(format!("{label} `{raw}` must not traverse symlinks"));
		}
	}

	Ok(current)
}

async fn dockerfile_has_service_binaries(path: &Path) -> bool {
	let Ok(file) = tokio::fs::File::open(path).await else {
		return false;
	};
	let mut bytes = Vec::new();

	if file.take(64 * 1024).read_to_end(&mut bytes).await.is_err() {
		return false;
	}

	String::from_utf8_lossy(&bytes).contains("/app/services")
}

/// The largest Dockerfile whose user is looked at.
const MAX_DOCKERFILE_BYTES: u64 = 1024 * 1024;

/// Writes the user of the extracted source's Dockerfile as a number, where
/// that Dockerfile says which one it is.
///
/// Kubernetes starts no image that names its user, since only a number shows
/// that it isn't root. `lk` 0.5.2 and before ended what they generate with
/// `USER app`.
async fn number_user(dockerfile: &Path) -> Result<(), String> {
	let small = tokio::fs::metadata(dockerfile)
		.await
		.is_ok_and(|metadata| metadata.len() <= MAX_DOCKERFILE_BYTES);

	if small
		&& let Ok(text) = tokio::fs::read_to_string(dockerfile).await
		&& let Some(numbered) = with_numbered_user(&text)
	{
		tokio::fs::write(dockerfile, numbered)
			.await
			.map_err(|error| {
				format!("couldn't write the Dockerfile's user as a number: {error}")
			})?;
	}

	Ok(())
}

/// The Dockerfile with its last stage's user as a number, or nothing when it
/// is one already or the stage doesn't create it with one.
fn with_numbered_user(dockerfile: &str) -> Option<String> {
	let mut stage = 0;
	let mut user = None;
	let mut start = 0;
	let mut continues = false;

	for line in dockerfile.split_inclusive('\n') {
		let end = start + line.len();

		if !continues && let Some((instruction, rest)) = line.trim_start().split_once([' ', '\t']) {
			if instruction.eq_ignore_ascii_case("FROM") {
				(stage, user) = (start, None);
			} else if instruction.eq_ignore_ascii_case("USER") {
				user = Some(end - rest.trim_start().len());
			}
		}

		continues = line.trim_end().ends_with('\\');
		start = end;
	}

	let (before, from_user) = dockerfile.split_at(user?);
	let name = from_user.split([':', ' ', '\t', '\r', '\n']).next()?;
	let uid = created_uid(dockerfile.get(stage..)?, name)?;

	Some(format!("{before}{uid}{}", &from_user[name.len()..]))
}

/// The number a stage's `useradd` or `adduser` gives the user `name`.
fn created_uid(stage: &str, name: &str) -> Option<u32> {
	let commands = stage.replace("\\\n", " ");

	commands.split(['\n', ';', '&', '|']).find_map(|command| {
		let words: Vec<&str> = command
			.split_whitespace()
			.skip_while(|word| !matches!(*word, "useradd" | "adduser"))
			.flat_map(|word| word.split('='))
			.collect();

		if words.last() != Some(&name) {
			return None;
		}

		let option = words
			.iter()
			.position(|word| matches!(*word, "--uid" | "-u"))?;
		words.get(option + 1)?.parse().ok().filter(|uid| *uid != 0)
	})
}

async fn ensure_dockerfile(
	args: &BuildAppArgs,
	request: &BuildRequest,
	source: &Path,
	steps: &mut Vec<BuildStep>,
) -> Result<ResolvedDockerfile, String> {
	let app_root = match request.app.app_dir.as_deref() {
		Some(rel) => {
			let dir = resolve_source_rel_path(source, "app_dir", rel)?;
			let meta = tokio::fs::symlink_metadata(&dir)
				.await
				.map_err(|error| format!("configured app directory `{rel}` is missing: {error}"))?;
			if !meta.file_type().is_dir() {
				return Err(format!(
					"configured app directory `{rel}` must be a directory, not a file or symlink"
				));
			}

			dir
		}
		None => source.to_path_buf(),
	};

	if let Some(rel) = request.app.dockerfile.as_deref() {
		let candidate = resolve_source_rel_path(source, "Dockerfile", rel)?;
		let meta = tokio::fs::symlink_metadata(&candidate).await.map_err(|_| {
			format!("configured Dockerfile `{rel}` was not found in source archive")
		})?;

		if !meta.file_type().is_file() {
			return Err(format!(
				"configured Dockerfile `{rel}` must be a regular file, not a symlink or directory"
			));
		}

		let has_service_binaries = dockerfile_has_service_binaries(&candidate).await;
		return Ok(ResolvedDockerfile {
			path: candidate,
			has_service_binaries,
		});
	}

	let app_dockerfile = app_root.join("Dockerfile");

	if let Ok(meta) = tokio::fs::symlink_metadata(&app_dockerfile).await {
		if meta.file_type().is_file() {
			let has_service_binaries = dockerfile_has_service_binaries(&app_dockerfile).await;
			return Ok(ResolvedDockerfile {
				path: app_dockerfile,
				has_service_binaries,
			});
		}

		return Err(
			"repository Dockerfile must be a regular file, not a symlink or directory".to_owned(),
		);
	}

	if app_root != source {
		let root_dockerfile = source.join("Dockerfile");

		if let Ok(meta) = tokio::fs::symlink_metadata(&root_dockerfile).await {
			if meta.file_type().is_file() {
				let has_service_binaries = dockerfile_has_service_binaries(&root_dockerfile).await;
				return Ok(ResolvedDockerfile {
					path: root_dockerfile,
					has_service_binaries,
				});
			}

			return Err(
				"repository Dockerfile must be a regular file, not a symlink or directory"
					.to_owned(),
			);
		}
	}

	let started = Instant::now();
	// Generation runs about the tenant's extracted source before any
	// container exists, so it goes under the same sandbox runner as the
	// build steps it precedes; a project's Cargo configuration otherwise
	// reaches host-side cargo through it.
	let command = wrap_with_sandbox_runner(
		args.sandbox_runner.as_deref(),
		&args.lk_bin,
		vec![
			"generate".into(),
			"deploy".into(),
			"--target".into(),
			"docker".into(),
		],
	);
	let generated = tokio::process::Command::new(&command.program)
		.kill_on_drop(true)
		.args(&command.args)
		.current_dir(&app_root)
		.status()
		.await;
	let millis = elapsed_millis(started);

	if let Ok(status) = generated
		&& status.success()
		&& tokio::fs::symlink_metadata(&app_dockerfile)
			.await
			.is_ok_and(|meta| meta.file_type().is_file())
	{
		steps.push(BuildStep {
			name: "lk generate deploy --target docker".to_owned(),
			millis,
			cached_percent: None,
		});

		return Ok(ResolvedDockerfile {
			path: app_dockerfile,
			has_service_binaries: true,
		});
	}

	let app_port = request.app.port.unwrap_or(args.port);
	let locked = source.join("Cargo.lock").is_file() || app_root.join("Cargo.lock").is_file();
	let fallback =
		render_fallback_dockerfile(&request.toolchain, app_port, locked, &cache_scope(request));
	tokio::fs::write(&app_dockerfile, fallback)
		.await
		.map_err(|error| format!("couldn't write fallback Dockerfile: {error}"))?;
	steps.push(BuildStep {
		name: "generate default Dockerfile".to_owned(),
		millis,
		cached_percent: None,
	});

	Ok(ResolvedDockerfile {
		path: app_dockerfile,
		has_service_binaries: false,
	})
}

/// What one project's `BuildKit` caches are named by: the S3 cache's name and
/// the fallback Dockerfile's cache-mount IDs.
///
/// It is the organisation's and project's IDs, `<organisation>_<project>` in
/// hex: a slug can be given up and taken by another organisation, and a cache
/// named by it would hand the next holder the last one's compiled output.
/// Only a job from a control plane that sends no IDs is named by its slugs,
/// as every job was before; that name has no `_`, so the two never meet.
fn cache_scope(request: &BuildRequest) -> String {
	if let Some(tenant) = &request.tenant {
		return format!(
			"{}_{}",
			tenant.organization.simple(),
			tenant.project.simple()
		);
	}

	sanitize_cache_id(&format!(
		"{}-{}",
		sanitize_cache_id(&request.deployment.organization),
		sanitize_cache_id(&request.deployment.project),
	))
}

/// `scope` with only the characters a cache's name may hold, kept whole:
/// what [`cache_scope`] makes already is.
fn cache_id_characters(scope: &str) -> String {
	let cleaned: String = scope
		.chars()
		.filter(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
		.collect();

	if cleaned.is_empty() {
		"app".to_owned()
	} else {
		cleaned
	}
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

impl ResolvedBackend {
	/// Whether it runs a `BuildKit` daemon of its own for each build.
	fn starts_a_daemon(&self) -> bool {
		matches!(self, Self::Buildctl(program)
			if program.file_name().is_some_and(|name| name == DAEMONLESS_SCRIPT))
	}
}

/// The script that runs `buildctl` against a daemon of its own.
const DAEMONLESS_SCRIPT: &str = "buildctl-daemonless.sh";

/// The program that builds. One that has a daemon elsewhere never starts
/// another here.
fn resolve_backend(
	requested: BuilderBackend,
	daemon_elsewhere: bool,
) -> Result<ResolvedBackend, String> {
	if daemon_elsewhere {
		return match requested {
			BuilderBackend::Docker => {
				Err("--daemon is for the buildctl backend, not docker".to_owned())
			}
			BuilderBackend::Auto | BuilderBackend::Buildctl => find_on_path("buildctl")
				.map(ResolvedBackend::Buildctl)
				.ok_or_else(|| "buildctl not found on PATH".to_owned()),
		};
	}

	match requested {
		BuilderBackend::Buildctl => find_on_path(DAEMONLESS_SCRIPT)
			.or_else(|| find_on_path("buildctl"))
			.map(ResolvedBackend::Buildctl)
			.ok_or_else(|| "buildctl-daemonless.sh / buildctl not found on PATH".to_owned()),
		BuilderBackend::Docker => find_on_path("docker")
			.map(|_| ResolvedBackend::Docker)
			.ok_or_else(|| "docker not found on PATH".to_owned()),
		BuilderBackend::Auto => find_on_path(DAEMONLESS_SCRIPT)
			.or_else(|| find_on_path("buildctl"))
			.map(ResolvedBackend::Buildctl)
			.or_else(|| find_on_path("docker").map(|_| ResolvedBackend::Docker))
			.ok_or_else(|| {
				"no OCI image builder found on PATH (install rootless buildkit \
					 `buildctl-daemonless.sh` / `buildctl`, or `docker buildx`, or supply \
					 --build-command)"
					.to_owned()
			}),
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
	build_server_output_for_processes(request, digest, port, steps, web_assets, false)
}

/// Constructs the [`BuildServerOutput`] for a built image, setting
/// `/app/services/<name>` commands for local services when the Dockerfile
/// packages per-service binaries under `/app/services`.
#[must_use]
pub fn build_server_output_for_processes(
	request: &BuildRequest,
	digest: Digest,
	port: u16,
	steps: Vec<BuildStep>,
	web_assets: Option<WebAssets>,
	has_service_binaries: bool,
) -> BuildServerOutput {
	let app_port = request.app.port.unwrap_or(port);
	let mut processes = vec![ProcessFacts {
		name: "app".to_owned(),
		image: None,
		command: Vec::new(),
		args: Vec::new(),
		port: app_port,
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
			command: if has_service_binaries {
				vec![format!("/app/services/{name}")]
			} else {
				Vec::new()
			},

			args: Vec::new(),
			port: service.port.unwrap_or(app_port),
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
		verification: None,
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
	let scope = cache_id_characters(cache_scope);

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
	use leptoskit_cloud::workers::Tenant;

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
			daemon: None,
			cache_max_mib: DEFAULT_CACHE_MAX_MIB,
			backend: BuilderBackend::Auto,
			lk_bin: PathBuf::from("lk"),
			platform: None,
			insecure_registry: false,
			port: DEFAULT_APP_PORT,
			sandbox_runner: None,
			sandbox_profile: None,
			cache_registry_ref: None,
			cache_s3_bucket: None,
			cache_s3_endpoint: None,
			cache_s3_region: None,
			web_assets_dir: None,
			web_assets_staging_dir: None,
			web_assets_prefix: DEFAULT_WEB_ASSETS_PREFIX.to_owned(),
			web_assets_s3_bucket: None,
			web_assets_s3_endpoint: None,
			web_assets_s3_region: None,
			web_assets_s3_prefix: None,
			verified: false,
			witness_key_file: None,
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
			tenant: None,
			digest: Digest::of(b"source"),
			toolchain: "stable".to_owned(),
			targets: vec!["server".to_owned(), "web".to_owned()],
			image_repository: "zot.registry.svc.cluster.local:5000/ana/notes".to_owned(),
			image_layout: None,
			app: AppFacts {
				database: None,
				live: false,
				services,
				..AppFacts::default()
			},
		}
	}

	#[test]
	fn a_step_gets_its_own_processes_unless_a_runtime_masked_proc() {
		let plain = "24 1 0:22 / /proc rw - proc proc rw\n25 1 0:23 / /process rw - tmpfs t rw\n";
		assert!(!proc_is_masked(plain));
		assert!(proc_is_masked(&format!(
			"{plain}31 24 0:5 /null /proc/kcore rw - tmpfs tmpfs rw\n"
		)));

		for masked in [false, true] {
			let config: toml::Value =
				toml::from_str(&daemon_config(Some(Path::new("/kept")), 512, masked).unwrap())
					.unwrap();
			assert_eq!(config["root"].as_str(), Some("/kept"));
			let oci = &config["worker"]["oci"];
			assert_eq!(oci["noProcessSandbox"].as_bool(), Some(masked));
			assert_eq!(oci["maxUsedSpace"].as_str(), Some("512MB"));
		}
	}

	#[test]
	fn the_daemonless_script_gets_a_private_daemon_that_runs_only_dockers_frontends() {
		let script =
			ResolvedBackend::Buildctl(PathBuf::from("/usr/local/bin/buildctl-daemonless.sh"));
		let daemon = Daemon::prepare(&script, None, 512)
			.unwrap()
			.expect("its own daemon");
		let value = |wanted: &str| {
			daemon_env(Some(&daemon))
				.find(|(name, _)| *name == wanted)
				.map(|(_, value)| value.to_str().unwrap().to_owned())
				.unwrap()
		};
		let directory = PathBuf::from(value("XDG_RUNTIME_DIR"));
		let mode = std::os::unix::fs::PermissionsExt::mode(
			&std::fs::metadata(&directory).unwrap().permissions(),
		);
		assert_eq!(mode & 0o777, 0o700);
		assert_eq!(value("USER"), "buildkit");

		let config = value("BUILDKITD_FLAGS");
		let config = config.strip_prefix("--config ").unwrap();
		assert!(!config.contains(' '));
		let config: toml::Value =
			toml::from_str(&std::fs::read_to_string(config).unwrap()).unwrap();
		assert_eq!(
			config["frontend"]["gateway.v0"]["allowedRepositories"]
				.as_array()
				.unwrap(),
			&[toml::Value::from("docker/dockerfile")]
		);
		drop(daemon);
		assert!(!directory.exists());

		// One that already runs is configured by whoever runs it.
		for running in [
			ResolvedBackend::Buildctl(PathBuf::from("/usr/local/bin/buildctl")),
			ResolvedBackend::Docker,
		] {
			assert!(Daemon::prepare(&running, None, 512).unwrap().is_none());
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
		let output = build_server_output_with_assets(
			&request,
			digest.clone(),
			DEFAULT_APP_PORT,
			Vec::new(),
			Some(WebAssets::InImage {
				path: "/app/dist".to_owned(),
			}),
		);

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

	/// The S3 cache and the cache mounts are named by the organisation's and
	/// project's IDs: the same after a slug change, and never another
	/// organisation's that takes the slug later. A job without IDs is named
	/// by its slugs, as before, and never as one with IDs is.
	#[test]
	fn a_cache_scope_is_named_by_ids_and_never_by_a_slug_that_can_change_hands() {
		let ana = Tenant {
			organization: uuid::Uuid::from_u128(0xa1),
			project: uuid::Uuid::from_u128(0xb1),
		};
		let mut request = sample_request();
		request.tenant = Some(ana);
		let before = cache_scope(&request);
		assert_eq!(
			before,
			"000000000000000000000000000000a1_000000000000000000000000000000b1"
		);

		request.deployment.organization = "ana-lee".to_owned();
		assert_eq!(
			cache_scope(&request),
			before,
			"a slug change moved the cache"
		);

		request.deployment.organization = "ana".to_owned();
		request.tenant = Some(Tenant {
			organization: uuid::Uuid::from_u128(0xc1),
			project: uuid::Uuid::from_u128(0xc2),
		});
		let next_holder = cache_scope(&request);
		assert_ne!(
			next_holder, before,
			"the slug's next holder shares the cache"
		);

		request.tenant = None;
		let without_ids = cache_scope(&request);
		assert_eq!(without_ids, "ana-notes");
		assert_ne!(without_ids, next_holder);

		let dockerfile = render_fallback_dockerfile("stable", DEFAULT_APP_PORT, true, &before);
		assert!(dockerfile.contains(&format!("id=cargo-{before},")));
		assert!(dockerfile.contains(&format!("id=target-{before},")));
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
			image_layout: None,
			platform: Some("linux/amd64"),
			insecure_registry: false,
			verified: false,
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
	fn an_image_for_the_cloud_is_written_and_not_pushed() {
		let remote = RemoteCache::default();
		let ctx = BuildContext {
			source: Path::new("/build/source"),
			dockerfile: PathBuf::from("/build/source/Dockerfile"),
			push_tag: "cloud.example.com/ana/notes:d-7".to_owned(),
			image_layout: Some(Path::new("/build/scratch/image")),
			platform: None,
			insecure_registry: true,
			verified: false,
			metadata_path: Path::new("/tmp/meta.json"),
			cache: None,
			remote_cache: &remote,
			sandbox_runner: None,
		};
		let output = [
			"--output".to_owned(),
			"type=oci,tar=false,dest=/build/scratch/image".to_owned(),
		];

		for invocation in [
			buildctl_invocation(Path::new("buildctl"), &ctx),
			docker_buildx_invocation(&ctx),
		] {
			assert!(
				invocation.args.windows(2).any(|pair| pair == output),
				"{invocation:?}"
			);
			assert!(
				!invocation
					.args
					.iter()
					.any(|arg| arg.contains("push") || arg.contains(&ctx.push_tag)),
				"{invocation:?}"
			);
		}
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

	#[test]
	fn a_named_user_is_numbered_when_its_stage_creates_it() {
		let generated = "FROM rust AS build\nRUN useradd --uid 7 app\nFROM debian\n# `app` is \
		                 it\nRUN groupadd --system --gid 10001 app \\\n && useradd --system \
		                 --uid 10001 --gid app --no-create-home app\nUSER app\nEXPOSE 3000\n";
		let numbered = with_numbered_user(generated).unwrap();
		assert_eq!(numbered, generated.replace("USER app", "USER 10001"));
		assert_eq!(with_numbered_user(&numbered), None);

		for (user, expected) in [
			(
				"RUN adduser -D -u 1000 web\nUSER web:web",
				Some("USER 1000:web"),
			),
			(
				"RUN useradd --uid=1001 web && true\nuser web",
				Some("user 1001"),
			),
			// The last one counts.
			(
				"RUN useradd -u 5 a; useradd -u 6 b\nUSER a\nUSER b",
				Some("USER 6"),
			),
			// It isn't this Dockerfile that knows the number.
			("USER node", None),
			("RUN useradd web\nUSER web", None),
			("RUN useradd --uid 5 --gid web other\nUSER web", None),
			("RUN useradd --uid 5 web\nUSER $WEB", None),
			("RUN useradd -o -u 0 web\nUSER web", None),
			("RUN useradd --uid 5 web && echo \\\n USER web", None),
			("RUN useradd --uid 5 web\nUSER web\nFROM scratch", None),
			("RUN true", None),
		] {
			let numbered = with_numbered_user(&format!("FROM debian\n{user}\n"));
			assert_eq!(
				numbered
					.as_deref()
					.map(|text| text.trim_end().lines().last().unwrap()),
				expected,
				"{user}"
			);
		}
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

	#[cfg(unix)]
	#[tokio::test]
	async fn ensure_dockerfile_generates_through_the_sandbox_runner() {
		use std::os::unix::fs::PermissionsExt as _;

		let dir = tempfile::tempdir().expect("tempdir");
		let source = dir.path().join("source");
		let tools = dir.path().join("tools");
		std::fs::create_dir_all(&source).expect("source directory");
		std::fs::create_dir_all(&tools).expect("tools directory");
		let record = tools.join("runner-argv.txt");

		// The runner records the generator it wrapped, then runs it.
		let runner = tools.join("runner");
		std::fs::write(
			&runner,
			format!(
				"#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\nexec \"$@\"\n",
				record.display()
			),
		)
		.expect("write runner");
		let lk = tools.join("lk");
		std::fs::write(&lk, "#!/bin/sh\ntouch Dockerfile\n").expect("write lk");

		for program in [&runner, &lk] {
			std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755))
				.expect("make executable");
		}

		let mut args = sample_args(&source);
		args.lk_bin = lk.clone();
		args.sandbox_runner = Some(runner.clone());
		let mut steps = Vec::new();
		let dockerfile = ensure_dockerfile(&args, &sample_request(), &source, &mut steps)
			.await
			.expect("generate");

		assert_eq!(dockerfile.path, source.join("Dockerfile"));
		assert!(dockerfile.has_service_binaries);
		let wrapped = std::fs::read_to_string(&record).expect("the runner ran the generation");
		let mut lines = wrapped.lines();
		assert_eq!(
			lines.next(),
			Some(lk.to_str().expect("utf-8 lk path")),
			"the runner wrapped lk"
		);
		assert_eq!(
			lines.collect::<Vec<_>>(),
			vec!["generate", "deploy", "--target", "docker"]
		);
	}

	#[tokio::test]
	async fn ensure_dockerfile_resolves_configured_monorepo_path_and_ports() {
		let dir = tempfile::tempdir().expect("tempdir");
		let nested = dir.path().join("services/cloud");
		tokio::fs::create_dir_all(&nested).await.expect("mkdir");
		let df = nested.join("Dockerfile");
		tokio::fs::write(
			&df,
			b"FROM debian:trixie-slim\nENTRYPOINT [\"/usr/local/bin/canvist-cloud\"]\n",
		)
		.await
		.expect("write Dockerfile");

		let mut request = sample_request();
		request.app.port = Some(8080);
		request.app.app_dir = Some("services/cloud".to_owned());
		request.app.dockerfile = Some("services/cloud/Dockerfile".to_owned());
		request.app.services.get_mut("api").unwrap().port = Some(8081);

		let args = sample_args(dir.path());
		let mut steps = Vec::new();
		let resolved = ensure_dockerfile(&args, &request, dir.path(), &mut steps)
			.await
			.expect("resolves custom Dockerfile");
		assert_eq!(resolved.path, df);
		assert!(!resolved.has_service_binaries);

		let digest = Digest::of(b"image");
		let custom_output = build_server_output_for_processes(
			&request,
			digest.clone(),
			DEFAULT_APP_PORT,
			Vec::new(),
			None,
			resolved.has_service_binaries,
		);
		assert_eq!(custom_output.processes[0].port, 8080);
		assert_eq!(custom_output.processes[1].name, "api");
		assert_eq!(custom_output.processes[1].port, 8081);
		assert!(custom_output.processes[1].command.is_empty());

		// A Dockerfile that bundles `/app/services` assigns `/app/services/<name>`.
		let generated_output = build_server_output_for_processes(
			&request,
			digest,
			DEFAULT_APP_PORT,
			Vec::new(),
			None,
			true,
		);
		assert_eq!(
			generated_output.processes[1].command,
			vec!["/app/services/api"]
		);

		// Missing configured Dockerfile fails instead of falling back.
		request.app.dockerfile = Some("services/cloud/Missing.Dockerfile".to_owned());
		let err = ensure_dockerfile(&args, &request, dir.path(), &mut steps)
			.await
			.expect_err("missing configured Dockerfile");
		assert!(err.contains("was not found"), "{err}");

		// Path traversal in configured Dockerfile is rejected.
		request.app.dockerfile = Some("../escape/Dockerfile".to_owned());
		let err = ensure_dockerfile(&args, &request, dir.path(), &mut steps)
			.await
			.expect_err("traversal rejected");
		assert!(err.contains("relative path inside"), "{err}");
	}

	#[test]
	fn content_type_and_encoding_covers_web_assets_and_compressed_companions() {
		assert_eq!(
			content_type_and_encoding("app.wasm"),
			("application/wasm", None)
		);
		assert_eq!(
			content_type_and_encoding("app.wasm.br"),
			("application/wasm", Some("br"))
		);
		assert_eq!(
			content_type_and_encoding("app.js.gz"),
			("text/javascript; charset=utf-8", Some("gzip"))
		);
		assert_eq!(
			content_type_and_encoding("chunk.mjs"),
			("text/javascript; charset=utf-8", None)
		);
		assert_eq!(
			content_type_and_encoding("styles.css"),
			("text/css; charset=utf-8", None)
		);
		assert_eq!(
			content_type_and_encoding("index.html"),
			("text/html; charset=utf-8", None)
		);
		assert_eq!(
			content_type_and_encoding("logo.svg"),
			("image/svg+xml", None)
		);
		assert_eq!(content_type_and_encoding("hero.png"), ("image/png", None));

		assert_eq!(content_type_and_encoding("photo.jpg"), ("image/jpeg", None));
		assert_eq!(content_type_and_encoding("img.webp"), ("image/webp", None));
		assert_eq!(content_type_and_encoding("img.avif"), ("image/avif", None));
		assert_eq!(
			content_type_and_encoding("font.woff2"),
			("font/woff2", None)
		);
		assert_eq!(
			content_type_and_encoding("manifest.json"),
			("application/json", None)
		);
		assert_eq!(
			content_type_and_encoding("robots.txt"),
			("text/plain; charset=utf-8", None)
		);
		assert_eq!(
			content_type_and_encoding("app.js.map"),
			("application/json", None)
		);
	}

	#[test]
	fn web_assets_s3_validation_rejects_partial_or_invalid_inputs() {
		let dir = tempfile::tempdir().expect("tempdir");

		let mut partial = sample_args(dir.path());
		partial.web_assets_s3_bucket = Some("lk-assets".to_owned());
		assert!(validate_inputs(&partial, dir.path(), "repo:d-1", "a-b").is_err());

		let mut bad_prefix = sample_args(dir.path());
		bad_prefix.web_assets_s3_bucket = Some("lk-assets".to_owned());
		bad_prefix.web_assets_s3_endpoint = Some("https://r2.example.com".to_owned());
		bad_prefix.web_assets_s3_region = Some("auto".to_owned());
		bad_prefix.web_assets_s3_prefix = Some("good/../escape".to_owned());
		assert!(validate_inputs(&bad_prefix, dir.path(), "repo:d-1", "a-b").is_err());
	}

	#[derive(Clone, Debug)]
	struct StoredObject {
		body: Vec<u8>,
		content_type: Option<String>,
		cache_control: Option<String>,
		content_encoding: Option<String>,
		authorization: Option<String>,
	}

	#[derive(Default)]
	struct FakeS3 {
		objects: BTreeMap<String, StoredObject>,
		head_count: usize,
		put_count: usize,
	}

	async fn fake_s3_handler(
		leptoskit_axum::axum::extract::State(store): leptoskit_axum::axum::extract::State<
			std::sync::Arc<std::sync::Mutex<FakeS3>>,
		>,
		method: leptoskit_axum::axum::http::Method,
		uri: leptoskit_axum::axum::http::Uri,
		headers: leptoskit_axum::axum::http::HeaderMap,
		body: leptoskit_axum::axum::body::Bytes,
	) -> leptoskit_axum::axum::response::Response {
		use leptoskit_axum::axum::http::Method;
		use leptoskit_axum::axum::http::StatusCode;
		use leptoskit_axum::axum::response::IntoResponse as _;

		let auth = headers
			.get("authorization")
			.and_then(|v| v.to_str().ok())
			.map(str::to_owned);

		if auth
			.as_deref()
			.is_none_or(|a| !a.starts_with("AWS4-HMAC-SHA256 Credential=AKIA-TEST/"))
			|| headers.get("x-amz-date").is_none()
			|| headers.get("x-amz-content-sha256").is_none()
		{
			return StatusCode::FORBIDDEN.into_response();
		}
		let key = uri.path().trim_start_matches('/').to_owned();
		let mut guard = store.lock().expect("lock");

		match method {
			Method::HEAD => {
				guard.head_count += 1;
				match guard.objects.get(&key) {
					Some(obj) => (
						StatusCode::OK,
						[("content-length", obj.body.len().to_string())],
					)
						.into_response(),
					None => StatusCode::NOT_FOUND.into_response(),
				}
			}
			Method::PUT => {
				guard.put_count += 1;
				guard.objects.insert(
					key,
					StoredObject {
						body: body.to_vec(),
						content_type: headers
							.get("content-type")
							.and_then(|v| v.to_str().ok())
							.map(str::to_owned),
						cache_control: headers
							.get("cache-control")
							.and_then(|v| v.to_str().ok())
							.map(str::to_owned),
						content_encoding: headers
							.get("content-encoding")
							.and_then(|v| v.to_str().ok())
							.map(str::to_owned),
						authorization: auth,
					},
				);
				StatusCode::OK.into_response()
			}
			_ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
		}
	}

	async fn spawn_fake_s3() -> (
		std::net::SocketAddr,
		std::sync::Arc<std::sync::Mutex<FakeS3>>,
		tokio::task::JoinHandle<()>,
	) {
		let store = std::sync::Arc::new(std::sync::Mutex::new(FakeS3::default()));
		let app = leptoskit_axum::axum::Router::new()
			.fallback(leptoskit_axum::axum::routing::any(fake_s3_handler))
			.with_state(std::sync::Arc::clone(&store));
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
			.await
			.expect("bind");
		let addr = listener.local_addr().expect("addr");
		let server = tokio::spawn(async move {
			leptoskit_axum::axum::serve(listener, app)
				.await
				.expect("serve");
		});
		(addr, store, server)
	}

	#[tokio::test]
	async fn web_assets_s3_upload_verifies_sigv4_headers_content_types_and_head_dedup() {
		let (addr, store, server) = spawn_fake_s3().await;

		let dir = tempfile::tempdir().expect("tempdir");
		let assets = dir.path().join("pkg");
		let staging_dir = dir.path().join("stage");
		std::fs::create_dir_all(&assets).expect("mkdir");
		std::fs::write(assets.join("app.wasm"), b"wasm-binary-bytes").expect("wasm");
		std::fs::write(assets.join("app.wasm.br"), b"brotli-wasm").expect("wasm.br");
		std::fs::write(assets.join("app.js.gz"), b"gzip-js").expect("js.gz");
		std::fs::write(assets.join("style.css"), b"body{color:red}").expect("css");

		for i in 0..6 {
			std::fs::write(
				assets.join(format!("chunk_{i}.mjs")),
				format!("export const n={i};"),
			)
			.expect("chunk");
		}

		collect_and_stage_web_assets(&assets, Some(&staging_dir), "/pkg").expect("stage");

		let client = crate::s3::S3Client::new(
			crate::s3::S3Target {
				bucket: "lk-assets".to_owned(),
				endpoint: format!("http://{addr}"),
				region: "auto".to_owned(),
				prefix: Some("site".to_owned()),
			},
			crate::s3::S3Credentials::new("AKIA-TEST", "SECRET-TEST").expect("creds"),
		)
		.expect("client");

		// First upload: 10 blobs + 1 manifest = 11 HEADs + 11 PUTs.
		let first = upload_staged_web_assets(&client, &staging_dir, 4)
			.await
			.expect("first upload");
		assert_eq!(first.uploaded, 11);
		assert_eq!(first.skipped, 0);
		assert!(first.location.starts_with("s3://lk-assets/site/manifests/"));

		{
			let guard = store.lock().expect("lock");
			assert_eq!(guard.head_count, 11);
			assert_eq!(guard.put_count, 11);

			let manifest: WebAssetManifest = serde_json::from_slice(
				&std::fs::read(staging_dir.join("manifest.json")).expect("manifest"),
			)
			.expect("parse");

			let wasm_entry = manifest
				.files
				.iter()
				.find(|f| f.path == "app.wasm")
				.unwrap();
			let manifest_hash = first
				.manifest_key
				.rsplit_once('/')
				.unwrap()
				.1
				.strip_suffix(".json")
				.unwrap();
			let object_key = |path: &str| format!("lk-assets/site/assets/{manifest_hash}/{path}");
			let wasm_obj = &guard.objects[&object_key(&wasm_entry.path)];
			assert_eq!(wasm_obj.content_type.as_deref(), Some("application/wasm"));
			assert_eq!(
				wasm_obj.cache_control.as_deref(),
				Some(IMMUTABLE_CACHE_CONTROL)
			);
			assert_eq!(wasm_obj.content_encoding, None);
			assert!(
				wasm_obj
					.authorization
					.as_deref()
					.is_some_and(|a| a.contains("SignedHeaders="))
			);

			let br_entry = manifest
				.files
				.iter()
				.find(|f| f.path == "app.wasm.br")
				.unwrap();
			let br_obj = &guard.objects[&object_key(&br_entry.path)];
			assert_eq!(br_obj.content_type.as_deref(), Some("application/wasm"));
			assert_eq!(br_obj.content_encoding.as_deref(), Some("br"));

			let gz_entry = manifest
				.files
				.iter()
				.find(|f| f.path == "app.js.gz")
				.unwrap();
			let gz_obj = &guard.objects[&object_key(&gz_entry.path)];
			assert_eq!(
				gz_obj.content_type.as_deref(),
				Some("text/javascript; charset=utf-8")
			);
			assert_eq!(gz_obj.content_encoding.as_deref(), Some("gzip"));
		}

		// Second upload: HEAD finds every object with matching size -> 0 PUTs!
		let second = upload_staged_web_assets(&client, &staging_dir, 4)
			.await
			.expect("second upload");
		assert_eq!(second.uploaded, 0);
		assert_eq!(second.skipped, 11);
		assert_eq!(second.location, first.location);
		{
			let guard = store.lock().expect("lock");
			assert_eq!(guard.head_count, 22);
			assert_eq!(guard.put_count, 11);
		}

		server.abort();
	}

	#[test]
	fn sandbox_profile_validation_fails_closed() {
		assert!(validate_sandbox_profile(None, None).is_ok());
		assert!(validate_sandbox_profile(Some("rootless-buildkit"), None).is_ok());
		assert!(validate_sandbox_profile(Some("hardened-container"), None).is_ok());
		assert!(
			validate_sandbox_profile(
				Some("external-microvm"),
				Some(Path::new("/usr/local/bin/microvm-wrap"))
			)
			.is_ok()
		);

		let err = validate_sandbox_profile(Some("external-microvm"), None)
			.expect_err("external-microvm without runner must fail");
		assert!(err.contains("external-microvm"), "{err}");

		let unknown = validate_sandbox_profile(Some("untrusted-profile"), None)
			.expect_err("unknown profile must fail");
		assert!(unknown.contains("unknown sandbox profile"), "{unknown}");
	}

	#[test]
	fn verified_mode_emits_provenance_flags_and_requires_witness_key() {
		let dir = tempfile::tempdir().unwrap();
		let mut args = sample_args(dir.path());
		args.verified = true;
		let err = validate_inputs(
			&args,
			dir.path(),
			"registry.example.com/acme/notes:d-1",
			"acme-notes",
		)
		.expect_err("--verified without --witness-key-file must fail closed");
		assert!(err.contains("--witness-key-file"), "{err}");

		args.witness_key_file = Some(dir.path().join("witness.key"));
		validate_inputs(
			&args,
			dir.path(),
			"registry.example.com/acme/notes:d-1",
			"acme-notes",
		)
		.expect("verified inputs with key file validate");

		let remote = RemoteCache::default();
		let ctx = BuildContext {
			source: dir.path(),
			dockerfile: dir.path().join("Dockerfile"),
			push_tag: "registry.example.com/acme/notes:d-1".to_owned(),
			image_layout: None,
			platform: None,
			insecure_registry: false,
			verified: true,
			metadata_path: Path::new("/tmp/meta.json"),
			cache: None,
			remote_cache: &remote,
			sandbox_runner: None,
		};

		let buildctl = buildctl_invocation(Path::new("/usr/bin/buildctl"), &ctx);
		assert!(
			buildctl
				.args
				.windows(2)
				.any(|w| w == ["--opt", "attest:provenance=mode=max"]),
			"{buildctl:?}"
		);

		let docker = docker_buildx_invocation(&ctx);
		assert!(
			docker.args.iter().any(|arg| arg == "--provenance=mode=max"),
			"{docker:?}"
		);
	}
}
