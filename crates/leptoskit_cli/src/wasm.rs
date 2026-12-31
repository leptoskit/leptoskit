//! The wasm build pipeline: compile the client, bind it, optionally optimize.
//!
//! Compiling a leptos app for the web is three phases — compile the client to
//! wasm, run wasm-bindgen over it, optimize with `wasm-opt` — plus laying out
//! the output. This module keeps every phase pure (run it, get its artifact),
//! so the caller decides what to run:
//!
//! - cargo **always runs**: it is incremental, a no-op build costs a fraction
//!   of a second, and it is the only thing that knows when a dependency crate,
//!   a build script, or an environment variable changed the output;
//! - wasm-bindgen runs **in-process** (no CLI subprocess) and is **skipped**
//!   when the compiled wasm's content hash, the output directory, and the flags
//!   are unchanged and the outputs are still on disk;
//! - `wasm-opt` only ever runs in release, as part of the same cached phase.

use std::collections::BTreeMap;
use std::io::BufRead;
use std::io::BufReader;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

use anyhow::Context;
use anyhow::Result;
use serde::Deserialize;

use crate::cache::Fingerprint;
use crate::cache::hash_bytes;

/// The wasm target every client build uses.
pub const WASM_TARGET: &str = "wasm32-unknown-unknown";

/// The cargo profile `leptoskit dev` compiles with. Line tables keep panic
/// locations and drop the type-level debug info an incremental link rewrites
/// on every one-line edit. The Dioxus CLI made this cut for `dx serve` by
/// passing a profile through `--config`, not `RUSTFLAGS`, so rust-analyzer's
/// build cache stays valid.
pub const DEV_PROFILE: &str = "leptoskit-dev";

/// The `--config` entries that define [`DEV_PROFILE`].
#[must_use]
pub fn dev_profile_config() -> Vec<String> {
	[
		"inherits = \"dev\"",
		"debug = \"line-tables-only\"",
		"incremental = true",
		"split-debuginfo = \"off\"",
	]
	.into_iter()
	.map(|setting| format!("profile.{DEV_PROFILE}.{setting}"))
	.collect()
}

/// The cargo profile `bundle.optimize = "smallest"` compiles release clients
/// with: defined by leptoskit, through [`smallest_profile_config`], so no
/// manifest needs editing.
pub const SMALLEST_PROFILE: &str = "leptoskit-smallest";

/// The `--config` entries that define [`SMALLEST_PROFILE`]: `release`, tuned
/// for the smallest wasm. Fat LTO and one codegen unit let the optimizer see
/// (and drop) the whole program, which is where nearly all of the saving
/// comes from and why rebuilds are slower; `opt-level = "z"` optimizes for
/// size, `panic = "abort"` leaves out unwinding, and `strip = "symbols"` drops
/// symbol tables and debug sections.
#[must_use]
pub fn smallest_profile_config() -> Vec<String> {
	[
		"inherits = \"release\"",
		"opt-level = \"z\"",
		"lto = true",
		"codegen-units = 1",
		"panic = \"abort\"",
		"strip = \"symbols\"",
		// The scaffold keeps proc-macros unstripped on macOS 27
		// (rust-lang/rust#157750); a custom profile does not inherit the
		// manifest's build overrides, so the rule is restated here.
		"build-override.strip = \"none\"",
	]
	.into_iter()
	.map(|setting| format!("profile.{SMALLEST_PROFILE}.{setting}"))
	.collect()
}

/// The cargo profile release builds compile a native app's guest with,
/// whatever `bundle.optimize` says: `release` with fat LTO and one codegen
/// unit, at `opt-level = 3`. The guest runs under an interpreter, which
/// executes size-optimized code far slower. On leptoskit's screen
/// benchmark, after `wasm-opt`, this profile made scrolling a list 5% to 7%
/// cheaper and the module 5% smaller than plain `release`, while
/// [`SMALLEST_PROFILE`]'s `opt-level = "z"` made the same scrolling 56% to
/// 59% more expensive and a jump through the list twice as expensive.
pub const GUEST_PROFILE: &str = "leptoskit-guest";

/// The `--config` entries that define [`GUEST_PROFILE`].
///
/// Guests never unwind across the Wasm boundary (`guest::panic` only installs
/// a panic hook and traps), so `panic = "abort"` and `strip = "symbols"` drop
/// unwinding tables and symbol metadata without changing runtime behaviour.
#[must_use]
pub fn guest_profile_config() -> Vec<String> {
	[
		"inherits = \"release\"",
		"opt-level = 3",
		"lto = true",
		"codegen-units = 1",
		"panic = \"abort\"",
		"strip = \"symbols\"",
		// Keep host proc-macros unstripped on macOS 27 (rust-lang/rust#157750).
		"build-override.strip = \"none\"",
	]
	.into_iter()
	.map(|setting| format!("profile.{GUEST_PROFILE}.{setting}"))
	.collect()
}

/// The cargo profile `bundle.optimize = "smallest"` compiles native host
/// libraries with: everything [`SMALLEST_PROFILE`] does except
/// `panic = "abort"`, which the host cannot take — the bridge turns plugin
/// panics into native errors through `catch_unwind`, and aborting panics
/// would take the whole application down instead.
pub const HOST_SMALLEST_PROFILE: &str = "leptoskit-host-smallest";

/// The `--config` entries that define [`HOST_SMALLEST_PROFILE`].
#[must_use]
pub fn host_smallest_profile_config() -> Vec<String> {
	[
		"inherits = \"release\"",
		"opt-level = \"z\"",
		"lto = true",
		"codegen-units = 1",
		"strip = \"symbols\"",
		// Keep the Wasm interpreter, Flexbox layout engine, and shadow-tree
		// reconciler at `opt-level = 3` so shrinking the rest of the host
		// library does not regress frame and dispatch throughput.
		"package.wasmi.opt-level = 3",
		"package.wasmi_core.opt-level = 3",
		"package.wasmi_ir.opt-level = 3",
		"package.leptoskit_yoga.opt-level = 3",
		"package.leptoskit_native.opt-level = 3",
		// The scaffold keeps proc-macros unstripped on macOS 27
		// (rust-lang/rust#157750); a custom profile does not inherit the
		// manifest's build overrides, so the rule is restated here.
		"build-override.strip = \"none\"",
	]
	.into_iter()
	.map(|setting| format!("profile.{HOST_SMALLEST_PROFILE}.{setting}"))
	.collect()
}

/// The cargo inputs shared by the server and the wasm client builds.
#[derive(Debug, Clone, Default)]
pub struct CargoOptions {
	/// Whether this is a release build.
	pub release: bool,
	/// Disable package defaults when selecting a concrete application platform.
	pub no_default_features: bool,
	/// An isolated artifact directory for builds that share a Wasm target.
	pub target_directory: Option<PathBuf>,
	/// Cargo features, from `build.features`, plugins, and leptos plugins.
	pub features: Vec<String>,
	/// Extra rustc flags for the wasm target, from `build.rustflags` and
	/// plugins. They are passed as `target.wasm32-unknown-unknown.rustflags`
	/// through `--config`, so they merge with the same key in
	/// `.cargo/config.toml` and never reach host builds. Cargo then ignores a
	/// `[build] rustflags` table, so projects that set wasm flags there should
	/// move them under `[target.wasm32-unknown-unknown]`.
	pub rustflags: Vec<String>,
	/// Environment variables set for cargo, from plugins.
	pub env: BTreeMap<String, String>,
	/// The profile a release build compiles with instead of `release`.
	pub profile: Option<String>,
	/// Extra `--config` values, such as the definition of `profile`.
	pub config: Vec<String>,
}

impl CargoOptions {
	/// Selects exactly one destination without activating package defaults.
	///
	/// # Errors
	/// Returns an error when configured features request another destination.
	pub fn with_platform(&self, platform: leptoskit_config::Platform) -> Result<Self> {
		let selected = platform
			.feature()
			.context("a concrete application platform is required")?;

		for feature in &self.features {
			let name = feature.rsplit('/').next().unwrap_or(feature);

			if let Ok(other) = name.parse::<leptoskit_config::Platform>() {
				anyhow::ensure!(
					other.feature().is_none() || other == platform,
					"Cargo feature `{feature}` selects {other}, but this build targets \
					 {platform}; remove platform features from build.features"
				);
			}
		}

		let mut options = self.with_features(&[selected.to_owned()]);
		options.no_default_features = true;

		Ok(options)
	}

	/// These options compiling release builds with `profile` instead of
	/// `release`, defined by the `config` entries (empty for a profile the
	/// manifest defines).
	#[must_use]
	pub fn with_profile(&self, profile: &str, config: Vec<String>) -> Self {
		let mut options = self.clone();
		options.profile = Some(profile.to_owned());
		options.config.extend(config);
		options
	}

	/// These options with a release that keeps its functions' names, which
	/// the profile, or [`wasm_build_command`], would have cargo strip. The
	/// build takes them out itself once it has written them down.
	#[must_use]
	pub fn with_function_names(&self) -> Self {
		let mut options = self.clone();

		if options.release {
			let profile = options.profile.as_deref().unwrap_or("release");
			options.config.extend([
				format!("profile.{profile}.strip = \"debuginfo\""),
				format!("profile.{profile}.build-override.strip = \"none\""),
			]);
		}

		options
	}

	/// These options compiling `leptoskit dev` with [`DEV_PROFILE`]. Release
	/// builds keep the profile they already had.
	#[must_use]
	pub fn with_dev_profile(self) -> Self {
		if self.release {
			return self;
		}

		let mut options = self;
		options.profile = Some(DEV_PROFILE.to_owned());
		options.config.retain(|entry| {
			!entry.starts_with("profile.leptoskit-smallest")
				&& !entry.starts_with("profile.leptoskit-host-smallest")
		});
		options.config.extend(dev_profile_config());
		options
	}

