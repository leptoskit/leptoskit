//! `leptoskit build`: one pipeline for every platform.
//!
//! The pipeline mirrors what cargo-leptos does — compile the server, compile
//! the wasm client, run wasm-bindgen, optionally optimize, lay out assets:
//!
//! - `leptoskit build` runs cargo for the server and then the client: they
//!   share a target directory, and cargo's incremental cache makes an unchanged
//!   build a sub-second no-op. `leptoskit dev` uses a line-table profile,
//!   compiles the two sides in parallel in separate target directories, and
//!   skips a side the edit does not affect. An asset edit copies files and does
//!   not run cargo;
//! - wasm-bindgen (and, in release, `wasm-opt`) is content-fingerprinted
//!   through [`crate::cache`] on the compiled wasm, so an unchanged compile
//!   skips it — unless its outputs went missing or the output directory moved;
//! - the `public/` tree is copied file by file, skipping files whose content
//!   already matches the copy in the output;
//! - with `bundle.split`, wasm-split cuts the client into lazily loaded chunks
//!   before wasm-bindgen runs (see [`crate::split`]);
//! - release web builds precompress the output with brotli and gzip, and every
//!   release build reports the client bundle's size against `bundle.budget_kib`
//!   (see [`crate::compress`] and [`crate::report`]).
//!
//! `app.render` decides the features each side compiles with (see
//! [`crate::render`]), and in a server-rendering mode the server binary the
//! build produced is recorded for `leptoskit serve`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::BufReader;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use anyhow::Context;
use anyhow::Result;
use camino::Utf8Path;
use camino::Utf8PathBuf;
use leptoskit_config::BundleConfig;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::Optimize;
use leptoskit_config::Platform;
use leptoskit_plugin::LeptoskitPlugin as _;

use crate::cache::BuildCache;
use crate::cache::hash_bytes;
use crate::compress;
use crate::compress::PrecompressCache;
use crate::function_names;
use crate::render;
use crate::report::BundleReport;
use crate::server;
use crate::server::BuiltServer;
use crate::split;
use crate::ui::BOLD;
use crate::ui::DIM;
use crate::ui::Outcome;
use crate::ui::Summary;
use crate::wasm::CargoOptions;
use crate::wasm::ClientInfo;
use crate::wasm::{self};

static PRINT_TIMINGS: AtomicBool = AtomicBool::new(false);

/// Enables or disables per-phase timing reports on `leptoskit build` and
/// `leptoskit dev`.
pub(crate) fn set_timings(enabled: bool) {
	PRINT_TIMINGS.store(enabled, Ordering::Relaxed);
}

fn timings_enabled() -> bool {
	PRINT_TIMINGS.load(Ordering::Relaxed)
}

/// Per-phase timing breakdown collected during a build when `--timings` is set.
#[derive(Debug, Default)]
pub struct BuildTimings {
	phases: Vec<TimingPhase>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TimingPhase {
	name: String,
	detail: String,
	elapsed: Duration,
	skipped: bool,
}

impl BuildTimings {
	/// Records a completed build phase.
	pub fn record(
		&mut self,
		name: impl Into<String>,
		detail: impl Into<String>,
		elapsed: Duration,
	) {
		self.phases.push(TimingPhase {
			name: name.into(),
			detail: detail.into(),
			elapsed,
			skipped: false,
		});
	}

	/// Records a cached or skipped phase.
	pub fn record_skipped(
		&mut self,
		name: impl Into<String>,
		detail: impl Into<String>,
		elapsed: Duration,
	) {
		self.phases.push(TimingPhase {
			name: name.into(),
			detail: detail.into(),
			elapsed,
			skipped: true,
		});
	}

	/// Formats phases into a CLI summary table including the wall-clock total.
	#[must_use]
	pub fn summary(&self, total: Duration) -> Summary {
		let mut summary = Summary::default();

		for phase in &self.phases {
			let outcome = if phase.skipped {
				Outcome::Skipped
			} else {
				Outcome::Passed
			};

			summary.row(outcome, &phase.name, &phase.detail, Some(phase.elapsed));
		}

		summary.row(Outcome::Passed, "total", "wall clock", Some(total));
		summary
	}

