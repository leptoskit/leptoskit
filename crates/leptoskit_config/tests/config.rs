//! Configuration loading tests.

use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use leptoskit_config::AttributeBraces;
use leptoskit_config::ClosingTags;
use leptoskit_config::ConfigError;
use leptoskit_config::FormatConfig;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::LintConfig;
use leptoskit_config::LintLevel;
use leptoskit_config::LogLevel;
use leptoskit_config::MarkupStyle;
use leptoskit_config::MissingPlugins;
use leptoskit_config::Optimize;
use leptoskit_config::Platform;
use leptoskit_config::RenderMode;
use leptoskit_config::default_package_id;

/// A unique scratch directory removed on drop.
struct Scratch {
	path: PathBuf,
}

impl Scratch {
	fn new(tag: &str) -> Self {
		static COUNTER: AtomicU64 = AtomicU64::new(0);
		let unique = COUNTER.fetch_add(1, Ordering::SeqCst);
		let path = std::env::temp_dir().join(format!(
			"leptoskit_config_test_{tag}_{}_{}",
			std::process::id(),
			unique
		));
		std::fs::create_dir_all(&path).expect("create scratch dir");
		Self { path }
	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.path);
	}
}

#[test]
fn parses_a_full_file() {
	let scratch = Scratch::new("full");
	std::fs::write(
		scratch.path.join("leptoskit.toml"),
		r#"
[app]
name = "counter"
version = "1.2.3"
default_platform = "native"

[serve]
port = 4200

[native]
package_id = "com.example.counter"

[codepush]
enabled = true
server = "https://cp.example.com"
channel = "staging"
public_keys = ["a0d1b6b0b6a5f6cbe4f0e2f6dbb2a1e7b0c3d8f9e1a2b3c4d5e6f708192a3b4c"]

[[plugins]]
name = "size_report"

[[plugins]]
name = "leptos_meta"
leptos = true
"#,
	)
	.expect("write config");
	let config = LeptoskitConfig::load_from(&scratch.path).expect("parse");
	assert_eq!(config.app.name, "counter");
	assert_eq!(config.app.version.to_string(), "1.2.3");
	assert_eq!(config.app.default_platform, Platform::Native);
	assert_eq!(config.serve.port, 4200);
	assert_eq!(config.native.package_id, "com.example.counter");
	assert!(config.codepush.enabled);
	assert_eq!(config.codepush.public_keys.len(), 1);

	assert_eq!(config.plugins.len(), 2);
	assert!(config.plugins[1].leptos);
}

#[test]
fn defaults_fill_from_the_directory() {
	let scratch = Scratch::new("defaults");
	std::fs::write(scratch.path.join("leptoskit.toml"), "").expect("write config");
	let config = LeptoskitConfig::load_from(&scratch.path).expect("parse");
	assert_eq!(
		config.app.name,
		scratch
			.path
			.file_name()
			.and_then(|name| name.to_str())
			.unwrap_or_default()
	);
	assert!(config.native.package_id.starts_with("com.leptoskit."));
	assert_eq!(config.app.default_platform, Platform::Web);
	assert_eq!(config.app.platforms, Platform::APPLICATION);
}

#[test]
fn platform_selection_rejects_disabled_defaults_duplicates_and_empty_lists() {
	let mut config = LeptoskitConfig::default();
	config.app.platforms = vec![Platform::Ios];
	assert!(matches!(
		config.validate(),
		Err(ConfigError::DisabledPlatform(Platform::Web))
	));
	config.app.default_platform = Platform::Ios;
	config.validate().unwrap();
	assert!(matches!(
		config.ensure_platform_enabled(Platform::Android),
		Err(ConfigError::DisabledPlatform(Platform::Android))
	));
	config.app.platforms.push(Platform::Ios);
	assert!(matches!(
		config.validate(),
		Err(ConfigError::DuplicatePlatform(Platform::Ios))
	));

	config.app.platforms.clear();
	assert!(matches!(config.validate(), Err(ConfigError::NoPlatforms)));
}

#[test]
fn concrete_platforms_round_trip_and_select_distinct_features() {
	for platform in Platform::APPLICATION.into_iter().chain([
		Platform::Harmonyos,
		Platform::Wearos,
		Platform::Watchos,
		Platform::Tui,
	]) {
		let name = platform.to_string();
		assert_eq!(name.parse::<Platform>().unwrap(), platform);
		assert_eq!(platform.feature(), Some(name.as_str()));
		assert_eq!(platform.is_native(), platform != Platform::Web);
	}
}

#[test]
fn watch_native_targets_round_trip() {
	for target in [
		leptoskit_config::NativeTarget::Wearos,
		leptoskit_config::NativeTarget::Watchos,
	] {
		let name = target.to_string();
		assert_eq!(
			name.parse::<leptoskit_config::NativeTarget>().unwrap(),
			target
		);
	}
}

#[test]
fn enabled_platforms_have_one_authoritative_list_in_new_configuration() {
	let mut config = LeptoskitConfig::default();
	let serialized = config.to_toml_string().unwrap();
	let document: toml::Value = toml::from_str(&serialized).unwrap();
	assert_eq!(
		document["app"]["platforms"],
		toml::Value::try_from(&config.app.platforms).unwrap()
	);
	assert!(document["native"].get("targets").is_none());
	config.native.targets = vec![leptoskit_config::NativeTarget::Harmonyos];
	let serialized = config.to_toml_string().unwrap();
	let restored: LeptoskitConfig = toml::from_str(&serialized).unwrap();

	assert_eq!(restored.native.targets, config.native.targets);
}

#[test]
fn native_plugin_options_roundtrip_and_require_an_explicit_grant() {
	let input = r#"
[native]
plugins = ["http"]
[native.plugin-options.http]
origins = ["https://api.example.com"]
"#;
	let config: LeptoskitConfig = toml::from_str(input).unwrap();
	config.validate().unwrap();
	assert_eq!(
		config.native.plugin_options["http"]["origins"]
			.as_array()
			.unwrap()[0]
			.as_str(),
		Some("https://api.example.com")
	);
	let roundtrip: LeptoskitConfig = toml::from_str(&config.to_toml_string().unwrap()).unwrap();
	assert_eq!(roundtrip, config);
	let mut unselected = config;
	unselected.native.plugins.clear();

	assert!(
		matches!(unselected.validate(), Err(ConfigError::UnselectedPluginOptions(name)) if name == "http")
	);
	assert!(toml::from_str::<LeptoskitConfig>("[native.plugin-options]\nhttp = \"all\"").is_err());
}

#[test]
fn missing_plugins_warn_by_default_and_can_stop_the_build() {
	let config: LeptoskitConfig = toml::from_str("").unwrap();
	assert_eq!(config.native.missing_plugins, MissingPlugins::Warn);
	assert!(
		!toml::to_string(&config)
			.unwrap()
			.contains("missing-plugins")
	);

	let config: LeptoskitConfig = toml::from_str("[native]\nmissing-plugins = \"error\"").unwrap();
	assert_eq!(config.native.missing_plugins, MissingPlugins::Error);
	assert!(
		toml::to_string(&config)
			.unwrap()
			.contains("missing-plugins = \"error\"")
	);
	assert!(toml::from_str::<LeptoskitConfig>("[native]\nmissing-plugins = \"ignore\"").is_err());
}

/// `aps-environment` is off by default — local-only notifications apps never
/// gain a push entitlement — and takes exactly Apple's two values, whose
/// names become the entitlement string verbatim.
#[test]
fn the_aps_environment_is_opt_in_and_names_apples_exact_strings() {
	let config: LeptoskitConfig = toml::from_str("").unwrap();
	assert_eq!(config.native.ios.aps_environment, None);
	assert!(
		!toml::to_string(&config)
			.unwrap()
			.contains("aps-environment")
	);

	for (name, environment) in [
		("development", leptoskit_config::ApsEnvironment::Development),
		("production", leptoskit_config::ApsEnvironment::Production),
	] {
		let config: LeptoskitConfig =
			toml::from_str(&format!("[native.ios]\naps-environment = \"{name}\"")).unwrap();
		assert_eq!(config.native.ios.aps_environment, Some(environment));
		assert_eq!(environment.as_str(), name);
		assert!(
			toml::to_string(&config)
				.unwrap()
				.contains(&format!("aps-environment = \"{name}\""))
		);
	}

	// Apple's key takes nothing else, so neither does the config.
	assert!(
		toml::from_str::<LeptoskitConfig>("[native.ios]\naps-environment = \"ad-hoc\"").is_err()
	);
	assert!(toml::from_str::<LeptoskitConfig>("[native.ios]\naps-environment = true").is_err());
}

/// The macOS switch mirrors the iOS one: off by default, Apple's exact two
/// strings, and serialized only when set so local-only apps generate
/// byte-identically.
#[test]
fn the_macos_aps_environment_is_opt_in_and_names_apples_exact_strings() {
	let config: LeptoskitConfig = toml::from_str("").unwrap();
	assert_eq!(config.native.macos.aps_environment, None);
	assert!(
		!toml::to_string(&config)
			.unwrap()
			.contains("aps-environment")
	);
	assert!(!toml::to_string(&config).unwrap().contains("[native.macos]"));

	for (name, environment) in [
		("development", leptoskit_config::ApsEnvironment::Development),
		("production", leptoskit_config::ApsEnvironment::Production),
	] {
		let config: LeptoskitConfig =
			toml::from_str(&format!("[native.macos]\naps-environment = \"{name}\"")).unwrap();
		assert_eq!(config.native.macos.aps_environment, Some(environment));
		assert_eq!(environment.as_str(), name);
		assert!(
			toml::to_string(&config)
				.unwrap()
				.contains(&format!("aps-environment = \"{name}\""))
		);
	}

	// Apple's key takes nothing else, so neither does the config.
	assert!(
		toml::from_str::<LeptoskitConfig>("[native.macos]\naps-environment = \"ad-hoc\"").is_err()
	);
	assert!(toml::from_str::<LeptoskitConfig>("[native.macos]\naps-environment = true").is_err());
}

