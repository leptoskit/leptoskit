//! Exercise the app CLI from server export through a signed local release.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::process::Output;

use leptoskit_cli::app_cli::release::SignedRelease;
use leptoskit_config::cli::SIGNING_KEY_ENV;
use ring::signature::Ed25519KeyPair;
use ring::signature::KeyPair;
use serde_json::Value;
use serde_json::json;

const CONFIG: &str = r#"
[app]
name = "notes"
version = "1.2.3"
[cli]
name = "note_book"
server_url = "https://notes.example"
[rpc]
include_internal = true
exclude = ["hidden*"]
servers = ["https://rpc.example"]
"#;
const SPEC: &str = include_str!("fixtures/app_cli.json");

fn lk(dir: &Path) -> Command {
	let mut cmd = Command::new(env!("CARGO_BIN_EXE_lk"));
	cmd.current_dir(dir).env_remove(SIGNING_KEY_ENV);
	cmd
}

fn success(cmd: &mut Command) -> String {
	let output = cmd.output().unwrap();
	assert!(
		output.status.success(),
		"{:?}: {}",
		cmd.get_args(),
		String::from_utf8_lossy(&output.stderr)
	);
	String::from_utf8(output.stdout).unwrap()
}

fn denied(output: &Output, reason: &str) {
	let error = String::from_utf8_lossy(&output.stderr);
	assert!(
		!output.status.success() && error.contains(reason),
		"{reason}: {error}"
	);
}

#[test]
fn app_cli_cannot_opt_in_a_denied_operation() {
	let root = tempfile::tempdir().unwrap();
	let dir = root.path();
	fs::write(dir.join("spec.json"), SPEC).unwrap();
	for name in [
		"plain_query",
		"internal",
		"hidden_stats",
		"mcp_only",
		"absent",
	] {
		let config = CONFIG.replace(
			"[cli]",
			&format!("[cli]\nenabled = true\noperations = ['find_notes', '{name}']"),
		);
		fs::write(dir.join("leptoskit.toml"), config).unwrap();

		for args in [&["generate"][..], &["publish", "--dry-run"]] {
			denied(
				&lk(dir)
					.arg("cli")
					.args(args)
					.args([
						"--from",
						"spec.json",
						"--target",
						"x86_64-unknown-linux-gnu",
					])
					.output()
					.unwrap(),
				name,
			);
		}
	}
	assert!(!dir.join(".leptoskit/cli").exists());

	// The generic target still generates flat commands, including ordinary RPCs.
	success(lk(dir).args([
		"rpc",
		"generate",
		"--target",
		"cli",
		"--from",
		"spec.json",
		"--out",
		"legacy",
	]));
	let main = fs::read_to_string(dir.join("legacy/src/main.rs")).unwrap();
	assert!(main.contains("plain-query") && main.contains("find-notes"));
}

fn server(dir: &Path) {
	fs::write(dir.join("leptoskit.toml"), CONFIG).unwrap();
	fs::write(dir.join("spec.json"), SPEC).unwrap();
	fs::write(
		dir.join("Cargo.toml"),
		"[workspace]\n[package]\nname = 'notes'\nversion = '1.2.3'\nedition = '2021'\n",
	)
	.unwrap();
	fs::create_dir(dir.join("src")).unwrap();
	fs::write(
		dir.join("src/main.rs"),
		r#"
fn main() {
    assert!(std::env::var_os("LEPTOSKIT_CLI_SIGNING_KEY").is_none());
    std::fs::copy("spec.json", std::env::var_os("LEPTOSKIT_RPC_SPEC_OUT").unwrap()).unwrap();
}
"#,
	)
	.unwrap();
	fs::write(
		dir.join("build.rs"),
		r#"
fn main() {
    println!("cargo:rerun-if-env-changed=LEPTOSKIT_CLI_SIGNING_KEY");
    assert!(std::env::var_os("LEPTOSKIT_CLI_SIGNING_KEY").is_none());
}
"#,
	)
	.unwrap();
}

fn inspect(bin: &Path, dir: &Path) {
	let run = |args: &[&str]| {
		success(
			Command::new(bin)
				.args(args)
				.env("XDG_CONFIG_HOME", dir)
				.env_remove("NOTE_BOOK_TOKEN"),
		)
	};
	let json = |args: &[&str]| serde_json::from_str::<Value>(&run(args)).unwrap();
	let help = run(&["notes", "--help"]);
	println!("{help}");
	assert!(help.contains("find") && help.contains("add") && !help.contains("stats"));
	let find = run(&["notes", "find", "--help"]);
	assert!(find.contains("--title") && find.contains("notes:read"));
	let snapshot = json(&["snapshot"]);

	assert_eq!(snapshot["kind"], "cli-surface");
	assert_eq!(snapshot["tool"]["name"], "note_book");
	assert_eq!(
		json(&["notes", "find", "--snapshot"])["commands"][0]["path"],
		json!(["notes", "find"])
	);
	let discovery = json(&["discover"]);
	let ops = discovery["operations"].as_array().unwrap();
	assert_eq!(ops.len(), 2);
	let read = ops.iter().find(|op| op["id"] == "find_notes").unwrap();
	assert_eq!(read["path"], json!(["notes", "find"]));

	assert_eq!(read["scopes"], json!(["notes:read"]));
	assert_eq!(read["input_schema"]["required"], json!(["title"]));
	assert_eq!(json(&["describe", "notes", "find"])["operation"], *read);
	assert_eq!(
		discovery["components"]["schemas"]
			.as_object()
			.unwrap()
			.len(),
		2
	);
	assert!(!discovery.to_string().contains("PrivateStats"));
	assert_eq!(json(&["status"])["server"], "https://notes.example");
	assert!(run(&["login", "--help"]).contains("--scope"));
}

