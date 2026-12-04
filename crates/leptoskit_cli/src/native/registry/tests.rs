mod capability_tests {
	include!("capability_tests.rs");
}
mod service_tests {
	include!("service_tests.rs");
}
mod async_tests {
	include!("async_tests.rs");
}
mod platform_tests {
	include!("platform_tests.rs");
}
use leptoskit_config::LeptoskitConfig;
use serde_json::json;

use super::*;

fn metadata(kind: &str) -> Metadata {
	serde_json::from_value(json!({
			"target_directory": "/target",
			"workspace_members": ["app"],
			"packages": [
				{"id":"app", "name":"app", "manifest_path":"/app/Cargo.toml", "metadata":{},
				 "dependencies":[{"name":"leptoskit_bridge_ffi","rename":"ffi","kind":null},{"name":"echo","rename":"renamed_echo","kind":null}]},
				{"id":"ffi", "name":"leptoskit_bridge_ffi", "manifest_path":"/sdk/ffi/Cargo.toml", "metadata":{}},
				{"id":"echo", "name":"echo", "manifest_path":"/sdk/echo/Cargo.toml",
					"metadata":{"leptoskit":{"runtime":{"name":"echo", "rust-type":kind}}}},
				{"id":"transitive", "name":"hidden", "manifest_path":"/sdk/hidden/Cargo.toml",
					"metadata":{"leptoskit":{"runtime":{"name":"hidden", "rust-type":"Plugin"}}}}
			],
			"resolve":{"nodes":[{"id":"app","deps":[{"name":"ffi","pkg":"ffi"},{"name":"renamed_echo","pkg":"echo"}]}]}
		})).unwrap()
}

#[test]
fn registers_selected_direct_dependencies_using_their_cargo_alias() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	let registry = resolve_metadata(metadata("Plugin"), &config).unwrap();
	assert_eq!(registry.host_features, [] as [String; 0]);
	assert_eq!(registry.plugins[0].crate_name, "renamed_echo");
	assert_eq!(registry.bridge, Path::new("/sdk/ffi"));
	config.native.plugins.clear();

	assert!(
		resolve_metadata(metadata("Plugin"), &config)
			.unwrap()
			.plugins
			.is_empty()
	);

	config.native.plugins = vec!["hidden".into()];
	assert!(resolve_metadata(metadata("Plugin"), &config).is_err());
	config.native.plugins = vec!["echo".into(), "echo".into()];
	assert!(resolve_metadata(metadata("Plugin"), &config).is_err());
}

/// Only a bridge that has the `compiled` feature runs machine code, so a
/// build against an older one leaves it out; the feature goes under the
/// app's own key for the bridge.
#[test]
fn only_a_bridge_with_the_compiled_feature_runs_machine_code() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	let registry = resolve_metadata(metadata("Plugin"), &config).unwrap();
	assert_eq!(registry.compiled_feature, None);

	let mut value = metadata("Plugin");
	value.packages[1]
		.features
		.insert("compiled".into(), vec!["app".into()]);
	let registry = resolve_metadata(value, &config).unwrap();
	assert_eq!(registry.compiled_feature.as_deref(), Some("ffi/compiled"));
}

/// The test app, depending on `leptoskit_3d` built with `features`.
fn scene_metadata(features: &[&str]) -> Metadata {
	let mut metadata = metadata("Plugin");
	metadata.packages.push(
		serde_json::from_value(json!({
			"id": "scene3d", "name": "leptoskit_3d", "manifest_path": "/sdk/3d/Cargo.toml",
			"metadata": {}
		}))
		.unwrap(),
	);
	metadata.resolve.nodes.push(
		serde_json::from_value(json!({"id": "scene3d", "deps": [], "features": features})).unwrap(),
	);
	metadata
}

#[test]
fn apps_that_draw_scenes_get_the_bridge_s_scene3d_feature() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	// Every app has the protocol, through the `Scene3d` element.
	let registry = resolve_metadata(scene_metadata(&[]), &config).unwrap();
	assert!(!registry.scene3d);
	assert_eq!(registry.host_features, [] as [String; 0]);

	for feature in ["guest", "web", "renderer"] {
		let registry = resolve_metadata(scene_metadata(&[feature]), &config).unwrap();
		assert!(registry.scene3d, "{feature}");

		assert_eq!(
			registry.host_features,
			["ffi/scene3d"],
			"the bridge's alias"
		);
	}
}

#[test]
fn rejects_expressions_in_generated_type_paths() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	assert!(resolve_metadata(metadata("Plugin::new(); panic!()"), &config).is_err());
	assert!(resolve_metadata(metadata("module::Plugin"), &config).is_ok());
}

