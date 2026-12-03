//! Compiled guest fixture: a screen that keeps its state in a plain value,
//! and the turns the native runtime builds it in.
//!
//! The screen reads no signal, so the runtime cannot see what a handler
//! changed and builds it again after every event. Each button exercises one
//! way a handler can change that: rendering by hand, twice; saying the event
//! changed nothing; and spawning a task that renders.
#![cfg(target_arch = "wasm32")]
#![allow(unsafe_code)] // Exported C names form the interpreter's entry points.

use std::cell::Cell;

use leptoskit::prelude::*;
use leptoskit::view;

thread_local! {
	/// The count the screen shows, outside any signal.
	static COUNT: Cell<u32> = const { Cell::new(0) };
}

fn add(amount: u32) {
	COUNT.set(COUNT.get() + amount);
}

/// Mounts the screen.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	leptoskit::guest::mount(screen);
}

/// Four buttons and the count.
fn screen() -> Element {
	let count = COUNT.get();
	view! {
		<View class="flex-col gap-2 p-4">
			<Button on:press=move || add(1)>"Add"</Button>
			<Button on:press={move || {
				// Each render inside a handler waits for the end of its turn,
				// which builds the screen once, with both additions.
				add(1);
				leptoskit::guest::render();
				add(1);
				leptoskit::guest::render();
			}}>
				"Add twice, rendering"
			</Button>
			<Button on:press=leptoskit::guest::unchanged>"Nothing"</Button>
			<Button on:press=move || {
				leptoskit::guest::spawn(async {
					add(10);
					leptoskit::guest::render();
				});
			}>
				"Add ten later"
			</Button>
			<Text>"Count: " {count}</Text>
		</View>
	}
}

/// Forwards platform-neutral events to the shared tree's handlers.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(node: i64, kind: i32, ptr: i32, len: i32) -> i32 {
	leptoskit::guest::dispatch(node, kind, ptr, len)
}

/// Allocates the interpreter's event payload buffer.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_alloc(len: i32) -> i32 {
	leptoskit::guest::alloc(len)
}

/// Runs the tasks the screen spawned.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_poll() {
	leptoskit::guest::poll();
}

/// Reports the native UI bridge ABI this guest implements.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_abi_version() -> i32 {
	leptoskit::guest::ABI_VERSION as i32
}
