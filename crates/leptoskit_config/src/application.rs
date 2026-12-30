//! Multiple build and deployment targets within one application root.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;

use crate::BuildConfig;
use crate::CodePushConfig;
use crate::ConfigError;
use crate::DbConfig;
use crate::LeptoskitConfig;
use crate::NativeConfig;
use crate::Platform;
use crate::PluginSpec;
use crate::RenderMode;
use crate::RouterConfig;
use crate::ServeConfig;
use crate::UpdaterConfig;
use crate::infra::InfraConfig;

/// Files copied for one frontend. Inputs never change the Cargo project root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct FrontendInputs {
	/// HTML and other web entry files copied to the output root.
	pub web: PathBuf,
	/// Public files copied to the output root.
	pub public: PathBuf,
	/// Assets copied beneath the output's `assets/` directory.
	pub assets: PathBuf,
}

impl Default for FrontendInputs {
	fn default() -> Self {
		Self {
			web: "web".into(),
			public: "public".into(),
			assets: "assets".into(),
		}
	}
}

impl FrontendInputs {
	/// Whether inputs use the traditional root directories.
	pub fn is_default(&self) -> bool {
		self == &Self::default()
	}
}

/// A UI package and its own routes, server, and public inputs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FrontendConfig {
	/// Workspace package producing the client library.
	pub package: String,
	/// Optional server package for this frontend.
	pub server_package: Option<String>,
	/// Browser rendering mode.
	#[serde(default)]
	pub render: RenderMode,
	/// Frontend-specific asset roots.
	#[serde(default)]
	pub inputs: FrontendInputs,
	/// Frontend-specific file routes.
	pub router: Option<RouterConfig>,
	/// Tooling plugins, in addition to application-wide plugins.
	#[serde(default)]
	pub plugins: Vec<PluginSpec>,
	/// Frontend-specific markup rules.
	pub lint: Option<crate::LintConfig>,
}

/// One named destination. Omitted sidecars mean no sidecars, including for
/// a public frontend in an application that also declares private services.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct TargetConfig {
	/// Destination platform.
	pub platform: Platform,
	/// Frontend key, or no frontend for a server-only target.
	pub frontend: Option<String>,
	/// Explicit build overrides; replaced as a unit when supplied.
	pub build: Option<BuildConfig>,
	/// Native configuration for this destination.
	pub native: Option<NativeConfig>,
	/// Replaces the entire application code push policy. Enabling it requires
	/// an internal iOS, Android, macOS, Linux, or Windows track, or a direct
	/// Android, macOS, Linux, or Windows track.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub codepush: Option<CodePushConfig>,
	/// Replaces the native desktop auto-updater configuration for this target.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub updater: Option<UpdaterConfig>,
	/// Listener settings for this destination.
	pub serve: Option<ServeConfig>,
	/// Database used by this target, independent of other targets.
	pub db: Option<DbConfig>,
	/// Infrastructure for this target's independent deployment.
	pub infra: Option<InfraConfig>,
	/// Keys in the application's existing `[services]` registry.
	pub services: Vec<String>,
	/// A declared destination that is not available yet. Selecting it fails
	/// before generating files or compiling anything, with this explanation.
	pub unavailable: Option<String>,
}

/// Native startup behavior. None of these modes needs a URL or web server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum NativeMode {
	/// Open the main window at launch.
	#[default]
	Window,
	/// Keep a status item or tray icon alive; create UI only when requested.
	MenuBar,
	/// Run in the background without opening an initial window or Dock icon.
	Background,
}

impl NativeMode {
	/// Whether the app opens a window at launch.
	pub fn is_default(&self) -> bool {
		*self == Self::Window
	}
}

fn invalid(message: impl Into<String>) -> ConfigError {
	ConfigError::InvalidApplication(message.into())
}