	/// These options with `features` added after the shared ones, skipping
	/// any already present.
	#[must_use]
	pub fn with_features(&self, features: &[String]) -> Self {
		let mut options = self.clone();

		for feature in features {
			if !options.features.contains(feature) {
				options.features.push(feature.clone());
			}
		}

		options
	}

	/// Adds a fast host linker's Cargo `--config` entries for host targets when
	/// one is available and the project does not already configure a linker.
	/// Returns the selected linker name if applied. Never affects `wasm32`
	/// targets (which already use `rust-lld`).
	pub fn apply_host_linker(&mut self, workspace_root: &Path) -> Option<HostLinker> {
		let (linker, config) = detect_host_linker_config(workspace_root)?;
		self.config.extend(config);
		Some(linker)
	}
}

/// The subset of `cargo metadata --no-deps` the pipeline reads.
#[derive(Debug, Clone, Deserialize)]
pub struct CargoMetadata {
	/// The workspace members.
	pub packages: Vec<MetadataPackage>,
	/// Where cargo writes artifacts, honoring `CARGO_TARGET_DIR` and
	/// `build.target-dir`.
	pub target_directory: PathBuf,
	/// The workspace root, which holds `Cargo.lock`.
	pub workspace_root: PathBuf,
}

/// One workspace member.
#[derive(Debug, Clone, Deserialize)]
pub struct MetadataPackage {
	/// The package name.
	pub name: String,
	/// The package's `Cargo.toml`.
	pub manifest_path: PathBuf,
	/// The package's build targets.
	pub targets: Vec<MetadataTarget>,
	/// The features the package declares, by name.
	#[serde(default)]
	pub features: BTreeMap<String, Vec<String>>,
	/// The package's direct dependencies.
	#[serde(default)]
	pub dependencies: Vec<MetadataDependency>,
	/// The package's `[package.metadata]` table, such as a service's
	/// `leptoskit.service`.
	#[serde(default)]
	pub metadata: serde_json::Value,
}

impl MetadataPackage {
	/// The Rust library target other crates can depend on, if any.
	#[must_use]
	pub fn lib_target(&self) -> Option<&MetadataTarget> {
		self.targets.iter().find(|target| {
			target
				.kind
				.iter()
				.any(|kind| matches!(kind.as_str(), "lib" | "rlib"))
		})
	}

	/// The first binary target, if any.
	#[must_use]
	pub fn bin_target(&self) -> Option<&MetadataTarget> {
		self.targets
			.iter()
			.find(|target| target.kind.iter().any(|kind| kind == "bin"))
	}

	/// Whether the package declares the cargo feature `name`.
	#[must_use]
	pub fn declares_feature(&self, name: &str) -> bool {
		self.features.contains_key(name)
	}

	/// The name the package uses for its direct dependency on the crate
	/// `name`: the `package = ...` rename when there is one. This is the
	/// prefix for that dependency's features in `--features dep/feature`.
	#[must_use]
	pub fn dependency_key(&self, name: &str) -> Option<&str> {
		self.dependencies
			.iter()
			.find(|dependency| dependency.name == name)
			.map(|dependency| dependency.rename.as_deref().unwrap_or(&dependency.name))
	}
}

/// One direct dependency of a package.
#[derive(Debug, Clone, Deserialize)]
pub struct MetadataDependency {
	/// The resolved directory of a local path dependency.
	#[serde(default)]
	pub path: Option<PathBuf>,
	/// The depended-on crate's package name.
	pub name: String,
	/// The local name, when the dependency is renamed.
	pub rename: Option<String>,
}

/// One build target of a package.
#[derive(Debug, Clone, Deserialize)]
pub struct MetadataTarget {
	/// The target name; for a library, the crate name cargo names artifacts
	/// after (with `-` replaced by `_`).
	pub name: String,
	/// The target kinds, such as `bin`, `lib`, or `cdylib`.
	pub kind: Vec<String>,
}

impl MetadataTarget {
	fn is_cdylib(&self) -> bool {
		self.kind.iter().any(|kind| kind == "cdylib")
	}
}

impl CargoMetadata {
	/// The workspace member named `name`.
	#[must_use]
	pub fn package(&self, name: &str) -> Option<&MetadataPackage> {
		self.packages.iter().find(|package| package.name == name)
	}
}

/// The detected client crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientInfo {
	/// The client crate's package name, passed to `cargo build --package`.
	pub name: String,
	/// The client crate's `Cargo.toml`.
	pub manifest_path: PathBuf,
	/// The cdylib target's crate name with `-` replaced by `_`: the stem of
	/// the compiled `.wasm` and of the wasm-bindgen outputs.
	pub lib_name: String,
}

impl ClientInfo {
	fn from_package(package: &MetadataPackage) -> Option<Self> {
		let target = package.targets.iter().find(|target| target.is_cdylib())?;
		Some(Self {
			name: package.name.clone(),
			manifest_path: package.manifest_path.clone(),
			lib_name: target.name.replace('-', "_"),
		})
	}
}

/// Finds the workspace's client crate: the one producing a `cdylib` target,
/// which is how leptos apps mark their wasm entry point.
///
/// `configured` (from `build.client_package`) overrides detection; explicit
/// beats inferred.
pub fn detect_client_package(root: &Path, configured: Option<&str>) -> Result<Option<String>> {
	Ok(detect_client(root, configured)?.map(|client| client.name))
}

/// The full detection result, running `cargo metadata` in `root`.
pub fn detect_client(root: &Path, configured: Option<&str>) -> Result<Option<ClientInfo>> {
	detect_client_with(configured, None, &cargo_metadata(root)?)
}

/// Detect the selected frontend, skipping all UI packages for a server-only
/// destination in a workspace that may contain several client libraries.
pub(crate) fn target_client(
	config: &leptoskit_config::LeptoskitConfig,
	platform: leptoskit_config::Platform,
	metadata: &CargoMetadata,
) -> Result<Option<ClientInfo>> {
	if platform == leptoskit_config::Platform::Server {
		return Ok(None);
	}

	detect_client_with(
		config.build.client_package.as_deref(),
		Some(&config.app.name),
		metadata,
	)
}

/// The detection core over a shared `cargo metadata` result.
///
/// Without a configured package, the app package itself wins when it has a
/// `cdylib` target (the single-crate layout, where one package is both the
/// server binary and the wasm client); otherwise the first workspace member
/// with one does.
///
/// # Errors
///
/// Returns an error when `configured` names a package that is not a
/// workspace member, or one without a `cdylib` target.
pub fn detect_client_with(
	configured: Option<&str>,
	app: Option<&str>,
	metadata: &CargoMetadata,
) -> Result<Option<ClientInfo>> {
	if let Some(name) = configured {
		let package = metadata.package(name).with_context(|| {
			format!("build.client_package `{name}` is not a member of this cargo workspace")
		})?;
		let client = ClientInfo::from_package(package).with_context(|| {
			format!(
				"build.client_package `{name}` has no cdylib target; add `crate-type = \
				 [\"cdylib\"]` to its [lib] section"
			)
		})?;

		return Ok(Some(client));
	}

	if let Some(client) = app
		.and_then(|app| metadata.package(app))
		.and_then(ClientInfo::from_package)
	{
		return Ok(Some(client));
	}
	Ok(metadata.packages.iter().find_map(ClientInfo::from_package))
}

/// The bindgen phase's fingerprint: keyed on the compiled wasm's *content*
/// plus everything else that shapes the `pkg/` output, so an unchanged
/// compile into the same place skips bindgen (and `wasm-opt`) entirely.
///
/// Features, environment, and rustflags are not inputs: they only reach the
/// output through the compiled wasm, whose hash is already here.
pub fn bindgen_fingerprint(
	wasm_hash: &str,
	release: bool,
	pkg_dir: &Path,
	wasm_opt_version: Option<&str>,
	split: bool,
	esbuild_version: Option<&str>,
) -> Fingerprint {
	// The cache keeps one entry per phase, and the target directory holding
	// it can be shared by projects or output directories (a workspace, a
	// global CARGO_TARGET_DIR): naming the phase after its output directory
	// keeps each one's entry instead of evicting the others'.
	let phase = format!("wasm-bindgen {}", pkg_dir.display());
	Fingerprint::new(phase, wasm_bindgen_shared::version())
		.with_input("wasm", wasm_hash.to_owned())
		.with_input("release", if release { "1" } else { "0" }.to_owned())
		.with_input("pkg_dir", pkg_dir.display().to_string())
		.with_input("wasm_opt", wasm_opt_version.unwrap_or("off").to_owned())
		.with_input("esbuild", esbuild_version.unwrap_or("off").to_owned())
		.with_input("glue_flags", "5".to_owned())
		.with_input("split", if split { "1" } else { "0" }.to_owned())
}

/// The files wasm-bindgen writes for a client: the JS glue and the processed
/// wasm module.
#[must_use]
pub fn bindgen_outputs(pkg_dir: &Path, lib_name: &str) -> [PathBuf; 2] {
	[
		pkg_dir.join(format!("{lib_name}.js")),
		pkg_dir.join(format!("{lib_name}_bg.wasm")),
	]
}