#[test]
fn validates_factory_paths_and_rejects_ambiguous_constructors() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	let mut factory = metadata("Plugin");
	let runtime = factory.packages[2]
		.metadata
		.pointer_mut("/leptoskit/runtime")
		.unwrap()
		.as_object_mut()
		.unwrap();
	runtime.remove("rust-type");
	runtime.insert("rust-factory".into(), json!("storage::from_app_dirs"));
	assert!(resolve_metadata(factory, &config).is_ok());

	for path in ["factory(); panic!()", "factory()", "::factory"] {
		let mut factory = metadata("Plugin");
		let runtime = factory.packages[2]
			.metadata
			.pointer_mut("/leptoskit/runtime")
			.unwrap()
			.as_object_mut()
			.unwrap();
		runtime.remove("rust-type");
		runtime.insert("rust-factory".into(), json!(path));
		assert!(resolve_metadata(factory, &config).is_err());
	}

	let mut ambiguous = metadata("Plugin");
	ambiguous.packages[2]
		.metadata
		.pointer_mut("/leptoskit/runtime")
		.unwrap()
		.as_object_mut()
		.unwrap()
		.insert("rust-factory".into(), json!("from_app_dirs"));
	assert!(resolve_metadata(ambiguous, &config).is_err());
}

fn support_metadata() -> Metadata {
	let mut metadata = metadata("Plugin");
	metadata.resolve.nodes[0]
		.deps
		.push(serde_json::from_value(json!({"name":"hidden","pkg":"transitive"})).unwrap());
	for (id, module) in [
		("shared", "SharedNative"),
		("dev", "DevNative"),
		("unselected", "OtherNative"),
		("wrapper", "WrapperNative"),
	] {
		metadata.packages.push(
				serde_json::from_value(json!({
					"id": id, "name": id, "manifest_path": std::env::temp_dir().join("leptoskit-native-support").join(id).join("Cargo.toml"),
					"metadata": {"leptoskit": {"native-support": {"apple-module": module, "android": true}}}
				}))
				.unwrap(),
			);
	}
	for value in [
		json!({"id":"echo","deps":[
			{"name":"shared","pkg":"shared","dep_kinds":[{"kind":null}]},
			{"name":"wrapper","pkg":"wrapper","dep_kinds":[{"kind":null}]},
			{"name":"dev","pkg":"dev","dep_kinds":[{"kind":"dev"},{"kind":"build"}]}
		]}),
		json!({"id":"wrapper","deps":[{"name":"shared","pkg":"shared"}]}),
		json!({"id":"transitive","deps":[{"name":"unselected","pkg":"unselected"}]}),
	] {
		metadata
			.resolve
			.nodes
			.push(serde_json::from_value(value).unwrap());
	}
	metadata
}

#[test]
fn support_packages_follow_only_selected_normal_dependency_closures() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	let registry = resolve_metadata(support_metadata(), &config).unwrap();
	assert_eq!(
		registry
			.support
			.iter()
			.map(|helper| helper.package_name.as_str())
			.collect::<Vec<_>>(),
		["shared", "wrapper"]
	);
	assert_eq!(registry.plugins.len(), 1);
	config.native.plugins.clear();
	assert!(
		resolve_metadata(support_metadata(), &config)
			.unwrap()
			.support
			.is_empty()
	);
}

#[test]
fn android_source_dependencies_use_resolved_normal_cargo_aliases() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];

	for (alias, works) in [("shared_sources", true), ("shared", false), ("dev", false)] {
		let mut metadata = support_metadata();
		metadata.packages[2].metadata = json!({
			"leptoskit": {"runtime": {
				"name": "echo", "rust-service-factory": "from_app_dirs",
				"android-type": "dev.example.Echo", "android-source-dependencies": [alias]
			}}
		});
		for package in &mut metadata.packages[4..] {
			package.metadata = json!({});
		}
		metadata.resolve.nodes[1].deps[0].name = "shared_sources".into();

		let result = resolve_for_target(metadata, &config, Some(Target::Android));

		if works {
			let registry = result.unwrap();
			assert_eq!(registry.support.len(), 1);
			assert_eq!(registry.support[0].package_name, "shared");
			assert!(registry.support[0].android);
			assert!(registry.support[0].apple_module.is_none());
		} else {
			let message = result.err().unwrap().to_string();
			assert!(message.contains(&format!("Android source dependency `{alias}`")));
		}
	}

	let mut metadata = metadata("Plugin");
	metadata.packages[2].metadata = json!({
		"leptoskit": {"runtime": {
			"name": "echo", "rust-service-factory": "from_app_dirs",
			"android-type": "dev.example.Echo", "android-source-dependencies": ["android_only"]
		}}
	});
	let registry = resolve_for_target(metadata, &config, Some(Target::Ios)).unwrap();
	assert!(registry.support.is_empty());
}

