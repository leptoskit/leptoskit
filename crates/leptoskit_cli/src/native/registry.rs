use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use anyhow::Context;
use anyhow::Result;
use serde::Deserialize;

use super::Target;
mod async_plugins;
use async_plugins::bridge_feature;
use async_plugins::configure_plugin;
use async_plugins::host_features;
use async_plugins::validate_async;
mod capability;
pub(crate) use capability::descriptor;
#[cfg(test)]
pub(crate) use capability::documentation_table;
pub(crate) use capability::enforce_required;
pub(crate) use capability::optional_warnings;
pub(crate) use capability::requirements;

mod implementation;
pub use implementation::Capability;
pub use implementation::Constructor;
pub use implementation::Flavour;
pub use implementation::HostCapabilities;
pub use implementation::Implementation;
pub use implementation::Missing;
pub use implementation::MissingPlugin;
pub use implementation::NativeKind;
pub use implementation::PlatformRegistration;
pub use implementation::RustRegistration;
use implementation::select_for_target;

#[derive(Debug, Deserialize)]
struct Metadata {
	packages: Vec<Package>,
	workspace_members: Vec<String>,
	resolve: Resolve,
	target_directory: PathBuf,
}
#[derive(Debug, Deserialize)]
struct Package {
	id: String,
	name: String,
	manifest_path: PathBuf,
	metadata: serde_json::Value,
	#[serde(default)]
	dependencies: Vec<PackageDependency>,
	#[serde(default)]
	features: BTreeMap<String, Vec<String>>,
}
#[derive(Debug, Deserialize)]
struct PackageDependency {
	name: String,
	rename: Option<String>,
	kind: Option<String>,
}
#[derive(Debug, Deserialize)]
struct Resolve {
	nodes: Vec<Node>,
}
#[derive(Debug, Deserialize)]
struct Node {
	id: String,
	deps: Vec<Dependency>,
	#[serde(default)]
	features: Vec<String>,
}
#[derive(Debug, Deserialize)]
struct Dependency {
	name: String,
	pkg: String,
	#[serde(default)]
	dep_kinds: Vec<DependencyKind>,
}
#[derive(Debug, Deserialize)]
struct DependencyKind {
	kind: Option<String>,
}

/// Validated package metadata. Types are paths, never arbitrary source code.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct Plugin {
	pub name: String,
	pub rust_type: Option<String>,
	pub rust_factory: Option<String>,
	/// Passes `&AppContext` (including platform host handles) instead of
	/// `(&Path, &Path)` to `rust-factory`.
	#[serde(default)]
	pub rust_context: bool,
	/// Factory taking app data/cache paths and returning an inert
	/// `ServiceInstaller`.
	pub rust_service_factory: Option<String>,
	#[serde(default)]
	pub rust_worker: bool,
	#[serde(default)]
	pub rust_main_thread: bool,
	#[serde(default)]
	pub rust_async: bool,
	/// Marks the top-level Rust registration as experimental; it is used only
	/// when `native.experimental-rust-plugins = true` in `leptoskit.toml`.
	#[serde(default)]
	pub experimental: bool,
	#[serde(skip)]
	pub experimental_rust_plugins: bool,
	#[serde(skip)]
	pub options_json: Option<String>,
	/// Cargo features of the plugin's crate that the build turns on when the
	/// app's `[native.plugin-options.<name>]` sets an option: option name to
	/// feature, such as `depth-model = "depth-estimation"`. Only async
	/// plugins take options.
	#[serde(default)]
	pub option_features: BTreeMap<String, String>,
	/// Options the plugin's factory can't start without, such as the `http`
	/// plugin's `origins`. `leptoskit build` stops when the app's
	/// `[native.plugin-options.<name>]` leaves one out or empty, instead of
	/// building an app whose factory fails at launch. Only async plugins
	/// take options.
	#[serde(default)]
	pub required_options: Vec<String>,
	/// The features `option_features` turns on for this app's options.
	#[serde(skip)]
	pub enabled_features: Vec<String>,
	pub apple_module: Option<String>,
	pub apple_type: Option<String>,
	#[serde(default)]
	pub apple_context: bool,
	/// Required key names only; the app owns the corresponding consent text.
	#[serde(default)]
	pub apple_usage_descriptions: Vec<String>,
	/// System frameworks the app's iOS target links for a Rust plugin, whose
	/// static library can't tell Xcode which frameworks it calls.
	#[serde(default)]
	pub apple_frameworks: Vec<String>,
	/// `CocoaPods` the app's iOS target installs. iOS only: the macOS host
	/// builds with Swift Package Manager, which cannot integrate pods.
	#[serde(default)]
	pub apple_pods: Vec<ApplePod>,
	/// Entitlements the iOS app is signed with, each set to `true`, such as
	/// `com.apple.developer.healthkit`. iOS only.
	#[serde(default)]
	pub apple_entitlements: Vec<String>,
	/// `UIBackgroundModes` entries the plugin needs, such as `fetch` and
	/// `processing`. Merged into the generated iOS `Info.plist`.
	#[serde(default)]
	pub apple_background_modes: Vec<String>,
	/// `BGTaskSchedulerPermittedIdentifiers` entries the plugin registers.
	#[serde(default)]
	pub apple_bg_task_identifiers: Vec<String>,
	pub android_type: Option<String>,
	#[serde(default)]
	pub android_context: bool,
	/// Direct Cargo dependency aliases whose `android/` ships shared Kotlin.
	#[serde(default)]
	pub android_source_dependencies: Vec<String>,
	#[serde(default)]
	pub android_permissions: Vec<String>,
	/// Browser extension permissions the plugin's browser side uses, such as
	/// `notifications`. Native builds accept the key and leave it alone; the
	/// extension build reads it from `cargo metadata` and adds the
	/// permissions to the manifest.
	#[serde(default, rename = "extension-permissions")]
	_extension_permissions: Vec<String>,
	#[serde(default)]
	pub android_query_actions: Vec<String>,
	/// Scheme-constrained package visibility for an Android intent action.
	#[serde(default)]
	pub android_query_intents: Vec<AndroidIntentQuery>,
	/// Explicit Maven coordinates, never Gradle expressions or version ranges.
	#[serde(default)]
	pub android_dependencies: Vec<String>,
	/// Packages the app must be able to see, added to the manifest's
	/// `<queries>`.
	#[serde(default)]
	pub android_query_packages: Vec<String>,
	/// Activities and activity aliases the plugin's Kotlin sources need in
	/// the app's manifest.
	#[serde(default)]
	pub android_activities: Vec<AndroidActivity>,
	/// Plugin-declared Android `<service>` entries merged into the manifest.
	#[serde(default)]
	pub android_services: Vec<AndroidService>,
	/// Plugin-declared Android `<receiver>` entries merged into the manifest.
	#[serde(default)]
	pub android_receivers: Vec<AndroidReceiver>,
	/// `FileProvider` subclasses the plugin ships, each serving the paths
	/// XML in the plugin's `android/res/xml` directory.
	#[serde(default)]
	pub android_file_providers: Vec<AndroidFileProvider>,
	/// Exported ArkTS class in `harmonyos/<type>.ts`, constructed by the
	/// generated HarmonyOS registrant.
	pub harmonyos_type: Option<String>,
	/// Passes the ability context to the ArkTS plugin's constructor.
	#[serde(default)]
	pub harmonyos_context: bool,
	/// Per-platform registration, which takes precedence over the shared Rust
	/// fields and the platform's native type.
	pub ios: Option<PlatformRegistration>,
	pub macos: Option<PlatformRegistration>,
	pub android: Option<PlatformRegistration>,
	pub harmonyos: Option<PlatformRegistration>,
	pub windows: Option<PlatformRegistration>,
	pub linux: Option<PlatformRegistration>,
	pub tui: Option<PlatformRegistration>,
	/// Platform requirements that apply only when the plugin runs in the
	/// background: `[package.metadata.leptoskit.runtime.background]`. Merged
	/// into the plugin's requirements by default, and omitted when the app sets
	/// `foreground-only = true` under `[native.plugin-options.<name>]`.
	#[serde(default)]
	pub background: Option<BackgroundRequirements>,
	#[serde(skip)]
	pub directory: PathBuf,
	#[serde(skip)]
	pub crate_name: String,
	#[serde(skip)]
	pub package_name: String,
	#[serde(skip)]
	package_id: String,
}