/// A `cargo build --package <package>` command carrying the shared options.
#[must_use]
pub fn cargo_build_command(root: &Path, package: &str, options: &CargoOptions) -> Command {
	let mut command = Command::new("cargo");
	command
		.arg("build")
		.arg("--package")
		.arg(package)
		.current_dir(root)
		.envs(&options.env);

	if options.no_default_features {
		command.arg("--no-default-features");
	}

	if let Some(directory) = &options.target_directory {
		command.arg("--target-dir").arg(directory);
	}

	if options.release {
		match &options.profile {
			Some(profile) => command.arg("--profile").arg(profile),
			None => command.arg("--release"),
		};
	} else if options.profile.as_deref() == Some(DEV_PROFILE) {
		command.arg("--profile").arg(DEV_PROFILE);
	}

	for config in &options.config {
		command.arg("--config").arg(config);
	}

	if !options.features.is_empty() {
		command.arg("--features").arg(options.features.join(","));
	}

	if !options.rustflags.is_empty() {
		command
			.arg("--config")
			.arg(rustflags_config_arg(&options.rustflags));
	}

	command
}

/// The `--config` value that adds `rustflags` to the wasm target: a TOML
/// array, so flags containing spaces or quotes survive intact.
#[must_use]
pub fn rustflags_config_arg(rustflags: &[String]) -> String {
	let array = toml::Value::Array(rustflags.iter().cloned().map(toml::Value::String).collect());
	format!("target.{WASM_TARGET}.rustflags={array}")
}

/// The `.wasm` the client's cdylib artifact in cargo's JSON message stream
/// wrote: the compiled client, wherever the profile and target directory put
/// it. `manifest` is the client package's `Cargo.toml`, which picks its
/// artifact out of the stream. A dependency that also declares a `cdylib` is
/// compiled as one, and its `.wasm` arrives before the client's, so the
/// first cdylib in the stream is not necessarily the client.
///
/// The compiler's diagnostics print along the way; with
/// `--message-format=json-render-diagnostics` they exist only in this
/// stream, so a reader that dropped them hid warnings and errors.
pub fn wasm_in_messages(messages: impl BufRead, manifest: &Path) -> Result<Option<PathBuf>> {
	let mut wasm = None;

	crate::cargo_messages::stream(messages, |message| {
		let is_cdylib = message
			.target
			.as_ref()
			.is_some_and(|target| target.kind.iter().any(|kind| kind == "cdylib"));
		let is_client = message.manifest_path.as_deref() == Some(manifest);

		if message.reason != "compiler-artifact" || !is_cdylib || !is_client || wasm.is_some() {
			return;
		}

		wasm = message
			.filenames
			.iter()
			.find(|file| {
				file.extension()
					.is_some_and(|extension| extension == "wasm")
			})
			.cloned();
	})?;

	Ok(wasm)
}

const WASM_RELEASE_PANIC_ENV: &str = "CARGO_PROFILE_RELEASE_PANIC";
const WASM_RELEASE_STRIP_ENV: &str = "CARGO_PROFILE_RELEASE_STRIP";
const WASM_RELEASE_BUILD_OVERRIDE_STRIP_ENV: &str = "CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_STRIP";

/// A `cargo build --package <package> --lib --target wasm32-unknown-unknown`
/// command carrying `options`.
///
/// For default release Wasm builds (`Optimize::Fast`, where `options.release`
/// is set and no custom `--profile` overrides `release`), this passes
/// `CARGO_PROFILE_RELEASE_PANIC=abort` and `CARGO_PROFILE_RELEASE_STRIP=symbols`
/// when the caller and ambient environment did not already set them — cutting
/// Wasm size without paying fat-LTO compile times or requiring manifest edits.
/// When injecting `strip = "symbols"`, it also sets
/// `CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_STRIP=none` (unless overridden) so
/// host proc-macros stay loadable on macOS 27 (`rust-lang/rust#157750`).
#[must_use]
pub fn wasm_build_command(root: &Path, package: &str, options: &CargoOptions) -> Command {
	wasm_build_command_with_env(root, package, options, |name| {
		std::env::var_os(name).is_some()
	})
}

fn wasm_build_command_with_env(
	root: &Path,
	package: &str,
	options: &CargoOptions,
	mut env_is_set: impl FnMut(&str) -> bool,
) -> Command {
	let mut command = cargo_build_command(root, package, options);
	command
		.arg("--lib")
		.arg("--target")
		.arg(WASM_TARGET)
		.arg("--message-format=json-render-diagnostics");

	if options.release && options.profile.is_none() {
		let mut is_unset = |key: &str| !options.env.contains_key(key) && !env_is_set(key);

		if is_unset(WASM_RELEASE_PANIC_ENV) {
			command.env(WASM_RELEASE_PANIC_ENV, "abort");
		}

		if is_unset(WASM_RELEASE_STRIP_ENV) {
			command.env(WASM_RELEASE_STRIP_ENV, "symbols");

			if is_unset(WASM_RELEASE_BUILD_OVERRIDE_STRIP_ENV) {
				command.env(WASM_RELEASE_BUILD_OVERRIDE_STRIP_ENV, "none");
			}
		}
	}

	command
}

/// Compiles the client crate to wasm. Pure: runs cargo, returns the artifact.
///
/// Only the library is built (`--lib`), so a package that is both the server
/// binary and the wasm client never tries to compile its server for wasm.
///
/// The artifact's path comes from cargo's JSON messages rather than from
/// cargo's directory naming, so any profile (`bundle.cargo_profile` included)
/// and any target directory resolve exactly. Diagnostics reach the terminal
/// through the same stream; see [`wasm_in_messages`].
pub fn compile_wasm(root: &Path, client: &ClientInfo, options: &CargoOptions) -> Result<PathBuf> {
	let mut child = wasm_build_command(root, &client.name, options)
		.stdout(Stdio::piped())
		.spawn()
		.context("could not run cargo for the wasm build")?;
	let messages = child
		.stdout
		.take()
		.context("cargo's output was not captured")?;
	let wasm = wasm_in_messages(BufReader::new(messages), &client.manifest_path)?;
	let status = child.wait().context("could not wait for cargo")?;
	anyhow::ensure!(status.success(), "wasm build failed");
	let path = wasm.with_context(|| {
		format!(
			"cargo built `{}` but reported no .wasm artifact",
			client.name
		)
	})?;
	anyhow::ensure!(
		path.is_file(),
		"cargo reported {} but it is missing",
		path.display()
	);
	Ok(path)
}

/// What [`bindgen`] writes: a debug build in one module by default.
#[derive(Clone, Copy, Debug, Default)]
pub struct BindOptions {
	/// Drops the name and producers sections, which only debuggers and
	/// telemetry read.
	pub release: bool,
	/// The main module keeps the linker exports its chunks import, and keeps
	/// symbol names mangled so they still match the chunks'.
	pub split: bool,
	/// A release's module keeps its functions' names, which the build has to
	/// take out. Nothing else that is written has them.
	pub keep_names: bool,
}

/// Runs wasm-bindgen in-process over the compiled wasm. Pure: writes the glue
/// into `out_dir`, named after `out_name`.
///
/// Standalone modules discard relocation metadata before optimization:
/// Binaryen cannot optimize modules that retain a `linking` section.
pub fn bindgen(
	wasm_path: &Path,
	out_dir: &Path,
	out_name: &str,
	options: BindOptions,
) -> Result<()> {
	let BindOptions {
		release,
		split,
		keep_names,
	} = options;
	let mut bindgen = wasm_bindgen_cli_support::Bindgen::new();
	let mut names = Vec::new();

	if keep_names {
		let wasm = std::fs::read(wasm_path)
			.with_context(|| format!("could not read {}", wasm_path.display()))?;
		let (bare, taken) = crate::function_names::take_from(&wasm)?;
		bindgen.input_bytes(out_name, bare);
		names = taken;
	} else {
		bindgen.input_path(wasm_path);
	}

	let mut output = bindgen
		.out_name(out_name)
		.web(true)
		.context("the web output target is unavailable")?
		// The library defaults to omitting the default module path, unlike the
		// `wasm-bindgen` CLI; without it the glue's `init()` requires the
		// caller to pass the `.wasm` URL, and a plain `await init()` — as the
		// scaffold's `index.html` writes it — fails in the browser.
		.omit_default_module_path(false)
		.typescript(false)
		.keep_lld_exports(split)
		.demangle(!split)
		.debug(!release)
		.remove_name_section(release && !keep_names)
		.remove_producers_section(release)
		.generate_output()
		.with_context(|| format!("wasm-bindgen failed on {}", wasm_path.display()))?;

	if !split {
		let metadata: Vec<_> = output
			.wasm()
			.customs
			.iter()
			.filter(|(_, section)| {
				section.name() == "linking" || section.name().starts_with("reloc.")
			})
			.map(|(id, _)| id)
			.collect();

		for id in metadata {
			output.wasm_mut().customs.delete(id);
		}
	}

	// A function keeps the index it came with, and new ones follow.
	for function in output.wasm_mut().funcs.iter_mut() {
		if let Some(name) = names.get(function.id().index()) {
			function.name = Some(name.clone());
		}
	}

	output
		.emit(out_dir)
		.with_context(|| format!("could not write bound wasm to {}", out_dir.display()))?;
	Ok(())
}

/// The binaryen release leptoskit builds and tests release clients with: the
/// one its generated Dockerfiles install. [`BINARYEN_MIN_VERSION`] is the
/// oldest release anything else may be.
pub const BINARYEN_TESTED_VERSION: u32 = 132;