/// `[native.android] push` is off by default — local-only notifications apps
/// never gain a Firebase dependency or a messaging service — and it is a
/// boolean with no other keys.
#[test]
fn the_android_push_switch_is_opt_in() {
	let config: LeptoskitConfig = toml::from_str("").unwrap();
	assert!(!config.native.android.push);
	assert!(!toml::to_string(&config).unwrap().contains("push = "));
	assert!(
		!toml::to_string(&config)
			.unwrap()
			.contains("[native.android]")
	);

	let config: LeptoskitConfig = toml::from_str("[native.android]\npush = true").unwrap();
	assert!(config.native.android.push);
	assert!(toml::to_string(&config).unwrap().contains("push = true"));

	let config: LeptoskitConfig = toml::from_str("[native.android]\npush = false").unwrap();
	assert!(!config.native.android.push);
	assert!(
		!toml::to_string(&config).unwrap().contains("push = "),
		"an explicit off matches the unset default byte for byte"
	);

	// The key takes nothing else, so neither does the config.
	assert!(toml::from_str::<LeptoskitConfig>("[native.android]\npush = \"yes\"").is_err());
	assert!(
		toml::from_str::<LeptoskitConfig>("[native.android]\naps-environment = \"development\"")
			.is_err()
	);
}

const FIREBASE: &str = "[native.android]\npush = true\n\n[native.android.firebase]\nproject-id = \
                        \"my-app-1a2b3\"\napp-id = \
                        \"1:123456789012:android:0a1b2c3d4e5f\"\napi-key = \"AIza-not_a_key\"\n";

/// The three values Firebase issues are the whole table, the sender comes
/// from the app id, and a flavor with its own package ID names its own app.
#[test]
fn the_android_firebase_settings_name_one_firebase_app() {
	let load = |raw: &str| LeptoskitConfig::from_toml_with_flavor(raw, Path::new("."), None);
	let config = load(FIREBASE).unwrap();
	let firebase = config.native.android.firebase.as_ref().unwrap();
	assert_eq!(firebase.project_id, "my-app-1a2b3");
	assert_eq!(firebase.sender_id(), Some("123456789012"));

	let written = toml::to_string(&config).unwrap();
	assert_eq!(
		load(&written).unwrap().native.android,
		config.native.android,
		"{written}"
	);

	let flavored = format!(
		"[app]\nname = \"demo\"\n\n[native]\npackage_id = \
		 \"com.example.demo\"\n\n{FIREBASE}\n[flavors.staging.native.android.firebase]\napp-id = \
		 \"1:123456789012:android:ffff\"\n"
	);
	let staging =
		LeptoskitConfig::from_toml_with_flavor(&flavored, Path::new("."), Some("staging")).unwrap();
	let firebase = staging.native.android.firebase.unwrap();
	assert_eq!(firebase.app_id, "1:123456789012:android:ffff");
	assert_eq!(firebase.project_id, "my-app-1a2b3");
}

/// A value Firebase never issues stops the build and names its key: a
/// wrong one would only show up later, as an app that never enrolls.
#[test]
fn the_android_firebase_settings_refuse_what_firebase_never_issues() {
	for (from, to, named) in [
		("my-app-1a2b3", "", "`project-id`"),
		("my-app-1a2b3", "my app", "`project-id`"),
		(":android:", ":ios:", "`app-id`"),
		("1:123456789012", "1:", "`app-id`"),
		("1:123456789012", "x:123456789012", "`app-id`"),
		("0a1b2c3d4e5f", "", "`app-id`"),
		("0a1b2c3d4e5f", "xyz", "`app-id`"),
		("0a1b2c3d4e5f", "0a1b:2c", "`app-id`"),
		("AIza-not_a_key", "", "`api-key`"),
		("AIza-not_a_key", "AAAA:server", "`api-key`"),
	] {
		let raw = FIREBASE.replacen(from, to, 1);
		let error = LeptoskitConfig::from_toml_with_flavor(&raw, Path::new("."), None)
			.unwrap_err()
			.to_string();
		assert!(error.contains(named), "{from} -> {to}: {error}");
	}

	let missing = FIREBASE.replacen("api-key = \"AIza-not_a_key\"\n", "", 1);
	assert!(toml::from_str::<LeptoskitConfig>(&missing).is_err());
}

#[test]
fn the_log_level_follows_the_build_unless_set() {
	let config: LeptoskitConfig = toml::from_str("").unwrap();
	assert_eq!(config.native.log_level, None);
	assert!(!toml::to_string(&config).unwrap().contains("log-level"));

	for level in [
		LogLevel::Off,
		LogLevel::Error,
		LogLevel::Warn,
		LogLevel::Info,
		LogLevel::Debug,
		LogLevel::Trace,
	] {
		let line = format!("log-level = \"{}\"", level.as_str());
		let config: LeptoskitConfig = toml::from_str(&format!("[native]\n{line}")).unwrap();
		assert_eq!(config.native.log_level, Some(level));
		assert!(toml::to_string(&config).unwrap().contains(&line));
		// The CLI hands the name to the runtime, which parses it with `log`.
		assert!(level.as_str().parse::<log::LevelFilter>().is_ok());
	}

	assert!(toml::from_str::<LeptoskitConfig>("[native]\nlog-level = \"verbose\"").is_err());
}

#[test]
fn experimental_rust_plugins_are_off_by_default_and_round_trip_when_enabled() {
	let config: LeptoskitConfig = toml::from_str("").unwrap();
	assert!(!config.native.experimental_rust_plugins);
	assert!(
		!toml::to_string(&config)
			.unwrap()
			.contains("experimental-rust-plugins")
	);

	let config: LeptoskitConfig =
		toml::from_str("[native]\nexperimental-rust-plugins = true").unwrap();
	assert!(config.native.experimental_rust_plugins);
	assert!(
		toml::to_string(&config)
			.unwrap()
			.contains("experimental-rust-plugins = true")
	);
}

#[test]
fn native_required_and_optional_capabilities_are_explicit_and_round_trip() {
	let input = r#"
[native]
plugins = ["http", "haptics"]
required-plugins = ["http"]
optional-plugins = ["haptics"]
required-capabilities = ["host.plugin.rust.async", "plugin.http"]
optional-capabilities = ["host.plugin.native.android"]
"#;
	let config: LeptoskitConfig = toml::from_str(input).unwrap();
	config.validate().unwrap();
	assert_eq!(config.native.required_plugins, ["http"]);
	assert_eq!(config.native.optional_plugins, ["haptics"]);
	let serialized = config.to_toml_string().unwrap();
	for key in [
		"required-plugins",
		"optional-plugins",
		"required-capabilities",
		"optional-capabilities",
	] {
		assert!(serialized.contains(&format!("{key} =")), "{serialized}");
	}
	let roundtrip: LeptoskitConfig = toml::from_str(&serialized).unwrap();

	assert_eq!(roundtrip, config);

	for (raw, message) in [
		(
			"[native]\nplugins = ['http']\nrequired-plugins = ['haptics']\n",
			"not granted",
		),
		(
			"[native]\nplugins = ['http']\nrequired-plugins = ['http', 'http']\n",
			"more than once",
		),
		(
			"[native]\nplugins = ['http']\nrequired-plugins = ['http']\noptional-plugins = \
			 ['http']\n",
			"both required and optional",
		),
		(
			"[native]\nrequired-capabilities = ['Host.Plugin']\n",
			"not a stable capability identifier",
		),
		(
			"[native]\nrequired-capabilities = ['plugin.http']\noptional-capabilities = \
			 ['plugin.http']\n",
			"both required and optional",
		),
	] {
		let config: LeptoskitConfig = toml::from_str(raw).unwrap();
		let error = config.validate().unwrap_err();
		assert!(
			matches!(&error, ConfigError::InvalidNativeRequirement(reason) if reason.contains(message)),
			"{raw}: {error}"
		);
	}
}

#[test]
fn unknown_fields_are_rejected() {
	let scratch = Scratch::new("unknown");
	std::fs::write(
		scratch.path.join("leptoskit.toml"),
		"[app]\nname = \"x\"\nnonexistent = true\n",
	)
	.expect("write config");
	let error = LeptoskitConfig::load_from(&scratch.path).unwrap_err();
	assert!(matches!(error, ConfigError::Parse { .. }), "got {error:?}");
}

#[test]
fn rpc_transports_name_json_and_wire() {
	let valid = LeptoskitConfig::from_toml(
		"[rpc]\ntransports = [\"json\"]\ndefault_transport = \"json\"\n",
		std::path::Path::new("notes"),
	)
	.expect("valid json");
	assert!(valid.rpc.serves_json());
	assert!(!valid.rpc.serves_wire());

	let both = LeptoskitConfig::from_toml(
		"[rpc]\ntransports = [\"json\", \"wire\"]\ndefault_transport = \"wire\"\n",
		std::path::Path::new("notes"),
	)
	.expect("valid json + wire");
	assert!(both.rpc.serves_json());
	assert!(both.rpc.serves_wire());

	for (raw, message) in [
		(
			"[rpc]\ntransports = []\n",
			"must list at least one transport",
		),
		(
			"[rpc]\ntransports = [\"json\", \"pod\"]\n",
			"unknown rpc transport `pod`",
		),
		(
			"[rpc]\ndefault_transport = \"pod\"\n",
			"unknown rpc.default_transport `pod`",
		),
		(
			"[rpc]\ntransports = [\"json\"]\ndefault_transport = \"wire\"\n",
			"must be one of rpc.transports",
		),
	] {
		let error = LeptoskitConfig::from_toml(raw, std::path::Path::new("notes")).unwrap_err();
		assert!(
			matches!(&error, ConfigError::InvalidRpcTransport(reason) if reason.contains(message)),
			"{raw}: {error}"
		);
	}
}

#[test]
fn missing_file_reports_read_error() {
	let scratch = Scratch::new("missing");
	let error = LeptoskitConfig::load_from(&scratch.path).unwrap_err();
	assert!(matches!(error, ConfigError::Read { .. }), "got {error:?}");
}

#[test]
fn round_trips_through_toml() {
	let scratch = Scratch::new("roundtrip");
	std::fs::write(
		scratch.path.join("leptoskit.toml"),
		"[app]\nname = \"counter\"\n",
	)
	.expect("write config");
	let config = LeptoskitConfig::load_from(&scratch.path).expect("parse");
	let serialized = config.to_toml_string().expect("serialize");
	let reparsed: LeptoskitConfig = toml::from_str(&serialized).expect("reparse");
	assert_eq!(config, reparsed);
}

fn load(tag: &str, toml: &str) -> Result<LeptoskitConfig, ConfigError> {
	let scratch = Scratch::new(tag);
	std::fs::write(scratch.path.join("leptoskit.toml"), toml).expect("write config");
	LeptoskitConfig::load_from(&scratch.path)
}

