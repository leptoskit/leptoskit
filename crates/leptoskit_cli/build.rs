//! Build script for `leptoskit_cli`.
//!
//! 1. Embeds the full agent skill (`skill/files.txt` and every listed file)
//!    into `$OUT_DIR/embedded_skill.rs` so `lk skill`, `lk skill list`,
//!    `lk skill show <topic>`, and `lk skill install` work 100% offline in
//!    packaged and installed binaries.
//! 2. Embeds the SHA-256 of the `DevTools` interface archive released with
//!    this version of the CLI (`LEPTOSKIT_DEVTOOLS_UI_SHA256` or
//!    `devtools-ui.sha256`).
//! 3. Raises the main-thread stack size on Windows binaries to 8 MiB.

use std::fmt::Write as _;
use std::path::Path;

const VARIABLE: &str = "LEPTOSKIT_DEVTOOLS_UI_SHA256";
const FILE: &str = "devtools-ui.sha256";

fn main() {
	// Before the hash's early return: the stack size and embedded skill must
	// be emitted for every build, with or without a DevTools UI hash.
	give_the_windows_binaries_a_large_stack();
	embed_skill();

	println!("cargo::rerun-if-env-changed={VARIABLE}");
	// Cargo counts a watched file that is missing as changed every time, which
	// rebuilt this crate on every build of a checkout without a release's hash.
	if Path::new(FILE).exists() {
		println!("cargo::rerun-if-changed={FILE}");
	}

	let from_env = std::env::var(VARIABLE)
		.ok()
		.map(|hash| hash.trim().to_owned())
		.filter(|hash| !hash.is_empty());
	let from_file = || {
		let manifest = std::env::var("CARGO_MANIFEST_DIR").ok()?;
		let contents = std::fs::read_to_string(Path::new(&manifest).join(FILE)).ok()?;
		let hash = contents.split_whitespace().next()?.to_owned();
		Some(hash)
	};

	let Some(hash) = from_env.or_else(from_file) else {
		return;
	};
	let hash = hash.to_ascii_lowercase();
	assert!(
		hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()),
		"{VARIABLE} (or {FILE}) must be a SHA-256 in hex, not {hash:?}"
	);
	println!("cargo::rustc-env=LEPTOSKIT_DEVTOOLS_UI_HASH={hash}");
}

/// Generates `$OUT_DIR/embedded_skill.rs` from `skill/files.txt` so the full
/// agent skill ships inside `leptoskit_cli` with zero runtime network needs.
fn embed_skill() {
	let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
	let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
	let skill_dir = Path::new(&manifest).join("skill");
	let list_path = skill_dir.join("files.txt");

	println!("cargo::rerun-if-changed=skill/files.txt");
	let list = std::fs::read_to_string(&list_path)
		.unwrap_or_else(|err| panic!("could not read {}: {err}", list_path.display()));

	let mut generated = String::from("pub(crate) const EMBEDDED_SKILL: &[(&str, &str)] = &[\n");

	for raw in list.lines() {
		let name = raw.trim();

		if name.is_empty() || name.starts_with('#') {
			continue;
		}

		assert!(
			!name.contains('\\') && !name.contains(".."),
			"invalid skill entry {name:?}"
		);
		let full = skill_dir.join(name);
		assert!(
			full.is_file(),
			"missing embedded skill file {}",
			full.display()
		);

		println!("cargo::rerun-if-changed=skill/{name}");
		let _ = writeln!(
			generated,
			"\t({name:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/skill/{name}\"))),"
		);
	}

	generated.push_str("];\n");

	let out_path = Path::new(&out_dir).join("embedded_skill.rs");

	if std::fs::read_to_string(&out_path).ok().as_deref() != Some(generated.as_str()) {
		std::fs::write(&out_path, generated).expect("write embedded_skill.rs");
	}
}

/// Windows gives a process's main thread 1 MiB of stack, where Linux and
/// macOS give it 8 MiB, and this debug build overflows the Windows one
/// before the command does any work. The integration tests run the binary
/// as a child, so the binaries are the targets that need the room.
fn give_the_windows_binaries_a_large_stack() {
	let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

	if target_os != "windows" {
		return;
	}

	let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

	match target_env.as_str() {
		"msvc" => println!("cargo::rustc-link-arg-bins=/STACK:8388608"),
		"gnu" => println!("cargo::rustc-link-arg-bins=-Wl,--stack,8388608"),
		_ => {}
	}
}
