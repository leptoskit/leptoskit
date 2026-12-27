use super::*;

fn config() -> leptoskit_config::LeptoskitConfig {
	leptoskit_config::LeptoskitConfig::from_toml(
		"[native]\npackage_id = \"dev.example.app\"\norientation = \"portrait\"",
		Path::new("demo"),
	)
	.unwrap()
}

#[test]
fn android_portrait_applies_to_the_launchers_in_the_checked_in_wrapper() {
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let registry = metadata_registry(&root, &[]);
	let mut config = config();
	let portrait = config.native.orientation.take();
	let owned = root.join("android/app/src/main/AndroidManifest.xml");
	let generated = root.join(".leptoskit/android/AndroidManifest.xml");
	fixture(&root.join("android/Cargo.toml"), "");

	for source in [
		"android/proguard-rules.pro",
		"android/NativePlugin.kt",
		"mobile/LeptosKitView.kt",
	] {
		fixture(&registry.bridge.join(source), "// bridge fixture");
	}

	for override_attribute in ["", " a:screenOrientation = 'fullSensor'"] {
		let source = format!(
			r#"<manifest xmlns:a="http://schemas.android.com/apk/res/android">
			  <application>
			    <activity a:name="dev.example.app.MainActivity"{override_attribute}>
			      <intent-filter>
			        <action a:name="android.intent.action.MAIN"/>
			        <category a:name="android.intent.category.LAUNCHER"/>
			      </intent-filter>
			    </activity>
			    <activity a:name=".AlternateActivity"/>
			    <activity a:name=".SettingsActivity" a:screenOrientation="landscape"/>
			    <activity-alias a:name=".Alternate" a:targetActivity="dev.example.app.AlternateActivity">
			      <intent-filter>
			        <action a:name="android.intent.action.MAIN"/>
			        <category a:name="android.intent.category.LAUNCHER"/>
			      </intent-filter>
			    </activity-alias>
			  </application>
			</manifest>"#
		);
		// Every Android build also lays out from right to left; see `with_rtl`.
		let unoriented = source.replace("<application>", r#"<application a:supportsRtl="true">"#);
		fixture(&owned, &source);
		generate(&root, &config, &registry, Target::Android, false).unwrap();
		assert_eq!(std::fs::read_to_string(&generated).unwrap(), unoriented);

		config.native.orientation = portrait;
		generate(&root, &config, &registry, Target::Android, false).unwrap();
		let manifest = std::fs::read_to_string(&generated).unwrap();
		let document = roxmltree::Document::parse(&manifest).unwrap();
		let namespace = "http://schemas.android.com/apk/res/android";
		let orientation = |name: &str| {
			document
				.descendants()
				.find(|node| node.attribute((namespace, "name")) == Some(name))
				.unwrap()
				.attribute((namespace, "screenOrientation"))
		};
		assert_eq!(
			orientation("dev.example.app.MainActivity"),
			Some("portrait")
		);
		assert_eq!(orientation(".AlternateActivity"), Some("portrait"));

		assert_eq!(orientation(".SettingsActivity"), Some("landscape"));
		assert_eq!(orientation(".Alternate"), None);

		for target in [Target::Android, Target::AndroidX86_64] {
			generate(&root, &config, &registry, target, false).unwrap();
			assert_eq!(std::fs::read_to_string(&generated).unwrap(), manifest);
		}

		generate(&root, &config, &registry, Target::Quest, false).unwrap();
		let quest = std::fs::read_to_string(&generated).unwrap();
		let document = roxmltree::Document::parse(&quest).unwrap();

		for class in [
			"dev.example.app.MainActivity",
			"dev.leptoskit.mobile.NativeImmersiveActivity",
		] {
			let activity = document
				.descendants()
				.find(|node| node.attribute((namespace, "name")) == Some(class))
				.unwrap();
			assert_eq!(
				activity.attribute((namespace, "screenOrientation")),
				Some("landscape")
			);
		}
		assert!(quest.contains("org.khronos.openxr.permission.OPENXR"));
		assert!(!quest.contains("screenOrientation=\"portrait\""));

		config.native.orientation = None;
		generate(&root, &config, &registry, Target::Android, false).unwrap();
		assert_eq!(std::fs::read_to_string(&generated).unwrap(), unoriented);
		assert_eq!(std::fs::read_to_string(&owned).unwrap(), source);
	}
}

#[test]
fn ios_portrait_applies_to_the_plist_used_by_the_universal_app() {
	const ORIENTATIONS: [&str; 3] = [
		"UISupportedInterfaceOrientations",
		"UISupportedInterfaceOrientations~iphone",
		"UISupportedInterfaceOrientations~ipad",
	];
	const FULL_SCREEN: &str = "UIRequiresFullScreen";
	const IPAD_FULL_SCREEN: &str = "UIRequiresFullScreen~ipad";
	let directory = tempfile::tempdir().unwrap();
	let root = directory.path().canonicalize().unwrap();
	let registry = metadata_registry(&root, &[]);
	let mut config = config();
	let portrait = config.native.orientation.take();

	let owned = root.join("ios/Info.plist");
	let generated = root.join(".leptoskit/ios/Info.plist");
	fixture(&root.join("ios/Cargo.toml"), "");
	let read_plist = || {
		plist::Value::from_file(&generated)
			.unwrap()
			.into_dictionary()
			.unwrap()
	};

	for with_overrides in [false, true] {
		let mut source = plist::Dictionary::new();
		source.insert("NSCameraUsageDescription".into(), "See the room.".into());
		let mut keys = ORIENTATIONS.to_vec();

		if with_overrides {
			source.insert(FULL_SCREEN.into(), false.into());
			source.insert(IPAD_FULL_SCREEN.into(), false.into());
			keys.extend([
				"UISupportedInterfaceOrientations~iPad",
				"UISupportedInterfaceOrientations-iphoneos~ipad",
			]);

			for key in &keys {
				source.insert(
					(*key).into(),
					plist::Value::Array(vec!["UIInterfaceOrientationLandscapeLeft".into()]),
				);
			}
		}

		plist::Value::Dictionary(source.clone())
			.to_file_xml(&owned)
			.unwrap();
		let original = std::fs::read(&owned).unwrap();
		generate(&root, &config, &registry, Target::Ios, false).unwrap();
		let default = read_plist();

		for key in keys.iter().copied().chain([FULL_SCREEN, IPAD_FULL_SCREEN]) {
			assert_eq!(default.get(key), source.get(key));
		}

		config.native.orientation = portrait;
		generate(&root, &config, &registry, Target::Ios, false).unwrap();
		let prepared = std::fs::read(&generated).unwrap();
		let plist = read_plist();

		for key in keys {
			assert_eq!(
				plist.get(key),
				Some(&plist::Value::Array(vec![
					"UIInterfaceOrientationPortrait".into()
				]))
			);
		}

		assert_eq!(
			plist.get("NSCameraUsageDescription"),
			source.get("NSCameraUsageDescription")
		);

		assert_eq!(plist.get(FULL_SCREEN), Some(&plist::Value::Boolean(true)));

		if with_overrides {
			assert_eq!(
				plist.get(IPAD_FULL_SCREEN),
				Some(&plist::Value::Boolean(true))
			);
		}

		let project =
			std::fs::read_to_string(root.join(".leptoskit/ios/Host.xcodeproj/project.pbxproj"))
				.unwrap();
		assert!(project.contains("TARGETED_DEVICE_FAMILY = \"1,2\""));
		assert_eq!(
			project
				.matches(&format!("INFOPLIST_FILE = {};", quote(&generated).unwrap()))
				.count(),
			2
		);

		for target in [Target::Ios, Target::IosSimulator] {
			generate(&root, &config, &registry, target, false).unwrap();
			assert_eq!(std::fs::read(&generated).unwrap(), prepared);
		}

		config.native.orientation = None;
		generate(&root, &config, &registry, Target::Ios, false).unwrap();
		assert_eq!(read_plist(), default);
		assert_eq!(std::fs::read(&owned).unwrap(), original);
	}
}