	/// Prints the phase timing table to standard output.
	pub fn print(&self, label: &str, total: Duration) {
		crate::ui::heading("timings", label);
		self.summary(total).print();
	}
}

/// What a build produced, for the commands that run it.
#[derive(Debug, Clone)]
pub struct BuildOutput {
	/// The built site directory.
	pub out_dir: Utf8PathBuf,
	/// The wasm client, when the platform has one.
	pub client: Option<ClientInfo>,
	/// The server executable, when cargo reported exactly one for the server
	/// package (or one named after it).
	pub server_binary: Option<PathBuf>,
	/// The app's services, with their binaries; empty without `[services]`.
	pub services: Vec<crate::services::BuiltService>,
}

/// Runs `leptoskit build`: a native project with generated hosts is built by
/// its platform build tools, and every other project through [`run`].
/// `optimize` overrides `bundle.optimize` for a [`run`] build.
pub(crate) fn command_selected(
	release: bool,
	platform: Option<Platform>,
	optimize: Option<Optimize>,
	out: Option<&str>,
	units: &[String],
	options: crate::native::signing::ReleaseOptions,
) -> Result<()> {
	let (config, root) = LeptoskitConfig::load()?;

	if config
		.infra
		.as_ref()
		.is_some_and(|infra| infra.as_graph().is_some())
	{
		anyhow::ensure!(
			platform.is_none() && optimize.is_none(),
			"graph builds use each unit's declared recipe; platform and optimize apply to single \
			 applications"
		);
		anyhow::ensure!(
			options == crate::native::signing::ReleaseOptions::default(),
			"graph builds use each unit's declared recipe; signing options apply to native app \
			 releases"
		);
		return crate::infra::graph::build::run(
			&root,
			&config,
			units,
			release,
			Path::new(out.unwrap_or(".leptoskit/graph/builds")),
		)
		.map(drop);
	}
	anyhow::ensure!(
		units.is_empty(),
		"--unit requires a deployment graph project"
	);
	command(release, platform, optimize, out.unwrap_or("dist"), options)
}

/// Build one application; the CLI dispatches graph selections separately.
pub fn command(
	release: bool,
	platform: Option<Platform>,
	optimize: Option<Optimize>,
	out: &str,
	options: crate::native::signing::ReleaseOptions,
) -> Result<()> {
	let (config, root) = LeptoskitConfig::load()?;
	config.ensure_application_root()?;
	let platform = platform.unwrap_or(config.app.default_platform);
	config.ensure_platform_enabled(platform)?;

	if platform == Platform::Extension {
		anyhow::ensure!(
			out == "dist",
			"extension packages are written to {}; --out is only supported for web builds",
			crate::extension::OUTPUT
		);

		return crate::extension::command(release);
	}

	if platform.is_native() {
		anyhow::ensure!(
			out == "dist",
			"native app outputs are managed by platform build tools; --out is only supported for \
			 web builds"
		);
		return crate::native::run(crate::native::NativeCommand::Build {
			target: crate::native::Target::from_platform(platform)?,
			release,
			options,
		});
	}

	if platform == Platform::Native
		&& (root.join("hosts/android").is_dir()
			|| config.native.targets == [leptoskit_config::NativeTarget::Harmonyos])
	{
		anyhow::ensure!(
			out == "dist",
			"native app outputs are managed by platform build tools; --out is only supported for \
			 web builds"
		);
		let target = crate::native::legacy_target(&root, &config);

		return crate::native::run(crate::native::NativeCommand::Build {
			target,
			release,
			options,
		});
	}
	run(release, Some(platform), optimize, out).map(drop)
}

/// Builds the project. `optimize` overrides `bundle.optimize` for this
/// build.
pub fn run(
	release: bool,
	platform: Option<Platform>,
	optimize: Option<Optimize>,
	out: &str,
) -> Result<BuildOutput> {
	run_with(
		release,
		platform,
		optimize,
		out,
		false,
		crate::budgets::Rebuild::Full,
	)
}

/// A `leptoskit dev` rebuild. Assets skip cargo. The dev profile and, when
/// both sides are needed, parallel cargo invocations apply to the rest.
pub(crate) fn run_dev(edit: crate::budgets::Rebuild) -> Result<BuildOutput> {
	run_with(false, None, None, "dist", true, edit)
}

fn run_with(
	release: bool,
	platform: Option<Platform>,
	optimize: Option<Optimize>,
	out: &str,
	dev: bool,
	edit: crate::budgets::Rebuild,
) -> Result<BuildOutput> {
	let wall = Instant::now();
	let mut timings = BuildTimings::default();
	let (mut config, root) = LeptoskitConfig::load()?;
	config.ensure_application_root()?;

	if let Some(optimize) = optimize {
		config.bundle.optimize = optimize;
	}

	let platform = platform.unwrap_or(config.app.default_platform);
	adjust_for_platform(&mut config, platform);
	config.ensure_platform_enabled(platform)?;
	anyhow::ensure!(
		!platform.is_native(),
		"use `leptoskit build --platform {platform}` for native platform builds"
	);
	let root = Utf8PathBuf::from_path_buf(root)
		.map_err(|_| anyhow::anyhow!("project path is not UTF-8"))?;
	let out = Utf8PathBuf::from_path_buf(config.output_directory(out))
		.map_err(|_| anyhow::anyhow!("output path is not UTF-8"))?;
	let out_dir = root.join(out);
	std::fs::create_dir_all(&out_dir).with_context(|| format!("could not create {out_dir}"))?;

	if dev && edit == crate::budgets::Rebuild::Assets && platform == Platform::Web {
		let started = Instant::now();
		let output = copy_assets_only(&config, &root, out_dir)?;
		timings.record("assets & fonts", "copied without cargo", started.elapsed());

		if timings_enabled() {
			timings.print("web assets", wall.elapsed());
		}

		return Ok(output);
	}

	if dev && edit == crate::budgets::Rebuild::Theme && platform == Platform::Web {
		let started = Instant::now();
		let output = refresh_theme_only(&config, &root, out_dir)?;
		timings.record(
			"theme & fonts",
			"regenerated without cargo",
			started.elapsed(),
		);

		if timings_enabled() {
			timings.print("web theme", wall.elapsed());
		}

		return Ok(output);
	}

	let (registry, options) =
		prepare_plugins_and_options(&config, root.as_std_path(), platform, release, &mut timings)?;
	let metadata = wasm::cargo_metadata(root.as_std_path())?;
	let server_package = server::backend_package(&config, &metadata, platform)?;
	let client = wasm::target_client(&config, platform, &metadata)?;
	// One crate for the browser and native hosts declares both sides, and
	// each build selects its platform's feature.
	let portable = client_is_portable(client.as_ref(), &metadata);
	let builds_client = matches!(
		platform,
		Platform::Web | Platform::Native | Platform::Extension
	) && client.is_some();
	// The render mode is a web concept: a native client is not hydrating
	// HTML, so only its server takes the mode's features.
	let client_package = client
		.as_ref()
		.filter(|_| builds_client && platform == Platform::Web)
		.and_then(|client| metadata.package(&client.name));

	let mode = match server_package {
		Some(server) => render::mode_features(config.app.render, server, client_package)?,
		None => render::ModeFeatures::default(),
	};

	let mut server_options = options.with_features(&mode.server);
	let fast_linker = server_options.apply_host_linker(&metadata.workspace_root);
	// An extension renders in the browser whatever the website does, so it
	// takes no render mode, only its own platform feature.
	let extension_package = client
		.as_ref()
		.filter(|_| builds_client && platform == Platform::Extension)
		.and_then(|client| metadata.package(&client.name));
	let (mut client_options, static_tailwind) = client_cargo_options(
		&config,
		&root,
		platform,
		portable,
		client_package.or(extension_package),
		options.with_features(&mode.client),
	)?;

	apply_dev_profile(
		dev,
		release,
		&root,
		&mut server_options,
		&mut client_options,
	);

	let compiled = compile_sides(
		&config,
		&root,
		&metadata,
		platform,
		server_package.is_some(),
		&server_options,
		&client_options,
		client.as_ref(),
		release,
		Sides {
			server: edit.compiles_server() && platform != Platform::Extension,
			client: edit.compiles_client() && builds_client,
		},
	)?;
	record_side_timings(&mut timings, compiled.timings, fast_linker);

	let bind_started = Instant::now();
	let (wasm_bound, wasm_bundle) = bind_built_wasm(
		compiled.wasm_path.as_deref(),
		client.as_ref(),
		&out_dir,
		release,
		&config,
		&metadata,
	)?;
	record_bindgen_timing(
		&mut timings,
		compiled.wasm_path.is_some(),
		wasm_bound,
		release && config.bundle.wasm_opt,
		bind_started.elapsed(),
	);

	let sizes = finalize_build_output(
		&config,
		&root,
		&out_dir,
		platform,
		release,
		client.as_ref(),
		&metadata,
		&registry,
		wasm_bundle,
		&static_tailwind,
		&mut timings,
	)?;

	report_build_result(
		&config,
		platform,
		release,
		dev,
		edit,
		builds_client,
		client.is_some(),
		wasm_bound,
		&out_dir,
		&sizes,
		&timings,
		wall.elapsed(),
	)?;

	Ok(BuildOutput {
		out_dir,
		client,
		server_binary: compiled.server_binary,
		services: compiled.services,
	})
}

fn prepare_plugins_and_options(
	config: &LeptoskitConfig,
	root: &Path,
	platform: Platform,
	release: bool,
	timings: &mut BuildTimings,
) -> Result<(leptoskit_plugin::PluginRegistry, CargoOptions)> {
	let phase = Instant::now();
	let registry = resolve_plugins(config)?;
	registry.generate(root, platform, release)?;
	crate::l10n::sync(root, config)?;
	let (registry, context) = plugin_context(config, platform, release)?;
	timings.record("plugins & l10n", "codegen & context", phase.elapsed());

	let mut rustflags = config.build.rustflags.clone();
	rustflags.extend(context.rustflags.iter().cloned());

	if !rustflags.is_empty() && std::env::var_os("RUSTFLAGS").is_some() {
		crate::ui::warning(
			"RUSTFLAGS is set, so cargo ignores build.rustflags and plugin rustflags",
		);
	}

	let options = CargoOptions {
		release,
		no_default_features: false,
		target_directory: None,
		features: context.cargo_features.clone(),
		rustflags,
		env: platform_env(config, platform, context.env.clone()),
		profile: None,
		config: Vec::new(),
	};
	Ok((registry, options))
}

fn record_bindgen_timing(
	timings: &mut BuildTimings,
	ran: bool,
	bound: bool,
	optimized: bool,
	elapsed: Duration,
) {
	if !ran {
		return;
	}

	if bound {
		let detail = if optimized {
			"split, bindgen, wasm-opt & minify"
		} else {
			"split & bindgen"
		};

		timings.record("wasm bindgen", detail, elapsed);
	} else {
		timings.record_skipped("wasm bindgen", "cached", elapsed);
	}
}

#[allow(clippy::too_many_arguments)]
fn finalize_build_output(
	config: &LeptoskitConfig,
	root: &Utf8PathBuf,
	out_dir: &Utf8PathBuf,
	platform: Platform,
	release: bool,
	client: Option<&ClientInfo>,
	metadata: &wasm::CargoMetadata,
	registry: &leptoskit_plugin::PluginRegistry,
	wasm_bundle: Option<PathBuf>,
	static_tailwind: &crate::tailwind::StaticTailwindPlan,
	timings: &mut BuildTimings,
) -> Result<BTreeMap<PathBuf, compress::Sizes>> {
	if platform == Platform::Web {
		let assets_started = Instant::now();
		collect_assets(config, root, out_dir)?;
		write_web_branding(root, config, out_dir.as_std_path())?;
		crate::web_head::write(root.as_std_path(), config, out_dir.as_std_path())?;
		crate::tailwind::write_web(static_tailwind, out_dir.as_std_path())?;
		timings.record(
			"assets & fonts",
			"web/, theme, fonts",
			assets_started.elapsed(),
		);
	} else if platform == Platform::Extension {
		crate::tailwind::write_web(static_tailwind, out_dir.as_std_path())?;
	}

	let post_started = Instant::now();
	let mut post = leptoskit_plugin::PluginPostBuildContext {
		config: config.clone(),
		platform,
		release,
		output_dir: out_dir.as_std_path().to_path_buf(),
		wasm_bundle,
	};
	registry.after_build(&mut post)?;

	if !config.plugins.is_empty() {
		timings.record("plugin hooks", "after_build", post_started.elapsed());
	}

	let mut sizes = BTreeMap::new();

	if platform == Platform::Web {
		inject_web_preloads(
			out_dir.as_std_path(),
			client.map(|client| client.lib_name.as_str()),
		)?;

		if release && config.bundle.precompress {
			let compress_started = Instant::now();
			let mut cache =
				PrecompressCache::load(&metadata.target_directory, out_dir.as_std_path());
			sizes = compress::precompress(out_dir.as_std_path(), &mut cache)?;
			cache.save()?;
			timings.record("precompress", "brotli & gzip", compress_started.elapsed());
		} else {
			compress::remove_precompressed(out_dir.as_std_path())?;
		}
	}

	Ok(sizes)
}

#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
fn report_build_result(
	config: &LeptoskitConfig,
	platform: Platform,
	release: bool,
	dev: bool,
	edit: crate::budgets::Rebuild,
	builds_client: bool,
	has_client: bool,
	wasm_bound: bool,
	out_dir: &Utf8Path,
	sizes: &BTreeMap<PathBuf, compress::Sizes>,
	timings: &BuildTimings,
	elapsed: Duration,
) -> Result<()> {
	if platform != Platform::Server && !has_client {
		crate::ui::warning("no cdylib client crate found; built the server only");
	} else if wasm_bound {
		crate::ui::success(format_args!("wasm client bound into {out_dir}/pkg"));
	} else if platform != Platform::Server && edit.compiles_client() {
		crate::ui::skipped("wasm client unchanged; skipped wasm-bindgen");
	}

	crate::ui::success(format_args!(
		"built {platform} ({} render) into {out_dir}",
		config.app.render
	));

	if timings_enabled() {
		let mode_label = if release {
			"release"
		} else if dev {
			"dev"
		} else {
			"debug"
		};

		timings.print(&format!("{platform} ({mode_label})"), elapsed);
	}

	if release && builds_client {
		report_client_bundle(&config.bundle, out_dir, sizes)?;
	}

	Ok(())
}

fn client_is_portable(client: Option<&ClientInfo>, metadata: &wasm::CargoMetadata) -> bool {
	client
		.and_then(|client| metadata.package(&client.name))
		.is_some_and(|package| {
			package.declares_feature("web") && package.declares_feature("native")
		})
}

/// `leptoskit dev`'s `DevTools` hub, compiled into the clients it builds.
///
/// Only `leptoskit dev` sets the hub, so `leptoskit build` never compiles
/// the agents in (plan D4).
pub(crate) mod devtools {
	use std::sync::OnceLock;

