use std::fmt::Write as _;

use leptoskit_codepush::ReleaseSigningKey;
use leptoskit_codepush::installed::UpdateConfiguration;
use leptoskit_codepush::manifest::bundle_directory_as;

use super::*;

const GRADLE: &str = include_str!("../../native/templates/build.gradle.kts");
const INFO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>example.app</string>
<key>CFBundleShortVersionString</key><string>$(MARKETING_VERSION)</string>
<key>CFBundleVersion</key><string>$(CURRENT_PROJECT_VERSION)</string>
<key>UILaunchScreen</key><dict/>
</dict></plist>"#;

pub(in crate::release) fn public_key() -> String {
	ReleaseSigningKey::from_seed(&[0x5a; 32])
		.public_key()
		.to_hex()
}

fn revision(root: &Path, parent: Option<&str>, platform: &str, build: u64) -> Value {
	release(
		root,
		parent,
		platform,
		build,
		&format!("1.0.{}", build - 1),
		"internal",
	)
}

pub(super) fn release(
	root: &Path,
	parent: Option<&str>,
	platform: &str,
	build: u64,
	version: &str,
	distribution: &str,
) -> Value {
	write(root, ".gitignore", ".leptoskit/\n");

	if platform == "android" {
		write(
			root,
			"platforms/android/app/build.gradle.kts",
			&GRADLE.replace("__PACKAGE__", "example.app"),
		);
	}

	write(
		root,
		&format!("platforms/{platform}/Cargo.toml"),
		"[package]\nname='host'",
	);
	write(
		root,
		"leptoskit.toml",
		&format!(
			r#"
[app]
name="product"
platforms=["{platform}"]
default_platform="{platform}"
version="{version}"
[native]
package_id="example.app"
[targets.phone]
platform="{platform}"
frontend="app"
[frontends.app]
package="product"
render="csr"
[codepush]
enabled=true
server="https://example.invalid"
public_keys=["{}"]
[codepush.native_track]
distribution="{distribution}"
"#,
			public_key()
		),
	);
	write(root, "build.json", &json!({"build":build}).to_string());
	write(
		root,
		"crates/product/src/lib.rs",
		&format!("const BUILD:u64 = {build};"),
	);
	let id = object(root, parent);
	git(root, &["update-ref", "HEAD", &id]);
	json!({"app_id":"example.app","target":"phone","platform":platform,"distribution":distribution,
		"intent":"patch","candidate":{"commit":id,"version":version,"build":build}})
}