/// The oldest binaryen release leptoskit supports. Versions 108 and 109 write
/// every table export with index 0 (`WasmBinaryWriter::writeExports`, fixed in
/// 110), so after `wasm-opt` a release client's `__wbindgen_externrefs` export
/// points at the fixed-size function table; the glue then throws
/// `RangeError: WebAssembly.Table.grow(): failed to grow table by 4` before any
/// page hydrates.
pub const BINARYEN_MIN_VERSION: u32 = 110;

/// What a `wasm-opt --version` line says about the release leptoskit needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binaryen {
	/// The release is at or above [`BINARYEN_MIN_VERSION`].
	Supported(u32),
	/// The release predates [`BINARYEN_MIN_VERSION`] and corrupts the client.
	TooOld(u32),
	/// The line names no release: warned about, never failed on.
	Unreadable,
}

impl Binaryen {
	/// The release leptoskit finds in `version_line`, and whether it supports
	/// it. Only the release number's digits are read, so a checkout's
	/// `wasm-opt version 132 (version_132-12-gabc1234)` reads as 132.
	#[must_use]
	pub fn detect(version_line: &str) -> Self {
		let mut words = version_line.split_whitespace();

		if !words.any(|word| word == "version") {
			return Self::Unreadable;
		}

		let digits: String = words
			.next()
			.unwrap_or_default()
			.chars()
			.take_while(char::is_ascii_digit)
			.collect();

		match digits.parse() {
			Ok(release) if release >= BINARYEN_MIN_VERSION => Self::Supported(release),
			Ok(release) => Self::TooOld(release),
			Err(_) => Self::Unreadable,
		}
	}
}

/// The error for a `wasm-opt` older than [`BINARYEN_MIN_VERSION`]: the version
/// found, why it breaks the site, the version leptoskit tests with, and the two
/// ways out.
#[must_use]
pub fn unsupported_binaryen_message(release: u32) -> String {
	format!(
		"wasm-opt version {release} is older than the version {BINARYEN_MIN_VERSION} leptoskit \
		 requires: releases before 110 write every table export with index 0, so the client's \
		 `__wbindgen_externrefs` export points at the function table and the browser throws \
		 `RangeError: WebAssembly.Table.grow(): failed to grow table by 4` before any page \
		 hydrates. Install binaryen {BINARYEN_TESTED_VERSION}, the release leptoskit tests with \
		 (https://leptoskit.dev/docs/guide/01-installation.html#binaryen), or set \
		 `bundle.wasm_opt = false` under [bundle] in leptoskit.toml to ship the client \
		 unoptimized."
	)
}

/// Whether a build has already warned about a `wasm-opt --version` line that
/// names no release: a release build checks it before compiling and again for
/// every module it then optimizes, and should say it once.
static UNREADABLE_BINARYEN_WARNED: std::sync::atomic::AtomicBool =
	std::sync::atomic::AtomicBool::new(false);

/// Fails when the `wasm-opt` on `PATH` cannot build a release client: missing,
/// or older than [`BINARYEN_MIN_VERSION`]. Every path that runs `wasm-opt` —
/// the web client's modules and a native guest — goes through this one check.
///
/// A `--version` line with no release number is warned about once and
/// accepted: a malformed line is not evidence of a known-bad tool.
///
/// # Errors
///
/// Fails when `wasm-opt` does not run, or reports a release older than
/// [`BINARYEN_MIN_VERSION`].
pub fn ensure_supported_binaryen() -> Result<()> {
	let _ = ensure_supported_binaryen_version()?;
	Ok(())
}

/// Validates binaryen like [`ensure_supported_binaryen`] and returns the raw
/// `wasm-opt --version` line for cache fingerprinting.
fn ensure_supported_binaryen_version() -> Result<String> {
	let line = wasm_opt_version()?;

	match Binaryen::detect(&line) {
		Binaryen::Supported(_) => Ok(line),
		Binaryen::TooOld(release) => Err(anyhow::anyhow!(unsupported_binaryen_message(release))),
		Binaryen::Unreadable => {
			if !UNREADABLE_BINARYEN_WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
				crate::ui::warning(format!(
					"`wasm-opt --version` printed `{line}`, which names no binaryen release; \
					 leptoskit needs version {BINARYEN_MIN_VERSION} or newer and continues \
					 without checking it"
				));
			}

			Ok(line)
		}
	}
}

/// The wasm features `wasm-opt` must accept: the ones rustc emits for
/// `wasm32-unknown-unknown` by default since Rust 1.87.
const WASM_OPT_FEATURES: [&str; 6] = [
	"--enable-bulk-memory",
	"--enable-nontrapping-float-to-int",
	"--enable-sign-ext",
	"--enable-mutable-globals",
	"--enable-reference-types",
	"--enable-multivalue",
];

/// Minifies every JavaScript file under `pkg_dir` in place.
///
/// esbuild keeps export names and `import.meta`, and it does not bundle, so
/// the glue, its snippets, and the chunk loader still import one another.
/// Release builds run this beside [`optimize`].
pub fn minify_javascript(pkg_dir: &Path) -> Result<()> {
	let mut scripts = Vec::new();

	for entry in walkdir::WalkDir::new(pkg_dir) {
		let entry = entry.with_context(|| format!("could not read {}", pkg_dir.display()))?;
		let path = entry.path();
		let javascript = path.extension().and_then(|extension| extension.to_str()) == Some("js");

		if entry.file_type().is_file() && javascript {
			scripts.push(path.to_path_buf());
		}
	}

	for script in scripts {
		minify_script(&script)?;
	}

	Ok(())
}

/// One script, minified onto itself.
fn minify_script(script: &Path) -> Result<()> {
	let minified = script.with_extension("min.js");
	let status = Command::new("esbuild")
		.arg(script)
		.args([
			"--minify",
			"--format=esm",
			"--target=esnext",
			"--legal-comments=none",
		])
		.arg(format!("--outfile={}", minified.display()))
		.status()
		.context(
			"could not run esbuild; install it or set `bundle.wasm_opt = false` in leptoskit.toml",
		)?;
	anyhow::ensure!(status.success(), "esbuild failed on {}", script.display());
	std::fs::rename(&minified, script).with_context(|| {
		format!(
			"could not replace {} with {}",
			script.display(),
			minified.display()
		)
	})?;
	Ok(())
}

/// The `esbuild --version` line, part of the bindgen fingerprint in release.
pub fn esbuild_version() -> Result<String> {
	let output = Command::new("esbuild").arg("--version").output().context(
		"could not run esbuild; install it or set `bundle.wasm_opt = false` in leptoskit.toml",
	)?;
	anyhow::ensure!(output.status.success(), "`esbuild --version` failed");
	let mut version = String::from_utf8(output.stdout).context("esbuild version was not UTF-8")?;

	if version.is_empty() {
		version = String::from_utf8(output.stderr).context("esbuild version was not UTF-8")?;
	}

	Ok(version.trim().to_owned())
}

/// Optimizes the processed wasm in place with `wasm-opt -Oz`, stripping debug
/// and producer metadata and enabling `--low-memory-unused` (LLVM reserves low
/// linear memory as a null guard). Pure.
///
/// # Errors
///
/// Fails before running `wasm-opt` when the installed binaryen is missing or
/// older than [`BINARYEN_MIN_VERSION`]; see [`ensure_supported_binaryen`].
pub fn optimize(wasm_path: &Path) -> Result<()> {
	optimize_with(wasm_path, false, None)
}

/// Optimizes the processed wasm in place with `wasm-opt -Oz`, optionally
/// passing `--converge` to iterate optimization passes until output size stops
/// shrinking (used when `bundle.optimize = "smallest"`), and listing the names
/// of the functions it ends up with in `names` before it strips them.
///
/// # Errors
///
/// Fails before running `wasm-opt` when the installed binaryen is missing or
/// older than [`BINARYEN_MIN_VERSION`]; see [`ensure_supported_binaryen`].
pub fn optimize_with(wasm_path: &Path, converge: bool, names: Option<&Path>) -> Result<()> {
	ensure_supported_binaryen()?;
	let mut command = Command::new("wasm-opt");
	command.arg("-Oz").args(WASM_OPT_FEATURES);

	if let Some(names) = names {
		command.arg(format!("--symbolmap={}", names.display()));
	}

	command
		.arg("--strip-debug")
		.arg("--strip-producers")
		.arg("--low-memory-unused");

	if converge {
		command.arg("--converge");
	}

	let status = command
		.arg(wasm_path)
		.arg("-o")
		.arg(wasm_path)
		.status()
		.context("could not run wasm-opt; is binaryen installed?")?;
	anyhow::ensure!(status.success(), "wasm-opt failed");
	Ok(())
}

/// Writes a number as WebAssembly does.
pub(crate) fn write_uleb128(out: &mut Vec<u8>, mut value: u32) {
	loop {
		let mut byte = (value & 0x7f) as u8;
		value >>= 7;

		if value != 0 {
			byte |= 0x80;
		}

		out.push(byte);

		if value == 0 {
			break;
		}
	}
}

/// Strips dead browser `wasm-bindgen` metadata and exports from a native guest
/// Wasm module in place.
///
/// Native guests share dependencies (such as `reactive_graph`) that pull in
/// `wasm-bindgen` on `wasm32`, leaving large `__wasm_bindgen_unstable` custom
/// sections and `__wbindgen_*` / `__wbg_*` exports that the native host never
/// calls. Removing them lets `wasm-opt` dead-code-eliminate the unreachable
/// browser glue as well.
pub fn strip_guest_metadata(wasm_path: &Path) -> Result<()> {
	let bytes = std::fs::read(wasm_path)
		.with_context(|| format!("could not read {}", wasm_path.display()))?;
	let stripped = strip_guest_metadata_bytes(&bytes)?;
	std::fs::write(wasm_path, stripped)
		.with_context(|| format!("could not write {}", wasm_path.display()))?;
	Ok(())
}