	use super::CargoOptions;
	use crate::wasm;

	static HUB: OnceLock<String> = OnceLock::new();

	/// Compile the hub at `url` into this process's development builds.
	pub(crate) fn set_hub(url: &str) {
		let _ = HUB.set(url.to_owned());
	}

	/// The hub development builds report to, when `leptoskit dev` runs one.
	pub(crate) fn hub() -> Option<&'static str> {
		HUB.get().map(String::as_str)
	}

	/// A development client's options with the app's `devtools` feature and
	/// the hub's URL, which the agent reads at compile time. Apps without a
	/// `devtools` feature, and release builds, are left alone.
	pub(crate) fn client_options(
		options: CargoOptions,
		package: Option<&wasm::MetadataPackage>,
		release: bool,
	) -> CargoOptions {
		with_hub(options, package, release, hub())
	}

	pub(super) fn with_hub(
		options: CargoOptions,
		package: Option<&wasm::MetadataPackage>,
		release: bool,
		hub: Option<&str>,
	) -> CargoOptions {
		let Some(hub) = hub.filter(|_| !release) else {
			return options;
		};

		if !package.is_some_and(|package| package.declares_feature("devtools")) {
			return options;
		}

		let mut options = options.with_features(&["devtools".to_owned()]);
		options
			.env
			.insert("LEPTOSKIT_DEVTOOLS_HUB".to_owned(), hub.to_owned());
		options
	}

	/// A development native guest's options with the app's `devtools`
	/// feature, so it tells its host where each element was created. The
	/// host reports to the hub, so the guest needs no address.
	pub(crate) fn guest_options(
		options: CargoOptions,
		package: Option<&wasm::MetadataPackage>,
		release: bool,
	) -> CargoOptions {
		guest_with_hub(options, package, release, hub())
	}

	pub(super) fn guest_with_hub(
		options: CargoOptions,
		package: Option<&wasm::MetadataPackage>,
		release: bool,
		hub: Option<&str>,
	) -> CargoOptions {
		if release
			|| hub.is_none()
			|| !package.is_some_and(|package| package.declares_feature("devtools"))
		{
			return options;
		}
		options.with_features(&["devtools".to_owned()])
	}
}

/// Copies `web/`, `public/`, and `assets/` and refreshes the launch screen
/// and the font stylesheet.
fn copy_assets_only(
	config: &LeptoskitConfig,
	root: &Utf8PathBuf,
	out_dir: Utf8PathBuf,
) -> Result<BuildOutput> {
	collect_assets(config, root, &out_dir)?;
	write_web_branding(root, config, out_dir.as_std_path())?;
	crate::web_head::write(root.as_std_path(), config, out_dir.as_std_path())?;
	crate::ui::success(format_args!("copied assets into {out_dir}"));
	Ok(BuildOutput {
		out_dir,
		client: None,
		server_binary: None,
		services: Vec::new(),
	})
}

/// Regenerates web theme/font stylesheets and branding for a `[theme]`-only
/// `leptoskit.toml` change without running Cargo.
fn refresh_theme_only(
	config: &LeptoskitConfig,
	root: &Utf8PathBuf,
	out_dir: Utf8PathBuf,
) -> Result<BuildOutput> {
	write_web_branding(root, config, out_dir.as_std_path())?;
	crate::web_head::write(root.as_std_path(), config, out_dir.as_std_path())?;
	crate::ui::success(format_args!("updated theme and fonts in {out_dir}"));
	Ok(BuildOutput {
		out_dir,
		client: None,
		server_binary: None,
		services: Vec::new(),
	})
}

/// Selects the line-table dev profile and a wasm target directory that does
/// not share the server's cargo lock.
fn apply_dev_profile(
	dev: bool,
	release: bool,
	root: &Utf8Path,
	server_options: &mut CargoOptions,
	client_options: &mut CargoOptions,
) {
	if !dev || release {
		return;
	}

	*server_options = std::mem::take(server_options).with_dev_profile();
	*client_options = std::mem::take(client_options).with_dev_profile();

	if client_options.target_directory.is_none() {
		client_options.target_directory = Some(dev_client_target_dir(root.as_std_path()));
	}
}

/// Where the dev build compiles the wasm client: a target directory of the
/// project's own, under its root, because the client and the server build in
/// parallel and must not share a cargo lock. A workspace member has no
/// target directory of its own, so this is the only mark the build leaves
/// under the project — and the dev watcher has to know it is output.
pub(crate) fn dev_client_target_dir(root: &Path) -> PathBuf {
	root.join("target/leptoskit-dev-wasm")
}

/// Binds a wasm artifact when this edit compiled one.
fn bind_built_wasm(
	wasm_path: Option<&Path>,
	client: Option<&ClientInfo>,
	out_dir: &Utf8Path,
	release: bool,
	config: &LeptoskitConfig,
	metadata: &wasm::CargoMetadata,
) -> Result<(bool, Option<PathBuf>)> {
	let Some(wasm_path) = wasm_path else {
		return Ok((false, None));
	};
	anyhow::ensure!(
		!(release && config.bundle.function_names && config.build.backend == Some(false)),
		"`function_names` under [bundle] in leptoskit.toml needs a server, which sends the names to \
		 the analytics service. This app has `backend = false`, and whoever hosts its files would \
		 show the names to everyone"
	);
	let client = client.context("the wasm build finished without a client crate")?;
	wasm::ensure_wasm_bindgen_compatible(&metadata.workspace_root.join("Cargo.lock"))?;
	let pkg_dir = out_dir.join("pkg").into_std_path_buf();
	let (bound, module) = bind_client(
		wasm_path,
		&pkg_dir,
		client,
		release,
		&config.bundle,
		&metadata.target_directory,
	)?;
	Ok((bound, Some(module)))
}

