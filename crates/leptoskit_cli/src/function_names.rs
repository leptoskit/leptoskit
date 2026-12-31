//! The names of a release client's functions, for crash reports.
//!
//! A release client has no names in it, so a stack from one says
//! `wasm-function[812]`. With `bundle.function_names`, the build writes them
//! to [`FILE`] in `dist/`, next to `pkg/` and not in it, so a server that
//! serves `pkg/` never sends it. The module gets a [`SECTION`] with the id
//! that ties a report to the names, and is otherwise the same.
//!
//! `leptoskit_analytics` reads the file: a gzipped JSON object of the build's
//! id and each module's names in the order of its functions.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use sha2::Digest as _;
use sha2::Sha256;

use crate::wasm::write_uleb128;

/// The file in `dist/`. It has no extension, so the build doesn't compress
/// it again and nothing takes it for a page's asset.
pub const FILE: &str = "function-names";

/// The custom section that holds a module's build id, as other tools name it.
pub const SECTION: &str = "build_id";

/// Takes the names of its functions out of `wasm`, and answers the module
/// and each function's name, in order. The module is what cargo's `strip =
/// "symbols"` leaves.
///
/// wasm-bindgen exports some functions under their own names, which would
/// send them to browsers, so it doesn't get to see them. That strip also
/// takes out `target_features`, and wasm-bindgen passes JavaScript's values
/// another way when it's there.
pub fn take_from(wasm: &[u8]) -> Result<(Vec<u8>, Vec<String>)> {
	// The module's header, which no section holds.
	let mut end = 8;
	let mut kept = wasm.get(..end).unwrap_or(wasm).to_vec();
	let mut names = Vec::new();

	for payload in wasmparser::Parser::new(0).parse_all(wasm) {
		let payload = payload.context("could not parse the compiled wasm")?;
		let Some((_, contents)) = payload.as_section() else {
			continue;
		};
		let start = std::mem::replace(&mut end, usize::try_from(contents.end)?);

		match payload {
			wasmparser::Payload::CustomSection(section) if section.name() == "name" => {
				names = names_in(&section)?;
			}
			wasmparser::Payload::CustomSection(section) if section.name() == "target_features" => {}
			_ => kept.extend(&wasm[start..end]),
		}
	}

	Ok((kept, names))
}

/// Takes the names out of `module`, and answers those of the functions it
/// defines, in order. Each is called by its number there instead, which is
/// what `wasm-opt` calls a function without a name. It sorts by name, so with
/// others it would write another module.
pub fn number(module: &Path) -> Result<Vec<String>> {
	let wasm =
		std::fs::read(module).with_context(|| format!("could not read {}", module.display()))?;
	let (mut wasm, mut names) = take_from(&wasm)?;
	let (imported, defined) = count(&wasm)?;
	let end = imported + defined;
	names.resize(usize::try_from(end)?, String::new());
	names.drain(..usize::try_from(imported)?);

	let mut functions = Vec::new();
	write_uleb128(&mut functions, defined);

	for index in 0..defined {
		let number = index.to_string();
		write_uleb128(&mut functions, imported + index);
		write_uleb128(&mut functions, u32::try_from(number.len())?);
		functions.extend(number.as_bytes());
	}

	// The section's own name, then its list of functions, which is kind 1.
	let mut contents = b"\x04name\x01".to_vec();
	write_uleb128(&mut contents, u32::try_from(functions.len())?);
	contents.extend(functions);
	wasm.push(0);
	write_uleb128(&mut wasm, u32::try_from(contents.len())?);
	wasm.extend(contents);
	std::fs::write(module, wasm)
		.with_context(|| format!("could not write {}", module.display()))?;
	Ok(names)
}

/// How many functions a module imports, and how many it defines.
fn count(wasm: &[u8]) -> Result<(u32, u32)> {
	let (mut imported, mut defined) = (0, 0);

	for payload in wasmparser::Parser::new(0).parse_all(wasm) {
		match payload? {
			wasmparser::Payload::ImportSection(imports) => {
				for import in imports.into_imports() {
					if matches!(import?.ty, wasmparser::TypeRef::Func(_)) {
						imported += 1;
					}
				}
			}
			wasmparser::Payload::FunctionSection(functions) => defined = functions.count(),
			_ => {}
		}
	}

	Ok((imported, defined))
}

