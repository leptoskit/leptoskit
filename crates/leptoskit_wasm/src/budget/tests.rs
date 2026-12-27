//! What a host holds for a guest stays bounded across separately refueled
//! calls. The limits are far past what an app reaches, so these lower them.

use leptoskit_native::HeadlessBackend;

use crate::EventKind;
use crate::WasmHost;

fn host(main: &str, event: &str, data: &str) -> WasmHost<HeadlessBackend> {
	let source = format!(
		r#"(module
 (import "leptoskit" "node_create" (func $create (param i64 i32)))
 (import "leptoskit" "node_set_props" (func $props (param i64 i32 i32)))
 (import "leptoskit" "node_insert" (func $insert (param i64 i64 i32)))
 (import "leptoskit" "node_delete" (func $delete (param i64)))
 (import "leptoskit" "commit" (func $commit))
 (memory (export "memory") 2)
 (global $id (mut i64) (i64.const 1))
 (func (export "leptoskit_main") {main})
 (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32)
   {event} i32.const 0)
 (func (export "leptoskit_plugins_ready") {event})
 {data})"#
	);
	WasmHost::headless(source.as_bytes()).unwrap()
}

/// A node with 64 KiB of properties for each of 1 to 64, and `{}` after them
/// in memory.
fn full(event: &str) -> WasmHost<HeadlessBackend> {
	let json = format!(r#"{{"text":"{}"}}"#, "x".repeat(65525));
	assert_eq!(json.len(), 65536);
	let mut host = host(
		"(loop $build
 (call $props (global.get $id) (i32.const 0) (i32.const 65536))
 (global.set $id (i64.add (global.get $id) (i64.const 1)))
 (br_if $build (i64.le_u (global.get $id) (i64.const 64))))",
		event,
		&format!(
			r#"(data (i32.const 0) "{}") (data (i32.const 65536) "{{}}")"#,
			json.replace('"', "\\22")
		),
	);
	host.runtime.state_mut().budget.max_property_bytes = 64 * 65536;
	host.start(320.0, 480.0).unwrap();
	host
}

#[test]
fn node_growth_is_bounded_across_refueled_events_and_plugin_wakes() {
	let mut host = host(
		"",
		"(call $create (global.get $id) (i32.const 0)) (global.set $id (i64.add (global.get $id) \
		 (i64.const 1)))",
		"",
	);
	host.runtime.state_mut().budget.max_nodes = 64;
	host.start(320.0, 480.0).unwrap();

	for _ in 0..32 {
		host.dispatch_wire(1, EventKind::Press, None).unwrap();
		host.wake_plugins().unwrap();
	}

	let error = host.wake_plugins().unwrap_err().to_string();
	assert!(error.contains("elements on the screen"), "{error}");
	assert!(host.dispatch_wire(1, EventKind::Press, None).is_err());
}

#[test]
fn a_node_an_insert_implies_counts_too() {
	let mut host = host(
		"(loop $build
 (call $insert (i64.const 0) (global.get $id) (i32.const -1))
 (global.set $id (i64.add (global.get $id) (i64.const 1)))
 (br_if $build (i64.lt_u (global.get $id) (i64.const 64))))
 (call $commit)",
		"(call $insert (i64.const 0) (i64.const 64) (i32.const -1))",
		"",
	);
	host.runtime.state_mut().budget.max_nodes = 64;
	host.start(320.0, 480.0).unwrap();
	let root = host.surface().root().unwrap();
	assert_eq!(host.surface().children(root).len(), 63);
	let error = host
		.dispatch_wire(0, EventKind::Press, None)
		.unwrap_err()
		.to_string();
	assert!(error.contains("elements on the screen"), "{error}");
	assert_eq!(host.surface().children(root).len(), 63);
}

#[test]
fn retained_property_bytes_do_not_reset_with_fuel() {
	let mut host = full("(call $props (i64.const 65) (i32.const 0) (i32.const 65536))");
	let error = host
		.dispatch_wire(1, EventKind::Press, None)
		.unwrap_err()
		.to_string();
	assert!(
		error.starts_with(
			"host call failed: leptoskit_event: node_set_props: the app put more text and data"
		),
		"the import and the export are named: {error}"
	);
	assert!(host.render_error().is_some());
	assert!(host.dispatch_wire(1, EventKind::Press, None).is_err());
}

#[test]
fn replacing_and_deleting_properties_return_their_budget() {
	let mut host = full(
		"(call $props (i64.const 1) (i32.const 0) (i32.const 65536))
 (call $props (i64.const 1) (i32.const 65536) (i32.const 2))
 (call $delete (i64.const 2))
 (call $props (i64.const 65) (i32.const 0) (i32.const 65536))",
	);
	host.dispatch_wire(1, EventKind::Press, None).unwrap();
}

#[test]
fn a_guest_that_commits_forever_is_stopped() {
	let mut host = host(
		"(call $create (i64.const 1) (i32.const 0)) (loop $forever (call $commit) (br $forever))",
		"",
		"",
	);
	host.runtime.state_mut().budget.max_work = 1_000_000;
	let error = host.start(320.0, 480.0).unwrap_err().to_string();
	assert!(error.contains("never stopped updating"), "{error}");
	assert!(
		host.surface().root().is_none(),
		"a trapped entry must not publish its pending commit"
	);
	assert!(host.dispatch_wire(1, EventKind::Press, None).is_err());
}

/// A compact update leaves out the scene it applies to, whose bytes the host
/// still holds.
#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
#[test]
fn compact_updates_cannot_hide_the_bytes_of_the_scene_they_keep() {
	let asset = leptoskit_rive::Asset::new(include_bytes!(
		"../../../leptoskit_rive/tests/fixtures/scene/build/leptoskit-rive-test.riv"
	))
	.unwrap();
	let escape = |json: serde_json::Value| {
		let json = json.to_string();
		let escaped = json.replace('\\', "\\\\").replace('"', "\\22");
		(json.len(), escaped)
	};
	let (scene_bytes, scene) = escape(serde_json::json!({
		"rive": leptoskit_rive::Playback::new(asset),
		"accessibility_label": "Triangle",
	}));
	let (update_bytes, update) = escape(serde_json::json!({
		"rive_inputs": {},
		"accessibility_label": "A triangle",
	}));
	let update_props = format!("(i32.const {scene_bytes}) (i32.const {update_bytes})");

	// There is room for the scene alone, then for the update too but for no
	// other node.
	for room in [scene_bytes, scene_bytes + update_bytes] {
		let mut host = host(
			&format!(
				"(call $create (i64.const 1) (i32.const 16))
 (call $props (i64.const 1) (i32.const 0) (i32.const {scene_bytes})) (call $commit)"
			),
			&format!(
				"(call $props (i64.const 1) {update_props}) (call $props (i64.const 2) {update_props})"
			),
			&format!(
				r#"(data (i32.const 0) "{scene}") (data (i32.const {scene_bytes}) "{update}")"#
			),
		);
		host.runtime.state_mut().budget.max_property_bytes = room;
		host.start(128.0, 128.0).unwrap();
		let error = host
			.dispatch_wire(1, EventKind::Press, None)
			.unwrap_err()
			.to_string();
		assert!(error.contains("more text and data"), "{error}");
		assert!(host.render_error().is_some());
		assert!(!host.rive_needs_frame());
	}
}