#[test]
fn support_rejects_duplicate_paths_modules_and_invalid_metadata() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	let mut duplicate_path = support_metadata();
	duplicate_path
		.packages
		.iter_mut()
		.find(|package| package.id == "wrapper")
		.unwrap()
		.manifest_path = std::env::temp_dir().join("leptoskit-native-support/shared/Cargo.toml");
	assert!(resolve_metadata(duplicate_path, &config).is_err());

	for module in ["SharedNative", "../Outside", "LeptosKitBridge"] {
		let mut metadata = support_metadata();
		metadata
			.packages
			.iter_mut()
			.find(|package| package.id == "wrapper")
			.unwrap()
			.metadata = json!({"leptoskit": {"native-support": {"apple-module": module}}});
		assert!(resolve_metadata(metadata, &config).is_err());
	}

	let mut invalid_path = support_metadata();
	invalid_path
		.packages
		.iter_mut()
		.find(|package| package.id == "wrapper")
		.unwrap()
		.manifest_path = "/sdk/../other/Cargo.toml".into();
	assert!(resolve_metadata(invalid_path, &config).is_err());
}

#[test]
fn apple_context_requires_a_complete_native_implementation() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	for (module, kind, valid) in [
		(None, None, false),
		(Some("Echo"), None, false),
		(None, Some("EchoPlugin"), false),
		(Some("Echo"), Some("EchoPlugin"), true),
	] {
		let mut metadata = metadata("Plugin");
		metadata.packages[2].metadata = json!({
			"leptoskit": {"runtime": {
				"name": "echo", "apple-context": true,
				"apple-module": module, "apple-type": kind
			}}
		});
		assert_eq!(resolve_metadata(metadata, &config).is_ok(), valid);
	}
}

/// The generated iOS and macOS registrants construct each Swift plugin as
/// `Type(context: context)` or `Type()`, following `apple-context`. A
/// disagreement compiles until an app selects the plugin, so check every crate
/// that declares an Apple type.
#[test]
fn apple_context_matches_the_swift_initialiser() {
	// Known disagreements outside this change: each declares
	// `apple-context = true` while its Swift type offers only `init()`, so an
	// app that selects one still fails to compile. Settling whether each wants
	// `NativePluginContext` is a separate decision; delete an entry once the
	// crate agrees.
	const KNOWN: &[&str] = &[
		"leptoskit_plugin_live_photo", // `LivePhotoPlugin`: `public init()`
		"leptoskit_plugin_maps",       // `MapsPlugin`: `public init()`
		"leptoskit_plugin_video_thumbnails", // `VideoThumbnailsPlugin`: `public init() {}`
	];

	let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
		.parent()
		.and_then(Path::parent)
		.expect("the CLI crate lives in the workspace")
		.join("crates");
	let mut manifests: Vec<PathBuf> = std::fs::read_dir(&crates)
		.unwrap()
		.filter_map(|entry| Some(entry.ok()?.path().join("Cargo.toml")))
		.filter(|manifest| manifest.is_file())
		.collect();
	manifests.sort();
	let mut mismatches = Vec::new();

	for manifest in manifests {
		let directory = manifest.parent().unwrap();
		let name = directory.file_name().unwrap().to_string_lossy();

		if KNOWN.contains(&name.as_ref()) {
			continue;
		}

		let document: toml::Value =
			toml::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();
		let Some(runtime) = document
			.get("package")
			.and_then(|package| package.get("metadata"))
			.and_then(|metadata| metadata.get("leptoskit"))
			.and_then(|leptoskit| leptoskit.get("runtime"))
		else {
			continue;
		};
		let Some(ty) = runtime.get("apple-type").and_then(toml::Value::as_str) else {
			continue;
		};
		let context = runtime
			.get("apple-context")
			.and_then(toml::Value::as_bool)
			.unwrap_or(false);
		let Some((path, source)) = swift_type(&directory.join("apple"), ty) else {
			mismatches.push(format!(
				"{name}: `apple-type = {ty}` has no Swift declaration"
			));
			continue;
		};
		let context_init = source.contains("init(context:");

		if context && !context_init {
			mismatches.push(format!(
				"{name}: `apple-context = true` but {} has no `init(context:`",
				path.display()
			));
		} else if !context && context_init && !source.contains("init()") {
			mismatches.push(format!(
				"{name}: `apple-context = false` but {} only initialises from a context",
				path.display()
			));
		}
	}

	assert!(
		mismatches.is_empty(),
		"apple-context disagrees with the Swift plugin types:\n{}",
		mismatches.join("\n")
	);
}