/// The names in a module's `name` section, by the functions' indexes.
fn names_in(section: &wasmparser::CustomSectionReader<'_>) -> Result<Vec<String>> {
	let wasmparser::KnownCustom::Name(kinds) = section.as_known() else {
		return Ok(Vec::new());
	};
	let mut names = Vec::new();

	for kind in kinds {
		let wasmparser::Name::Function(functions) = kind? else {
			continue;
		};

		for function in functions {
			let function = function?;
			put(&mut names, usize::try_from(function.index)?, function.name);
		}
	}

	Ok(names)
}

/// Sets the name at `index`, with empty ones before it where there are none.
fn put(names: &mut Vec<String>, index: usize, name: &str) {
	if names.len() <= index {
		names.resize(index + 1, String::new());
	}

	name.clone_into(&mut names[index]);
}

/// Where `wasm-opt` writes the names of `module`'s functions, one
/// `index:name` on each line.
#[must_use]
pub fn map_of(module: &Path) -> PathBuf {
	module.with_extension("names")
}

/// Writes the names of the functions in `modules` to `file`, and marks
/// `modules[0]`, the one the page starts, with the build's id. `wasm-opt` left
/// a list beside each module of the numbers [`number`] gave its functions,
/// and `taken` has the names it took from each.
///
/// The id is a hash of every module, so the same build has the same id.
pub fn collect(modules: &[PathBuf], taken: &[Vec<String>], file: &Path) -> Result<()> {
	let mut hash = Sha256::new();
	let mut names = BTreeMap::new();

	for (module, taken) in modules.iter().zip(taken) {
		let read = |path: &Path| {
			std::fs::read(path).with_context(|| format!("could not read {}", path.display()))
		};
		hash.update(Sha256::digest(read(module)?));

		let map = map_of(module);
		let functions = functions(&String::from_utf8_lossy(&read(&map)?), taken);
		std::fs::remove_file(&map)
			.with_context(|| format!("could not remove {}", map.display()))?;
		let module = module
			.file_name()
			.and_then(|name| name.to_str())
			.context("a module's file name isn't UTF-8")?;
		names.insert(module.to_owned(), functions);
	}

	anyhow::ensure!(
		names.values().flatten().any(|name| !name.is_empty()),
		"the client has no function names for `function_names` to keep; something strips them, such \
		 as `-C strip=symbols` in rustflags"
	);

	let id = &hash.finalize()[..16];
	let main = modules.first().context("the client has no modules")?;
	let mut section = vec![0, u8::try_from(1 + SECTION.len() + id.len())?];
	section.push(u8::try_from(SECTION.len())?);
	section.extend(SECTION.as_bytes());
	section.extend(id);
	std::fs::OpenOptions::new()
		.append(true)
		.open(main)
		.and_then(|mut main| main.write_all(&section))
		.with_context(|| format!("could not mark {}", main.display()))?;

	let build = uuid::Uuid::from_slice(id)?;
	let json = serde_json::to_vec(&serde_json::json!({ "build": build, "modules": names }))?;
	let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
	gzip.write_all(&json)?;
	std::fs::write(file, gzip.finish()?)
		.with_context(|| format!("could not write {}", file.display()))
}

