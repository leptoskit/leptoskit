//! Validate real TOML documents against the generated editor contract.
#![cfg(feature = "schema")]

use std::path::Path;

use leptoskit_config::LeptoskitConfig;
use leptoskit_config::schema;
use leptoskit_config::schema_url;
use serde_json::Value;

fn document(raw: &str) -> Value {
	let value: toml::Value = toml::from_str(raw).expect("valid TOML");
	serde_json::to_value(value).expect("TOML as JSON")
}

#[test]
fn enabled_target_codepush_requires_a_compatible_native_track() {
	let schema = serde_json::to_value(schema::configuration(&schema_url())).unwrap();
	let validator = jsonschema::validator_for(&schema).unwrap();
	let mut target = serde_json::json!({
		"platform": "ios",
		"codepush": {
			"enabled": true, "server": "https://internal.invalid", "public_keys": ["a".repeat(64)]
		}
	});
	let valid =
		|target: &Value| validator.is_valid(&serde_json::json!({"targets":{"phone":target}}));
	assert!(!valid(&target));
	target["codepush"]["native_track"] = serde_json::json!({"distribution":"internal"});
	assert!(valid(&target));
	target["codepush"]["native_track"]["distribution"] = "direct".into();

	assert!(!valid(&target));
	target["platform"] = "android".into();
	assert!(valid(&target));

	for desktop in ["macos", "linux", "windows"] {
		target["platform"] = desktop.into();
		target["codepush"]["native_track"]["distribution"] = "direct".into();
		assert!(valid(&target), "expected {desktop} direct to be valid");
		target["codepush"]["native_track"]["distribution"] = "internal".into();
		assert!(valid(&target), "expected {desktop} internal to be valid");
	}

	target["codepush"]["native_track"]["distribution"] = "google-play".into();
	assert!(!valid(&target));
	target["codepush"] = serde_json::json!({"enabled":false});
	assert!(valid(&target));

	assert!(validator.is_valid(&document(&format!(
		"[updater]\nenabled = true\nprovider = 'cloud'\nmode = 'force-background'\npublic_keys = \
		 ['{}']\n[updater.signing]\nmacos = 'required'\nwindows = 'required'\nlinux = \
		 'optional'\n",
		"a".repeat(64)
	))));
	assert!(!validator.is_valid(&document(
		"[updater]\nenabled = true\nprovider = 'custom'\n"
	)));
}

#[test]
fn graph_schema_requires_explicit_mode_and_rejects_managed_defaults() {
	let schema = serde_json::to_value(schema::configuration(&schema_url())).unwrap();
	let validator = jsonschema::validator_for(&schema).unwrap();
	let raw = include_str!("fixtures/website-graph.toml");
	validator.validate(&document(raw)).unwrap();
	for changed in [
		raw.replace("mode = \"graph\"", ""),
		raw.replace(
			"mode = \"graph\"",
			"mode = \"graph\"\nbackup_bucket = \"legacy\"",
		),
		raw.replace("engine = \"podman\"", "engine = \"unknown\""),
		raw.replace("probes = true", "probes = \"true\""),
	] {
		assert!(validator.validate(&document(&changed)).is_err());
	}
}

#[test]
fn workspace_schema_rejects_unknown_versions_and_literal_credentials() {
	let generated =
		serde_json::to_value(schema::workspace("https://example.test/workspace.json")).unwrap();
	let validator = jsonschema::validator_for(&generated).unwrap();
	let raw = "format_version=1\n[applications.web]\npath='apps/web'\n[applications.web.bindings.\
	           api]\napplication='api'\nurl-env='API_URL'\ntoken-env='API_TOKEN'\n[applications.\
	           api]\npath='apps/api'\n";
	validator.validate(&document(raw)).unwrap();
	for changed in [
		raw.replace("format_version=1", "format_version=2"),
		raw.replace("API_TOKEN", "literal credential"),
	] {
		assert!(validator.validate(&document(&changed)).is_err());
	}
}

#[test]
fn published_workspace_schema_matches_its_types() {
	let asset = "schemas/leptoskit.workspace.v1.schema.json";
	let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/src");
	let raw = std::fs::read_to_string(root.join(asset)).expect("run schema:update");
	let actual: Value = serde_json::from_str(&raw).unwrap();
	let expected =
		serde_json::to_value(schema::workspace(&format!("https://leptoskit.dev/{asset}"))).unwrap();
	assert_eq!(actual, expected, "run schema:update");
}