#[test]
fn default_package_ids_are_valid_on_ios_and_android() {
	assert_eq!(default_package_id("counter"), "com.leptoskit.counter");
	assert_eq!(default_package_id("my-app"), "com.leptoskit.myapp");
	assert_eq!(default_package_id("my.cool_App"), "com.leptoskit.mycoolapp");
	assert_eq!(default_package_id("1app"), "com.leptoskit.app1app");
	assert_eq!(default_package_id("---"), "com.leptoskit.app");
	assert_eq!(default_package_id(""), "com.leptoskit.app");
	assert_eq!(default_package_id("café"), "com.leptoskit.caf");
}

#[test]
fn derived_package_id_uses_the_app_name() {
	let config = load("derived_id", "[app]\nname = \"my-app\"\n").expect("load");
	assert_eq!(config.native.package_id, "com.leptoskit.myapp");
}

#[test]
fn enabled_codepush_requires_a_server() {
	let error = load("codepush_no_server", "[codepush]\nenabled = true\n").unwrap_err();
	assert!(
		matches!(error, ConfigError::CodePushServerMissing),
		"got {error:?}"
	);
	let error = load(
		"codepush_blank_server",
		"[codepush]\nenabled = true\nserver = \"  \"\n",
	)
	.unwrap_err();
	assert!(
		matches!(error, ConfigError::CodePushServerMissing),
		"got {error:?}"
	);
	assert!(load("codepush_disabled", "[codepush]\nenabled = false\n").is_ok());
}

#[test]
fn enabled_codepush_requires_valid_public_keys() {
	let server = "[codepush]\nenabled = true\nserver = \"https://cp.example.com\"\n";
	let error = load("codepush_no_keys", server).unwrap_err();
	assert!(
		matches!(error, ConfigError::CodePushPublicKeysMissing),
		"got {error:?}"
	);

	for invalid in ["abc", &"g".repeat(64), &"a".repeat(66)] {
		let error = load(
			"codepush_bad_key",
			&format!("{server}public_keys = [\"{invalid}\"]\n"),
		)
		.unwrap_err();
		assert!(
			matches!(&error, ConfigError::InvalidCodePushPublicKey(key) if key == invalid),
			"{invalid:?}: got {error:?}"
		);
	}

	let valid = "a".repeat(64);
	assert!(
		load(
			"codepush_keys",
			&format!("{server}public_keys = [\"{valid}\"]\n")
		)
		.is_ok()
	);
}

#[test]
fn codepush_provenance_policies_are_validated() {
	let approver = "b".repeat(64);
	let other = "c".repeat(64);
	let publisher = "a".repeat(64);
	let policy = |body: &str| {
		format!("[codepush]\npublic_keys = [\"{publisher}\"]\n\n[codepush.provenance]\n{body}")
	};
	let valid = policy(&format!(
		"repository = \"https://github.com/example/app\"\napprovers = [\"{approver}\", \
		 \"{other}\"]\nthreshold = 2\n"
	));
	let config = load("provenance", &valid).expect("valid policy");
	let provenance = config.codepush.provenance.expect("policy");
	assert_eq!(provenance.repository, "https://github.com/example/app");

	assert_eq!(provenance.approvers, [approver.clone(), other.clone()]);
	assert_eq!(provenance.threshold, 2);
	assert!(
		load("no_provenance", "[codepush]\n")
			.expect("load")
			.codepush
			.provenance
			.is_none()
	);

	for (what, body) in [
		(
			"not GitHub",
			format!(
				"repository = \"https://gitlab.com/example/app\"\napprovers = \
				 [\"{approver}\"]\nthreshold = 1\n"
			),
		),
		(
			"trailing slash",
			format!(
				"repository = \"https://github.com/example/app/\"\napprovers = \
				 [\"{approver}\"]\nthreshold = 1\n"
			),
		),
		(
			"credentials",
			format!(
				"repository = \"https://token@github.com/example/app\"\napprovers = \
				 [\"{approver}\"]\nthreshold = 1\n"
			),
		),
		(
			"no approvers",
			"repository = \"https://github.com/example/app\"\napprovers = []\nthreshold = 1\n"
				.to_owned(),
		),
		(
			"malformed approver",
			"repository = \"https://github.com/example/app\"\napprovers = [\"abc\"]\nthreshold = \
			 1\n"
			.to_owned(),
		),
		(
			"repeated approver",
			format!(
				"repository = \"https://github.com/example/app\"\napprovers = [\"{approver}\", \
				 \"{}\"]\nthreshold = 1\n",
				approver.to_uppercase()
			),
		),
		(
			"publisher as approver",
			format!(
				"repository = \"https://github.com/example/app\"\napprovers = \
				 [\"{publisher}\"]\nthreshold = 1\n"
			),
		),
		(
			"zero threshold",
			format!(
				"repository = \"https://github.com/example/app\"\napprovers = \
				 [\"{approver}\"]\nthreshold = 0\n"
			),
		),
		(
			"unreachable threshold",
			format!(
				"repository = \"https://github.com/example/app\"\napprovers = \
				 [\"{approver}\"]\nthreshold = 2\n"
			),
		),
	] {
		let error = load("bad_provenance", &policy(&body)).unwrap_err();
		assert!(
			matches!(error, ConfigError::InvalidCodePushProvenance(_)),
			"{what}: got {error:?}"
		);
	}

	// Every field is required: a policy that leaves one out is a typo.
	let error = load(
		"partial_provenance",
		&policy("repository = \"https://github.com/example/app\"\n"),
	)
	.unwrap_err();
	assert!(matches!(error, ConfigError::Parse { .. }), "got {error:?}");
}

#[test]
fn explicit_package_ids_are_validated() {
	for valid in ["com.example.counter", "com.Example.App2", "io.app"] {
		let toml = format!("[native]\npackage_id = \"{valid}\"\n");
		assert!(load("valid_id", &toml).is_ok(), "{valid}");
	}
	for invalid in [
		"counter",
		"com.my_app",
		"com.my-app",
		"com.1app",
		"com..app",
		"com.app.",
	] {
		let toml = format!("[native]\npackage_id = \"{invalid}\"\n");
		let error = load("invalid_id", &toml).unwrap_err();
		assert!(
			matches!(&error, ConfigError::InvalidPackageId { package_id, .. } if package_id == invalid),
			"{invalid}: got {error:?}"
		);
	}
}

#[test]
fn render_mode_defaults_to_csr_and_parses_every_mode() {
	assert_eq!(
		load("render-default", "").expect("parse").app.render,
		RenderMode::Csr
	);
	for (name, mode) in [
		("csr", RenderMode::Csr),
		("ssr", RenderMode::Ssr),
		("islands", RenderMode::Islands),
	] {
		let config = load("render", &format!("[app]\nrender = \"{name}\"\n")).expect("parse");
		assert_eq!(config.app.render, mode);
		assert_eq!(config.app.render.to_string(), name);
	}
	assert!(!RenderMode::Csr.renders_on_server());
	assert!(RenderMode::Ssr.renders_on_server());
	assert!(RenderMode::Islands.renders_on_server());
}

#[test]
fn unknown_render_modes_and_the_old_ssr_flags_are_rejected() {
	for toml in [
		"[app]\nrender = \"spa\"\n",
		"[app]\nssr = true\n",
		"[app]\nhydration = true\n",
	] {
		let error = load("render-bad", toml).unwrap_err();
		assert!(
			matches!(error, ConfigError::Parse { .. }),
			"{toml}: {error:?}"
		);
	}
}

#[test]
fn bundle_settings_default_to_fast_and_parse_smallest() {
	let defaults = load("bundle-default", "").expect("parse").bundle;
	assert_eq!(defaults.optimize, Optimize::Fast);
	assert!(defaults.wasm_opt && defaults.precompress);
	assert!(defaults.split);
	assert_eq!((defaults.cargo_profile, defaults.budget_kib), (None, None));

	let bundle = load(
		"bundle",
		"[bundle]\noptimize = \"smallest\"\ncargo_profile = \"wasm-release\"\nwasm_opt = \
		 false\nprecompress = false\nbudget_kib = 80\nsplit = false\n",
	)
	.expect("parse")
	.bundle;
	assert_eq!(bundle.optimize, Optimize::Smallest);
	assert_eq!(bundle.cargo_profile.as_deref(), Some("wasm-release"));
	assert!(!bundle.wasm_opt && !bundle.precompress);
	assert!(!bundle.split);
	assert_eq!(bundle.budget_kib, Some(80));

	assert_eq!(
		"smallest".parse::<Optimize>().expect("parse"),
		Optimize::Smallest
	);
	assert_eq!(Optimize::Fast.to_string(), "fast");
	assert!("tiny".parse::<Optimize>().is_err());
}

#[test]
fn bundle_settings_live_in_bundle_not_build() {
	for toml in [
		"[build]\nbudget_kib = 80\n",
		"[bundle]\noptimize = \"tiny\"\n",
	] {
		let error = load("bundle-bad", toml).unwrap_err();
		assert!(
			matches!(error, ConfigError::Parse { .. }),
			"{toml}: {error:?}"
		);
	}
}

#[test]
fn a_key_in_its_old_table_names_where_it_moved() {
	let error = load("moved", "[build]\nwasm_opt = false\n").unwrap_err();
	assert!(matches!(error, ConfigError::MovedKey { .. }), "{error:?}");
	let message = error.to_string();
	assert!(message.contains("build.wasm_opt"), "{message}");
	assert!(message.contains("bundle.wasm_opt"), "{message}");
	assert!(message.contains("[bundle]"), "{message}");
}

#[test]
fn the_router_is_off_until_its_table_appears() {
	let config = load("router_off", "[app]\nname = \"field\"\n").expect("load");
	assert_eq!(config.router, None);
	assert!(
		!config
			.to_toml_string()
			.expect("serialize")
			.contains("[router]"),
		"an absent router stays absent"
	);

	let config = load("router_on", "[router]\n").expect("load");
	let router = config.router.expect("an empty table turns the router on");
	assert_eq!(router.dir, PathBuf::from("src/routes"));
	assert_eq!(router.output(), PathBuf::from("src/routes.rs"));

	let config = load("router_dir", "[router]\ndir = \"client/src/pages\"\n").expect("load");
	assert_eq!(
		config.router.expect("router").output(),
		PathBuf::from("client/src/pages.rs")
	);
}