/// Which sides of an edit to compile.
#[derive(Clone, Copy)]
struct Sides {
	server: bool,
	client: bool,
}

/// Elapsed durations from [`compile_sides`].
#[derive(Debug, Default, Clone, Copy)]
struct SideTimings {
	server: Option<Duration>,
	client: Option<Duration>,
	parallel: bool,
}

fn record_side_timings(
	timings: &mut BuildTimings,
	sides: SideTimings,
	fast_linker: Option<wasm::HostLinker>,
) {
	if let Some(elapsed) = sides.server {
		let mut detail = match fast_linker {
			Some(linker) => format!("compiled (linker: {})", linker.as_str()),
			None => "compiled".to_owned(),
		};

		if sides.parallel {
			detail.push_str(", parallel");
		}

		timings.record("cargo server", detail, elapsed);
	}

	if let Some(elapsed) = sides.client {
		let detail = if sides.parallel {
			"wasm32-unknown-unknown, parallel"
		} else {
			"wasm32-unknown-unknown"
		};

		timings.record("cargo client", detail, elapsed);
	}
}

/// Artifacts and elapsed durations from [`compile_sides`].
#[derive(Debug, Default)]
struct CompiledSides {
	server_binary: Option<PathBuf>,
	services: Vec<crate::services::BuiltService>,
	wasm_path: Option<PathBuf>,
	timings: SideTimings,
}

/// Compiles the sides `server_job` and `client_job` name. Both at once run
/// in parallel: the client's target directory is not the server's, so the
/// two cargo processes do not share a lock.
#[allow(clippy::too_many_arguments)]
fn compile_sides(
	config: &LeptoskitConfig,
	root: &Utf8PathBuf,
	metadata: &wasm::CargoMetadata,
	platform: Platform,
	has_server: bool,
	server_options: &CargoOptions,
	client_options: &CargoOptions,
	client: Option<&ClientInfo>,
	release: bool,
	sides: Sides,
) -> Result<CompiledSides> {
	let Sides {
		server: server_job,
		client: client_job,
	} = sides;

	// Before cargo spends minutes compiling: a release client optimized by a
	// `wasm-opt` that writes table exports with the wrong index serves pages
	// that never hydrate.
	if client_job && release && config.bundle.wasm_opt {
		wasm::ensure_supported_binaryen()?;
	}

	if server_job && client_job {
		let client = client.context("this build has a wasm client but no client crate")?;

		return std::thread::scope(|scope| {
			let server = scope.spawn(|| {
				let started = Instant::now();
				compile_server_and_services(
					config,
					root,
					metadata,
					platform,
					has_server,
					server_options,
					release,
				)
				.map(|result| (result, started.elapsed()))
			});
			let wasm = scope.spawn(|| {
				let started = Instant::now();
				wasm::compile_wasm(root.as_std_path(), client, client_options)
					.map(|result| (result, started.elapsed()))
			});
			let server = joined(server.join());
			let wasm = joined(wasm.join());

			match (server, wasm) {
				(Ok(((server_binary, services), server_dur)), Ok((wasm, client_dur))) => {
					Ok(CompiledSides {
						server_binary,
						services,
						wasm_path: Some(wasm),
						timings: SideTimings {
							server: Some(server_dur),
							client: Some(client_dur),
							parallel: true,
						},
					})
				}
				(Err(server), Err(client)) => {
					anyhow::bail!("{server:#}\n{client:#}")
				}
				(Err(error), _) | (_, Err(error)) => Err(error),
			}
		});
	}

	if server_job {
		let started = Instant::now();
		let (server_binary, services) = compile_server_and_services(
			config,
			root,
			metadata,
			platform,
			has_server,
			server_options,
			release,
		)?;
		return Ok(CompiledSides {
			server_binary,
			services,
			wasm_path: None,
			timings: SideTimings {
				server: Some(started.elapsed()),
				client: None,
				parallel: false,
			},
		});
	}

	if client_job {
		let client = client.context("this build has a wasm client but no client crate")?;
		let started = Instant::now();
		let wasm = wasm::compile_wasm(root.as_std_path(), client, client_options)?;
		return Ok(CompiledSides {
			server_binary: None,
			services: Vec::new(),
			wasm_path: Some(wasm),
			timings: SideTimings {
				server: None,
				client: Some(started.elapsed()),
				parallel: false,
			},
		});
	}

	Ok(CompiledSides::default())
}

fn joined<T>(result: std::thread::Result<Result<T>>) -> Result<T> {
	match result {
		Ok(result) => result,
		Err(_) => anyhow::bail!("a dev build thread panicked"),
	}
}

/// Settings a platform overrides: an extension never splits its client,
/// because split chunks load with dynamic `import()`, which extension service
/// workers forbid, and stores review one package anyway. It has no server to
/// send its functions' names either, and would publish them.
fn adjust_for_platform(config: &mut LeptoskitConfig, platform: Platform) {
	if platform == Platform::Extension {
		config.bundle.split = false;
		config.bundle.function_names = false;
	}
}

/// The plugins' environment, plus what this platform's build needs: an
/// extension compiles in the server `[extension].server` names, which
/// `leptoskit::extension::runtime::server()` reads, and the client reads
/// the `[rpc]` mounts from `LEPTOSKIT_RPC_PATH` and
/// `LEPTOSKIT_RPC_LIVE_PATH`, so the browser and a native app send their
/// calls where the server really serves them.
fn platform_env(
	config: &LeptoskitConfig,
	platform: Platform,
	mut env: BTreeMap<String, String>,
) -> BTreeMap<String, String> {
	if let Some(level) = config.native.log_level {
		env.insert(
			leptoskit_config::LogLevel::VARIABLE.to_owned(),
			level.as_str().to_owned(),
		);
	}

	if platform == Platform::Extension
		&& let Some(server) = config
			.extension
			.as_ref()
			.and_then(|extension| extension.server.clone())
	{
		env.insert("LEPTOSKIT_EXTENSION_SERVER".to_owned(), server);
	}

	env.insert(
		"LEPTOSKIT_RPC_PATH".to_owned(),
		config.rpc.path.trim_end_matches('/').to_owned(),
	);
	env.insert(
		"LEPTOSKIT_RPC_LIVE_PATH".to_owned(),
		config
			.rpc
			.resolved_live_path()
			.trim_end_matches('/')
			.to_owned(),
	);
	env.insert(
		"LEPTOSKIT_RPC_DEFAULT_TRANSPORT".to_owned(),
		config.rpc.default_transport.clone(),
	);

	env
}

/// The cargo options the wasm client compiles with: the render mode's
/// `client_features`, the web platform feature of a portable app, and the
/// size profile `bundle.optimize` (or `bundle.cargo_profile`) picks.
/// That profile only shapes the release client; the server always keeps the
/// project's `release` profile.
fn client_cargo_options(
	config: &LeptoskitConfig,
	root: &Utf8Path,
	platform: Platform,
	portable: bool,
	client_package: Option<&wasm::MetadataPackage>,
	client_features: CargoOptions,
) -> Result<(CargoOptions, crate::tailwind::StaticTailwindPlan)> {
	let mut client_options = client_features;

	if platform == Platform::Extension {
		let package = client_package.context(
			"an extension build needs the client package that `build.client_package` names",
		)?;
		anyhow::ensure!(
			package.declares_feature("extension"),
			"the client package `{}` has no `extension` feature; add `extension = [\"web\", \
			 \"leptoskit/extension\"]` to its [features]",
			package.name
		);
		client_options = client_options.with_platform(platform)?;

		if package.declares_feature("csr") {
			client_options = client_options.with_features(&["csr".to_owned()]);
		}

		// The extension's client shares the website's build directory: they
		// differ only in features.
		client_options.target_directory =
			Some(root.join(".leptoskit/web/target").into_std_path_buf());
	} else if portable && platform == Platform::Web {
		client_options = client_options.with_platform(platform)?;

		if config.app.render == leptoskit_config::RenderMode::Csr
			&& client_package.is_some_and(|package| package.declares_feature("csr"))
		{
			client_options = client_options.with_features(&["csr".to_owned()]);
		}

		client_options.target_directory =
			Some(root.join(".leptoskit/web/target").into_std_path_buf());
	}

	let mut client_options = match (&config.bundle.cargo_profile, config.bundle.optimize) {
		(Some(profile), _) => client_options.with_profile(profile, Vec::new()),
		(None, Optimize::Smallest) => {
			client_options.with_profile(wasm::SMALLEST_PROFILE, wasm::smallest_profile_config())
		}
		(None, Optimize::Fast) => client_options,
	};

	if config.bundle.function_names {
		client_options = client_options.with_function_names();
	}

	if config.bundle.split && split::workspace_uses_lazy(root.as_std_path()) {
		client_options.rustflags.push(split::EMIT_RELOCS.to_owned());
	}

	let release = client_options.release;
	let static_tailwind = crate::tailwind::plan(
		config,
		client_package.map(|package| package.manifest_path.as_path()),
		client_package.map(|package| package.name.as_str()),
		client_options.no_default_features,
		&client_options.features,
		platform,
		release,
	)?;

	if static_tailwind.enabled {
		client_options
			.rustflags
			.extend(crate::tailwind::RUSTFLAGS.into_iter().map(str::to_owned));
	}

	Ok((
		devtools::client_options(client_options, client_package, release),
		static_tailwind,
	))
}