/// A package-visibility query with an explicit action and URI scheme.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AndroidIntentQuery {
	pub action: String,
	pub scheme: String,
}

/// A plugin-declared Android manifest `<service>`, with the
/// `foregroundServiceType` the app may start from the background. Both fields
/// are written into generated XML, so they are validated down to XML-safe
/// identifiers before generation.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct AndroidService {
	pub name: String,
	pub foreground_service_type: String,
	#[serde(default)]
	pub exported: bool,
}

/// A plugin-declared Android manifest `<receiver>` with its intent-filter
/// actions, such as `android.intent.action.BOOT_COMPLETED`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct AndroidReceiver {
	pub name: String,
	#[serde(default)]
	pub exported: bool,
	#[serde(default)]
	pub actions: Vec<String>,
}

/// A `FileProvider` the generated manifest declares, unexported and granting
/// URI permissions only per intent. Its authority is
/// `${applicationId}.<authority-suffix>`, and `paths` names the plugin's
/// `android/res/xml/<paths>.xml`, copied into the generated resources.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct AndroidFileProvider {
	pub class: String,
	pub authority_suffix: String,
	pub paths: String,
}

/// An `<activity>`, or with `target-activity` an `<activity-alias>`, that a
/// plugin adds to the app's manifest. Every value is validated down to the
/// characters Android names use, so it is written into XML unescaped.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct AndroidActivity {
	/// The fully qualified class, or the alias's name.
	pub name: String,
	/// The activity an alias launches.
	pub target_activity: Option<String>,
	#[serde(default)]
	pub exported: bool,
	/// The permission a caller must hold to start it.
	pub permission: Option<String>,
	/// A theme resource, such as `@android:style/Theme.NoDisplay`.
	pub theme: Option<String>,
	#[serde(default)]
	pub intent_filters: Vec<AndroidIntentFilter>,
}

/// An intent filter of an [`AndroidActivity`].
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct AndroidIntentFilter {
	pub actions: Vec<String>,
	#[serde(default)]
	pub categories: Vec<String>,
}

/// A `CocoaPod` the generated iOS Podfile installs, with an optional
/// requirement such as `~> 12.0`. Both fields are written into generated
/// Ruby, so both are validated down to the characters `CocoaPods` uses.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplePod {
	pub name: String,
	pub version: Option<String>,
}

/// Platform requirements that apply only to background operation:
/// `[package.metadata.leptoskit.runtime.background]`. Merged into the
/// plugin's top-level requirements unless the app opts out with
/// `foreground-only = true` under `[native.plugin-options.<name>]`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct BackgroundRequirements {
	#[serde(default)]
	pub apple_usage_descriptions: Vec<String>,
	#[serde(default)]
	pub apple_background_modes: Vec<String>,
	#[serde(default)]
	pub android_permissions: Vec<String>,
}

impl BackgroundRequirements {
	fn is_empty(&self) -> bool {
		self.apple_usage_descriptions.is_empty()
			&& self.apple_background_modes.is_empty()
			&& self.android_permissions.is_empty()
	}
}

/// Native code needed by a selected plugin, without a registered capability.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct NativeSupport {
	pub apple_module: Option<String>,
	#[serde(default)]
	pub android: bool,
	#[serde(skip)]
	pub directory: PathBuf,
	#[serde(skip)]
	pub package_name: String,
}

/// Optional host features resolved from the host crate and its
/// `leptoskit_bridge_ffi` dependency. Each entry is `None` when the host or
/// bridge predates that feature so older scaffolds keep building unchanged.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OptionalHostFeatures {
	/// Local `CodePush` bundle unpacking (`lk_bundle_entry`) without HTTP/TLS.
	pub updates: Option<String>,
	/// Remote `CodePush` sync (`ureq`/`rustls`).
	pub codepush_http: Option<String>,
	/// Live guest reload polling during `leptoskit dev`.
	pub dev_reload: Option<String>,
	/// JSON prop path diagnostics (`serde_path_to_error`) in debug builds.
	pub detailed_errors: Option<String>,
}

