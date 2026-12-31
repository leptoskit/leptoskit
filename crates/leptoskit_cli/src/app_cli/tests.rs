use std::io::Read;

use clap::Parser;
use flate2::read::GzDecoder;
use ring::signature::Ed25519KeyPair;
use serde_json::json;

use super::*;

mod updates;

/// Most tests are about the commands that come from the server.
fn generate(config: &LeptoskitConfig, spec: &ApiSpec, url: Option<String>) -> Result<Generated> {
	super::generate(config, spec, url, None)
}

fn config() -> LeptoskitConfig {
	LeptoskitConfig::from_toml(
		r#"
        [app]
        name = "notes"
        version = "1.2.3"
        [cli]
        enabled = true
        [rpc]
        include_internal = true
        exclude = ["hidden*"]
    "#,
		Path::new("notes"),
	)
	.unwrap()
}

fn spec() -> ApiSpec {
	ApiSpec::from_json(include_str!("../../tests/fixtures/app_cli.json")).unwrap()
}

#[test]
fn parses_app_commands_and_keeps_rpc_generation_separate() {
	for command in [
		"lk cli enable --workflow",
		"lk cli spec --out cli-spec.json",
		"lk cli generate --from file.json --target aarch64-apple-darwin",
		"lk cli publish --dry-run --target x86_64-apple-darwin --target aarch64-apple-darwin",
		"lk rpc generate --target cli --include-internal",
	] {
		crate::cli::Cli::try_parse_from(command.split_whitespace()).unwrap();
	}
	assert!(
		crate::cli::Cli::try_parse_from(["lk", "cli", "generate", "--include-internal"]).is_err()
	);
}

#[test]
fn enable_preserves_user_configuration_and_workflow() {
	let root = tempfile::tempdir().unwrap();
	let file = root.path().join(CONFIG_FILE);
	let original = "# keep\n[app]\nname = 'notes'\n";
	fs::write(&file, original).unwrap();
	enable(root.path(), true, true).unwrap();
	assert_eq!(fs::read_to_string(&file).unwrap(), original);
	enable(root.path(), false, true).unwrap();
	let enabled = fs::read_to_string(&file).unwrap();

	assert!(enabled.starts_with(original));
	assert!(LeptoskitConfig::load_from(root.path()).unwrap().cli.enabled);
	enable(root.path(), false, true).unwrap();
	assert_eq!(fs::read_to_string(&file).unwrap(), enabled);
	let workflow = root.path().join(".github/workflows/app-cli.yml");
	fs::write(&workflow, "user changes").unwrap();
	assert!(enable(root.path(), false, true).is_err());
	assert_eq!(fs::read_to_string(workflow).unwrap(), "user changes");
}

#[test]
fn annotations_define_the_maximum_surface() {
	let mut config = config();
	let raw = spec();
	let selected = approved_spec(&config, &raw).unwrap();
	assert_eq!(selected.functions.len(), 2);
	assert_eq!(selected.schemas.len(), 2);
	assert!(selected.schema("PrivateStats").is_none());
	config.cli.operations = vec!["find_notes".into()];
	let files = generate(&config, &raw, None).unwrap();

	let sources = files
		.files
		.iter()
		.map(|f| f.contents.as_str())
		.collect::<String>();
	assert!(sources.contains("notes find"));
	assert!(sources.contains("notes:read"));
	for private in [
		"PrivateStats",
		"notes:stats",
		"mcp_only",
		"plain_query",
		"Receipt",
		"add_note",
		"notes:write",
	] {
		assert!(!sources.contains(private), "{private}");
	}
	for disallowed in [
		"internal",
		"hidden_stats",
		"mcp_only",
		"plain_query",
		"missing",
		"*",
	] {
		config.cli.operations = vec!["find_notes".into(), disallowed.to_owned()];
		assert!(
			generate(&config, &raw, None)
				.unwrap_err()
				.to_string()
				.contains(disallowed)
		);
	}
	let mut legacy = raw;

	for f in &mut legacy.functions {
		f.agent = None;
	}

	config.cli.operations.clear();
	assert!(generate(&config, &legacy, None).is_err());
}

