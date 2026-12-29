//! Containerized reproducible `wasm32-unknown-unknown` native guest builder
//! (`lk verify guest-build`).
//!
//! Exports a public Git commit cleanly (refusing symlinks and submodules),
//! vendors Cargo dependencies from `Cargo.lock`, compiles the guest twice in
//! fresh `--network none` digest-pinned containers with deterministic
//! `SOURCE_DATE_EPOCH` and explicit `CARGO_ENCODED_RUSTFLAGS`, verifies the
//! two `.wasm` binaries match byte for byte, and writes a bundle directory
//! ready for `lk codepush approve`.

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;

use super::build::Engine;
use super::build::Run;
use super::build::export_tree;

const GUEST_MANIFEST_VERSION: u32 = 1;
const GUEST_MANIFEST_KIND: &str = "leptoskit-wasm-guest-build";
const WASM_TARGET: &str = "wasm32-unknown-unknown";
const SOURCE_DATE_EPOCH: &str = "315532800";
const VENDOR_CONFIG: &str = ".leptoskit-vendor.toml";
const SOURCE_MOUNT: &str = "/build/source";
const DEPENDENCIES_MOUNT: &str = "/build/dependencies";
const WORK_MOUNT: &str = "/build/work";

const COMMIT_HEX_LEN: usize = 40;
const DIGEST_HEX_LEN: usize = 64;

/// Arguments for `lk verify guest-build`.
#[derive(Debug, Clone, clap::Args)]
pub struct GuestBuildArgs {
	/// Canonical public GitHub repository URL (`https://github.com/<owner>/<repo>`).
	#[arg(long)]
	pub repository: String,
	/// Full 40-character lowercase Git commit SHA to build.
	#[arg(long)]
	pub commit: String,
	/// Digest-pinned builder container image (for example `docker.io/library/rust@sha256:...`).
	#[arg(long)]
	pub builder_image: String,
	/// Cargo package name producing the native Wasm guest library (`cdylib`).
	#[arg(long)]
	pub package: String,
	/// Cargo features to enable when building the guest (repeat for multiple).
	#[arg(long = "feature", value_name = "NAME")]
	pub features: Vec<String>,
	/// Pass `--no-default-features` to Cargo.
	#[arg(long)]
	pub no_default_features: bool,
	/// Explicit rustflags passed via `CARGO_ENCODED_RUSTFLAGS` (repeat for multiple).
	#[arg(long = "rustflag", value_name = "FLAG")]
	pub rustflags: Vec<String>,
	/// Local Git clone holding `--commit` instead of fetching over HTTPS.
	#[arg(long)]
	pub checkout: Option<PathBuf>,
	/// Output directory receiving `bundle/app.wasm` and `guest-manifest.json`.
	#[arg(long)]
	pub out: PathBuf,
	/// Container engine (`docker` or `podman`). Auto-detected when omitted.
	#[arg(long, value_enum)]
	pub engine: Option<Engine>,
	/// Emit JSON output instead of human-readable summary lines.
	#[arg(long)]
	pub json: bool,
}

/// Deterministic manifest describing a double-built native Wasm guest bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuestBuildManifest {
	/// Schema version (`1`).
	pub format_version: u32,
	/// Stable kind identifier (`leptoskit-wasm-guest-build`).
	pub kind: String,
	/// Canonical GitHub repository URL.
	pub repository: String,
	/// Full 40-character lowercase commit SHA.
	pub commit: String,
	/// Digest-pinned OCI builder image reference.
	pub builder_image: String,
	/// Cargo package name built.
	pub package: String,
	/// Target triple (`wasm32-unknown-unknown`).
	pub target: String,
	/// Enabled Cargo features.
	pub features: Vec<String>,
	/// Whether default features were disabled.
	pub no_default_features: bool,
	/// Complete rustflags list passed to the compiler.
	pub rustflags: Vec<String>,
	/// SHA-256 hex digest of `bundle/app.wasm`.
	pub wasm_sha256: String,
	/// Exact byte length of `bundle/app.wasm`.
	pub wasm_bytes: u64,
	/// Always `true`: two isolated `--network none` builds produced identical bytes.
	pub reproducible_double_build: bool,
}