/// Prints a release client bundle's size per file, with the profile that
/// built it, and fails the build when it exceeds `bundle.budget_kib`.
fn report_client_bundle(
	bundle: &BundleConfig,
	out_dir: &Utf8Path,
	sizes: &BTreeMap<PathBuf, compress::Sizes>,
) -> Result<()> {
	let pkg_dir = out_dir.join("pkg").into_std_path_buf();
	let lazy = split::lazy_files(&pkg_dir)?;
	let report = BundleReport::measure(
		out_dir.as_std_path(),
		&pkg_dir,
		|path| lazy.contains(path),
		sizes,
	)?;
	let budget = bundle.budget_kib;

	let profile = match &bundle.cargo_profile {
		Some(profile) => format!("cargo_profile = \"{profile}\""),
		None => format!("optimize = \"{}\"", bundle.optimize),
	};

	anstream::println!(
		"\n{BOLD}client bundle{BOLD:#} {DIM}({profile}){DIM:#}\n{}",
		report.render(budget)
	);
	report.check_budget(budget)
}

/// The phases after cargo: split (with `bundle.split`), bind, and, in
/// release, optimize. They are skipped together when their fingerprint is
/// current and their outputs are on disk. Returns whether they ran, and the
/// bound main module.
///
/// # Errors
///
/// Fails before binding when the client has `#[lazy]` code but
/// `bundle.split` is off: the page would import a chunk loader that does not
/// exist.
pub fn bind_client(
	wasm_path: &Path,
	pkg_dir: &Path,
	client: &ClientInfo,
	release: bool,
	bundle: &BundleConfig,
	target_dir: &Path,
) -> Result<(bool, PathBuf)> {
	let wasm = std::fs::read(wasm_path)
		.with_context(|| format!("could not read {}", wasm_path.display()))?;
	let has_lazy_code = split::uses_lazy_loading(&wasm)?;
	anyhow::ensure!(
		bundle.split || !has_lazy_code,
		"`{}` has #[lazy] code (a lazy function, lazy route, or #[island(lazy)]), which loads \
		 from chunks only code splitting produces; set `split = true` under [bundle] in \
		 leptoskit.toml",
		client.name
	);
	let splits = bundle.split && has_lazy_code;

	if splits {
		split::ensure_relocs_reach_cargo(&|variable| std::env::var_os(variable))?;
	}

	// wasm-opt never runs in dev: it is the slowest phase and the size win
	// is irrelevant while iterating.
	let optimizes = release && bundle.wasm_opt;
	let converge = optimizes && bundle.optimize == Optimize::Smallest;
	let keeps_names = release && bundle.function_names;
	anyhow::ensure!(
		optimizes || !keeps_names,
		"`function_names` under [bundle] in leptoskit.toml needs `wasm_opt = true`, which lists the \
		 names"
	);
	let names = pkg_dir.with_file_name(function_names::FILE);
	let wasm_opt_version = optimizes.then(wasm::wasm_opt_version).transpose()?;
	let esbuild_version = optimizes.then(wasm::esbuild_version).transpose()?;
	let fingerprint = wasm::bindgen_fingerprint(
		&hash_bytes(&wasm),
		release,
		pkg_dir,
		wasm_opt_version.as_deref(),
		splits,
		esbuild_version.as_deref(),
	);
	let fingerprint = if converge {
		fingerprint.with_input("wasm_opt_converge", "1".to_owned())
	} else {
		fingerprint
	};
	let fingerprint = if keeps_names {
		fingerprint.with_input("function_names", "1".to_owned())
	} else {
		fingerprint
	};

	let [glue, module] = wasm::bindgen_outputs(pkg_dir, &client.lib_name);
	let chunks_present = || {
		pkg_dir.join(split::MANIFEST).is_file()
			&& split::lazy_files(pkg_dir)
				.is_ok_and(|chunks| chunks.iter().all(|chunk| chunk.is_file()))
	};
	let names_present = names.is_file() == keeps_names;
	let outputs_present =
		glue.is_file() && module.is_file() && names_present && (!splits || chunks_present());
	let mut cache = BuildCache::load(target_dir);

	if outputs_present && cache.is_current(&fingerprint) {
		return Ok((false, module));
	}

	// A fresh pkg/, so the chunks and snippets of an earlier build never
	// linger next to this one's.
	if pkg_dir.exists() {
		std::fs::remove_dir_all(pkg_dir)
			.with_context(|| format!("could not clear {}", pkg_dir.display()))?;
	}

	if names.exists() {
		std::fs::remove_file(&names)
			.with_context(|| format!("could not remove {}", names.display()))?;
	}

	std::fs::create_dir_all(pkg_dir)
		.with_context(|| format!("could not create {}", pkg_dir.display()))?;
	let (bindgen_input, chunks) = if splits {
		let split = split::split(&wasm, wasm_path, pkg_dir, &client.lib_name)?;
		(split.main, split.chunks)
	} else {
		(wasm_path.to_path_buf(), Vec::new())
	};

	drop(wasm);
	let options = wasm::BindOptions {
		release,
		split: splits,
		keep_names: keeps_names,
	};
	wasm::bindgen(&bindgen_input, pkg_dir, &client.lib_name, options)?;

	if optimizes {
		let modules: Vec<PathBuf> = std::iter::once(module.clone()).chain(chunks).collect();
		optimize_modules(&modules, converge, keeps_names.then_some(names.as_path()))?;
		wasm::minify_javascript(pkg_dir)?;
	}

	cache.record(&fingerprint);
	cache.save().context("could not save the build cache")?;
	Ok((true, module))
}

/// Optimizes the client's modules, the page's own first. With `names`, takes
/// their functions' names out of them first and writes them to that file.
fn optimize_modules(modules: &[PathBuf], converge: bool, names: Option<&Path>) -> Result<()> {
	use rayon::prelude::*;

	let taken = modules
		.par_iter()
		.map(|module| -> Result<_> {
			if names.is_none() {
				wasm::optimize_with(module, converge, None)?;
				return Ok(Vec::new());
			}

			let taken = function_names::number(module)?;
			let map = function_names::map_of(module);
			wasm::optimize_with(module, converge, Some(&map))?;
			Ok(taken)
		})
		.collect::<Result<Vec<_>>>()?;

	names.map_or(Ok(()), |file| {
		function_names::collect(modules, &taken, file)
	})
}

/// The cargo options a server-only build uses: `build.features`, the leptos
/// plugin features, and plugin rustflags and environment.
pub(crate) fn server_options(config: &LeptoskitConfig, release: bool) -> Result<CargoOptions> {
	let (_registry, context) = plugin_context(config, Platform::Server, release)?;
	let mut rustflags = config.build.rustflags.clone();
	rustflags.extend(context.rustflags.iter().cloned());
	Ok(CargoOptions {
		release,
		no_default_features: false,
		target_directory: None,
		features: context.cargo_features.clone(),
		rustflags,
		env: context.env.clone(),
		profile: None,
		config: Vec::new(),
	})
}