/// Pure byte-to-byte implementation of [`strip_guest_metadata`].
pub fn strip_guest_metadata_bytes(bytes: &[u8]) -> Result<Vec<u8>> {
	anyhow::ensure!(
		bytes.len() >= 8 && &bytes[..4] == b"\0asm",
		"not a WebAssembly binary"
	);

	let mut out = Vec::with_capacity(bytes.len());
	out.extend_from_slice(&bytes[..8]);

	for payload in wasmparser::Parser::new(0).parse_all(bytes) {
		let payload = payload.context("could not parse wasm guest module")?;

		match payload {
			wasmparser::Payload::CustomSection(reader)
				if matches!(
					reader.name(),
					"__wasm_bindgen_unstable" | "producers" | "name"
				) || reader.name().starts_with("__wasm_bindgen") => {}
			wasmparser::Payload::ExportSection(reader) => {
				let mut kept = Vec::new();

				for export in reader {
					let export = export.context("could not parse wasm export")?;

					if export.name.starts_with("__wbindgen_") || export.name.starts_with("__wbg_") {
						continue;
					}

					kept.push(export);
				}

				if !kept.is_empty() {
					let mut section = Vec::new();
					write_uleb128(
						&mut section,
						u32::try_from(kept.len()).context("too many wasm exports")?,
					);

					for export in kept {
						write_uleb128(
							&mut section,
							u32::try_from(export.name.len())
								.context("wasm export name too long")?,
						);
						section.extend_from_slice(export.name.as_bytes());

						let kind = match export.kind {
							wasmparser::ExternalKind::Func => 0x00,
							wasmparser::ExternalKind::Table => 0x01,
							wasmparser::ExternalKind::Memory => 0x02,
							wasmparser::ExternalKind::Global => 0x03,
							wasmparser::ExternalKind::Tag => 0x04,
							other @ wasmparser::ExternalKind::FuncExact => {
								anyhow::bail!("unsupported wasm export kind: {other:?}")
							}
						};

						section.push(kind);
						write_uleb128(&mut section, export.index);
					}

					out.push(7);
					write_uleb128(
						&mut out,
						u32::try_from(section.len()).context("wasm export section too large")?,
					);
					out.extend_from_slice(&section);
				}
			}
			other => {
				if let Some((id, range)) = other.as_section() {
					let start = usize::try_from(range.start).context("wasm section offset")?;
					let end = usize::try_from(range.end).context("wasm section end")?;
					let slice = &bytes[start..end];
					out.push(id);
					write_uleb128(
						&mut out,
						u32::try_from(slice.len()).context("wasm section too large")?,
					);
					out.extend_from_slice(slice);
				}
			}
		}
	}

	Ok(out)
}

/// Flags passed to `wasm-opt` when optimizing a native guest Wasm module.
const GUEST_WASM_OPT_FLAGS: [&str; 6] = [
	"-O3",
	"--one-caller-inline-max-function-size",
	"0",
	"--strip-debug",
	"--strip-producers",
	"--low-memory-unused",
];

/// Optimizes a wasm guest in place: strips dead browser `wasm-bindgen`
/// metadata/exports, then runs `wasm-opt -O3` with `--strip-debug` and
/// `--strip-producers`.
///
/// The guest runs under an interpreter that translates each function the
/// first time it is called, so the flags favor speed and keep functions
/// apart: binaryen's default of inlining any function into its only caller
/// made the first showing of a screen translate code its frames never run.
/// On leptoskit's screen benchmark, against `-Oz`, showing a screen the
/// first time costs 14% fewer host instructions and creating 1,000 cards 6%
/// fewer, scrolling is within 0.3%, and the module compresses no larger.
///
/// # Errors
///
/// Fails before running `wasm-opt` when the installed binaryen is missing or
/// older than [`BINARYEN_MIN_VERSION`]; see [`ensure_supported_binaryen`].
pub fn optimize_guest(wasm_path: &Path) -> Result<()> {
	let _ = ensure_supported_binaryen_version()?;
	run_optimize_guest(wasm_path)
}

fn run_optimize_guest(wasm_path: &Path) -> Result<()> {
	strip_guest_metadata(wasm_path)?;
	let status = Command::new("wasm-opt")
		.args(GUEST_WASM_OPT_FLAGS)
		.args(WASM_OPT_FEATURES)
		.arg(wasm_path)
		.arg("-o")
		.arg(wasm_path)
		.status()
		.context("could not run wasm-opt; is binaryen installed?")?;
	anyhow::ensure!(status.success(), "wasm-opt failed");
	Ok(())
}

/// Content-addressed cached version of [`optimize_guest`].
///
/// Keyed by the unoptimized module bytes, the `wasm-opt --version` line, and
/// the guest optimization flags under
/// `<target_dir>/leptoskit/cache/guest-opt/<digest>.wasm`.
///
/// Returns `Ok(true)` when a cached module was copied into `wasm_path` without
/// invoking `wasm-opt`, and `Ok(false)` when `wasm-opt` ran and stored the
/// result.
///
/// # Errors
///
/// Fails when binaryen is missing or unsupported, when `wasm-opt` fails, or
/// when reading/writing the module or cache entry fails.
pub fn optimize_guest_cached(wasm_path: &Path, target_dir: &Path) -> Result<bool> {
	static CACHE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

	let version = ensure_supported_binaryen_version()?;
	let digest = Fingerprint::new("guest-wasm-opt", &version)
		.with_file("wasm", wasm_path)
		.with_input("flags", GUEST_WASM_OPT_FLAGS.join(" "))
		.with_input("features", WASM_OPT_FEATURES.join(" "))
		.with_input("strip_guest_metadata", "v1")
		.digest();
	let cache_dir = target_dir.join("leptoskit").join("cache").join("guest-opt");
	let cached = cache_dir.join(format!("{digest}.wasm"));

	if let Ok(bytes) = std::fs::read(&cached)
		&& bytes.starts_with(b"\0asm")
	{
		std::fs::write(wasm_path, &bytes)
			.with_context(|| format!("could not write cached guest {}", wasm_path.display()))?;

		return Ok(true);
	}

	run_optimize_guest(wasm_path)?;

	std::fs::create_dir_all(&cache_dir)
		.with_context(|| format!("could not create {}", cache_dir.display()))?;
	let seq = CACHE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	let partial = cached.with_extension(format!("{}.{seq}.partial", std::process::id()));
	std::fs::copy(wasm_path, &partial)
		.with_context(|| format!("could not stage cached guest {}", partial.display()))?;
	std::fs::rename(&partial, &cached)
		.with_context(|| format!("could not store cached guest {}", cached.display()))?;

	Ok(false)
}

/// The SHA-256 of a file's bytes, hex encoded.
pub fn hash_file(path: &Path) -> Result<String> {
	let bytes =
		std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
	Ok(hash_bytes(&bytes))
}

/// One `cargo metadata --no-deps` call, shared by every consumer in a build
/// so the fixed cost lands once.
pub fn cargo_metadata(root: &Path) -> Result<CargoMetadata> {
	let output = Command::new("cargo")
		.env_remove(leptoskit_config::cli::SIGNING_KEY_ENV)
		.args(["metadata", "--no-deps", "--format-version", "1"])
		.current_dir(root)
		.output()
		.context("could not run cargo metadata")?;
	anyhow::ensure!(
		output.status.success(),
		"cargo metadata failed: {}",
		String::from_utf8_lossy(&output.stderr)
	);
	serde_json::from_slice(&output.stdout).context("could not parse cargo metadata")
}

/// The `wasm-opt --version` line, part of the bindgen fingerprint in release.
pub fn wasm_opt_version() -> Result<String> {
	let output = Command::new("wasm-opt").arg("--version").output().context(
		"could not run wasm-opt; install binaryen or set `bundle.wasm_opt = false` in \
		 leptoskit.toml",
	)?;
	anyhow::ensure!(output.status.success(), "`wasm-opt --version` failed");
	Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// How a project's locked wasm-bindgen relates to the in-process bindgen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindgenCompatibility {
	/// The lockfile resolves no wasm-bindgen crate.
	NotLocked,
	/// Every locked wasm-bindgen version matches the embedded schema.
	Compatible,
	/// The lockfile resolves versions the embedded bindgen cannot process.
	Mismatch {
		/// The locked versions that differ from the embedded schema.
		locked: Vec<String>,
	},
}

#[derive(Deserialize)]
struct Lockfile {
	#[serde(default)]
	package: Vec<LockedPackage>,
}

#[derive(Deserialize)]
struct LockedPackage {
	name: String,
	version: String,
}

/// The version of the wasm-bindgen crate this CLI embeds, such as `0.2.129`.
#[must_use]
pub fn embedded_wasm_bindgen() -> semver::Version {
	// `version()` is the crate version, followed by a git revision when
	// wasm-bindgen was built from a checkout.
	let version = wasm_bindgen_shared::version();
	let number = version.split_whitespace().next().unwrap_or_default();
	semver::Version::parse(number).expect("wasm-bindgen reports a semver version")
}

/// Whether wasm built against wasm-bindgen `version` binds with the embedded
/// wasm-bindgen. Bindgen requires the two *schema* versions to match, and
/// wasm-bindgen sets its schema version to the release that last changed the
/// schema, so every release from that one up to the embedded one shares it.
fn binds_with_embedded(version: &str) -> bool {
	let (Ok(version), Ok(schema)) = (
		semver::Version::parse(version),
		semver::Version::parse(wasm_bindgen_shared::SCHEMA_VERSION),
	) else {
		return false;
	};
	schema <= version && version <= embedded_wasm_bindgen()
}

