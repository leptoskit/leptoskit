//! What a guest's platform scrolls, the shared layout knows.

use std::fmt::Write;

use leptoskit_native::EventOutcome;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_wasm::WasmHost;

fn wat_bytes(value: &str) -> String {
	let mut escaped = String::new();

	for byte in value.bytes() {
		write!(escaped, "\\{byte:02x}").unwrap();
	}

	escaped
}

/// A page three screens high, with a button in the second that opens a menu.
fn long_page() -> String {
	let popover = |open: bool| {
		format!(r#"{{"class":"w-32 h-24","overlay":{{"open":{open},"anchor":"account"}}}}"#)
	};
	let props = [
		r#"{"class":"w-full h-full overflow-scroll"}"#.to_owned(),
		r#"{"class":"h-[900px] pt-[400px] items-start"}"#.to_owned(),
		r#"{"class":"w-20 h-8","id":"account","text":"Account"}"#.to_owned(),
		popover(false),
		popover(true),
	];
	let mut data = String::new();
	let mut set = [const { String::new() }; 5];

	for (index, json) in props.iter().enumerate() {
		let at = 256 * (index + 1);
		let node = index.min(3) + 1;
		writeln!(data, "(data (i32.const {at}) \"{}\")", wat_bytes(json)).unwrap();
		write!(
			set[index],
			"(call $props (i64.const {node}) (i32.const {at}) (i32.const {}))",
			json.len()
		)
		.unwrap();
	}

	let [page, column, button, closed, open] = set;
	format!(
		r#"(module
(import "leptoskit" "node_create" (func $create (param i64 i32)))
(import "leptoskit" "node_set_props" (func $props (param i64 i32 i32)))
(import "leptoskit" "node_insert" (func $insert (param i64 i64 i32)))
(import "leptoskit" "commit" (func $commit))
(memory (export "memory") 1)
{data}
(func (export "leptoskit_alloc") (param i32) (result i32) (i32.const 4096))
(func (export "leptoskit_main")
(call $create (i64.const 1) (i32.const 0))
(call $create (i64.const 2) (i32.const 0))
(call $create (i64.const 3) (i32.const 6))
(call $create (i64.const 4) (i32.const 24))
{page} {column} {button} {closed}
(call $insert (i64.const 1) (i64.const 2) (i32.const 0))
(call $insert (i64.const 2) (i64.const 3) (i32.const 0))
(call $insert (i64.const 2) (i64.const 4) (i32.const 1))
(call $commit))
(func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32)
(if (i64.ne (local.get 0) (i64.const 3)) (then (return (i32.const 0))))
{open} (call $commit) (i32.const 1)))"#
	)
}

#[test]
fn a_menu_opens_where_its_button_has_scrolled_to() {
	let backend = HeadlessBackend::new().with_popovers_that_stay_put();
	let mut host = WasmHost::new(backend, long_page().as_bytes()).unwrap();
	host.start(400.0, 300.0).unwrap();
	let page = host.surface().root().unwrap();
	assert_eq!(host.surface().kind(page), NativeKind::ScrollView);
	let column = host.surface().children(page)[0];
	let [button, popover] = *host.surface().children(column) else {
		panic!("a button and its menu");
	};

	// Nothing in the guest listens for this.
	let scroll = |offset_y| NativeEvent::Scroll {
		offset_x: 0.0,
		offset_y,
	};
	assert_eq!(
		host.dispatch(page, &scroll(350.0)).unwrap(),
		EventOutcome::Unhandled
	);
	assert_eq!(
		host.dispatch(button, &NativeEvent::Press).unwrap(),
		EventOutcome::Handled
	);
	// The button is 400 from the top of the page, and 32 high.
	assert_eq!(
		host.surface().frame(popover).map(|frame| frame.y),
		Some(82.0)
	);

	// An open menu goes along with its button.
	host.dispatch(page, &scroll(300.0)).unwrap();
	assert_eq!(
		host.surface().frame(popover).map(|frame| frame.y),
		Some(132.0)
	);
}