/// The router declaration a configuration activates: the explicit
/// `[[plugins]]` entry naming `router` when present, otherwise the legacy
/// `[router]` table expressed as one.
pub(crate) fn router_spec(config: &LeptoskitConfig) -> Option<leptoskit_config::PluginSpec> {
	if let Some(spec) = config
		.plugins
		.iter()
		.find(|spec| !spec.leptos && spec.name == "router")
	{
		return Some(spec.clone());
	}
	let router = config.router.as_ref()?;
	let mut spec = leptoskit_config::PluginSpec {
		name: "router".to_owned(),
		..Default::default()
	};

	if router.dir != leptoskit_config::RouterConfig::default().dir {
		spec.options.insert(
			"dir".to_owned(),
			toml::Value::String(router.dir.display().to_string()),
		);
	}

	Some(spec)
}

/// Runs plugin generation and returns every file the plugins wrote, for the
/// dev watcher to exclude from re-triggering builds.
pub(crate) fn generate_outputs(root: &Path, config: &LeptoskitConfig) -> Result<Vec<PathBuf>> {
	let registry = resolve_plugins(config)?;
	registry
		.generate(root, Platform::Web, false)
		.map_err(|error| anyhow::anyhow!(error))
}

/// Resolves the plugin registry, refusing declarations the tooling cannot
/// load: silently dropping one would build something other than what the
/// configuration asks for. The router plugin joins from its declaration or
/// the legacy `[router]` table.
pub(crate) fn resolve_plugins(
	config: &LeptoskitConfig,
) -> Result<leptoskit_plugin::PluginRegistry> {
	let (mut registry, unresolved) = leptoskit_plugin::PluginRegistry::resolve(config)?;
	let mut unknown = Vec::new();

	for plugin in &unresolved {
		if plugin.spec.name == "router" {
			continue;
		}

		// A `command` (or a `leptoskit-plugin-<name>` on PATH) makes the
		// plugin a separate program speaking the process protocol.
		let command = plugin
			.spec
			.command
			.clone()
			.unwrap_or_else(|| leptoskit_plugin::default_command(&plugin.spec.name));

		if leptoskit_plugin::command_exists(&command) {
			let process = leptoskit_plugin::ProcessPlugin::probe(
				&plugin.spec.name,
				&command,
				leptoskit_plugin::toml_options(&plugin.spec.options),
			)
			.map_err(|error| anyhow::anyhow!(error))?;
			registry.register(process);
		} else {
			unknown.push(plugin);
		}
	}

	let unknown = unknown;

	if !unknown.is_empty() {
		let names: Vec<&str> = unknown
			.iter()
			.map(|plugin| plugin.spec.name.as_str())
			.collect();
		anyhow::bail!(
			"unknown plugin(s) in leptoskit.toml: {}; the built-ins are {}, and `router`; leptos \
			 plugins (cargo features of the app) need `leptos = true`",
			names.join(", "),
			leptoskit_plugin::Builtins::NAMES.join(", ")
		);
	}

	if let Some(spec) = router_spec(config) {
		let plugin = leptoskit_plugin_router::RouterPlugin::default();
		plugin
			.configure(leptoskit_plugin::toml_options(&spec.options))
			.map_err(|error| anyhow::anyhow!(error))?;
		registry.register(plugin);
	}

	Ok(registry)
}

/// Resolves the plugins and runs their `before_serve` hooks over the server
/// about to start.
///
/// # Errors
///
/// Returns an error for an undeclarable plugin or a hook that fails.
pub(crate) fn serve_plugins(config: &LeptoskitConfig) -> Result<()> {
	let registry = resolve_plugins(config)?;
	let context = leptoskit_plugin::PluginBuildContext::new(config.clone(), Platform::Web, false);
	registry.before_serve(&context)?;
	Ok(())
}

/// Resolves the plugins and runs their `before_build` hooks over a context
/// seeded with `build.features` and the leptos plugin features.
///
/// # Errors
///
/// Returns an error when a declared plugin is neither a built-in nor a leptos
/// plugin: silently dropping it would build something other than what the
/// configuration asks for.
pub(crate) fn plugin_context(
	config: &LeptoskitConfig,
	platform: Platform,
	release: bool,
) -> Result<(
	leptoskit_plugin::PluginRegistry,
	leptoskit_plugin::PluginBuildContext,
)> {
	let registry = resolve_plugins(config)?;
	registry.ensure_supported(platform)?;
	let mut context = leptoskit_plugin::PluginBuildContext::new(config.clone(), platform, release);

	for feature in &config.build.features {
		context.add_feature(feature.clone());
	}

	// Leptos plugins are forwarded as cargo features.
	for spec in &config.plugins {
		if spec.leptos {
			context.add_feature(spec.name.clone());
		}
	}

	registry.before_build(&mut context)?;
	anyhow::ensure!(
		!(release
			&& context
				.cargo_features
				.iter()
				.any(|feature| feature == "devtools")),
		"build.features turns on `devtools`, which only `leptoskit dev` uses; remove it for a \
		 release build"
	);
	Ok((registry, context))
}

/// Builds the app's server and its services: with `[services]`, in one
/// cargo invocation (see [`crate::services::build`]), and records both for
/// `leptoskit serve`. An extension build makes neither.
fn compile_server_and_services(
	config: &LeptoskitConfig,
	root: &Utf8PathBuf,
	metadata: &wasm::CargoMetadata,
	platform: Platform,
	has_server: bool,
	server_options: &CargoOptions,
	release: bool,
) -> Result<(Option<PathBuf>, Vec<crate::services::BuiltService>)> {
	if platform == Platform::Extension {
		return Ok((None, Vec::new()));
	}

	let services = crate::services::resolve(config, root.as_std_path(), metadata, release)?;
	let save = |binary: &Option<PathBuf>| -> Result<()> {
		if let Some(binary) = binary {
			BuiltServer {
				binary: binary.clone(),
			}
			.save(
				&metadata.target_directory,
				&config.artifact_root(root.as_std_path()),
			)?;
		}

		Ok(())
	};

	let required = |binary: Option<PathBuf>| -> Result<Option<PathBuf>> {
		if has_server {
			binary
				.context(
					"backend build produced no unambiguous executable; name its binary after \
					 app.name",
				)
				.map(Some)
		} else {
			Ok(None)
		}
	};

	if services.is_empty() {
		let binary = if has_server {
			required(compile_server(
				root,
				config.server_package(),
				server_options,
			)?)?
		} else {
			None
		};

		save(&binary)?;

		return Ok((binary, Vec::new()));
	}

	let built = crate::services::build(
		root.as_std_path(),
		metadata,
		has_server
			.then_some(crate::services::AppBuild {
				package: config.server_package(),
				options: server_options,
			})
			.as_ref(),
		&services,
		release,
	)?;
	crate::services::BuiltServices {
		services: built.services.clone(),
	}
	.save(
		&metadata.target_directory,
		&config.artifact_root(root.as_std_path()),
	)?;
	let app = required(built.app)?;
	save(&app)?;
	Ok((app, built.services))
}

/// Runs cargo build for the server package and returns its server
/// executable, read from cargo's JSON artifact messages so renamed binaries
/// and custom target directories resolve exactly. Diagnostics still render
/// to the terminal as usual.
pub(crate) fn compile_server(
	root: &Utf8PathBuf,
	package: &str,
	options: &CargoOptions,
) -> Result<Option<PathBuf>> {
	let mut child = wasm::cargo_build_command(root.as_std_path(), package, options)
		.env_remove(leptoskit_config::cli::SIGNING_KEY_ENV)
		.arg("--message-format=json-render-diagnostics")
		.stdout(Stdio::piped())
		.spawn()
		.context("could not run cargo")?;
	let messages = child
		.stdout
		.take()
		.context("cargo's output was not captured")?;
	let binaries = server::binaries_in_messages(BufReader::new(messages))?;
	let status = child.wait().context("could not wait for cargo")?;
	anyhow::ensure!(status.success(), "cargo build failed");
	Ok(server::pick_server(package, binaries))
}