/// Compares the `wasm-bindgen` versions in a `Cargo.lock` with the
/// wasm-bindgen embedded in this CLI: each must share its schema, which
/// wasm-bindgen refuses to bind across.
pub fn wasm_bindgen_compatibility(lockfile: &str) -> Result<BindgenCompatibility> {
	let lockfile: Lockfile = toml::from_str(lockfile).context("could not parse Cargo.lock")?;
	let versions: Vec<String> = lockfile
		.package
		.into_iter()
		.filter(|package| package.name == "wasm-bindgen")
		.map(|package| package.version)
		.collect();

	if versions.is_empty() {
		return Ok(BindgenCompatibility::NotLocked);
	}

	let locked: Vec<String> = versions
		.into_iter()
		.filter(|version| !binds_with_embedded(version))
		.collect();

	if locked.is_empty() {
		Ok(BindgenCompatibility::Compatible)
	} else {
		Ok(BindgenCompatibility::Mismatch { locked })
	}
}

/// The error message for a mismatched lockfile.
#[must_use]
pub fn mismatch_message(locked: &[String]) -> String {
	let embedded = embedded_wasm_bindgen();
	let schema = wasm_bindgen_shared::SCHEMA_VERSION;
	format!(
		"the project locks wasm-bindgen {}, but leptoskit embeds wasm-bindgen {embedded}, which \
		 binds wasm from wasm-bindgen {schema} through {embedded} only; run `cargo update \
		 --package wasm-bindgen --precise {embedded}` or pin `wasm-bindgen = \"={embedded}\"` in \
		 `[workspace.dependencies]`",
		locked.join(", ")
	)
}

/// The error message for a mismatched `lockfile`, naming its exact path and
/// `--manifest-path` so nested workspaces do not update the outer monorepo's
/// lockfile by mistake.
#[must_use]
pub fn mismatch_message_for(lockfile: &Path, locked: &[String]) -> String {
	let embedded = embedded_wasm_bindgen();
	let schema = wasm_bindgen_shared::SCHEMA_VERSION;
	let manifest_flag = lockfile
		.parent()
		.filter(|dir| !dir.as_os_str().is_empty() && *dir != Path::new("."))
		.map(|dir| format!(" --manifest-path {}", dir.join("Cargo.toml").display()))
		.unwrap_or_default();
	format!(
		"{} locks wasm-bindgen {}, but leptoskit embeds wasm-bindgen {embedded}, which binds wasm \
		 from wasm-bindgen {schema} through {embedded} only; run `cargo update{manifest_flag} \
		 --package wasm-bindgen --precise {embedded}` or pin `wasm-bindgen = \"={embedded}\"` in \
		 `[workspace.dependencies]`",
		lockfile.display(),
		locked.join(", ")
	)
}

/// Fails with a clear message when the lockfile at `lockfile` resolves a
/// wasm-bindgen the embedded bindgen cannot process. A missing lockfile or
/// one without wasm-bindgen passes: there is nothing to disagree with.
pub fn ensure_wasm_bindgen_compatible(lockfile: &Path) -> Result<()> {
	let contents = match std::fs::read_to_string(lockfile) {
		Ok(contents) => contents,

		Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
		Err(error) => {
			return Err(error).with_context(|| format!("could not read {}", lockfile.display()));
		}
	};

	match wasm_bindgen_compatibility(&contents)
		.with_context(|| format!("could not check {}", lockfile.display()))?
	{
		BindgenCompatibility::NotLocked | BindgenCompatibility::Compatible => Ok(()),
		BindgenCompatibility::Mismatch { locked } => {
			anyhow::bail!(mismatch_message_for(lockfile, &locked))
		}
	}
}

/// Environment variable controlling automatic fast host linker selection.
/// Set `LEPTOSKIT_LINKER=default` (or `off`/`none`) to opt out, or `mold`/`lld`
/// to force a specific linker on Linux host builds.
pub const LINKER_ENV: &str = "LEPTOSKIT_LINKER";

/// Fast native linker auto-selected for Linux host builds (`lk build` / `lk dev`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostLinker {
	/// `mold` (`-fuse-ld=mold`).
	Mold,
	/// LLVM `lld` (`-fuse-ld=lld`).
	Lld,
}

impl HostLinker {
	/// Short display name for timings and diagnostics.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Mold => "mold",
			Self::Lld => "lld",
		}
	}
}

/// Cargo `--config` arguments to link host binaries for `host_triple` with
/// `linker` without touching `RUSTFLAGS` or `wasm32-unknown-unknown` builds.
#[must_use]
pub fn host_linker_config(host_triple: &str, linker: HostLinker, has_clang: bool) -> Vec<String> {
	let flag = match linker {
		HostLinker::Mold => "link-arg=-fuse-ld=mold",
		HostLinker::Lld => "link-arg=-fuse-ld=lld",
	};

	let flags = toml::Value::Array(vec![
		toml::Value::String("-C".to_owned()),
		toml::Value::String(flag.to_owned()),
	]);
	let mut entries = Vec::new();

	if linker == HostLinker::Mold && has_clang {
		entries.push(format!("target.{host_triple}.linker=\"clang\""));
	}

	entries.push(format!("target.{host_triple}.rustflags={flags}"));
	entries
}

/// Detects an installed fast host linker and returns its Cargo `--config`
/// entries for the current host target triple.
///
/// Only activates on Linux when `RUSTFLAGS` is unset, `LEPTOSKIT_LINKER` is not
/// `default`/`off`/`none`, and the workspace `.cargo/config(.toml)` does not
/// already configure a custom linker or `-fuse-ld`.
#[must_use]
pub fn detect_host_linker_config(workspace_root: &Path) -> Option<(HostLinker, Vec<String>)> {
	if std::env::var_os("RUSTFLAGS").is_some() {
		return None;
	}

	let env_override = std::env::var(LINKER_ENV).ok();
	let has_project_config = has_project_linker_config(workspace_root);
	let linker = select_host_linker(
		std::env::consts::OS,
		env_override.as_deref(),
		has_project_config,
		command_on_path,
	)?;
	let triple = host_target_triple()?;
	let has_clang = command_on_path("clang");
	Some((linker, host_linker_config(triple, linker, has_clang)))
}

fn select_host_linker(
	target_os: &str,
	env_override: Option<&str>,
	has_project_config: bool,
	mut has_tool: impl FnMut(&str) -> bool,
) -> Option<HostLinker> {
	if let Some(value) = env_override
		.map(str::trim)
		.filter(|value| !value.is_empty())
	{
		return match value.to_ascii_lowercase().as_str() {
			"mold" => Some(HostLinker::Mold),
			"lld" | "ld.lld" => Some(HostLinker::Lld),
			_ => None,
		};
	}

	if target_os != "linux" || has_project_config {
		return None;
	}

	if has_tool("mold") && (has_tool("clang") || has_tool("gcc")) {
		return Some(HostLinker::Mold);
	}

	if has_tool("ld.lld") || has_tool("lld") {
		return Some(HostLinker::Lld);
	}

	None
}

fn has_project_linker_config(workspace_root: &Path) -> bool {
	for relative in [".cargo/config.toml", ".cargo/config"] {
		let path = workspace_root.join(relative);
		let Ok(contents) = std::fs::read_to_string(path) else {
			continue;
		};

		if config_sets_linker(&contents) {
			return true;
		}
	}

	false
}

fn config_sets_linker(contents: &str) -> bool {
	contents.lines().any(|line| {
		let trimmed = line.split('#').next().unwrap_or_default().trim();
		trimmed.starts_with("linker")
			|| trimmed.contains("-fuse-ld=")
			|| trimmed.contains("--ld-path=")
	})
}

fn command_on_path(program: &str) -> bool {
	let Some(paths) = std::env::var_os("PATH") else {
		return false;
	};
	std::env::split_paths(&paths).any(|dir| dir.join(program).is_file())
}

pub(crate) fn host_target_triple() -> Option<&'static str> {
	static HOST: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
	HOST.get_or_init(|| {
		let output = Command::new("rustc")
			.env_remove(leptoskit_config::cli::SIGNING_KEY_ENV)
			.arg("-vV")
			.output()
			.ok()?;
		if !output.status.success() {
			return None;
		}

		String::from_utf8_lossy(&output.stdout)
			.lines()
			.find_map(|line| {
				line.strip_prefix("host:")
					.map(|rest| rest.trim().to_owned())
			})
	})
	.as_deref()
}

#[cfg(test)]
mod host_linker_tests {
	use super::*;

	#[test]
	fn selects_mold_then_lld_on_linux_and_respects_overrides() {
		assert_eq!(
			select_host_linker("linux", None, false, |tool| matches!(
				tool,
				"mold" | "clang" | "ld.lld"
			)),
			Some(HostLinker::Mold)
		);
		assert_eq!(
			select_host_linker("linux", None, false, |tool| tool == "ld.lld"),
			Some(HostLinker::Lld)
		);
		assert_eq!(
			select_host_linker("linux", None, true, |_| true),
			None,
			"project .cargo/config.toml linker must win"
		);
		assert_eq!(
			select_host_linker("macos", None, false, |_| true),
			None,
			"macOS uses Apple's native ld-prime by default"
		);
		assert_eq!(
			select_host_linker("linux", Some("default"), false, |_| true),
			None
		);
		assert_eq!(
			select_host_linker("linux", Some("lld"), true, |_| false),
			Some(HostLinker::Lld)
		);
	}