/// Validates guest build inputs before touching the filesystem or container
/// engine.
pub(crate) fn validate_args(args: &GuestBuildArgs) -> Result<()> {
	let valid_repo = args
		.repository
		.strip_prefix("https://github.com/")
		.and_then(|rest| rest.split_once('/'))
		.is_some_and(|(owner, name)| {
			!owner.is_empty()
				&& !name.is_empty()
				&& !name.contains('/')
				&& !Path::new(name)
					.extension()
					.is_some_and(|ext| ext.eq_ignore_ascii_case("git"))
		});
	ensure!(
		valid_repo,
		"repository must be a canonical GitHub HTTPS URL (`https://github.com/<owner>/<repo>`), \
		 got {:?}",
		args.repository
	);
	ensure!(
		args.commit.len() == COMMIT_HEX_LEN
			&& args
				.commit
				.bytes()
				.all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
		"commit must be a 40-character lowercase Git object ID, got {:?}",
		args.commit
	);
	ensure!(
		is_pinned_builder_image(&args.builder_image),
		"builder_image must be pinned by `@sha256:<64 lowercase hex>` (tags are refused), got {:?}",
		args.builder_image
	);
	ensure!(
		!args.package.trim().is_empty()
			&& args
				.package
				.bytes()
				.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
		"package name must be a valid Cargo identifier, got {:?}",
		args.package
	);

	Ok(())
}

/// Builds the hardened container [`Run`] specification for one offline
/// `wasm32-unknown-unknown` guest compile pass.
pub(crate) fn build_compile_run(
	args: &GuestBuildArgs,
	source_dir: &Path,
	deps_dir: &Path,
	work_dir: &Path,
	host_platform: &'static str,
) -> Run {
	let mut rustflags = vec![
		format!("--remap-path-prefix={SOURCE_MOUNT}=/src"),
		format!("--remap-path-prefix={DEPENDENCIES_MOUNT}=/deps"),
		format!("--remap-path-prefix={WORK_MOUNT}=/work"),
	];
	rustflags.extend(args.rustflags.iter().cloned());
	let encoded_rustflags = rustflags.join("\x1f");

	let mut command = vec![
		"cargo".to_owned(),
		"build".to_owned(),
		"--release".to_owned(),
		"--frozen".to_owned(),
		"--target".to_owned(),
		WASM_TARGET.to_owned(),
		"--package".to_owned(),
		args.package.clone(),
		"--lib".to_owned(),
		"--config".to_owned(),
		format!("{DEPENDENCIES_MOUNT}/{VENDOR_CONFIG}"),
	];

	if args.no_default_features {
		command.push("--no-default-features".to_owned());
	}

	if !args.features.is_empty() {
		command.push("--features".to_owned());
		command.push(args.features.join(","));
	}

	Run {
		image: args.builder_image.clone(),
		platform: host_platform,
		network: false,
		mounts: vec![
			(source_dir.to_path_buf(), SOURCE_MOUNT, true),
			(deps_dir.to_path_buf(), DEPENDENCIES_MOUNT, true),
			(work_dir.to_path_buf(), WORK_MOUNT, false),
		],
		env: vec![
			("CARGO_HOME", format!("{WORK_MOUNT}/cargo-home")),
			("CARGO_TARGET_DIR", format!("{WORK_MOUNT}/target")),
			("TMPDIR", format!("{WORK_MOUNT}/tmp")),
			("RUSTUP_AUTO_INSTALL", "0".to_owned()),
			("CARGO_TERM_COLOR", "never".to_owned()),
			("CARGO_INCREMENTAL", "0".to_owned()),
			("CARGO_BUILD_JOBS", "2".to_owned()),
			("CARGO_NET_OFFLINE", "true".to_owned()),
			("CARGO_ENCODED_RUSTFLAGS", encoded_rustflags),
			("SOURCE_DATE_EPOCH", SOURCE_DATE_EPOCH.to_owned()),
			("TZ", "UTC".to_owned()),
			("LC_ALL", "C".to_owned()),
		],
		user: None,
		command,
	}
}