#[test]
fn the_router_dir_stays_inside_the_project() {
	for dir in [
		"",
		"/abs/routes",
		"../routes",
		"src/../routes",
		"./src/routes",
		"src/my-routes",
		"src/routes.v2",
	] {
		let error = load("router_bad_dir", &format!("[router]\ndir = \"{dir}\"\n")).unwrap_err();
		assert!(
			matches!(error, ConfigError::InvalidRouterDir(_)),
			"{dir:?}: got {error:?}"
		);
	}
	let error = load("router_unknown_key", "[router]\nout = \"src/routes.rs\"\n").unwrap_err();
	assert!(matches!(error, ConfigError::Parse { .. }), "got {error:?}");
}

#[test]
fn translations_are_off_until_their_table_appears() {
	let config = load("l10n_off", "[app]\nname = \"field\"\n").expect("load");
	assert_eq!(config.l10n, None);
	assert!(
		!config
			.to_toml_string()
			.expect("serialize")
			.contains("[l10n]"),
		"absent translations stay absent"
	);

	let config = load("l10n_on", "[l10n]\n").expect("load");
	let l10n = config.l10n.expect("an empty table turns translations on");
	assert_eq!(l10n.dir, PathBuf::from("locales"));
	assert_eq!(l10n.output, PathBuf::from("src/l10n.rs"));
	assert_eq!(l10n.template, "en");

	let config = load(
		"l10n_custom",
		"[l10n]\ndir = \"app/translations\"\noutput = \"app/src/messages.rs\"\ntemplate = \
		 \"pt-BR\"\n",
	)
	.expect("load");
	let l10n = config.l10n.expect("l10n");
	assert_eq!(l10n.dir, PathBuf::from("app/translations"));
	assert_eq!(l10n.output, PathBuf::from("app/src/messages.rs"));
	assert_eq!(l10n.template, "pt-BR");
}

#[test]
fn translation_paths_stay_inside_the_project() {
	for dir in [
		"",
		"/abs/locales",
		"../locales",
		"src/../locales",
		"./locales",
	] {
		let error = load("l10n_bad_dir", &format!("[l10n]\ndir = \"{dir}\"\n")).unwrap_err();
		assert!(
			matches!(error, ConfigError::InvalidL10nDir(_)),
			"{dir:?}: got {error:?}"
		);
	}
	for output in [
		"",
		"/abs/l10n.rs",
		"../l10n.rs",
		"src/l10n",
		"src/l10n.txt",
		"src/my-l10n.rs",
		"src/9l10n.rs",
	] {
		let error = load(
			"l10n_bad_output",
			&format!("[l10n]\noutput = \"{output}\"\n"),
		)
		.unwrap_err();
		assert!(
			matches!(error, ConfigError::InvalidL10nOutput(_)),
			"{output:?}: got {error:?}"
		);
	}

	for template in ["", "en_US", "pt-", "-", "en US"] {
		let error = load(
			"l10n_bad_template",
			&format!("[l10n]\ntemplate = \"{template}\"\n"),
		)
		.unwrap_err();
		assert!(
			matches!(error, ConfigError::InvalidL10nTemplate(_)),
			"{template:?}: got {error:?}"
		);
		assert!(error.to_string().contains("l10n.template"), "{error}");
	}

	let error = load("l10n_unknown_key", "[l10n]\nfallback = \"en\"\n").unwrap_err();
	assert!(matches!(error, ConfigError::Parse { .. }), "got {error:?}");
}

#[test]
fn format_table_is_optional_and_typed() {
	let config = load("format-default", "[app]\nname = \"demo\"\n").expect("parse");
	assert!(config.format.is_default());
	assert!(
		!config
			.to_toml_string()
			.expect("serialize")
			.contains("[format]"),
		"default formatter settings stay out of serialized configuration"
	);

	let config = load(
		"format-custom",
		"[format]\nmacros = [\"html\"]\nattribute_braces = \"always\"\nclosing_tags = \
		 \"explicit\"\nrustfmt_toolchain = \"stable\"\n",
	)
	.expect("parse");
	assert_eq!(config.format.macros, vec!["html".to_owned()]);
	assert_eq!(config.format.attribute_braces, AttributeBraces::Always);
	assert_eq!(config.format.closing_tags, ClosingTags::Explicit);
	assert_eq!(config.format.rustfmt_toolchain, "stable");

	let error = load("format-unknown", "[format]\nmax_width = 80\n").expect_err("rejects");
	assert!(matches!(error, ConfigError::Parse { .. }), "{error}");
}

#[test]
fn format_table_loads_without_the_rest_of_the_file() {
	let scratch = Scratch::new("format-only");
	let path = scratch.path.join("leptoskit.toml");
	std::fs::write(
		&path,
		"[codepush]\nenabled = true\n[format]\nclosing_tags = \"preserve\"\n",
	)
	.expect("write config");
	let format = FormatConfig::load_from_file(&path).expect("parse");
	assert_eq!(format.closing_tags, ClosingTags::Preserve);
	assert!(FormatConfig::load_from_file(&scratch.path.join("missing.toml")).is_err());
}

#[test]
fn lint_table_sets_markup_rules_and_exclusions() {
	let config = load("lint-defaults", "").expect("parse");
	assert_eq!(config.lint, LintConfig::default());
	assert_eq!(config.lint.markup, MarkupStyle::Builder);
	assert!(config.lint.clippy);
	assert!(
		!config
			.to_toml_string()
			.expect("serialize")
			.contains("[lint]"),
		"defaults stay out of the file"
	);

	let config = load(
		"lint-set",
		"[lint]\nmarkup = \"any\"\nclippy = false\nexclude = \
		 [\"tests/**\"]\n[lint.rules]\ncomponent_attribute = \"deny\"\nmarkup_style = \"allow\"\n",
	)
	.expect("parse");
	assert_eq!(config.lint.markup, MarkupStyle::Any);
	assert!(!config.lint.clippy);
	assert_eq!(config.lint.exclude, ["tests/**"]);
	assert_eq!(config.lint.rules.component_attribute, LintLevel::Deny);
	assert_eq!(config.lint.rules.markup_style, LintLevel::Allow);

	for invalid in [
		"[lint]\nmarkup = \"html\"\n",
		"[lint.rules]\nunknown_rule = \"warn\"\n",
		"[lint.rules]\nmarkup_style = \"error\"\n",
	] {
		let error = load("lint-invalid", invalid).expect_err("rejects");
		assert!(matches!(error, ConfigError::Parse { .. }), "{error}");
	}
}

#[test]
fn lint_table_loads_without_the_rest_of_the_file() {
	let scratch = Scratch::new("lint-only");
	let path = scratch.path.join("leptoskit.toml");
	std::fs::write(&path, "[app]\nname = 7\n[lint]\nmarkup = \"builder\"\n").expect("write config");
	let lint = LintConfig::load_from_file(&path).expect("parse");
	assert_eq!(lint.markup, MarkupStyle::Builder);
}

#[test]
fn explicit_contract_versions_must_match_the_supported_version() {
	assert_eq!(
		LeptoskitConfig::default().schema_version,
		leptoskit_config::SCHEMA_VERSION
	);
	assert!(load("current-version", "schema_version = 0\n").is_ok());

	for version in [1, 2] {
		let error = load(
			"unsupported-version",
			&format!("schema_version = {version}\n"),
		)
		.expect_err("unsupported version");

		assert!(matches!(error, ConfigError::SchemaVersion(found) if found == version));
	}
}

#[test]
fn rpc_targets_must_be_known() {
	let error = load(
		"rpc-bad-target",
		"[app]\nname = \"todos\"\n\n[[rpc.targets]]\nlanguage = \"cobol\"\n",
	)
	.expect_err("unknown target");
	assert!(
		matches!(error, ConfigError::UnknownRpcTarget(ref name) if name == "cobol"),
		"got {error}"
	);
}

#[test]
fn rpc_scaffolds_must_be_known() {
	let error = load(
		"rpc-bad-scaffold",
		"[app]\nname = \"todos\"\n\n[[rpc.targets]]\nlanguage = \"rust\"\nscaffold = \"maybe\"\n",
	)
	.expect_err("unknown scaffold");
	assert!(
		matches!(error, ConfigError::UnknownRpcScaffold(ref mode) if mode == "maybe"),
		"got {error}"
	);
	assert!(
		error
			.to_string()
			.contains("expected create, full, or files"),
		"got {error}"
	);
}

#[test]
fn the_database_table_turns_on_migrations() {
	let config = load("db_off", "").expect("load");
	assert!(config.db.is_none());

	let config = load("db_on", "[db]\n").expect("load");
	let db = config.db.expect("an empty table turns the database on");
	assert_eq!(db.dialect, leptoskit_config::DbDialect::Postgres);
	assert_eq!(db.migrations, PathBuf::from("migrations"));
	assert_eq!(db.url_env, "DATABASE_URL");
	assert_eq!(db.features, ["server"]);
	assert_eq!(db.dev_server, leptoskit_config::DbDevServer::Auto);
	assert_eq!(db.watch, leptoskit_config::DbWatch::Migrate);

	assert_eq!(
		db.package(&config.app),
		format!("{}_db", config.app.name.replace('-', "_"))
	);
	assert_eq!(db.dialect.as_str(), "postgres");

	for dialect in [
		leptoskit_config::DbDialect::Postgres,
		leptoskit_config::DbDialect::Sqlite,
	] {
		assert_eq!(
			dialect
				.to_string()
				.parse::<leptoskit_config::DbDialect>()
				.unwrap(),
			dialect
		);
	}
	assert_eq!(
		"mysql"
			.parse::<leptoskit_config::DbDialect>()
			.unwrap_err()
			.to_string(),
		"unknown database `mysql`; expected postgres or sqlite"
	);

	let config = load(
		"db_custom",
		"[db]\ndialect = \"sqlite\"\ncrate = \"store\"\nfeatures = [\"server\", \
		 \"sqlite\"]\nmigrations = \"db/migrations\"\nurl_env = \"STORE_URL\"\n",
	)
	.expect("load");
	let db = config.db.expect("db");
	assert_eq!(db.dialect.as_str(), "sqlite");
	assert_eq!(db.package(&config.app), "store");
	assert_eq!(db.features, ["server", "sqlite"]);
	assert_eq!(db.migrations, PathBuf::from("db/migrations"));
	assert_eq!(db.url_env, "STORE_URL");

	// The development database and the watch, which a new project leaves out
	// while they're the defaults.
	let config = load(
		"db_dev",
		"[db]
dev_server = \"embedded\"
watch = \"report\"
",
	)
	.expect("load");
	let db = config.db.as_ref().expect("db");
	assert_eq!(db.dev_server, leptoskit_config::DbDevServer::Embedded);
	assert_eq!(db.watch, leptoskit_config::DbWatch::Report);
	let written = config.to_toml_string().unwrap();
	assert!(written.contains("dev_server = \"embedded\""), "{written}");
	assert!(written.contains("watch = \"report\""), "{written}");
	let defaults = load(
		"db_dev_defaults",
		"[db]
",
	)
	.unwrap()
	.to_toml_string()
	.unwrap();

	assert!(!defaults.contains("dev_server") && !defaults.contains("watch"));

	for (setting, value) in [("dev_server", "docker"), ("watch", "sync")] {
		let error = load("db_bad_dev", &format!("[db]\n{setting} = \"{value}\"\n")).unwrap_err();
		assert!(format!("{error:?}").contains(value), "{error:?}");
	}
}