#[test]
fn selected_writes_keep_browser_approval_with_wire_enabled() {
	let mut config = config();
	config.cli.name = Some("note_book".into());
	config.cli.operations = vec!["add_note".into()];
	config.rpc.transports = vec!["json".into(), "wire".into()];
	config.rpc.default_transport = "wire".into();
	let mut raw = spec();
	raw.functions[1].agent.as_mut().unwrap().confirm = Some("Add this note?".into());
	let files = generate(&config, &raw, None).unwrap();

	let source = |path: &str| {
		&files
			.files
			.iter()
			.find(|f| f.path == Path::new(path))
			.unwrap()
			.contents
	};
	assert!(source("Cargo.toml").contains("leptoskit_wire = \"0.5\""));
	assert!(source("SKILL.md").contains("note_book discover"));
	assert!(source("README.md").contains("note_book notes add"));
	assert!(source("README.md").contains("--approval <approval_id>"));
	assert!(source("src/main.rs").contains("api.with_transport(api::Transport::Json)"));
	assert!(source("src/login.rs").contains("notes:write"));
	assert!(!source("src/login.rs").contains("notes:read"));
}

#[test]
fn annotations_cannot_hide_ambiguity_or_invalid_scopes() {
	let mut config = config();
	config.cli.operations = vec!["find_notes".into()];

	for index in [2, 3, 4, 5] {
		let mut spec = spec();
		"find_notes".clone_into(&mut spec.functions[index].name);
		assert!(
			generate(&config, &spec, None)
				.unwrap_err()
				.to_string()
				.contains("duplicate RPC")
		);
	}

	let mut raw = spec();
	"/rpc/find_notes".clone_into(&mut raw.functions[3].path);
	assert!(generate(&config, &raw, None).is_err());
	let mut raw = spec();

	raw.functions[0].scopes.clear();
	assert!(
		generate(&config, &raw, None)
			.unwrap_err()
			.to_string()
			.contains("scopes")
	);
}

#[test]
fn diagnostics_cover_only_selected_schemas() {
	let mut raw = spec();
	raw.functions[1].output_schema = json!({"$ref":"#/components/schemas/Missing"});
	let mut config = config();
	assert!(
		generate(&config, &raw, None)
			.unwrap_err()
			.to_string()
			.contains("functions.add_note.output")
	);
	config.cli.operations = vec!["find_notes".into()];
	generate(&config, &raw, None).unwrap();
	raw.functions[0].output = leptoskit_rpc_codegen::HttpOutput::Other {
		content_type: "application/example".into(),
	};
	assert!(generate(&config, &raw, None).is_err());
}

#[test]
fn embeds_the_effective_origin_and_exact_command_name() {
	let mut config = config();
	config.cli.name = Some("note_book".into());
	let mut raw = spec();
	let check = |config: &LeptoskitConfig, spec: &ApiSpec, url: Option<String>, expected: &str| {
		let files = generate(config, spec, url).unwrap();
		let source = |path: &str| {
			&files
				.files
				.iter()
				.find(|f| f.path == Path::new(path))
				.unwrap()
				.contents
		};
		assert!(source("Cargo.toml").contains("name = \"note_book\""));
		assert!(source("src/main.rs").contains("name = \"note_book\""));
		assert!(source("src/login.rs").contains("APP: &str = \"note_book\""));
		assert!(
			source("src/api/mod.rs").contains(&format!("DEFAULT_SERVER_URL: &str = {expected:?};"))
		);
	};
	check(&config, &raw, None, "https://spec.example");
	raw.servers.clear();
	check(&config, &raw, None, "");
	config.rpc.servers = vec!["https://rpc.example".into()];

	check(&config, &raw, None, "https://rpc.example");
	config.cli.server_url = Some("https://cli.example".into());
	check(&config, &raw, None, "https://cli.example");
	check(
		&config,
		&raw,
		Some("https://override.example".into()),
		"https://override.example",
	);
	assert!(generate(&config, &raw, Some("http://untrusted.example".into())).is_err());
}

#[test]
fn selection_defaults_to_host_and_rejects_wrong_or_duplicate_triples() {
	let mut config = config();
	let host = crate::wasm::host_target_triple().unwrap();

	if TARGETS.contains(&host) {
		assert_eq!(targets(&config.cli, vec![], false).unwrap(), [host]);
	}

	config.cli.target = Some(TARGETS[1].to_owned());
	config.cli.publish.targets = vec![TARGETS[0].to_owned()];
	assert_eq!(targets(&config.cli, vec![], false).unwrap(), [TARGETS[1]]);
	assert_eq!(targets(&config.cli, vec![], true).unwrap(), [TARGETS[0]]);

	assert_eq!(
		targets(&config.cli, vec![TARGETS[2].into()], true).unwrap(),
		[TARGETS[2]]
	);
	assert!(targets(&config.cli, vec!["../bad".into()], true).is_err());
	assert!(targets(&config.cli, vec![TARGETS[0].to_owned(); 2], true).is_err());
	let workflow = workflow_template();

	for target in TARGETS {
		assert!(workflow.contains(&format!("target: {target}")));
		assert!(workflow.contains(&format!("--target {target}")));
	}
}

