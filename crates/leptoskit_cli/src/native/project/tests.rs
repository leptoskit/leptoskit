mod service_tests {
	include!("service_tests.rs");
}
mod hybrid_tests {
	include!("hybrid_tests.rs");
}
mod orientation_tests {
	include!("orientation_tests.rs");
}
mod platform_tests {
	include!("platform_tests.rs");
}
mod signing_tests {
	include!("signing_tests.rs");
}
use leptoskit_config::MissingPlugins;

use super::*;

fn metadata_registry(root: &Path, metadata: &[serde_json::Value]) -> Registry {
	for source in platform_sources::ANDROID {
		write(&root.join("bridge").join(source), "// bridge source").unwrap();
	}

	Registry {
		package: "demo".into(),
		plugins: metadata
			.iter()
			.map(|value| serde_json::from_value(value.clone()).unwrap())
			.collect(),
		support: vec![],
		bridge: root.join("bridge"),
		target: root.join("target"),
		host_features: vec![],
		devtools_feature: None,
		compiled_feature: None,
		optional_features: crate::native::registry::OptionalHostFeatures::default(),
		missing: Vec::new(),
		scene3d: false,
	}
}

/// A release build's registrant embeds the guest's machine code and
/// creates the app with it; every other build's creates it from the wasm
/// alone.
#[test]
fn a_registrant_embeds_the_machine_code_a_release_build_packaged() {
	let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
		"leptoskit-registrant-machine-code-{}",
		std::process::id()
	));
	std::fs::create_dir_all(&root).unwrap();
	let registry = metadata_registry(&root, &[]);
	let package = root.join(".leptoskit/android/app.cwasm");

	let packaged = rust_registrant(&registry, Target::Android, Some(&package)).unwrap();
	assert!(
		packaged.contains("leptoskit_bridge_ffi::app::create_packaged_with_context("),
		"{packaged}"
	);
	assert!(
		packaged.contains(&format!("include_bytes!({:?})", package.to_str().unwrap())),
		"{packaged}"
	);

	let interpreted = rust_registrant(&registry, Target::Android, None).unwrap();
	assert!(interpreted.contains("leptoskit_bridge_ffi::app::create_with_context("));
	assert!(!interpreted.contains("include_bytes!"));

	std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn watch_targets_generate_watch_host_artifacts() {
	let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
		"leptoskit-watch-project-generate-{}",
		std::process::id()
	));
	std::fs::create_dir_all(&root).unwrap();
	let registry = metadata_registry(&root, &[]);
	let config = leptoskit_config::LeptoskitConfig::default();

	generate(&root, &config, &registry, Target::Watchos, false).unwrap();
	assert!(root.join(".leptoskit/watchos/Info.plist").is_file());
	assert!(root.join(".leptoskit/watchos/WatchHost.xcconfig").is_file());

	// Wear OS routes through the Android host generator, so it requires the
	// bridge's Android sources and an app-owned manifest.
	assert!(generate(&root, &config, &registry, Target::Wearos, false).is_err());

	std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ios_requires_selected_plugin_purpose_strings_without_modifying_app_metadata() {
	let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
		"leptoskit-ios-required-purpose-{}",
		std::process::id()
	));
	std::fs::create_dir_all(&root).unwrap();
	let registry = metadata_registry(
		&root,
		&[serde_json::json!({
			"name": "tracking", "apple-module": "Tracking", "apple-type": "Tracking",
			"apple-usage-descriptions": ["NSUserTrackingUsageDescription"]
		})],
	);
	let plist = root.join("hosts/ios/Info.plist");
	assert!(validate_ios_usage_descriptions(&root, &registry).is_err());
	assert!(validate_ios_usage_descriptions(&root, &metadata_registry(&root, &[])).is_ok());
	reject_missing_purpose(&root, &registry, &plist);
	write(&plist, "<invalid").unwrap();

	assert!(validate_ios_usage_descriptions(&root, &registry).is_err());
	let mut values = plist::Dictionary::new();
	values.insert(
		"NSUserTrackingUsageDescription".into(),
		plist::Value::String("Measure which of our app's ads led you here.".into()),
	);
	let values = plist::Value::Dictionary(values);

	for binary in [false, true] {
		if binary {
			values.to_file_binary(&plist).unwrap();
		} else {
			values.to_file_xml(&plist).unwrap();
		}

		let original = std::fs::read(&plist).unwrap();
		validate_ios_usage_descriptions(&root, &registry).unwrap();
		assert_eq!(std::fs::read(&plist).unwrap(), original);
	}

	std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn android_emits_selected_maven_dependencies_once_and_removes_stale_entries() {
	let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
		"leptoskit-android-dependencies-{}",
		std::process::id()
	));
	let mut registry = metadata_registry(
		&root,
		&[
			serde_json::json!({
				"name": "review", "rust-type": "Plugin",
				"android-dependencies": ["com.google.android.play:review:2.0.2", "org.example:shared:1.0"]
			}),
			serde_json::json!({
				"name": "other", "rust-type": "Plugin",
				"android-dependencies": ["org.example:shared:1.0"]
			}),
		],
	);
	for source in [
		"android/NativePlugin.kt",
		"android/proguard-rules.pro",
		"mobile/LeptosKitView.kt",
		"android/NativePermissionHost.kt",
		"android/NativeActivityResultHost.kt",
		"mobile/NativeRustWorker.kt",
		"mobile/NativeReleases.kt",
		"mobile/LeptosKitApplicationView.kt",
	] {
		write(&registry.bridge.join(source), "// fixture").unwrap();
	}
	write(
			&root.join("hosts/android/app/src/main/AndroidManifest.xml"),
			"<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"><application/></manifest>",
		).unwrap();
	android(
		&root,
		&leptoskit_config::LeptoskitConfig::default(),
		&registry,
		"arm64-v8a",
	)
	.unwrap();
	let path = root.join(".leptoskit/android/plugin-dependencies.txt");
	// The Gradle script reads the app's version from here.
	assert_eq!(
		std::fs::read_to_string(root.join(".leptoskit/android/version.properties")).unwrap(),
		"# Generated by leptoskit from app.version.\nversionName=0.1.0\nversionCode=1\n"
	);
	assert_eq!(
		std::fs::read_to_string(&path).unwrap(),
		"com.google.android.play:review:2.0.2\norg.example:shared:1.0\n"
	);

	registry.plugins.remove(0);

	android(
		&root,
		&leptoskit_config::LeptoskitConfig::default(),
		&registry,
		"arm64-v8a",
	)
	.unwrap();
	assert_eq!(
		std::fs::read_to_string(&path).unwrap(),
		"org.example:shared:1.0\n"
	);
	registry.plugins.clear();
	android(
		&root,
		&leptoskit_config::LeptoskitConfig::default(),
		&registry,
		"arm64-v8a",
	)
	.unwrap();
	assert_eq!(std::fs::read(&path).unwrap(), [] as [u8; 0]);

	// The Quest build writes the same host with the headset's manifest.
	write(
		&root.join("hosts/android/app/src/main/AndroidManifest.xml"),
		&include_str!("../templates/AndroidManifest.xml")
			.replace("__NAME__", "app")
			.replace("__PACKAGE__", "dev.example.app"),
	)
	.unwrap();
	let config = leptoskit_config::LeptoskitConfig::default();
	android_host(
		&root,
		&config,
		&registry,
		"arm64-v8a",
		Some(&config.native.quest),
	)
	.unwrap();
	let manifest =
		std::fs::read_to_string(root.join(".leptoskit/android/AndroidManifest.xml")).unwrap();
	assert!(
		manifest.contains("com.oculus.intent.category.VR"),
		"{manifest}"
	);
	assert!(manifest.contains("org.khronos.openxr.permission.OPENXR"));
	android(&root, &config, &registry, "arm64-v8a").unwrap();

	let manifest =
		std::fs::read_to_string(root.join(".leptoskit/android/AndroidManifest.xml")).unwrap();
	assert!(!manifest.contains("com.oculus"), "{manifest}");
	std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn android_cmake_links_the_libraries_rustc_reports_without_repeats() {
	let root = std::env::temp_dir()
		.canonicalize()
		.unwrap()
		.join(format!("leptoskit-android-cmake-{}", std::process::id()));
	std::fs::create_dir_all(&root).unwrap();
	let registry = metadata_registry(&root, &[]);
	let path = root.join(".leptoskit/android/CMakeLists.txt");

	// Generation alone names the archive and the NDK's own libraries; the host
	// build then adds the ones rustc reports for the archive.
	write_android_cmake(&root, Target::Android, &registry, &[]).unwrap();
	let cmake = std::fs::read_to_string(&path).unwrap();
	for flag in [
		"-ffunction-sections",
		"-fdata-sections",
		"-fvisibility=hidden",
		"-fvisibility-inlines-hidden",
		"-Wl,--gc-sections",
		"-Wl,--exclude-libs,ALL",
		"-Wl,--icf=safe",
	] {
		assert!(cmake.contains(flag), "missing {flag} in:\n{cmake}");
	}
	assert!(
		cmake.contains(
			"target_link_libraries(leptoskit_bridge_jni PRIVATE runtime log android dl m aaudio)\n"
		),
		"{cmake}"
	);

	write_android_cmake(
		&root,
		Target::Android,
		&registry,
		&[
			"dl".to_owned(),
			"aaudio".to_owned(),
			"c++_shared".to_owned(),
			"aaudio".to_owned(),
			"OpenSLES".to_owned(),
		],
	)
	.unwrap();
	let cmake = std::fs::read_to_string(&path).unwrap();
	assert!(
		cmake.contains(
			"target_link_libraries(leptoskit_bridge_jni PRIVATE runtime log android dl m aaudio \
			 OpenSLES)\n"
		),
		"{cmake}"
	);
	assert_eq!(cmake.matches("aaudio").count(), 1, "{cmake}");
	assert!(
		!cmake.contains("c++"),
		"the host's C++ runtime is CMake's to link, and the APK carries no libc++_shared.so: \
		 {cmake}"
	);

	std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ios_passes_presentation_context_only_to_plugins_that_request_it() {
	let root = std::env::temp_dir()
		.canonicalize()
		.unwrap()
		.join(format!("leptoskit-ios-context-{}", std::process::id()));
	let bridge = root.join("sdk/leptoskit_bridge_ffi");
	write(&bridge.join("Package.swift"), "// bridge").unwrap();
	let mut plugins = Vec::new();

	for (name, context) in [("Owned", true), ("Plain", false)] {
		let directory = root.join("sdk").join(name);
		write(&directory.join("Package.swift"), "// plugin").unwrap();
		let mut plugin: super::super::registry::Plugin =
			serde_json::from_value(serde_json::json!({
				"name": name,
				"apple-module": name,
				"apple-type": format!("{name}Plugin"),
				"apple-context": context
			}))
			.unwrap();
		plugin.directory = directory;
		plugin.package_name = name.into();
		plugins.push(plugin);
	}

	let registry = Registry {
		package: "demo".into(),
		plugins,
		support: vec![],
		bridge,
		target: root.join("target"),
		host_features: vec![],
		devtools_feature: None,
		compiled_feature: None,
		optional_features: crate::native::registry::OptionalHostFeatures::default(),
		missing: Vec::new(),
		scene3d: false,
	};
	ios::generate(
		&root,
		&leptoskit_config::LeptoskitConfig::default(),
		&registry,
		None,
	)
	.unwrap();
	let source =
		std::fs::read_to_string(root.join(".leptoskit/ios/GeneratedPlugins.swift")).unwrap();
	assert!(source.contains("_ context: NativePluginContext"));
	assert!(source.contains("OwnedPlugin(context: context)"));
	assert!(source.contains("PlainPlugin()"));
	std::fs::remove_dir_all(root).unwrap();
}

/// The camera's metadata asks for no presentation context, so the generated
/// registrant constructs it with the `init()` its Swift ships.
#[test]
fn the_camera_plugin_registers_without_a_presentation_context() {
	let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
		"leptoskit-camera-registrant-{}",
		std::process::id()
	));
	let bridge = root.join("sdk/leptoskit_bridge_ffi");
	write(&bridge.join("Package.swift"), "// bridge").unwrap();
	let manifest =
		Path::new(env!("CARGO_MANIFEST_DIR")).join("../leptoskit_plugin_camera/Cargo.toml");
	let document: toml::Value =
		toml::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();
	let mut plugin: super::super::registry::Plugin = serde_json::from_value(
		serde_json::to_value(document["package"]["metadata"]["leptoskit"]["runtime"].clone())
			.unwrap(),
	)
	.unwrap();

	plugin.directory = manifest.parent().unwrap().to_path_buf();
	plugin.package_name = "leptoskit_plugin_camera".into();
	let registry = Registry {
		package: "demo".into(),
		plugins: vec![plugin],
		support: vec![],
		bridge,
		target: root.join("target"),
		host_features: vec![],
		devtools_feature: None,
		compiled_feature: None,
		optional_features: crate::native::registry::OptionalHostFeatures::default(),
		missing: Vec::new(),
		scene3d: false,
	};
	ios::generate(
		&root,
		&leptoskit_config::LeptoskitConfig::default(),
		&registry,
		None,
	)
	.unwrap();
	let source =
		std::fs::read_to_string(root.join(".leptoskit/ios/GeneratedPlugins.swift")).unwrap();
	assert!(source.contains("CameraPlugin()"), "{source}");
	assert!(
		!source.contains("CameraPlugin(context: context)"),
		"{source}"
	);

	std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_package_copy_removes_stale_sources_and_rejects_output_symlinks() {
	let root = std::env::temp_dir().join(format!("leptoskit-package-copy-{}", std::process::id()));
	std::fs::create_dir_all(&root).unwrap();
	let root = root.canonicalize().unwrap();
	let source = root.join("source");
	let destination = root.join("generated");
	std::fs::create_dir_all(source.join("apple")).unwrap();
	std::fs::write(source.join("Package.swift"), "// manifest").unwrap();

	std::fs::write(source.join("apple/Plugin.swift"), "// plugin").unwrap();
	copy_package(&source, &destination).unwrap();
	assert_eq!(
		std::fs::read(destination.join("apple/Plugin.swift")).unwrap(),
		b"// plugin"
	);
	std::fs::remove_file(source.join("apple/Plugin.swift")).unwrap();
	copy_package(&source, &destination).unwrap();
	assert!(!destination.join("apple/Plugin.swift").exists());
	assert!(destination.join("Package.swift").is_file());
	#[cfg(unix)]
	{
		std::os::unix::fs::symlink(source.join("Package.swift"), destination.join("linked"))
			.unwrap();
		assert!(write(&destination.join("linked"), "replacement").is_err());
		assert_eq!(
			std::fs::read(source.join("Package.swift")).unwrap(),
			b"// manifest"
		);
		std::os::unix::fs::symlink(&source, destination.join("directory")).unwrap();
		assert!(write(&destination.join("directory/other"), "replacement").is_err());
	}
	std::fs::remove_dir_all(root).unwrap();
}

