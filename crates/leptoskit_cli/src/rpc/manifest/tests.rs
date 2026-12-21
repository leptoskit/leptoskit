use std::fs;
use std::path::Path;

use camino::Utf8PathBuf;
use leptoskit_config::LeptoskitConfig;
use leptoskit_rpc_codegen::ApiSpec;
use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;

use super::super::check;
use super::GenerationStatus;
use super::SupportedClients;

const MANIFEST: &str = include_str!(concat!(
	env!("CARGO_MANIFEST_DIR"),
	"/fixtures/rpc_supported_clients/manifest.json"
));
const V1: &str = include_str!(concat!(
	env!("CARGO_MANIFEST_DIR"),
	"/fixtures/rpc_supported_clients/v1.json"
));
const V2: &str = include_str!(concat!(
	env!("CARGO_MANIFEST_DIR"),
	"/fixtures/rpc_supported_clients/v2.json"
));
const CURRENT: &str = include_str!(concat!(
	env!("CARGO_MANIFEST_DIR"),
	"/fixtures/rpc_supported_clients/current.json"
));

fn write_file(dir: &Path, name: &str, contents: &str) {
	let path = dir.join(name);

	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent).expect("create parent");
	}

	fs::write(path, contents).expect("write fixture");
}

fn fixture_copy() -> TempDir {
	let dir = tempfile::tempdir().expect("tempdir");
	write_file(dir.path(), "manifest.json", MANIFEST);
	write_file(dir.path(), "v1.json", V1);
	write_file(dir.path(), "v2.json", V2);
	write_file(dir.path(), "current.json", CURRENT);
	dir
}

fn manifest_value() -> Value {
	serde_json::from_str(MANIFEST).expect("fixture manifest")
}

fn write_manifest(dir: &Path, manifest: &Value) {
	write_file(
		dir,
		"manifest.json",
		&serde_json::to_string_pretty(manifest).expect("serialize manifest"),
	);
}

fn root_of(dir: &Path) -> Utf8PathBuf {
	Utf8PathBuf::from_path_buf(dir.to_path_buf()).expect("UTF-8 path")
}

fn load(dir: &Path) -> anyhow::Result<SupportedClients> {
	SupportedClients::load(&dir.join("manifest.json"))
}

fn current_spec() -> ApiSpec {
	ApiSpec::from_json(CURRENT).expect("current fixture spec")
}

fn manifest_error(update: impl FnOnce(&mut Value)) -> String {
	let dir = fixture_copy();
	let mut manifest = manifest_value();
	update(&mut manifest);
	write_manifest(dir.path(), &manifest);
	let error = load(dir.path()).expect_err("manifest should be rejected");
	format!("{error:#}")
}

#[test]
fn fixture_checks_old_compatible_clients_and_additive_changes() {
	let dir = fixture_copy();
	let clients = load(dir.path()).expect("fixture manifest loads");
	assert_eq!(clients.protocol_minimum, 1);
	assert_eq!(clients.current_protocol, 3);
	assert_eq!(
		clients
			.baselines
			.iter()
			.map(|baseline| (baseline.protocol, baseline.baseline.as_str()))
			.collect::<Vec<_>>(),
		vec![(1, "v1.json"), (2, "v2.json"), (3, "current.json")]
	);
	// v1 and v2 are old spec versions that are migrated when read.
	assert_eq!(clients.baselines[0].spec.leptoskit_rpc_spec, 4);
	assert_eq!(clients.baselines[1].spec.leptoskit_rpc_spec, 4);
	assert_eq!(clients.baselines[2].status, GenerationStatus::Current);

	let current = current_spec();
	assert!(clients.compare(&current, false).is_empty());
	let root = root_of(dir.path());
	let config = LeptoskitConfig::default();
	check(
		&config,
		&root,
		None,
		Some("manifest.json"),
		Some("current.json"),
		false,
	)
	.expect("unchanged current spec is compatible with every supported client");

	let mut additive: Value = serde_json::from_str(CURRENT).expect("current JSON");
	let functions = additive["functions"].as_array_mut().expect("functions");
	let list = functions
		.iter_mut()
		.find(|function| function["name"] == "list_todos")
		.expect("list_todos");
	list["params"].as_array_mut().expect("params").push(json!({
		"name": "cursor",
		"docs": "Continues after this cursor.",
		"schema": { "type": "string" },
		"required": false
	}));

	let mut added = functions[0].clone();
	added["name"] = json!("archive_todo");
	added["struct_name"] = json!("ArchiveTodo");
	added["docs"] = json!("Archives a todo.");
	added["path"] = json!("/api/archive_todo");
	added["params"] = json!([]);
	added["output_schema"] = json!({ "type": "boolean" });
	functions.push(added);

	let additive = ApiSpec::from_json(&additive.to_string()).expect("additive spec");
	assert!(clients.compare(&additive, false).is_empty());
}