#[test]
fn validates_defaults_and_every_project_configuration() {
	let schema = serde_json::to_value(schema::configuration(&schema_url())).expect("schema");
	let validator = jsonschema::validator_for(&schema).expect("valid schema");
	let defaults = LeptoskitConfig::default()
		.to_toml_string()
		.expect("defaults");
	validator
		.validate(&document(&defaults))
		.expect("default configuration");
	validator
		.validate(&document(""))
		.expect("all keys are optional");
	validator
		.validate(&document("[router]\n[l10n]\n[format]\n"))
		.expect("optional sections");
	validator
		.validate(&document(
			"[[rpc.targets]]\nlanguage = 'typescript'\nscaffold = 'full'\n",
		))
		.expect("supported RPC client target");
	validator
		.validate(&document(&format!(
			"[codepush.provenance]\nrepository = 'https://github.com/example/app'\napprovers = \
			 ['{}']\nthreshold = 1\n",
			"b".repeat(64)
		)))
		.expect("provenance policy");

	validator
		.validate(&document(
			"[native]\nplugins = ['http']\nrequired-plugins = ['http']\nrequired-capabilities = \
			 ['host.plugin.rust.async']\noptional-capabilities = ['host.plugin.native.android']\n",
		))
		.expect("native capability requirements");

	fn visit(path: &Path, validator: &jsonschema::Validator) -> usize {
		let mut count = 0;

		for entry in std::fs::read_dir(path).expect("read examples") {
			let path = entry.expect("entry").path();

			if path.is_dir() && path.file_name().is_some_and(|name| name != "target") {
				count += visit(&path, validator);
			} else if path
				.file_name()
				.is_some_and(|name| name == "leptoskit.toml")
			{
				let raw = std::fs::read_to_string(&path).expect("read config");
				validator
					.validate(&document(&raw))
					.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
				count += 1;
			}
		}

		count
	}

	let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
	assert!(visit(&root, &validator) > 0, "exercised real project files");
}

#[test]
fn rejects_unknown_keys_enums_versions_and_out_of_range_numbers() {
	let schema = serde_json::to_value(schema::configuration(&schema_url())).expect("schema");
	let validator = jsonschema::validator_for(&schema).expect("valid schema");

	for raw in [
		"schema_version = 1",
		"schema_version = 2",
		"schema_version = '1'",
		"unknown = true",
		"[app]\nunknown = true",
		"[app]\nrender = 'spa'",
		"[app]\nversion = '1'",
		"[serve]\nport = 65536",
		"[serve]\nport = -1",
		"[build]\nwasm_opt = true",
		"[native]\ntargets = ['fitbit']",
		"[native]\npackage_id = 'bad'",
		"[native]\nrequired-plugins = 'http'",
		"[native]\nrequired-capabilities = [1]",
		"[codepush]\nenabled = true",
		"[codepush]\npublic_keys = ['bad']",
		"[codepush.provenance]\nrepository = 'https://github.com/example/app'",
		"[codepush.provenance]\nrepository = 'https://gitlab.com/a/b'\napprovers = \
		 ['bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb']\nthreshold = 1",
		"[codepush.provenance]\nrepository = 'https://github.com/a/b'\napprovers = []\nthreshold \
		 = 1",
		"[codepush.provenance]\nrepository = 'https://github.com/a/b'\napprovers = \
		 ['bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb']\nthreshold = 0",
		"[format]\nattribute_braces = 'sometimes'",
		"[[plugins]]\nunknown = true",
		"[[rpc.targets]]",
		"[[rpc.targets]]\nlanguage = 'ruby'",
		"[[rpc.targets]]\nlanguage = 'rust'\nscaffold = 'unknown'",
	] {
		assert!(!validator.is_valid(&document(raw)), "accepted {raw}");
	}
}

#[test]
fn all_published_aliases_match_the_generated_contract() {
	let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/src");

	for asset in [
		"schema.json",
		"schemas/leptoskit.schema.json",
		"schemas/leptoskit.v0.schema.json",
	] {
		let id = format!("https://leptoskit.dev/{asset}");
		let expected = serde_json::to_value(schema::configuration(&id)).expect("schema");
		let raw = std::fs::read_to_string(root.join(asset)).expect("committed schema");
		let actual: Value = serde_json::from_str(&raw).expect("JSON schema");
		assert!(actual == expected, "stale {asset}; run schema:update");
	}
}