fn fixture(path: &Path, contents: &str) {
	std::fs::create_dir_all(path.parent().unwrap()).unwrap();
	std::fs::write(path, contents).unwrap();
}

fn plugin(
	metadata: serde_json::Value,
	directory: &Path,
	crate_name: &str,
) -> super::super::registry::Plugin {
	let mut plugin: super::super::registry::Plugin = serde_json::from_value(metadata).unwrap();
	plugin.directory = directory.to_owned();
	plugin.crate_name = crate_name.into();
	plugin.package_name = crate_name.into();
	plugin
}

#[test]
fn generated_hosts_install_rust_workers_and_register_only_native_plugins() {
	let root =
		std::env::temp_dir().join(format!("leptoskit-generate-hosts-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&root);
	std::fs::create_dir_all(&root).unwrap();
	let root = root.canonicalize().unwrap();
	let registry = host_registry(&root);
	let config = leptoskit_config::LeptoskitConfig::default();

	generate(&root, &config, &registry, Target::Android, false).unwrap();
	let registrant = std::fs::read_to_string(root.join(".leptoskit/registrant.rs")).unwrap();
	assert!(registrant.contains(
		"app.register(\"store\", |app| {\n                    \
		 app.install_worker(Box::new(store_crate::Store::default()))\n                })?;"
	));
	assert!(registrant.contains(
		"app.register(\"filesystem\", |app| {\n                    \
		 app.install_worker(Box::new(files_crate::from_app_dirs(&_context.data_dir, \
		 &_context.cache_dir)?))\n                })?;"
	));
	assert!(!registrant.contains("haptics"));
	assert!(installs_only_named_plugins(&registrant), "{registrant}");
	let sources = root.join(".leptoskit/android/sources");
	let kotlin = std::fs::read_to_string(sources.join("GeneratedPlugins.kt")).unwrap();

	assert_eq!(kotlin.matches("dispatcher.register(").count(), 1);

	assert!(kotlin.contains("dispatcher.register(bridge, dev.example.HapticsPlugin(context))"));
	for name in [
		"NativeRustWorker.kt",
		"NativePermissionHost.kt",
		"plugin_2_HapticsPlugin.kt",
		"support_0_Helper.kt",
	] {
		assert!(sources.join(name).is_file(), "missing {name}");
	}
	let manifest =
		std::fs::read_to_string(root.join(".leptoskit/android/AndroidManifest.xml")).unwrap();
	assert!(manifest.contains("android.permission.VIBRATE"));
	let document = roxmltree::Document::parse(&manifest).unwrap();
	let android = "http://schemas.android.com/apk/res/android";
	let receivers: Vec<_> = document
		.descendants()
		.filter(|node| node.has_tag_name("receiver"))
		.map(|node| {
			(
				node.attribute((android, "name")).unwrap(),
				node.attribute((android, "exported")).unwrap(),
				node.descendants()
					.filter(|node| node.has_tag_name("action"))
					.count(),
			)
		})
		.collect();

	assert_eq!(
		receivers,
		[
			("dev.example.HapticsReceiver", "false", 0),
			("dev.example.HapticsBoot", "false", 1)
		]
	);
	assert!(document.descendants().any(|node| {
		node.has_tag_name("data")
			&& node.attribute(("http://schemas.android.com/apk/res/android", "scheme"))
				== Some("solana-wallet")
	}));
	assert_eq!(
		std::fs::read_to_string(root.join(".leptoskit/android/abi.txt")).unwrap(),
		"arm64-v8a"
	);

	generate(&root, &config, &registry, Target::IosSimulator, false).unwrap();
	let swift =
		std::fs::read_to_string(root.join(".leptoskit/ios/GeneratedPlugins.swift")).unwrap();
	assert!(swift.contains("import Haptics"));
	assert!(swift.contains("try dispatcher.register(HapticsPlugin(), on: bridge)"));
	assert_eq!(swift.matches("dispatcher.register(").count(), 1);
	let packages = root.join(".leptoskit/ios/packages");
	assert!(packages.join("haptics_crate/Package.swift").is_file());

	assert!(packages.join("support_crate/Package.swift").is_file());
	assert!(!packages.join("store_crate").exists());
	std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn release_android_builds_name_a_gradle_script_without_the_generated_keep_rules() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let registry = host_registry(&root);
	let script = root.join("hosts/android/app/build.gradle.kts");

	assert_eq!(android_keep_rules_warning(&root), None);
	fixture(&script, "proguardFiles(\"proguard-rules.pro\")");
	let warning = android_keep_rules_warning(&root).unwrap();
	assert!(warning.contains(&script.display().to_string()));
	assert!(warning.contains(".leptoskit/android/proguard-rules.pro"));

	// The warning leaves the build going: the rules are still generated.
	generate(
		&root,
		&leptoskit_config::LeptoskitConfig::default(),
		&registry,
		Target::Android,
		true,
	)
	.unwrap();
	assert_eq!(
		std::fs::read_to_string(root.join(".leptoskit/android/proguard-rules.pro")).unwrap(),
		"// bridge fixture"
	);

	fixture(
		&script,
		"proguardFiles(\"../../.leptoskit/android/proguard-rules.pro\", \"proguard-rules.pro\")",
	);
	assert_eq!(android_keep_rules_warning(&root), None);
}

#[test]
fn the_android_launcher_activity_starts_in_the_launch_theme() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let registry = host_registry(&root);
	let mut config = leptoskit_config::LeptoskitConfig::default();
	config.app.launch_screen = Some(leptoskit_config::LaunchScreen {
		background: Some("#0b0c10".into()),
		..leptoskit_config::LaunchScreen::default()
	});
	let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
	fixture(
		&root.join("hosts/android/app/src/main/AndroidManifest.xml"),
		&include_str!("../templates/AndroidManifest.xml")
			.replace("__NAME__", "demo")
			.replace("__PACKAGE__", "com.example.demo"),
	);

	generate(&root, &config, &registry, Target::Android, false).unwrap();
	assert!(
		read(".leptoskit/android/AndroidManifest.xml")
			.contains("android:theme=\"@style/LeptosKitLaunchTheme\"")
	);
	// The launch theme extends the application's own theme.
	assert!(
		read(".leptoskit/android/res/values/leptoskit_launch.xml")
			.contains("parent=\"@style/LeptosKitTheme\"")
	);

	config.app.launch_screen = None;
	generate(&root, &config, &registry, Target::Android, false).unwrap();
	assert!(!read(".leptoskit/android/AndroidManifest.xml").contains("LeptosKitLaunchTheme"));
	assert!(
		!root
			.join(".leptoskit/android/res/values/leptoskit_launch.xml")
			.exists()
	);
}

#[test]
fn android_rejects_a_bridge_without_keep_rules() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let registry = metadata_registry(&root, &[]);

	let error = android(
		&root,
		&leptoskit_config::LeptoskitConfig::default(),
		&registry,
		"arm64-v8a",
	)
	.unwrap_err();
	// Built the way the generator builds it, so the separators match.
	let rules = registry.bridge.join("android/proguard-rules.pro");
	assert!(
		format!("{error:#}").contains(&rules.display().to_string()),
		"{error:#}"
	);
}

