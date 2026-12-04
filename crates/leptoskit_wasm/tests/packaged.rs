//! A runner passes whatever guest it packaged; machine code the host cannot
//! run leaves the guest's wasm to run instead.
#![allow(unsafe_code)]

use leptoskit_native::HeadlessBackend;
use leptoskit_wasm::WasmHost;

/// A guest that commits one labelled view.
const GUEST: &str = r#"
(module
  (import "leptoskit" "node_create" (func $node_create (param i64 i32)))
  (import "leptoskit" "node_set_props" (func $node_set_props (param i64 i32 i32)))
  (import "leptoskit" "node_insert" (func $node_insert (param i64 i64 i32)))
  (import "leptoskit" "commit" (func $commit))
  (memory (export "memory") 1)
  (data (i32.const 96) "{\"text\":\"packaged\"}")
  (func (export "leptoskit_main")
    (call $node_create (i64.const 1) (i32.const 0))
    (call $node_create (i64.const 2) (i32.const 0))
    (call $node_set_props (i64.const 2) (i32.const 96) (i32.const 19))
    (call $node_insert (i64.const 1) (i64.const 2) (i32.const 0))
    (call $commit))
  (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32)
    (i32.const 0)))
"#;

fn label(host: &WasmHost<HeadlessBackend>) -> Option<String> {
	let surface = host.surface();
	let label = surface.children(surface.root()?)[0];
	surface.props(label).text.clone()
}

#[test]
fn a_guest_packaged_without_machine_code_runs_its_wasm() {
	// SAFETY: no machine code is given.
	let mut host = unsafe { WasmHost::packaged(HeadlessBackend::new(), GUEST.as_bytes(), None) }
		.expect("load the wasm");
	host.start(320.0, 480.0).expect("start");
	assert_eq!(label(&host).as_deref(), Some("packaged"));
}

#[test]
fn machine_code_the_host_refuses_leaves_the_wasm_to_run() {
	// SAFETY: these bytes are not what `precompile` writes, so Wasmtime
	// refuses them from their header; without the `compiled` feature they
	// are ignored.
	let mut host = unsafe {
		WasmHost::packaged(
			HeadlessBackend::new(),
			GUEST.as_bytes(),
			Some(b"not machine code"),
		)
	}
	.expect("fall back to the wasm");
	host.start(320.0, 480.0).expect("start");
	assert_eq!(label(&host).as_deref(), Some("packaged"));
}