// Replace only the SDK invocation. Use the real baseline packer and run the
// producer's Git, target, inventory and descriptor checks and the planner.
fn generated(dir: &Path, request: &Request, plugins: &[&str]) {
	let platform = &request.platform;
	let version = &request.candidate.version;
	let protocol = json!({"guest_abi":1,"bridge":1});

	let plugin_caps: Vec<Value> = plugins
		.iter()
		.map(|name| json!({"name": name, "state": "available"}))
		.collect();

	let capabilities = json!({"format_version":1,"platform":platform,"flavor":platform,"experimental":false,
		"protocol":protocol,"capabilities":[{"id":"host.update.codepush","state":"available"}],"plugins":plugin_caps});
	let shell = format!("mobile-v1/{platform}");

	write(dir, "capabilities.json", &capabilities.to_string());
	write(dir,"mobile/codepush.json",&json!({
		"enabled":true,"app":"product","channel":"","server":"https://example.invalid","allow_http":false,
		"track":{"package_id":request.app_id,"native_version":version,"native_build":request.candidate.build,
			"logical_channel":"production","distribution":request.distribution},
		"public_keys":[public_key()],
		"runtime":{"format_version":2,"abi":1,"plugins":plugins,"shell":shell,"host":capabilities}
	}).to_string());
	write(
		dir,
		"bundle/runtime.json",
		&json!({"format_version":2,"abi":1,"plugins":plugins,"shell":shell,
		"requirements":{"format_version":1,"protocol":protocol,"required":["host.update.codepush"]}})
		.to_string(),
	);

	let size = u8::try_from(8 + version.len()).unwrap();
	assert!(size < 128);
	let mut wasm = b"\0asm\x01\0\0\0\0".to_vec();

	wasm.push(size);
	wasm.extend_from_slice(b"\x07version");
	wasm.extend_from_slice(version.as_bytes());
	fs::write(dir.join("bundle/app.wasm"), wasm).unwrap();
	repack(dir);

	for path in [
		"registrant.rs",
		"lib/libleptoskit_bridge_ffi.a",
		"mobile/fonts.json",
		"mobile/theme.json",
	] {
		write(dir, path, "generated");
	}

	if platform == "ios" {
		write(dir, "Info.plist", INFO);

		for path in [
			"App.entitlements",
			"GeneratedPlugins.swift",
			"Host.xcodeproj/xcshareddata/xcschemes/App.xcscheme",
			"packages/leptoskit_bridge_ffi/Package.swift",
		] {
			write(dir, path, "generated");
		}

		let entitlements =
			serde_json::to_string(dir.join("App.entitlements").to_str().unwrap()).unwrap();
		let mut project = String::new();

		for name in ["Debug", "Release"] {
			let _ = writeln!(
				project,
				"000000000000000000000001 = {{isa = XCBuildConfiguration; name = {name}; \
				 buildSettings = {{ PRODUCT_NAME = App; PRODUCT_BUNDLE_IDENTIFIER = example.app; \
				 MARKETING_VERSION = {version}; CURRENT_PROJECT_VERSION = 1; \
				 CODE_SIGN_ENTITLEMENTS = {entitlements}; }}; }};\n\
				 000000000000000000000002 = {{isa = XCBuildConfiguration; name = {name}; \
				 buildSettings = {{ PRODUCT_NAME = AppUITests; PRODUCT_BUNDLE_IDENTIFIER = \
				 \"example.app.uitests\"; GENERATE_INFOPLIST_FILE = YES; }}; }};"
			);
		}

		write(dir, "Host.xcodeproj/project.pbxproj", &project);
	} else {
		for path in [
			"AndroidManifest.xml",
			"CMakeLists.txt",
			"ndk-path.txt",
			"proguard-rules.pro",
			"sources/GeneratedPlugins.kt",
			"sources/NativePlugin.kt",
			"sources/LeptosKitView.kt",
		] {
			write(dir, path, "generated");
		}
		write(dir, "abi.txt", "arm64-v8a");
		write(dir, "plugin-dependencies.txt", "");
		write(
			dir,
			"version.properties",
			&format!(
				"# Generated by leptoskit from app.version.\nversionName={version}\nversionCode=1\n"
			),
		);
	}
}

fn repack(dir: &Path) {
	let mut update: UpdateConfiguration =
		serde_json::from_slice(&fs::read(dir.join("mobile/codepush.json")).unwrap()).unwrap();
	let track = update.track.as_ref().unwrap();
	update.channel = track.channel(&update.app, &update.runtime).unwrap();
	write(
		dir,
		"mobile/codepush.json",
		&serde_json::to_string(&update).unwrap(),
	);
	bundle_directory_as(
		&dir.join("bundle"),
		&dir.join("mobile/app.lkb"),
		&update.app,
		&update.channel,
		track.native_version.clone(),
		0,
	)
	.unwrap();
}

pub(super) fn capture(
	root: &Path,
	dir: &Path,
	input: &Value,
	out: &str,
	edit: impl FnOnce(&Path),
) -> Result<Value> {
	capture_with_plugins(root, dir, input, out, &[], edit)
}

fn capture_with_plugins(
	root: &Path,
	dir: &Path,
	input: &Value,
	out: &str,
	plugins: &[&str],
	edit: impl FnOnce(&Path),
) -> Result<Value> {
	write(dir, "input.json", &input.to_string());
	let generated_dir = root
		.join(".leptoskit")
		.join(input["platform"].as_str().unwrap());
	let pin = evidence::capture(
		root,
		&dir.join("input.json"),
		&dir.join("data.json"),
		out,
		|request| {
			generated(&generated_dir, request, plugins);
			edit(&generated_dir);
			Ok(())
		},
	);

	if generated_dir.is_dir() {
		fs::remove_dir_all(generated_dir).unwrap();
	}

	Ok(serde_json::to_value(pin?)?)
}

