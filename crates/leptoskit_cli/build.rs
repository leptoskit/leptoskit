//! Embeds the SHA-256 of the `DevTools` interface archive released with this
//! version of the CLI, so `leptoskit devtools fetch` downloads exactly that
//! archive and nothing else.
//!
//! The release workflow passes the hash as `LEPTOSKIT_DEVTOOLS_UI_SHA256` to
//! the binary builds, and writes it to `devtools-ui.sha256` beside this file
//! before the crate is packaged, so `cargo install` embeds it too. A CLI
//! built from a checkout has neither, and serves a local build of the
//! interface instead (`LEPTOSKIT_DEVTOOLS_UI`).

use std::path::Path;

const VARIABLE: &str = "LEPTOSKIT_DEVTOOLS_UI_SHA256";
const FILE: &str = "devtools-ui.sha256";

fn main() {
	// Before the hash's early return: the stack size must be emitted for
	// every Windows build, with or without an embedded interface.
	give_the_windows_binaries_a_large_stack();

	println!("cargo::rerun-if-env-changed={VARIABLE}");
	println!("cargo::rerun-if-changed={FILE}");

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