/// Requires two independently compiled `.wasm` guest outputs to match byte for
/// byte and returns their shared SHA-256 hex digest.
pub(crate) fn verify_double_build_match(first: &[u8], second: &[u8]) -> Result<String> {
	let first_sha = hex::encode(Sha256::digest(first));
	let second_sha = hex::encode(Sha256::digest(second));

	ensure!(
		first == second,
		"reproducible Wasm guest build failed: first pass ({} bytes, sha256:{first_sha}) \
		 differed from second pass ({} bytes, sha256:{second_sha})",
		first.len(),
		second.len()
	);
	ensure!(
		first.starts_with(b"\0asm"),
		"built guest artifact is not a valid WebAssembly binary (missing `\\0asm` magic)"
	);

	Ok(first_sha)
}

/// Runs `lk verify guest-build`.
pub fn run(args: &GuestBuildArgs) -> Result<()> {
	validate_args(args)?;
	ensure!(
		!args.out.exists(),
		"output directory `{}` already exists; choose a fresh directory",
		args.out.display()
	);

	let engine = Engine::detect(args.engine)?;
	let host_platform = native_container_platform();
	let scratch = tempfile::Builder::new()
		.prefix("lk-guest-build-")
		.tempdir()
		.context("create guest build scratch directory")?;

	let source_dir = scratch.path().join("source");
	let deps_dir = scratch.path().join("dependencies");
	fs::create_dir_all(&source_dir)?;
	fs::create_dir_all(&deps_dir)?;

	let checkout = if let Some(local) = &args.checkout {
		local.clone()
	} else {
		let clone_dir = scratch.path().join("repo");
		fetch_public_commit(&args.repository, &args.commit, &clone_dir)?;
		clone_dir
	};

	export_tree(&checkout, &args.commit, None, &source_dir)?;
	vendor_dependencies(
		engine,
		&args.builder_image,
		host_platform,
		&source_dir,
		&deps_dir,
	)?;

	let wasm_one = compile_once(
		engine,
		args,
		host_platform,
		&source_dir,
		&deps_dir,
		scratch.path(),
		"pass1",
	)?;
	let wasm_two = compile_once(
		engine,
		args,
		host_platform,
		&source_dir,
		&deps_dir,
		scratch.path(),
		"pass2",
	)?;
	let wasm_sha256 = verify_double_build_match(&wasm_one, &wasm_two)?;

	let bundle_dir = args.out.join("bundle");
	fs::create_dir_all(&bundle_dir)?;
	fs::write(bundle_dir.join("app.wasm"), &wasm_one)?;

	let manifest = GuestBuildManifest {
		format_version: GUEST_MANIFEST_VERSION,
		kind: GUEST_MANIFEST_KIND.to_owned(),
		repository: args.repository.clone(),
		commit: args.commit.clone(),
		builder_image: args.builder_image.clone(),
		package: args.package.clone(),
		target: WASM_TARGET.to_owned(),
		features: args.features.clone(),
		no_default_features: args.no_default_features,
		rustflags: args.rustflags.clone(),
		wasm_sha256: wasm_sha256.clone(),
		wasm_bytes: wasm_one.len() as u64,
		reproducible_double_build: true,
	};
	let manifest_json = serde_json::to_string_pretty(&manifest)?;
	fs::write(
		args.out.join("guest-manifest.json"),
		format!("{manifest_json}\n"),
	)?;

	if args.json {
		println!("{manifest_json}");
	} else {
		println!("reproducible wasm guest built twice with identical bytes");
		println!("bundle:      {}", bundle_dir.join("app.wasm").display());
		println!("wasm_sha256: {wasm_sha256}");
		println!("bytes:       {}", wasm_one.len());
		println!(
			"manifest:    {}",
			args.out.join("guest-manifest.json").display()
		);
	}

	Ok(())
}

