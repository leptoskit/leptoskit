//! A compiled guest that uses `leptoskit::hooks` must instantiate and render
//! with zero `wasm-bindgen` runtime imports.
//!
//! Hooks run directly on `leptoskit_reactive` rather than upstream
//! `reactive_graph`, so pure native Wasm guests no longer pull in
//! `wasm-bindgen` glue.

mod common;

use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_wasm::WasmHost;

#[test]
fn compiled_hooks_guest_instantiates_and_renders_reactive_state() {
	let Some(bytes) = common::load_guest_fixture(common::GuestFixture {
		env_var: "LEPTOSKIT_HOOKS_GUEST",
		package: "hooks_guest_probe",
		release: false,
		features: &[],
		target_subdir: "",
	}) else {
		return;
	};
	let engine = wasmi::Engine::default();
	let module = wasmi::Module::new(&engine, &bytes).expect("valid wasm module");
	let wbg_imports: Vec<_> = module
		.imports()
		.filter(|imp| imp.module().contains("wbg") || imp.module().contains("wbindgen"))
		.map(|imp| format!("{}::{}", imp.module(), imp.name()))
		.collect();
	assert!(
		wbg_imports.is_empty(),
		"hooks_guest must not link wasm-bindgen imports: {wbg_imports:?}"
	);

	let mut host = WasmHost::headless(&bytes).expect("a hooks guest instantiates cleanly");
	host.start(320.0, 480.0).expect("the hooks guest mounts");
	assert_eq!(texts(&host), ["Off", "Changes: 0"]);

	press(&mut host);
	assert_eq!(texts(&host), ["On", "Changes: 1"]);

	press(&mut host);
	assert_eq!(texts(&host), ["Off", "Changes: 2"]);
}

/// The text of each child of the root, in order.
fn texts(host: &WasmHost<HeadlessBackend>) -> Vec<String> {
	let surface = host.surface();
	let root = surface.root().expect("a root node");
	surface
		.children(root)
		.iter()
		.map(|child| surface.props(*child).text.clone().unwrap_or_default())
		.collect()
}

/// Presses the switch the guest mounts first.
fn press(host: &mut WasmHost<HeadlessBackend>) {
	let surface = host.surface();
	let root = surface.root().expect("a root node");
	let button = surface.children(root)[0];
	assert_eq!(surface.kind(button), NativeKind::Button);
	host.dispatch(button, &NativeEvent::Press)
		.expect("the press reaches the guest");
}
