//! Native events reach the guest with their exact typed payload bytes.

use std::fmt::Write;

use leptoskit_native::EventOutcome;
use leptoskit_native::NativeEvent;
use leptoskit_wasm::EventKind;
use leptoskit_wasm::WasmHost;

const TEXT_INPUT: i32 = 5;
const TARGET: i64 = 42;
const WIDTH: f32 = 320.0;
const HEIGHT: f32 = 240.0;

fn wat_bytes(value: &str) -> String {
	let mut escaped = String::new();

	for byte in value.bytes() {
		write!(escaped, "\\{byte:02x}").unwrap();
	}

	escaped
}

/// The guest only handles the exact target, event code, and typed JSON bytes.
/// It commits an acknowledgement while retaining the control's owned value.
fn control_guest(kind: i32, props: &str, event: EventKind, payload: &str) -> String {
	let accepted = r#"{"text":"accepted"}"#;
	format!(
		r#"(module
(import "leptoskit" "node_create" (func $create (param i64 i32)))
(import "leptoskit" "node_set_props" (func $props (param i64 i32 i32)))
(import "leptoskit" "node_insert" (func $insert (param i64 i64 i32)))
(import "leptoskit" "commit" (func $commit))
(memory (export "memory") 1)
(data (i32.const 256) "{props_bytes}")
(data (i32.const 1024) "{payload_bytes}")
(data (i32.const 2048) "{accepted_bytes}")
(func (export "leptoskit_alloc") (param i32) (result i32) (i32.const 4096))
(func (export "leptoskit_main")
(call $create (i64.const 1) (i32.const 0))
(call $create (i64.const 42) (i32.const {kind}))
(call $create (i64.const 43) (i32.const 1))
(call $props (i64.const 42) (i32.const 256) (i32.const {props_len}))
(call $insert (i64.const 1) (i64.const 42) (i32.const 0))
(call $insert (i64.const 1) (i64.const 43) (i32.const 1))
(call $commit))
(func (export "leptoskit_event")
(param $id i64) (param $kind i32) (param $ptr i32) (param $len i32) (result i32)
(local $index i32)
(if (i32.or (i64.ne (local.get $id) (i64.const 42))
(i32.ne (local.get $kind) (i32.const {event_code}))) (then (return (i32.const 0))))
(if (i32.ne (local.get $len) (i32.const {payload_len})) (then (return (i32.const 0))))
(block $done (loop $compare
(br_if $done (i32.eq (local.get $index) (local.get $len)))
(if (i32.ne
(i32.load8_u (i32.add (local.get $ptr) (local.get $index)))
(i32.load8_u (i32.add (i32.const 1024) (local.get $index))))
(then (return (i32.const 0))))
(local.set $index (i32.add (local.get $index) (i32.const 1)))
(br $compare)))
(call $props (i64.const 43) (i32.const 2048) (i32.const {accepted_len}))
(call $commit)
(i32.const 1)))"#,
		props_bytes = wat_bytes(props),
		payload_bytes = wat_bytes(payload),
		accepted_bytes = wat_bytes(accepted),
		props_len = props.len(),
		payload_len = payload.len(),
		event_code = event.code(),
		accepted_len = accepted.len(),
	)
}

