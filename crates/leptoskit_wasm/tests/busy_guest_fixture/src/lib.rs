//! Compiled guest fixture: screens that do a lot in one turn.
//!
//! The viewport's width picks the screen the app opens on, and its height how
//! much is on it:
//!
//! - [`DASHBOARD`]: a card per widget, each with lists and conditions of its
//!   own that all follow one signal, so a single press changes every one;
//! - [`ROWS`]: one long list, which presses reverse, shorten, and restore.
#![cfg(target_arch = "wasm32")]
#![allow(unsafe_code)] // Exported C names form the interpreter's entry points.
#![allow(
	non_snake_case,
	clippy::cast_possible_truncation,
	clippy::cast_sign_loss
)]

use leptoskit_native::Element;
use leptoskit_native::guest;
use leptoskit_native::reactive::For;
use leptoskit_native::reactive::Get;
use leptoskit_native::reactive::RwSignal;
use leptoskit_native::reactive::Show;
use leptoskit_native::reactive::Update;

/// The width at which the app opens on [`dashboard`].
const DASHBOARD: f32 = 100.0;
/// The width at which the app opens on [`rows`].
const ROWS: f32 = 200.0;

/// The rows each of a widget's lists shows.
const WIDGET_ROWS: u32 = 6;
/// The lists in each widget.
const WIDGET_LISTS: u32 = 4;

/// Mounts the screen the viewport's width names.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	let (width, height) = guest::viewport().expect("the host reports the viewport first");
	let size = height as u32;

	match width {
		DASHBOARD => dashboard(size),
		ROWS => rows(size),
		_ => unreachable!("no screen opens at this width"),
	}
}

/// Reports the viewport before the app starts and when it changes.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_viewport(width: f32, height: f32) {
	guest::set_viewport(width, height);
}

/// `widgets` cards, every part of which follows the same balance.
fn dashboard(widgets: u32) {
	let balance = RwSignal::new(0_u32);
	guest::mount(move || {
		Element::view()
			.child(Element::button("Add").on_press(move || {
				balance.update(|balance| *balance += 1);
			}))
			.children((0..widgets).map(|widget| {
				Element::view()
					.id(format!("widget-{widget}"))
					.class("flex-col gap-2 rounded-lg border border-slate-200 bg-white p-4")
					.child(Show(
						move || balance.get() % 2 == 1,
						move || Element::text(format!("Widget {widget} changed")),
					))
					.children((0..WIDGET_LISTS).map(|list| {
						For(
							move || {
								let balance = balance.get();
								(0..WIDGET_ROWS).map(move |row| (row, balance)).collect()
							},
							|(row, _)| *row,
							move |(row, balance)| {
								Element::view()
									.class("flex-row items-center justify-between px-2 py-1")
									.child(
										Element::text(format!("{widget}.{list}.{row}"))
											.class("text-sm font-medium text-slate-700"),
									)
									.child(
										Element::text(format!("{balance}"))
											.class("text-sm text-slate-500"),
									)
							},
						)
					}))
			}))
	});
}

/// A list of `count` rows.
fn rows(count: u32) {
	let items = RwSignal::new((0..count).collect::<Vec<u32>>());
	guest::mount(move || {
		Element::view()
			.child(
				Element::button("Reverse").on_press(move || items.update(|items| items.reverse())),
			)
			.child(Element::button("Drop the first").on_press(move || {
				items.update(|items| {
					items.remove(0);
				});
			}))
			.child(Element::button("Drop every other").on_press(move || {
				items.update(|items| items.retain(|item| item % 2 == 0));
			}))
			.child(Element::button("Restore").on_press(move || {
				items.update(|items| *items = (0..count).collect());
			}))
			.child(For(
				move || items.get(),
				|item| *item,
				|item| Element::text(item.to_string()),
			))
	});
}

/// Forwards platform-neutral events to the shared tree's handlers.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(node: i64, kind: i32, ptr: i32, len: i32) -> i32 {
	guest::dispatch(node, kind, ptr, len)
}

/// Runs the tasks a turn queued and settles what it wrote.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_flush() {
	guest::flush();
}

/// Allocates the interpreter's event payload buffer.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_alloc(len: i32) -> i32 {
	guest::alloc(len)
}

/// Reports the native UI bridge ABI this guest implements.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_abi_version() -> i32 {
	guest::ABI_VERSION as i32
}