	#[test]
	fn host_linker_config_targets_only_host_triple() {
		let mold = host_linker_config("x86_64-unknown-linux-gnu", HostLinker::Mold, true);
		assert_eq!(
			mold,
			vec![
				"target.x86_64-unknown-linux-gnu.linker=\"clang\"",
				"target.x86_64-unknown-linux-gnu.rustflags=[\"-C\", \"link-arg=-fuse-ld=mold\"]",
			]
		);
		let lld = host_linker_config("aarch64-unknown-linux-gnu", HostLinker::Lld, false);
		assert_eq!(
			lld,
			vec!["target.aarch64-unknown-linux-gnu.rustflags=[\"-C\", \"link-arg=-fuse-ld=lld\"]"]
		);
	}

	#[test]
	fn detects_existing_linker_settings_in_cargo_config() {
		assert!(config_sets_linker(
			"[target.x86_64-unknown-linux-gnu]\nlinker = \"clang\"\n"
		));
		assert!(config_sets_linker(
			"[target.x86_64-unknown-linux-gnu]\nrustflags = [\"-C\", \"link-arg=-fuse-ld=lld\"]\n"
		));
		assert!(!config_sets_linker(
			"# linker = \"mold\"\n[build]\njobs = 4\n"
		));
	}
}

#[cfg(test)]
mod platform_tests {
	use leptoskit_config::Platform;

	use super::*;

	#[test]
	fn platform_builds_disable_defaults_and_keep_other_cargo_options() {
		let options = CargoOptions {
			features: vec!["logging".into()],
			target_directory: Some(PathBuf::from(".leptoskit/ios/target")),
			..Default::default()
		}
		.with_platform(Platform::Ios)
		.unwrap();
		let command = cargo_build_command(Path::new("."), "demo_app", &options);
		let args: Vec<_> = command
			.get_args()
			.map(|arg| arg.to_string_lossy())
			.collect();

		assert!(args.iter().any(|arg| arg == "--no-default-features"));
		assert!(args.iter().any(|arg| arg == "logging,ios"));
		assert!(args.iter().any(|arg| arg == ".leptoskit/ios/target"));
	}

	#[test]
	fn configured_features_cannot_select_a_second_platform() {
		for conflicting in ["android", "demo_app/android"] {
			let options = CargoOptions {
				features: vec![conflicting.into()],
				..Default::default()
			};
			assert!(options.with_platform(Platform::Ios).is_err());
		}

		assert!(
			CargoOptions::default()
				.with_platform(Platform::Native)
				.is_err()
		);
	}
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use super::*;

	#[test]
	fn the_host_size_profile_optimizes_for_size_without_aborting() {
		let entries = host_smallest_profile_config();
		assert_eq!(
			entries[0],
			format!("profile.{HOST_SMALLEST_PROFILE}.inherits = \"release\"")
		);

		for setting in [
			"opt-level = \"z\"",
			"lto = true",
			"codegen-units = 1",
			"strip = \"symbols\"",
			"package.wasmi.opt-level = 3",
			"package.wasmi_core.opt-level = 3",
			"package.wasmi_ir.opt-level = 3",
			"package.leptoskit_yoga.opt-level = 3",
			"package.leptoskit_native.opt-level = 3",
			"build-override.strip = \"none\"",
		] {
			assert!(
				entries.iter().any(|entry| entry.ends_with(setting)),
				"{setting} missing from {entries:?}"
			);
		}

		assert!(
			!entries.iter().any(|entry| entry.contains("panic")),
			"the host profile must keep unwinding: {entries:?}"
		);
	}

	#[test]
	fn the_dev_profile_keeps_line_tables_and_selects_itself() {
		let entries = dev_profile_config();
		assert!(
			entries
				.iter()
				.all(|entry| { !entry.contains("lto") && !entry.contains("codegen-units") })
		);
		let options = CargoOptions::default().with_dev_profile();
		let args: Vec<_> = cargo_build_command(Path::new("."), "app", &options)
			.get_args()
			.map(|arg| arg.to_string_lossy().into_owned())
			.collect();
		assert!(
			args.windows(2)
				.any(|pair| pair == ["--profile", DEV_PROFILE])
		);
		assert!(!args.iter().any(|arg| arg == "--release"));
	}

	#[test]
	fn keeping_function_names_overrides_the_profile_s_strip() {
		let release = CargoOptions {
			release: true,
			..CargoOptions::default()
		};
		let smallest = release.with_profile(SMALLEST_PROFILE, smallest_profile_config());

		for (options, profile) in [(&release, "release"), (&smallest, SMALLEST_PROFILE)] {
			let named = options.with_function_names();
			// Cargo takes the last of two `--config` values for one key.
			let strip = named
				.config
				.iter()
				.rfind(|entry| entry.starts_with(&format!("profile.{profile}.strip")));
			assert_eq!(
				strip.map(String::as_str),
				Some(&*format!("profile.{profile}.strip = \"debuginfo\""))
			);
		}

		let dev = CargoOptions::default().with_function_names();
		assert_eq!(dev.config, [] as [String; 0]);
	}

	#[test]
	fn the_guest_size_profile_may_abort() {
		let smallest = smallest_profile_config();
		for setting in [
			"panic = \"abort\"",
			"strip = \"symbols\"",
			"build-override.strip = \"none\"",
		] {
			assert!(
				smallest.iter().any(|entry| entry.ends_with(setting)),
				"{setting} missing from {smallest:?}"
			);
		}

		let guest = guest_profile_config();
		for setting in [
			"opt-level = 3",
			"panic = \"abort\"",
			"strip = \"symbols\"",
			"build-override.strip = \"none\"",
		] {
			assert!(
				guest.iter().any(|entry| entry.ends_with(setting)),
				"{setting} missing from {guest:?}"
			);
		}
	}

	#[test]
	fn minify_javascript_keeps_exports_and_import_meta() {
		if esbuild_version().is_err() {
			return;
		}

		let root = std::env::temp_dir()
			.canonicalize()
			.unwrap()
			.join(format!("leptoskit-minify-js-{}", std::process::id()));
		std::fs::create_dir_all(&root).unwrap();
		let script = root.join("glue.js");
		std::fs::write(
			&script,
			"export function load() {\n\treturn new URL(\"./app.wasm\", import.meta.url);\n}\n",
		)
		.unwrap();
		minify_javascript(&root).expect("esbuild");
		let minified = std::fs::read_to_string(&script).unwrap();
		assert!(minified.contains("export"), "{minified}");
		assert!(minified.contains("load"), "{minified}");

		assert!(minified.contains("import.meta.url"), "{minified}");
		assert!(minified.len() < 80, "{minified}");
		std::fs::remove_dir_all(root).unwrap();
	}

	#[test]
	fn optimize_guest_runs_where_binaryen_is_installed() {
		// Machines without binaryen — device-only build hosts — cannot run
		// this; the build warns and skips there, and so does the test.
		if wasm_opt_version().is_err() {
			return;
		}

		let root = std::env::temp_dir()
			.canonicalize()
			.unwrap()
			.join(format!("leptoskit-optimize-guest-{}", std::process::id()));
		std::fs::create_dir_all(&root).unwrap();
		let module = root.join("guest.wasm");
		std::fs::write(&module, b"\0asm\x01\0\0\0").unwrap();
		optimize_guest(&module).expect("wasm-opt");
		let optimized = std::fs::read(&module).unwrap();

		assert_eq!(&optimized[..4], b"\0asm", "still a wasm module");
		std::fs::remove_dir_all(root).unwrap();
	}