fn host_registry(root: &Path) -> Registry {
	let bridge = root.join("bridge");

	for source in platform_sources::ANDROID {
		fixture(&bridge.join(source), "// bridge source");
	}
	for source in [
		"android/NativePlugin.kt",
		"android/proguard-rules.pro",
		"android/NativePermissionHost.kt",
		"android/NativeActivityResultHost.kt",
		"mobile/LeptosKitView.kt",
		"mobile/NativeRustWorker.kt",
		"mobile/NativeReleases.kt",
		"mobile/LeptosKitApplicationView.kt",
		"Package.swift",
	] {
		fixture(&bridge.join(source), "// bridge fixture");
	}
	let haptics = root.join("plugins/haptics");

	fixture(&haptics.join("android/HapticsPlugin.kt"), "// haptics");
	fixture(&haptics.join("Package.swift"), "// haptics package");
	let support = root.join("plugins/support");
	fixture(&support.join("android/Helper.kt"), "// helper");
	fixture(&support.join("Package.swift"), "// helper package");
	fixture(
		&root.join("hosts/android/app/src/main/AndroidManifest.xml"),
		"<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"><application/></manifest>",
	);
	fixture(&root.join("hosts/ios/App.swift"), "// app");

	Registry {
		package: "demo".into(),
		plugins: vec![
			plugin(
				serde_json::json!({"name": "store", "rust-type": "Store", "rust-worker": true}),
				root,
				"store_crate",
			),
			plugin(
				serde_json::json!({
					"name": "filesystem", "rust-factory": "from_app_dirs", "rust-worker": true
				}),
				root,
				"files_crate",
			),
			plugin(
				serde_json::json!({
					"name": "haptics", "apple-module": "Haptics", "apple-type": "HapticsPlugin",
					"android-type": "dev.example.HapticsPlugin", "android-context": true,
					"android-permissions": ["android.permission.VIBRATE"],
					"android-query-intents": [{"action":"android.intent.action.VIEW", "scheme":"solana-wallet"}],
					"android-receivers": [
						{"name": "dev.example.HapticsReceiver"},
						{"name": "dev.example.HapticsBoot", "actions": ["android.intent.action.BOOT_COMPLETED"]}
					]
				}),
				&haptics,
				"haptics_crate",
			),
		],
		support: vec![super::super::registry::NativeSupport {
			apple_module: Some("Helper".into()),
			android: true,
			directory: support,
			package_name: "support_crate".into(),
		}],
		bridge,
		target: root.join("target"),
		host_features: vec![],
		devtools_feature: None,
		compiled_feature: None,
		optional_features: crate::native::registry::OptionalHostFeatures::default(),
		missing: Vec::new(),
		scene3d: false,
	}
}

fn reject_missing_purpose(root: &Path, registry: &Registry, plist: &Path) {
	for body in [
		"<dict/>",
		"<dict><key>NSUserTrackingUsageDescription</key><string> \n\t </string></dict>",
		"<dict><key>NSUserTrackingUsageDescription</key><true/></dict>",
		"<dict><key>Nested</key><dict><key>NSUserTrackingUsageDescription</key><string>Purpose</\
		 string></dict></dict>",
		"<array><string>NSUserTrackingUsageDescription</string></array>",
	] {
		write(
			plist,
			&format!("<?xml version=\"1.0\"?><plist version=\"1.0\">{body}</plist>"),
		)
		.unwrap();
		let error = generate(
			root,
			&leptoskit_config::LeptoskitConfig::default(),
			registry,
			Target::IosSimulator,
			false,
		)
		.unwrap_err();
		assert!(format!("{error:#}").contains("Info.plist"));
		assert!(
			!root.join(".leptoskit").exists(),
			"validation must precede generated writes"
		);
	}
}

#[test]
fn each_destination_resolves_the_implementation_it_can_run() {
	use super::super::registry::HostCapabilities;
	use super::super::registry::Missing;

	let arkts = plugin(
		serde_json::json!({"name": "posture", "harmonyos-type": "PosturePlugin"}),
		Path::new("/posture"),
		"posture_crate",
	);
	for (target, expected) in [
		(
			Target::Harmonyos,
			Ok(Implementation::ArkTs {
				ty: "PosturePlugin",
			}),
		),
		(
			Target::HarmonyosX86_64,
			Ok(Implementation::ArkTs {
				ty: "PosturePlugin",
			}),
		),
		(Target::Android, Err(Missing::NoImplementation)),
		(Target::Ios, Err(Missing::NoImplementation)),
		(Target::Windows, Err(Missing::NoImplementation)),
		(Target::Linux, Err(Missing::NoImplementation)),
	] {
		assert_eq!(
			arkts.implementation(target, HostCapabilities::of(target)),
			expected,
			"{target:?}"
		);
	}
}