/// Parse only lint and target-selection fields so unrelated, unfinished
/// application settings do not prevent linting source during editing.
pub(crate) fn lint_config(
	raw: &str,
	path: &Path,
	requested: Option<&str>,
) -> Result<crate::LintConfig, ConfigError> {
	#[derive(Default, Deserialize)]
	#[serde(default)]
	struct App {
		default_target: Option<String>,
	}
	#[derive(Default, Deserialize)]
	#[serde(default)]
	struct Frontend {
		lint: Option<crate::LintConfig>,
	}
	#[derive(Default, Deserialize)]
	#[serde(default)]
	struct Target {
		frontend: Option<String>,
	}
	#[derive(Default, Deserialize)]
	#[serde(default)]
	struct CmsHint {
		enabled: Option<bool>,
		strict_keys: Option<bool>,
	}
	#[derive(Default, Deserialize)]
	#[serde(default)]
	struct Document {
		lint: crate::LintConfig,
		app: App,
		cms: Option<CmsHint>,
		frontends: BTreeMap<String, Frontend>,
		targets: BTreeMap<String, Target>,
	}
	let document: Document = toml::from_str(raw).map_err(|source| ConfigError::Parse {
		path: path.to_owned(),
		source,
	})?;
	let raw_table: toml::Table = toml::from_str(raw).unwrap_or_default();
	let explicit_cms_no_raw_key = raw_table
		.get("lint")
		.and_then(toml::Value::as_table)
		.and_then(|lint| lint.get("rules"))
		.and_then(toml::Value::as_table)
		.is_some_and(|rules| rules.contains_key("cms_no_raw_key"));
	let strict_cms_keys = document
		.cms
		.as_ref()
		.is_some_and(|cms| cms.enabled.unwrap_or(true) && cms.strict_keys.unwrap_or(true));
	let apply_cms_strict = |mut lint: crate::LintConfig| {
		if strict_cms_keys && !explicit_cms_no_raw_key {
			lint.rules.cms_no_raw_key = crate::LintLevel::Deny;
		}
		lint
	};
	let Some(name) = requested.or(document.app.default_target.as_deref()) else {
		return Ok(apply_cms_strict(document.lint));
	};
	let target = document
		.targets
		.get(name)
		.ok_or_else(|| invalid(format!("unknown target `{name}`")))?;
	let Some(name) = &target.frontend else {
		return Ok(apply_cms_strict(document.lint));
	};
	let frontend = document
		.frontends
		.get(name)
		.ok_or_else(|| invalid(format!("unknown frontend `{name}`")))?;
	Ok(apply_cms_strict(
		frontend.lint.clone().unwrap_or(document.lint),
	))
}

