//! Preflight must leave the project untouched. Dry runs must work without SDKs
//! or credentials and keep their terminal and saved reports consistent.
//! Each command runs in a throwaway project without inherited store keys.

use std::path::Path;
use std::process::Command;
use std::process::Output;

const CONFIG: &str = r#"
[app]
name = "publish_fixture"
version = "1.2.3-beta.1"
[native]
package_id = "com.example.fixture"
[publish.app_store]
app_id = "1234567890"
team_id = "ABCDE12345"
"#;

fn run(root: &Path, arguments: &[&str]) -> Output {
	let mut command = Command::new(env!("CARGO_BIN_EXE_leptoskit"));
	command.current_dir(root).arg("publish").args(arguments);

	for (key, _) in std::env::vars_os() {
		if key.to_string_lossy().starts_with("LEPTOSKIT_PUBLISH_") {
			command.env_remove(key);
		}
	}

	command.output().unwrap()
}

fn project() -> tempfile::TempDir {
	let root = tempfile::tempdir().unwrap();
	std::fs::write(root.path().join("leptoskit.toml"), CONFIG).unwrap();
	root
}

fn success(output: Output) -> String {
	assert!(
		output.status.success(),
		"{}",
		String::from_utf8_lossy(&output.stderr)
	);
	String::from_utf8(output.stdout).unwrap()
}