#[test]
fn breaking_changes_are_reported_for_the_oldest_supported_client() {
	let dir = fixture_copy();
	let clients = load(dir.path()).expect("fixture manifest loads");
	let mut broken: Value = serde_json::from_str(CURRENT).expect("current JSON");
	let create = broken["functions"]
		.as_array_mut()
		.expect("functions")
		.iter_mut()
		.find(|function| function["name"] == "create_todo")
		.expect("create_todo");
	create["params"][0]["schema"] = json!({ "type": "integer" });

	let broken = ApiSpec::from_json(&broken.to_string()).expect("broken spec");
	let failures = clients.compare(&broken, false);
	assert_eq!(failures.len(), 3);
	assert_eq!(failures[0].protocol, 1);
	assert_eq!(failures[0].baseline, "v1.json");
	assert!(
		failures[0]
			.breaks
			.iter()
			.any(|line| line.contains("argument `title` schema")),
		"{:?}",
		failures[0].breaks
	);
	assert_eq!(failures[1].protocol, 2);
	assert_eq!(failures[2].protocol, 3);

	write_file(
		dir.path(),
		"broken.json",
		&broken.to_json().expect("serialize"),
	);
	let root = root_of(dir.path());
	let error = check(
		&LeptoskitConfig::default(),
		&root,
		None,
		Some("manifest.json"),
		Some("broken.json"),
		false,
	)
	.expect_err("breaking change must fail");
	let message = format!("{error:#}");
	assert!(
		message.contains(
			"3 contract change(s) across 3 still-supported client protocol generation(s)"
		),
		"{message}"
	);
}

#[test]
fn deprecated_generations_remain_checked_until_retired() {
	let dir = fixture_copy();
	let mut manifest = manifest_value();
	manifest["generations"][1]["status"] = json!("deprecated");
	manifest["generations"][1]["deprecated_in_protocol"] = json!(3);
	write_manifest(dir.path(), &manifest);

	let clients = load(dir.path()).expect("deprecated manifest loads");
	assert_eq!(clients.baselines.len(), 3);
	assert_eq!(clients.baselines[1].status, GenerationStatus::Deprecated);

	let mut broken: Value = serde_json::from_str(CURRENT).expect("current JSON");
	broken["functions"]
		.as_array_mut()
		.expect("functions")
		.retain(|function| function["name"] != "get_todo");
	let broken = ApiSpec::from_json(&broken.to_string()).expect("broken spec");
	let failures = clients.compare(&broken, false);
	assert_eq!(
		failures
			.iter()
			.map(|failure| failure.protocol)
			.collect::<Vec<_>>(),
		vec![1, 2, 3]
	);
}

#[test]
fn staged_retirement_requires_explicit_minimum_and_removes_the_baseline_check() {
	let dir = fixture_copy();
	// Make v1 demand an operation the current spec no longer serves.
	let mut v1: Value = serde_json::from_str(V1).expect("v1 JSON");

	let mut legacy = v1["functions"][0].clone();
	legacy["name"] = json!("legacy_ping");
	legacy["struct_name"] = json!("LegacyPing");
	legacy["docs"] = json!("Old protocol ping.");
	legacy["path"] = json!("/api/legacy_ping");
	legacy["params"] = json!([]);
	legacy["output_schema"] = json!({ "type": "string" });

	v1["functions"]
		.as_array_mut()
		.expect("functions")
		.push(legacy);
	write_file(dir.path(), "v1.json", &v1.to_string());

	let root = root_of(dir.path());
	let config = LeptoskitConfig::default();
	let current = current_spec();
	let failures = load(dir.path())
		.expect("manifest loads")
		.compare(&current, false);
	assert!(
		failures[0]
			.breaks
			.iter()
			.any(|line| line.contains("legacy_ping")),
		"{:?}",
		failures[0].breaks
	);
	let error = check(
		&config,
		&root,
		None,
		Some("manifest.json"),
		Some("current.json"),
		false,
	)
	.expect_err("supported oldest baseline must catch the removal");
	assert!(
		format!("{error:#}").contains("still-supported client protocol generation"),
		"{error:#}"
	);

	let mut manifest = manifest_value();
	manifest["protocol_minimum"] = json!(2);
	manifest["generations"][0] = json!({
		"protocol": 1,
		"status": "retired",
		"deprecated_in_protocol": 2,
		"retired_in_protocol": 3
	});
	write_manifest(dir.path(), &manifest);
	fs::remove_file(dir.path().join("v1.json")).expect("remove retired baseline");

	let clients = load(dir.path()).expect("retired manifest loads");
	assert_eq!(clients.protocol_minimum, 2);
	assert_eq!(
		clients
			.baselines
			.iter()
			.map(|baseline| (baseline.protocol, baseline.baseline.as_str()))
			.collect::<Vec<_>>(),
		vec![(2, "v2.json"), (3, "current.json")]
	);
	check(
		&config,
		&root,
		None,
		Some("manifest.json"),
		Some("current.json"),
		false,
	)
	.expect("explicit retirement removes the retired baseline check");
}