#[test]
fn push_mode_and_branch_databases_round_trip() {
	let pushed = load(
		"db_push",
		"[db]
watch = \"push\"
branch_databases = false
",
	)
	.expect("load");
	let db = pushed.db.as_ref().expect("db");
	assert_eq!(db.watch, leptoskit_config::DbWatch::Push);
	assert!(!db.branch_databases);
	let written = pushed.to_toml_string().unwrap();
	assert!(written.contains("branch_databases = false"), "{written}");

	let defaults = load("db_branch_defaults", "[db]\n").unwrap();
	assert!(defaults.db.as_ref().unwrap().branch_databases);
	assert!(
		!defaults
			.to_toml_string()
			.unwrap()
			.contains("branch_databases")
	);
}

#[test]
fn row_level_security_is_chosen_in_the_db_table() {
	let secured = load("db_rls", "[db]\npolicies = \"rls\"\n").expect("load");
	let db = secured.db.as_ref().expect("db");
	assert_eq!(db.policies, leptoskit_config::DbPolicies::Rls);
	assert_eq!(db.policies.as_str(), "rls");
	assert!(
		secured
			.to_toml_string()
			.unwrap()
			.contains("policies = \"rls\"")
	);

	let defaults = load("db_rls_defaults", "[db]\n").unwrap();
	let db = defaults.db.as_ref().unwrap();
	assert_eq!(db.policies, leptoskit_config::DbPolicies::Orm);
	assert_eq!(db.policies.as_str(), "orm");
	assert!(!defaults.to_toml_string().unwrap().contains("policies"));
	assert!(load("db_rls_bad", "[db]\npolicies = \"both\"\n").is_err());
}

#[test]
fn geopackage_metadata_is_chosen_in_the_db_geo_table() {
	let geopackage = load(
		"db_gpkg",
		"[db]\ndialect = \"sqlite\"\n\n[db.geo]\ngeopackage = true\n",
	)
	.expect("load");
	let db = geopackage.db.as_ref().expect("[db] is set");
	assert!(db.geo.geopackage);
	assert!(
		geopackage
			.to_toml_string()
			.unwrap()
			.contains("geopackage = true")
	);
	let defaults = load("db_gpkg_defaults", "[db]\n").unwrap();
	assert!(!defaults.db.as_ref().unwrap().geo.geopackage);
	assert!(!defaults.to_toml_string().unwrap().contains("geo"));
	assert!(load("db_gpkg_bad", "[db.geo]\nshapefile = true\n").is_err());
}

#[test]
fn the_exact_search_warning_is_set_in_the_db_vector_table() {
	let config = load(
		"db_vector",
		"[db]\ndialect = \"sqlite\"\n\n[db.vector]\nexact_search_rows = 5000\n",
	)
	.expect("load");
	let db = config.db.as_ref().expect("[db] is set");
	assert_eq!(db.vector.exact_search_rows, 5000);
	assert!(
		config
			.to_toml_string()
			.unwrap()
			.contains("exact_search_rows = 5000")
	);
	let defaults = load("db_embedding_defaults", "[db]\n").unwrap();
	assert_eq!(
		defaults.db.as_ref().unwrap().vector.exact_search_rows,
		100_000
	);
	assert!(!defaults.to_toml_string().unwrap().contains("vector"));
	assert!(load("db_vector_bad", "[db.vector]\nindex = \"hnsw\"\n").is_err());
}

#[test]
fn database_settings_are_checked() {
	for migrations in ["", "/abs/migrations", "../migrations"] {
		let error = load(
			"db_bad_migrations",
			&format!("[db]\nmigrations = \"{migrations}\"\n"),
		)
		.unwrap_err();
		assert!(
			matches!(error, ConfigError::InvalidDbMigrations(_)),
			"{migrations:?}: got {error:?}"
		);
	}

	for package in ["", "my app", "app::db"] {
		let error = load("db_bad_crate", &format!("[db]\ncrate = \"{package}\"\n")).unwrap_err();
		assert!(
			matches!(error, ConfigError::InvalidDbPackage(_)),
			"{package:?}: got {error:?}"
		);
	}

	let error = load("db_bad_env", "[db]\nurl_env = \"\"\n").unwrap_err();
	assert!(matches!(error, ConfigError::InvalidDbUrlEnv));
	assert!(error.to_string().contains("DATABASE_URL"));

	let error = load("db_bad_dialect", "[db]\ndialect = \"mysql\"\n").unwrap_err();
	assert!(format!("{error:?}").contains("mysql"), "{error:?}");
}

#[test]
fn the_auth_table_reads_where_requests_come_from_and_its_switches() {
	let auth = load("auth_edge", "[auth]\nlocation_headers = \"cloudflare\"\n")
		.expect("load")
		.auth
		.expect("auth");
	assert_eq!(
		auth.location_headers,
		Some(leptoskit_config::AuthLocationHeaders::Cloudflare)
	);
	let unknown = load(
		"auth_unknown_edge",
		"[auth]\nlocation_headers = \"akamai\"\n",
	);
	assert!(unknown.is_err(), "only known edges are read");

	assert!(auth.new_sign_in_email, "on unless turned off");
	assert!(auth.account_deletion, "on unless turned off");
	let quiet = load("auth_quiet", "[auth]\nnew_sign_in_email = false\n").expect("load");
	assert!(!quiet.auth.expect("auth").new_sign_in_email);
	let kept = load("auth_kept", "[auth]\naccount_deletion = false\n").expect("load");
	assert!(!kept.auth.expect("auth").account_deletion);
	assert!(auth.automatic_passkeys, "on unless turned off");
	let asked = load("auth_asked", "[auth]\nautomatic_passkeys = false\n").expect("load");

	assert!(!asked.auth.expect("auth").automatic_passkeys);
}

#[test]
fn the_auth_table_names_secrets_by_variable() {
	let config = load("auth_off", "").expect("load");
	assert!(config.auth.is_none());

	let config = load("auth_on", "[auth]\n").expect("load");
	let auth = config.auth.expect("an empty table turns sign-in on");
	assert_eq!(auth, leptoskit_config::AuthConfig::default());
	assert_eq!(auth.keys_env, "AUTH_ENCRYPTION_KEYS");
	assert_eq!(
		(auth.idle_days, auth.absolute_days, auth.access_minutes),
		(14, 90, 15)
	);

	let config = load(
		"auth_custom",
		"[auth]\napp_name = \"Notes\"\norigin = \"https://notes.example\"\nclient_ip_header = \
		 \"fly-client-ip\"\nidle_days = 7\nabsolute_days = 30\n\n[auth.mail]\nfrom = \"Notes \
		 <hi@notes.example>\"\nsmtp_url_env = \"SMTP_URL\"\n",
	)
	.expect("load");
	let auth = config.auth.expect("auth");
	assert_eq!(auth.app_name.as_deref(), Some("Notes"));
	assert_eq!(auth.mail.smtp_url_env.as_deref(), Some("SMTP_URL"));

	for origin in [
		"http://localhost:3000",
		"http://127.0.0.1",
		"https://notes.example/",
	] {
		load("auth_origin", &format!("[auth]\norigin = \"{origin}\"\n")).expect(origin);
	}

	let embedded =
		LeptoskitConfig::from_toml("[auth]\n", std::path::Path::new("notes")).expect("embedded");
	assert_eq!(embedded.app.name, "notes");
	assert!(embedded.auth.is_some());

	let providers = load(
		"auth_providers",
		"[auth]\nmfa = \"required\"\nrequired_for = [\"Admin\"]\n\n[auth.providers.google]\nclient_id_env \
		 = \"GOOGLE_CLIENT_ID\"\nclient_secret_env = \"GOOGLE_CLIENT_SECRET\"\n\n[auth.providers.\
		 apple]\nclient_id_env = \"A\"\nteam_id_env = \"T\"\nkey_id_env = \"K\"\nprivate_key_env = \
		 \"P\"\n\n[auth.providers.company]\nname = \"Company SSO\"\nissuer = \
		 \"https://sso.example\"\nclient_id_env = \"SSO_ID\"\n\n[auth.providers.microsoft]\
		 \nclient_id_env = \"M\"\nclient_secret_env = \"S\"\ntenant = \"consumers\"\n",
	)
	.expect("providers");
	let auth = providers.auth.expect("auth");
	assert_eq!(auth.mfa, leptoskit_config::AuthMfa::Required);
	assert_eq!(auth.required_for, ["Admin"]);
	assert_eq!(auth.providers.len(), 4);
	assert_eq!(auth.providers["company"].kind("company"), "oidc");
	assert_eq!(auth.providers["google"].kind("google"), "google");
	assert_eq!(
		auth.providers["google"].env_names(),
		[
			("client_id_env", "GOOGLE_CLIENT_ID"),
			("client_secret_env", "GOOGLE_CLIENT_SECRET")
		]
	);

	let webhook =
		"[auth.mail]\nwebhook_url_env = \"MAIL_URL\"\nwebhook_secret_env = \"MAIL_SECRET\"\n";
	load("auth_webhook", webhook).expect("a webhook with its secret");

	let solana = load(
		"auth_solana",
		"[auth]\n\n[auth.solana]\nsign_in = true\nchain_id = \"devnet\"\n",
	)
	.expect("solana");
	let auth = solana.auth.expect("auth");
	assert!(auth.solana.sign_in);
	assert_eq!(auth.solana.chain_id.as_deref(), Some("devnet"));

	let config = load("auth_idp_on", "[auth.idp]\n").expect("load");
	let idp = config
		.auth
		.expect("auth")
		.idp
		.expect("an empty table turns it on");
	assert_eq!(idp, leptoskit_config::AuthIdpConfig::default());
	assert_eq!(
		(
			idp.consent_page.as_str(),
			idp.device_page.as_str(),
			idp.access_minutes
		),
		("/consent", "/device", 10)
	);
	let config = load(
		"auth_idp_custom",
		"[auth.idp]\nissuer = \"https://notes.example\"\nconsent_page = \"/connect\"\nrsa_key_env \
		 = \"IDP_RSA_KEY\"\ndeveloper_portal = true\napps_per_person = 3\n",
	)
	.expect("load");
	let idp = config.auth.expect("auth").idp.expect("idp");
	assert_eq!(idp.rsa_key_env.as_deref(), Some("IDP_RSA_KEY"));
	assert!(idp.developer_portal);

	assert_eq!(idp.apps_per_person, 3);
}

