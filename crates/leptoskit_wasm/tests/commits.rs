//! A commit shows the tree as it was when the guest asked for it, and the
//! host renders once per turn however many times it was asked.

use leptoskit_native::HeadlessBackend;
use leptoskit_native::Mutation;
use leptoskit_wasm::EventKind;
use leptoskit_wasm::WasmHost;

/// A root view (1) holding labels 2 and 3. `event` runs with the wire id of
/// each event in `$id`, and commits only where it says so.
fn started(event: &str) -> WasmHost<HeadlessBackend> {
	let source = format!(
		r#"(module
 (import "leptoskit" "node_create" (func $create (param i64 i32)))
 (import "leptoskit" "node_set_props" (func $props (param i64 i32 i32)))
 (import "leptoskit" "node_insert" (func $insert (param i64 i64 i32)))
 (import "leptoskit" "node_remove" (func $remove (param i64 i64)))
 (import "leptoskit" "node_delete" (func $delete (param i64)))
 (import "leptoskit" "commit" (func $commit))
 (memory (export "memory") 1)
 (data (i32.const 0) "{{\22text\22:\22a\22}}{{\22text\22:\22b\22}}{{\22text\22:\22c\22}}{{\22text\22:\22d\22}}")
 (func $text (param $id i64) (param $letter i32)
   (call $props (local.get $id) (i32.mul (local.get $letter) (i32.const 12)) (i32.const 12)))
 (func $label (param $id i64) (param $letter i32) (param $index i32)
   (call $create (local.get $id) (i32.const 1))
   (call $text (local.get $id) (local.get $letter))
   (call $insert (i64.const 1) (local.get $id) (local.get $index)))
 (func (export "leptoskit_main")
   (call $create (i64.const 1) (i32.const 0))
   (call $label (i64.const 2) (i32.const 0) (i32.const 0))
   (call $label (i64.const 3) (i32.const 1) (i32.const 1))
   (call $commit))
 (func (export "leptoskit_event") (param $id i64) (param i32 i32 i32) (result i32)
   (if (i64.eqz (local.get $id)) (then (call $commit)) (else {event}))
   (i32.const 1)))"#
	);
	let mut host = WasmHost::headless(source.as_bytes()).expect("the guest compiles");
	host.start(320.0, 480.0).expect("the guest starts");
	assert_eq!(labels(&host), ["a", "b"]);
	host.take_mutations();
	host
}

fn labels(host: &WasmHost<HeadlessBackend>) -> Vec<String> {
	let surface = host.surface();
	let root = surface.root().expect("a root");
	surface
		.children(root)
		.iter()
		.map(|&child| surface.props(child).text.clone().unwrap_or_default())
		.collect()
}

fn send(host: &mut WasmHost<HeadlessBackend>, id: i64) -> Vec<Mutation> {
	host.dispatch_wire(id, EventKind::Press, None)
		.expect("the event reaches the guest");
	host.take_mutations()
}

/// Commits whatever the guest left uncommitted.
const COMMIT: i64 = 0;

#[test]
fn an_edit_after_a_commit_waits_for_the_next_one() {
	let mut host = started(
		"(call $text (i64.const 2) (i32.const 2)) (call $commit)
 (call $text (i64.const 2) (i32.const 3)) (call $text (i64.const 3) (i32.const 3))",
	);

	send(&mut host, 1);
	assert_eq!(labels(&host), ["c", "b"]);
	send(&mut host, COMMIT);
	assert_eq!(labels(&host), ["d", "d"]);
	assert_eq!(send(&mut host, COMMIT), [], "nothing is left to show");
}

#[test]
fn nodes_added_moved_and_deleted_after_a_commit_wait_for_the_next_one() {
	let mut host = started(
		"(call $label (i64.const 4) (i32.const 2) (i32.const 0)) (call $commit)
 (call $label (i64.const 5) (i32.const 3) (i32.const 0))
 (call $insert (i64.const 1) (i64.const 3) (i32.const 0))
 (call $delete (i64.const 2))",
	);

	send(&mut host, 1);
	assert_eq!(labels(&host), ["c", "a", "b"]);
	send(&mut host, COMMIT);
	assert_eq!(labels(&host), ["b", "d", "c"]);
}

#[test]
fn a_whole_tree_replaced_after_a_commit_waits_for_the_next_one() {
	let mut host = started(
		"(call $text (i64.const 2) (i32.const 2)) (call $commit)
 (call $delete (i64.const 1)) (call $delete (i64.const 2)) (call $delete (i64.const 3))
 (call $create (i64.const 1) (i32.const 0))
 (call $label (i64.const 9) (i32.const 3) (i32.const 0))",
	);

	send(&mut host, 1);
	assert_eq!(labels(&host), ["c", "b"]);
	send(&mut host, COMMIT);
	assert_eq!(labels(&host), ["d"]);
}

#[test]
fn a_turn_that_commits_every_change_renders_like_one_that_commits_last() {
	let changes = [
		"(call $text (i64.const 2) (i32.const 2))",
		"(call $label (i64.const 4) (i32.const 3) (i32.const 1))",
		"(call $remove (i64.const 1) (i64.const 3)) (call $delete (i64.const 3))",
		"(call $text (i64.const 4) (i32.const 0))",
	];
	let mut once = started(&format!("{} (call $commit)", changes.concat()));
	let mut each = started(
		&changes
			.map(|change| format!("{change} (call $commit)"))
			.concat(),
	);

	assert_eq!(send(&mut each, 1), send(&mut once, 1));
	assert_eq!(labels(&each), ["c", "a"]);
	assert_eq!(labels(&once), ["c", "a"]);
	assert_eq!(each.commits(), 1 + 4);
}