pub struct Registry {
	/// App-owned host package selected for this destination.
	pub package: String,
	pub plugins: Vec<Plugin>,
	pub support: Vec<NativeSupport>,
	pub bridge: PathBuf,
	pub target: PathBuf,
	pub host_features: Vec<String>,
	/// The host feature that compiles the `DevTools` agent in, which only
	/// `leptoskit dev` turns on: the app's `leptoskit_bridge_ffi`
	/// dependency's `devtools`, under the key its manifest gives it.
	pub devtools_feature: Option<String>,
	/// The host feature that runs the guest as the machine code a release
	/// build packages: the app's `leptoskit_bridge_ffi` dependency's
	/// `compiled`, when that version of the bridge has it.
	pub compiled_feature: Option<String>,
	/// Optional host/bridge features toggled per build mode and config.
	pub optional_features: OptionalHostFeatures,
	/// Selected plugins this destination leaves out, and why.
	pub missing: Vec<MissingPlugin>,
	/// Whether the app shows 3D scenes: it builds `leptoskit_3d` with more
	/// than its protocol, so the host gets the bridge's `scene3d` feature, the
	/// `scene3d` feature of every async plugin that has one (`xr`, whose
	/// sessions the scenes draw over), and the app's `assets/` folder. A Quest
	/// host also gets every async plugin's `quest` feature.
	pub scene3d: bool,
}

impl Plugin {
	/// Whether `CocoaPods` installs this plugin's native dependencies, which
	/// only the iOS host can integrate.
	pub fn uses_pods(&self) -> bool {
		!self.apple_pods.is_empty()
	}

	fn validate_service(&self) -> Result<()> {
		let Some(factory) = &self.rust_service_factory else {
			return Ok(());
		};

		anyhow::ensure!(
			rust_service_path(factory),
			"invalid Rust service factory: use a Rust path without calls or expressions"
		);
		anyhow::ensure!(
			self.rust_type.is_none()
				&& self.rust_factory.is_none()
				&& !self.rust_context
				&& !self.rust_worker
				&& !self.rust_main_thread
				&& !self.rust_async
				&& !self.experimental,
			"rust-service-factory cannot be combined with rust-type, rust-factory, rust-context, \
			 rust-worker, rust-main-thread, rust-async or experimental"
		);
		anyhow::ensure!(
			self.platform_tables().all(|(_, table)| table.unavailable),
			"rust-service-factory cannot be combined with per-platform Rust registration"
		);
		Ok(())
	}
}

pub fn resolve(
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
	target: Target,
) -> Result<Registry> {
	let host_manifest = super::host_dir(root, target).join("Cargo.toml");
	let has_host = host_manifest.is_file();
	let client_feature = if has_host {
		let client = config
			.build
			.client_package
			.as_deref()
			.context("portable native builds require build.client_package")?;
		Some(format!("{client}/{}", target.platform()))
	} else {
		None
	};

	let metadata = cargo_metadata(root, None, target, client_feature.as_deref())?;
	let mut host_config = config.clone();

	if !has_host {
		return resolve_for_target(metadata, &host_config, Some(target));
	}

	let app_uses_rive = {
		let app_packages: BTreeMap<_, _> = metadata
			.packages
			.iter()
			.map(|package| (&package.id, package))
			.collect();
		uses_rive(&metadata.resolve, &app_packages)
	};

	// A host is usually a member of the app's workspace. One inside a larger
	// workspace, such as an example in a monorepo, can be a workspace of its
	// own instead, so the larger workspace never builds it without the
	// registrant the CLI writes first.
	let metadata = if metadata
		.packages
		.iter()
		.any(|package| package.manifest_path == host_manifest)
	{
		metadata
	} else {
		cargo_metadata(root, Some(&host_manifest), target, None).context(
			"the platform host must be a member of the app's workspace or a workspace of its own",
		)?
	};
	let host = metadata
		.packages
		.iter()
		.find(|package| package.manifest_path == host_manifest)
		.context("platform host Cargo.toml must be a workspace member")?;
	host_config.app.name.clone_from(&host.name);

	resolve_for_target_with_rive(metadata, &host_config, Some(target), app_uses_rive)
}

/// `cargo metadata` for the target, from the app's workspace or, with
/// `manifest`, from that manifest's own workspace.
fn cargo_metadata(
	root: &Path,
	manifest: Option<&Path>,
	target: Target,
	features: Option<&str>,
) -> Result<Metadata> {
	let mut command = Command::new("cargo");
	command.current_dir(root).args([
		"metadata",
		"--format-version",
		"1",
		"--filter-platform",
		target.rust(),
	]);

	if let Some(manifest) = manifest {
		command.arg("--manifest-path").arg(manifest);
	}

	if let Some(features) = features {
		command.args(["--no-default-features", "--features", features]);
	}

	let output = command.output()?;
	anyhow::ensure!(
		output.status.success(),
		"cargo metadata: {}",
		String::from_utf8_lossy(&output.stderr)
	);
	Ok(serde_json::from_slice(&output.stdout)?)
}

#[cfg(test)]
fn resolve_metadata(
	metadata: Metadata,
	config: &leptoskit_config::LeptoskitConfig,
) -> Result<Registry> {
	resolve_for_target(metadata, config, None)
}

#[cfg(test)]
pub(super) fn apply_options(
	plugin: &mut Plugin,
	config: &leptoskit_config::LeptoskitConfig,
) -> Result<()> {
	let name = plugin.name.clone();
	configure_plugin(plugin, config, &name)
}

/// Resolve the selected plugins. With a target, the plugins it can't run are
/// left out and recorded in [`Registry::missing`] before native helpers and
/// host features are derived from the rest.
fn resolve_for_target(
	metadata: Metadata,
	config: &leptoskit_config::LeptoskitConfig,
	target: Option<Target>,
) -> Result<Registry> {
	resolve_for_target_with_rive(metadata, config, target, false)
}