	#[test]
	fn optimize_guest_cached_reuses_output_without_rerunning_wasm_opt() {
		if wasm_opt_version().is_err() {
			return;
		}

		let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
			"leptoskit-optimize-guest-cached-{}",
			std::process::id()
		));
		let _ = std::fs::remove_dir_all(&root);
		let target_dir = root.join("target");
		std::fs::create_dir_all(&target_dir).unwrap();

		let module = root.join("guest.wasm");
		let original = *b"\0asm\x01\0\0\0";
		std::fs::write(&module, original).unwrap();

		let first_hit = optimize_guest_cached(&module, &target_dir).expect("first wasm-opt");
		assert!(!first_hit, "first run must miss cache and invoke wasm-opt");
		assert_eq!(&std::fs::read(&module).unwrap()[..4], b"\0asm");

		let cache_dir = target_dir.join("leptoskit").join("cache").join("guest-opt");
		let entries: Vec<_> = std::fs::read_dir(&cache_dir)
			.unwrap()
			.map(|entry| entry.unwrap().path())
			.collect();
		assert_eq!(entries.len(), 1, "expected one cached guest artifact");

		// Overwrite the cache entry with a distinct valid wasm module so the
		// second call proves it copied from cache rather than re-running wasm-opt.
		let sentinel = b"\0asm\x01\0\0\0\x00\x05\x04note";
		std::fs::write(&entries[0], sentinel).unwrap();
		std::fs::write(&module, original).unwrap();

		let second_hit = optimize_guest_cached(&module, &target_dir).expect("cached hit");
		assert!(second_hit, "second run with identical input must hit cache");
		assert_eq!(std::fs::read(&module).unwrap(), sentinel);

		std::fs::remove_dir_all(root).unwrap();
	}

	#[test]
	fn strip_guest_metadata_drops_bindgen_sections_and_exports() {
		let mut module = Vec::from(*b"\0asm\x01\0\0\0");
		// Type section: () -> ()
		module.extend_from_slice(&[1, 4, 1, 0x60, 0, 0]);
		// Function section: 2 funcs of type 0
		module.extend_from_slice(&[3, 3, 2, 0, 0]);
		// Export section: leptoskit_main (func 0), __wbindgen_malloc (func 1),
		// __wbg_foo (func 1)
		let mut exports = Vec::new();
		exports.push(3);
		for (name, idx) in [
			("leptoskit_main", 0u8),
			("__wbindgen_malloc", 1u8),
			("__wbg_foo", 1u8),
		] {
			exports.push(name.len() as u8);
			exports.extend_from_slice(name.as_bytes());
			exports.push(0x00);
			exports.push(idx);
		}
		module.push(7);
		module.push(exports.len() as u8);
		module.extend_from_slice(&exports);

		// Code section: 2 empty bodies
		module.extend_from_slice(&[10, 7, 2, 2, 0, 0x0b, 2, 0, 0x0b]);
		// Custom section: __wasm_bindgen_unstable
		let custom_name = b"__wasm_bindgen_unstable";
		let mut custom = Vec::new();
		custom.push(custom_name.len() as u8);
		custom.extend_from_slice(custom_name);
		custom.extend_from_slice(&[1, 2, 3, 4]);
		module.push(0);
		module.push(custom.len() as u8);

		module.extend_from_slice(&custom);

		let stripped = strip_guest_metadata_bytes(&module).expect("strip succeeds");
		wasmparser::validate(&stripped).expect("stripped module is valid wasm");

		let mut kept_exports = Vec::new();
		let mut custom_names = Vec::new();

		for payload in wasmparser::Parser::new(0).parse_all(&stripped) {
			match payload.unwrap() {
				wasmparser::Payload::ExportSection(reader) => {
					for export in reader {
						kept_exports.push(export.unwrap().name.to_owned());
					}
				}
				wasmparser::Payload::CustomSection(reader) => {
					custom_names.push(reader.name().to_owned());
				}
				_ => {}
			}
		}

		assert_eq!(kept_exports, ["leptoskit_main"]);
		assert_eq!(custom_names, [] as [String; 0]);
	}

	#[test]
	fn binaryen_before_110_is_rejected_with_the_two_ways_out() {
		for release in [108, 109] {
			let line = format!("wasm-opt version {release}");

			assert_eq!(
				Binaryen::detect(&line),
				Binaryen::TooOld(release),
				"{line} must be rejected"
			);

			let message = unsupported_binaryen_message(release);

			for expected in [
				format!("wasm-opt version {release}"),
				BINARYEN_MIN_VERSION.to_string(),
				format!("binaryen {BINARYEN_TESTED_VERSION}"),
				"bundle.wasm_opt = false".to_owned(),
				"01-installation.html#binaryen".to_owned(),
				"WebAssembly.Table.grow()".to_owned(),
			] {
				assert!(
					message.contains(&expected),
					"{expected} missing from {message}"
				);
			}
		}
	}

	#[test]
	fn binaryen_110_and_later_pass_the_gate() {
		for (line, release) in [
			("wasm-opt version 110", 110),
			("wasm-opt version 132 (version_132)", 132),
			("wasm-opt version 132 (version_132-12-gabc1234)", 132),
		] {
			assert_eq!(
				Binaryen::detect(line),
				Binaryen::Supported(release),
				"{line} must pass"
			);
		}
	}

	#[test]
	fn a_wasm_opt_version_line_without_a_release_is_unreadable() {
		for line in [
			"wasm-opt, version unknown",
			"wasm-opt version version_132",
			"",
			"wasm-opt",
		] {
			assert_eq!(
				Binaryen::detect(line),
				Binaryen::Unreadable,
				"{line:?} must be warned about, not failed on"
			);
		}
	}

	#[test]
	fn the_installation_guide_names_the_versions_the_gate_uses() {
		let guide = include_str!("../../../docs/src/guide/01-installation.md");

		for release in [BINARYEN_MIN_VERSION, BINARYEN_TESTED_VERSION] {
			assert!(
				guide.contains(&format!("binaryen {release}")),
				"`docs/src/guide/01-installation.md` must name binaryen {release}; the gate's \
				 BINARYEN_MIN_VERSION and BINARYEN_TESTED_VERSION are the source of truth"
			);
		}
	}

	#[test]
	fn mismatch_message_for_names_nested_lockfile_and_manifest_path() {
		let nested =
			mismatch_message_for(Path::new("app/native/Cargo.lock"), &["0.2.130".to_owned()]);
		assert!(nested.contains("app/native/Cargo.lock"), "{nested}");
		// `Path::join` uses the platform's separator: `app/native\Cargo.toml`
		// on Windows.
		let manifest = Path::new("app/native").join("Cargo.toml");
		assert!(
			nested.contains(&format!("--manifest-path {}", manifest.display())),
			"{nested}"
		);
		assert!(nested.contains("[workspace.dependencies]"), "{nested}");

		let root = mismatch_message_for(Path::new("Cargo.lock"), &["0.2.130".to_owned()]);
		assert!(root.contains("Cargo.lock"), "{root}");
		assert!(!root.contains("--manifest-path"), "{root}");

		let dotted =
			mismatch_message_for(&Path::new(".").join("Cargo.lock"), &["0.2.130".to_owned()]);
		assert!(dotted.contains("Cargo.lock"), "{dotted}");
		assert!(!dotted.contains("--manifest-path"), "{dotted}");
	}

	fn command_envs(command: &Command) -> BTreeMap<String, Option<String>> {
		command
			.get_envs()
			.map(|(key, value)| {
				(
					key.to_string_lossy().into_owned(),
					value.map(|val| val.to_string_lossy().into_owned()),
				)
			})
			.collect()
	}

	#[test]
	fn default_release_wasm_builds_apply_abort_and_strip_env_defaults() {
		let options = CargoOptions {
			release: true,
			..CargoOptions::default()
		};
		let command = wasm_build_command_with_env(Path::new("."), "app", &options, |_| false);
		let envs = command_envs(&command);
		assert_eq!(
			envs.get(WASM_RELEASE_PANIC_ENV).and_then(Option::as_deref),
			Some("abort")
		);
		assert_eq!(
			envs.get(WASM_RELEASE_STRIP_ENV).and_then(Option::as_deref),
			Some("symbols")
		);
		assert_eq!(
			envs.get(WASM_RELEASE_BUILD_OVERRIDE_STRIP_ENV)
				.and_then(Option::as_deref),
			Some("none")
		);

		// Host builds share `cargo_build_command` and must not inherit Wasm
		// panic/strip overrides.
		let host = cargo_build_command(Path::new("."), "server", &options);
		let host_envs = command_envs(&host);
		assert!(!host_envs.contains_key(WASM_RELEASE_PANIC_ENV));
		assert!(!host_envs.contains_key(WASM_RELEASE_STRIP_ENV));
		assert!(!host_envs.contains_key(WASM_RELEASE_BUILD_OVERRIDE_STRIP_ENV));
	}

	#[test]
	fn default_release_wasm_env_defaults_respect_user_and_plugin_overrides() {
		let mut options = CargoOptions {
			release: true,
			..CargoOptions::default()
		};
		options
			.env
			.insert(WASM_RELEASE_PANIC_ENV.to_owned(), "unwind".to_owned());
		let command = wasm_build_command_with_env(Path::new("."), "app", &options, |key| {
			key == WASM_RELEASE_STRIP_ENV
		});
		let envs = command_envs(&command);
		assert_eq!(
			envs.get(WASM_RELEASE_PANIC_ENV).and_then(Option::as_deref),
			Some("unwind")
		);
		assert!(!envs.contains_key(WASM_RELEASE_STRIP_ENV));
		assert!(!envs.contains_key(WASM_RELEASE_BUILD_OVERRIDE_STRIP_ENV));

		let ambient_override = wasm_build_command_with_env(
			Path::new("."),
			"app",
			&CargoOptions {
				release: true,
				..CargoOptions::default()
			},
			|key| key == WASM_RELEASE_PANIC_ENV || key == WASM_RELEASE_BUILD_OVERRIDE_STRIP_ENV,
		);
		let ambient_envs = command_envs(&ambient_override);
		assert!(!ambient_envs.contains_key(WASM_RELEASE_PANIC_ENV));
		assert_eq!(
			ambient_envs
				.get(WASM_RELEASE_STRIP_ENV)
				.and_then(Option::as_deref),
			Some("symbols")
		);
		assert!(!ambient_envs.contains_key(WASM_RELEASE_BUILD_OVERRIDE_STRIP_ENV));
	}

	#[test]
	fn dev_and_custom_profile_wasm_builds_do_not_inject_release_env_defaults() {
		for options in [
			CargoOptions::default(),
			CargoOptions::default().with_dev_profile(),
			CargoOptions {
				release: true,
				..CargoOptions::default()
			}
			.with_profile(SMALLEST_PROFILE, smallest_profile_config()),
			CargoOptions {
				release: true,
				..CargoOptions::default()
			}
			.with_profile(GUEST_PROFILE, guest_profile_config()),
			CargoOptions {
				release: true,
				..CargoOptions::default()
			}
			.with_profile("release", Vec::new()),
		] {
			let command = wasm_build_command_with_env(Path::new("."), "app", &options, |_| false);
			let envs = command_envs(&command);
			assert!(
				!envs.contains_key(WASM_RELEASE_PANIC_ENV),
				"unexpected panic override for {options:?}"
			);
			assert!(
				!envs.contains_key(WASM_RELEASE_STRIP_ENV),
				"unexpected strip override for {options:?}"
			);
			assert!(
				!envs.contains_key(WASM_RELEASE_BUILD_OVERRIDE_STRIP_ENV),
				"unexpected build-override strip for {options:?}"
			);
		}
	}
}