#[test]
fn auth_settings_are_checked() {
	for (settings, message) in [
		(
			"origin = \"http://notes.example\"",
			"only localhost may use `http://`",
		),
		(
			"origin = \"https://notes.example/sign-in\"",
			"must be `https://` and a host",
		),
		("origin = \"https://\"", "must be `https://`"),
		("keys_env = \"\"", "keys_env"),
		("idle_days = 0", "idle_days"),
		("idle_days = 100", "idle_days"),
		("access_minutes = 0", "access_minutes"),
		("access_minutes = 61", "access_minutes"),
		("[auth.mail]\nsmtp_url_env = \"SMTP_URL\"", "from is needed"),
		(
			"[auth.mail]\nwebhook_url_env = \"URL\"",
			"webhook_secret_env is needed",
		),
		(
			"[auth.mail]\nfrom = \"a@b.c\"\nsmtp_url_env = \"A\"\nwebhook_url_env = \
			 \"B\"\nwebhook_secret_env = \"C\"",
			"not both",
		),
		(
			"[auth.mail]\nsmtp_url_env = \"\"",
			"must name environment variables",
		),
		("smtp_password = \"hunter2\"", "could not parse"),
		("mfa = \"sometimes\"", "could not parse"),
		("required_for = [\"\"]", "required_for"),
		(
			"[auth.providers.Google]\nclient_id_env = \"A\"",
			"lowercase letters",
		),
		(
			"[auth.providers.google]\nclient_id_env = \"A\"",
			"needs `client_secret_env`",
		),
		(
			"[auth.providers.github]\nclient_id_env = \"\"\nclient_secret_env = \"B\"",
			"must name environment variables",
		),
		(
			"[auth.providers.apple]\nclient_id_env = \"A\"",
			"needs `team_id_env`",
		),
		(
			"[auth.providers.sso]\nissuer = \"http://sso.example\"\nclient_id_env = \"A\"",
			"must be an `https://` URL",
		),
		(
			"[auth.providers.sso]\nissuer = \"https://sso.example\"",
			"needs `client_id_env`",
		),
		(
			"[auth.providers.x]\nkind = \"myspace\"",
			"isn't oidc, leptoskit, or a built-in provider: google, apple",
		),
		(
			"[auth.providers.slack]\nissuer = \"https://slack.example\"\nclient_id_env = \"A\"",
			"add kind = \"oidc\"",
		),
		(
			"[auth.providers.gitlab]\nissuer = \"http://gitlab.example\"\nclient_id_env = \"A\"",
			"must be an `https://` URL",
		),
		(
			"[auth.providers.facebook]\napi_version = \"26\"\nclient_id_env = \
			 \"A\"\nclient_secret_env = \"B\"",
			"a Graph API version",
		),
		(
			"[auth.providers.discord]\napi_version = \"v26.0\"",
			"only for facebook",
		),
		(
			"[auth.providers.github]\nclient_id_env = \"A\"\nclient_secret_env = \
			 \"B\"\nemail_trust = \"authoritative\"",
			"only for google and apple",
		),
		(
			"[auth.providers.github]\nclient_id_env = \"A\"\nclient_secret_env = \
			 \"B\"\nemail_trust = \"always\"",
			"could not parse",
		),
		(
			"[auth.providers.discord]\nclient_id_env = \"A\"",
			"needs `client_secret_env`",
		),
		(
			"[auth.providers.google]\nclient_id_env = \"A\"\nclient_secret = \"inline\"",
			"could not parse",
		),
		(
			"[auth.providers.google]\nclient_id_env = \"A\"\nclient_secret_env = \"B\"\nuserinfo = true",
			"userinfo is for OpenID Connect providers",
		),
		(
			"methods = [\"oidc:main\", \"email\", \"carrier-pigeon\"]\n\n[auth.providers.main]\nkind = \"oidc\"\nissuer = \"https://sso.example\"\nclient_id_env = \"A\"",
			"isn't a way to sign in",
		),
		(
			"methods = [\"oidc:other\"]\n\n[auth.providers.other]\nkind = \"google\"\nclient_id_env = \"A\"\nclient_secret_env = \"B\"",
			"is a `google` provider",
		),
		("methods = []", "at least one way to sign in"),
		("[auth.solana]\nchain_id = \"main net\"", "chain_id"),
		("[auth.solana]\nchain_id = \"\"", "chain_id"),
		("[auth.passwords]\nmin_length = 7", "min_length"),
		("[auth.passwords]\nmin_length = 65", "min_length"),
		("[auth.passwords]\nhibp = true", "could not parse"),
		("[auth.solana]\nrpc_url = \"https://x\"", "could not parse"),
		("[auth.idp]\nconsent_page = \"consent\"", "consent_page"),
		(
			"[auth.idp]\nsign_in_page = \"//evil.example\"",
			"sign_in_page",
		),
		("[auth.idp]\nrsa_key_env = \"\"", "rsa_key_env"),
		("[auth.idp]\naccess_minutes = 61", "access_minutes"),
		("[auth.idp]\nrefresh_days = 0", "refresh_days"),
		(
			"[auth.idp]\ndeveloper_portal = true\napps_per_person = 0",
			"apps_per_person",
		),
		("[auth.idp]\nrsa_key = \"-----BEGIN\"", "could not parse"),
		(
			"[auth.idp]\ndynamic_registration = true\nregistration_token_env = \"\"",
			"registration_token_env must name",
		),
		(
			"[auth.idp]\nregistration_token_env = \"IDP_REGISTRATION_TOKEN\"",
			"needs dynamic_registration",
		),
		(
			"[auth.idp]\nregistration_token = \"inline\"",
			"could not parse",
		),
	] {
		let error = load("auth_bad", &format!("[auth]\n{settings}\n")).unwrap_err();
		assert!(error.to_string().contains(message), "{settings}: {error}");
	}
}

#[test]
fn a_menu_bar_panel_is_checked() {
	let config = |native: &str| {
		LeptoskitConfig::from_toml(
			&format!("[app]\nname = \"counter\"\n\n[native]\n{native}"),
			std::path::Path::new("counter"),
		)
	};
	let loaded = config("mode = \"menu-bar\"\n[native.panel]\nsymbol = \"circle.fill\"").unwrap();
	let panel = loaded.native.panel.expect("the table turns the panel on");
	assert_eq!((panel.width, panel.height), (360, 480));
	assert_eq!(panel.symbol.as_deref(), Some("circle.fill"));
	assert!(
		config("mode = \"menu-bar\"")
			.unwrap()
			.native
			.panel
			.is_none()
	);

	for (native, reason) in [
		("[native.panel]", "menu-bar"),
		(
			"mode = \"menu-bar\"\n[native.panel]\nwidth = 40",
			"120 to 2000",
		),
		(
			"mode = \"menu-bar\"\n[native.panel]\nheight = 4000",
			"120 to 2000",
		),
		(
			"mode = \"menu-bar\"\n[native.panel]\nsymbol = \"\\\"; exit(0)\"",
			"SF Symbol",
		),
		(
			"mode = \"menu-bar\"\n[native.panel]\nsymbol = \"\"",
			"SF Symbol",
		),
	] {
		let error = config(native).unwrap_err();
		assert!(matches!(error, ConfigError::InvalidPanel(_)), "{error}");
		assert!(error.to_string().contains(reason), "{native}: {error}");
	}
}

#[test]
fn native_app_associations_are_checked() {
	let config = |native: &str| {
		LeptoskitConfig::from_toml(
			&format!("[app]\nname = \"counter\"\n\n[native]\n{native}"),
			std::path::Path::new("counter"),
		)
	};
	let fingerprint = "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:\
	                   CD:EF:01:23:45:67:89";
	let loaded = config(&format!(
		"apple_team_id = \"ABCDE12345\"\nandroid_certificates = [\"{fingerprint}\", \"{}\"]",
		fingerprint.replace(':', "").to_lowercase()
	))
	.expect("a team ID and fingerprints load");
	assert_eq!(loaded.native.apple_team_id.as_deref(), Some("ABCDE12345"));
	let digests = loaded.native.android_certificate_digests();
	assert_eq!(digests.len(), 2);
	assert_eq!(digests[0], digests[1]);
	assert_eq!(digests[0][..4], [0xAB, 0xCD, 0xEF, 0x01]);

	for team in ["abcde12345", "ABCDE1234", "ABCDE-2345"] {
		let error = config(&format!("apple_team_id = \"{team}\"")).unwrap_err();
		assert!(
			matches!(error, ConfigError::InvalidAppleTeamId(ref found) if found == team),
			"{error}"
		);
	}

	for certificate in ["AB:CD", "zz", &"A".repeat(66)] {
		let error = config(&format!("android_certificates = [\"{certificate}\"]")).unwrap_err();
		assert!(
			matches!(error, ConfigError::InvalidAndroidCertificate(ref found) if found == certificate),
			"{error}"
		);
		assert!(error.to_string().contains("keytool"));
	}
}

#[test]
fn built_in_providers_take_their_kind_from_their_id() {
	let provider = leptoskit_config::AuthProviderConfig::default();
	assert_eq!(provider.kind("x"), "x");
	assert_eq!(provider.kind("tiktok"), "tiktok");
	assert_eq!(provider.kind("myspace"), "oidc");
	assert!(!provider.store_tokens, "off unless asked for");
	let config = load(
		"auth_store_tokens",
		"[auth.providers.github]\nclient_id_env = \"A\"\nclient_secret_env = \"B\"\nstore_tokens \
		 = true\n",
	)
	.expect("store_tokens");
	assert!(config.auth.expect("auth").providers["github"].store_tokens);
}