pub(in crate::release) fn strict_request(root: &Path, dir: &Path, platform: &str) -> Value {
	write(dir, "data.json", r#"{"schema":1}"#);
	let mut first = revision(root, None, platform, 1);
	first["intent"] = json!("bootstrap");
	first["candidate"]["evidence"] = capture(root, dir, &first, "first", |_| {}).unwrap();
	let mut next = revision(root, first["candidate"]["commit"].as_str(), platform, 2);
	next["shipped"] = first["candidate"].clone();
	next["candidate"]["evidence"] = capture(root, dir, &next, "second", |_| {}).unwrap();
	next
}

pub(in crate::release) fn strict_next(root: &Path, dir: &Path, prior: &Value) -> Value {
	let build = prior["candidate"]["build"].as_u64().unwrap() + 1;
	let mut next = revision(
		root,
		prior["candidate"]["commit"].as_str(),
		prior["platform"].as_str().unwrap(),
		build,
	);
	next["shipped"] = prior["shipped"].clone();
	next["previous"] = prior["candidate"].clone();
	next["candidate"]["evidence"] =
		capture(root, dir, &next, &format!("build-{build}"), |_| {}).unwrap();
	next
}

// The history tests read pins relative to their synthetic repository's .git.
pub(super) fn pin(root: &Path, input: &mut Value) {
	let store = tempfile::tempdir().unwrap();
	let dir = &store.path().canonicalize().unwrap();
	let root = &root.canonicalize().unwrap();
	write(dir, "data.json", r#"{"schema":1}"#);
	let id = input["candidate"]["commit"].as_str().unwrap().to_owned();
	git(root, &["update-ref", "HEAD", &id]);
	input["candidate"]["evidence"] = capture(root, dir, input, &id, |_| {}).unwrap();
	fs::rename(dir.join(&id), root.join(".git").join(id)).unwrap();
}

#[test]
fn same_platform_targets_keep_store_builds_isolated_from_internal_evidence() -> Result<()> {
	for (platform, store) in [("ios", "app-store"), ("android", "google-play")] {
		let repo = repo();
		let root = &repo.path().canonicalize()?;
		// Exercise both directions: the iOS test target must opt in, and
		// the Android store target must opt out of a legacy root policy.
		let root_policy = if platform == "android" {
			format!(
				"enabled=true\nserver='https://legacy.invalid'\npublic_keys=['{}']",
				public_key()
			)
		} else {
			"enabled=false".into()
		};
		let mut previous = None;
		let mut input = Value::Null;
		for build in 1..=2 {
			let parent = previous
				.as_ref()
				.and_then(|prior: &Value| prior["commit"].as_str());
			input = revision(root, parent, platform, build);
			let manifest = fs::read_to_string(root.join("leptoskit.toml"))?
				.replace("[codepush.", "[targets.phone.codepush.")
				.replace(
					"[codepush]",
					&format!(
						r#"
[codepush]
{root_policy}
[targets.store]
platform="{platform}"
frontend="app"
[targets.store.codepush]
enabled=false
[targets.phone.codepush]"#
					),
				);
			write(root, "leptoskit.toml", &manifest);
			input["candidate"]["commit"] = json!(object(root, parent));
			if let Some(prior) = previous.take() {
				input["shipped"] = prior;
			} else {
				input["intent"] = json!("bootstrap");
			}
			pin(root, &mut input);
			previous = Some(input["candidate"].clone());
		}
		assert_eq!(decide(root, &input)?.route, Route::Ota);
		let mut public = input.clone();
		public["distribution"] = json!(store);
		public["candidate"]["evidence"] = Value::Null;
		public["shipped"]["evidence"] = Value::Null;
		assert!(
			decide(root, &public)
				.unwrap_err()
				.to_string()
				.contains("distribution differs")
		);
		public["target"] = json!("store");
		let plan = decide(root, &public)?;
		assert_eq!(plan.route, Route::Store);
		assert!(plan.reasons.contains(&"codepush_disabled"));
		assert!(plan.ota.is_none());
		let dir = tempfile::tempdir()?;
		let dir = &dir.path().canonicalize()?;
		write(dir, "data.json", r#"{"schema":1}"#);
		// The generator fixture deliberately emits the internal policy.
		// It cannot be archived as a store build on the same platform.
		public["distribution"] = json!("internal");
		assert!(
			capture(root, dir, &public, "wrong", |_| {})
				.unwrap_err()
				.to_string()
				.contains("configuration differs")
		);
		assert!(!dir.join("wrong").exists());
		let manifest = fs::read_to_string(root.join("leptoskit.toml"))?;
		write(
			root,
			"leptoskit.toml",
			&manifest.replace("https://example.invalid", "https://other.invalid"),
		);
		input["candidate"]["commit"] = json!(object(root, input["shipped"]["commit"].as_str()));
		input["candidate"]["evidence"] = Value::Null;
		let changed = decide(root, &input)?;
		assert_eq!(changed.route, Route::Reject);
		assert!(changed.reasons.contains(&"native_change"));
	}
	Ok(())
}

#[test]
fn each_device_receipt_is_both_a_candidate_and_a_future_host() {
	for (platform, permission) in [
		("ios", "App.entitlements"),
		("android", "AndroidManifest.xml"),
	] {
		let repo = repo();
		let root = &repo.path().canonicalize().unwrap();
		let store = tempfile::tempdir().unwrap();
		let dir = &store.path().canonicalize().unwrap();
		let mut next = strict_request(root, dir, platform);
		let decide = |input: &Value| {
			plan(root, dir, serde_json::from_value(input.clone()).unwrap()).unwrap()
		};
		let result = decide(&next);
		assert_eq!(result.route, Route::Ota);
		let ota = result.ota.unwrap();
		let shipped: UpdateConfiguration =
			serde_json::from_slice(&evidence::read_pinned(dir, &ota.codepush).unwrap()).unwrap();
		assert_eq!(ota.channel, shipped.channel);
		assert_eq!(ota.app, "product");
		assert!(
			evidence::read_pinned(dir, &ota.wasm)
				.unwrap()
				.ends_with(b"1.0.1")
		);
		assert_eq!(ota.runtime.path, Path::new("second/runtime.json"));
		let inventory = fs::read_to_string(dir.join("second/native/inputs.json")).unwrap();
		assert!(inventory.contains(permission));
		assert!(
			!inventory.contains("app.wasm") && !inventory.contains("libleptoskit_bridge_ffi.a")
		);
		next["candidate"]["evidence"] = capture(root, dir, &next, "changed", |path| {
			write(path, permission, "changed");
		})
		.unwrap();
		let result = decide(&next);
		assert_eq!(result.route, Route::Reject);
		assert!(result.reasons.contains(&"generated_native_change"));
		// The new build can run this guest, but the shipped host cannot.
		next["candidate"]["evidence"] = capture(root, dir, &next, "new-runtime", |path| {
			for file in [
				"capabilities.json",
				"mobile/codepush.json",
				"bundle/runtime.json",
			] {
				let contents = fs::read_to_string(path.join(file)).unwrap();
				write(
					path,
					file,
					&contents.replace("\"bridge\":1", "\"bridge\":2"),
				);
			}
			repack(path);
		})
		.unwrap();
		let result = decide(&next);
		assert_eq!(result.route, Route::Reject);
		assert!(result.reasons.contains(&"runtime_change"));
		write(dir, "data.json", r#"{"schema":2}"#);
		next["candidate"]["evidence"] = capture(root, dir, &next, "schema", |_| {}).unwrap();
		let result = decide(&next);
		assert_eq!(result.route, Route::Reject);
		assert!(result.reasons.contains(&"data_change"));
		write(dir, "first/host.json", "{}");
		assert!(plan(root, dir, serde_json::from_value(next).unwrap()).is_err());
	}
}

#[test]
fn strict_pins_cannot_cross_requests_or_native_tracks() {
	let repo = repo();
	let root = &repo.path().canonicalize().unwrap();
	let store = tempfile::tempdir().unwrap();
	let dir = &store.path().canonicalize().unwrap();
	let input = strict_request(root, dir, "android");
	let decide = |input: &Value| plan(root, dir, serde_json::from_value(input.clone()).unwrap());
	for (key, value) in [
		("app_id", "example.other"),
		("distribution", "direct"),
		("target", "other"),
	] {
		let mut replay = input.clone();
		replay[key] = json!(value);
		assert!(decide(&replay).is_err());
	}
	for (pointer, value) in [
		("/app", json!("other")),
		("/track/native_build", json!(3)),
		("/track/native_version", json!("2.0.0")),
		("/track/logical_channel", json!("staging")),
		("/track/distribution", json!("direct")),
		("/track/package_id", json!("example.other")),
		("/runtime/host/flavor", json!("android-x86_64")),
	] {
		assert!(
			capture(root, dir, &input, "bad", |path| {
				let mut update: Value =
					serde_json::from_slice(&fs::read(path.join("mobile/codepush.json")).unwrap())
						.unwrap();
				*update.pointer_mut(pointer).unwrap() = value;
				write(path, "mobile/codepush.json", &update.to_string());
				repack(path);
			})
			.is_err(),
			"{pointer}"
		);
	}

	let mut third = strict_next(root, dir, &input);
	assert_eq!(decide(&third).unwrap().route, Route::Ota);
	third["previous"] = Value::Null;
	assert!(decide(&third).is_err());
	let mut major = release(
		root,
		input["candidate"]["commit"].as_str(),
		"android",
		4,
		"2.0.0",
		"internal",
	);
	major["shipped"] = input["shipped"].clone();
	major["intent"] = json!("major");
	major["candidate"]["evidence"] = capture(root, dir, &major, "major", |_| {}).unwrap();
	let result = decide(&major).unwrap();
	assert_eq!(result.route, Route::Store);
	assert!(result.ota.is_none());
	for file in [
		"second/app.wasm",
		"first/codepush.json",
		"second/runtime.json",
	] {
		let bytes = fs::read(dir.join(file)).unwrap();
		write(dir, file, "swapped");
		assert!(decide(&input).is_err(), "{file}");
		fs::write(dir.join(file), bytes).unwrap();
	}
}

#[test]
fn ios_evidence_requires_an_unambiguous_generated_bundle_identity() -> Result<()> {
	let repo = repo();
	let root = &repo.path().canonicalize()?;
	let store = tempfile::tempdir()?;
	let dir = &store.path().canonicalize()?;
	write(dir, "data.json", r#"{"schema":1}"#);

	let input = revision(root, None, "ios", 1);
	let variable = INFO.replace("example.app", "$(PRODUCT_BUNDLE_IDENTIFIER)");
	capture(root, dir, &input, "variable", |path| {
		write(path, "Info.plist", &variable);
	})?;

	let inventory: Value =
		serde_json::from_slice(&fs::read(dir.join("variable/native/inputs.json"))?)?;
	assert_eq!(inventory["Info.plist"], hash_bytes(variable.as_bytes()));

	for bad in [
		"not a plist".into(),
		INFO.replace("example.app", "another.app"),
		INFO.replace("example.app", "$(PRODUCT_BUNDLE_IDENTIFIER).other"),
		INFO.replace("CFBundleIdentifier", "CFBundleName"),
		INFO.replace("$(MARKETING_VERSION)", "1.0.0"),
		INFO.replace("$(CURRENT_PROJECT_VERSION)", "1"),
		INFO.replace(
			"<key>CFBundleIdentifier</key>",
			"<key>CFBundleIdentifier</key><string>other.app</string><key>CFBundleIdentifier</key>",
		),
		INFO.replace(
			"<key>UILaunchScreen</key><dict/>",
			"<key>CFBundleIdentifier-iphoneos</key><string>other.app</string>",
		),
	] {
		assert!(
			capture(root, dir, &input, "bad", |path| write(
				path,
				"Info.plist",
				&bad
			))
			.is_err(),
			"{bad}"
		);
	}
	for setting in [
		"PRODUCT_BUNDLE_IDENTIFIER = other.app;",
		"CURRENT_PROJECT_VERSION = 7;",
	] {
		assert!(
			capture(root, dir, &input, "bad", |path| {
				write(path, "Info.plist", &variable);
				let file = "Host.xcodeproj/project.pbxproj";
				let project = fs::read_to_string(path.join(file)).unwrap();
				write(path, file, &format!("{project}{setting}"));
			})
			.is_err()
		);
	}
	assert!(!dir.join("bad").exists());
	Ok(())
}

fn ios_config_line(name: &str, settings: &str) -> String {
	format!(
		"000000000000000000000003 = {{isa = XCBuildConfiguration; name = {name}; buildSettings = {{ {settings} }}; }};\n"
	)
}

fn ios_extension_pair(name: &str, bundle_id: &str, version: &str, entitlements: &str) -> String {
	let settings = format!(
		"PRODUCT_NAME = {name}; PRODUCT_BUNDLE_IDENTIFIER = {bundle_id}; \
		 APPLICATION_EXTENSION_API_ONLY = YES; MARKETING_VERSION = {version}; \
		 CURRENT_PROJECT_VERSION = 1;{entitlements}"
	);
	format!(
		"{}{}",
		ios_config_line("Debug", &settings),
		ios_config_line("Release", &settings)
	)
}

fn quoted_pbx_path(path: &Path) -> String {
	serde_json::to_string(path.to_str().unwrap()).unwrap()
}

#[test]
fn ios_evidence_accepts_app_only_and_rejects_unconfigured_extensions() -> Result<()> {
	let repo = repo();
	let root = &repo.path().canonicalize()?;
	let store = tempfile::tempdir()?;
	let dir = &store.path().canonicalize()?;
	write(dir, "data.json", r#"{"schema":1}"#);

	let generated_ios = root.join(".leptoskit/ios");
	let app_ent = quoted_pbx_path(&generated_ios.join("App.entitlements"));
	let widget_ent = format!(
		" CODE_SIGN_ENTITLEMENTS = {};",
		quoted_pbx_path(&generated_ios.join("Widgets/Widgets.entitlements"))
	);
	let safari_pair = ios_extension_pair(
		"SafariExtension",
		"example.app.SafariExtension",
		"1.0.0",
		"",
	);
	let widget_pair = ios_extension_pair("Widgets", "example.app.widgets", "1.0.0", &widget_ent);
	let file = "Host.xcodeproj/project.pbxproj";
	let app_only = revision(root, None, "ios", 1);

	let edit_app = |name: &str, edit: &dyn Fn(&Path, &str) -> String| {
		capture(root, dir, &app_only, name, |path| {
			let project = fs::read_to_string(path.join(file)).unwrap();
			write(path, file, &edit(path, &project));
		})
	};

	// App-only with no entitlements file or setting is valid.
	edit_app("no-entitlements", &|path, project| {
		fs::remove_file(path.join("App.entitlements")).unwrap();
		project.replace(&format!(" CODE_SIGN_ENTITLEMENTS = {app_ent};"), "")
	})?;

	assert!(
		edit_app("bad", &|path, project| {
			fs::remove_file(path.join("App.entitlements")).unwrap();
			project.replace(
				&format!(" CODE_SIGN_ENTITLEMENTS = {app_ent};"),
				" EXTRA = \"CODE_SIGN_ENTITLEMENTS\";",
			)
		})
		.is_err()
	);

	let app_dup = ios_config_line(
		"Debug",
		&format!(
			"PRODUCT_NAME = App; PRODUCT_BUNDLE_IDENTIFIER = example.app; \
			 MARKETING_VERSION = 1.0.0; CURRENT_PROJECT_VERSION = 1; \
			 CODE_SIGN_ENTITLEMENTS = {app_ent};"
		),
	);

	// Reject unconfigured extensions, duplicate Debug, masked keys, mismatched or
	// one-sided app entitlements, and odd/duplicate UI test configs.
	for bad in [safari_pair, widget_pair, app_dup] {
		assert!(
			edit_app("bad", &|path, project| {
				write(path, "Widgets/Widgets.entitlements", "generated");
				format!("{project}{bad}")
			})
			.is_err()
		);
	}

	let app_ent_setting = format!(" CODE_SIGN_ENTITLEMENTS = {app_ent};");
	let mutations: &[(&str, &str)] = &[
		(
			"PRODUCT_NAME = App;",
			"PRODUCT_NAME = App; OTHER_PRODUCT_NAME = X;",
		),
		(
			"PRODUCT_NAME = App;",
			"PRODUCT_NAME = App; EXTRA = \"MARKETING_VERSION\";",
		),
		(
			"PRODUCT_NAME = App;",
			"PRODUCT_NAME = App; EXTRA = \"PRODUCT_BUNDLE_IDENTIFIER = example.app;\";",
		),
		(&app_ent, "\"/other/App.entitlements\""),
		(&app_ent_setting, ""),
		(
			"name = Release; buildSettings = { PRODUCT_NAME = AppUITests;",
			"name = Debug; buildSettings = { PRODUCT_NAME = AppUITests;",
		),
	];

	for &(from, to) in mutations {
		assert!(
			edit_app("bad", &|_, project| project.replacen(from, to, 1)).is_err(),
			"{from}"
		);
	}

	assert!(
		edit_app("bad", &|_, project| {
			project
				.lines()
				.filter(|l| !l.contains("Release") || !l.contains("AppUITests"))
				.collect::<Vec<_>>()
				.join("\n")
		})
		.is_err()
	);
	assert!(!dir.join("bad").exists());
	Ok(())
}

#[test]
fn ios_evidence_accepts_only_configured_widget_targets() -> Result<()> {
	let repo = repo();
	let root = &repo.path().canonicalize()?;
	let store = tempfile::tempdir()?;
	let dir = &store.path().canonicalize()?;
	write(dir, "data.json", r#"{"schema":1}"#);

	let mut req = revision(root, None, "ios", 1);
	let mut manifest = fs::read_to_string(root.join("leptoskit.toml"))?;
	manifest = manifest.replace(
		"package_id=\"example.app\"",
		"package_id=\"example.app\"\nplugins=[\"home-widgets\"]",
	);
	manifest.push_str(
		"\n[native.ios]\napp-group=\"group.example.app\"\n\
		 [[native.widgets]]\nkind=\"status\"\nname=\"Status\"\ndescription=\"Status\"\nsizes=[\"small\"]\n",
	);
	write(root, "leptoskit.toml", &manifest);
	let commit = object(root, None);
	git(root, &["update-ref", "HEAD", &commit]);
	req["candidate"]["commit"] = json!(commit);

	let generated_ios = root.join(".leptoskit/ios");
	let app_ent = quoted_pbx_path(&generated_ios.join("App.entitlements"));
	let widget_ent = format!(
		" CODE_SIGN_ENTITLEMENTS = {};",
		quoted_pbx_path(&generated_ios.join("Widgets/Widgets.entitlements"))
	);
	let widgets = ios_extension_pair("Widgets", "example.app.widgets", "1.0.0", &widget_ent);
	let safari = ios_extension_pair(
		"SafariExtension",
		"example.app.SafariExtension",
		"1.0.0",
		"",
	);
	let file = "Host.xcodeproj/project.pbxproj";
	let plugins = &["home-widgets"];

	let edit_widget = |name: &str, with_widget_file: bool, edit: &dyn Fn(&Path, &str) -> String| {
		capture_with_plugins(root, dir, &req, name, plugins, |path| {
			if with_widget_file {
				write(path, "Widgets/Widgets.entitlements", "generated");
			}

			let project = fs::read_to_string(path.join(file)).unwrap();
			write(path, file, &edit(path, &project));
		})
	};

	edit_widget("widgets-ok", true, &|_, p| format!("{p}{widgets}"))?;
	assert!(edit_widget("bad", false, &|_, p| format!("{p}{widgets}")).is_err());
	assert!(
		edit_widget("bad", true, &|path, p| {
			fs::remove_file(path.join("App.entitlements")).unwrap();
			format!("{p}{widgets}")
		})
		.is_err()
	);
	assert!(
		edit_widget("bad", true, &|_, p| {
			format!(
				"{}{widgets}",
				p.replacen(&format!(" CODE_SIGN_ENTITLEMENTS = {app_ent};"), "", 1)
			)
		})
		.is_err()
	);

	for bad in [
		ios_extension_pair("Widgets", "example.app.widgets", "1.0.0", ""),
		widgets.replace(
			&widget_ent,
			" CODE_SIGN_ENTITLEMENTS = \"/other/Widgets.entitlements\";",
		),
		widgets.replace("example.app.widgets", "example.app.other"),
		widgets.replace("MARKETING_VERSION = 1.0.0;", "MARKETING_VERSION = 1.0.1;"),
		widgets.replace(
			"CURRENT_PROJECT_VERSION = 1;",
			"CURRENT_PROJECT_VERSION = 2;",
		),
		widgets.replace("APPLICATION_EXTENSION_API_ONLY = YES; ", ""),
		widgets.replace("name = Release;", "name = Debug;"),
		format!("{widgets}{safari}"),
	] {
		assert!(
			edit_widget("bad", true, &|_, p| format!("{p}{bad}")).is_err(),
			"{bad}"
		);
	}

	assert!(!dir.join("bad").exists());
	Ok(())
}

#[test]
fn android_evidence_accepts_only_the_literal_debug_suffix() -> Result<()> {
	let repo = repo();
	let root = &repo.path().canonicalize()?;
	let store = tempfile::tempdir()?;
	let dir = &store.path().canonicalize()?;
	write(dir, "data.json", r#"{"schema":1}"#);

	let mut input = revision(root, None, "android", 1);
	fs::rename(root.join("platforms/android"), root.join("android"))?;
	let script = GRADLE
		.replace("__PACKAGE__", "example.app")
		.replace("../../../.leptoskit/", "../../.leptoskit/")
		.replace(
			"buildTypes {",
			"buildTypes {\n        debug {\n            applicationIdSuffix = \".kitdebug\"\n        }",
		);

	let mut check = |source: &str, name: &str| {
		write(root, "android/app/build.gradle.kts", source);
		let commit = object(root, None);
		git(root, &["update-ref", "HEAD", &commit]);
		input["candidate"]["commit"] = json!(commit);
		capture(root, dir, &input, name, |_| {
			assert_eq!(name, "valid", "reject before preparing a host");
		})
	};

	check(&script, "valid")?;

	for bad in [
		script.replace("debug {", "release {"),
		script.replace(".kitdebug", ".other"),
		script.replace("debug {", "getByName(\"debug\") {"),
		script.replace("release {", "release { applicationIdSuffix = \".other\""),
		script.replace("release {", "release {\n initWith(debug)"),
		script.replace(
			"applicationId = ",
			"applicationId = \"example.app\"\n applicationId = ",
		),
		script.replace("applicationId = ", "applicationId = suffix + "),
		script.replace(
			"applicationId = ",
			"applicationId = \"other.app\"\n namespace = ",
		),
		script.replace("applicationId = ", "// applicationId = "),
		format!("{script}\nandroid.defaultConfig.applicationId = \"other.app\""),
		format!("/*\n{script}\n*/"),
	] {
		assert!(check(&bad, "bad").is_err());
	}

	assert!(!dir.join("bad").exists());
	Ok(())
}

#[test]
fn incomplete_stale_or_ambiguous_builds_leave_no_receipt() {
	let repo = repo();
	let root = &repo.path().canonicalize().unwrap();
	let store = tempfile::tempdir().unwrap();
	let dir = &store.path().canonicalize().unwrap();
	let input = revision(root, None, "ios", 1);
	let rejected = || panic!("must reject before invoking native tools");
	write(dir, "data.json", "{}");
	assert!(capture(root, dir, &input, "bad", |_| rejected()).is_err());

	write(dir, "data.json", r#"{"schema":1}"#);
	assert!(capture(root, dir, &input, "../escape", |_| rejected()).is_err());
	write(root, ".leptoskit/ios/old", "stale");
	assert!(capture(root, dir, &input, "bad", |_| rejected()).is_err());
	write(root, "dirty", "edit");
	assert!(capture(root, dir, &input, "bad", |_| rejected()).is_err());
	fs::remove_file(root.join("dirty")).unwrap();
	for file in [
		"Info.plist",
		"App.entitlements",
		"registrant.rs",
		"mobile/app.lkb",
		"capabilities.json",
		"mobile/codepush.json",
		"bundle/runtime.json",
	] {
		assert!(
			capture(root, dir, &input, "bad", |path| fs::remove_file(
				path.join(file)
			)
			.unwrap())
			.is_err(),
			"{file}"
		);
	}
	for file in [
		"bundle/app.wasm",
		"Host.xcodeproj/project.pbxproj",
		"capabilities.json",
	] {
		assert!(capture(root, dir, &input, "bad", |path| write(path, file, "stale")).is_err());
	}
	#[cfg(unix)]
	assert!(
		capture(root, dir, &input, "bad", |path| std::os::unix::fs::symlink(
			dir,
			path.join("linked")
		)
		.unwrap())
		.is_err()
	);
	assert!(!dir.join("bad").exists());
	revision(root, input["candidate"]["commit"].as_str(), "ios", 2);
	assert!(capture(root, dir, &input, "old-head", |_| rejected()).is_err());
}