#[test]
fn text_scroll_blur_and_key_events_deliver_exact_payloads_to_the_guest() {
	for (event, kind, payload) in [
		(NativeEvent::Blur, EventKind::Blur, ""),
		(
			NativeEvent::Scroll {
				offset_x: -12.5,
				offset_y: 32.0,
			},
			EventKind::Scroll,
			r#"{"x":-12.5,"y":32}"#,
		),
		(
			NativeEvent::Change {
				value: "quote\"\n\\雪".to_owned(),
			},
			EventKind::Change,
			r#"{"value":"quote\"\n\\雪"}"#,
		),
		(
			NativeEvent::Submit {
				value: String::new(),
			},
			EventKind::Submit,
			r#"{"value":""}"#,
		),
		(
			NativeEvent::Key(leptoskit_native::KeyPress::new("p").ctrl()),
			EventKind::Key,
			if cfg!(target_vendor = "apple") {
				r#"{"command":true,"key":"p","ctrl":true,"alt":false,"shift":false,"meta":false}"#
			} else {
				r#"{"key":"p","ctrl":true,"alt":false,"shift":false,"meta":false}"#
			},
		),
		(
			NativeEvent::Key(leptoskit_native::KeyPress::new("Enter").meta()),
			EventKind::Key,
			if cfg!(target_vendor = "apple") {
				r#"{"command":true,"key":"Enter","ctrl":false,"alt":false,"shift":false,"meta":true}"#
			} else {
				r#"{"key":"Enter","ctrl":false,"alt":false,"shift":false,"meta":true}"#
			},
		),
	] {
		let guest = control_guest(TEXT_INPUT, r#"{"placeholder":"Name"}"#, kind, payload);
		let mut host = WasmHost::headless(guest.as_bytes()).unwrap();
		host.start(WIDTH, HEIGHT).unwrap();
		let root = host.surface().root().unwrap();
		let target = host.surface().children(root)[0];

		assert_eq!(
			host.dispatch_wire(TARGET, kind, Some("wrong payload"))
				.unwrap(),
			EventOutcome::Unhandled
		);
		assert_eq!(host.commits(), 1);
		assert_eq!(
			host.dispatch(target, &event).unwrap(),
			EventOutcome::Handled
		);
		assert_eq!(host.commits(), 2);
		let status = host.surface().children(root)[1];
		assert_eq!(
			host.surface().props(status).text.as_deref(),
			Some("accepted")
		);
	}
}

#[test]
fn pointer_hover_wheel_context_layout_and_gesture_deliver_exact_payloads() {
	use leptoskit_native::GestureCallbackEvent;
	use leptoskit_native::GestureEvent;
	use leptoskit_native::GestureState;
	use leptoskit_native::LayoutRect;
	use leptoskit_native::PointerEvent;
	use leptoskit_native::PointerKind;
	use leptoskit_native::PointerPhase;
	use leptoskit_native::WheelEvent;

	for (event, kind, payload) in [
		(
			NativeEvent::Pointer(PointerEvent {
				phase: PointerPhase::Down,
				x: 12.5,
				y: 34.0,
				local_x: 4.0,
				local_y: 8.5,
				pointer_id: 2,
				kind: PointerKind::Touch,
				button: 0,
				pressure: 0.5,
			}),
			EventKind::Pointer,
			r#"{"phase":"Down","x":12.5,"y":34.0,"local_x":4.0,"local_y":8.5,"pointer_id":2,"kind":"Touch","button":0,"pressure":0.5}"#,
		),
		(
			NativeEvent::Hover { entered: true },
			EventKind::Hover,
			r#"{"entered":true}"#,
		),
		(
			NativeEvent::Wheel(WheelEvent {
				delta_x: -3.5,
				delta_y: 12.0,
				ctrl: true,
				shift: false,
				alt: false,
				meta: false,
			}),
			EventKind::Wheel,
			r#"{"delta_x":-3.5,"delta_y":12.0,"ctrl":true,"shift":false,"alt":false,"meta":false}"#,
		),
		(
			NativeEvent::ContextMenu { x: 24.0, y: 48.5 },
			EventKind::ContextMenu,
			r#"{"x":24,"y":48.5}"#,
		),
		(
			NativeEvent::Layout(LayoutRect {
				x: 10.0,
				y: 20.0,
				width: 120.0,
				height: 60.0,
			}),
			EventKind::Layout,
			r#"{"x":10.0,"y":20.0,"width":120.0,"height":60.0}"#,
		),
		(
			NativeEvent::Gesture(GestureCallbackEvent {
				recognizer_id: 1,
				event: GestureEvent {
					state: GestureState::End,
					x: 15.0,
					y: 25.0,
					translation_x: 0.0,
					translation_y: 0.0,
					velocity_x: 0.0,
					velocity_y: 0.0,
					scale: 1.0,
					rotation: 0.0,
					pointers: 1,
					pointer: 7,
					kind: PointerKind::Mouse,
				},
			}),
			EventKind::Gesture,
			r#"{"recognizer_id":1,"event":{"state":"End","x":15.0,"y":25.0,"translation_x":0.0,"translation_y":0.0,"velocity_x":0.0,"velocity_y":0.0,"scale":1.0,"rotation":0.0,"pointers":1,"pointer":7,"kind":"Mouse"}}"#,
		),
	] {
		let guest = control_guest(TEXT_INPUT, r#"{"placeholder":"Name"}"#, kind, payload);
		let mut host = WasmHost::headless(guest.as_bytes()).unwrap();
		host.start(WIDTH, HEIGHT).unwrap();
		let root = host.surface().root().unwrap();
		let target = host.surface().children(root)[0];

		assert_eq!(
			host.dispatch(target, &event).unwrap(),
			EventOutcome::Handled
		);
		let status = host.surface().children(root)[1];
		assert_eq!(
			host.surface().props(status).text.as_deref(),
			Some("accepted"),
			"event kind {kind:?}"
		);
	}
}

#[test]
fn host_gesture_arena_drives_serialized_guest_gesture_across_wasm_abi() {
	use leptoskit_native::PointerPhase;
	use leptoskit_native::PointerSample;

	let props = r#"{"class":"w-40 h-40","gesture":{"Tap":{"id":0,"slop":10.0,"max_ms":null}}}"#;
	let tapped = r#"{"text":"tapped"}"#;
	let wat = format!(
		r#"(module
(import "leptoskit" "node_create" (func $create (param i64 i32)))
(import "leptoskit" "node_set_props" (func $props (param i64 i32 i32)))
(import "leptoskit" "node_insert" (func $insert (param i64 i64 i32)))
(import "leptoskit" "commit" (func $commit))
(memory (export "memory") 1)
(data (i32.const 256) "{props_bytes}")
(data (i32.const 1024) "{tapped_bytes}")
(func (export "leptoskit_alloc") (param i32) (result i32) (i32.const 4096))
(func (export "leptoskit_main")
  (call $create (i64.const 1) (i32.const 0))
  (call $create (i64.const 42) (i32.const 0))
  (call $create (i64.const 43) (i32.const 1))
  (call $props (i64.const 42) (i32.const 256) (i32.const {props_len}))
  (call $insert (i64.const 1) (i64.const 42) (i32.const 0))
  (call $insert (i64.const 1) (i64.const 43) (i32.const 1))
  (call $commit))
(func (export "leptoskit_event")
  (param $id i64) (param $kind i32) (param $ptr i32) (param $len i32) (result i32)
  (if (i32.and
        (i64.eq (local.get $id) (i64.const 42))
        (i32.eq (local.get $kind) (i32.const {gesture_code})))
    (then
      (call $props (i64.const 43) (i32.const 1024) (i32.const {tapped_len}))
      (call $commit)
      (return (i32.const 1))))
  (i32.const 0)))"#,
		props_bytes = wat_bytes(props),
		props_len = props.len(),
		tapped_bytes = wat_bytes(tapped),
		tapped_len = tapped.len(),
		gesture_code = EventKind::Gesture.code(),
	);

	let mut host = WasmHost::headless(wat.as_bytes()).unwrap();
	host.start(WIDTH, HEIGHT).unwrap();
	let _ = host
		.pointer(PointerSample::new(1, PointerPhase::Down, 12.0, 12.0, 0))
		.unwrap();
	let _ = host
		.pointer(PointerSample::new(1, PointerPhase::Up, 13.0, 12.0, 40))
		.unwrap();

	let root = host.surface().root().unwrap();
	let status = host.surface().children(root)[1];
	assert_eq!(host.surface().props(status).text.as_deref(), Some("tapped"));
}

#[test]
fn observes_layout_notifies_guest_and_bounds_feedback_recursion() {
	// On each Layout event, the guest alternates between two widths (`w-20` and `w-40`)
	// to verify that `drain_commit` delivers layout feedback AND bounds infinite loops.
	let initial = r#"{"class":"w-20 h-10","observes_layout":true}"#;
	let alt_a = r#"{"class":"w-40 h-10","observes_layout":true}"#;
	let alt_b = r#"{"class":"w-24 h-10","observes_layout":true}"#;
	let wat = format!(
		r#"(module
(import "leptoskit" "node_create" (func $create (param i64 i32)))
(import "leptoskit" "node_set_props" (func $props (param i64 i32 i32)))
(import "leptoskit" "node_insert" (func $insert (param i64 i64 i32)))
(import "leptoskit" "commit" (func $commit))
(memory (export "memory") 1)
(global $hits (mut i32) (i32.const 0))
(data (i32.const 256) "{initial_bytes}")
(data (i32.const 512) "{alt_a_bytes}")
(data (i32.const 768) "{alt_b_bytes}")
(func (export "leptoskit_alloc") (param i32) (result i32) (i32.const 4096))
(func (export "hits") (result i32) (global.get $hits))
(func (export "leptoskit_main")
  (call $create (i64.const 1) (i32.const 0))
  (call $create (i64.const 42) (i32.const 0))
  (call $props (i64.const 42) (i32.const 256) (i32.const {initial_len}))
  (call $insert (i64.const 1) (i64.const 42) (i32.const 0))
  (call $commit))
(func (export "leptoskit_event")
  (param $id i64) (param $kind i32) (param $ptr i32) (param $len i32) (result i32)
  (if (i32.and
        (i64.eq (local.get $id) (i64.const 42))
        (i32.eq (local.get $kind) (i32.const {layout_code})))
    (then
      (global.set $hits (i32.add (global.get $hits) (i32.const 1)))
      (if (i32.and (global.get $hits) (i32.const 1))
        (then (call $props (i64.const 42) (i32.const 512) (i32.const {alt_a_len})))
        (else (call $props (i64.const 42) (i32.const 768) (i32.const {alt_b_len}))))
      (call $commit)
      (return (i32.const 1))))
  (i32.const 0)))"#,
		initial_bytes = wat_bytes(initial),
		initial_len = initial.len(),
		alt_a_bytes = wat_bytes(alt_a),
		alt_a_len = alt_a.len(),
		alt_b_bytes = wat_bytes(alt_b),
		alt_b_len = alt_b.len(),
		layout_code = EventKind::Layout.code(),
	);

	let mut host = WasmHost::headless(wat.as_bytes()).unwrap();
	host.start(WIDTH, HEIGHT).unwrap();
	// Initial commit + at most 2 bounded layout-feedback commits (never an infinite loop).
	assert_eq!(host.commits(), 3);
}

/// An element that only restyles under the pointer keeps the guest out of
/// it, so a mouse crossing a long list runs no app code.
#[test]
fn hovering_reaches_the_guest_only_where_it_is_handled() {
	for (tracks, outcome, commits) in [
		("style", EventOutcome::Unhandled, 1),
		("handler", EventOutcome::Handled, 2),
	] {
		let props = format!(r#"{{"placeholder":"Name","tracks_hover":"{tracks}"}}"#);
		let guest = control_guest(TEXT_INPUT, &props, EventKind::Hover, r#"{"entered":true}"#);
		let mut host = WasmHost::headless(guest.as_bytes()).unwrap();
		host.start(WIDTH, HEIGHT).unwrap();
		let root = host.surface().root().unwrap();
		let target = host.surface().children(root)[0];
		assert_eq!(
			host.dispatch(target, &NativeEvent::Hover { entered: true })
				.unwrap(),
			outcome
		);
		assert_eq!(host.commits(), commits, "{tracks}");
		assert_eq!(host.surface().hovered(), [target], "{tracks}");
	}
}