fn compile_once(
	engine: Engine,
	args: &GuestBuildArgs,
	host_platform: &'static str,
	source_dir: &Path,
	deps_dir: &Path,
	scratch: &Path,
	label: &str,
) -> Result<Vec<u8>> {
	let work_dir = scratch.join(label);

	for sub in ["cargo-home", "target", "tmp"] {
		fs::create_dir_all(work_dir.join(sub))?;
	}

	let run = build_compile_run(args, source_dir, deps_dir, &work_dir, host_platform);
	let status = Command::new(engine.program())
		.args(run.arguments())
		.stdin(Stdio::null())
		.status()
		.with_context(|| format!("run container guest build ({label})"))?;
	ensure!(
		status.success(),
		"container guest build ({label}) failed with {status}"
	);

	let artifact_name = format!("{}.wasm", args.package.replace('-', "_"));
	let wasm_path = work_dir
		.join("target")
		.join(WASM_TARGET)
		.join("release")
		.join(&artifact_name);
	fs::read(&wasm_path)
		.with_context(|| format!("expected compiled Wasm guest at `{}`", wasm_path.display()))
}

fn vendor_dependencies(
	engine: Engine,
	builder_image: &str,
	host_platform: &'static str,
	source_dir: &Path,
	deps_dir: &Path,
) -> Result<()> {
	let work_dir = deps_dir.with_file_name("vendor-work");

	for sub in ["cargo-home", "tmp"] {
		fs::create_dir_all(work_dir.join(sub))?;
	}

	let run = Run {
		image: builder_image.to_owned(),
		platform: host_platform,
		network: true,
		mounts: vec![
			(source_dir.to_path_buf(), SOURCE_MOUNT, true),
			(deps_dir.to_path_buf(), DEPENDENCIES_MOUNT, false),
			(work_dir.clone(), WORK_MOUNT, false),
		],
		env: vec![
			("CARGO_HOME", format!("{WORK_MOUNT}/cargo-home")),
			("TMPDIR", format!("{WORK_MOUNT}/tmp")),
			("RUSTUP_AUTO_INSTALL", "0".to_owned()),
			("CARGO_TERM_COLOR", "never".to_owned()),
		],
		user: None,
		command: vec![
			"cargo".to_owned(),
			"vendor".to_owned(),
			"--locked".to_owned(),
			"--versioned-dirs".to_owned(),
			DEPENDENCIES_MOUNT.to_owned(),
		],
	};
	let output = Command::new(engine.program())
		.args(run.arguments())
		.stdin(Stdio::null())
		.output()
		.context("vendor dependencies in container")?;
	ensure!(
		output.status.success(),
		"cargo vendor failed: {}",
		String::from_utf8_lossy(&output.stderr)
	);
	fs::write(deps_dir.join(VENDOR_CONFIG), &output.stdout)?;

	Ok(())
}

fn fetch_public_commit(repository: &str, commit: &str, dest: &Path) -> Result<()> {
	fs::create_dir_all(dest)?;
	let status = Command::new("git")
		.args(["init", "--quiet"])
		.arg(dest)
		.env("GIT_CONFIG_GLOBAL", "/dev/null")
		.env("GIT_CONFIG_SYSTEM", "/dev/null")
		.env("GIT_TERMINAL_PROMPT", "0")
		.status()
		.context("initialize temporary git repository")?;
	ensure!(status.success(), "git init failed");

	let fetch = Command::new("git")
		.current_dir(dest)
		.args(["fetch", "--quiet", "--depth", "1", repository, commit])
		.env("GIT_CONFIG_GLOBAL", "/dev/null")
		.env("GIT_CONFIG_SYSTEM", "/dev/null")
		.env("GIT_TERMINAL_PROMPT", "0")
		.status()
		.context("fetch public commit")?;
	ensure!(
		fetch.success(),
		"failed to fetch public commit {commit} from {repository}"
	);

	Ok(())
}