#[test]
fn premature_drops_gaps_and_unstaged_retirement_are_rejected() {
	let missing_first = manifest_error(|manifest| {
		manifest["generations"]
			.as_array_mut()
			.expect("generations")
			.remove(0);
	});
	assert!(
		missing_first.contains("protocol generation 1 is missing")
			&& missing_first.contains("without gaps"),
		"{missing_first}"
	);

	let missing_middle = manifest_error(|manifest| {
		manifest["generations"]
			.as_array_mut()
			.expect("generations")
			.remove(1);
	});
	assert!(
		missing_middle.contains("protocol generation 2 is missing"),
		"{missing_middle}"
	);

	let premature_minimum = manifest_error(|manifest| {
		manifest["protocol_minimum"] = json!(2);
	});
	assert!(
		premature_minimum.contains("protocol generation 1 is still supported")
			&& premature_minimum.contains("below `protocol_minimum` 2"),
		"{premature_minimum}"
	);

	let unstaged_retirement = manifest_error(|manifest| {
		manifest["protocol_minimum"] = json!(2);
		manifest["generations"][0] = json!({ "protocol": 1, "status": "retired" });
	});
	assert!(
		unstaged_retirement.contains("lacks staged deprecation"),
		"{unstaged_retirement}"
	);

	let unseparated_stages = manifest_error(|manifest| {
		manifest["protocol_minimum"] = json!(2);
		manifest["generations"][0] = json!({
			"protocol": 1,
			"status": "retired",
			"deprecated_in_protocol": 3,
			"retired_in_protocol": 3
		});
	});
	assert!(
		unseparated_stages.contains("expected 1 < deprecated_in_protocol < retired_in_protocol"),
		"{unseparated_stages}"
	);

	let retired_with_baseline = manifest_error(|manifest| {
		manifest["protocol_minimum"] = json!(2);
		manifest["generations"][0] = json!({
			"protocol": 1,
			"status": "retired",
			"baseline": "v1.json",
			"deprecated_in_protocol": 2,
			"retired_in_protocol": 3
		});
	});
	assert!(
		retired_with_baseline.contains("retired protocol generation 1 must not list a `baseline`"),
		"{retired_with_baseline}"
	);

	let retired_above_minimum = manifest_error(|manifest| {
		manifest["generations"][0] = json!({
			"protocol": 1,
			"status": "retired",
			"deprecated_in_protocol": 2,
			"retired_in_protocol": 3
		});
	});
	assert!(
		retired_above_minimum
			.contains("retired protocol generation 1 must be below `protocol_minimum` 1"),
		"{retired_above_minimum}"
	);

	let duplicate_protocol = manifest_error(|manifest| {
		manifest["generations"][1]["protocol"] = json!(1);
	});
	assert!(
		duplicate_protocol.contains("protocol generation 1 is listed more than once"),
		"{duplicate_protocol}"
	);

	let beyond_current = manifest_error(|manifest| {
		manifest["generations"]
			.as_array_mut()
			.expect("generations")
			.push(json!({
				"protocol": 4,
				"status": "supported",
				"baseline": "current.json"
			}));
	});
	assert!(
		beyond_current.contains("protocol generation 4 is beyond `current_protocol` 3"),
		"{beyond_current}"
	);

	let huge_current = manifest_error(|manifest| {
		manifest["current_protocol"] = json!(u32::MAX);
	});
	assert!(
		huge_current.contains("protocol generation 4 is missing"),
		"{huge_current}"
	);

	let current_not_marked = manifest_error(|manifest| {
		manifest["generations"][2] = json!({
			"protocol": 3,
			"status": "supported",
			"baseline": "current.json"
		});
	});
	assert!(
		current_not_marked.contains("protocol generation 3 must have status `current`"),
		"{current_not_marked}"
	);

	let current_without_baseline = manifest_error(|manifest| {
		manifest["generations"][2]
			.as_object_mut()
			.expect("generation")
			.remove("baseline");
	});
	assert!(
		current_without_baseline.contains("protocol generation 3 is current but has no `baseline`"),
		"{current_without_baseline}"
	);
}