/// The Swift file in `directory` that declares `ty`, with its source.
fn swift_type(directory: &Path, ty: &str) -> Option<(PathBuf, String)> {
	let name = ty.rsplit('.').next().unwrap();
	let mut files = Vec::new();
	swift_files(directory, &mut files);

	for file in files {
		let Ok(source) = std::fs::read_to_string(&file) else {
			continue;
		};
		let declares = ["actor", "class", "enum", "struct"].iter().any(|keyword| {
			let declaration = format!("{keyword} {name}");
			source.match_indices(&declaration).any(|(start, _)| {
				!source[start + declaration.len()..]
					.starts_with(|character: char| character.is_alphanumeric() || character == '_')
			})
		});

		if declares {
			return Some((file, source));
		}
	}

	None
}

fn swift_files(directory: &Path, files: &mut Vec<PathBuf>) {
	let Ok(entries) = std::fs::read_dir(directory) else {
		return;
	};

	for entry in entries.flatten() {
		let path = entry.path();
		if path.is_dir() {
			swift_files(&path, files);
		} else if path
			.extension()
			.is_some_and(|extension| extension == "swift")
		{
			files.push(path);
		}
	}
}

#[test]
fn arkts_plugins_need_an_identifier_type_for_their_context() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	for (kind, context, valid) in [
		(Some("EchoPlugin"), true, true),
		(Some("EchoPlugin"), false, true),
		(Some("../EchoPlugin"), false, false),
		(Some("Echo.Plugin"), false, false),
		(None, true, false),
	] {
		let mut metadata = metadata("Plugin");
		metadata.packages[2].metadata = json!({
			"leptoskit": {"runtime": {
				"name": "echo", "harmonyos-type": kind, "harmonyos-context": context
			}}
		});
		assert_eq!(
			resolve_metadata(metadata, &config).is_ok(),
			valid,
			"{kind:?}"
		);
	}
}

#[test]
fn worker_metadata_requires_a_rust_implementation() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	let mut metadata = metadata("Plugin");
	metadata.packages[2].metadata = json!({"leptoskit":{"runtime":{"name":"echo","rust-worker":true,"apple-module":"Echo","apple-type":"Echo"}}});
	assert!(resolve_metadata(metadata, &config).is_err());
}

#[test]
fn validates_android_query_actions_before_generating_xml() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	for (action, valid) in [
		("android.intent.action.TTS_SERVICE", true),
		("single", false),
		("android.action\"><invalid", false),
	] {
		let mut metadata = metadata("Plugin");
		metadata.packages[2]
			.metadata
			.pointer_mut("/leptoskit/runtime")
			.unwrap()
			.as_object_mut()
			.unwrap()
			.insert("android-query-actions".into(), json!([action]));
		assert_eq!(resolve_metadata(metadata, &config).is_ok(), valid);
	}
}

#[test]
fn validates_android_receivers_before_generating_xml() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];

	for (receiver, valid) in [
		(json!({"name": "dev.example.AlarmReceiver"}), true),
		(
			json!({"name": "dev.example.Boot", "actions": ["android.intent.action.BOOT_COMPLETED"]}),
			true,
		),
		(json!({"name": "Receiver"}), true),
		(json!({"name": "dev.example.Receiver\"/><x"}), false),
		(json!({"name": "dev..Receiver"}), false),
		(
			json!({"name": "dev.example.Boot", "actions": ["BOOT"]}),
			false,
		),
		(
			json!({"name": "dev.example.Boot", "actions": ["android.action\"><invalid"]}),
			false,
		),
		(json!({"name": "dev.example.Boot", "exported": true}), true),
		(
			json!({"actions": ["android.intent.action.BOOT_COMPLETED"]}),
			false,
		),
	] {
		let mut metadata = metadata("Plugin");
		metadata.packages[2]
			.metadata
			.pointer_mut("/leptoskit/runtime")
			.unwrap()
			.as_object_mut()
			.unwrap()
			.insert("android-receivers".into(), json!([receiver]));
		assert_eq!(
			resolve_metadata(metadata, &config).is_ok(),
			valid,
			"{receiver}"
		);
	}
}