// Run with an isolated PATH so even a failing test cannot contact GitHub.
#[cfg(unix)]
fn check_children(dir: &Path, mut publish: Command, target: &str) {
	use std::os::unix::fs::PermissionsExt;

	let tools = dir.join("tools");
	fs::create_dir(&tools).unwrap();
	let config = dir.join("leptoskit.toml");
	let original = fs::read_to_string(&config).unwrap();
	fs::write(
		&config,
		format!(
			"{original}
[cli.publish]
provider = 'github'
repository = 'example/notes'
[[plugins]]
name = 'probe'
command = 'probe'
"
		),
	)
	.unwrap();
	for (name, body) in [
		("probe", r#"/bin/cat >/dev/null; echo '{"ok":true}'"#),
		("rustc", "echo host: \"$TRIPLE\""),
		("cargo", "exit 1"),
		("curl", "/bin/cat cli-spec.json"),
		("git", "echo abc"),
		("gh", "exit 0"),
	] {
		let path = tools.join(name);
		fs::write(
			&path,
			format!(
				"#!/bin/sh
if [ -n \"$LEPTOSKIT_CLI_SIGNING_KEY\" ]; then echo leaked >> children; exit 1; fi
echo {name} >> children
{body}
"
			),
		)
		.unwrap();
		fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
	}
	publish.env("PATH", &tools).env("TRIPLE", target);
	denied(&publish.output().unwrap(), "cargo metadata");

	success(publish.args([
		"--from",
		"https://spec.invalid/notes",
		"--artifacts",
		".leptoskit/cli/bin",
	]));
	let calls = fs::read_to_string(dir.join("children")).unwrap();
	assert!(!calls.contains("leaked"));

	for tool in ["probe", "rustc", "cargo", "curl", "git", "gh"] {
		assert!(calls.lines().any(|line| line == tool), "{tool}: {calls}");
	}

	fs::write(config, original).unwrap();
}

#[test]
#[ignore = "builds an optimized generated Cargo project and needs the crates.io dependencies"]
fn app_cli_host_release() {
	let root = tempfile::tempdir().unwrap();
	let dir = root.path();
	server(dir);
	denied(
		&lk(dir).args(["cli", "generate"]).output().unwrap(),
		"enable",
	);
	println!("{}", success(lk(dir).args(["cli", "enable", "--workflow"])));
	let build = || lk(dir).args(["cli", "generate"]).output().unwrap();
	println!("{}", success(lk(dir).args(["cli", "generate"])));
	let output = dir.join(".leptoskit/cli");

	let bin = output
		.join("bin")
		.read_dir()
		.unwrap()
		.next()
		.unwrap()
		.unwrap()
		.path()
		.join(format!("note_book{}", std::env::consts::EXE_SUFFIX));
	inspect(&bin, dir);

	success(lk(dir).args(["cli", "spec", "--out", "cli-spec.json"]));
	let filtered = fs::read_to_string(dir.join("cli-spec.json")).unwrap();
	assert!(!filtered.contains("PrivateStats") && !filtered.contains("plain_query"));
	let import = [
		"cli",
		"publish",
		"--from",
		"cli-spec.json",
		"--artifacts",
		".leptoskit/cli/bin",
	];
	println!("{}", success(lk(dir).args(import).arg("--dry-run")));
	assert!(!output.join("releases").exists());
	denied(&lk(dir).args(import).output().unwrap(), SIGNING_KEY_ENV);

	// A trusted runner's binary may contain a command since removed from the release.
	let config = dir.join("leptoskit.toml");
	let original = fs::read_to_string(&config).unwrap();
	fs::write(
		&config,
		original.replace("[cli]", "[cli]\noperations = ['find_notes']"),
	)
	.unwrap();
	denied(
		&lk(dir).args(import).arg("--dry-run").output().unwrap(),
		"stale or mismatched",
	);
	fs::write(config, original).unwrap();

	let mut seed = [0; 32];
	getrandom::fill(&mut seed).unwrap();
	let key = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
	let trusted = hex::encode(key.public_key().as_ref());
	let publish = || {
		let mut cmd = lk(dir);
		cmd.args(["cli", "publish"])
			.env(SIGNING_KEY_ENV, hex::encode(seed));
		cmd
	};
	println!("{}", success(&mut publish()));
	let dest = output.join("releases/note_book-v1.2.3");
	let signed: SignedRelease =
		serde_json::from_slice(&fs::read(dest.join("manifest.json")).unwrap()).unwrap();
	let manifest = signed.verify("notes", &trusted).unwrap();
	assert_eq!(manifest.name, "note_book");
	assert_eq!(manifest.artifacts.len(), 1);

	for artifact in &manifest.artifacts {
		assert_eq!(
			artifact.executable,
			bin.file_name().unwrap().to_str().unwrap()
		);
		artifact
			.verify(&fs::read(dest.join(&artifact.file)).unwrap())
			.unwrap();
		assert!(dest.join(format!("{}.sha256", artifact.file)).exists());
	}

	denied(
		&publish().args(&import[2..]).output().unwrap(),
		"already exists",
	);
	#[cfg(unix)]
	check_children(dir, publish(), &manifest.artifacts[0].target);
	fs::write(&bin, "user file").unwrap();
	denied(&build(), "refusing to overwrite");
	assert_eq!(fs::read(&bin).unwrap(), b"user file");
}