#[test]
fn current_protocol_one_requires_and_checks_its_shipped_baseline() {
	let dir = fixture_copy();
	let manifest = json!({
		"leptoskit_rpc_clients": 1,
		"protocol_minimum": 1,
		"current_protocol": 1,
		"generations": [
			{ "protocol": 1, "status": "current", "baseline": "v1.json" }
		]
	});
	write_manifest(dir.path(), &manifest);
	let root = root_of(dir.path());
	let config = LeptoskitConfig::default();
	check(
		&config,
		&root,
		None,
		Some("manifest.json"),
		Some("v1.json"),
		false,
	)
	.expect("unchanged current generation passes against its shipped baseline");

	let mut changed: Value = serde_json::from_str(V1).expect("v1 JSON");
	changed["functions"][0]["params"][0]["schema"] = json!({ "type": "integer" });
	write_file(dir.path(), "changed.json", &changed.to_string());
	let error = check(
		&config,
		&root,
		None,
		Some("manifest.json"),
		Some("changed.json"),
		false,
	)
	.expect_err("a changed current spec must still fail against a single shipped baseline");
	assert!(
		format!("{error:#}").contains(
			"1 contract change(s) across 1 still-supported client protocol generation(s)"
		),
		"{error:#}"
	);

	let missing_baseline = json!({
		"leptoskit_rpc_clients": 1,
		"protocol_minimum": 1,
		"current_protocol": 1,
		"generations": [
			{ "protocol": 1, "status": "current" }
		]
	});
	write_manifest(dir.path(), &missing_baseline);
	let error = load(dir.path()).expect_err("current generation needs a baseline");
	assert!(
		error
			.to_string()
			.contains("protocol generation 1 is current but has no `baseline`"),
		"{error}"
	);
}

#[test]
fn missing_or_invalid_baselines_and_manifests_are_rejected() {
	let dir = fixture_copy();
	fs::remove_file(dir.path().join("v1.json")).expect("remove baseline");
	let error = format!("{:#}", load(dir.path()).expect_err("missing baseline"));
	assert!(
		error.contains("could not inspect baseline `v1.json` for protocol generation 1"),
		"{error}"
	);

	let dir = fixture_copy();
	write_file(dir.path(), "v1.json", "not json");
	let error = format!("{:#}", load(dir.path()).expect_err("malformed baseline"));
	assert!(
		error.contains("reading baseline `v1.json` for protocol generation 1"),
		"{error}"
	);

	let empty_baseline = manifest_error(|manifest| {
		manifest["generations"][0]["baseline"] = json!(" ");
	});
	assert!(
		empty_baseline.contains("protocol generation 1 is supported but has no `baseline`"),
		"{empty_baseline}"
	);

	let duplicate_baseline = manifest_error(|manifest| {
		manifest["generations"][1]["baseline"] = json!("v1.json");
	});
	assert!(
		duplicate_baseline.contains(
			"baseline `v1.json` for protocol generation 2 duplicates baseline `v1.json` for \
			 protocol generation 1 after path normalization"
		),
		"{duplicate_baseline}"
	);

	let dot_alias_duplicate = manifest_error(|manifest| {
		manifest["generations"][1]["baseline"] = json!("./v1.json");
	});
	assert!(
		dot_alias_duplicate.contains(
			"baseline `./v1.json` for protocol generation 2 duplicates baseline `v1.json` for \
			 protocol generation 1 after path normalization"
		),
		"{dot_alias_duplicate}"
	);

	let missing_marker = manifest_error(|manifest| {
		manifest
			.as_object_mut()
			.expect("object")
			.remove("leptoskit_rpc_clients");
	});
	assert!(
		missing_marker.contains("missing `leptoskit_rpc_clients` version marker"),
		"{missing_marker}"
	);

	let wrong_version = manifest_error(|manifest| {
		manifest["leptoskit_rpc_clients"] = json!(2);
	});
	assert!(
		wrong_version.contains("uses version 2; this tool reads version 1"),
		"{wrong_version}"
	);

	let unknown_field = manifest_error(|manifest| {
		manifest["native_version"] = json!("1.2.3");
	});
	assert!(
		unknown_field.contains("unknown field `native_version`"),
		"{unknown_field}"
	);

	let unknown_generation_field = manifest_error(|manifest| {
		manifest["generations"][0]["bundle_version"] = json!("42");
	});
	assert!(
		unknown_generation_field.contains("unknown field `bundle_version`"),
		"{unknown_generation_field}"
	);

	let unknown_status = manifest_error(|manifest| {
		manifest["generations"][0]["status"] = json!("sunset");
	});
	assert!(
		unknown_status.contains("unknown variant `sunset`"),
		"{unknown_status}"
	);

	let zero_protocol = manifest_error(|manifest| {
		manifest["current_protocol"] = json!(0);
	});
	assert!(
		zero_protocol.contains("`current_protocol` must be at least 1"),
		"{zero_protocol}"
	);

	let dir = fixture_copy();
	write_file(dir.path(), "manifest.json", "{ not json");
	let error = format!("{:#}", load(dir.path()).expect_err("malformed manifest"));
	assert!(
		error.contains("reading supported-client manifest"),
		"{error}"
	);
}