#[test]
fn releases_are_signed_and_archives_are_reproducible() {
	let mut manifest = release::Manifest {
		schema_version: 1,
		app: "notes".into(),
		name: "notes".into(),
		version: "1.2.3".parse().unwrap(),
		artifacts: vec![],
	};
	let (artifact, archive) = release::package(&manifest, TARGETS[1], b"program").unwrap();
	assert_eq!(
		release::package(&manifest, TARGETS[1], b"program")
			.unwrap()
			.1,
		archive
	);
	artifact.verify(&archive).unwrap();
	let mut changed = archive.clone();
	changed[0] ^= 1;
	assert!(artifact.verify(&changed).is_err());
	let mut tar = tar::Archive::new(GzDecoder::new(archive.as_slice()));

	let mut entries = tar.entries().unwrap();
	let mut entry = entries.next().unwrap().unwrap();
	assert_eq!(entry.path().unwrap().as_ref(), Path::new("notes.exe"));
	assert_eq!(entry.header().mode().unwrap(), 0o755);
	let mut bytes = Vec::new();
	entry.read_to_end(&mut bytes).unwrap();
	assert_eq!(bytes, b"program");
	assert!(entries.next().is_none());

	manifest.artifacts.push(artifact);
	let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
	let signed = manifest.sign(&key).unwrap();
	let trusted = signed.public_key.clone();
	let mut signed: release::SignedRelease =
		serde_json::from_slice(&serde_json::to_vec_pretty(&signed).unwrap()).unwrap();
	signed.verify("notes", &trusted).unwrap();
	assert!(signed.verify("other", &trusted).is_err());
	assert!(signed.verify("notes", &"00".repeat(32)).is_err());
	signed.manifest.artifacts[0].sha256 = "00".repeat(32);
	assert!(signed.verify("notes", &trusted).is_err());
}

#[test]
fn refuses_changed_files_and_invalid_ci_builds() {
	let root = tempfile::tempdir().unwrap();
	let out = workspace(root.path()).unwrap();
	let generated = generate(&config(), &spec(), None).unwrap();
	let project = build::Project::new("notes", &generated, &out).unwrap();
	let file = fs::read_dir(out.join("projects"))
		.unwrap()
		.next()
		.unwrap()
		.unwrap()
		.path()
		.join("Cargo.toml");
	fs::write(&file, "user edit").unwrap();
	assert!(build::Project::new("notes", &generated, &out).is_err());
	assert_eq!(fs::read_to_string(&file).unwrap(), "user edit");

	assert!(build::verify_target(b"fake", TARGETS[0]).is_err());
	assert!(
		publish::run(
			publish::Signer::load(&config(), true).unwrap(),
			&out,
			&project,
			&[TARGETS[0].into()],
			Some(root.path()),
		)
		.is_err()
	);
	assert!(!out.join("releases").exists());
}

#[test]
fn own_commands_are_found_by_a_path_that_every_machine_shares() {
	let mut config = config();
	let sources = |config: &LeptoskitConfig| {
		let root = tempfile::tempdir().unwrap();
		let dir = root.path().join("commands");
		fs::create_dir(&dir).unwrap();
		fs::write(
			dir.join("Cargo.toml"),
			"[package]\nname = 'notes-commands'\n",
		)
		.unwrap();
		let own = commands::Crate::load(root.path(), &config.cli).unwrap();
		super::generate(config, &spec(), None, own.as_ref())
			.unwrap()
			.files
			.into_iter()
			.map(|file| file.contents)
			.collect::<String>()
	};
	assert!(!sources(&config).contains("app_commands"));
	config.cli.commands = Some("./commands/".into());
	let first = sources(&config);
	assert!(first.contains(
		"app_commands = { package = \"notes-commands\", path = \"../../../../commands\" }"
	));
	assert_eq!(first, sources(&config));
}

#[test]
fn own_commands_need_a_crate() {
	let root = tempfile::tempdir().unwrap();
	let mut config = config();
	config.cli.commands = Some("commands".into());
	let error = || {
		commands::Crate::load(root.path(), &config.cli)
			.unwrap_err()
			.to_string()
	};
	assert!(error().contains("can't be read"), "{}", error());
	fs::create_dir(root.path().join("commands")).unwrap();
	fs::write(root.path().join("commands/Cargo.toml"), "[workspace]\n").unwrap();
	assert!(error().contains("no package name"), "{}", error());
}

#[cfg(unix)]
#[test]
fn refuses_redirected_output() {
	let root = tempfile::tempdir().unwrap();
	std::os::unix::fs::symlink(root.path(), root.path().join(".leptoskit")).unwrap();
	assert!(workspace(root.path()).is_err());
	assert!(!root.path().join("cli").exists());
}
