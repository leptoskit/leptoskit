//! Runs the `mutation_testing` binary against a throwaway repository, with a
//! `cargo` that answers from files and notes what it was asked.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Output;

use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;

/// Answers `cargo metadata` and `cargo mutants --list` from files, and leaves
/// results where a real run of `cargo mutants` would.
const CARGO: &str = r#"#!/bin/sh
echo "$*" >> "$ANSWERS/calls.txt"
case "$1 $2" in
metadata*) cat "$ANSWERS/metadata.json" ;;
"mutants --list") cat "$ANSWERS/list.json" ;;
mutants*)
	while [ "$1" != --output ]; do shift; done
	mkdir -p "$2/mutants.out"
	cp "$ANSWERS/outcomes.json" "$2/mutants.out/outcomes.json"
	exit "$(cat "$ANSWERS/status.txt")"
	;;
esac
"#;

/// Line 2 changes on the branch, and only Windows builds line 5.
const BEFORE: &str =
	"pub fn sum(a: u8, b: u8) -> u8 {\n\ta\n}\n#[cfg(windows)]\npub fn one() -> u8 { 1 }\n";
const AFTER: &str =
	"pub fn sum(a: u8, b: u8) -> u8 {\n\ta + b\n}\n#[cfg(windows)]\npub fn one() -> u8 { 1 }\n";

struct Repository {
	directory: TempDir,
	answers: TempDir,
}

impl Repository {
	/// A repository with the packages `leptoskit_a` and `leptoskit_cli`, and a
	/// branch that changes the first.
	fn new() -> Self {
		let repository = Self {
			directory: TempDir::new().unwrap(),
			answers: TempDir::new().unwrap(),
		};
		repository.write("crates/leptoskit_a/src/lib.rs", BEFORE);
		repository.write("crates/leptoskit_cli/src/lib.rs", "");
		repository.git(&["init", "--quiet", "--initial-branch=main"]);
		repository.commit("base");
		repository.git(&["checkout", "--quiet", "-b", "work"]);
		repository.write("crates/leptoskit_a/src/lib.rs", AFTER);
		repository.commit("work");
		repository.answer_metadata();
		repository.answer(
			"list.json",
			&json!([
				mutant(2, "replace + with -"),
				mutant(5, "replace one -> u8 with 0")
			]),
		);
		repository.answer("outcomes.json", &outcomes("MissedMutant"));
		repository.answer("status.txt", &json!(2));
		let cargo = repository.answers.path().join("cargo");
		fs::write(&cargo, CARGO).unwrap();
		fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();

		repository
	}

	/// The path as git reports it: macOS keeps temporary directories behind a
	/// link.
	fn root(&self) -> PathBuf {
		self.directory.path().canonicalize().unwrap()
	}

	fn write(&self, name: &str, text: &str) {
		let path = self.root().join(name);
		fs::create_dir_all(path.parent().unwrap()).unwrap();
		fs::write(path, text).unwrap();
	}

	fn answer(&self, name: &str, answer: &Value) {
		fs::write(self.answers.path().join(name), answer.to_string()).unwrap();
	}

	fn answer_metadata(&self) {
		let packages: Vec<_> = ["leptoskit_a", "leptoskit_cli"]
			.iter()
			.map(|name| {
				let directory = self.root().join("crates").join(name);

				json!({
					"name": name,
					"manifest_path": directory.join("Cargo.toml"),
					"targets": [{ "kind": ["lib"], "src_path": directory.join("src/lib.rs") }],
				})
			})
			.collect();
		self.answer("metadata.json", &json!({ "packages": packages }));
	}

	fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
		let mut command = Command::new(program);
		command.current_dir(self.root());

		// Git exports these to hooks, which would point a fixture at the
		// developer's repository, and a workflow run sets the others.
		for (name, _) in std::env::vars() {
			if name.starts_with("GIT_") || name.starts_with("GITHUB_") {
				command.env_remove(name);
			}
		}

		command
			.env("GIT_CONFIG_GLOBAL", "/dev/null")
			.env("GIT_CONFIG_SYSTEM", "/dev/null");