#[test]
fn validates_android_intent_schemes_and_complete_metadata_before_generating_xml() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];

	for (query, valid) in [
		(
			json!({"action":"android.intent.action.VIEW", "scheme":"solana-wallet"}),
			true,
		),
		(
			json!({"action":"android.intent.action.VIEW", "scheme":"wallet+v1.test"}),
			true,
		),
		(json!({"action":"single", "scheme":"solana-wallet"}), false),
		(
			json!({"action":"android.intent.action.VIEW", "scheme":""}),
			false,
		),
		(
			json!({"action":"android.intent.action.VIEW", "scheme":"1wallet"}),
			false,
		),
		(
			json!({"action":"android.intent.action.VIEW", "scheme":"wallet:/"}),
			false,
		),
		(
			json!({"action":"android.intent.action.VIEW", "scheme":"wallet\"><invalid"}),
			false,
		),
		(json!({"action":"android.intent.action.VIEW"}), false),
		(
			json!({"action":"android.intent.action.VIEW", "scheme":"wallet", "host":"example"}),
			false,
		),
	] {
		let mut metadata = metadata("Plugin");
		metadata.packages[2]
			.metadata
			.pointer_mut("/leptoskit/runtime")
			.unwrap()
			.as_object_mut()
			.unwrap()
			.insert("android-query-intents".into(), json!([query]));
		assert_eq!(resolve_metadata(metadata, &config).is_ok(), valid);
	}
}

#[test]
fn validates_android_components_and_apple_background_keys() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];

	let runtime = |extra: serde_json::Value| {
		let mut metadata = metadata("Plugin");
		let object = metadata.packages[2]
			.metadata
			.pointer_mut("/leptoskit/runtime")
			.unwrap()
			.as_object_mut()
			.unwrap();

		for (key, value) in extra.as_object().unwrap() {
			object.insert(key.clone(), value.clone());
		}

		metadata
	};

	// Valid service and receiver declarations.
	let valid = json!({
		"android-services": [{"name":"dev.leptoskit.plugins.background.BackgroundService",
			"foreground-service-type":"dataSync|health"}],
		"android-receivers": [{"name":"dev.leptoskit.plugins.background.BootReceiver",
			"exported":false, "actions":["android.intent.action.BOOT_COMPLETED"]}],
		"apple-background-modes": ["fetch", "processing"],
		"apple-bg-task-identifiers": ["dev.leptoskit.background.refresh"]
	});
	assert!(resolve_metadata(runtime(valid), &config).is_ok());

	for (key, value, ok) in [
		(
			"android-services",
			json!([{"name":"no-dots", "foreground-service-type":"dataSync"}]),
			false,
		),
		(
			"android-services",
			json!([{"name":"dev.Bad", "foreground-service-type":"data sync"}]),
			false,
		),
		(
			"android-services",
			json!([{"name":"dev.Bad", "foreground-service-type":"dataSync|"}]),
			false,
		),
		(
			"android-receivers",
			json!([{"name":"dev.Bad", "actions":["single"]}]),
			false,
		),
		("apple-background-modes", json!(["fetch mode"]), false),
		("apple-bg-task-identifiers", json!(["no-dots"]), false),
	] {
		let mut metadata = metadata("Plugin");
		metadata.packages[2]
			.metadata
			.pointer_mut("/leptoskit/runtime")
			.unwrap()
			.as_object_mut()
			.unwrap()
			.insert(key.into(), value);
		assert_eq!(resolve_metadata(metadata, &config).is_ok(), ok, "{key}");
	}
}

#[test]
fn validates_required_apple_keys_and_maven_coordinates_before_generation() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	for (field, value, valid) in [
		(
			"apple-usage-descriptions",
			"NSUserTrackingUsageDescription",
			true,
		),
		(
			"apple-usage-descriptions",
			"NSMicrophoneUsageDescription",
			true,
		),
		("apple-usage-descriptions", "NSUsageDescription", false),
		("apple-usage-descriptions", "CFBundleIdentifier", false),
		(
			"apple-usage-descriptions",
			"NSUserTrackingUsageDescription\n",
			false,
		),
		("apple-usage-descriptions", "NS<key>UsageDescription", false),
		(
			"android-dependencies",
			"com.google.android.play:review:2.0.2",
			true,
		),
		(
			"android-dependencies",
			"org.example:library-ktx:1.2.0-RC1",
			true,
		),
		(
			"android-dependencies",
			"org.example:library:1.0-SNAPSHOT",
			true,
		),
		("android-dependencies", "org..example:library:1.0", false),
		("android-dependencies", ":library:1.0", false),
		("android-dependencies", "org.example::1.0", false),
		("android-dependencies", "org.example:library:", false),
		(
			"android-dependencies",
			"org.example:library:1.0:classifier",
			false,
		),
		("android-dependencies", "org.example:library:1.0@aar", false),
		("android-dependencies", "org.example:library:+", false),
		("android-dependencies", "org.example:library:1.+", false),
		(
			"android-dependencies",
			"org.example:library:latest.release",
			false,
		),
		("android-dependencies", "org.example:library:[1,2)", false),
		(
			"android-dependencies",
			"org.example:library:1.0\");exec(\"bad",
			false,
		),
		(
			"android-dependencies",
			"org.example:library:${version}",
			false,
		),
		(
			"android-dependencies",
			"org.example:library:1.0\nbad",
			false,
		),
		(
			"android-dependencies",
			"org.example:library:1.0\\bad",
			false,
		),
	] {
		let mut metadata = metadata("Plugin");
		metadata.packages[2]
			.metadata
			.pointer_mut("/leptoskit/runtime")
			.unwrap()
			.as_object_mut()
			.unwrap()
			.insert(field.into(), json!([value]));
		assert_eq!(
			resolve_metadata(metadata, &config).is_ok(),
			valid,
			"{field}: {value}"
		);
	}
}

