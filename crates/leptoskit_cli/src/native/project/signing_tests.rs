// Where the generated Xcode project says how a release is signed.

use leptoskit_config::ExportMethod;

use super::*;
use crate::native::signing::IosStyle;

const TEAM: &str = "ABCDE12345";
const SETTINGS: [&str; 4] = [
	"CODE_SIGN_STYLE",
	"DEVELOPMENT_TEAM",
	"CODE_SIGN_IDENTITY",
	"PROVISIONING_PROFILE_SPECIFIER",
];

fn signing(style: IosStyle) -> IosSigning {
	IosSigning {
		team: TEAM.into(),
		method: ExportMethod::AppStoreConnect,
		style,
		bundle_id: "com.example.notes".into(),
	}
}

fn manual(identity: &str, profile: &str) -> IosSigning {
	signing(IosStyle::Manual {
		identity: identity.into(),
		profile: profile.into(),
	})
}

fn project_text(root: &Path, registry: &Registry, signing: Option<&IosSigning>) -> String {
	// A loaded configuration always has a bundle ID; the default one doesn't.
	let config = leptoskit_config::LeptoskitConfig::from_toml(
		"[app]\nplatforms = [\"web\", \"ios\"]\n[native]\npackage_id = \"com.example.tiny\"\n",
		Path::new("tiny"),
	)
	.unwrap();
	ios::generate(root, &config, registry, signing).unwrap();
	std::fs::read_to_string(root.join(".leptoskit/ios/Host.xcodeproj/project.pbxproj")).unwrap()
}

/// Every build configuration in the project that sets a signing setting:
/// its product, its name, and those settings.
fn signed_configurations(project: &str) -> Vec<(String, String, Vec<Option<String>>)> {
	// The parser takes the project's all-digit object ids for numbers.
	let project = project.replace(&"0".repeat(16), &format!("x{}", "0".repeat(16)));
	let project = plist::Value::from_reader_ascii(project.as_bytes()).unwrap();
	let objects = project.as_dictionary().unwrap()["objects"]
		.as_dictionary()
		.unwrap();
	let mut configurations: Vec<_> = objects
		.values()
		.filter_map(plist::Value::as_dictionary)
		.filter(|object| object["isa"].as_string() == Some("XCBuildConfiguration"))
		.filter_map(|object| {
			let settings = object["buildSettings"].as_dictionary()?;
			let text = |name: &str| {
				settings
					.get(name)
					.and_then(plist::Value::as_string)
					.map(str::to_owned)
			};
			let signing: Vec<_> = SETTINGS.into_iter().map(text).collect();

			signing.iter().any(Option::is_some).then(|| {
				(
					text("PRODUCT_NAME").unwrap_or_default(),
					object["name"].as_string().unwrap().to_owned(),
					signing,
				)
			})
		})
		.collect();
	configurations.sort();
	configurations
}

fn app(name: &str, settings: [Option<&str>; 4]) -> (String, String, Vec<Option<String>>) {
	(
		"App".into(),
		name.into(),
		settings
			.into_iter()
			.map(|setting| setting.map(str::to_owned))
			.collect(),
	)
}

/// Xcode refuses a provisioning profile on a Swift package's resource
/// bundle, so only the app's target may name one.
#[test]
fn manual_signing_is_on_the_app_target_s_release_configuration_alone() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let registry = metadata_registry(&root, &[]);
	let automatic = [Some("Automatic"), None, None, None];

	for (identity, profile) in [
		("Apple Distribution", "Notes App Store"),
		(
			r#"Apple Distribution: Zoë "Z" O'Neil \ Søn (ABCDE12345)"#,
			"メモ; [Store] {1} = $x // */",
		),
	] {
		let project = project_text(&root, &registry, Some(&manual(identity, profile)));

		assert_eq!(
			signed_configurations(&project),
			[
				app("Debug", automatic),
				app(
					"Release",
					[Some("Manual"), Some(TEAM), Some(identity), Some(profile)]
				),
			]
		);
	}
}