fn resolve_for_target_with_rive(
	metadata: Metadata,
	config: &leptoskit_config::LeptoskitConfig,
	target: Option<Target>,
	app_uses_rive: bool,
) -> Result<Registry> {
	let app = metadata
		.packages
		.iter()
		.find(|package| {
			package.name == config.app.name && metadata.workspace_members.contains(&package.id)
		})
		.context("app.name must name the application's Cargo package")?;
	let node = metadata
		.resolve
		.nodes
		.iter()
		.find(|node| node.id == app.id)
		.context("application dependency graph missing")?;
	let packages: BTreeMap<_, _> = metadata
		.packages
		.iter()
		.map(|package| (&package.id, package))
		.collect();
	let (available, bridge) = available_plugins(node, &packages)?;
	let plugins = selected_plugins(available, config, target)?;

	let (plugins, missing) = match target {
		Some(target) => {
			let (plugins, missing) = select_for_target(
				plugins,
				target,
				config.native.missing_plugins,
				&config.native.optional_plugins,
			)?;
			// Required capabilities fail before a host project, bundle, or
			// package is written. Optional ones only produce diagnostics.
			enforce_required(config, target, &plugins, &missing)?;
			(plugins, missing)
		}
		None => (plugins, Vec::new()),
	};

	let bridge = bridge.context("native apps need a direct leptoskit_bridge_ffi dependency")?;
	let support = resolve_support(&metadata, &plugins, &bridge, target)?;
	let mut host_features = host_features(app, node, &packages, &plugins, target)?;
	let scene3d = uses_scene3d(&metadata.resolve, &packages);

	if scene3d {
		let plugin_features = plugin_features(&host_features, &plugins, &packages, "scene3d");
		host_features.push(bridge_feature(app, node, &packages, "scene3d")?);
		host_features.extend(plugin_features);
	}

	if target == Some(Target::Quest) {
		let plugin_features = plugin_features(&host_features, &plugins, &packages, "quest");
		host_features.extend(plugin_features);
	}

	let is_desktop_runner = matches!(target, Some(Target::Linux | Target::Windows | Target::Tui));
	let optional_features = if is_desktop_runner {
		OptionalHostFeatures {
			codepush_http: app
				.features
				.contains_key("codepush")
				.then(|| "codepush".to_owned()),
			dev_reload: app
				.features
				.contains_key("dev-reload")
				.then(|| "dev-reload".to_owned()),
			..OptionalHostFeatures::default()
		}
	} else {
		OptionalHostFeatures {
			updates: optional_bridge_feature(app, node, &packages, "updates"),
			codepush_http: optional_bridge_feature(app, node, &packages, "codepush-http"),
			dev_reload: optional_bridge_feature(app, node, &packages, "dev-reload"),
			detailed_errors: optional_bridge_feature(app, node, &packages, "detailed-errors"),
		}
	};
	let rive_feature = if is_desktop_runner {
		app.features.contains_key("rive").then(|| "rive".to_owned())
	} else {
		optional_bridge_feature(app, node, &packages, "rive")
	};

	if (app_uses_rive || uses_rive(&metadata.resolve, &packages))
		&& let Some(feature) = rive_feature
	{
		host_features.push(feature);
	}

	let devtools_feature = bridge_feature(app, node, &packages, "devtools").ok();
	let compiled_feature = optional_bridge_feature(app, node, &packages, "compiled");
	Ok(Registry {
		package: app.name.clone(),
		plugins,
		support,
		bridge,
		target: metadata.target_directory,
		host_features,
		devtools_feature,
		compiled_feature,
		optional_features,
		missing,
		scene3d,
	})
}

/// `<key>/<feature>` on the host's `leptoskit_bridge_ffi` dependency when that
/// bridge package declares `feature`, or `None` for older bridges.
fn optional_bridge_feature(
	app: &Package,
	node: &Node,
	packages: &BTreeMap<&String, &Package>,
	feature: &str,
) -> Option<String> {
	packages
		.values()
		.any(|package| {
			package.name == "leptoskit_bridge_ffi" && package.features.contains_key(feature)
		})
		.then(|| bridge_feature(app, node, packages, feature).ok())
		.flatten()
}

/// `<key>/<feature>` for each async plugin the host builds whose package has
/// that feature: `scene3d` when the app shows 3D scenes (`leptoskit_xr`'s
/// hands its sessions to them), and `quest` on Meta Quest (`leptoskit_xr`'s
/// draws headset sessions). `host_features` holds the plugins'
/// `<key>/async-host`.
fn plugin_features(
	host_features: &[String],
	plugins: &[Plugin],
	packages: &BTreeMap<&String, &Package>,
	feature: &str,
) -> Vec<String> {
	host_features
		.iter()
		.filter_map(|feature| feature.strip_suffix("/async-host"))
		.filter(|key| {
			plugins.iter().any(|plugin| {
				packages.values().any(|package| {
					package.name == plugin.package_name && package.features.contains_key(feature)
				}) && key.replace('-', "_") == plugin.crate_name
			})
		})
		.map(|key| format!("{key}/{feature}"))
		.collect()
}

/// Whether the dependency graph builds `leptoskit_3d` with more than its
/// protocol. Every app has the protocol (the `Scene3d` element names a
/// scene), so only a feature beyond it means the app draws scenes.
fn uses_scene3d(resolve: &Resolve, packages: &BTreeMap<&String, &Package>) -> bool {
	resolve.nodes.iter().any(|node| {
		packages
			.get(&node.id)
			.is_some_and(|package| package.name == "leptoskit_3d")
			&& node
				.features
				.iter()
				.any(|feature| matches!(feature.as_str(), "guest" | "renderer" | "web" | "host"))
	})
}