#[test]
fn selects_the_workspace_application_instead_of_a_same_named_dependency() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	let mut metadata = metadata("Plugin");
	metadata.workspace_members = vec!["app".into()];
	metadata.packages.insert(0, serde_json::from_value(json!({
			"id":"another-app-version", "name":"app", "manifest_path":"/registry/app/Cargo.toml", "metadata":{}
		})).unwrap());
	metadata.resolve.nodes.insert(
		0,
		serde_json::from_value(json!({
			"id":"another-app-version", "deps":[]
		}))
		.unwrap(),
	);
	assert_eq!(
		resolve_metadata(metadata, &config).unwrap().plugins[0].name,
		"echo"
	);
}

#[test]
fn desktop_runners_build_without_the_plugins_they_cannot_host() {
	let mut config = LeptoskitConfig::default();
	config.native.plugins = vec!["http".into(), "secure-store".into()];
	config
		.native
		.plugin_options
		.insert("http".into(), toml::Table::new());

	for target in [Target::Windows, Target::Tui] {
		let (desktop, skipped) = without_plugins(&config, target).unwrap();
		assert_eq!(desktop.native.plugins, [] as [String; 0]);
		assert!(desktop.native.plugin_options.is_empty());
		assert_eq!(skipped, "http, secure-store");
	}

	// The Linux runner hosts plugins, so it resolves them like the mobile
	// hosts do.
	for target in [Target::Ios, Target::Android, Target::Macos, Target::Linux] {
		assert!(without_plugins(&config, target).is_none());
	}

	config.native.plugins.clear();
	assert!(without_plugins(&config, Target::Windows).is_none());
}

/// A registry with `plugins` and nothing else, for helpers that only read
/// plugin fields.
fn pod_registry(plugins: Vec<Plugin>) -> Registry {
	Registry {
		package: "app".into(),
		plugins,
		support: Vec::new(),
		bridge: PathBuf::from("/sdk/ffi"),
		target: PathBuf::from("/target"),
		host_features: Vec::new(),
		devtools_feature: None,
		compiled_feature: None,
		missing: Vec::new(),
		scene3d: false,
	}
}

#[test]
fn validates_plugin_cocoa_pods_before_generation() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];

	let mut valid = metadata("Plugin");
	valid.packages[2]
		.metadata
		.pointer_mut("/leptoskit/runtime")
		.unwrap()
		.as_object_mut()
		.unwrap()
		.insert(
			"apple-pods".into(),
			json!([
				{"name": "FirebaseCore"},
				{"name": "GoogleUtilities/UserDefaults", "version": "~> 8.0"},
			]),
		);
	let registry = resolve_metadata(valid, &config).unwrap();
	let pods = registry.apple_pods().unwrap();
	assert_eq!(pods["FirebaseCore"].as_deref(), None);
	assert_eq!(
		pods["GoogleUtilities/UserDefaults"].as_deref(),
		Some("~> 8.0")
	);

	for (name, version) in [
		("", None),
		("../Escape", None),
		("FirebaseCore'; system('rm')", None),
		("FirebaseCore", Some("~> 12.0'")),
		("FirebaseCore", Some("")),
	] {
		let mut invalid = metadata("Plugin");
		invalid.packages[2]
			.metadata
			.pointer_mut("/leptoskit/runtime")
			.unwrap()
			.as_object_mut()
			.unwrap()
			.insert(
				"apple-pods".into(),
				json!([{"name": name, "version": version}]),
			);
		assert!(
			resolve_metadata(invalid, &config).is_err(),
			"accepted {name:?} {version:?}"
		);
	}
}

#[test]
fn merged_pods_agree_or_reject_conflicting_requirements() {
	let plugin = |pods: serde_json::Value| {
		serde_json::from_value::<Plugin>(json!({"name": "pods", "apple-pods": pods})).unwrap()
	};
	let agreeing = pod_registry(vec![
		plugin(json!([{"name": "FirebaseCore", "version": "~> 12.0"}])),
		plugin(json!([{"name": "FirebaseCore"}, {"name": "FirebaseMessaging"}])),
	]);
	let merged = agreeing.apple_pods().unwrap();
	assert_eq!(merged["FirebaseCore"].as_deref(), Some("~> 12.0"));
	assert_eq!(merged["FirebaseMessaging"].as_deref(), None);

	let conflicting = pod_registry(vec![
		plugin(json!([{"name": "FirebaseCore", "version": "~> 12.0"}])),
		plugin(json!([{"name": "FirebaseCore", "version": "13.0"}])),
	]);
	assert!(conflicting.apple_pods().is_err());
}