#[test]
fn preflight_checks_only_the_selected_stores_and_writes_nothing() {
	let root = project();
	let dir = root.path();
	std::fs::write(
		dir.join("leptoskit.toml"),
		format!("{CONFIG}\n[publish.play]\ntrack = 'internal'\n"),
	)
	.unwrap();
	std::fs::write(dir.join("build.json"), r#"{"build":42}"#).unwrap();
	let args = [
		"--preflight",
		"play",
		"play",
		"--build-number",
		"42",
		"--json",
	];
	let json = success(run(dir, &args));
	let report: serde_json::Value = serde_json::from_str(&json).unwrap();
	assert_eq!(report["ok"], true, "{json}");

	assert_eq!(report["stores"], serde_json::json!(["play"]));
	assert_eq!(report["version"], "1.2.3-beta.1");
	assert_eq!(report["build_number"], 42);
	assert_eq!(report["checked_in_build"], 42);
	assert_eq!(report["errors"], serde_json::json!([]));

	for key in ["warnings", "manual"] {
		assert!(!report[key].as_array().unwrap().is_empty(), "{json}");
	}

	assert_eq!(success(run(dir, &args)), json);
	assert_eq!(std::fs::read_dir(dir).unwrap().count(), 2);
	assert_eq!(
		std::fs::read_to_string(dir.join("build.json")).unwrap(),
		r#"{"build":42}"#
	);
}

#[test]
fn preflight_emits_json_on_build_mismatch_and_missing_configuration() {
	let root = project();
	let dir = root.path();
	std::fs::write(dir.join("build.json"), r#"{"build":42}"#).unwrap();
	let check = |expected: &str| {
		let output = run(dir, &["--preflight", "--json", "--build-number", "43"]);
		assert!(!output.status.success());
		let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
		assert_eq!(report["ok"], false);
		assert!(
			report["errors"]
				.as_array()
				.unwrap()
				.iter()
				.any(|error| error.as_str().unwrap().contains(expected)),
			"{report}"
		);
	};
	check("build.json");
	std::fs::write(
		dir.join("leptoskit.toml"),
		"[app]\nname = 'empty_publish'\n",
	)
	.unwrap();
	check("publish");
	assert!(!dir.join(".leptoskit").exists());
}

#[test]
fn preflight_rejects_commands_and_flags_with_side_effects() {
	let root = project();
	for flag in [
		"workflow",
		"screenshots",
		"credentials",
		"--credentials=missing.toml",
		"--submit",
		"--yes",
		"--staged",
		"--dry-run",
	] {
		let output = run(root.path(), &["--preflight", flag]);
		assert!(!output.status.success(), "{flag}");
		assert!(
			String::from_utf8_lossy(&output.stderr).contains("preflight"),
			"{flag}"
		);
	}
	assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn preflight_skips_plugin_discovery() {
	use std::os::unix::fs::PermissionsExt;

	let root = project();
	let dir = root.path();
	let probe = dir.join("probe");
	std::fs::write(&probe, "#!/bin/sh\necho ran > plugin-ran\n").unwrap();
	std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o755)).unwrap();
	std::fs::write(
		dir.join("leptoskit.toml"),
		format!(
			"{CONFIG}\n[[plugins]]\nname = 'probe'\ncommand = '{}'\n",
			probe.display()
		),
	)
	.unwrap();
	let text = success(run(dir, &["--preflight"]));
	assert!(!text.is_empty());

	assert!(!dir.join("plugin-ran").exists());
}

#[test]
fn dry_runs_save_the_same_report_they_print_and_never_require_store_keys() {
	let root = project();
	let json = success(run(
		root.path(),
		&[
			"app_store",
			"--dry-run",
			"--submit",
			"--yes",
			"--json",
			"--build-number",
			"42",
		],
	));
	let report: serde_json::Value = serde_json::from_str(&json).unwrap();
	assert_eq!(report["stores"][0]["store"], "app_store");
	let summary = report["stores"][0]["summary"].as_str().unwrap();
	assert!(
		summary.contains("publish_fixture 1.2.3")
			&& summary.contains("42")
			&& summary.contains("Nothing was built or uploaded"),
		"{summary}"
	);
	assert!(
		report["steps"]
			.as_array()
			.unwrap()
			.iter()
			.any(|step| step["by"] == "person")
	);
	let saved: serde_json::Value = serde_json::from_slice(
		&std::fs::read(root.path().join(".leptoskit/publish/next-steps.json")).unwrap(),
	)
	.unwrap();

	assert_eq!(saved, report);
	let export = std::fs::read_to_string(
		root.path()
			.join(".leptoskit/publish/ios/ExportOptions.plist"),
	)
	.unwrap();
	assert!(export.contains("ABCDE12345") && export.contains("app-store-connect"));
	let text = success(run(root.path(), &["--dry-run"]));
	assert!(text.contains("one more than App Store Connect's highest"));
	assert!(text.contains("What to do next") && text.contains("next-steps.json"));

	for invalid in ["0", "-1", "later"] {
		assert!(
			!run(root.path(), &["--dry-run", "--build-number", invalid])
				.status
				.success()
		);
	}
}

#[test]
fn publishing_reports_configuration_and_credential_errors_before_building() {
	let root = project();
	let listing = success(run(root.path(), &["credentials"]));
	assert!(listing.contains("LEPTOSKIT_PUBLISH_APPLE_KEY_ID"));
	let error = run(root.path(), &["app_store"]);
	assert!(!error.status.success());
	assert!(String::from_utf8_lossy(&error.stderr).contains("isn't set"));
	assert!(!root.path().join(".leptoskit/publish/ios").exists());
	let error = run(root.path(), &["firefox", "--dry-run"]);

	assert!(!error.status.success());
	assert!(String::from_utf8_lossy(&error.stderr).contains("isn't configured"));
	std::fs::write(
		root.path().join("leptoskit.toml"),
		"[app]\nname = 'empty_publish'\n",
	)
	.unwrap();
	let error = run(root.path(), &["--dry-run"]);
	assert!(!error.status.success());
	assert!(String::from_utf8_lossy(&error.stderr).contains("no store is configured"));
}

#[test]
fn workflow_generation_and_screenshot_plans_need_no_sdk() {
	let root = project();
	success(run(root.path(), &["workflow"]));
	let workflow = std::fs::read_to_string(
		root.path()
			.join(leptoskit_cli::new_project::RELEASE_WORKFLOW),
	)
	.unwrap();
	assert!(
		workflow.contains("leptoskit publish") && workflow.contains("LEPTOSKIT_PUBLISH_APPLE_KEY")
	);
	let screenshots = root.path().join("store/screenshots");
	std::fs::create_dir_all(&screenshots).unwrap();
	std::fs::write(
		screenshots.join("screenshots.toml"),
		r#"
[devices.chrome-1280x800]
viewport = [1280, 800]
[devices."iphone-6.3"]
simulator = "Fixture iPhone"
[[screenshot]]
name = "library"
route = "/library"
[[screenshot]]
name = "settings"
route = "/settings"
devices = ["chrome-1280x800"]
"#,
	)
	.unwrap();
	let list = success(run(root.path(), &["screenshots", "--dry-run"]));
	assert!(list.contains("chrome-1280x800/01-library.png"));
	assert!(list.contains("chrome-1280x800/02-settings.png"));
	assert!(list.contains("iphone-6.3/01-library.png"));
	assert!(list.contains("3 screenshots on 2 sizes; nothing was captured"));
	assert!(!screenshots.join("chrome-1280x800").exists());
	std::fs::write(
		screenshots.join("screenshots.toml"),
		"[devices.unknown_size]\nviewport = [100, 100]\n",
	)
	.unwrap();
	let error = run(root.path(), &["screenshots", "--dry-run"]);

	assert!(!error.status.success());
	assert!(String::from_utf8_lossy(&error.stderr).contains("devices.unknown_size"));
}

const PREFLIGHT_ONLY_CONFIG: &str = r#"
[app]
name = "preflight_fixture"
version = "1.2.3"
platforms = ["web", "ios", "macos", "windows", "harmonyos"]

[native]
package_id = "com.example.fixture"

[publish.mac_app_store]
app_id = "1234567890"
team_id = "ABCDE12345"
category = "public.app-category.productivity"

[publish.microsoft_store]
package = "msix"
identity_name = "PreflightFixture"
publisher = "CN=Private Publisher"
publisher_display_name = "Private Display"

[publish.appgallery]
app_id = "1234567890"
"#;

fn preflight_only_project() -> tempfile::TempDir {
	let root = tempfile::tempdir().unwrap();
	let dir = root.path();
	std::fs::write(dir.join("leptoskit.toml"), PREFLIGHT_ONLY_CONFIG).unwrap();
	std::fs::write(dir.join("build.json"), r#"{"build":1}"#).unwrap();
	std::fs::create_dir_all(dir.join("hosts/harmonyos/AppScope")).unwrap();
	std::fs::write(
		dir.join("hosts/harmonyos/AppScope/app.json5"),
		r#"{"app":{"bundleName":"com.example.fixture","versionCode":1,"versionName":"1.2.3"}}"#,
	)
	.unwrap();
	root
}

fn tree(root: &Path) -> Vec<(String, Vec<u8>)> {
	let mut entries = Vec::new();
	let mut pending = vec![root.to_path_buf()];

	while let Some(dir) = pending.pop() {
		for entry in std::fs::read_dir(&dir).unwrap() {
			let entry = entry.unwrap();
			let path = entry.path();
			let relative = path
				.strip_prefix(root)
				.unwrap()
				.to_string_lossy()
				.into_owned();

			if entry.file_type().unwrap().is_dir() {
				entries.push((format!("{relative}/"), Vec::new()));
				pending.push(path);
			} else {
				entries.push((relative, std::fs::read(&path).unwrap()));
			}
		}
	}

	entries.sort();
	entries
}

#[test]
fn preflight_checks_preflight_only_targets_and_writes_nothing() {
	let root = preflight_only_project();
	let dir = root.path();
	let before = tree(dir);
	let output = run(dir, &["--preflight", "mac_app_store", "--json"]);
	let json = success(output);
	let report: serde_json::Value = serde_json::from_str(&json).unwrap();
	assert_eq!(report["ok"], true, "{json}");
	assert_eq!(report["stores"], serde_json::json!(["mac_app_store"]));

	assert_eq!(
		report["preflight_only"],
		serde_json::json!(["mac_app_store"])
	);
	assert_eq!(report["errors"], serde_json::json!([]));
	for private in [
		"1234567890",
		"ABCDE12345",
		"public.app-category.productivity",
		"CN=Private Publisher",
		"Private Display",
		"com.example.fixture",
	] {
		assert!(!json.contains(private), "{private} in {json}");
	}

	let text = success(run(dir, &["--preflight", "mac_app_store"]));
	assert!(
		text.contains("Preflight-only (no upload): mac_app_store"),
		"{text}"
	);

	let output = run(dir, &["--preflight", "--json"]);
	let json = success(output);
	let report: serde_json::Value = serde_json::from_str(&json).unwrap();
	assert_eq!(report["ok"], true, "{json}");
	assert_eq!(
		report["stores"],
		serde_json::json!(["mac_app_store", "microsoft_store", "appgallery"])
	);
	assert_eq!(
		report["preflight_only"],
		serde_json::json!(["mac_app_store", "microsoft_store", "appgallery"])
	);
	assert_eq!(report["errors"], serde_json::json!([]));
	assert_eq!(tree(dir), before);

	assert!(!dir.join(".leptoskit").exists());
}

#[test]
fn preflight_reports_broken_preflight_only_targets_in_json() {
	let root = tempfile::tempdir().unwrap();
	let dir = root.path();
	std::fs::write(
		dir.join("leptoskit.toml"),
		r#"
[app]
name = "broken_fixture"
version = "1.2.3"
platforms = ["web"]

[native]
package_id = "com.example.fixture"

[publish.mac_app_store]
app_id = "private-bad-id"
team_id = "ABCDE12345"
category = "private-category"

[publish.microsoft_store]
package = "msix"
publisher = "private-publisher"
publisher_display_name = " "

[publish.appgallery]
app_id = "private-app-id"
"#,
	)
	.unwrap();
	let output = run(dir, &["--preflight", "--json"]);
	assert!(!output.status.success());
	let stdout = String::from_utf8_lossy(&output.stdout);
	let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
	assert_eq!(report["ok"], false);
	let errors = report["errors"]
		.as_array()
		.unwrap()
		.iter()
		.map(|error| error.as_str().unwrap())
		.collect::<Vec<_>>()
		.join("\n");

	for store in ["mac_app_store", "microsoft_store", "appgallery"] {
		assert!(errors.contains(store), "{store}: {errors}");
	}

	for private in [
		"private-bad-id",
		"private-category",
		"private-publisher",
		"private-app-id",
	] {
		assert!(!stdout.contains(private), "{private} in {stdout}");
	}
}

#[test]
fn publish_refuses_preflight_only_targets_and_reports_only_them() {
	let root = preflight_only_project();
	let dir = root.path();

	for target in ["mac_app_store", "microsoft_store", "appgallery"] {
		for extra in [&["--dry-run"][..], &[][..]] {
			let mut arguments = vec![target];
			arguments.extend(extra);
			let output = run(dir, &arguments);
			assert!(!output.status.success(), "{target} {extra:?}");

			let stderr = String::from_utf8_lossy(&output.stderr);
			assert!(
				stderr.contains(&format!("`{target}` is a preflight-only target"))
					&& stderr.contains(&format!("lk publish --preflight {target}"))
					&& stderr.contains(&format!("`lk publish {target}` does not upload packages")),
				"{stderr}"
			);
			assert!(!dir.join(".leptoskit/publish").exists());
		}
	}

	let output = run(dir, &["--dry-run"]);
	assert!(!output.status.success());
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert!(
		stderr.contains("only preflight-only targets")
			&& stderr.contains("mac_app_store")
			&& stderr.contains("microsoft_store")
			&& stderr.contains("appgallery")
			&& stderr.contains("--preflight"),
		"{stderr}"
	);
	assert!(!dir.join(".leptoskit").exists());

	// An uploadable store configured beside preflight-only ones is the only
	// one published, and the skipped targets are named once on stderr.
	let mixed = tempfile::tempdir().unwrap();
	let dir = mixed.path();
	std::fs::write(
		dir.join("leptoskit.toml"),
		format!(
			"{PREFLIGHT_ONLY_CONFIG}\n[publish.app_store]\napp_id = \"1234567890\"\nteam_id = \
			 \"ABCDE12345\"\n"
		),
	)
	.unwrap();
	let credentials = success(run(dir, &["credentials"]));
	assert!(
		credentials.contains("LEPTOSKIT_PUBLISH_APPLE_KEY_ID")
			&& !credentials.contains("mac_app_store")
			&& !credentials.contains("microsoft_store")
			&& !credentials.contains("appgallery"),
		"{credentials}"
	);
	success(run(dir, &["workflow"]));
	let workflow =
		std::fs::read_to_string(dir.join(leptoskit_cli::new_project::RELEASE_WORKFLOW)).unwrap();

	for target in ["mac_app_store", "microsoft_store", "appgallery"] {
		assert!(!workflow.contains(target), "{workflow}");
	}

	let output = run(dir, &["--dry-run", "--json"]);
	assert!(
		output.status.success(),
		"{}",
		String::from_utf8_lossy(&output.stderr)
	);
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert!(
		stderr.contains("skipping preflight-only targets")
			&& stderr.contains("mac_app_store")
			&& stderr.contains("microsoft_store")
			&& stderr.contains("appgallery"),
		"{stderr}"
	);
	let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
	let stores = report["stores"].as_array().unwrap();
	assert_eq!(stores.len(), 1, "{report}");
	assert_eq!(stores[0]["store"], "app_store");
}