/// Whether the dependency graph builds `leptoskit_rive` with more than its
/// protocol (`serde`). Every host has the protocol via `leptoskit_native` and
/// `leptoskit_wasm`, so only a runtime feature means the app plays Rive scenes.
fn uses_rive(resolve: &Resolve, packages: &BTreeMap<&String, &Package>) -> bool {
	resolve.nodes.iter().any(|node| {
		packages
			.get(&node.id)
			.is_some_and(|package| package.name == "leptoskit_rive")
			&& node.features.iter().any(|feature| {
				matches!(feature.as_str(), "native" | "web" | "gpu" | "gpu-renderer")
			})
	})
}

fn is_desktop_updater_target(target: Option<Target>) -> bool {
	matches!(
		target,
		Some(Target::Macos | Target::Linux | Target::Windows)
	)
}

fn should_skip_desktop_updater(
	name: &str,
	target: Option<Target>,
	available: &BTreeMap<String, Plugin>,
) -> bool {
	name == "updater"
		&& target.is_some()
		&& !is_desktop_updater_target(target)
		&& !available.contains_key("updater")
}

fn selected_plugins(
	mut available: BTreeMap<String, Plugin>,
	config: &leptoskit_config::LeptoskitConfig,
	target: Option<Target>,
) -> Result<Vec<Plugin>> {
	let mut plugins = Vec::new();
	let mut selected_updater = false;

	for name in &config.native.plugins {
		selected_updater |= name == "updater";

		if should_skip_desktop_updater(name, target, &available) {
			continue;
		}

		let mut plugin = available.remove(name).with_context(|| {
			format!(
				"plugin `{name}` must be declared once and be a direct Cargo dependency with \
				 runtime metadata"
			)
		})?;
		configure_plugin(&mut plugin, config, name)?;
		plugins.push(plugin);
	}

	let auto_add_updater =
		!selected_updater && config.updater.enabled && is_desktop_updater_target(target);

	if auto_add_updater && let Some(mut plugin) = available.remove("updater") {
		configure_plugin(&mut plugin, config, "updater")?;
		plugins.push(plugin);
	}

	anyhow::ensure!(
		plugins
			.iter()
			.filter(|plugin| plugin.rust_service_factory.is_some())
			.count() <= 1,
		"native.plugins selects multiple rust-service-factory registrations; compose them into \
		 one AppService"
	);
	Ok(plugins)
}

fn normal_dependency(dependency: &Dependency) -> bool {
	dependency.dep_kinds.is_empty() || dependency.dep_kinds.iter().any(|kind| kind.kind.is_none())
}

/// Factory paths are appended to a Cargo alias, so contextual and reserved
/// words are invalid.
fn rust_service_path(path: &str) -> bool {
	const KEYWORDS: &[&str] = &[
		"as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
		"extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
		"mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait",
		"true", "type", "unsafe", "use", "where", "while", "abstract", "become", "box", "do",
		"final", "gen", "macro", "override", "priv", "try", "typeof", "unsized", "virtual",
		"yield", "_",
	];
	type_path(path, "::") && path.split("::").all(|segment| !KEYWORDS.contains(&segment))
}

fn resolve_support(
	metadata: &Metadata,
	plugins: &[Plugin],
	bridge: &Path,
	target: Option<Target>,
) -> Result<Vec<NativeSupport>> {
	let packages: BTreeMap<_, _> = metadata
		.packages
		.iter()
		.map(|package| (&package.id, package))
		.collect();
	let nodes: BTreeMap<_, _> = metadata
		.resolve
		.nodes
		.iter()
		.map(|node| (&node.id, node))
		.collect();
	let android_sources = android_source_packages(plugins, &nodes, target)?;
	let mut pending: Vec<_> = plugins.iter().map(|plugin| &plugin.package_id).collect();
	let mut seen = BTreeSet::new();
	let mut support = Vec::new();
	// Stable copy destinations and Swift module identities must remain unique,
	// including the bridge and selected runtime packages.
	let mut names = BTreeSet::from(["leptoskit_bridge_ffi".to_owned()]);
	let mut paths = BTreeSet::from([bridge.to_path_buf()]);
	let mut modules = BTreeSet::from(["LeptosKitBridge".to_owned()]);

	register_selected_packages(plugins, &mut names, &mut paths, &mut modules)?;

	while let Some(id) = pending.pop() {
		if !seen.insert(id) {
			continue;
		}

		let package = packages
			.get(id)
			.context("native support dependency package missing")?;

		let declared = package.metadata.pointer("/leptoskit/native-support");
		let requested = android_sources.contains(id);

		if declared.is_some() || requested {
			let helper = parse_support(
				package,
				declared,
				requested,
				&mut names,
				&mut paths,
				&mut modules,
			)?;
			support.push(helper);
		}

		if let Some(node) = nodes.get(id) {
			pending.extend(
				node.deps
					.iter()
					.filter(|dependency| normal_dependency(dependency))
					.map(|dependency| &dependency.pkg),
			);
		}
	}

	support.sort_by(|left, right| left.package_name.cmp(&right.package_name));
	Ok(support)
}

fn android_source_packages<'a>(
	plugins: &[Plugin],
	nodes: &BTreeMap<&String, &'a Node>,
	target: Option<Target>,
) -> Result<BTreeSet<&'a String>> {
	let mut sources = BTreeSet::new();

	for plugin in plugins
		.iter()
		.filter(|plugin| !plugin.android_source_dependencies.is_empty())
	{
		if let Some(target) = target
			&& !plugin
				.implementation(target, HostCapabilities::of(target))
				.is_ok_and(|implementation| {
					matches!(
						implementation.native(),
						Some(Implementation::Android { .. })
					)
				}) {
			continue;
		}

		let node = nodes
			.get(&plugin.package_id)
			.context("plugin dependency graph missing")?;

		for alias in &plugin.android_source_dependencies {
			let dependency = node
				.deps
				.iter()
				.find(|dependency| dependency.name == *alias && normal_dependency(dependency))
				.with_context(|| {
					format!(
						"Android source dependency `{alias}` of plugin {} must be an active \
						 direct normal Cargo dependency",
						plugin.name
					)
				})?;
			sources.insert(&dependency.pkg);
		}
	}

	Ok(sources)
}