#[test]
fn an_android_build_skips_an_apple_only_plugin_with_a_warning() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let mut registry = host_registry(&root);
	let haptics = &mut registry.plugins[2];
	haptics.android_type = None;
	haptics.android_context = false;
	haptics.android_permissions.clear();
	haptics.android_query_intents.clear();

	haptics.android_receivers.clear();

	registry
		.select(Target::Android, MissingPlugins::Warn)
		.unwrap();
	assert_eq!(
		registry.warnings().collect::<Vec<_>>(),
		["warning: haptics has no Android implementation; calls fail with Unavailable"]
	);
	generate(
		&root,
		&leptoskit_config::LeptoskitConfig::default(),
		&registry,
		Target::Android,
		false,
	)
	.unwrap();
	let kotlin =
		std::fs::read_to_string(root.join(".leptoskit/android/sources/GeneratedPlugins.kt"))
			.unwrap();
	assert!(!kotlin.contains("dispatcher.register("));
	let registrant = std::fs::read_to_string(root.join(".leptoskit/registrant.rs")).unwrap();
	assert!(registrant.contains("store_crate::Store::default()"));

	assert!(!registrant.contains("haptics"));

	let mut strict = host_registry(&root);
	strict.plugins[2].android_type = None;
	let error = strict
		.select(Target::Android, MissingPlugins::Error)
		.unwrap_err();
	assert_eq!(
		error.to_string(),
		"native.missing-plugins = \"error\" stops the build: haptics has no Android implementation"
	);
}

#[test]
fn experimental_rust_plugin_installs_in_rust_and_skips_native_wrappers() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let mut registry = host_registry(&root);
	let clipboard = root.join("plugins/clipboard");
	fixture(
		&clipboard.join("android/ClipboardPlugin.kt"),
		"// clipboard kt",
	);
	fixture(&clipboard.join("Package.swift"), "// clipboard swift");
	let mut clipboard_plugin = plugin(
		serde_json::json!({
			"name": "clipboard",
			"apple-module": "LeptosKitClipboard",
			"apple-type": "ClipboardPlugin",
			"android-type": "dev.leptoskit.plugins.clipboard.ClipboardPlugin",
			"android-context": true,
			"ios": {"rust-factory": "from_context", "rust-context": true, "rust-main-thread": true, "experimental": true},
			"android": {"rust-factory": "from_context", "rust-context": true, "rust-main-thread": true, "experimental": true}
		}),
		&clipboard,
		"clipboard_crate",
	);
	clipboard_plugin.experimental_rust_plugins = true;

	registry.plugins.push(clipboard_plugin);

	let mut config = leptoskit_config::LeptoskitConfig::default();
	config.native.experimental_rust_plugins = true;

	generate(&root, &config, &registry, Target::Android, false).unwrap();
	let registrant = std::fs::read_to_string(root.join(".leptoskit/registrant.rs")).unwrap();
	assert!(registrant.contains(
		"app.register(\"clipboard\", |app| {\n                    \
		 app.install_main(Box::new(clipboard_crate::from_context(_context)?))\n                \
		 })?;"
	));
	assert!(installs_only_named_plugins(&registrant), "{registrant}");
	let kotlin =
		std::fs::read_to_string(root.join(".leptoskit/android/sources/GeneratedPlugins.kt"))
			.unwrap();
	assert!(!kotlin.contains("ClipboardPlugin"));
	assert!(
		!root
			.join(".leptoskit/android/sources/plugin_3_ClipboardPlugin.kt")
			.exists()
	);

	generate(&root, &config, &registry, Target::IosSimulator, false).unwrap();
	let registrant = std::fs::read_to_string(root.join(".leptoskit/registrant.rs")).unwrap();
	assert!(registrant.contains(
		"app.register(\"clipboard\", |app| {\n                    \
		 app.install_main(Box::new(clipboard_crate::from_context(_context)?))\n                \
		 })?;"
	));
	assert!(installs_only_named_plugins(&registrant), "{registrant}");
	let swift =
		std::fs::read_to_string(root.join(".leptoskit/ios/GeneratedPlugins.swift")).unwrap();
	assert!(!swift.contains("LeptosKitClipboard"));
	assert!(!swift.contains("ClipboardPlugin"));

	assert!(
		!root
			.join(".leptoskit/ios/packages/clipboard_crate")
			.exists()
	);
}

#[test]
fn android_declares_selected_file_providers_and_copies_their_paths() {
	let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
		"leptoskit-android-file-providers-{}",
		std::process::id()
	));
	let mut registry = metadata_registry(
		&root,
		&[serde_json::json!({
			"name": "share", "rust-type": "Plugin",
			"android-file-providers": [{
				"class": "dev.example.ShareProvider",
				"authority-suffix": "example.share",
				"paths": "example_paths"
			}]
		})],
	);
	for source in [
		"android/NativePlugin.kt",
		"android/proguard-rules.pro",
		"mobile/LeptosKitView.kt",
		"android/NativePermissionHost.kt",
		"android/NativeActivityResultHost.kt",
		"mobile/NativeRustWorker.kt",
		"mobile/NativeReleases.kt",
		"mobile/LeptosKitApplicationView.kt",
	] {
		write(&registry.bridge.join(source), "// fixture").unwrap();
	}
	write(
		&root.join("hosts/android/app/src/main/AndroidManifest.xml"),
		"<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"><application/></manifest>",
	)
	.unwrap();
	let plugin = root.join("plugin");
	let paths = "<paths><cache-path name=\"share\" path=\"share/\"/></paths>";
	write(&plugin.join("android/res/xml/example_paths.xml"), paths).unwrap();
	registry.plugins[0].directory = plugin.clone();

	let config = leptoskit_config::LeptoskitConfig::default();
	android(&root, &config, &registry, "arm64-v8a").unwrap();
	assert_eq!(
		std::fs::read_to_string(root.join(".leptoskit/android/res/xml/example_paths.xml")).unwrap(),
		paths
	);
	let manifest =
		std::fs::read_to_string(root.join(".leptoskit/android/AndroidManifest.xml")).unwrap();
	assert_eq!(manifest.matches("<provider").count(), 1, "{manifest}");
	assert!(manifest.contains("android:authorities=\"${applicationId}.example.share\""));
	assert!(manifest.contains("android:resource=\"@xml/example_paths\""));

	// A paths file that is not a <paths> document is refused.
	write(
		&plugin.join("android/res/xml/example_paths.xml"),
		"<other/>",
	)
	.unwrap();
	assert!(android(&root, &config, &registry, "arm64-v8a").is_err());
	std::fs::remove_file(plugin.join("android/res/xml/example_paths.xml")).unwrap();
	assert!(android(&root, &config, &registry, "arm64-v8a").is_err());
	std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn android_adds_selected_query_packages_and_activities_to_the_manifest() {
	let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
		"leptoskit-android-components-{}",
		std::process::id()
	));
	let registry = metadata_registry(
		&root,
		&[serde_json::json!({
			"name": "health", "rust-type": "Plugin",
			"android-query-packages": ["com.google.android.apps.healthdata"],
			"android-activities": [
				{
					"name": "dev.example.ViewUsage", "target-activity": "dev.example.Rationale",
					"exported": true, "permission": "android.permission.START_VIEW_PERMISSION_USAGE",
					"intent-filters": [{
						"actions": ["android.intent.action.VIEW_PERMISSION_USAGE"],
						"categories": ["android.intent.category.HEALTH_PERMISSIONS"]
					}]
				},
				{
					"name": "dev.example.Rationale", "exported": true,
					"intent-filters": [{"actions": ["androidx.health.ACTION_SHOW_PERMISSIONS_RATIONALE"]}]
				}
			]
		})],
	);
	for source in [
		"android/NativePlugin.kt",
		"android/proguard-rules.pro",
		"mobile/LeptosKitView.kt",
		"android/NativePermissionHost.kt",
		"android/NativeActivityResultHost.kt",
		"mobile/NativeRustWorker.kt",
		"mobile/NativeReleases.kt",
		"mobile/LeptosKitApplicationView.kt",
	] {
		write(&registry.bridge.join(source), "// fixture").unwrap();
	}
	write(
		&root.join("hosts/android/app/src/main/AndroidManifest.xml"),
		"<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"><application/></manifest>",
	)
	.unwrap();
	android(
		&root,
		&leptoskit_config::LeptoskitConfig::default(),
		&registry,
		"arm64-v8a",
	)
	.unwrap();
	let manifest =
		std::fs::read_to_string(root.join(".leptoskit/android/AndroidManifest.xml")).unwrap();
	assert!(manifest.contains("<package android:name=\"com.google.android.apps.healthdata\"/>"));

	let activity = manifest
		.find("<activity android:name=\"dev.example.Rationale\" android:exported=\"true\">")
		.unwrap();
	let alias = manifest
		.find("<activity-alias android:name=\"dev.example.ViewUsage\"")
		.unwrap();
	assert!(
		activity < alias,
		"an alias must follow its target:\n{manifest}"
	);
	std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ios_signs_with_selected_plugin_entitlements_and_drops_them_when_deselected() {
	let root = std::env::temp_dir()
		.canonicalize()
		.unwrap()
		.join(format!("leptoskit-ios-entitlements-{}", std::process::id()));
	let bridge = root.join("sdk/leptoskit_bridge_ffi");
	write(&bridge.join("Package.swift"), "// bridge").unwrap();
	let directory = root.join("sdk/Health");
	write(&directory.join("Package.swift"), "// plugin").unwrap();
	let mut plugin: super::super::registry::Plugin = serde_json::from_value(serde_json::json!({
		"name": "health", "apple-module": "Health", "apple-type": "HealthPlugin",
		"apple-entitlements": ["com.apple.developer.healthkit"]
	}))
	.unwrap();
	plugin.directory = directory;
	plugin.package_name = "Health".into();

	let mut registry = Registry {
		package: "demo".into(),
		plugins: vec![plugin],
		support: vec![],
		bridge,
		target: root.join("target"),
		host_features: vec![],
		devtools_feature: None,
		compiled_feature: None,
		optional_features: crate::native::registry::OptionalHostFeatures::default(),
		missing: Vec::new(),
		scene3d: false,
	};
	let config = leptoskit_config::LeptoskitConfig::default();
	ios::generate(&root, &config, &registry, None).unwrap();
	let path = root.join(".leptoskit/ios/App.entitlements");
	let entitlements = plist::Value::from_file(&path).unwrap();
	assert_eq!(
		entitlements
			.as_dictionary()
			.unwrap()
			.get("com.apple.developer.healthkit"),
		Some(&plist::Value::Boolean(true))
	);
	let project = root.join(".leptoskit/ios/Host.xcodeproj/project.pbxproj");
	let setting = format!(
		"CODE_SIGN_ENTITLEMENTS = {};",
		serde_json::to_string(path.to_str().unwrap()).unwrap()
	);

	assert_eq!(
		std::fs::read_to_string(&project)
			.unwrap()
			.matches(&setting)
			.count(),
		2
	);

	registry.plugins.clear();
	ios::generate(&root, &config, &registry, None).unwrap();
	assert!(!path.exists());
	assert!(
		!std::fs::read_to_string(&project)
			.unwrap()
			.contains("CODE_SIGN_ENTITLEMENTS")
	);
	std::fs::remove_dir_all(root).unwrap();
}