#[test]
fn validates_android_file_providers_before_generating_xml() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	let valid = json!({"class": "dev.example.Provider", "authority-suffix": "example.share", "paths": "example_paths"});
	for (field, value, accepted) in [
		("class", "dev.example.Provider", true),
		("class", "Provider", false),
		("class", "dev.example.\"Provider", false),
		("authority-suffix", "example.share_2", true),
		("authority-suffix", "Example", false),
		("authority-suffix", "example..share", false),
		("authority-suffix", "example\"/>", false),
		("paths", "example_paths", true),
		("paths", "../paths", false),
		("paths", "Paths", false),
		("paths", "", false),
	] {
		let mut provider = valid.clone();
		provider[field] = json!(value);
		let mut metadata = metadata("Plugin");
		metadata.packages[2]
			.metadata
			.pointer_mut("/leptoskit/runtime")
			.unwrap()
			.as_object_mut()
			.unwrap()
			.insert("android-file-providers".into(), json!([provider]));
		assert_eq!(
			resolve_metadata(metadata, &config).is_ok(),
			accepted,
			"{field} = {value}"
		);
	}
}

#[test]
fn validates_entitlements_query_packages_and_activities_before_generation() {
	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["echo".into()];
	let activity = |extra: serde_json::Value| {
		let mut activity = json!({
			"name": "dev.example.Rationale",
			"exported": true,
			"intent-filters": [{"actions": ["androidx.health.ACTION_SHOW_PERMISSIONS_RATIONALE"]}]
		});
		for (key, value) in extra.as_object().unwrap() {
			activity[key] = value.clone();
		}
		json!([activity])
	};

	for (field, value, valid) in [
		(
			"apple-entitlements",
			json!(["com.apple.developer.healthkit"]),
			true,
		),
		(
			"apple-entitlements",
			json!(["com.apple.developer.healthkit.background-delivery"]),
			true,
		),
		("apple-entitlements", json!(["healthkit"]), false),
		("apple-entitlements", json!(["com.apple.</key>"]), false),
		(
			"android-query-packages",
			json!(["com.google.android.apps.healthdata"]),
			true,
		),
		("android-query-packages", json!(["healthdata"]), false),
		("android-query-packages", json!(["com.example\"/>"]), false),
		("android-activities", activity(json!({})), true),
		(
			"android-activities",
			activity(json!({"theme": "@android:style/Theme.NoDisplay"})),
			true,
		),
		(
			"android-activities",
			activity(json!({"theme": "@style/App.Translucent"})),
			true,
		),
		(
			"android-activities",
			activity(json!({"theme": "Theme.NoDisplay"})),
			false,
		),
		(
			"android-activities",
			activity(json!({
				"target-activity": "dev.example.Other",
				"permission": "android.permission.START_VIEW_PERMISSION_USAGE"
			})),
			true,
		),
		(
			"android-activities",
			activity(json!({
				"target-activity": "dev.example.Other",
				"theme": "@style/Theme"
			})),
			false,
		),
		(
			"android-activities",
			activity(json!({"name": "Rationale"})),
			false,
		),
		(
			"android-activities",
			activity(json!({"permission": "a.b\" evil=\"c"})),
			false,
		),
		(
			"android-activities",
			activity(json!({"intent-filters": [{"actions": []}]})),
			false,
		),
		(
			"android-activities",
			activity(json!({"intent-filters": [{"actions": ["a.b"], "categories": ["c"]}]})),
			false,
		),
		(
			"android-activities",
			activity(json!({"process": ":health"})),
			false,
		),
	] {
		let mut metadata = metadata("Plugin");
		metadata.packages[2]
			.metadata
			.pointer_mut("/leptoskit/runtime")
			.unwrap()
			.as_object_mut()
			.unwrap()
			.insert(field.into(), value.clone());
		assert_eq!(
			resolve_metadata(metadata, &config).is_ok(),
			valid,
			"{field}: {value}"
		);
	}
}