fn name_valid(name: &str) -> bool {
	!name.is_empty()
		&& name
			.bytes()
			.all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

impl LeptoskitConfig {
	/// Package that supplies this target's server binary.
	pub fn server_package(&self) -> &str {
		self.build
			.server_package
			.as_deref()
			.unwrap_or(&self.app.name)
	}

	/// Default output, isolated by target and flavor. An explicit `--out` still wins.
	///
	/// When a flavor is selected, the output sits under `.leptoskit/` so a
	/// flavor build never shares `dist/` with production.
	pub fn output_directory(&self, requested: &str) -> PathBuf {
		if requested != "dist" {
			return requested.into();
		}

		match (&self.selected_target, &self.selected_flavor) {
			(Some(target), Some(flavor)) => PathBuf::from(".leptoskit/targets")
				.join(target)
				.join("flavors")
				.join(&flavor.name)
				.join("dist"),
			(Some(target), None) => PathBuf::from("dist").join(target),
			(None, Some(flavor)) => PathBuf::from(".leptoskit/flavors")
				.join(&flavor.name)
				.join("dist"),
			(None, None) => PathBuf::from("dist"),
		}
	}

	/// Output for commands that redirect only for flavors: `dist` resolves to
	/// the flavor's output when a flavor is selected, and every other path is
	/// returned unchanged, including when only a target is selected.
	pub fn flavor_output_directory(&self, requested: &str) -> PathBuf {
		if self.selected_flavor.is_some() && requested == "dist" {
			self.output_directory(requested)
		} else {
			requested.into()
		}
	}

	/// Build records use the target and flavor identity while Cargo keeps one root.
	pub fn artifact_root(&self, root: &Path) -> PathBuf {
		match (&self.selected_target, &self.selected_flavor) {
			(Some(target), Some(flavor)) => root
				.join(".leptoskit/targets")
				.join(target)
				.join("flavors")
				.join(&flavor.name),
			(Some(target), None) => root.join(".leptoskit/targets").join(target),
			(None, Some(flavor)) => root.join(".leptoskit/flavors").join(&flavor.name),
			(None, None) => root.to_path_buf(),
		}
	}

	/// Resolves a named destination without moving the application root.
	///
	/// # Errors
	/// Rejects unknown, unavailable, or inconsistent targets.
	pub fn resolve_target(&self, requested: Option<&str>) -> Result<Self, ConfigError> {
		let Some(name) = requested.or(self.app.default_target.as_deref()) else {
			self.validate()?;

			return Ok(self.clone());
		};
		let target = self
			.targets
			.get(name)
			.ok_or_else(|| invalid(format!("unknown target `{name}`")))?;

		if let Some(reason) = &target.unavailable {
			return Err(invalid(format!("target `{name}` is unavailable: {reason}")));
		}

		self.validate()?;
		let config = self.project_target(name, target)?;

		config.validate()?;
		Ok(config)
	}

	fn project_target(&self, name: &str, target: &TargetConfig) -> Result<Self, ConfigError> {
		let mut config = self.clone();
		config.frontends.clear();
		config.targets.clear();
		config.app.default_target = None;
		config.selected_target = Some(name.into());

		if let Some(flavor) = &mut config.selected_flavor
			&& let Some(target_base) = self.target_base_package_ids.get(name)
		{
			flavor.base_package_id.clone_from(target_base);
		}

		config.app.default_platform = target.platform;
		config.app.platforms = vec![target.platform];
		config.publish = self.publish.for_platform(target.platform);

		config.db.clone_from(&target.db);
		config.infra.clone_from(&target.infra);

		if let Some(frontend) = &target.frontend {
			let frontend = self.frontends.get(frontend).ok_or_else(|| {
				invalid(format!(
					"targets.{name}.frontend names unknown frontend `{frontend}`"
				))
			})?;
			config.build.client_package = Some(frontend.package.clone());
			config
				.build
				.server_package
				.clone_from(&frontend.server_package);
			config.build.backend = Some(frontend.server_package.is_some());
			config.build.inputs.clone_from(&frontend.inputs);
			config.app.render = frontend.render;
			config.router.clone_from(&frontend.router);

			if let Some(lint) = &frontend.lint {
				config.lint.clone_from(lint);
			}

			config.plugins.extend(frontend.plugins.iter().cloned());
		} else {
			config.build.client_package = None;
			config.router = None;
		}

		if let Some(build) = &target.build {
			config.build.clone_from(build);
		}

		if let Some(native) = &target.native {
			config.native.clone_from(native);
		}

		if let Some(policy) = &target.codepush {
			let distribution = policy
				.native_track
				.as_ref()
				.map(|track| track.distribution.as_str());

			match (target.platform, distribution) {
				(_, None) if !policy.enabled => {}
				(
					Platform::Ios
					| Platform::Android
					| Platform::Macos
					| Platform::Linux
					| Platform::Windows,
					Some("internal"),
				)
				| (
					Platform::Android | Platform::Macos | Platform::Linux | Platform::Windows,
					Some("direct"),
				) => {}
				_ => {
					return Err(invalid(format!(
						"targets.{name}.codepush needs a native_track with distribution internal \
						 for iOS, Android, macOS, Linux, or Windows, or direct for Android, macOS, \
						 Linux, or Windows"
					)));
				}
			}

			config.codepush.clone_from(policy);
		}

		if let Some(updater) = &target.updater {
			config.updater.clone_from(updater);
		}

		if config.native.package_id.is_empty() {
			config.native.package_id = crate::default_package_id(&config.app.name);
		}

		if let Some(serve) = &target.serve {
			config.serve.clone_from(serve);
		}

		config.services = target
			.services
			.iter()
			.map(|service| {
				self.services
					.get(service)
					.cloned()
					.map(|value| (service.clone(), value))
					.ok_or_else(|| {
						invalid(format!(
							"targets.{name}.services names unknown service `{service}`"
						))
					})
			})
			.collect::<Result<BTreeMap<_, _>, _>>()?;
		Ok(config)
	}

	pub(crate) fn validate_application(&self) -> Result<(), ConfigError> {
		for (name, frontend) in &self.frontends {
			if !name_valid(name) || frontend.package.trim().is_empty() {
				return Err(invalid(format!(
					"frontends.{name} needs a valid name and package"
				)));
			}

			validate_inputs(&frontend.inputs)?;
		}

		validate_inputs(&self.build.inputs)?;

		if let Some(name) = &self.app.default_target
			&& !self.targets.contains_key(name)
		{
			return Err(invalid(format!(
				"app.default_target names unknown target `{name}`"
			)));
		}

		for (name, target) in &self.targets {
			if !name_valid(name) {
				return Err(invalid(format!("invalid target name `{name}`")));
			}

			if !self.app.platforms.contains(&target.platform) {
				return Err(invalid(format!(
					"targets.{name}.platform must be in app.platforms"
				)));
			}

			if target
				.services
				.iter()
				.collect::<std::collections::BTreeSet<_>>()
				.len() != target.services.len()
			{
				return Err(invalid(format!(
					"targets.{name}.services contains duplicates"
				)));
			}
			self.project_target(name, target)?.validate()?;
		}
		if matches!(
			self.native.mode,
			NativeMode::MenuBar | NativeMode::Background
		) && self.selected_target.is_some()
			&& !matches!(
				self.app.default_platform,
				Platform::Macos | Platform::Windows | Platform::Linux
			) {
			return Err(invalid(
				"native.mode = menu-bar or background requires a desktop target (macos, windows, \
				 or linux)",
			));
		}
		Ok(())
	}
}

fn validate_inputs(inputs: &FrontendInputs) -> Result<(), ConfigError> {
	for path in [&inputs.web, &inputs.public, &inputs.assets] {
		if !crate::is_inside_project(path) {
			return Err(invalid(format!(
				"frontend input `{}` must stay inside the project",
				path.display()
			)));
		}
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	const MOBILE: &str = r#"
		[app]
		name = "phone"
		platforms = ["ios", "android", "macos"]
		default_platform = "ios"
		[targets.store]
		platform = "ios"
		[targets.store.codepush]
		enabled = false
		[targets.legacy]
		platform = "ios"
		[targets.test]
		platform = "ios"
		[targets.test.codepush]
		enabled = true
		server = "https://internal.invalid"
		public_keys = ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"]
		[targets.test.codepush.native_track]
		distribution = "internal"
	"#;

	#[test]
	fn codepush_overrides_replace_the_whole_policy_and_stay_on_their_target() {
		let root = Path::new("/project");
		let config = LeptoskitConfig::from_toml(MOBILE, root).unwrap();
		assert_eq!(
			config.resolve_target(None).unwrap().codepush,
			CodePushConfig::default()
		);
		let mut config = LeptoskitConfig::from_toml(
			&format!(
				r#"{MOBILE}
			[codepush]
			enabled = true
			allow_http = true
			channel = "legacy"
			server = "https://legacy.invalid"
			public_keys = ["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"]
			mandatory = true
			staging_dir = "shared"
		"#
			),
			root,
		)
		.unwrap();
		config.app.default_target = Some("store".into());
		let internal = config.resolve_target(Some("test")).unwrap();
		assert!(internal.codepush.enabled);
		assert_eq!(internal.codepush.server, "https://internal.invalid");

		assert_eq!(internal.codepush.public_keys, ["a".repeat(64)]);
		assert_eq!(internal.codepush.channel, "production");
		assert!(!internal.codepush.allow_http && !internal.codepush.mandatory);
		assert_eq!(internal.codepush.staging_dir, "codepush");
		assert!(internal.resolve_target(Some("store")).is_err());
		let store = config.resolve_target(None).unwrap();
		assert_eq!(store.codepush, CodePushConfig::default());
		assert!(store.resolve_target(Some("test")).is_err());
		assert!(!store.to_toml_string().unwrap().contains("internal.invalid"));
		let legacy = config.resolve_target(Some("legacy")).unwrap();
		assert_eq!(legacy.codepush, config.codepush);
		assert!(legacy.codepush.native_track.is_none());
		assert_eq!(config.resolve_target(Some("test")).unwrap(), internal);
	}

	#[test]
	fn target_codepush_requires_explicit_opt_in_and_a_matching_track() {
		let parse = |raw: &str| LeptoskitConfig::from_toml(raw, Path::new("/project"));
		let disabled = parse(&MOBILE.replace("enabled = true", "")).unwrap();
		assert!(
			!disabled
				.resolve_target(Some("test"))
				.unwrap()
				.codepush
				.enabled
		);
		let no_track = MOBILE
			.split("[targets.test.codepush.native_track]")
			.next()
			.unwrap();
		assert!(parse(no_track).is_err());

		for distribution in ["app-store", "google-play", "direct", "Internal", ""] {
			assert!(parse(&MOBILE.replace("\"internal\"", &format!("{distribution:?}"))).is_err());
		}

		let mut config = parse(MOBILE).unwrap();

		// Desktop platforms support both internal and direct CodePush tracks.
		config.targets.get_mut("test").unwrap().platform = Platform::Macos;
		assert!(config.validate().is_ok());
		config
			.targets
			.get_mut("test")
			.unwrap()
			.codepush
			.as_mut()
			.unwrap()
			.native_track
			.as_mut()
			.unwrap()
			.distribution = "direct".into();
		assert!(config.validate().is_ok());
		// Non-native targets (like web) still cannot opt into CodePush tracks.
		config.app.platforms.push(Platform::Web);
		config.targets.get_mut("test").unwrap().platform = Platform::Web;
		assert!(config.validate().is_err());
		config.targets.get_mut("test").unwrap().platform = Platform::Android;
		assert!(config.validate().is_ok());
		config
			.targets
			.get_mut("test")
			.unwrap()
			.codepush
			.as_mut()
			.unwrap()
			.native_track
			.as_mut()
			.unwrap()
			.distribution = "internal".into();
		assert!(config.validate().is_ok());
		config
			.targets
			.get_mut("test")
			.unwrap()
			.codepush
			.as_mut()
			.unwrap()
			.native_track
			.as_mut()
			.unwrap()
			.distribution = "direct".into();
		assert!(config.validate().is_ok());

		for missing in ["server =", "public_keys ="] {
			let incomplete = MOBILE
				.lines()
				.filter(|line| !line.trim_start().starts_with(missing))
				.collect::<Vec<_>>()
				.join("\n");
			let with_root = format!(
				"{incomplete}\n[codepush]\nserver='https://root.invalid'\npublic_keys=['{}']",
				"b".repeat(64)
			);
			assert!(parse(&with_root).is_err());
		}
	}

	#[test]
	fn lint_selection_keeps_frontend_rules_and_exclusions_together() {
		let raw = r#"
            [app]
            default_target = "desktop"
            editing_an_unrelated_setting = true
            [lint]
            markup = "builder"
            exclude = ["crates/site/**"]
            [frontends.site.lint]
            markup = "view"
            clippy = false
            exclude = ["crates/product/**"]
            [frontends.site.lint.rules]
            component_attribute = "deny"
            [targets.landing]
            frontend = "site"
            [targets.desktop]
            [targets.relay]
        "#;
		let path = Path::new("leptoskit.toml");
		let landing = lint_config(raw, path, Some("landing")).unwrap();
		assert_eq!(landing.markup, crate::MarkupStyle::View);
		assert_eq!(landing.exclude, ["crates/product/**"]);
		assert!(!landing.clippy);
		assert_eq!(landing.rules.component_attribute, crate::LintLevel::Deny);
		let default_landing = raw.replace(
			"default_target = \"desktop\"",
			"default_target = \"landing\"",
		);

		assert_eq!(lint_config(&default_landing, path, None).unwrap(), landing);

		for target in [None, Some("desktop"), Some("relay")] {
			let lint = lint_config(raw, path, target).unwrap();
			assert_eq!(lint.markup, crate::MarkupStyle::Builder);
			assert_eq!(lint.exclude, ["crates/site/**"]);
		}

		assert!(lint_config(raw, path, Some("missing")).is_err());
		assert!(
			lint_config(
				&raw.replace("frontend = \"site\"", "frontend = \"missing\""),
				path,
				Some("landing")
			)
			.is_err()
		);
	}

	const CONFIG: &str = r#"
        [app]
        name = "quant"
        default_target = "landing"
        platforms = ["web", "server", "macos"]
        [frontends.landing]
        package = "landing_app"
        server_package = "landing_server"
        render = "ssr"
        [frontends.landing.inputs]
        assets = "assets/landing"
        [targets.landing]
        frontend = "landing"
        platform = "web"
        [targets.relay]
        platform = "server"
        [targets.relay.build]
        backend = true
        server_package = "relay"
    "#;

	#[test]
	fn target_selection_keeps_identity_and_isolates_frontend_and_server() {
		let root = Path::new("/project");
		let config = LeptoskitConfig::from_toml(CONFIG, root).unwrap();
		let landing = config.resolve_target(None).unwrap();
		let relay = config.resolve_target(Some("relay")).unwrap();
		assert_eq!(landing.app.name, "quant");
		assert_eq!(landing.server_package(), "landing_server");
		assert_eq!(landing.build.inputs.assets, Path::new("assets/landing"));
		assert_eq!(landing.output_directory("dist"), Path::new("dist/landing"));

		assert_eq!(landing.output_directory("custom"), Path::new("custom"));
		assert_eq!(landing.flavor_output_directory("dist"), Path::new("dist"));
		assert_eq!(
			landing.flavor_output_directory("custom"),
			Path::new("custom")
		);
		assert_eq!(relay.server_package(), "relay");
		assert!(relay.build.client_package.is_none());
		assert_ne!(landing.artifact_root(root), relay.artifact_root(root));
		assert!(landing.services.is_empty());
	}

	#[test]
	fn every_target_is_validated_even_when_not_selected() {
		for suffix in [
			"\n[targets.bad]\nfrontend='missing'",
			"\n[targets.bad]\nservices=['private']",
			"\n[targets.bad]\nservices=['x','x']",
		] {
			assert!(
				LeptoskitConfig::from_toml(&format!("{CONFIG}{suffix}"), Path::new("/project"))
					.is_err()
			);
		}
		assert!(
			LeptoskitConfig::from_toml(
				&CONFIG.replace("assets/landing", "../private"),
				Path::new("/project")
			)
			.is_err()
		);
	}

	#[test]
	fn unavailable_target_fails_before_build() {
		let config = LeptoskitConfig::from_toml(
			&format!("{CONFIG}\n[targets.future]\nunavailable='host not implemented'"),
			Path::new("/project"),
		)
		.unwrap();
		assert!(
			config
				.resolve_target(Some("future"))
				.unwrap_err()
				.to_string()
				.contains("host not implemented")
		);
		assert!(config.resolve_target(Some("missing")).is_err());
	}

	const PUBLISH_TARGETS: &str = r#"
[app]
name = "notes"
platforms = ["web", "android", "ios", "macos", "windows", "harmonyos", "extension"]

[native]
package_id = "com.example.notes"

[extension]
browsers = ["chromium", "firefox"]

[extension.popup]
route = "/popup"

[extension.firefox]
id = "notes@example.com"

[publish.play]
track = "internal"

[publish.solana]
cli_version = "1.0.1"

[publish.app_store]
app_id = "1234567890"
team_id = "ABCDE12345"

[publish.macos]
github_release = "example/notes"

[publish.mac_app_store]
app_id = "1234567890"
team_id = "ABCDE12345"
category = "public.app-category.productivity"

[publish.microsoft_store]
package = "msix"
identity_name = "Notes"
publisher = "CN=Example"
publisher_display_name = "Example"

[publish.appgallery]
app_id = "1234567890"

[publish.chrome]
item_id = "abcdefghijklmnopabcdefghijklmnop"
publisher_id = "publisher"

[publish.edge]
product_id = "product"

[publish.firefox]

[targets.web]
platform = "web"

[targets.android]
platform = "android"

[targets.ios]
platform = "ios"

[targets.macos]
platform = "macos"

[targets.windows]
platform = "windows"

[targets.harmonyos]
platform = "harmonyos"

[targets.extension]
platform = "extension"
"#;

	#[test]
	fn named_targets_project_only_their_publish_stores() {
		let config = LeptoskitConfig::from_toml(PUBLISH_TARGETS, Path::new("/project")).unwrap();
		assert_eq!(
			config.publish.stores(),
			[
				"chrome",
				"edge",
				"firefox",
				"app_store",
				"macos",
				"play",
				"solana"
			]
		);

		let web = config.resolve_target(Some("web")).unwrap();
		assert!(web.publish.is_empty());

		let android = config.resolve_target(Some("android")).unwrap();
		assert_eq!(android.publish.stores(), ["play", "solana"]);
		assert!(android.publish.app_store.is_none());

		let ios = config.resolve_target(Some("ios")).unwrap();
		assert_eq!(ios.publish.stores(), ["app_store"]);
		assert!(ios.publish.play.is_none());

		let macos = config.resolve_target(Some("macos")).unwrap();
		assert_eq!(macos.publish.stores(), ["macos"]);
		assert_eq!(macos.publish.preflight_only_stores(), ["mac_app_store"]);

		let windows = config.resolve_target(Some("windows")).unwrap();
		assert!(windows.publish.stores().is_empty());
		assert_eq!(windows.publish.preflight_only_stores(), ["microsoft_store"]);

		let harmonyos = config.resolve_target(Some("harmonyos")).unwrap();
		assert!(harmonyos.publish.stores().is_empty());
		assert_eq!(harmonyos.publish.preflight_only_stores(), ["appgallery"]);

		let extension = config.resolve_target(Some("extension")).unwrap();
		assert_eq!(extension.publish.stores(), ["chrome", "edge", "firefox"]);
		assert!(extension.publish.preflight_only_stores().is_empty());
		assert!(extension.publish.play.is_none());
	}

	const ROOT_STORES: &str = r#"
[app]
name = "notes"
platforms = ["web", "android", "ios"]

[native]
package_id = "com.example.notes"

[publish.app_store]
app_id = "1234567890"
team_id = "ABCDE12345"

[publish.play]
track = "internal"

[publish.solana]
cli_version = "1.0.1"

[targets.web]
platform = "web"
"#;

	#[test]
	fn root_validation_keeps_every_publish_store_error() {
		let config = LeptoskitConfig::from_toml(ROOT_STORES, Path::new("/project")).unwrap();
		assert_eq!(config.publish.stores(), ["app_store", "play", "solana"]);
		assert!(
			config
				.resolve_target(Some("web"))
				.unwrap()
				.publish
				.is_empty()
		);

		for (from, to, expected) in [
			(
				"track = \"internal\"",
				"track = \" \"",
				"publish.play.track can't be empty",
			),
			(
				"cli_version = \"1.0.1\"",
				"cli_version = \"latest\"",
				"plain semantic version",
			),
			(
				"team_id = \"ABCDE12345\"",
				"team_id = \"ABC\"",
				"10 capital letters",
			),
		] {
			let error =
				LeptoskitConfig::from_toml(&ROOT_STORES.replace(from, to), Path::new("/project"))
					.unwrap_err()
					.to_string();
			assert!(error.contains(expected), "{error}");
		}

		let incompatible = ROOT_STORES.replace(
			"platforms = [\"web\", \"android\", \"ios\"]",
			"platforms = [\"web\", \"ios\"]",
		);
		let error = LeptoskitConfig::from_toml(&incompatible, Path::new("/project"))
			.unwrap_err()
			.to_string();
		assert!(
			error.contains("publish.play needs `android` in app.platforms"),
			"{error}"
		);

		let raw: LeptoskitConfig = toml::from_str(&incompatible).unwrap();
		let error = raw.resolve_target(Some("web")).unwrap_err().to_string();
		assert!(
			error.contains("publish.play needs `android` in app.platforms"),
			"{error}"
		);
	}

	#[test]
	fn legacy_single_target_keeps_publish_stores() {
		let config = LeptoskitConfig::from_toml(
			r#"
[app]
name = "notes"
platforms = ["web", "android"]

[publish.play]

[publish.solana]
"#,
			Path::new("/project"),
		)
		.unwrap();
		let resolved = config.resolve_target(None).unwrap();
		assert_eq!(resolved.publish.stores(), ["play", "solana"]);
		assert!(resolved.selected_target.is_none());

		let error = LeptoskitConfig::from_toml(
			"[app]\nname = \"notes\"\nplatforms = [\"web\"]\n[publish.play]\n",
			Path::new("/project"),
		)
		.unwrap_err()
		.to_string();
		assert!(
			error.contains("publish.play needs `android` in app.platforms"),
			"{error}"
		);
	}
}