/// The names of the functions in a `wasm-opt` symbol map, as they're written
/// in Rust. A function `wasm-opt` made has an empty one, unless it shares the
/// code of several, when it has the first one's.
fn functions(map: &str, taken: &[String]) -> Vec<String> {
	let mut names = Vec::new();

	for line in map.lines() {
		let Some((index, name)) = line.split_once(':') else {
			continue;
		};
		let Ok(index) = index.parse() else {
			continue;
		};
		let name = name
			.trim_start_matches("byn$mgfn-shared$")
			.split(|digit: char| !digit.is_ascii_digit())
			.next()
			.and_then(|number| number.parse::<usize>().ok())
			.and_then(|number| taken.get(number))
			.map_or("", String::as_str);

		// `#` leaves out the hashes.
		let name = format!("{:#}", rustc_demangle::demangle(name));
		put(&mut names, index, &name);
	}

	names
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_names_of_every_module_are_in_one_file_and_the_first_has_the_id() {
		let dir = tempfile::tempdir().unwrap();
		let empty = b"\0asm\x01\0\0\0";
		let modules = ["app_bg.wasm", "chunk_0.wasm"].map(|name| dir.path().join(name));

		for module in &modules {
			std::fs::write(module, empty).unwrap();
		}

		std::fs::write(
			map_of(&modules[0]),
			"0:fimport$0\n1:1\n2:byn$mgfn-shared$0\n3:other\n",
		)
		.unwrap();
		std::fs::write(map_of(&modules[1]), "0:0\n").unwrap();
		let file = dir.path().join(FILE);
		let taken = [
			vec![
				"_RNvNtCs6a3OGf19Jk1_3app6budget4save".to_owned(),
				String::new(),
			],
			vec!["_ZN3app4page17h0123456789abcdefE".to_owned()],
		];
		collect(&modules, &taken, &file).unwrap();

		let file = std::fs::File::open(file).unwrap();
		let mut names: serde_json::Value =
			serde_json::from_reader(flate2::read::GzDecoder::new(file)).unwrap();
		let build: uuid::Uuid = serde_json::from_value(names["build"].take()).unwrap();
		assert_eq!(
			names["modules"],
			serde_json::json!({
				"app_bg.wasm": ["", "", "app::budget::save", ""],
				"chunk_0.wasm": ["app::page"],
			})
		);

		let main = std::fs::read(&modules[0]).unwrap();
		let sections: Vec<(String, Vec<u8>)> = wasmparser::Parser::new(0)
			.parse_all(&main)
			.filter_map(|payload| match payload.unwrap() {
				wasmparser::Payload::CustomSection(section) => {
					Some((section.name().to_owned(), section.data().to_vec()))
				}
				_ => None,
			})
			.collect();
		assert_eq!(sections, [(SECTION.to_owned(), build.as_bytes().to_vec())]);
		assert_eq!(std::fs::read(&modules[1]).unwrap(), empty);
		assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
	}

	#[test]
	fn a_module_s_names_become_numbers() {
		let custom = |name: &str, contents: &[u8]| {
			let mut section = vec![0, u8::try_from(1 + name.len() + contents.len()).unwrap()];
			section.push(u8::try_from(name.len()).unwrap());
			section.extend(name.as_bytes());
			section.extend(contents);
			section
		};
		// A module that imports one function and defines two, which do nothing.
		let bare = [
			b"\0asm\x01\0\0\0".as_slice(),
			&[1, 4, 1, 0x60, 0, 0],
			b"\x02\x07\x01\x01m\x01f\0\0",
			&[3, 3, 2, 0, 0],
			&[10, 7, 2, 2, 0, 0x0b, 2, 0, 0x0b],
		]
		.concat();
		// The names of the import and of the second function.
		let names = custom("name", b"\x01\x0b\x02\0\x03out\x02\x03app");
		let features = custom("target_features", &[0]);
		let wasm = [&bare, &features, &names].map(Vec::as_slice).concat();
		let taken = ["out", "", "app"].map(str::to_owned).to_vec();
		assert_eq!(take_from(&wasm).unwrap(), (bare.clone(), taken));

		let dir = tempfile::tempdir().unwrap();
		let module = dir.path().join("app_bg.wasm");
		std::fs::write(&module, wasm).unwrap();
		assert_eq!(number(&module).unwrap(), ["", "app"]);
		let numbers = ["", "0", "1"].map(str::to_owned).to_vec();
		let numbered = std::fs::read(module).unwrap();
		assert_eq!(take_from(&numbered).unwrap(), (bare, numbers));
	}

	#[test]
	fn a_client_whose_names_were_stripped_is_an_error() {
		let dir = tempfile::tempdir().unwrap();
		let module = dir.path().join("app_bg.wasm");
		std::fs::write(&module, b"\0asm\x01\0\0\0").unwrap();
		std::fs::write(map_of(&module), "0:fimport$0\n1:627\n").unwrap();
		let file = dir.path().join(FILE);

		let error = collect(&[module], &[vec![String::new(); 700]], &file).unwrap_err();
		assert!(error.to_string().contains("strips them"), "{error}");
		assert!(!file.exists());
	}
}
