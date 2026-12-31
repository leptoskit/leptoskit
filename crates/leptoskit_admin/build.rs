//! Builds the pages' Wasm client into `leptoskit-admin` when the crate
//! carries one.
//!
//! The release workflow builds the client from `leptoskit_admin_pages` and
//! copies its `pkg/` to `client/pkg/` beside this file before the crate is
//! packaged, so every `leptoskit-admin` built from the published crate,
//! whether by `cargo install` or for a release archive, serves the client
//! made from the same pages. A checkout has no `client/`, and the admin then
//! reads a client from `--client-dir` as before. `LEPTOSKIT_ADMIN_CLIENT`
//! names another build's output directory to embed instead.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;

#[path = "src/client/files.rs"]
mod files;

const VARIABLE: &str = "LEPTOSKIT_ADMIN_CLIENT";
const DIRECTORY: &str = "client";

/// A client for the unit tests, built in the way a real one is.
const FIXTURE: &str = "tests/fixtures/client";

fn main() {
	println!("cargo::rerun-if-env-changed={VARIABLE}");
	println!("cargo::rerun-if-changed={DIRECTORY}");
	println!("cargo::rerun-if-changed={FIXTURE}");

	let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("set by cargo"));
	let root = std::env::var_os(VARIABLE)
		.filter(|root| !root.is_empty())
		.map(PathBuf::from);

	if let Some(root) = &root {
		println!("cargo::rerun-if-changed={}", root.display());
	}

	let root = root.unwrap_or_else(|| manifest.join(DIRECTORY));
	let generated = format!(
		"/// The pages' client, built in when the crate was: each file's name and \
		 bytes.\npub(crate) static EMBEDDED: &[(&str, &[u8])] = {};\n\n/// The tests' client, \
		 built in the same way.\n#[cfg(test)]\nstatic FIXTURE: &[(&str, &[u8])] = {};\n",
		embed(&root.join("pkg")),
		embed(&manifest.join(FIXTURE).join("pkg")),
	);
	let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("set by cargo"));
	std::fs::write(out.join("embedded_client.rs"), generated).expect("write the embedded client");
}

/// The client in `pkg` as a Rust array, which is empty when there is no
/// `pkg`. A `pkg` that isn't a whole client is an error, so a broken copy is
/// never built in as if it were the client.
fn embed(pkg: &Path) -> String {
	let mut array = String::from("&[\n");

	if pkg.is_dir() {
		let paths = files::list(pkg).unwrap_or_else(|error| panic!("{error}"));
		let contents: BTreeMap<_, _> = paths
			.iter()
			.map(|(name, path)| {
				let bytes = std::fs::read(path)
					.unwrap_or_else(|error| panic!("reading {}: {error}", path.display()));
				(name.clone(), bytes)
			})
			.collect();
		files::check(&contents).unwrap_or_else(|error| panic!("{} {error}", pkg.display()));

		for (name, path) in &paths {
			writeln!(
				array,
				"\t({name:?}, include_bytes!({:?})),",
				path.display().to_string()
			)
			.expect("writing to a string");
		}
	}

	array.push(']');
	array
}