const fn native_container_platform() -> &'static str {
	if cfg!(target_arch = "aarch64") {
		"linux/arm64"
	} else {
		"linux/amd64"
	}
}

fn is_pinned_builder_image(image: &str) -> bool {
	let Some((repo, digest)) = image.split_once("@sha256:") else {
		return false;
	};
	!repo.is_empty()
		&& !repo.chars().any(char::is_whitespace)
		&& digest.len() == DIGEST_HEX_LEN
		&& digest
			.bytes()
			.all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn sample_args() -> GuestBuildArgs {
		GuestBuildArgs {
			repository: "https://github.com/acme/notes".to_owned(),
			commit: "a".repeat(40),
			builder_image: format!("docker.io/library/rust@sha256:{}", "b".repeat(64)),
			package: "notes_guest".to_owned(),
			features: vec!["native".to_owned()],
			no_default_features: true,
			rustflags: vec!["-C".to_owned(), "opt-level=z".to_owned()],
			checkout: None,
			out: PathBuf::from("/tmp/out"),
			engine: None,
			json: false,
		}
	}

	#[test]
	fn validate_args_rejects_mutable_tags_and_non_github_repos() {
		let ok = sample_args();
		validate_args(&ok).expect("valid args");

		let mut tag = sample_args();
		tag.builder_image = "rust:1.85".to_owned();
		assert!(validate_args(&tag).is_err());

		let mut short_commit = sample_args();
		short_commit.commit = "abcdef".to_owned();
		assert!(validate_args(&short_commit).is_err());

		let mut bad_repo = sample_args();
		bad_repo.repository = "https://gitlab.com/acme/notes".to_owned();
		assert!(validate_args(&bad_repo).is_err());
	}

	#[test]
	fn compile_run_enforces_hermetic_offline_container_isolation() {
		let args = sample_args();
		let run = build_compile_run(
			&args,
			Path::new("/tmp/src"),
			Path::new("/tmp/deps"),
			Path::new("/tmp/work"),
			"linux/amd64",
		);
		let rendered: Vec<String> = run
			.arguments()
			.into_iter()
			.map(|arg| arg.to_string_lossy().into_owned())
			.collect();

		assert!(rendered.windows(2).any(|w| w == ["--network", "none"]));
		assert!(rendered.iter().any(|arg| arg == "--read-only"));
		assert!(rendered.windows(2).any(|w| w == ["--cap-drop", "ALL"]));
		assert!(
			rendered
				.windows(2)
				.any(|w| w == ["--security-opt", "no-new-privileges"])
		);
		assert!(
			rendered
				.iter()
				.any(|arg| arg == "SOURCE_DATE_EPOCH=315532800")
		);
		assert!(
			rendered
				.iter()
				.any(|arg| arg.starts_with("CARGO_ENCODED_RUSTFLAGS=--remap-path-prefix="))
		);
		assert!(rendered.windows(2).any(|w| w == ["--target", WASM_TARGET]));
		assert!(rendered.iter().any(|arg| arg == "--frozen"));

		assert!(rendered.iter().any(|arg| arg == "--no-default-features"));
	}

	#[test]
	fn double_build_comparison_requires_exact_match_and_wasm_magic() {
		let wasm = b"\0asm\x01\0\0\0";
		let digest = verify_double_build_match(wasm, wasm).expect("identical wasm matches");
		assert_eq!(digest.len(), 64);

		let different = b"\0asm\x01\0\0\x01";
		let err = verify_double_build_match(wasm, different)
			.expect_err("nondeterministic build must fail");
		assert!(err.to_string().contains("differed"));

		let not_wasm = b"not-wasm";
		let err =
			verify_double_build_match(not_wasm, not_wasm).expect_err("non-wasm binary must fail");
		assert!(err.to_string().contains("WebAssembly binary"));
	}
}