/// Automatic signing's project is the one every other build gets, also right
/// after a build signed by hand.
#[test]
fn a_build_signed_by_hand_leaves_nothing_for_the_next_one() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let registry = metadata_registry(&root, &[]);
	let unsigned = project_text(&root, &registry, None);
	assert_eq!(unsigned.matches("CODE_SIGN_STYLE = Automatic;").count(), 2);
	assert_eq!(signed_configurations(&unsigned).len(), 2);

	for name in &SETTINGS[1..] {
		assert!(!unsigned.contains(name), "{name}");
	}

	let by_hand = manual("Apple Distribution", "Notes App Store");
	assert_ne!(project_text(&root, &registry, Some(&by_hand)), unsigned);
	let automatic = signing(IosStyle::Automatic { key: None });
	assert_eq!(project_text(&root, &registry, Some(&automatic)), unsigned);

	assert_ne!(project_text(&root, &registry, Some(&by_hand)), unsigned);
	assert_eq!(project_text(&root, &registry, None), unsigned);
}

/// Archives a tiny app with a Swift package that has resources, as
/// `leptoskit build --release` does. `.github/workflows/ios-signing.yml` runs
/// it; it needs a Mac with Xcode, and no certificate or profile.
mod archive {
	use super::*;
	use crate::native::signing::ios_archive;

	const PACKAGE: &str = "Pictures_Pictures";
	/// `xcodebuild`'s exit status when it can't read the project.
	const UNREADABLE: i32 = 74;

	/// The app, the bridge package every app has, and a plugin whose package
	/// has a resource, so Xcode builds a bundle for it.
	fn tiny_app(root: &Path) -> Registry {
		let mut registry = metadata_registry(
			root,
			&[serde_json::json!({
				"name": "pictures", "apple-module": "Pictures", "apple-type": "PicturesPlugin"
			})],
		);
		let bridge = &registry.bridge;
		let package = |name: &str, targets: &str| {
			format!(
				"// swift-tools-version:6.0\nimport PackageDescription\nlet package = \
				 Package(name: \"{name}\", platforms: [.iOS(.v17)], products: [.library(name: \
				 \"{name}\", targets: [\"{name}\"])], targets: [{targets}])\n"
			)
		};
		let files = [
			(
				bridge.join("Package.swift"),
				package(
					"LeptosKitBridge",
					".systemLibrary(name: \"CLeptosKitBridge\", path: \"include\"), .target(name: \
					 \"LeptosKitBridge\", path: \"apple\")",
				),
			),
			(
				bridge.join("include/module.modulemap"),
				"module CLeptosKitBridge { header \"bridge.h\" export * }".into(),
			),
			(bridge.join("include/bridge.h"), "#pragma once\n".into()),
			(
				bridge.join("apple/Bridge.swift"),
				"public struct NativePluginContext {}\n@MainActor public final class \
				 NativeDispatcher {\n  public func register(_ plugin: Any, on bridge: \
				 OpaquePointer) throws {}\n}\n"
					.into(),
			),
			(
				root.join("pictures/Package.swift"),
				package(
					"Pictures",
					".target(name: \"Pictures\", path: \"apple\", resources: \
					 [.process(\"Resources\")])",
				),
			),
			(
				root.join("pictures/apple/Resources/picture.txt"),
				"a picture\n".into(),
			),
			(
				root.join("pictures/apple/Pictures.swift"),
				"import Foundation\npublic struct PicturesPlugin {\n  public let picture = \
				 Bundle.module.url(forResource: \"picture\", withExtension: \"txt\")\n  public \
				 init() {}\n}\n"
					.into(),
			),
			(
				root.join("hosts/ios/App.swift"),
				"import SwiftUI\n@main struct Main: App {\n  var body: some Scene { WindowGroup { \
				 Text(\"Tiny\") } }\n}\n"
					.into(),
			),
			(
				root.join("hosts/ios/Info.plist"),
				include_str!("../templates/Info.plist")
					.replace("__PACKAGE__", "com.example.tiny")
					.replace("__NAME__", "tiny"),
			),
		];

		for (path, content) in files {
			write(&path, &content).unwrap();
		}

		for source in platform_sources::IOS {
			write(&bridge.join(source), "// Not needed here.\n").unwrap();
		}

		let mobile = crate::native::generated_dir(root, Target::Ios).join("mobile");

		for name in ["app.lkb", "codepush.json", "fonts.json", "theme.json"] {
			write(&mobile.join(name), "{}").unwrap();
		}

		registry.plugins[0].directory = root.join("pictures");
		registry.plugins[0].package_name = "pictures".into();
		registry
	}