/// `[native.ios] aps-environment` writes the APNs environment as the
/// entitlement's exact string — Apple's key is a string, not the boolean the
/// plugin entitlements are — alongside any plugin keys, and dropping it
/// removes the key, then the file. An app that selects the notifications
/// plugin but never sets it generates no push entitlement, so existing
/// local-only notifications users stay local-only.
#[test]
fn the_aps_environment_entitlement_is_a_string_that_comes_and_goes_with_the_setting() {
	let root = std::env::temp_dir()
		.canonicalize()
		.unwrap()
		.join(format!("leptoskit-ios-aps-{}", std::process::id()));
	let bridge = root.join("sdk/leptoskit_bridge_ffi");
	write(&bridge.join("Package.swift"), "// bridge").unwrap();
	let registry_plugin = |value: serde_json::Value, name: &str, directory: &Path| {
		let mut plugin: super::super::registry::Plugin = serde_json::from_value(value).unwrap();
		plugin.directory = directory.to_path_buf();
		plugin.package_name = name.into();
		plugin
	};
	write(&root.join("sdk/Notify/Package.swift"), "// plugin").unwrap();
	write(&root.join("sdk/Health/Package.swift"), "// plugin").unwrap();
	let mut config = leptoskit_config::LeptoskitConfig::default();
	let path = root.join(".leptoskit/ios/App.entitlements");

	let project = root.join(".leptoskit/ios/Host.xcodeproj/project.pbxproj");
	let generate = |plugins: Vec<super::super::registry::Plugin>,
	                config: &leptoskit_config::LeptoskitConfig| {
		let registry = Registry {
			package: "demo".into(),
			plugins,
			support: vec![],
			bridge: bridge.clone(),
			target: root.join("target"),
			host_features: vec![],
			devtools_feature: None,
			compiled_feature: None,
			optional_features: crate::native::registry::OptionalHostFeatures::default(),
			missing: Vec::new(),
			scene3d: false,
		};
		ios::generate(&root, config, &registry, None).unwrap();
	};

	// A local-notifications app without the setting: no entitlements file at
	// all, and no signing setting.
	generate(
		vec![registry_plugin(
			serde_json::json!({
				"name": "notifications", "apple-module": "LeptosKitNotifications",
				"apple-type": "NotificationsPlugin"
			}),
			"Notify",
			&root.join("sdk/Notify"),
		)],
		&config,
	);
	assert!(!path.exists());
	assert!(
		!std::fs::read_to_string(&project)
			.unwrap()
			.contains("CODE_SIGN_ENTITLEMENTS")
	);

	// Opting in writes the exact string, and the signing setting appears.
	config.native.ios.aps_environment = Some(leptoskit_config::ApsEnvironment::Development);
	generate(
		vec![registry_plugin(
			serde_json::json!({
				"name": "notifications", "apple-module": "LeptosKitNotifications",
				"apple-type": "NotificationsPlugin"
			}),
			"Notify",
			&root.join("sdk/Notify"),
		)],
		&config,
	);
	let entitlements = plist::Value::from_file(&path)
		.unwrap()
		.into_dictionary()
		.unwrap();
	assert_eq!(
		entitlements.get("aps-environment"),
		Some(&plist::Value::String("development".into()))
	);
	assert_eq!(
		entitlements.len(),
		1,
		"nothing else is granted: {entitlements:?}"
	);

	// A plugin's own boolean entitlements ride beside the string.
	let health = registry_plugin(
		serde_json::json!({
			"name": "health", "apple-module": "Health", "apple-type": "HealthPlugin",
			"apple-entitlements": ["com.apple.developer.healthkit"]
		}),
		"Health",
		&root.join("sdk/Health"),
	);
	config.native.ios.aps_environment = Some(leptoskit_config::ApsEnvironment::Production);
	generate(vec![health], &config);
	let entitlements = plist::Value::from_file(&path)
		.unwrap()
		.into_dictionary()
		.unwrap();
	assert_eq!(
		entitlements.get("aps-environment"),
		Some(&plist::Value::String("production".into()))
	);
	assert_eq!(
		entitlements.get("com.apple.developer.healthkit"),
		Some(&plist::Value::Boolean(true))
	);

	// Dropping the setting leaves the plugin's keys and removes the string.
	config.native.ios.aps_environment = None;
	generate(
		vec![registry_plugin(
			serde_json::json!({
				"name": "health", "apple-module": "Health", "apple-type": "HealthPlugin",
				"apple-entitlements": ["com.apple.developer.healthkit"]
			}),
			"Health",
			&root.join("sdk/Health"),
		)],
		&config,
	);
	let entitlements = plist::Value::from_file(&path)
		.unwrap()
		.into_dictionary()
		.unwrap();
	assert!(!entitlements.contains_key("aps-environment"));
	assert_eq!(entitlements.len(), 1);
	std::fs::remove_dir_all(root).unwrap();
}

/// The generated messaging service is where Firebase hands the app what
/// arrives: a refreshed token, and every message it does not post itself —
/// a data message, and any push while the app is open. Both reach the
/// notifications plugin, which is the only place they are interpreted.
#[test]
fn the_generated_messaging_service_forwards_tokens_and_messages() {
	let service = messaging_service_kotlin();

	assert!(service.contains("package dev.leptoskit.plugins.notifications\n"));
	assert!(service.contains("import com.google.firebase.messaging.FirebaseMessagingService\n"));
	assert!(service.contains("import com.google.firebase.messaging.RemoteMessage\n"));
	assert!(
		service.contains(
			"    override fun onNewToken(token: String) {\n        \
			 RemoteRegistration.noteToken(token)\n    }\n"
		),
		"{service}"
	);
	assert!(
		service.contains(
			"    override fun onMessageReceived(message: RemoteMessage) {\n        val shown = \
			 message.notification\n\n        ReceivedNotifications.noteMessage(this, \
			 message.data, shown?.title, shown?.body, shown?.channelId)\n    }\n"
		),
		"{service}"
	);
}

