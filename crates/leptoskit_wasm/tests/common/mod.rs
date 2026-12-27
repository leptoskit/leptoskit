//! Shared on-demand Wasm guest fixture builder for integration tests.
//!
//! When a pre-built fixture path is provided via `spec.env_var` (as in
//! `devenv shell test:plugins:guest` and `main-verification.yml`), it is read
//! directly. Otherwise the fixture crate is compiled on demand for
//! `wasm32-unknown-unknown` into an isolated target subdirectory so plain
//! `cargo test` runs compiled-guest tests without `#[ignore]`. If the
//! `wasm32-unknown-unknown` target is not installed locally, the test skips
//! cleanly; in CI (`CI` env var set), a missing target is a hard failure.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::sync::OnceLock;

/// Specification of a workspace Wasm guest probe crate to load or build.
#[derive(Clone, Copy, Debug)]
pub struct GuestFixture<'a> {
	/// Environment variable overriding the built `.wasm` path.
	pub env_var: &'a str,
	/// Cargo package name of the guest probe crate.
	pub package: &'a str,
	/// Whether to compile with `--release` when building on demand.
	pub release: bool,
	/// Extra Cargo features to pass to `cargo build --features`.
	pub features: &'a [&'a str],
	/// Optional subdirectory under `<target>/guest-fixtures/` to avoid
	/// clobbering another feature build of the same package.
	pub target_subdir: &'a str,
}

fn cache() -> &'static Mutex<HashMap<String, Vec<u8>>> {
	static CACHE: OnceLock<Mutex<HashMap<String, Vec<u8>>>> = OnceLock::new();
	CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn has_wasm32_target() -> bool {
	let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
	let Ok(output) = Command::new(rustc)
		.args([
			"--print",
			"target-libdir",
			"--target",
			"wasm32-unknown-unknown",
		])
		.output()
	else {
		return false;
	};

	if !output.status.success() {
		return false;
	}

	let libdir = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
	std::fs::read_dir(&libdir).is_ok_and(|mut entries| {
		entries.any(|entry| {
			entry.is_ok_and(|item| {
				let path = item.path();
				item.file_name()
					.into_string()
					.is_ok_and(|name| name.starts_with("libcore"))
					&& path
						.extension()
						.is_some_and(|ext| ext.eq_ignore_ascii_case("rlib"))
			})
		})
	})
}

/// Loads the pre-built guest fixture from `spec.env_var`, or compiles it on
/// demand for `wasm32-unknown-unknown`. Returns `None` only when running
/// locally without the `wasm32-unknown-unknown` target installed.
pub fn load_guest_fixture(spec: GuestFixture<'_>) -> Option<Vec<u8>> {
	if let Ok(path) = std::env::var(spec.env_var)
		&& !path.is_empty()
	{
		return Some(
			std::fs::read(&path)
				.unwrap_or_else(|err| panic!("failed to read {} ({path}): {err}", spec.env_var)),
		);
	}

	let cache_key = format!(
		"{}:{}:{}:{}",
		spec.package,
		spec.release,
		spec.features.join(","),
		spec.target_subdir
	);
	let mut guard = cache().lock().expect("guest fixture cache lock");

	if let Some(bytes) = guard.get(&cache_key) {
		return Some(bytes.clone());
	}

	if !has_wasm32_target() {
		assert!(
			std::env::var_os("CI").is_none(),
			"CI requires target `wasm32-unknown-unknown` (or `{}`) to run compiled guest fixture \
			 test for `{}`",
			spec.env_var,
			spec.package
		);
		eprintln!(
			"skipping `{}` guest fixture test: rustc target `wasm32-unknown-unknown` is not \
			 installed (run `rustup target add wasm32-unknown-unknown`)",
			spec.package
		);

		return None;
	}

	let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
		.parent()
		.and_then(Path::parent)
		.expect("workspace root")
		.to_path_buf();
	let base_target = std::env::var_os("CARGO_TARGET_DIR")
		.map_or_else(|| workspace_root.join("target"), PathBuf::from);
	let fixture_target = if spec.target_subdir.is_empty() {
		base_target.join("guest-fixtures")
	} else {
		base_target.join("guest-fixtures").join(spec.target_subdir)
	};

	let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
	let mut command = Command::new(cargo);
	command
		.current_dir(&workspace_root)
		.args([
			"build",
			"--locked",
			"--target",
			"wasm32-unknown-unknown",
			"--package",
			spec.package,
		])
		.arg("--target-dir")
		.arg(&fixture_target);

	if spec.release {
		command.arg("--release");
	}

	if !spec.features.is_empty() {
		command.args(["--features", &spec.features.join(",")]);
	}

	let output = command
		.output()
		.unwrap_or_else(|err| panic!("failed to invoke cargo for `{}`: {err}", spec.package));
	assert!(
		output.status.success(),
		"failed to build guest fixture `{}`:\nstdout:\n{}\nstderr:\n{}",
		spec.package,
		String::from_utf8_lossy(&output.stdout),
		String::from_utf8_lossy(&output.stderr)
	);

	let profile = if spec.release { "release" } else { "debug" };
	let wasm_path = fixture_target
		.join("wasm32-unknown-unknown")
		.join(profile)
		.join(format!("{}.wasm", spec.package));
	let bytes = std::fs::read(&wasm_path).unwrap_or_else(|err| {
		panic!(
			"failed to read built fixture {}: {err}",
			wasm_path.display()
		)
	});
	guard.insert(cache_key, bytes.clone());
	Some(bytes)
}