fn identifier(value: &str, extra: &str) -> bool {
	let mut chars = value.chars();
	chars
		.next()
		.is_some_and(|value| value.is_ascii_alphabetic() || value == '_')
		&& chars.all(|value| value.is_ascii_alphanumeric() || extra.contains(value))
}
fn type_path(value: &str, separator: &str) -> bool {
	value
		.split(separator)
		.all(|segment| identifier(segment, "_"))
}

fn maven_coordinate(value: &str) -> bool {
	let mut parts = value.split(':');
	let (Some(group), Some(artifact), Some(version), None) =
		(parts.next(), parts.next(), parts.next(), parts.next())
	else {
		return false;
	};
	let component = |value: &str| {
		value.starts_with(|character: char| character.is_ascii_alphanumeric())
			&& value.ends_with(|character: char| character.is_ascii_alphanumeric())
			&& value
				.chars()
				.all(|character| character.is_ascii_alphanumeric() || "._-".contains(character))
	};
	group.split('.').all(|segment| identifier(segment, "_-"))
		&& component(artifact)
		&& version.starts_with(|character: char| character.is_ascii_digit())
		&& component(version)
}

#[cfg(test)]
mod tests;

/// Validate each language's paths before metadata becomes generated source.
fn validate_plugin(plugin: &Plugin, alias: &str) -> Result<()> {
	anyhow::ensure!(identifier(alias, "_"), "invalid crate alias");
	plugin
		.validate_service()
		.with_context(|| format!("{} runtime metadata", plugin.name))?;
	anyhow::ensure!(
		plugin.rust_type.is_none() || plugin.rust_factory.is_none(),
		"plugin cannot declare both rust-type and rust-factory"
	);
	anyhow::ensure!(
		!plugin.rust_context || plugin.rust_factory.is_some(),
		"rust-context requires rust-factory"
	);
	anyhow::ensure!(
		!plugin.rust_worker || plugin.rust_type.is_some() || plugin.rust_factory.is_some(),
		"rust-worker requires rust-type or rust-factory"
	);
	anyhow::ensure!(
		!plugin.rust_main_thread || plugin.rust_type.is_some() || plugin.rust_factory.is_some(),
		"rust-main-thread requires rust-type or rust-factory"
	);
	anyhow::ensure!(
		!(plugin.rust_worker && plugin.rust_main_thread),
		"plugin cannot declare both rust-worker and rust-main-thread"
	);
	anyhow::ensure!(
		!plugin.experimental || plugin.rust_type.is_some() || plugin.rust_factory.is_some(),
		"experimental requires rust-type or rust-factory"
	);

	anyhow::ensure!(
		!plugin.apple_context || (plugin.apple_type.is_some() && plugin.apple_module.is_some()),
		"apple-context requires apple-type and apple-module"
	);
	anyhow::ensure!(
		plugin.apple_type.is_some() == plugin.apple_module.is_some(),
		"apple-type and apple-module must be declared together"
	);
	validate_async(plugin)?;

	for (platform, table) in plugin.platform_tables() {
		table
			.validate(platform)
			.with_context(|| format!("{} runtime metadata", plugin.name))?;
	}

	if let Some(path) = &plugin.rust_factory {
		anyhow::ensure!(type_path(path, "::"), "invalid Rust plugin factory");
	}

	if let Some(path) = &plugin.rust_type {
		anyhow::ensure!(type_path(path, "::"), "invalid Rust plugin type");
	}

	validate_apple_paths(plugin)?;

	validate_apple_pods(plugin)?;

	validate_android_paths(plugin)?;

	validate_android_components(plugin)?;

	validate_apple_background(plugin)?;

	if let Some(background) = &plugin.background {
		anyhow::ensure!(
			!background.is_empty(),
			"runtime.background in plugin {} must declare at least one usage description, \
			 background mode, or Android permission",
			plugin.name
		);
	}

	if let Some(name) = &plugin.harmonyos_type {
		anyhow::ensure!(identifier(name, "_"), "invalid ArkTS plugin type");
	}

	anyhow::ensure!(
		!plugin.harmonyos_context || plugin.harmonyos_type.is_some(),
		"harmonyos-context requires harmonyos-type"
	);

	validate_usage_descriptions(plugin)?;
	validate_frameworks(plugin)?;
	validate_option_features(plugin)?;

	validate_components(plugin)?;

	for dependency in &plugin.android_dependencies {
		anyhow::ensure!(
			maven_coordinate(dependency),
			"invalid Android dependency in plugin {}: expected group:artifact:version with an \
			 explicit numeric-leading version",
			plugin.name
		);
	}

	Ok(())
}

fn validate_apple_paths(plugin: &Plugin) -> Result<()> {
	if let Some(path) = &plugin.apple_type {
		anyhow::ensure!(type_path(path, "."), "invalid Swift plugin type");
	}

	if let Some(path) = &plugin.apple_module {
		anyhow::ensure!(identifier(path, "_"), "invalid Swift module");
	}

	Ok(())
}

fn validate_apple_pods(plugin: &Plugin) -> Result<()> {
	for pod in &plugin.apple_pods {
		anyhow::ensure!(
			pod_name(&pod.name),
			"invalid CocoaPods name in plugin {}: {}",
			plugin.name,
			pod.name
		);

		if let Some(version) = &pod.version {
			anyhow::ensure!(
				pod_requirement(version),
				"invalid CocoaPods requirement in plugin {}: {version}",
				plugin.name
			);
		}
	}

	Ok(())
}

/// A pod name is an identifier per `/`-separated subspec segment; the name
/// lands inside a generated Podfile's Ruby string, so it carries nothing
/// beyond `CocoaPods` itself allows.
fn pod_name(name: &str) -> bool {
	!name.is_empty()
		&& name.split('/').all(|segment| {
			let mut bytes = segment.bytes();
			bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
				&& bytes.all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
		})
}

/// A requirement is `CocoaPods` operators, digits, and separators, such as
/// `~> 12.0` or `>= 1.0, < 2.0`.
fn pod_requirement(version: &str) -> bool {
	!version.is_empty()
		&& version
			.bytes()
			.all(|byte| byte.is_ascii_digit() || b"~><=,. +".contains(&byte))
}

