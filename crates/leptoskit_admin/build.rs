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

use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;

const VARIABLE: &str = "LEPTOSKIT_ADMIN_CLIENT";
const DIRECTORY: &str = "client";

/// The files a build of the client always has.
const REQUIRED: [&str; 2] = ["leptoskit_admin_pages.js", "leptoskit_admin_pages_bg.wasm"];

fn main() {
	println!("cargo::rerun-if-env-changed={VARIABLE}");
	println!("cargo::rerun-if-changed={DIRECTORY}");

	let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("set by cargo"));
	let root = std::env::var_os(VARIABLE)
		.filter(|root| !root.is_empty())
		.map(PathBuf::from);

	if let Some(root) = &root {
		println!("cargo::rerun-if-changed={}", root.display());
	}

	let root = root.unwrap_or_else(|| manifest.join(DIRECTORY));
	let files = files(&root.join("pkg"));
	let mut generated = String::from(
		"/// The pages' client, built in when the crate was: each file's name and \
		 bytes.\npub(crate) static EMBEDDED: &[(&str, &[u8])] = &[\n",
	);

	for path in &files {
		let name = path
			.file_name()
			.and_then(|name| name.to_str())
			.expect("a client file's name is text");
		writeln!(
			generated,
			"\t({name:?}, include_bytes!({:?})),",
			path.display().to_string()
		)
		.expect("writing to a string");
	}

	generated.push_str("];\n");
	let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("set by cargo"));
	std::fs::write(out.join("embedded_client.rs"), generated).expect("write the embedded client");
}

/// The client's files in `pkg`, sorted, or none when there is no `pkg`.
/// A `pkg` without the client's two files is an error, so a broken copy is
/// never built in as if it were the client.
fn files(pkg: &Path) -> Vec<PathBuf> {
	let Ok(entries) = std::fs::read_dir(pkg) else {
		return Vec::new();
	};
	let mut files: Vec<PathBuf> = entries
		.map(|entry| entry.expect("list the client's files").path())
		.filter(|path| path.is_file())
		.collect();
	files.sort();

	for required in REQUIRED {
		assert!(
			files
				.iter()
				.any(|path| path.file_name().is_some_and(|name| name == required)),
			"{} has no {required}, so it isn't a build of the admin's pages; build them with \
			 `leptoskit build --release --platform web` in crates/leptoskit_admin_pages",
			pkg.display()
		);
	}

	files
}