#[test]
fn baseline_paths_resolve_relative_to_the_manifest() {
	let dir = fixture_copy();
	write_file(dir.path(), "rpc/manifest.json", MANIFEST);
	write_file(dir.path(), "rpc/v1.json", V1);
	write_file(dir.path(), "rpc/v2.json", V2);
	write_file(dir.path(), "rpc/current.json", CURRENT);
	write_file(dir.path(), "current.json", CURRENT);

	fs::remove_file(dir.path().join("manifest.json")).expect("move manifest");
	fs::remove_file(dir.path().join("v1.json")).expect("move v1");
	fs::remove_file(dir.path().join("v2.json")).expect("move v2");

	let root = root_of(dir.path());
	check(
		&LeptoskitConfig::default(),
		&root,
		None,
		Some("rpc/manifest.json"),
		Some("current.json"),
		false,
	)
	.expect("baseline paths are relative to the manifest directory");
}

#[test]
fn baseline_paths_allow_subdirectories_and_normal_dot_segments() {
	let dir = fixture_copy();
	let manifest = json!({
		"leptoskit_rpc_clients": 1,
		"protocol_minimum": 1,
		"current_protocol": 3,
		"generations": [
			{ "protocol": 1, "status": "supported", "baseline": "baselines/v1.json" },
			{ "protocol": 2, "status": "supported", "baseline": "./baselines/v2.json" },
			{ "protocol": 3, "status": "current", "baseline": "baselines/./current.json" }
		]
	});
	write_manifest(dir.path(), &manifest);
	write_file(dir.path(), "baselines/v1.json", V1);
	write_file(dir.path(), "baselines/v2.json", V2);
	write_file(dir.path(), "baselines/current.json", CURRENT);

	let clients = load(dir.path()).expect("confined subdirectory baselines load");
	assert_eq!(clients.baselines.len(), 3);
	assert_eq!(clients.baselines[0].baseline, "baselines/v1.json");
	assert_eq!(clients.baselines[1].baseline, "./baselines/v2.json");
	assert_eq!(clients.baselines[2].baseline, "baselines/./current.json");
}

