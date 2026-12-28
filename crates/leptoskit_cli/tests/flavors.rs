//! Generated application flavors: separate web builds and refused deployment.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Output;

pub mod support;

use support::Scratch;

/// Runs fixture builds without leaking host coverage instrumentation or
/// flavor settings into the generated application.
fn command(project: &Path, program: &str, arguments: &[&str]) -> Output {
	Command::new(program)
		.args(arguments)
		.current_dir(project)
		.env_remove("API_URL")
		.env_remove("LEPTOSKIT_FLAVOR")
		.env_remove("LEPTOSKIT_APP_TARGET")
		.env_remove("RUSTFLAGS")
		.env("CARGO_TARGET_DIR", project.join("target"))
		.output()
		.expect("run generated application command")
}

/// Includes both Cargo output streams when a generated application fails to
/// build.
fn assert_success(output: &Output) {
	assert!(
		output.status.success(),
		"stdout:\n{}\nstderr:\n{}",
		String::from_utf8_lossy(&output.stdout),
		String::from_utf8_lossy(&output.stderr),
	);
}

/// Writes one square 1024-pixel SVG source icon with a distinct colour.
fn write_icon(project: &Path, relative: &str, background: &str) {
	let path = project.join(relative);
	fs::create_dir_all(path.parent().expect("icon parent directory"))
		.expect("create icon directory");

	let svg = format!(
		"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1024\" height=\"1024\" \
		 viewBox=\"0 0 1024 1024\"><rect width=\"1024\" height=\"1024\" fill=\"{background}\"/>\
		 <circle cx=\"512\" cy=\"512\" r=\"320\" fill=\"white\"/></svg>"
	);
	fs::write(path, svg).expect("write icon");
}

/// Adds the production and staging configuration to the generated project.
fn configure_flavors(project: &Path) {
	let path = project.join("leptoskit.toml");
	let source = fs::read_to_string(&path).expect("read configuration");
	let mut config: toml::Table = toml::from_str(&source).expect("parse configuration");

	let app = config["app"]
		.as_table_mut()
		.expect("configuration has an [app] table");
	app.insert("icon".to_owned(), toml::Value::from("assets/icon.svg"));

	config.insert(
		"env".to_owned(),
		toml::Value::Table(toml::Table::from_iter([(
			"API_URL".to_owned(),
			toml::Value::from("https://water.example"),
		)])),
	);

	let staging: toml::Table = toml::from_str(
		"app.icon = \"flavors/staging/icon.svg\"\nenv.API_URL = \"https://staging.water.example\"\n",
	)
	.expect("parse staging flavor");
	config.insert(
		"flavors".to_owned(),
		toml::Value::Table(toml::Table::from_iter([(
			"staging".to_owned(),
			toml::Value::Table(staging),
		)])),
	);

	let encoded = toml::to_string(&config).expect("encode configuration");
	fs::write(&path, encoded).expect("write configuration");
}

/// Reads every Wasm module the web build produced for one output directory.
fn wasm_bytes(output: &Path) -> Vec<u8> {
	let pkg = output.join("pkg");
	let entries =
		fs::read_dir(&pkg).unwrap_or_else(|error| panic!("read {}: {error}", pkg.display()));
	let mut wasm_files: Vec<PathBuf> = entries
		.filter_map(Result::ok)
		.map(|entry| entry.path())
		.filter(|path| {
			path.extension()
				.is_some_and(|extension| extension == "wasm")
		})
		.collect();
	wasm_files.sort();

	assert!(
		!wasm_files.is_empty(),
		"no Wasm modules under {}",
		pkg.display()
	);
	wasm_files
		.iter()
		.flat_map(|path| fs::read(path).expect("read built Wasm module"))
		.collect()
}

/// Whether `haystack` contains the UTF-8 bytes of `needle`.
fn contains_bytes(haystack: &[u8], needle: &str) -> bool {
	!needle.is_empty()
		&& haystack
			.windows(needle.len())
			.any(|window| window == needle.as_bytes())
}

/// Adds every file under `directory` to `files`, keyed by relative path.
fn collect_files(root: &Path, directory: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
	let entries = fs::read_dir(directory)
		.unwrap_or_else(|error| panic!("read {}: {error}", directory.display()));
	let mut entries: Vec<_> = entries
		.map(|entry| entry.expect("directory entry"))
		.collect();
	entries.sort_by_key(std::fs::DirEntry::file_name);

	for entry in entries {
		let path = entry.path();

		if entry.file_type().expect("entry type").is_dir() {
			collect_files(root, &path, files);
			continue;
		}

		let relative = path
			.strip_prefix(root)
			.expect("relative path")
			.to_path_buf();
		files.insert(relative, fs::read(&path).expect("read production file"));
	}
}

/// Records every file under `directory`, keyed by its relative path.
fn snapshot(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
	let mut files = BTreeMap::new();
	collect_files(directory, directory, &mut files);
	files
}