fn validate_android_paths(plugin: &Plugin) -> Result<()> {
	if let Some(path) = &plugin.android_type {
		anyhow::ensure!(type_path(path, "."), "invalid Kotlin plugin type");
	}

	anyhow::ensure!(
		plugin.android_source_dependencies.is_empty() || plugin.android_type.is_some(),
		"android-source-dependencies requires android-type"
	);

	for alias in &plugin.android_source_dependencies {
		anyhow::ensure!(
			identifier(alias, "_"),
			"invalid Android source dependency alias"
		);
	}

	for permission in plugin.android_permissions.iter().chain(
		plugin
			.background
			.iter()
			.flat_map(|background| &background.android_permissions),
	) {
		anyhow::ensure!(type_path(permission, "."), "invalid Android permission");
	}

	for action in plugin.android_query_actions.iter().chain(
		plugin
			.android_query_intents
			.iter()
			.map(|query| &query.action),
	) {
		anyhow::ensure!(
			action.contains('.') && type_path(action, "."),
			"invalid fully qualified Android query action"
		);
	}

	for provider in &plugin.android_file_providers {
		anyhow::ensure!(
			provider.class.contains('.') && type_path(&provider.class, "."),
			"invalid Android file provider class in plugin {}",
			plugin.name
		);
		anyhow::ensure!(
			provider.authority_suffix.split('.').all(|segment| {
				let mut bytes = segment.bytes();
				bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
					&& bytes.all(|byte| {
						byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
					})
			}),
			"invalid Android file provider authority suffix in plugin {}",
			plugin.name
		);
		let mut paths = provider.paths.bytes();
		anyhow::ensure!(
			paths.next().is_some_and(|byte| byte.is_ascii_lowercase())
				&& paths
					.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'),
			"invalid Android file provider paths resource in plugin {}",
			plugin.name
		);
	}

	for query in &plugin.android_query_intents {
		let mut bytes = query.scheme.bytes();
		anyhow::ensure!(
			bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
				&& bytes.all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte)),
			"invalid Android query URI scheme"
		);
	}

	Ok(())
}

/// Option names are the kebab-case keys of an options table, and features
/// Cargo feature names, which the build writes into a `--features` list.
fn validate_option_features(plugin: &Plugin) -> Result<()> {
	for option in &plugin.required_options {
		anyhow::ensure!(
			option_name(option),
			"invalid option name in plugin {}'s required-options: {option}",
			plugin.name
		);
	}

	for (option, feature) in &plugin.option_features {
		anyhow::ensure!(
			option_name(option),
			"invalid option name in plugin {}'s option-features: {option}",
			plugin.name
		);
		anyhow::ensure!(
			feature.starts_with(|character: char| character.is_ascii_alphanumeric())
				&& feature
					.bytes()
					.all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte)),
			"invalid Cargo feature in plugin {}'s option-features: {feature}",
			plugin.name
		);
	}

	Ok(())
}