/// Copies the public asset tree into the output, hashing in parallel and
/// copying only files whose content differs from the existing copy.
fn collect_assets(
	config: &LeptoskitConfig,
	root: &Utf8PathBuf,
	out_dir: &Utf8PathBuf,
) -> Result<()> {
	let inputs = &config.build.inputs;
	for (source, destination) in [
		(&inputs.web, out_dir.clone()),
		(&inputs.public, out_dir.clone()),
		(&inputs.assets, out_dir.join("assets")),
	] {
		let source = source.to_str().context("frontend input is not UTF-8")?;
		copy_assets(&root.join(source), &destination)?;
	}
	Ok(())
}

/// Writes web favicons from `[app.icons]` / `app.icon`, and injects the HTML
/// splash from `[app.launch_screen]` when enabled for the web.
fn write_web_branding(root: &Utf8PathBuf, config: &LeptoskitConfig, out_dir: &Path) -> Result<()> {
	crate::icons::write(
		root.as_std_path(),
		config,
		crate::icons::Platform::Web,
		out_dir,
	)?;

	if let Some(launch) = crate::launch::Launch::load(root.as_std_path(), config)?
		&& launch.for_web()
	{
		let files = launch.web_files()?;
		let snippet = files
			.iter()
			.find(|(name, _)| name == "splash/splash.html")
			.map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
			.unwrap_or_default();
		crate::launch::write_files(out_dir, files)?;
		let index = out_dir.join("index.html");

		if index.is_file() && !snippet.is_empty() {
			let html = std::fs::read_to_string(&index)
				.with_context(|| format!("read {}", index.display()))?;

			std::fs::write(&index, crate::launch::inject_web_splash(&html, &snippet))
				.with_context(|| format!("write {}", index.display()))?;
		}
	}

	Ok(())
}

