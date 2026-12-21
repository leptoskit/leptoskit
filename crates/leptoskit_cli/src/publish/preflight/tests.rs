use super::*;

const VERSION_CODE_LIMIT: u64 = 2_147_483_647;
const VERSION_CODE_OVER_LIMIT: u64 = 2_147_483_648;
const OVER_PLAY_SUMMARY_CHARS: usize = 81;
const OVER_PLAY_RELEASE_NOTES_CHARS: usize = 501;
const LONG_PRERELEASE_CHARS: usize = 125;
const FRACTIONAL_VERSION_CODE: f64 = 1.5;

#[test]
fn counter_is_optional_but_never_rounded_or_guessed() {
	let dir = tempfile::tempdir().unwrap();
	let check = |number| {
		let mut report = Report {
			stores: vec!["play"],
			build_number: number,
			..Report::default()
		};
		report.check_build(dir.path());
		report
	};
	assert!(check(None).errors.is_empty());
	assert!(check(Some(2_100_000_000)).errors.is_empty());
	assert!(!check(Some(2_100_000_001)).errors.is_empty());
	let path = dir.path().join("build.json");
	for invalid in [
		"{}",
		"0",
		r#"{"build":0}"#,
		r#"{"build":1.5}"#,
		r#"{"build":"4"}"#,
		r#"{"build":2100000001}"#,
		r#"{"build":3} {"build":4}"#,
	] {
		fs::write(&path, invalid).unwrap();
		assert!(!check(None).errors.is_empty(), "{invalid}");
	}
	fs::write(&path, r#"{"build":12}"#).unwrap();

	let report = check(None);
	assert_eq!(report.checked_in_build, Some(12));
	assert_eq!(report.build_number, None);
	assert_eq!(report.warnings.len(), 1);
	assert!(check(Some(12)).errors.is_empty());
	assert!(!check(Some(13)).errors.is_empty());
}

#[test]
fn checks_selected_store_inputs_together_without_echoing_private_values() {
	let dir = tempfile::tempdir().unwrap();
	let root = dir.path();
	let config = LeptoskitConfig::from_toml(
		"[app]\nname = 'notes'\nicon = 'missing.png'\n[publish.play]\n",
		root,
	)
	.unwrap();
	for path in [
		"store/en-US",
		"store/screenshots/android-phone",
		"hosts/android/app",
	] {
		fs::create_dir_all(root.join(path)).unwrap();
	}
	fs::write(
		root.join("store/listing.toml"),
		"privacy_policy = 'https://private@example.org'\nsupport = 'help@example.org'",
	)
	.unwrap();
	fs::write(
		root.join("store/en-US/summary.md"),
		"a".repeat(OVER_PLAY_SUMMARY_CHARS),
	)
	.unwrap();
	fs::write(
		root.join("store/en-US/release_notes.md"),
		"b".repeat(OVER_PLAY_RELEASE_NOTES_CHARS),
	)
	.unwrap();
	fs::write(
		root.join("store/screenshots/android-phone/bad.png"),
		b"invalid",
	)
	.unwrap();

	fs::write(
		root.join("hosts/android/app/build.gradle.kts"),
		"targetSdk = 10",
	)
	.unwrap();

	let mut report = Report::default();
	report.check(root, &config, &[]);
	let errors = report.errors.join("\n");
	for problem in [
		"privacy_policy",
		"summary.md",
		"release_notes.md",
		"android-phone",
		"build.gradle.kts",
		"icon",
	] {
		assert!(errors.contains(problem), "{problem} missing: {errors}");
	}
	assert!(!errors.contains("private"));
	assert!(!errors.contains("support"));
	let mut apple = Report::default();
	apple.check(root, &config, &["app_store".into()]);

	let errors = apple.errors.join("\n");
	assert!(errors.contains("[publish.app_store]"));
	assert!(errors.contains("support"));
	assert!(!errors.contains("build.gradle.kts"));
	assert!(!errors.contains("android-phone"));
}

#[test]
fn malformed_configuration_and_listing_diagnostics_hide_input() {
	let root = tempfile::tempdir().unwrap();
	let error = LeptoskitConfig::from_toml("[app]\nversion = 'private'", root.path()).unwrap_err();
	assert!(!config_problem(&error).contains("private"));
	fs::create_dir(root.path().join("store")).unwrap();
	fs::write(root.path().join("store/listing.toml"), "name = private").unwrap();
	let mut report = Report::default();
	report.check(root.path(), &LeptoskitConfig::default(), &["play".into()]);
	assert!(report.errors.iter().any(|s| s.contains("listing.toml")));

	assert!(!serde_json::to_string(&report).unwrap().contains("private"));
}

fn check_store(root: &Path, toml: &str, requested: &[&str]) -> Report {
	let config = LeptoskitConfig::from_toml(toml, root).unwrap();
	let requested: Vec<String> = requested.iter().map(|name| (*name).to_owned()).collect();
	let mut report = Report::default();
	report.check(root, &config, &requested);
	report
}

fn check_config(root: &Path, config: &LeptoskitConfig, requested: &[&str]) -> Report {
	let requested: Vec<String> = requested.iter().map(|name| (*name).to_owned()).collect();
	let mut report = Report::default();
	report.check(root, config, &requested);
	report
}

fn check_one(root: &Path, toml: &str, store: &str) -> Report {
	check_store(root, toml, &[store])
}

fn errors_for(root: &Path, toml: &str, store: &str) -> String {
	check_one(root, toml, store).errors.join("\n")
}

const MAC_VALID: &str = "\
[app]
name = \"notes\"
version = \"1.2.3\"
platforms = [\"web\", \"macos\"]

[native]
package_id = \"com.example.notes\"

[publish.mac_app_store]
app_id = \"1234567890\"
team_id = \"ABCDE12345\"
category = \"public.app-category.productivity\"
";

#[test]
fn mac_app_store_preflight_accepts_valid_inputs_and_warns() {
	let root = tempfile::tempdir().unwrap();
	let report = check_one(root.path(), MAC_VALID, "mac_app_store");
	assert!(report.errors.is_empty(), "{:?}", report.errors);
	assert_eq!(report.stores, ["mac_app_store"]);
	assert_eq!(report.preflight_only, ["mac_app_store"]);

	let warnings = report.warnings.join("\n");
	assert!(
		warnings.contains("verify the signed app carries the App Sandbox entitlement"),
		"{warnings}"
	);
	assert!(warnings.contains("Guideline 2.4.5(i)"), "{warnings}");
	assert!(warnings.contains("16:10 Mac screenshot"), "{warnings}");
	assert!(warnings.contains("Add support"), "{warnings}");
	assert!(
		report
			.manual
			.iter()
			.any(|step| step.contains("Transporter or Xcode"))
	);

	let json = serde_json::to_string(&report).unwrap();
	for private in [
		"1234567890",
		"ABCDE12345",
		"public.app-category.productivity",
	] {
		assert!(!json.contains(private), "{private} in {json}");
	}

	// The team falls back to native.apple_team_id.
	let fallback = MAC_VALID
		.replace("team_id = \"ABCDE12345\"\n", "")
		.replace("[native]\n", "[native]\napple_team_id = \"ABCDE12345\"\n");
	let config = LeptoskitConfig::from_toml(&fallback, root.path()).unwrap();
	let report = check_config(root.path(), &config, &["mac_app_store"]);
	assert!(report.errors.is_empty(), "{:?}", report.errors);
}

#[test]
fn mac_app_store_preflight_rejects_code_push() {
	let root = tempfile::tempdir().unwrap();
	let mut config = LeptoskitConfig::from_toml(MAC_VALID, root.path()).unwrap();
	config.codepush.enabled = true;
	let report = check_config(root.path(), &config, &["mac_app_store"]);
	assert!(
		report
			.errors
			.iter()
			.any(|error| error.contains("Guideline 2.4.5(vii)"))
			&& report
				.errors
				.iter()
				.any(|error| error.contains("disable code push")),
		"{:?}",
		report.errors
	);
	assert!(
		report
			.warnings
			.iter()
			.all(|warning| !warning.contains("code push"))
	);
}

#[test]
fn mac_app_store_preflight_refuses_bad_platform_and_identity() {
	let root = tempfile::tempdir().unwrap();
	let bad_platform = MAC_VALID.replace("\"web\", \"macos\"", "\"web\"");
	let errors = errors_for(root.path(), &bad_platform, "mac_app_store");
	assert!(
		errors.contains("`macos`") && errors.contains("app.platforms"),
		"{errors}"
	);

	for (from, to, expected, private) in [
		(
			"app_id = \"1234567890\"",
			"app_id = \"private-id\"",
			"app_id",
			Some("private-id"),
		),
		("app_id = \"1234567890\"", "app_id = \"\"", "app_id", None),
		(
			"team_id = \"ABCDE12345\"",
			"team_id = \"private-team\"",
			"team_id",
			Some("private-team"),
		),
		(
			"category = \"public.app-category.productivity\"",
			"category = \"private-category\"",
			"LSApplicationCategoryType",
			Some("private-category"),
		),
	] {
		let bad = MAC_VALID.replace(from, to);
		let errors = errors_for(root.path(), &bad, "mac_app_store");
		assert!(errors.contains(expected), "{to}: {errors}");

		if let Some(private) = private {
			assert!(!errors.contains(private), "{private} echoed in {errors}");
		}
	}

	let no_team = MAC_VALID.replace("team_id = \"ABCDE12345\"\n", "");
	let errors = errors_for(root.path(), &no_team, "mac_app_store");
	assert!(
		errors.contains("team_id") && errors.contains("native.apple_team_id"),
		"{errors}"
	);
}

#[test]
fn mac_app_store_preflight_refuses_missing_package_version_icon_and_support() {
	let root = tempfile::tempdir().unwrap();
	let mut config = LeptoskitConfig::from_toml(MAC_VALID, root.path()).unwrap();
	config.native.package_id.clear();
	let report = check_config(root.path(), &config, &["mac_app_store"]);
	assert!(
		report
			.errors
			.iter()
			.any(|error| error.contains("native.package_id")),
		"{:?}",
		report.errors
	);

	for version in ["1.2.3-beta.1", "1.2.3+build.7"] {
		let bad = MAC_VALID.replace("version = \"1.2.3\"", &format!("version = \"{version}\""));
		let errors = errors_for(root.path(), &bad, "mac_app_store");
		assert!(
			errors.contains("CFBundleShortVersionString"),
			"{version}: {errors}"
		);
	}

	let bad_icon = MAC_VALID.replace("[app]\n", "[app]\nicon = \"private-icon.png\"\n");
	let errors = errors_for(root.path(), &bad_icon, "mac_app_store");
	assert!(errors.contains("configured icon path"), "{errors}");
	assert!(!errors.contains("private-icon.png"), "{errors}");

	fs::create_dir_all(root.path().join("store")).unwrap();
	fs::write(
		root.path().join("store/listing.toml"),
		"privacy_policy = \"https://example.com/privacy\"\nsupport = \"http://insecure\"\n",
	)
	.unwrap();
	let report = check_one(root.path(), MAC_VALID, "mac_app_store");
	assert!(
		report
			.errors
			.iter()
			.any(|error| error.contains("Set support")),
		"{:?}",
		report.errors
	);
}

const MICROSOFT_VALID: &str = "\
[app]
name = \"notes\"
version = \"1.2.3\"
platforms = [\"web\", \"windows\"]

[native]
package_id = \"com.example.notes\"

[publish.microsoft_store]
package = \"msix\"
identity_name = \"Private Identity\"
publisher = \"CN=Private Publisher\"
publisher_display_name = \"Private Display Name\"
";

#[test]
fn microsoft_store_preflight_accepts_msix_and_warns() {
	let root = tempfile::tempdir().unwrap();
	let report = check_one(root.path(), MICROSOFT_VALID, "microsoft_store");
	assert!(report.errors.is_empty(), "{:?}", report.errors);
	assert_eq!(report.preflight_only, ["microsoft_store"]);

	let warnings = report.warnings.join("\n");
	assert!(warnings.contains("1366x768"), "{warnings}");
	assert!(warnings.contains("privacy_policy"), "{warnings}");

	let manual = report.manual.join("\n");
	assert!(manual.contains("MSIX Packaging Tool"), "{manual}");
	assert!(manual.contains("age rating questionnaire"), "{manual}");

	let json = serde_json::to_string(&report).unwrap();
	for private in [
		"Private Identity",
		"Private Publisher",
		"Private Display Name",
		"com.example.notes",
	] {
		assert!(!json.contains(private), "{private} in {json}");
	}
}

#[test]
fn microsoft_store_preflight_defaults_to_msix_and_accepts_installer() {
	let root = tempfile::tempdir().unwrap();
	let default_package = MICROSOFT_VALID.replace("package = \"msix\"\n", "");
	let report = check_one(root.path(), &default_package, "microsoft_store");
	assert!(report.errors.is_empty(), "{:?}", report.errors);

	let installer = "\
[app]
name = \"notes\"
version = \"0.1.0\"
platforms = [\"web\", \"windows\"]

[native]
package_id = \"com.example.notes\"

[publish.microsoft_store]
package = \"installer\"
";
	let report = check_one(root.path(), installer, "microsoft_store");
	assert!(report.errors.is_empty(), "{:?}", report.errors);
	let manual = report.manual.join("\n");
	assert!(manual.contains("Trusted Root Program"), "{manual}");
	assert!(manual.contains("HTTPS URL"), "{manual}");
	assert!(manual.contains("age rating questionnaire"), "{manual}");
}

#[test]
fn microsoft_store_preflight_refuses_bad_identity_and_platform() {
	let root = tempfile::tempdir().unwrap();
	let identity = "\
identity_name = \"Private Identity\"
publisher = \"CN=Private Publisher\"
publisher_display_name = \"Private Display Name\"
";
	let without_identity = MICROSOFT_VALID.replace(identity, "");
	let errors = errors_for(root.path(), &without_identity, "microsoft_store");

	for field in ["identity_name", "publisher", "publisher_display_name"] {
		assert!(errors.contains(field), "{errors}");
	}

	let bad_publisher = MICROSOFT_VALID.replace(
		"publisher = \"CN=Private Publisher\"",
		"publisher = \"Private Publisher\"",
	);
	let errors = errors_for(root.path(), &bad_publisher, "microsoft_store");
	assert!(errors.contains("CN="), "{errors}");
	assert!(!errors.contains("Private Publisher"), "{errors}");

	let bad_platform = MICROSOFT_VALID.replace("\"web\", \"windows\"", "\"web\"");
	let errors = errors_for(root.path(), &bad_platform, "microsoft_store");
	assert!(
		errors.contains("`windows`") && errors.contains("app.platforms"),
		"{errors}"
	);
}

#[test]
fn microsoft_store_preflight_refuses_bad_versions_and_icon() {
	let root = tempfile::tempdir().unwrap();

	for version in ["0.1.0", "65536.0.0", "1.65536.0", "1.2.65536"] {
		let bad =
			MICROSOFT_VALID.replace("version = \"1.2.3\"", &format!("version = \"{version}\""));
		let errors = errors_for(root.path(), &bad, "microsoft_store");
		assert!(errors.contains("MSIX version"), "{version}: {errors}");
	}

	for version in ["65535.65535.65535", "1.2.3"] {
		let good =
			MICROSOFT_VALID.replace("version = \"1.2.3\"", &format!("version = \"{version}\""));
		let report = check_one(root.path(), &good, "microsoft_store");
		assert!(report.errors.is_empty(), "{version}: {:?}", report.errors);
	}

	for version in ["1.2.3-beta.1", "1.2.3+build.7"] {
		let bad =
			MICROSOFT_VALID.replace("version = \"1.2.3\"", &format!("version = \"{version}\""));
		let errors = errors_for(root.path(), &bad, "microsoft_store");
		assert!(
			errors.contains("pre-release or build-metadata"),
			"{version}: {errors}"
		);
	}

	let bad_icon = MICROSOFT_VALID.replace("[app]\n", "[app]\nicon = \"private-icon.png\"\n");
	let errors = errors_for(root.path(), &bad_icon, "microsoft_store");
	assert!(errors.contains("configured icon path"), "{errors}");
	assert!(!errors.contains("private-icon.png"), "{errors}");
}

const APPGALLERY_VALID: &str = "\
[app]
name = \"notes\"
version = \"1.2.3\"
platforms = [\"web\", \"harmonyos\"]

[native]
package_id = \"com.example.notes\"

[publish.appgallery]
app_id = \"1234567890\"
";

/// Build an `AppScope/app.json5` document for a bundle and version.
fn app_manifest(
	bundle: &str,
	version_code: &serde_json::Value,
	version: &str,
) -> serde_json::Value {
	serde_json::json!({
		"bundleName": bundle,
		"versionCode": version_code,
		"versionName": version
	})
}

fn write_app_manifest(root: &Path, app: serde_json::Value) {
	let dir = root.join("hosts/harmonyos/AppScope");
	fs::create_dir_all(&dir).unwrap();
	let mut document = serde_json::Map::new();
	document.insert("app".into(), app);
	fs::write(
		dir.join("app.json5"),
		serde_json::to_string(&serde_json::Value::Object(document)).unwrap(),
	)
	.unwrap();
}

fn write_valid_app_manifest(root: &Path) {
	write_app_manifest(
		root,
		app_manifest("com.example.notes", &serde_json::json!(1), "1.2.3"),
	);
}

#[test]
fn appgallery_preflight_accepts_valid_host_and_warns() {
	let root = tempfile::tempdir().unwrap();
	write_valid_app_manifest(root.path());
	let report = check_one(root.path(), APPGALLERY_VALID, "appgallery");
	assert!(report.errors.is_empty(), "{:?}", report.errors);
	assert_eq!(report.preflight_only, ["appgallery"]);

	let warnings = report.warnings.join("\n");
	assert!(
		warnings.contains("AppScope/resources media icon"),
		"{warnings}"
	);
	assert!(warnings.contains("privacy_policy"), "{warnings}");

	let manual = report.manual.join("\n");
	assert!(manual.contains("release certificate"), "{manual}");

	let json = serde_json::to_string(&report).unwrap();

	for private in ["1234567890", "com.example.notes"] {
		assert!(!json.contains(private), "{private} in {json}");
	}
}

#[test]
fn appgallery_preflight_warns_when_host_is_missing() {
	let root = tempfile::tempdir().unwrap();
	let report = check_one(root.path(), APPGALLERY_VALID, "appgallery");
	assert!(report.errors.is_empty(), "{:?}", report.errors);
	assert!(
		report
			.warnings
			.iter()
			.any(|warning| warning.contains("prepare the HarmonyOS host")),
		"{:?}",
		report.warnings
	);
}

#[test]
fn appgallery_preflight_refuses_wrong_platform_and_code_push() {
	let root = tempfile::tempdir().unwrap();
	let bad_platform = APPGALLERY_VALID.replace("\"web\", \"harmonyos\"", "\"web\"");
	let errors = errors_for(root.path(), &bad_platform, "appgallery");
	assert!(
		errors.contains("`harmonyos`") && errors.contains("app.platforms"),
		"{errors}"
	);

	let mut config = LeptoskitConfig::from_toml(APPGALLERY_VALID, root.path()).unwrap();
	config.codepush.enabled = true;
	let report = check_config(root.path(), &config, &["appgallery"]);
	assert!(
		report
			.errors
			.iter()
			.any(|error| error.contains("code push")),
		"{:?}",
		report.errors
	);
}

#[test]
fn appgallery_preflight_refuses_bad_bundle_names() {
	let root = tempfile::tempdir().unwrap();
	for bad in [
		"a.b",
		"a.b.cd",
		"1private.bad.name",
		"abc.d-ef.ghi",
		"_abc.def.ghi",
		"abc._def.ghi",
		"abc.déf.ghi",
		"abc.def.ghi.",
	] {
		// Mutate the parsed config so these reach the HarmonyOS bundle
		// check even when config validation would reject the id first.
		let mut config = LeptoskitConfig::from_toml(APPGALLERY_VALID, root.path()).unwrap();
		config.native.package_id = bad.to_owned();
		let report = check_config(root.path(), &config, &["appgallery"]);
		let errors = report.errors.join("\n");
		assert!(
			errors.contains("valid HarmonyOS bundle name"),
			"{bad}: {errors}"
		);
		assert!(!errors.contains(bad), "{bad} echoed in {errors}");
	}

	// Underscores are allowed after the first character of a segment.
	let mut config = LeptoskitConfig::from_toml(APPGALLERY_VALID, root.path()).unwrap();
	config.native.package_id = "abc.d_ef.ghi".into();
	write_app_manifest(
		root.path(),
		app_manifest("abc.d_ef.ghi", &serde_json::json!(1), "1.2.3"),
	);
	let report = check_config(root.path(), &config, &["appgallery"]);
	assert!(report.errors.is_empty(), "{:?}", report.errors);
}

#[test]
fn appgallery_preflight_uses_default_bundle_name() {
	let root = tempfile::tempdir().unwrap();
	let fallback = "\
[app]
name = \"notes\"
version = \"1.2.3\"
platforms = [\"web\", \"harmonyos\"]
[publish.appgallery]
";
	let mut config = LeptoskitConfig::from_toml(fallback, root.path()).unwrap();
	config.native.package_id.clear();
	write_app_manifest(
		root.path(),
		app_manifest("com.leptoskit.notes", &serde_json::json!(1), "1.2.3"),
	);
	let report = check_config(root.path(), &config, &["appgallery"]);
	assert!(report.errors.is_empty(), "{:?}", report.errors);
	assert!(
		report
			.warnings
			.iter()
			.any(|warning| warning.contains("AppGallery Connect APP ID"))
	);
}

#[test]
fn appgallery_preflight_limits_version_name_and_build_numbers() {
	let root = tempfile::tempdir().unwrap();
	write_valid_app_manifest(root.path());
	let mut config = LeptoskitConfig::from_toml(APPGALLERY_VALID, root.path()).unwrap();
	config.app.version = format!("1.2.3-{}", "a".repeat(LONG_PRERELEASE_CHARS))
		.parse()
		.unwrap();
	let report = check_config(root.path(), &config, &["appgallery"]);
	assert!(
		report
			.errors
			.iter()
			.any(|error| error.contains("127 bytes")),
		"{:?}",
		report.errors
	);

	let config = LeptoskitConfig::from_toml(APPGALLERY_VALID, root.path()).unwrap();
	let mut report = Report {
		build_number: Some(VERSION_CODE_OVER_LIMIT),
		..Report::default()
	};
	report.check(root.path(), &config, &["appgallery".into()]);
	assert!(
		report
			.errors
			.iter()
			.any(|error| error.contains(&VERSION_CODE_LIMIT.to_string())),
		"{:?}",
		report.errors
	);

	fs::write(
		root.path().join("build.json"),
		format!(r#"{{"build":{VERSION_CODE_OVER_LIMIT}}}"#),
	)
	.unwrap();
	let report = check_config(root.path(), &config, &["appgallery"]);
	assert!(
		report
			.errors
			.iter()
			.any(|error| error.contains(&VERSION_CODE_LIMIT.to_string())),
		"{:?}",
		report.errors
	);
}

#[test]
fn appgallery_preflight_matches_explicit_build_number() {
	let root = tempfile::tempdir().unwrap();
	write_valid_app_manifest(root.path());
	fs::write(root.path().join("build.json"), r#"{"build":1}"#).unwrap();
	let config = LeptoskitConfig::from_toml(APPGALLERY_VALID, root.path()).unwrap();

	let mut report = Report {
		build_number: Some(1),
		..Report::default()
	};
	report.check(root.path(), &config, &["appgallery".into()]);
	assert!(report.errors.is_empty(), "{:?}", report.errors);

	let mut report = Report {
		build_number: Some(2),
		..Report::default()
	};
	report.check(root.path(), &config, &["appgallery".into()]);
	assert!(
		report
			.errors
			.iter()
			.any(|error| error.contains("does not match --build-number")),
		"{:?}",
		report.errors
	);
}

#[test]
fn appgallery_preflight_checks_manifest_names() {
	let root = tempfile::tempdir().unwrap();
	for (manifest, expected) in [
		(
			app_manifest("com.private.bundle", &serde_json::json!(1), "1.2.3"),
			"bundleName does not match",
		),
		(
			app_manifest("com.example.notes", &serde_json::json!(1), "9.9.9-private"),
			"versionName does not match",
		),
	] {
		write_app_manifest(root.path(), manifest);
		let report = check_one(root.path(), APPGALLERY_VALID, "appgallery");
		let errors = report.errors.join("\n");
		assert!(errors.contains(expected), "{errors}");
		assert!(!errors.contains("private"), "{errors}");
		assert!(!serde_json::to_string(&report).unwrap().contains("private"));
	}
}

#[test]
fn appgallery_preflight_checks_manifest_version_code() {
	let root = tempfile::tempdir().unwrap();
	for code in [
		serde_json::json!(0),
		serde_json::json!(VERSION_CODE_OVER_LIMIT),
		serde_json::json!(-1),
		serde_json::json!(FRACTIONAL_VERSION_CODE),
		serde_json::json!("1"),
		serde_json::json!(null),
	] {
		write_app_manifest(
			root.path(),
			app_manifest("com.example.notes", &code, "1.2.3"),
		);
		let report = check_one(root.path(), APPGALLERY_VALID, "appgallery");
		assert!(
			report
				.errors
				.iter()
				.any(|error| error.contains("versionCode must be a positive integer")),
			"{code}: {:?}",
			report.errors
		);
	}

	// Broken JSON and unreadable files are errors that don't echo content.
	let manifest = root.path().join("hosts/harmonyos/AppScope/app.json5");
	fs::write(&manifest, "private not json").unwrap();
	let report = check_one(root.path(), APPGALLERY_VALID, "appgallery");
	let errors = report.errors.join("\n");
	assert!(errors.contains("not valid JSON"), "{errors}");
	assert!(!errors.contains("private"), "{errors}");
	assert!(!serde_json::to_string(&report).unwrap().contains("private"));

	fs::remove_file(&manifest).unwrap();
	fs::create_dir(&manifest).unwrap();
	let report = check_one(root.path(), APPGALLERY_VALID, "appgallery");
	assert!(
		report
			.errors
			.iter()
			.any(|error| error.contains("cannot read AppScope/app.json5")),
		"{:?}",
		report.errors
	);
	fs::remove_dir(&manifest).unwrap();
}

#[test]
fn appgallery_preflight_checks_app_id() {
	let root = tempfile::tempdir().unwrap();
	write_valid_app_manifest(root.path());

	for bad in ["abc123", "private-app-id", ""] {
		let bad_toml =
			APPGALLERY_VALID.replace("app_id = \"1234567890\"", &format!("app_id = \"{bad}\""));
		let errors = errors_for(root.path(), &bad_toml, "appgallery");
		assert!(
			errors.contains("publish.appgallery.app_id"),
			"{bad}: {errors}"
		);

		if !bad.is_empty() {
			assert!(!errors.contains(bad), "{bad} echoed in {errors}");
		}
	}
}

#[test]
fn preflight_selects_preflight_only_stores_and_reports_unconfigured_ones() {
	let root = tempfile::tempdir().unwrap();
	let toml = "\
[app]
name = \"notes\"
version = \"1.2.3\"
platforms = [\"web\", \"android\", \"macos\", \"windows\", \"harmonyos\"]

[native]
package_id = \"com.example.notes\"

[publish.play]
track = \"internal\"

[publish.mac_app_store]
app_id = \"1234567890\"
team_id = \"ABCDE12345\"
category = \"public.app-category.productivity\"

[publish.microsoft_store]
package = \"installer\"

[publish.appgallery]
";
	let config = LeptoskitConfig::from_toml(toml, root.path()).unwrap();
	let requested: Vec<String> = ["appgallery", "play", "mac_app_store"]
		.into_iter()
		.map(str::to_owned)
		.collect();
	let mut report = Report::default();
	report.check(root.path(), &config, &requested);
	assert_eq!(report.stores, ["play", "mac_app_store", "appgallery"]);
	assert_eq!(report.preflight_only, ["mac_app_store", "appgallery"]);

	let mut report = Report::default();
	report.check(root.path(), &config, &[]);
	assert_eq!(
		report.stores,
		["play", "mac_app_store", "microsoft_store", "appgallery"]
	);
	assert_eq!(
		report.preflight_only,
		["mac_app_store", "microsoft_store", "appgallery"]
	);

	let mut report = Report::default();
	report.check(root.path(), &config, &["unknown_store".into()]);
	let errors = report.errors.join("\n");
	assert!(
		errors.contains("mac_app_store")
			&& errors.contains("microsoft_store")
			&& errors.contains("appgallery")
			&& errors.contains("app_store")
			&& errors.contains("play"),
		"{errors}"
	);

	let toml = "\
[app]
name = \"notes\"
version = \"1.2.3\"
platforms = [\"web\", \"android\"]
[native]
package_id = \"com.example.notes\"
[publish.play]
track = \"internal\"
";
	let report = check_store(root.path(), toml, &["mac_app_store"]);
	assert!(
		report
			.errors
			.iter()
			.any(|error| error.contains("Add [publish.mac_app_store] to leptoskit.toml")),
		"{:?}",
		report.errors
	);
}