/// `[native.android] push` is opt-in: an app that never sets it generates
/// byte-for-byte as before — no Firebase dependency, no messaging service,
/// no Google services plugin file. Turning it on adds all four pieces and
/// stops, naming the app author's `google-services.json`, when that file is
/// missing; turning it off again removes exactly what it wrote.
#[test]
fn the_android_push_configuration_comes_and_goes_with_the_setting() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let notifications = root.join("sdk/notifications");
	fixture(
		&notifications.join("android/NotificationsPlugin.kt"),
		"// notifications",
	);
	let mut registry = metadata_registry(
		&root,
		&[serde_json::json!({
			"name": "notifications",
			"android-type": "dev.leptoskit.plugins.notifications.NotificationsPlugin",
			"android-context": true,
			"android-permissions": ["android.permission.POST_NOTIFICATIONS"],
		})],
	);
	registry.plugins[0].directory = notifications;
	registry.plugins[0].package_name = "leptoskit_plugin_notifications".into();
	for source in [
		"android/NativePlugin.kt",
		"android/proguard-rules.pro",
		"mobile/LeptosKitView.kt",
	] {
		fixture(&registry.bridge.join(source), "// bridge fixture");
	}

	let mut config = leptoskit_config::LeptoskitConfig::default();
	let manifest = root.join(".leptoskit/android/AndroidManifest.xml");
	let dependencies = root.join(".leptoskit/android/plugin-dependencies.txt");
	let service = root.join(format!(
		".leptoskit/android/sources/{MESSAGING_SERVICE_FILE}"
	));
	let plugins = root.join(".leptoskit/android/gradle-plugins.txt");
	let app_script = root.join("hosts/android/app/build.gradle.kts");
	let configuration = root.join("hosts/android/app/google-services.json");
	fixture(
		&root.join("hosts/android/app/src/main/AndroidManifest.xml"),
		"<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"><application/></manifest>",
	);

	fixture(&app_script, include_str!("../templates/build.gradle.kts"));
	fixture(&configuration, "{}");
	let bytes = |path: &Path| std::fs::read(path).unwrap();

	// A local-notifications app without the setting: none of the pieces.
	generate(&root, &config, &registry, Target::Android, false).unwrap();
	assert_eq!(bytes(&dependencies), b"");
	assert!(!configuration_was_declared(&manifest));
	assert!(!service.exists());
	assert!(!plugins.exists());
	let plain = bytes(&manifest);

	// With the app author's `google-services.json`, opting in adds all four
	// pieces.
	config.native.android.push = true;
	generate(&root, &config, &registry, Target::Android, false).unwrap();
	assert_eq!(
		bytes(&dependencies),
		b"com.google.firebase:firebase-messaging:26.0.2\n"
	);
	assert!(configuration_was_declared(&manifest));
	assert!(service.exists());
	assert_eq!(bytes(&plugins), b"com.google.gms.google-services\n");

	// Firebase finds a messaging service by its intent filter: without one
	// every event goes to the SDK's own default service, and a refreshed
	// token never reaches the generated one.
	let pushed = std::fs::read_to_string(&manifest).unwrap();
	assert!(
		pushed.contains(&format!(
			"<service android:name=\"{MESSAGING_SERVICE}\" \
			 android:exported=\"false\">\n<intent-filter><action \
			 android:name=\"com.google.firebase.MESSAGING_EVENT\"/></intent-filter>\n</service>"
		)),
		"{pushed}"
	);
	// A push that names no channel posts through the plugin's default one,
	// which the plugin creates, not Firebase's \"Miscellaneous\".
	assert!(
		pushed.contains(
			"<meta-data \
			 android:name=\"com.google.firebase.messaging.default_notification_channel_id\" \
			 android:value=\"leptoskit.notifications.default\"/>"
		),
		"{pushed}"
	);
	// This app configured no notification icon, so the manifest names no
	// drawable that doesn't exist: the build would stop on it.
	assert!(!pushed.contains("default_notification_icon"), "{pushed}");
	// Release builds shrink with R8, and the plugin reaches Firebase by
	// name: the generated rules keep those names while push is on.
	let rules = root.join(".leptoskit/android/proguard-rules.pro");
	let kept = std::fs::read_to_string(&rules).unwrap();
	assert!(kept.starts_with("// bridge fixture"), "{kept}");
	for name in [
		"com.google.firebase.messaging.FirebaseMessaging",
		"com.google.android.gms.tasks.Task",
		"com.google.android.gms.tasks.OnSuccessListener",
		"com.google.android.gms.tasks.OnFailureListener",
		"getToken",
		"addOnSuccessListener",
		"addOnFailureListener",
	] {
		assert!(kept.contains(name), "{name} is not kept:\n{kept}");
	}

	// Turning push off again leaves none of it behind, byte for byte.
	config.native.android.push = false;
	generate(&root, &config, &registry, Target::Android, false).unwrap();
	assert_eq!(bytes(&dependencies), b"");
	assert_eq!(
		bytes(&manifest),
		plain,
		"{:?}",
		std::fs::read_to_string(&manifest)
	);
	assert!(!service.exists());
	assert!(!plugins.exists());
	assert_eq!(
		std::fs::read_to_string(&rules).unwrap(),
		"// bridge fixture",
		"the bridge's rules alone"
	);
}

/// With `[native.android.firebase]` a build needs no `google-services.json`:
/// generation writes the resources Google's plugin would have made from it,
/// and lists no plugin. Going back to the file undoes both.
#[test]
fn the_android_firebase_settings_replace_the_google_services_file() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let notifications = root.join("sdk/notifications");
	fixture(
		&notifications.join("android/NotificationsPlugin.kt"),
		"// notifications",
	);
	let mut registry = metadata_registry(
		&root,
		&[serde_json::json!({
			"name": "notifications",
			"android-type": "dev.leptoskit.plugins.notifications.NotificationsPlugin",
			"android-context": true,
		})],
	);
	registry.plugins[0].directory = notifications;
	registry.plugins[0].package_name = "leptoskit_plugin_notifications".into();

	for source in [
		"android/NativePlugin.kt",
		"android/proguard-rules.pro",
		"mobile/LeptosKitView.kt",
	] {
		fixture(&registry.bridge.join(source), "// bridge fixture");
	}

	let app_script = root.join("hosts/android/app/build.gradle.kts");
	let configuration = root.join("hosts/android/app/google-services.json");
	let plugins = root.join(".leptoskit/android/gradle-plugins.txt");
	let values = root.join(".leptoskit/android/res/values/leptoskit_firebase.xml");
	let manifest = root.join(".leptoskit/android/AndroidManifest.xml");
	let template = include_str!("../templates/build.gradle.kts");
	fixture(
		&root.join("hosts/android/app/src/main/AndroidManifest.xml"),
		"<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"><application/></manifest>",
	);
	let mut config = leptoskit_config::LeptoskitConfig::default();
	config.native.android.push = true;
	config.native.android.firebase = Some(leptoskit_config::FirebaseConfig {
		project_id: "my-app-1a2b3".into(),
		app_id: "1:123456789012:android:0a1b2c3d4e5f".into(),
		api_key: "AIza-not_a_key".into(),
	});
	let generate = |config: &leptoskit_config::LeptoskitConfig| {
		generate(&root, config, &registry, Target::Android, false)
	};

	// The values reach the app as resources, so a script that doesn't add
	// them would build an app that never enrolls. The line ending stays, since
	// a Windows checkout of the template ends its lines with CRLF.
	fixture(
		&app_script,
		&template.replace("res.directories += \"../../../.leptoskit/android/res\"", ""),
	);
	let error = generate(&config).unwrap_err().to_string();
	assert!(
		error.contains("res.directories += \"../../../.leptoskit/android/res\""),
		"{error}"
	);
	assert!(!values.exists(), "validation precedes every write");

	// Two sources of settings could name two Firebase projects.
	fixture(&app_script, template);
	fixture(&configuration, "{}");
	let error = generate(&config).unwrap_err().to_string();
	assert!(error.contains("Keep one"), "{error}");
	assert!(!values.exists(), "validation precedes every write");

	std::fs::remove_file(&configuration).unwrap();
	generate(&config).unwrap();
	assert_eq!(
		std::fs::read_to_string(&values).unwrap(),
		"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!-- Generated by leptoskit from \
		 [native.android.firebase]. -->\n<resources>\n    <string name=\"google_app_id\" \
		 translatable=\"false\">1:123456789012:android:0a1b2c3d4e5f</string>\n    <string \
		 name=\"project_id\" translatable=\"false\">my-app-1a2b3</string>\n    <string \
		 name=\"google_api_key\" translatable=\"false\">AIza-not_a_key</string>\n    <string \
		 name=\"gcm_defaultSenderId\" translatable=\"false\">123456789012</string>\n</resources>\n"
	);
	assert!(!plugins.exists(), "Google's plugin has no file to read");
	assert!(configuration_was_declared(&manifest));

	// An app that keeps its file builds as it always did.
	let firebase = config.native.android.firebase.take();
	fixture(&configuration, "{}");
	generate(&config).unwrap();
	assert!(!values.exists());
	assert!(plugins.exists());

	// The settings alone turn nothing on.
	config.native.android.firebase = firebase;
	config.native.android.push = false;
	generate(&config).unwrap();
	assert!(!values.exists());
	assert!(!plugins.exists());
	assert!(!configuration_was_declared(&manifest));
}