/// Rejects any file or directory whose name contains `staging`.
fn assert_no_staging(directory: &Path) {
	let entries = fs::read_dir(directory)
		.unwrap_or_else(|error| panic!("read {}: {error}", directory.display()));

	for entry in entries {
		let entry = entry.expect("directory entry");
		let name = entry.file_name().to_string_lossy().into_owned();
		let path = entry.path();

		assert!(
			!name.to_ascii_lowercase().contains("staging"),
			"production output contains staging entry {}",
			path.display()
		);

		if entry.file_type().expect("entry type").is_dir() {
			assert_no_staging(&path);
		}
	}
}

/// Builds the web output for production, or for `flavor` when named.
fn build_web(project: &Path, flavor: Option<&str>) {
	let mut arguments = Vec::new();

	if let Some(flavor) = flavor {
		arguments.extend(["--flavor", flavor]);
	}

	arguments.extend(["build", "--platform", "web"]);
	let output = command(project, env!("CARGO_BIN_EXE_leptoskit"), &arguments);
	assert_success(&output);
}

/// Checks the production web output holds the production endpoint and returns
/// its icon bytes.
fn assert_production_output(dist: &Path) -> Vec<u8> {
	let production_wasm = wasm_bytes(dist);
	assert!(
		contains_bytes(&production_wasm, "https://water.example"),
		"production Wasm does not hold the production API_URL"
	);
	assert!(
		!contains_bytes(&production_wasm, "https://staging.water.example"),
		"production Wasm holds the staging API_URL"
	);

	let production_icon = fs::read(dist.join("icon-512.png")).expect("production icon");
	assert_no_staging(dist);
	production_icon
}

/// Checks the staging web output holds the staging endpoint and a different
/// icon.
fn assert_staging_output(staging_dist: &Path, production_icon: &[u8]) {
	let staging_wasm = wasm_bytes(staging_dist);
	assert!(
		contains_bytes(&staging_wasm, "https://staging.water.example"),
		"staging Wasm does not hold the staging API_URL"
	);
	assert!(
		!contains_bytes(&staging_wasm, "https://water.example"),
		"staging Wasm holds the production API_URL"
	);

	let staging_icon = fs::read(staging_dist.join("icon-512.png")).expect("staging icon");
	assert_ne!(
		production_icon, staging_icon,
		"staging output reuses the production icon"
	);
}

/// Asserts the staging build left the production files byte for byte unchanged.
fn assert_production_unchanged(
	before: &BTreeMap<PathBuf, Vec<u8>>,
	after: &BTreeMap<PathBuf, Vec<u8>>,
) {
	assert_eq!(
		before.keys().collect::<Vec<_>>(),
		after.keys().collect::<Vec<_>>(),
		"the staging build changed the production file list"
	);

	for (path, bytes) in before {
		assert_eq!(
			after.get(path),
			Some(bytes),
			"the staging build changed dist/{}",
			path.display()
		);
	}
}

/// Asserts deploy refuses to run with a flavor and names it.
fn assert_deploy_refused(project: &Path) {
	let refused = command(
		project,
		env!("CARGO_BIN_EXE_leptoskit"),
		&["--flavor", "staging", "deploy"],
	);
	assert!(!refused.status.success(), "deploy accepted a flavor");

	let refusal = format!(
		"{}{}",
		String::from_utf8_lossy(&refused.stdout),
		String::from_utf8_lossy(&refused.stderr)
	);
	assert!(
		refusal.contains("staging"),
		"deploy refusal does not name the flavor: {refusal}"
	);
}

/// Builds a generated application for production and staging and checks that
/// the two web outputs are separate apps.
#[test]
#[ignore = "builds the app twice; run by the `flavors` project-acceptance journey"]
fn a_flavor_builds_a_separate_web_app() {
	let scratch = Scratch::new("flavors");
	let sdk = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
	let created = command(
		&scratch.path,
		env!("CARGO_BIN_EXE_leptoskit"),
		&[
			"new",
			"water",
			"--sdk-path",
			sdk.to_str().expect("SDK path"),
		],
	);
	assert_success(&created);

	let project = scratch.path.join("water");
	write_icon(&project, "assets/icon.svg", "#1d4ed8");
	write_icon(&project, "flavors/staging/icon.svg", "#b45309");
	configure_flavors(&project);

	let index = project.join("water_app/src/routes/index.rs");
	let source = fs::read_to_string(&index).expect("home route");
	let greeting = "\"Hello, leptoskit\"";
	assert!(source.contains(greeting), "{source}");
	fs::write(&index, source.replace(greeting, "env!(\"API_URL\")"))
		.expect("home route shows API_URL");

	build_web(&project, None);

	let dist = project.join("dist");
	assert!(dist.is_dir(), "production dist is missing");
	let before = snapshot(&dist);
	let production_icon = assert_production_output(&dist);

	build_web(&project, Some("staging"));

	let staging_dist = project.join(".leptoskit/flavors/staging/dist");
	assert!(staging_dist.is_dir(), "staging dist is missing");
	assert_staging_output(&staging_dist, &production_icon);
	assert_production_unchanged(&before, &snapshot(&dist));

	assert_deploy_refused(&project);
}
