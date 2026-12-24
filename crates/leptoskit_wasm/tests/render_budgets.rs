//! What a host holds for a guest stays in proportion to what the guest shows.

use leptoskit_wasm::EventKind;
use leptoskit_wasm::WasmHost;

fn guest(main: &str, event: &str, extra: &str) -> String {
	format!(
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
 {extra})"#
	)
}

#[test]
fn repeated_widget_replacements_recycle_slots_and_reject_stale_handles() {
	let source = guest(
		"(call $create (i64.const 1) (i32.const 0))
 (call $props (i64.const 1) (i32.const 0) (i32.const 18)) (call $commit)",
		"(call $create (i64.const 1) (i32.wrap_i64 (i64.and (global.get $id) (i64.const 1))))
 (global.set $id (i64.add (global.get $id) (i64.const 1))) (call $commit)",
		r#"(data (i32.const 0) "{\22text\22:\22retired\22}")"#,
	);
	let mut host = WasmHost::headless(source.as_bytes()).unwrap();
	host.start(320.0, 480.0).unwrap();
	let retired = host.surface().root().unwrap();
	host.take_mutations();

	// Deleted slots are recycled with a new generation, so any number of
	// replacements stays bounded in memory.
	for _ in 0..70_000 {
		host.dispatch_wire(1, EventKind::Press, None).unwrap();
		host.take_mutations();
	}

	assert!(
		!host.surface().is_alive(retired),
		"retired NodeId must remain dead even after its slot index is recycled"
	);
	assert!(host.surface().props(retired).text.is_none());
	assert!(host.wire_node(retired).is_none());
	assert_eq!(
		host.dispatch(retired, &leptoskit_native::NativeEvent::Press)
			.unwrap(),
		leptoskit_native::EventOutcome::Unhandled,
		"events targeting a stale NodeId must be dropped without aliasing the live node"
	);
	assert!(
		host.surface().allocated_nodes() <= 4,
		"expected recycled arena slots <= 4, got {}",
		host.surface().allocated_nodes()
	);
	assert_eq!(host.surface().live_nodes(), 1);
}

#[test]
fn repeated_accessibility_references_stay_bounded_without_stopping_the_app() {
	let label = serde_json::json!({ "id": "label", "text": "x".repeat(60000) }).to_string();
	let references =
		serde_json::json!({ "aria": { "aria_labelled_by": vec!["label"; 512] } }).to_string();
	let source = guest(
		&format!(
			"(call $props (i64.const 1) (i32.const 0) (i32.const {}))
 (call $props (i64.const 2) (i32.const 65536) (i32.const {}))
 (call $insert (i64.const 1) (i64.const 2) (i32.const 0)) (call $commit)",
			label.len(),
			references.len()
		),
		"",
		&format!(
			r#"(data (i32.const 0) "{}") (data (i32.const 65536) "{}")"#,
			label.replace('"', "\\22"),
			references.replace('"', "\\22")
		),
	);
	let mut host = WasmHost::headless(source.as_bytes()).unwrap();
	host.start(320.0, 480.0).unwrap();
	let surface = host.surface();
	let labelled = surface.children(surface.root().unwrap())[0];

	let label = surface
		.props(labelled)
		.accessibility_label
		.as_ref()
		.unwrap();
	assert!(label.len() > 8 * 1024 * 1024, "{} bytes", label.len());
	assert!(label.len() < 17 * 1024 * 1024, "{} bytes", label.len());
}