/// Push with no Firebase settings at all builds an app that asks Google Play
/// services for its address: none of Firebase's pieces, and a receiver that
/// only Google Play services can reach. An app that has settings gets the
/// opposite, and one that turns push off gets neither.
#[test]
fn android_push_without_firebase_settings_needs_no_firebase() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let notifications = root.join("sdk/notifications");
	fixture(
		&notifications.join("android/NotificationsPlugin.kt"),
		"// notifications",
	);
	let mut registry = metadata_registry(
		&root,
		&[serde_json::json!({
			"name": "notifications",
			"android-type": "dev.leptoskit.plugins.notifications.NotificationsPlugin",
			"android-context": true,
		})],
	);
	registry.plugins[0].directory = notifications;
	registry.plugins[0].package_name = "leptoskit_plugin_notifications".into();

	for source in [
		"android/NativePlugin.kt",
		"android/proguard-rules.pro",
		"mobile/LeptosKitView.kt",
	] {
		fixture(&registry.bridge.join(source), "// bridge fixture");
	}

	let generated = root.join(".leptoskit/android");
	let read = |file: &str| std::fs::read_to_string(generated.join(file)).unwrap();
	let configuration = root.join("hosts/android/app/google-services.json");
	fixture(
		&root.join("hosts/android/app/src/main/AndroidManifest.xml"),
		"<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"><application/></manifest>",
	);
	// The app's script reads nothing Firebase needs, and none of it is asked
	// for.
	fixture(&root.join("hosts/android/app/build.gradle.kts"), "");
	let mut config = leptoskit_config::LeptoskitConfig::default();
	let generate = |config: &leptoskit_config::LeptoskitConfig| {
		generate(&root, config, &registry, Target::Android, false).unwrap();
	};
	generate(&config);
	let plain = read("AndroidManifest.xml");
	assert!(!plain.contains(WEB_PUSH_RECEIVER), "{plain}");

	config.native.android.push = true;
	generate(&config);
	let manifest = read("AndroidManifest.xml");
	assert!(
		manifest.contains(
			"<receiver android:name=\"dev.leptoskit.plugins.notifications.WebPushReceiver\" \
			 android:exported=\"true\" \
			 android:permission=\"com.google.android.c2dm.permission.SEND\">\n<intent-filter><action \
			 android:name=\"com.google.android.c2dm.intent.RECEIVE\"/></intent-filter>\n</receiver>"
		),
		"{manifest}"
	);

	for declared in [
		"<uses-permission android:name=\"com.google.android.c2dm.permission.RECEIVE\"/>",
		"<package android:name=\"com.google.android.gms\"/>",
		"android:value=\"leptoskit.notifications.default\"",
	] {
		assert!(manifest.contains(declared), "{declared} in {manifest}");
	}

	assert!(!manifest.contains(MESSAGING_SERVICE), "{manifest}");
	assert_eq!(read("plugin-dependencies.txt"), "");
	assert_eq!(read("proguard-rules.pro"), "// bridge fixture");
	assert!(!generated.join(GRADLE_PLUGINS_FILE).exists());
	assert!(
		!generated
			.join("sources")
			.join(MESSAGING_SERVICE_FILE)
			.exists()
	);

	// A Firebase project takes over: two routes would each show a push.
	fixture(
		&root.join("hosts/android/app/build.gradle.kts"),
		include_str!("../templates/build.gradle.kts"),
	);
	fixture(&configuration, "{}");
	generate(&config);
	let manifest = read("AndroidManifest.xml");
	assert!(manifest.contains(MESSAGING_SERVICE), "{manifest}");
	assert!(!manifest.contains(WEB_PUSH_RECEIVER), "{manifest}");

	std::fs::remove_file(&configuration).unwrap();
	config.native.android.push = false;
	generate(&config);
	assert_eq!(read("AndroidManifest.xml"), plain);
}

/// The scaffold's Gradle script applies each listed plugin by id. Gradle's
/// Kotlin `apply` takes a script path first — `apply(from, plugin, to)` —
/// so a positional `apply(plugin)` asks Gradle to read a script named
/// `com.google.gms.google-services` and fails the build.
#[test]
fn the_gradle_script_applies_listed_plugins_by_id() {
	let script = include_str!("../templates/build.gradle.kts");
	assert!(
		script.contains("?.forEach { plugin -> apply(plugin = plugin) }"),
		"the template must apply by plugin id"
	);
	assert!(!script.contains("apply(plugin)"));
}

/// Whether the generated manifest declares the messaging service.
fn configuration_was_declared(manifest: &Path) -> bool {
	std::fs::read_to_string(manifest)
		.unwrap()
		.contains(MESSAGING_SERVICE)
}

/// Push on without the notifications plugin, and push on with an app script
/// that predates the generated plugins file, both stop with the fix named.
#[test]
fn the_android_push_configuration_names_what_is_missing() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	fixture(
		&root.join("hosts/android/app/src/main/AndroidManifest.xml"),
		"<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"><application/></manifest>",
	);
	let configuration = root.join("hosts/android/app/google-services.json");
	fixture(&configuration, "{}");
	let mut config = leptoskit_config::LeptoskitConfig::default();
	config.native.android.push = true;
	let registry = metadata_registry(&root, &[]);

	let error = generate(&root, &config, &registry, Target::Android, false)
		.unwrap_err()
		.to_string();
	assert!(error.contains("notifications"), "{error}");

	let notifications = root.join("sdk/notifications");
	fixture(
		&notifications.join("android/NotificationsPlugin.kt"),
		"// notifications",
	);
	let mut plugin: super::super::registry::Plugin = serde_json::from_value(serde_json::json!({
		"name": "notifications",
		"android-type": "dev.leptoskit.plugins.notifications.NotificationsPlugin",
		"android-context": true,
	}))
	.unwrap();
	plugin.directory = notifications;
	plugin.package_name = "leptoskit_plugin_notifications".into();
	let registry = Registry {
		plugins: vec![plugin],
		..metadata_registry(&root, &[])
	};

	// An app script that never reads the generated plugins file cannot
	// apply Google services, so generation stops and names the lines.
	let app_script = root.join("hosts/android/app/build.gradle.kts");
	fixture(&app_script, "plugins { id(\"com.android.application\") }\n");
	let error = generate(&root, &config, &registry, Target::Android, false)
		.unwrap_err()
		.to_string();
	assert!(error.contains("gradle-plugins.txt"), "{error}");
	assert!(error.contains("apply(plugin = it)"), "{error}");
	assert!(
		!root.join(".leptoskit").exists(),
		"validation precedes every generated write"
	);

	// A script scaffolded while the template applied the plugin as a script
	// path reads the file and still cannot build: Gradle would look for a
	// script named after the plugin. Generation names the one-word fix.
	fixture(
		&app_script,
		&include_str!("../templates/build.gradle.kts")
			.replace("apply(plugin = plugin)", "apply(plugin)"),
	);
	let error = generate(&root, &config, &registry, Target::Android, false)
		.unwrap_err()
		.to_string();
	assert!(error.contains("apply(plugin = plugin)"), "{error}");
	assert!(error.contains("as a script"), "{error}");
	assert!(!root.join(".leptoskit").exists());
}

/// Loads the real `leptoskit_plugin_location` runtime metadata and applies
/// `[native.plugin-options.location]` from `config`.
fn location_plugin_for(
	root: &Path,
	config: &leptoskit_config::LeptoskitConfig,
) -> super::super::registry::Plugin {
	let manifest: toml::Table = std::fs::read_to_string(
		Path::new(env!("CARGO_MANIFEST_DIR")).join("../leptoskit_plugin_location/Cargo.toml"),
	)
	.expect("read location Cargo.toml")
	.parse()
	.expect("parse location Cargo.toml");
	let runtime =
		serde_json::to_value(manifest["package"]["metadata"]["leptoskit"]["runtime"].clone())
			.expect("location runtime metadata");
	let directory = root.join("sdk/leptoskit_plugin_location");
	fixture(&directory.join("Package.swift"), "// location package");
	fixture(
		&directory.join("android/LocationPlugin.kt"),
		"// location kotlin",
	);
	let mut plugin = plugin(runtime, &directory, "leptoskit_plugin_location");
	super::super::registry::apply_options(&mut plugin, config).expect("apply location options");
	plugin
}