/// A plugin declaring `[package.metadata.leptoskit.runtime.background]` keeps
/// its background requirements by default (option omitted or
/// `foreground-only = false`) and omits them only when
/// `[native.plugin-options.<name>]` sets `foreground-only = true`.
#[test]
fn background_metadata_follows_the_foreground_only_plugin_option() {
	let manifest: toml::Table = std::fs::read_to_string(
		Path::new(env!("CARGO_MANIFEST_DIR")).join("../leptoskit_plugin_location/Cargo.toml"),
	)
	.expect("read location manifest")
	.parse()
	.expect("parse location manifest");
	let runtime =
		serde_json::to_value(manifest["package"]["metadata"]["leptoskit"]["runtime"].clone())
			.expect("location runtime metadata");

	let location_metadata = || {
		let mut value = metadata("Plugin");
		value.packages[2].name = "leptoskit_plugin_location".into();
		value.packages[2].metadata = json!({"leptoskit": {"runtime": runtime.clone()}});
		value
	};

	let mut config = LeptoskitConfig::default();
	config.app.name = "app".into();
	config.native.plugins = vec!["location".into()];

	// Setting omitted: unchanged default with both iOS strings, location
	// background mode, and all four Android permissions.
	let default_registry = resolve_metadata(location_metadata(), &config).unwrap();
	let default_plugin = &default_registry.plugins[0];
	assert_eq!(
		default_plugin.apple_usage_descriptions,
		[
			"NSLocationWhenInUseUsageDescription",
			"NSLocationAlwaysAndWhenInUseUsageDescription",
		]
	);
	assert_eq!(default_plugin.apple_background_modes, ["location"]);
	assert_eq!(
		default_plugin.android_permissions,
		[
			"android.permission.ACCESS_COARSE_LOCATION",
			"android.permission.ACCESS_FINE_LOCATION",
			"android.permission.ACCESS_BACKGROUND_LOCATION",
			"android.permission.FOREGROUND_SERVICE_LOCATION",
		]
	);

	// Explicit `foreground-only = true`: only foreground requirements remain.
	config.native.plugin_options.insert(
		"location".into(),
		toml::from_str("foreground-only = true").unwrap(),
	);
	let fg_registry = resolve_metadata(location_metadata(), &config).unwrap();
	let fg_plugin = &fg_registry.plugins[0];
	assert_eq!(
		fg_plugin.apple_usage_descriptions,
		["NSLocationWhenInUseUsageDescription"]
	);
	assert!(fg_plugin.apple_background_modes.is_empty());
	assert_eq!(
		fg_plugin.android_permissions,
		[
			"android.permission.ACCESS_COARSE_LOCATION",
			"android.permission.ACCESS_FINE_LOCATION",
		]
	);

	// Explicit `foreground-only = false` and an empty table keep background
	// requirements identical to omitting the setting.
	for options in ["foreground-only = false", ""] {
		config
			.native
			.plugin_options
			.insert("location".into(), toml::from_str(options).unwrap());
		let registry = resolve_metadata(location_metadata(), &config).unwrap();
		let plugin = &registry.plugins[0];
		assert_eq!(
			plugin.apple_usage_descriptions, default_plugin.apple_usage_descriptions,
			"{options}"
		);
		assert_eq!(
			plugin.apple_background_modes, default_plugin.apple_background_modes,
			"{options}"
		);
		assert_eq!(
			plugin.android_permissions, default_plugin.android_permissions,
			"{options}"
		);
	}

	// Unknown keys and non-boolean values are rejected clearly.
	for (options, expected) in [
		("background = false", "foreground-only"),
		("foreground-only = \"yes\"", "boolean"),
	] {
		config
			.native
			.plugin_options
			.insert("location".into(), toml::from_str(options).unwrap());
		let error = resolve_metadata(location_metadata(), &config)
			.err()
			.unwrap_or_else(|| panic!("accepted {options}"))
			.to_string();
		assert!(error.contains(expected), "{options}: {error}");
	}

	// Invalid background metadata entries and empty background tables fail
	// before generation.
	config.native.plugin_options.clear();
	for background in [
		json!({}),
		json!({"apple-usage-descriptions": ["CFBundleIdentifier"]}),
		json!({"apple-background-modes": ["bad mode"]}),
		json!({"android-permissions": ["android.permission.BAD\"XML"]}),
	] {
		let mut bad = location_metadata();
		bad.packages[2].metadata["leptoskit"]["runtime"]["background"] = background.clone();
		assert!(
			resolve_metadata(bad, &config).is_err(),
			"accepted {background}"
		);
	}

	// Async plugins cannot also declare `runtime.background`.
	let mut async_with_bg = metadata("Plugin");
	async_with_bg.packages[2].metadata = json!({
		"leptoskit": {"runtime": {
			"name": "echo",
			"rust-factory": "from_config",
			"rust-async": true,
			"background": {"apple-background-modes": ["location"]}
		}}
	});
	config.native.plugins = vec!["echo".into()];
	config
		.native
		.plugin_options
		.insert("echo".into(), toml::Table::new());
	assert!(resolve_metadata(async_with_bg, &config).is_err());
}