#[test]
fn another_leptoskit_app_is_named_by_its_issuer_alone() {
	let config = load(
		"auth_leptoskit_provider",
		"[auth.providers.notes]\nkind = \"leptoskit\"\nissuer = \"https://notes.example\"\nname = \
		 \"Notes\"\nuserinfo = true\n\n[auth.providers.dev]\nkind = \"leptoskit\"\nissuer = \
		 \"http://localhost:3000\"\n",
	)
	.expect("an issuer is all it takes");
	let auth = config.auth.expect("auth");
	assert_eq!(auth.providers["notes"].kind("notes"), "leptoskit");
	assert!(auth.providers["notes"].env_names().is_empty(), "no secrets");
	assert_eq!(auth.providers["dev"].kind("dev"), "leptoskit");

	for (settings, message) in [
		(
			"[auth.providers.notes]\nkind = \"leptoskit\"",
			"must be the other app's `https://` address",
		),
		(
			"[auth.providers.notes]\nkind = \"leptoskit\"\nissuer = \"http://notes.example\"",
			"must be the other app's `https://` address",
		),
		(
			"[auth.providers.notes]\nkind = \"leptoskit\"\nissuer = \
			 \"https://notes.example\"\nclient_id_env = \"A\"",
			"needs no `client_id_env`",
		),
	] {
		let error = load("auth_bad_leptoskit", &format!("[auth]\n{settings}\n")).unwrap_err();
		assert!(error.to_string().contains(message), "{settings}: {error}");
	}
}

#[test]
fn a_provider_says_which_of_its_addresses_count() {
	assert_eq!(
		leptoskit_config::AuthProviderConfig::default().email_trust,
		None,
		"each provider's own default"
	);
	let config = load(
		"auth_email_trust",
		"[auth.providers.github]\nclient_id_env = \"A\"\nclient_secret_env = \
		 \"B\"\nemail_trust = \"verified\"\n\n[auth.providers.google]\nclient_id_env = \
		 \"C\"\nclient_secret_env = \"D\"\nemail_trust = \"authoritative\"\n",
	)
	.expect("email_trust");
	let providers = config.auth.expect("auth").providers;
	assert_eq!(
		providers["github"].email_trust,
		Some(leptoskit_config::AuthEmailTrust::Verified)
	);
	assert_eq!(
		providers["google"].email_trust,
		Some(leptoskit_config::AuthEmailTrust::Authoritative)
	);
}

#[test]
fn passwords_are_off_unless_turned_on() {
	let config = load("auth_no_passwords", "[auth]\n").expect("load");
	let passwords = config.auth.expect("auth").passwords;
	assert!(!passwords.enabled);
	assert!(!passwords.breach_check);
	assert_eq!(passwords.min_length, 15);
	let config = load(
		"auth_passwords",
		"[auth.passwords]\nenabled = true\nmin_length = 8\nbreach_check = true\n",
	)
	.expect("load");
	let passwords = config.auth.expect("auth").passwords;
	assert!(passwords.enabled && passwords.breach_check);

	assert_eq!(passwords.min_length, 8);
}

#[test]
fn a_bot_check_is_off_unless_set_up() {
	let config = load("auth_no_human_check", "[auth]\n").expect("load");
	assert_eq!(config.auth.expect("auth").human_check, None);
	let config = load(
		"auth_turnstile",
		"[auth.human_check]\nkind = \"turnstile\"\nsite_key = \"0x4AAAAAAA\"\n",
	)
	.expect("load");
	let check = config.auth.expect("auth").human_check.expect("human_check");
	assert_eq!(check.kind, leptoskit_config::AuthHumanCheckKind::Turnstile);
	assert_eq!(check.site_key, "0x4AAAAAAA");
	assert_eq!(check.secret_env, "TURNSTILE_SECRET_KEY");
	assert!(!check.native_apps);

	let config = load(
		"auth_addresses",
		"[auth.addresses]\nallow = [\"example.com\", \"*.example.org\", \"ada@gmail.com\"]\nblock_disposable = true\n",
	)
	.expect("load");
	let auth = config.auth.expect("auth");
	assert_eq!(
		auth.operator_roles,
		["admin"],
		"admins are operators by default"
	);
	let addresses = auth.addresses;
	assert_eq!(addresses.allow.len(), 3);
	assert!(addresses.block_disposable && !addresses.block_subaddresses);

	let config = load(
		"auth_operators",
		"[auth]\noperator_roles = [\"support\", \"admin\"]\n",
	)
	.expect("load");
	assert_eq!(
		config.auth.expect("auth").operator_roles,
		["support", "admin"]
	);

	let config = load("auth_no_organizations", "[auth]\n").expect("load");
	assert_eq!(config.auth.expect("auth").organizations, None);
	let config = load(
		"auth_organizations",
		"[auth.organizations]\ninvitation_days = 3\n[auth.organizations.roles]\nbilling = \
		 [\"billing:manage\"]\n",
	)
	.expect("load");
	let organizations = config
		.auth
		.expect("auth")
		.organizations
		.expect("organizations");
	assert!(organizations.self_serve);
	assert_eq!(organizations.max_owned, 10);
	assert_eq!(organizations.invitation_days, 3);
	assert_eq!(organizations.invitation_page, "/join");

	assert_eq!(organizations.setup_page, "/setup");
	assert_eq!(organizations.default_role, "member");
	assert_eq!(organizations.roles["billing"], ["billing:manage"]);

	for (settings, message) in [
		(
			"[auth.organizations]\ninvitation_days = 0",
			"invitation_days",
		),
		(
			"[auth.organizations]\ninvitation_page = \"join\"",
			"invitation_page",
		),
		(
			"[auth.organizations]\ndefault_role = \"billing\"",
			"default_role `billing`",
		),
		("[auth.organizations]\nsetup_page = \"setup\"", "setup_page"),
		(
			"[auth.organizations.roles]\nowner = [\"a:b\"]",
			"can't name `owner`",
		),
		(
			"[auth.organizations.roles]\nsetup = [\"a:b\"]",
			"can't name `setup`",
		),
		(
			"[auth.addresses]\nallow = [\"example\"]",
			"auth.addresses entry `example`",
		),
		(
			"[auth.addresses]\nblock = [\"@example.com\"]",
			"auth.addresses entry",
		),
		(
			"[auth.addresses]\nblock = [\"*.*.example.com\"]",
			"auth.addresses entry",
		),
		("[auth.addresses]\ndisposable = true", "could not parse"),
		(
			"[auth.human_check]\nkind = \"turnstile\"\nsite_key = \" \"",
			"site_key",
		),
		(
			"[auth.human_check]\nkind = \"turnstile\"\nsite_key = \"k\"\nsecret_env = \"\"",
			"secret_env",
		),
		(
			"[auth.human_check]\nkind = \"recaptcha\"\nsite_key = \"k\"",
			"could not parse",
		),
		("operator_roles = [\" \"]", "auth.operator_roles"),
	] {
		let error = load("auth_bad_human_check", &format!("[auth]\n{settings}\n")).unwrap_err();
		assert!(error.to_string().contains(message), "{settings}: {error}");
	}
}

#[test]
fn theme_colors_and_lengths_parse_and_validate() {
	let config = load(
		"theme_ok",
		r##"
[theme.colors]
brand = "#3b82f6"
ink = "black"

[theme.lengths]
gap = "1rem"
pad = "16px"
"##,
	)
	.expect("theme");
	let theme = config.theme.expect("theme table");
	assert_eq!(theme.colors["brand"], "#3b82f6");
	assert_eq!(theme.lengths["gap"], "1rem");
}

#[test]
fn theme_rejects_bad_colors_and_lengths() {
	let error = load(
		"theme_bad_color",
		"[theme.colors]\nbrand = \"not-a-color\"\n",
	)
	.expect_err("bad color");
	assert!(matches!(error, ConfigError::InvalidTheme(_)), "{error}");
	assert!(error.to_string().contains("hex"));

	let error =
		load("theme_bad_length", "[theme.lengths]\ngap = \"1em\"\n").expect_err("bad length");
	assert!(matches!(error, ConfigError::InvalidTheme(_)), "{error}");
	assert!(error.to_string().contains("px"));
}

#[test]
fn theme_fonts_declare_families_by_custom_property() {
	let config = load(
		"theme_fonts",
		r#"
[theme.fonts.hand]
family = "Skribble Noto Sketch"
faces = [
  { file = "fonts/Sketch-Regular.ttf" },
  { file = "fonts/Sketch-Black.otf", weight = 900 },
  { file = "fonts/Sketch-Italic.ttf", style = "italic" },
]

[theme.fonts.--display]
faces = [{ file = "fonts/Recursive.ttf", weight = [300, 1000] }]
"#,
	)
	.expect("fonts");
	let theme = config.theme.expect("theme table");
	let hand = &theme.fonts["hand"];

	assert_eq!(hand.family.as_deref(), Some("Skribble Noto Sketch"));
	assert_eq!(hand.faces.len(), 3);
	assert_eq!(hand.faces[0].weight.range(), [400, 400]);
	assert_eq!(hand.faces[0].format(), Some("truetype"));
	assert_eq!(hand.faces[1].weight.range(), [900, 900]);
	assert_eq!(hand.faces[1].format(), Some("opentype"));
	assert_eq!(
		hand.faces[2].style,
		leptoskit_config::FontStyleConfig::Italic
	);

	let display = &theme.fonts["--display"];

	assert_eq!(display.family, None);
	assert_eq!(display.faces[0].weight.range(), [300, 1000]);
	assert_eq!(
		leptoskit_config::ThemeConfig::property_name("--display"),
		"display"
	);
	assert!(!theme.is_empty());
}