/// iOS location generation across all three configurations:
/// - setting omitted: requires both purpose strings and adds `location` to
///   `UIBackgroundModes` (unchanged default);
/// - `foreground-only = true`: requires only `NSLocationWhenInUseUsageDescription`
///   and omits the `location` background mode;
/// - `foreground-only = false`: matches the omitted default byte for byte.
#[test]
fn ios_location_generation_covers_default_foreground_only_and_explicit_background() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let bridge = root.join("sdk/leptoskit_bridge_ffi");
	fixture(&bridge.join("Package.swift"), "// bridge");
	fixture(&root.join("hosts/ios/App.swift"), "// app");

	let write_plist = |entries: &[(&str, &str)]| {
		let mut dict = plist::Dictionary::new();

		for (key, value) in entries {
			dict.insert((*key).into(), plist::Value::String((*value).into()));
		}

		let path = root.join("hosts/ios/Info.plist");
		std::fs::create_dir_all(path.parent().unwrap()).unwrap();
		plist::Value::Dictionary(dict).to_file_xml(&path).unwrap();
	};
	let build_registry = |config: &leptoskit_config::LeptoskitConfig| Registry {
		package: "demo".into(),
		plugins: vec![location_plugin_for(&root, config)],
		support: vec![],
		bridge: bridge.clone(),
		target: root.join("target"),
		host_features: vec![],
		devtools_feature: None,
		compiled_feature: None,
		optional_features: crate::native::registry::OptionalHostFeatures::default(),
		missing: Vec::new(),
		scene3d: false,
	};
	let generated_plist_path = root.join(".leptoskit/ios/Info.plist");

	// 1. Default (setting omitted): missing the Always purpose string fails,
	// and providing both generates `UIBackgroundModes = ["location"]`.
	let mut default_config = leptoskit_config::LeptoskitConfig::default();
	default_config.native.plugins = vec!["location".into()];
	write_plist(&[("NSLocationWhenInUseUsageDescription", "Show nearby places.")]);
	let error = generate(
		&root,
		&default_config,
		&build_registry(&default_config),
		Target::IosSimulator,
		false,
	)
	.unwrap_err()
	.to_string();
	assert!(
		error.contains("NSLocationAlwaysAndWhenInUseUsageDescription"),
		"{error}"
	);

	write_plist(&[
		("NSLocationWhenInUseUsageDescription", "Show nearby places."),
		(
			"NSLocationAlwaysAndWhenInUseUsageDescription",
			"Track routes in the background.",
		),
	]);
	generate(
		&root,
		&default_config,
		&build_registry(&default_config),
		Target::IosSimulator,
		false,
	)
	.unwrap();
	let default_bytes = std::fs::read(&generated_plist_path).unwrap();
	let default_plist = plist::Value::from_file(&generated_plist_path)
		.unwrap()
		.into_dictionary()
		.unwrap();
	assert!(default_plist.contains_key("NSLocationWhenInUseUsageDescription"));
	assert!(default_plist.contains_key("NSLocationAlwaysAndWhenInUseUsageDescription"));
	assert_eq!(
		default_plist.get("UIBackgroundModes"),
		Some(&plist::Value::Array(vec![plist::Value::String(
			"location".into()
		)]))
	);

	// 2. Explicit `foreground-only = true`: only WhenInUse is required, and
	// `UIBackgroundModes` does not get `location`.
	let mut fg_config = default_config.clone();
	fg_config.native.plugin_options.insert(
		"location".into(),
		toml::from_str("foreground-only = true").unwrap(),
	);
	write_plist(&[("NSLocationWhenInUseUsageDescription", "Show nearby places.")]);
	generate(
		&root,
		&fg_config,
		&build_registry(&fg_config),
		Target::IosSimulator,
		false,
	)
	.unwrap();
	let fg_plist = plist::Value::from_file(&generated_plist_path)
		.unwrap()
		.into_dictionary()
		.unwrap();
	assert!(fg_plist.contains_key("NSLocationWhenInUseUsageDescription"));
	assert!(!fg_plist.contains_key("NSLocationAlwaysAndWhenInUseUsageDescription"));
	assert!(!fg_plist.contains_key("UIBackgroundModes"));

	// 3. Explicit `foreground-only = false`: generates identically to the
	// omitted default.
	let mut bg_config = default_config;
	bg_config.native.plugin_options.insert(
		"location".into(),
		toml::from_str("foreground-only = false").unwrap(),
	);
	write_plist(&[
		("NSLocationWhenInUseUsageDescription", "Show nearby places."),
		(
			"NSLocationAlwaysAndWhenInUseUsageDescription",
			"Track routes in the background.",
		),
	]);
	generate(
		&root,
		&bg_config,
		&build_registry(&bg_config),
		Target::IosSimulator,
		false,
	)
	.unwrap();
	assert_eq!(std::fs::read(&generated_plist_path).unwrap(), default_bytes);
}

/// Android location generation across all three configurations:
/// - setting omitted: merges all four location permissions (unchanged default);
/// - `foreground-only = true`: merges only coarse and fine location permissions
///   and omits `ACCESS_BACKGROUND_LOCATION` and `FOREGROUND_SERVICE_LOCATION`;
/// - `foreground-only = false`: matches the omitted default byte for byte.
#[test]
fn android_location_generation_covers_default_foreground_only_and_explicit_background() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let bridge = root.join("bridge");

	for source in platform_sources::ANDROID {
		fixture(&bridge.join(source), "// bridge source");
	}
	for source in [
		"android/NativePlugin.kt",
		"android/proguard-rules.pro",
		"mobile/LeptosKitView.kt",
	] {
		fixture(&bridge.join(source), "// bridge fixture");
	}
	fixture(
		&root.join("hosts/android/app/src/main/AndroidManifest.xml"),
		"<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"><application/></manifest>",
	);
	let build_registry = |config: &leptoskit_config::LeptoskitConfig| Registry {
		package: "demo".into(),
		plugins: vec![location_plugin_for(&root, config)],
		support: vec![],
		bridge: bridge.clone(),
		target: root.join("target"),
		host_features: vec![],
		devtools_feature: None,
		compiled_feature: None,
		optional_features: crate::native::registry::OptionalHostFeatures::default(),
		missing: Vec::new(),
		scene3d: false,
	};

	let manifest_path = root.join(".leptoskit/android/AndroidManifest.xml");

	// 1. Default (setting omitted): all four permissions.
	let mut default_config = leptoskit_config::LeptoskitConfig::default();
	default_config.native.plugins = vec!["location".into()];
	generate(
		&root,
		&default_config,
		&build_registry(&default_config),
		Target::Android,
		false,
	)
	.unwrap();
	let default_manifest = std::fs::read_to_string(&manifest_path).unwrap();
	for permission in [
		"android.permission.ACCESS_COARSE_LOCATION",
		"android.permission.ACCESS_FINE_LOCATION",
		"android.permission.ACCESS_BACKGROUND_LOCATION",
		"android.permission.FOREGROUND_SERVICE_LOCATION",
	] {
		assert!(
			default_manifest.contains(permission),
			"default manifest missing {permission}:\n{default_manifest}"
		);
	}

	// 2. Explicit `foreground-only = true`: only coarse and fine permissions.
	let mut fg_config = default_config.clone();
	fg_config.native.plugin_options.insert(
		"location".into(),
		toml::from_str("foreground-only = true").unwrap(),
	);
	generate(
		&root,
		&fg_config,
		&build_registry(&fg_config),
		Target::Android,
		false,
	)
	.unwrap();
	let fg_manifest = std::fs::read_to_string(&manifest_path).unwrap();
	for permission in [
		"android.permission.ACCESS_COARSE_LOCATION",
		"android.permission.ACCESS_FINE_LOCATION",
	] {
		assert!(
			fg_manifest.contains(permission),
			"foreground-only manifest missing {permission}:\n{fg_manifest}"
		);
	}
	for omitted in [
		"android.permission.ACCESS_BACKGROUND_LOCATION",
		"android.permission.FOREGROUND_SERVICE_LOCATION",
	] {
		assert!(
			!fg_manifest.contains(omitted),
			"foreground-only manifest unexpectedly includes {omitted}:\n{fg_manifest}"
		);
	}

	// 3. Explicit `foreground-only = false`: byte-for-byte identical to omitted.
	let mut bg_config = default_config;
	bg_config.native.plugin_options.insert(
		"location".into(),
		toml::from_str("foreground-only = false").unwrap(),
	);
	generate(
		&root,
		&bg_config,
		&build_registry(&bg_config),
		Target::Android,
		false,
	)
	.unwrap();
	assert_eq!(
		std::fs::read_to_string(&manifest_path).unwrap(),
		default_manifest
	);
}