fn option_name(option: &str) -> bool {
	!option.is_empty()
		&& option
			.bytes()
			.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn validate_frameworks(plugin: &Plugin) -> Result<()> {
	for framework in &plugin.apple_frameworks {
		anyhow::ensure!(
			identifier(framework, ""),
			"invalid Apple framework name in plugin {}: {framework}",
			plugin.name
		);
	}

	Ok(())
}

/// A foreground service type list is pipe-separated identifiers such as
/// `dataSync|health`, or the single `none` value on Android 14+.
fn foreground_service_type(value: &str) -> bool {
	!value.is_empty() && value.split('|').all(|segment| identifier(segment, ""))
}

fn validate_android_components(plugin: &Plugin) -> Result<()> {
	for service in &plugin.android_services {
		anyhow::ensure!(
			type_path(&service.name, "."),
			"invalid Android service type in plugin {}",
			plugin.name
		);
		anyhow::ensure!(
			foreground_service_type(&service.foreground_service_type),
			"invalid Android foreground service type in plugin {}: {}",
			plugin.name,
			service.foreground_service_type
		);
	}

	for receiver in &plugin.android_receivers {
		anyhow::ensure!(
			type_path(&receiver.name, "."),
			"invalid Android receiver type in plugin {}",
			plugin.name
		);

		for action in &receiver.actions {
			anyhow::ensure!(
				action.contains('.') && type_path(action, "."),
				"invalid fully qualified Android receiver action in plugin {}",
				plugin.name
			);
		}
	}

	Ok(())
}

/// A `UIBackgroundModes` value is a simple hyphenated identifier, and a
/// `BGTaskSchedulerPermittedIdentifiers` value is a reverse-DNS identifier.
fn background_mode(value: &str) -> bool {
	let mut bytes = value.bytes();
	bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
		&& bytes.all(|byte| byte.is_ascii_alphanumeric() || b"-".contains(&byte))
}

fn validate_apple_background(plugin: &Plugin) -> Result<()> {
	for mode in plugin.apple_background_modes.iter().chain(
		plugin
			.background
			.iter()
			.flat_map(|background| &background.apple_background_modes),
	) {
		anyhow::ensure!(
			background_mode(mode),
			"invalid Apple background mode in plugin {}: {mode}",
			plugin.name
		);
	}

	for identifier in &plugin.apple_bg_task_identifiers {
		anyhow::ensure!(
			identifier.contains('.') && type_path(identifier, "."),
			"invalid Apple background-task identifier in plugin {}: {identifier}",
			plugin.name
		);
	}

	Ok(())
}

/// A dotted name with at least two segments, such as a package, class,
/// action or entitlement.
fn qualified(value: &str, extra: &str) -> bool {
	value.contains('.') && value.split('.').all(|segment| identifier(segment, extra))
}

/// A theme reference: `@style/Name` or `@android:style/Name`, with dotted
/// names.
fn theme(value: &str) -> bool {
	["@style/", "@android:style/"].iter().any(|prefix| {
		value
			.strip_prefix(prefix)
			.is_some_and(|name| name.split('.').all(|segment| identifier(segment, "_")))
	})
}

fn validate_components(plugin: &Plugin) -> Result<()> {
	for key in &plugin.apple_entitlements {
		anyhow::ensure!(
			qualified(key, "_-"),
			"invalid Apple entitlement in plugin {}: {key}",
			plugin.name
		);
	}

	for package in &plugin.android_query_packages {
		anyhow::ensure!(
			qualified(package, "_"),
			"invalid Android query package in plugin {}: {package}",
			plugin.name
		);
	}

	for activity in &plugin.android_activities {
		validate_activity(activity).with_context(|| {
			format!(
				"Android activity {} in plugin {}",
				activity.name, plugin.name
			)
		})?;
	}

	Ok(())
}

fn validate_activity(activity: &AndroidActivity) -> Result<()> {
	let names = std::iter::once(&activity.name)
		.chain(&activity.target_activity)
		.chain(&activity.permission);

	for name in names.chain(
		activity
			.intent_filters
			.iter()
			.flat_map(|filter| filter.actions.iter().chain(&filter.categories)),
	) {
		anyhow::ensure!(qualified(name, "_"), "invalid fully qualified name: {name}");
	}

	anyhow::ensure!(
		activity.theme.as_deref().is_none_or(theme),
		"invalid theme: use @style/Name or @android:style/Name"
	);
	anyhow::ensure!(
		activity
			.intent_filters
			.iter()
			.all(|filter| !filter.actions.is_empty()),
		"an intent filter needs at least one action"
	);
	anyhow::ensure!(
		activity.target_activity.is_none() || activity.theme.is_none(),
		"an activity alias takes its theme from its target"
	);
	Ok(())
}

fn validate_usage_descriptions(plugin: &Plugin) -> Result<()> {
	for key in plugin.apple_usage_descriptions.iter().chain(
		plugin
			.background
			.iter()
			.flat_map(|background| &background.apple_usage_descriptions),
	) {
		anyhow::ensure!(
			key.starts_with("NS")
				&& key.ends_with("UsageDescription")
				&& key.len() > "NSUsageDescription".len()
				&& identifier(key, ""),
			"invalid Apple usage-description key in plugin {}: {key}",
			plugin.name
		);
	}

	Ok(())
}

/// Direct normal dependencies alone may supply runtime registration.
fn available_plugins(
	node: &Node,
	packages: &BTreeMap<&String, &Package>,
) -> Result<(BTreeMap<String, Plugin>, Option<PathBuf>)> {
	let mut available = BTreeMap::new();
	let mut bridge = None;

	for dependency in &node.deps {
		if !normal_dependency(dependency) {
			continue;
		}

		let package = packages
			.get(&dependency.pkg)
			.context("resolved dependency missing")?;

		if package.name == "leptoskit_bridge_ffi" {
			bridge = package.manifest_path.parent().map(Path::to_path_buf);
		}

		let Some(value) = package.metadata.pointer("/leptoskit/runtime") else {
			continue;
		};
		let mut plugin: Plugin = serde_json::from_value(value.clone())
			.with_context(|| format!("{} runtime metadata", package.name))?;

		validate_plugin(&plugin, &dependency.name)?;

		package
			.manifest_path
			.parent()
			.context("plugin directory missing")?
			.clone_into(&mut plugin.directory);
		plugin.crate_name.clone_from(&dependency.name);
		plugin.package_name.clone_from(&package.name);
		plugin.package_id.clone_from(&package.id);
		let name = plugin.name.clone();
		anyhow::ensure!(
			available.insert(name.clone(), plugin).is_none(),
			"duplicate runtime plugin {name}"
		);
	}

	Ok((available, bridge))
}

fn parse_support(
	package: &Package,
	declared: Option<&serde_json::Value>,
	android_requested: bool,
	names: &mut BTreeSet<String>,
	paths: &mut BTreeSet<PathBuf>,
	modules: &mut BTreeSet<String>,
) -> Result<NativeSupport> {
	anyhow::ensure!(
		package.metadata.pointer("/leptoskit/runtime").is_none(),
		"native support cannot also declare runtime registration"
	);
	let mut helper: NativeSupport = declared
		.cloned()
		.map(serde_json::from_value)
		.transpose()
		.with_context(|| format!("{} native-support metadata", package.name))?
		.unwrap_or_default();
	helper.android |= android_requested;
	anyhow::ensure!(
		helper.apple_module.is_some() || helper.android,
		"native support must declare a platform"
	);
	anyhow::ensure!(
		identifier(&package.name, "_-"),
		"invalid native support package name"
	);

	if let Some(module) = &helper.apple_module {
		anyhow::ensure!(
			identifier(module, "_"),
			"invalid native support Swift module"
		);
		anyhow::ensure!(
			modules.insert(module.clone()),
			"duplicate Swift module {module}"
		);
	}

	helper.directory = package
		.manifest_path
		.parent()
		.context("native support directory missing")?
		.to_path_buf();
	anyhow::ensure!(
		helper.directory.is_absolute()
			&& helper.directory.components().all(|component| {
				!matches!(
					component,
					std::path::Component::ParentDir | std::path::Component::CurDir
				)
			}),
		"native support directory must be an absolute normalized path"
	);
	anyhow::ensure!(
		paths.insert(helper.directory.clone()),
		"duplicate native package path"
	);
	anyhow::ensure!(
		names.insert(package.name.clone()),
		"duplicate native package name"
	);
	helper.package_name.clone_from(&package.name);
	Ok(helper)
}

fn register_selected_packages(
	plugins: &[Plugin],
	names: &mut BTreeSet<String>,
	paths: &mut BTreeSet<PathBuf>,
	modules: &mut BTreeSet<String>,
) -> Result<()> {
	for plugin in plugins {
		anyhow::ensure!(
			names.insert(plugin.package_name.clone()),
			"duplicate native package name"
		);
		anyhow::ensure!(
			paths.insert(plugin.directory.clone()),
			"duplicate native package path"
		);

		if let Some(module) = &plugin.apple_module {
			anyhow::ensure!(
				modules.insert(module.clone()),
				"duplicate Swift module {module}"
			);
		}
	}

	Ok(())
}