		command
	}

	fn git(&self, arguments: &[&str]) {
		let status = self.command("git").args(arguments).status().unwrap();
		assert!(status.success(), "git {arguments:?}");
	}

	fn commit(&self, message: &str) {
		self.git(&["add", "."]);
		self.git(&[
			"-c",
			"user.name=Test",
			"-c",
			"user.email=test@example.com",
			"commit",
			"--quiet",
			"--message",
			message,
		]);
	}

	fn run(&self, arguments: &[&str]) -> Output {
		self.binary(arguments).output().unwrap()
	}

	fn binary(&self, arguments: &[&str]) -> Command {
		let path = std::env::join_paths(std::iter::once(self.answers.path().to_owned()).chain(
			std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
		))
		.unwrap();
		let mut command = self.command(env!("CARGO_BIN_EXE_mutation_testing"));
		command
			.args(arguments)
			.env("PATH", path)
			.env("ANSWERS", self.answers.path());

		command
	}

	/// The runs of `cargo mutants` that weren't lists.
	fn runs(&self) -> Vec<String> {
		fs::read_to_string(self.answers.path().join("calls.txt"))
			.unwrap()
			.lines()
			.filter(|call| call.starts_with("mutants") && !call.contains("--list"))
			.map(|call| call.replace(&self.root().display().to_string(), "<root>"))
			.collect()
	}

	fn plan(&self, output: &str) -> Value {
		read_json(&self.root().join(output).join("plan.json"))
	}
}

fn mutant(line: usize, change: &str) -> Value {
	let file = "crates/leptoskit_a/src/lib.rs";

	json!({
		"name": format!("{file}:{line}:4: {change}"),
		"package": "leptoskit_a",
		"file": file,
		"span": { "start": { "line": line, "column": 4 }, "end": { "line": line, "column": 5 } },
	})
}

fn outcomes(summary: &str) -> Value {
	json!({ "outcomes": [
		{ "scenario": "Baseline", "summary": "Success" },
		{ "scenario": { "Mutant": mutant(2, "replace + with -") }, "summary": summary },
	]})
}