#[test]
fn theme_fonts_reject_what_no_platform_can_load() {
	let cases = [
		("faces = []", "at least one face"),
		(r#"faces = [{ file = "fonts/Body.woff2" }]"#, "WOFF2"),
		(
			r#"faces = [{ file = "../Body.ttf" }]"#,
			"inside the assets folder",
		),
		(
			r#"faces = [{ file = "/fonts/Body.ttf" }]"#,
			"inside the assets folder",
		),
		(
			r#"faces = [{ file = "fonts//Body.ttf" }]"#,
			"inside the assets folder",
		),
		(
			r#"faces = [{ file = "Body.ttf", weight = 0 }]"#,
			"from 1 to 1000",
		),
		(
			r#"faces = [{ file = "Body.ttf", weight = 1001 }]"#,
			"from 1 to 1000",
		),
		(
			r#"faces = [{ file = "Body.ttf", weight = [700, 300] }]"#,
			"[700, 300]",
		),
		(
			"family = \"Bad\\\"Name\"\nfaces = [{ file = \"Body.ttf\" }]",
			"may not contain quotes",
		),
		(
			"family = \"\"\nfaces = [{ file = \"Body.ttf\" }]",
			"1 to 128",
		),
	];

	for (index, (table, expected)) in cases.into_iter().enumerate() {
		let error = load(
			&format!("theme_font_bad_{index}"),
			&format!("[theme.fonts.hand]\n{table}\n"),
		)
		.expect_err(table);

		assert!(matches!(error, ConfigError::InvalidTheme(_)), "{error}");
		assert!(error.to_string().contains("fonts.hand"), "{error}");
		assert!(error.to_string().contains(expected), "{table}: {error}");
	}

	let error = load(
		"theme_font_style",
		"[theme.fonts.hand]\nfaces = [{ file = \"Body.ttf\", style = \"oblique\" }]\n",
	)
	.expect_err("oblique");
	let ConfigError::Parse { source, .. } = error else {
		panic!("expected a parse error, found {error}");
	};
	assert!(source.to_string().contains("oblique"), "{source}");

	let error = load(
		"theme_font_shadows_color",
		"[theme.colors]\nhand = \"#000\"\n\n[theme.fonts.--hand]\nfaces = [{ file = \"Body.ttf\" \
		 }]\n",
	)
	.expect_err("shared name");
	assert!(
		error
			.to_string()
			.contains("already names a color or length"),
		"{error}"
	);

	let error = load(
		"theme_font_duplicate_normalized_name",
		"[theme.fonts.hand]\nfaces = [{ file = \"Body.ttf\" }]\n\n[theme.fonts.--hand]\nfaces = \
		 [{ file = \"Other.ttf\" }]\n",
	)
	.expect_err("duplicate normalized font name");
	assert!(
		error
			.to_string()
			.contains("is already declared under [theme.fonts]"),
		"{error}"
	);

	let faces = (0..=leptoskit_config::ThemeConfig::MAX_FONT_FACES)
		.map(|index| format!("{{ file = \"Body{index}.ttf\" }}"))
		.collect::<Vec<_>>()
		.join(", ");
	let error = load(
		"theme_font_too_many",
		&format!("[theme.fonts.hand]\nfaces = [{faces}]\n"),
	)
	.expect_err("too many faces");
	assert!(error.to_string().contains("at most 256 faces"), "{error}");
}

#[test]
fn launch_screens_take_opaque_colours_and_a_sized_image() {
	let config = load(
		"launch_screen",
		"[app.launch_screen]\nbackground = \"#0b0c10\"\nbackground_dark = \"#000\"\nimage = \
		 \"assets/mark.svg\"\n",
	)
	.expect("launch screen");
	let launch = config.app.launch_screen.expect("launch screen table");
	assert_eq!(launch.background.as_deref(), Some("#0b0c10"));
	assert_eq!(launch.image, Some(PathBuf::from("assets/mark.svg")));
	assert_eq!(
		launch.image_size,
		leptoskit_config::LaunchScreen::DEFAULT_IMAGE_SIZE
	);
	assert_eq!(leptoskit_config::launch_colour("#000"), Some([0, 0, 0]));
	assert_eq!(
		leptoskit_config::launch_colour("#0B0c10"),
		Some([0x0b, 0x0c, 0x10])
	);

	for (name, table, problem) in [
		("launch_alpha", "background = \"#0b0c1080\"", "opaque hex"),
		(
			"launch_dark",
			"background = \"#fff\"\nbackground_dark = \"black\"",
			"background_dark",
		),
		(
			"launch_size",
			"background = \"#fff\"\nimage_size = 4",
			"between 16",
		),
	] {
		let error = load(name, &format!("[app.launch_screen]\n{table}\n")).expect_err(name);
		assert!(
			matches!(error, ConfigError::InvalidLaunchScreen(_)),
			"{error}"
		);
		assert!(error.to_string().contains(problem), "{error}");
	}

	let error = load(
		"launch_unknown",
		"[app.launch_screen]\nbackground = \"#fff\"\ncolour = \"#000\"\n",
	)
	.expect_err("unknown key");
	assert!(matches!(error, ConfigError::Parse { .. }), "{error}");

	let splash =
		load("splash_alias", "[app.splash]\nbackground = \"#abc\"\n").expect("splash alias");
	assert_eq!(
		splash.app.launch_screen.unwrap().background.as_deref(),
		Some("#abc")
	);

	let icons = load(
		"icons_table",
		"[app.icons]\nimage = \"assets/icon.svg\"\nnotification = \
		 \"assets/notification.png\"\n[app.icons.extensions.tool]\nflavor = \"beta\"\n",
	)
	.expect("icons");
	let icons = icons.app.icons.expect("icons table");
	assert_eq!(icons.image, Some(PathBuf::from("assets/icon.svg")));
	assert_eq!(
		icons.notification,
		Some(PathBuf::from("assets/notification.png"))
	);
	assert!(icons.extensions.contains_key("tool"));

	let error = load(
		"icons_conflict",
		"[app.icons.android]\nadaptive_background = \"#fff\"\nadaptive_background_image = \
		 \"bg.png\"\n",
	)
	.expect_err("conflict");
	assert!(matches!(error, ConfigError::InvalidIcons(_)), "{error}");
}

#[test]
fn backend_selection_is_independent_of_client_rendering() {
	let mut config = LeptoskitConfig::default();
	config.app.render = RenderMode::Csr;
	assert!(!config.backend_enabled(false).unwrap());
	assert!(config.backend_enabled(true).unwrap());
	config.build.backend = Some(true);
	assert!(config.backend_enabled(true).unwrap());
	assert!(config.backend_enabled(false).is_err());
	config.build.backend = Some(false);

	assert!(!config.backend_enabled(true).unwrap());
	config.app.render = RenderMode::Ssr;
	assert!(config.validate().is_err());
	assert!(config.backend_enabled(true).is_err());
	config.app.render = RenderMode::Csr;
	config.serve.probes = true;
	assert!(config.validate().is_err());
	config.build.backend = None;

	assert!(config.backend_enabled(false).is_err());
}

#[test]
fn explicit_backend_and_probe_contract_roundtrips() {
	let config = LeptoskitConfig::from_toml(
		"[app]\nname='api'\nrender='csr'\n[build]\nbackend=true\n[serve]\nprobes=true\n",
		std::path::Path::new("api"),
	)
	.unwrap();
	assert_eq!(config.build.backend, Some(true));
	assert!(config.serve.probes);
	let reloaded = LeptoskitConfig::from_toml(
		&config.to_toml_string().unwrap(),
		std::path::Path::new("api"),
	)
	.unwrap();
	assert_eq!(config, reloaded);
}

#[test]
fn services_parse_with_each_source() {
	let config = load(
		"services",
		"[db]\ndialect = \"sqlite\"\n\n[services.analytics]\npackage = \
		 \"analytics_service\"\ndatabase = true\npublic = true\nroutes = \
		 [\"/_analytics\"]\nbind = { ANALYTICS_PATH = \"{public_path}\" }\n\n[services.search]\ncrate \
		 = \"acme-search\"\nversion = \"0.4\"\nport = 3200\n\n[services.billing]\nurl = \
		 \"https://billing.example\"\n",
	)
	.expect("services");
	assert_eq!(config.services.len(), 3);
	assert_eq!(
		config.services["search"].source("search"),
		Ok(leptoskit_config::ServiceSource::Crate {
			name: "acme-search".into(),
			version: Some("0.4".into()),
		})
	);
	let text = config.to_toml_string().expect("serialize");
	assert!(text.contains("[services.analytics]"), "{text}");
}

#[test]
fn services_fail_with_the_table_named() {
	let error = load(
		"services_bad",
		"[services.billing]\nurl = \"https://billing.example\"\ndatabase = true\n",
	)
	.expect_err("remote with a database");
	assert!(matches!(error, ConfigError::InvalidServices(_)), "{error}");
	assert!(error.to_string().contains("services.billing"), "{error}");

	// Without the app's `[db]`, a service's database is SQLite.
	load(
		"services_no_db",
		"[services.analytics]\npackage = \"a\"\ndatabase = true\n",
	)
	.expect("a service may have a database when the app has none");

	let error = load("services_volume", "[services.volume-x]\npackage = \"a\"\n")
		.expect_err("a name the volume variables would shadow");
	assert!(error.to_string().contains("reserved"), "{error}");

	// Nothing forwards browsers to a remote origin yet.
	let error = load(
		"services_remote_public",
		"[services.billing]\nurl = \"https://billing.example\"\npublic = true\n",
	)
	.expect_err("a public remote service");
	assert!(error.to_string().contains("can't be public"), "{error}");
}

#[test]
fn theme_accepts_rgb_rgba_and_allow_classes() {
	let config = load(
		"theme_rgb_allow_classes",
		r#"
[theme]
allow_classes = ["bg-brand-*", "text-mute"]
allow_unknown_classes = true

[theme.colors]
glow = "rgba(13, 148, 136, 0.35)"
accent = "rgb(13 148 136)"
tint = "rgb(100% 50% 0% / 50%)"
"#,
	)
	.expect("valid rgb/rgba colors and allow_classes");
	let theme = config.theme.expect("theme");
	assert_eq!(theme.colors["glow"], "rgba(13, 148, 136, 0.35)");
	assert_eq!(theme.allow_classes, vec!["bg-brand-*", "text-mute"]);
	assert!(theme.allow_unknown_classes);

	let bad_channel = load(
		"theme_rgb_bad_channel",
		"[theme.colors]\nglow = \"rgb(300, 0, 0)\"\n",
	)
	.expect_err("channel > 255");
	assert!(bad_channel.to_string().contains("glow"), "{bad_channel}");

	let bad_alpha = load(
		"theme_rgb_bad_alpha",
		"[theme.colors]\nglow = \"rgba(13, 148, 136, 1.5)\"\n",
	)
	.expect_err("alpha > 1");
	assert!(bad_alpha.to_string().contains("glow"), "{bad_alpha}");

	let bad_pattern = load(
		"theme_bad_allow_class",
		"[theme]\nallow_classes = [\"two words\"]\n",
	)
	.expect_err("whitespace in allow_classes entry");
	assert!(
		bad_pattern.to_string().contains("allow_classes"),
		"{bad_pattern}"
	);
}