#[test]
fn baseline_paths_must_be_confined_regular_files() {
	let dir = fixture_copy();
	let absolute = dir.path().join("v1.json");
	let absolute_error = manifest_error(|manifest| {
		manifest["generations"][0]["baseline"] = json!(absolute.to_string_lossy());
	});
	assert!(
		absolute_error.contains("must be relative to the manifest directory"),
		"{absolute_error}"
	);

	let device_error = manifest_error(|manifest| {
		manifest["generations"][0]["baseline"] = json!("/dev/null");
	});
	assert!(
		device_error.contains("must be relative to the manifest directory"),
		"{device_error}"
	);

	let parent_error = manifest_error(|manifest| {
		manifest["generations"][0]["baseline"] = json!("../outside.json");
	});
	assert!(
		parent_error.contains("`..` is not allowed"),
		"{parent_error}"
	);

	let nested_parent_error = manifest_error(|manifest| {
		manifest["generations"][0]["baseline"] = json!("sub/../v1.json");
	});
	assert!(
		nested_parent_error.contains("`..` is not allowed"),
		"{nested_parent_error}"
	);

	for empty in [".", "./"] {
		let current_dir_error = manifest_error(|manifest| {
			manifest["generations"][0]["baseline"] = json!(empty);
		});
		assert!(
			current_dir_error.contains("must name a file beneath the manifest directory"),
			"{empty}: {current_dir_error}"
		);
	}

	let directory_error = {
		let dir = fixture_copy();
		fs::create_dir(dir.path().join("baselines")).expect("create baseline directory");
		let mut manifest = manifest_value();
		manifest["generations"][0]["baseline"] = json!("baselines");
		write_manifest(dir.path(), &manifest);
		let error = load(dir.path()).expect_err("directory baseline must be rejected");
		format!("{error:#}")
	};
	assert!(
		directory_error.contains("must be a regular file beneath the manifest directory"),
		"{directory_error}"
	);
}

#[cfg(unix)]
#[test]
fn symlink_escapes_devices_and_canonical_aliases_are_rejected() {
	use std::os::unix::fs::symlink;

	let outside = tempfile::tempdir().expect("outside tempdir");
	write_file(outside.path(), "v1.json", V1);

	let dir = fixture_copy();
	symlink(
		outside.path().join("v1.json"),
		dir.path().join("escape.json"),
	)
	.expect("symlink to outside file");
	let mut manifest = manifest_value();
	manifest["generations"][0]["baseline"] = json!("escape.json");
	write_manifest(dir.path(), &manifest);
	let error = format!(
		"{:#}",
		load(dir.path()).expect_err("symlink file must be rejected")
	);
	assert!(
		error.contains("must be a regular file beneath the manifest directory"),
		"{error}"
	);

	let dir = fixture_copy();
	symlink(outside.path(), dir.path().join("escape_dir")).expect("symlink to outside directory");
	let mut manifest = manifest_value();
	manifest["generations"][0]["baseline"] = json!("escape_dir/v1.json");
	write_manifest(dir.path(), &manifest);
	let error = format!(
		"{:#}",
		load(dir.path()).expect_err("symlinked directory escape must be rejected")
	);
	assert!(
		error.contains("resolves outside the manifest directory"),
		"{error}"
	);

	let dir = fixture_copy();
	symlink("/dev/null", dir.path().join("device.json")).expect("symlink to device");
	let mut manifest = manifest_value();
	manifest["generations"][0]["baseline"] = json!("device.json");
	write_manifest(dir.path(), &manifest);
	let error = format!(
		"{:#}",
		load(dir.path()).expect_err("device symlink must be rejected")
	);
	assert!(
		error.contains("must be a regular file beneath the manifest directory"),
		"{error}"
	);

	let dir = fixture_copy();
	write_file(dir.path(), "real/v1.json", V1);
	symlink("real", dir.path().join("alias")).expect("symlink inside manifest directory");
	let mut manifest = manifest_value();
	manifest["generations"][0]["baseline"] = json!("real/v1.json");
	manifest["generations"][1]["baseline"] = json!("alias/v1.json");
	write_manifest(dir.path(), &manifest);
	let error = format!(
		"{:#}",
		load(dir.path()).expect_err("canonical alias duplicate must be rejected")
	);

	assert!(
		error.contains(
			"baseline `alias/v1.json` for protocol generation 2 resolves to the same file as \
			 baseline `real/v1.json` for protocol generation 1"
		),
		"{error}"
	);
}

#[test]
fn against_mode_is_preserved() {
	let dir = fixture_copy();
	let root = root_of(dir.path());
	let config = LeptoskitConfig::default();
	check(
		&config,
		&root,
		Some("current.json"),
		None,
		Some("current.json"),
		false,
	)
	.expect("unchanged single baseline still passes");

	let mut broken: Value = serde_json::from_str(CURRENT).expect("current JSON");
	broken["functions"]
		.as_array_mut()
		.expect("functions")
		.retain(|function| function["name"] != "get_todo");
	write_file(dir.path(), "broken.json", &broken.to_string());
	let error = check(
		&config,
		&root,
		Some("current.json"),
		None,
		Some("broken.json"),
		false,
	)
	.expect_err("breaking change against a single baseline still fails");
	assert!(
		error.to_string().contains("against current.json"),
		"{error}"
	);
}
