//! The files a build of the pages' client is made of. `build.rs` compiles
//! this module too, so the client built into `leptoskit-admin` and the one
//! read from a directory have the same files under the same names.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

/// The files every build of the client has.
const REQUIRED: [&str; 2] = ["leptoskit_admin_pages.js", "leptoskit_admin_pages_bg.wasm"];

/// The most files and folders `pkg` may hold.
const MAX_ENTRIES: usize = 128;

/// The files in `pkg` and the folders under it, each by the name the browser
/// asks for: its path from `pkg`, such as
/// `snippets/leptoskit_web-0c938b5ee1188aa1/inline0.js`.
pub(crate) fn list(pkg: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
	let mut files = BTreeMap::new();
	let mut folders = vec![(String::new(), pkg.to_owned())];
	let mut entries = 0;

	while let Some((prefix, folder)) = folders.pop() {
		let listing = |error| format!("listing {}: {error}", folder.display());

		for entry in std::fs::read_dir(&folder).map_err(listing)? {
			let entry = entry.map_err(listing)?;
			let path = entry.path();
			let kind = entry
				.file_type()
				.map_err(|error| format!("inspecting {}: {error}", path.display()))?;
			let name = entry
				.file_name()
				.into_string()
				.map_err(|_| format!("{} has a name that is not text", path.display()))?;
			let name = format!("{prefix}{name}");
			entries += 1;

			if entries > MAX_ENTRIES {
				return Err(format!("{} holds more than a client has", pkg.display()));
			}

			if kind.is_dir() {
				folders.push((format!("{name}/"), path));
				continue;
			}

			if !kind.is_file() {
				return Err(format!(
					"{} is neither a file nor a folder; the client directory holds only the built \
					 client",
					path.display()
				));
			}

			files.insert(name, path);
		}
	}

	Ok(files)
}

/// Whether `files`, by name, are a whole client. One without a file its
/// JavaScript imports looks fine until a browser opens it, and then none of
/// its pages respond.
pub(crate) fn check(files: &BTreeMap<String, impl AsRef<[u8]>>) -> Result<(), String> {
	for required in REQUIRED {
		if files
			.get(required)
			.is_none_or(|bytes| bytes.as_ref().is_empty())
		{
			return Err(format!(
				"has no {required}, so it isn't a build of the admin's pages; build them with \
				 `leptoskit build --release --platform web` in crates/leptoskit_admin_pages"
			));
		}
	}

	for (name, bytes) in files {
		if Path::new(name).extension() != Some("js".as_ref()) {
			continue;
		}

		for import in imports(name, &String::from_utf8_lossy(bytes.as_ref())) {
			if !files.contains_key(&import) {
				return Err(format!("has no {import}, which {name} imports"));
			}
		}
	}

	Ok(())
}

/// The files next to the script `name`, or below it, that it imports.
pub(crate) fn imports(name: &str, script: &str) -> Vec<String> {
	let folder = name.rfind('/').map_or("", |slash| &name[..=slash]);
	let mut imports = Vec::new();

	for quote in ['"', '\''] {
		for (start, opening) in script.match_indices(&format!("{quote}./")) {
			let before = script[..start].trim_end();
			let before = before.strip_suffix('(').map_or(before, str::trim_end);

			if !before.ends_with("from") && !before.ends_with("import") {
				continue;
			}

			if let Some((path, _)) = script[start + opening.len()..].split_once(quote) {
				imports.push(format!("{folder}{path}"));
			}
		}
	}

	imports
}