	/// Runs the release's own `xcodebuild archive`, with `more` arguments, and
	/// returns whether it worked and the errors it printed.
	fn archive(root: &Path, signing: &IosSigning, more: &[&str]) -> (bool, Vec<String>) {
		let tool = ios_archive(root, signing, Some(1)).args(more.iter().copied());
		let mut command = std::process::Command::new(&tool.program);
		command.args(&tool.args).current_dir(root);

		for name in &tool.unset {
			command.env_remove(name);
		}

		let output = command.output().unwrap();
		let text = [output.stdout, output.stderr].concat();
		let text = String::from_utf8_lossy(&text);
		println!("{more:?}: {}\n{text}", output.status);

		if output.status.code() == Some(UNREADABLE) {
			let project = root.join(".leptoskit/ios/Host.xcodeproj/project.pbxproj");
			println!("{}", std::fs::read_to_string(project).unwrap());
		}

		let errors = text
			.lines()
			.filter(|line| line.contains("error:"))
			.map(str::to_owned)
			.collect();
		(output.status.success(), errors)
	}

	fn naming(errors: &[String], target: &str) -> usize {
		errors.iter().filter(|error| error.contains(target)).count()
	}

	#[test]
	#[ignore = "archives with Xcode for a few minutes; ios-signing.yml runs it"]
	fn a_swift_package_with_resources_archives_beside_a_manually_signed_app() {
		let directory = tempfile::tempdir().unwrap();
		let root = directory.path().canonicalize().unwrap();
		let registry = tiny_app(&root);
		let profile = "Tiny \"Störe\" (made up)";
		let made_up = manual("Apple Distribution", profile);
		project_text(&root, &registry, Some(&made_up));

		// No such profile is installed, which is the app's error and only its.
		let (worked, errors) = archive(&root, &made_up, &[]);
		assert!(!worked);
		assert!(naming(&errors, "target 'App'") > 0, "{errors:#?}");
		assert!(naming(&errors, profile) > 0, "{errors:#?}");
		assert_eq!(naming(&errors, "Pictures"), 0, "{errors:#?}");

		// The same settings on the command line reach the package too, so this
		// check can see the error it is for.
		let (worked, errors) = archive(
			&root,
			&made_up,
			&[
				"CODE_SIGN_STYLE=Manual",
				&format!("DEVELOPMENT_TEAM={TEAM}"),
				"CODE_SIGN_IDENTITY=Apple Distribution",
				&format!("PROVISIONING_PROFILE_SPECIFIER={profile}"),
			],
		);
		assert!(!worked);
		assert!(naming(&errors, PACKAGE) > 0, "{errors:#?}");

		// An ad hoc identity needs no certificate or profile, so the archive
		// gets past signing's checks and builds the package.
		let ad_hoc = manual("-", "");
		project_text(&root, &registry, Some(&ad_hoc));
		let (worked, errors) = archive(
			&root,
			&ad_hoc,
			&[
				"AD_HOC_CODE_SIGNING_ALLOWED=YES",
				"PROVISIONING_PROFILE_REQUIRED=NO",
			],
		);
		assert!(worked, "{errors:#?}");
		let app = crate::native::signing::ios_output(&root)
			.join("App.xcarchive/Products/Applications/App.app");
		assert!(
			app.join(format!("{PACKAGE}.bundle/picture.txt")).is_file(),
			"{}",
			app.display()
		);
	}
}