fn read_json(path: &Path) -> Value {
	serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn stdout(output: &Output) -> String {
	String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
	String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn a_branch_is_tested_where_it_changes() {
	let repository = Repository::new();
	let output = repository.run(&["changed", "--base", "main"]);

	assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
	assert_eq!(
		repository.runs(),
		[
			"mutants --package leptoskit_a --in-diff <root>/target/mutants/changes.diff \
			 --exclude-re=^crates/leptoskit_a/src/lib\\.rs:(5): \
			 --output <root>/target/mutants/leptoskit_a"
		]
	);
	assert_eq!(
		repository.plan("target/mutants"),
		json!({ "packages": [
			{ "name": "leptoskit_a", "planned": 1, "candidates": 1, "left_out": 1 },
		]})
	);
	let diff = fs::read_to_string(repository.root().join("target/mutants/changes.diff")).unwrap();
	assert!(diff.contains("+\ta + b"), "{diff}");
	let report = stdout(&output);
	assert!(
		report.contains("- `crates/leptoskit_a/src/lib.rs:2` `replace + with -`"),
		"{report}"
	);
}

#[test]
fn uncommitted_changes_count() {
	let repository = Repository::new();
	repository.git(&["checkout", "--quiet", "main"]);
	repository.write("crates/leptoskit_a/src/lib.rs", AFTER);
	let output = repository.run(&["changed", "--base", "main", "--list"]);

	assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
	assert!(
		stderr(&output).contains("leptoskit_a: 1 mutants (and 1 that this machine can't test)")
	);
}

#[test]
fn a_list_tests_nothing() {
	let repository = Repository::new();
	let output = repository.run(&["changed", "--base", "main", "--list"]);

	assert_eq!(output.status.code(), Some(0));
	assert_eq!(repository.runs(), Vec::<String>::new());
	assert_eq!(stdout(&output), "");
}

#[test]
fn a_branch_without_rust_code_has_nothing_to_test() {
	let repository = Repository::new();
	let output = repository.run(&["changed", "--base", "work"]);

	assert_eq!(output.status.code(), Some(0));
	assert_eq!(repository.runs(), Vec::<String>::new());
	assert!(stdout(&output).contains("No code to test"));

	// A changed comment is Rust code that there's no way to break.
	repository.answer("list.json", &json!([]));
	let output = repository.run(&["changed", "--base", "main"]);

	assert_eq!(output.status.code(), Some(0));
	assert_eq!(repository.runs(), Vec::<String>::new());
	assert!(stdout(&output).contains("No code to test"));
}

#[test]
fn options_reach_cargo_mutants() {
	let repository = Repository::new();
	let list: Vec<_> = (0..4).map(|_| mutant(2, "replace + with -")).collect();
	repository.answer("list.json", &json!(list));

	for (options, expected) in [
		(["--limit", "2"], "--shard=0/2 --sharding=round-robin"),
		(["--shard", "1/3"], "--shard=1/3 --sharding=round-robin"),
		(["--jobs", "2"], "--jobs=2"),
	] {
		let mut arguments = vec![
			"package",
			"leptoskit_a",
			"--in-place",
			"--output",
			"results",
		];
		arguments.extend(options);
		let output = repository.run(&arguments);

		assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
		let run = repository.runs().pop().unwrap();
		assert!(run.contains(expected), "{run}");
		assert!(
			run.contains("--output <root>/results/leptoskit_a --in-place"),
			"{run}"
		);
	}
}

#[test]
fn a_slow_package_is_only_tested_by_name() {
	let repository = Repository::new();
	repository.write("crates/leptoskit_cli/src/lib.rs", "pub fn one() {}\n");
	repository.commit("cli");
	let output = repository.run(&["changed", "--base", "HEAD~1"]);

	assert_eq!(output.status.code(), Some(0));
	assert_eq!(repository.runs(), Vec::<String>::new());
	assert!(stdout(&output).contains("- `leptoskit_cli` wasn't tested, because"));

	repository.run(&["package", "leptoskit_cli"]);
	assert_eq!(repository.runs().len(), 1);
}

#[test]
fn strict_fails_on_an_unnoticed_change() {
	let repository = Repository::new();
	let strict = ["package", "leptoskit_a", "--strict"];
	assert_eq!(repository.run(&strict).status.code(), Some(1));

	repository.answer("outcomes.json", &outcomes("CaughtMutant"));
	repository.answer("status.txt", &json!(0));
	assert_eq!(repository.run(&strict).status.code(), Some(0));
}

#[test]
fn a_report_links_to_the_source_and_adds_to_a_file() {
	let repository = Repository::new();
	repository.run(&["package", "leptoskit_a"]);
	repository.write("summary.md", "before\n");
	let output = repository
		.binary(&["report", "target/mutants", "--markdown", "summary.md"])
		.env("GITHUB_SERVER_URL", "https://github.com")
		.env("GITHUB_REPOSITORY", "o/r")
		.env("GITHUB_SHA", "abc")
		.output()
		.unwrap();

	assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
	let summary = fs::read_to_string(repository.root().join("summary.md")).unwrap();
	assert!(
		summary.starts_with("before\n## Mutation testing\n"),
		"{summary}"
	);
	assert!(
		summary.contains("(https://github.com/o/r/blob/abc/crates/leptoskit_a/src/lib.rs#L2)"),
		"{summary}"
	);
}

#[test]
fn a_run_that_breaks_is_an_error() {
	let repository = Repository::new();
	repository.answer("status.txt", &json!(70));
	let output = repository.run(&["package", "leptoskit_a"]);

	assert_eq!(output.status.code(), Some(2));
	assert!(stderr(&output).contains("cargo mutants stopped in leptoskit_a"));

	let output = repository.run(&["changed", "--base", "nowhere"]);
	assert_eq!(output.status.code(), Some(2));
	assert!(stderr(&output).contains("`git merge-base` failed"));
}

#[test]
fn wrong_arguments_are_explained() {
	let repository = Repository::new();

	for (arguments, message) in [
		(vec![], "a command is required"),
		(vec!["mutate"], "unknown command `mutate`"),
		(vec!["package"], "`package` needs a name"),
		(vec!["report"], "`report` needs a name"),
		(
			vec!["package", "nobody"],
			"no workspace package is named `nobody`",
		),
		(vec!["changed", "leptoskit_a"], "`changed` takes no names"),
		(vec!["changed", "--fast"], "unknown argument `--fast`"),
		(vec!["changed", "--base"], "--base needs a value"),
		(
			vec!["package", "leptoskit_a", "--base", "main"],
			"--base only goes with `changed`",
		),
		(
			vec!["changed", "--limit", "0"],
			"--limit needs a number above 0",
		),
		(
			vec!["changed", "--jobs", "x"],
			"--jobs needs a number above 0",
		),
		(vec!["changed", "--shard", "4/4"], "`4/4` isn't a part"),
		(vec!["changed", "--limit", "1", "--shard", "0/2"], "use one"),
	] {
		let output = repository.run(&arguments);

		assert_eq!(output.status.code(), Some(2), "{arguments:?}");
		assert!(
			stderr(&output).contains(message),
			"{arguments:?}: {}",
			stderr(&output)
		);
	}
}
