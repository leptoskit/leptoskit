//! A guest compiled to machine code when the app is built runs on Wasmtime
//! with the same imports as one the interpreter runs, and a build Wasmtime
//! cannot load is refused rather than run.
#![cfg(feature = "precompile")]
#![allow(unsafe_code)]

use leptoskit_native::EventOutcome;
use leptoskit_wasm::Engine;
use leptoskit_wasm::EventKind;
use leptoskit_wasm::WasmError;
use leptoskit_wasm::WasmHost;
use leptoskit_wasm::package;
use leptoskit_wasm::precompile;

/// A guest that commits one labelled view and counts its presses.
const GUEST: &str = r#"
(module
  (import "leptoskit" "node_create" (func $node_create (param i64 i32)))
  (import "leptoskit" "node_set_props" (func $node_set_props (param i64 i32 i32)))
  (import "leptoskit" "node_insert" (func $node_insert (param i64 i64 i32)))
  (import "leptoskit" "commit" (func $commit))
  (memory (export "memory") 1)
  (data (i32.const 96) "{\"text\":\"compiled\"}")
  (global $presses (mut i32) (i32.const 0))
  (func (export "leptoskit_main")
    (call $node_create (i64.const 1) (i32.const 0))
    (call $node_create (i64.const 2) (i32.const 0))
    (call $node_set_props (i64.const 2) (i32.const 96) (i32.const 19))
    (call $node_insert (i64.const 1) (i64.const 2) (i32.const 0))
    (call $commit))
  (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32)
    (global.set $presses (i32.add (global.get $presses) (i32.const 1)))
    (i32.eq (global.get $presses) (i32.const 1))))
"#;

/// This machine's Rust target triple, as `lk build` names it.
fn host_target() -> String {
	let arch = std::env::consts::ARCH;

	match std::env::consts::OS {
		"macos" => format!("{arch}-apple-darwin"),
		"windows" => format!("{arch}-pc-windows-msvc"),
		_ => format!("{arch}-unknown-linux-gnu"),
	}
}

#[test]
fn a_precompiled_guest_renders_and_handles_events() {
	let compiled = precompile(GUEST.as_bytes(), &host_target()).expect("precompile");
	// SAFETY: `precompile` produced these bytes in this process.
	let mut host =
		unsafe { WasmHost::from_precompiled(leptoskit_native::HeadlessBackend::new(), &compiled) }
			.expect("load the precompiled guest");
	assert_eq!(host.engine(), Engine::Compiled);

	host.start(320.0, 480.0).expect("start");
	let surface = host.surface();
	let label = surface.children(surface.root().expect("root"))[0];
	assert_eq!(surface.props(label).text.as_deref(), Some("compiled"));
	assert!(
		host.last_fuel_used() > 0,
		"the compiled engine meters fuel too"
	);

	assert_eq!(
		host.dispatch_wire(2, EventKind::Press, None)
			.expect("first press"),
		EventOutcome::Handled
	);
	assert_eq!(
		host.dispatch_wire(2, EventKind::Press, None)
			.expect("second press"),
		EventOutcome::Unhandled
	);
}

#[test]
fn wasm_is_not_mistaken_for_a_precompiled_guest() {
	// An empty module: the wasm magic and version.
	let wasm = b"\0asm\x01\0\0\0";
	// SAFETY: Wasmtime reads the header first and refuses what it did not
	// write; these bytes are wasm, never run as machine code.
	let loaded =
		unsafe { WasmHost::from_precompiled(leptoskit_native::HeadlessBackend::new(), wasm) };
	assert!(matches!(loaded, Err(WasmError::Compile(_))));
}

#[test]
fn a_guest_compiled_for_another_target_is_refused() {
	let other = if std::env::consts::ARCH == "aarch64" {
		"x86_64-unknown-linux-gnu"
	} else {
		"aarch64-unknown-linux-gnu"
	};

	let compiled = precompile(GUEST.as_bytes(), other).expect("cross-compile");
	// SAFETY: `precompile` produced these bytes; Wasmtime refuses them for
	// this machine before running any.
	let loaded =
		unsafe { WasmHost::from_precompiled(leptoskit_native::HeadlessBackend::new(), &compiled) };
	assert!(matches!(loaded, Err(WasmError::Compile(_))));
}

#[cfg(feature = "interpreted")]
#[test]
fn an_interpreted_host_says_so() {
	let host = WasmHost::headless(GUEST.as_bytes()).expect("interpret");
	let expected =
		if std::env::var_os("LEPTOSKIT_WASM_ENGINE").is_some_and(|engine| engine == "compiled") {
			Engine::Compiled
		} else {
			Engine::Interpreted
		};

	assert_eq!(host.engine(), expected);
}

#[cfg(not(feature = "interpreted"))]
#[test]
fn compiled_only_rejects_raw_wasm_without_interpreter() {
	if std::env::var_os("LEPTOSKIT_WASM_ENGINE").is_some_and(|engine| engine == "compiled") {
		return;
	}

	let Err(err) = WasmHost::headless(GUEST.as_bytes()) else {
		panic!("raw wasm must fail when `interpreted` feature is disabled");
	};
	assert!(
		matches!(err, WasmError::Compile(ref msg) if msg.contains("interpreted")),
		"expected clear error mentioning `interpreted`, got: {err:?}"
	);
}

#[test]
fn a_packaged_guest_runs_its_machine_code() {
	let package = package(GUEST.as_bytes(), &host_target()).expect("package");
	// SAFETY: `package` produced these bytes from this wasm.
	let host = unsafe {
		WasmHost::packaged(
			leptoskit_native::HeadlessBackend::new(),
			GUEST.as_bytes(),
			Some(&package),
		)
	}
	.expect("load the packaged guest");
	assert_eq!(host.engine(), Engine::Compiled);
}

#[cfg(feature = "interpreted")]
#[test]
fn a_package_from_another_guest_is_skipped() {
	// Code push replaced the guest the app shipped: the machine code packaged
	// with the app came from the old one, so the new one is interpreted.
	let shipped = format!("{GUEST}\n;; the build the app shipped");
	let package = package(shipped.as_bytes(), &host_target()).expect("package");
	// SAFETY: `package` produced these bytes in this process.
	let host = unsafe {
		WasmHost::packaged(
			leptoskit_native::HeadlessBackend::new(),
			GUEST.as_bytes(),
			Some(&package),
		)
	}
	.expect("interpret the pushed guest");
	let expected =
		if std::env::var_os("LEPTOSKIT_WASM_ENGINE").is_some_and(|engine| engine == "compiled") {
			Engine::Compiled
		} else {
			Engine::Interpreted
		};

	assert_eq!(host.engine(), expected);
}