fn copy_assets(public: &Utf8PathBuf, out_dir: &Utf8PathBuf) -> Result<()> {
	use rayon::prelude::*;

	if !public.is_dir() {
		return Ok(());
	}

	let files: Vec<PathBuf> = walkdir::WalkDir::new(public.as_std_path())
		.into_iter()
		.filter_map(Result::ok)
		.filter(|entry| entry.file_type().is_file())
		.map(walkdir::DirEntry::into_path)
		.collect();
	let fingerprints: Vec<(PathBuf, String)> = files
		.into_par_iter()
		.map(|path| {
			let content = std::fs::read(&path)
				.with_context(|| format!("could not read {}", path.display()))?;
			Ok((path, hash_bytes(&content)))
		})
		.collect::<Result<_>>()?;

	for (path, hash) in fingerprints {
		let relative = path
			.strip_prefix(public.as_std_path())
			.context("asset outside the public tree")?;
		let target = out_dir.as_std_path().join(relative);

		if let Some(parent) = target.parent() {
			std::fs::create_dir_all(parent)?;
		}

		let current = std::fs::read(&target)
			.ok()
			.map(|content| hash_bytes(&content));

		if current.as_deref() != Some(hash.as_str()) {
			std::fs::copy(&path, &target).with_context(|| format!("copying {}", path.display()))?;
		}
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn named_frontend_copies_only_its_own_public_inputs() {
		let temporary = tempfile::tempdir().unwrap();
		let root = Utf8PathBuf::from_path_buf(temporary.path().to_path_buf()).unwrap();
		std::fs::create_dir_all(root.join("assets/public")).unwrap();
		std::fs::write(root.join("assets/public/site.css"), "public").unwrap();
		std::fs::write(root.join("assets/private.txt"), "private").unwrap();
		let mut config = LeptoskitConfig::default();
		config.build.inputs.assets = "assets/public".into();
		let output = root.join("dist/site");

		collect_assets(&config, &root, &output).unwrap();
		assert_eq!(
			std::fs::read_to_string(output.join("assets/site.css")).unwrap(),
			"public"
		);
		assert!(!output.join("assets/private.txt").exists());
	}

	#[test]
	fn a_legacy_router_table_becomes_a_plugin_declaration() {
		let default = LeptoskitConfig {
			router: Some(leptoskit_config::RouterConfig::default()),
			..Default::default()
		};
		let spec = router_spec(&default).expect("the legacy table activates the plugin");
		assert_eq!(spec.name, "router");
		assert!(spec.options.is_empty(), "the default directory is implied");

		let custom = LeptoskitConfig {
			router: Some(leptoskit_config::RouterConfig {
				dir: PathBuf::from("app/ui"),
			}),
			..Default::default()
		};
		let spec = router_spec(&custom).expect("a custom directory carries over");
		assert_eq!(spec.options["dir"], "app/ui".into());

		assert!(router_spec(&LeptoskitConfig::default()).is_none());
	}

	#[test]
	fn web_builds_carry_the_configured_log_level() {
		let variable = leptoskit_config::LogLevel::VARIABLE;
		let env = platform_env(&LeptoskitConfig::default(), Platform::Web, BTreeMap::new());
		assert!(!env.contains_key(variable));

		let mut config = LeptoskitConfig::default();
		config.native.log_level = Some(leptoskit_config::LogLevel::Trace);
		let env = platform_env(&config, Platform::Web, BTreeMap::new());
		assert_eq!(env.get(variable).map(String::as_str), Some("trace"));
	}

	#[test]
	fn client_builds_carry_the_configured_rpc_mounts() {
		let env = platform_env(&LeptoskitConfig::default(), Platform::Web, BTreeMap::new());
		assert_eq!(
			env.get("LEPTOSKIT_RPC_PATH").map(String::as_str),
			Some("/rpc")
		);
		assert_eq!(
			env.get("LEPTOSKIT_RPC_LIVE_PATH").map(String::as_str),
			Some("/live")
		);
		assert_eq!(
			env.get("LEPTOSKIT_RPC_DEFAULT_TRANSPORT")
				.map(String::as_str),
			Some("json")
		);

		let mut config = LeptoskitConfig::default();
		config.rpc.path = "/gateway/".to_owned();
		config.rpc.transports = vec!["json".to_owned(), "wire".to_owned()];
		config.rpc.default_transport = "wire".to_owned();
		let env = platform_env(&config, Platform::Native, BTreeMap::new());
		assert_eq!(
			env.get("LEPTOSKIT_RPC_PATH").map(String::as_str),
			Some("/gateway")
		);
		// Without `live_path`, the socket follows the operations.
		assert_eq!(
			env.get("LEPTOSKIT_RPC_LIVE_PATH").map(String::as_str),
			Some("/gateway/live")
		);
		assert_eq!(
			env.get("LEPTOSKIT_RPC_DEFAULT_TRANSPORT")
				.map(String::as_str),
			Some("wire")
		);

		config.rpc.live_path = Some("/realtime".to_owned());
		let env = platform_env(&config, Platform::Extension, BTreeMap::new());
		assert_eq!(
			env.get("LEPTOSKIT_RPC_LIVE_PATH").map(String::as_str),
			Some("/realtime")
		);
	}

	fn package(features: &[&str]) -> wasm::MetadataPackage {
		wasm::MetadataPackage {
			name: "app".into(),
			manifest_path: PathBuf::from("Cargo.toml"),
			targets: Vec::new(),
			features: features
				.iter()
				.map(|feature| ((*feature).to_owned(), Vec::new()))
				.collect(),
			dependencies: Vec::new(),
			metadata: serde_json::Value::Null,
		}
	}

	#[test]
	fn only_development_clients_with_the_feature_get_the_hub() {
		let hub = Some("http://127.0.0.1:7340");
		let options = CargoOptions::default();
		let app = package(&["devtools"]);

		let dev = devtools::with_hub(options.clone(), Some(&app), false, hub);
		assert_eq!(dev.features, ["devtools"]);
		assert_eq!(dev.env["LEPTOSKIT_DEVTOOLS_HUB"], "http://127.0.0.1:7340");

		let release = devtools::with_hub(options.clone(), Some(&app), true, hub);
		assert!(release.features.is_empty() && release.env.is_empty());

		let without = devtools::with_hub(options.clone(), Some(&package(&[])), false, hub);
		assert!(without.features.is_empty() && without.env.is_empty());

		let no_hub = devtools::with_hub(options, Some(&app), false, None);
		assert!(no_hub.features.is_empty() && no_hub.env.is_empty());
	}

	#[test]
	fn only_development_native_guests_get_the_feature_and_never_the_hub() {
		let hub = Some("http://127.0.0.1:7340");
		let options = CargoOptions::default();
		let app = package(&["devtools"]);

		let dev = devtools::guest_with_hub(options.clone(), Some(&app), false, hub);
		assert_eq!(dev.features, ["devtools"]);
		assert!(
			dev.env.is_empty(),
			"the host reports, so the guest needs no address"
		);

		let release = devtools::guest_with_hub(options.clone(), Some(&app), true, hub);
		assert_eq!(release.features, [] as [String; 0]);

		let without = devtools::guest_with_hub(options.clone(), Some(&package(&[])), false, hub);
		assert_eq!(without.features, [] as [String; 0]);

		let no_hub = devtools::guest_with_hub(options, Some(&app), false, None);
		assert_eq!(no_hub.features, [] as [String; 0]);
	}
}

/// Injects `<link rel="modulepreload">` for the wasm-bindgen JS glue and
/// `<link rel="preload" as="fetch" type="application/wasm">` for the Wasm
/// binary into `out_dir/index.html` so browsers fetch both in parallel during
/// HTML parsing instead of waiting for JS execution to discover the `.wasm`.
fn inject_web_preloads(out_dir: &Path, lib_name: Option<&str>) -> Result<()> {
	let Some(name) = lib_name else {
		return Ok(());
	};
	let index = out_dir.join("index.html");

	if !index.is_file() {
		return Ok(());
	}

	let pkg = out_dir.join("pkg");
	let has_js = pkg.join(format!("{name}.js")).is_file();
	let has_wasm = pkg.join(format!("{name}_bg.wasm")).is_file();

	if !has_js && !has_wasm {
		return Ok(());
	}

	let html =
		std::fs::read_to_string(&index).with_context(|| format!("read {}", index.display()))?;
	let updated = inject_web_preloads_html(&html, name, has_js, has_wasm);

	if updated != html {
		std::fs::write(&index, updated).with_context(|| format!("write {}", index.display()))?;
	}

	Ok(())
}

/// Pure HTML rewrite for [`inject_web_preloads`]. Preserves `./pkg/` vs `/pkg/`
/// prefix, skips resources already preloaded, and is idempotent.
fn inject_web_preloads_html(html: &str, lib_name: &str, has_js: bool, has_wasm: bool) -> String {
	let lower = html.to_ascii_lowercase();
	let Some(head_end) = lower.find("</head>") else {
		return html.to_owned();
	};

	let js_file = format!("pkg/{lib_name}.js");
	let wasm_file = format!("pkg/{lib_name}_bg.wasm");
	// The hint must resolve where the page's own request for the file does.
	// A page that declares a `<base href>` and names neither form reaches its
	// client through that base, as `main.js` importing the glue does, so its
	// hint follows the base to wherever the page is served; any other page
	// keeps the site root.
	let prefix = if html.contains(&format!("./{js_file}")) {
		"./"
	} else if html.contains(&format!("/{js_file}")) || !lower.contains("<base href") {
		"/"
	} else {
		"./"
	};

	let mut tags = String::new();

	if has_js && !has_preload_link(&lower, &js_file.to_ascii_lowercase()) {
		let _ = write!(
			tags,
			"<link rel=\"modulepreload\" href=\"{prefix}{js_file}\" />"
		);
	}

	if has_wasm && !has_preload_link(&lower, &wasm_file.to_ascii_lowercase()) {
		let _ = write!(
			tags,
			"<link rel=\"preload\" href=\"{prefix}{wasm_file}\" as=\"fetch\" \
			 type=\"application/wasm\" crossorigin />"
		);
	}

	if tags.is_empty() {
		return html.to_owned();
	}

	let mut out = String::with_capacity(html.len() + tags.len() + 1);
	out.push_str(&html[..head_end]);
	out.push_str(&tags);
	out.push('\n');
	out.push_str(&html[head_end..]);
	out
}

/// Reports whether `lower_html` already has a `<link ...>` preload hint for
/// `needle` (both lowercased).
fn has_preload_link(lower_html: &str, needle: &str) -> bool {
	let mut rest = lower_html;

	while let Some(pos) = rest.find("<link") {
		rest = &rest[pos + 5..];
		let Some(end) = rest.find('>') else {
			break;
		};
		let tag = &rest[..end];

		if tag.contains("preload") && tag.contains(needle) {
			return true;
		}

		rest = &rest[end + 1..];
	}

	false
}

#[cfg(test)]
mod preload_tests {
	use super::*;

	#[test]
	fn injects_js_and_wasm_preloads_before_head_close_idempotently() {
		let html = "<!doctype html><html><head><title>App</title></head><body><script \
		            type=\"module\">import init from \"/pkg/app.js\";</script></body></html>";
		let once = inject_web_preloads_html(html, "app", true, true);
		assert!(once.contains("<link rel=\"modulepreload\" href=\"/pkg/app.js\" />"));
		assert!(once.contains(
			"<link rel=\"preload\" href=\"/pkg/app_bg.wasm\" as=\"fetch\" \
			 type=\"application/wasm\" crossorigin />"
		));
		assert!(once.find("modulepreload").unwrap() < once.find("</head>").unwrap());
		assert_eq!(inject_web_preloads_html(&once, "app", true, true), once);
	}

	#[test]
	fn preserves_relative_pkg_prefix_and_existing_preloads() {
		let html = "<html><head><link rel=\"modulepreload\" href=\"./pkg/app.js\" \
		            /></head><body><script type=\"module\" \
		            src=\"./pkg/app.js\"></script></body></html>";
		let updated = inject_web_preloads_html(html, "app", true, true);
		assert_eq!(updated.matches("modulepreload").count(), 1);
		assert!(updated.contains("href=\"./pkg/app_bg.wasm\""));
	}

	#[test]
	fn a_page_that_reaches_its_client_through_a_base_preloads_through_it() {
		let html = "<html><head><base href=\"/\" /><script type=\"module\" \
		            src=\"main.js\"></script></head><body></body></html>";
		let once = inject_web_preloads_html(html, "app", true, true);
		assert!(once.contains("<link rel=\"modulepreload\" href=\"./pkg/app.js\" />"));
		assert!(once.contains("href=\"./pkg/app_bg.wasm\""));
		assert!(!once.contains("href=\"/pkg/"), "{once}");
		assert_eq!(inject_web_preloads_html(&once, "app", true, true), once);
	}

	#[test]
	fn a_page_that_declares_no_base_keeps_the_site_root() {
		let html = "<html><head></head><body><script type=\"module\" \
		            src=\"/bootstrap.js\"></script></body></html>";
		let updated = inject_web_preloads_html(html, "app", true, true);
		assert!(updated.contains("<link rel=\"modulepreload\" href=\"/pkg/app.js\" />"));
	}

	#[test]
	fn a_page_with_a_base_that_names_the_site_root_keeps_it() {
		let html = "<html><head><base href=\"/\" /></head><body><script type=\"module\">import \
		            init from \"/pkg/app.js\";</script></body></html>";
		let updated = inject_web_preloads_html(html, "app", true, true);
		assert!(updated.contains("<link rel=\"preload\" href=\"/pkg/app_bg.wasm\" as=\"fetch\""));
	}
}

#[cfg(test)]
mod timings_tests {
	use super::*;

	#[test]
	fn records_parallel_and_cached_phases_with_linker_label() {
		let mut timings = BuildTimings::default();
		timings.record("plugins & l10n", "codegen", Duration::from_millis(12));
		record_side_timings(
			&mut timings,
			SideTimings {
				server: Some(Duration::from_millis(900)),
				client: Some(Duration::from_millis(1_100)),
				parallel: true,
			},
			Some(wasm::HostLinker::Mold),
		);
		timings.record_skipped("wasm bindgen", "cached", Duration::from_millis(3));

		assert_eq!(timings.phases.len(), 4);
		assert_eq!(timings.phases[1].name, "cargo server");
		assert_eq!(
			timings.phases[1].detail,
			"compiled (linker: mold), parallel"
		);
		assert_eq!(timings.phases[2].name, "cargo client");
		assert_eq!(timings.phases[2].detail, "wasm32-unknown-unknown, parallel");
		assert!(timings.phases[3].skipped);

		let summary = timings.summary(Duration::from_millis(1_200));
		assert!(!summary.failed());
	}
}
