//! Compiled Wasm guest fixture for deterministic trace record-and-replay tests.
//!
//! The guest only panics after a specific sequence combining:
//! 1. UI events (pressing `"Arm"`, then pressing `"Trigger"`),
//! 2. a plugin reply (`"probe"` method `0` returning `b"explode"`), and
//! 3. the host wall clock (`leptoskit_clock` reporting `unix_ms >= 1_700_000_000_000`,
//!    with the clock bucket embedded into the panic message).
//!
//! Replay must feed all three inputs faithfully to reproduce the panic at the
//! exact step with the exact message and source location.
#![cfg(target_arch = "wasm32")]
#![allow(unsafe_code)] // Exported C names form the interpreter's entry points.

use std::cell::Cell;

use leptoskit_bridge::MethodId;
use leptoskit_bridge::guest::Client;
use leptoskit_native::components::Button;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_reactive::prelude::*;

thread_local! {
	static CLOCK_MS: Cell<i64> = const { Cell::new(0) };
	static STATUS: Cell<Option<RwSignal<String>>> = const { Cell::new(None) };
}

/// Receives the host wall clock before each entry point.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_clock(unix_ms: i64) {
	CLOCK_MS.set(unix_ms);
}

/// Receives viewport updates from the host.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_viewport(width: f32, height: f32) {
	leptoskit_native::guest::set_viewport(width, height);
}

/// Mounts the fixture interface with two buttons and a reactive status text.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	leptoskit_native::guest::install_panic_hook();

	let owner = Owner::new();
	let (armed, status) = owner.with(|| {
		let armed = RwSignal::new(false);
		let status = RwSignal::new("idle".to_owned());
		STATUS.set(Some(status));
		(armed, status)
	});

	leptoskit_native::guest::mount(move || {
		let _scope = &owner;
		View()
			.child(Text(status.get()))
			.child(Button("Arm").on_press(move || {
				armed.set(true);
				status.set("armed".to_owned());
			}))
			.child(Button("Trigger").on_press(move || {
				if !armed.get() {
					status.set("not-armed".to_owned());
					return;
				}

				status.set("waiting".to_owned());
				leptoskit_native::guest::spawn(async move {
					let client = Client::new("probe").expect("probe plugin must resolve");
					let reply = client
						.call(MethodId(0), b"check")
						.expect("probe submit must succeed")
						.await
						.expect("probe reply must succeed");
					let now_ms = CLOCK_MS.get();

					if reply.as_ref() == b"explode" && now_ms >= 1_700_000_000_000 {
						let bucket = now_ms / 1_000;
						panic!("trace-fixture-boom: armed reply=explode bucket={bucket}");
					}

					let label = String::from_utf8_lossy(&reply);
					status.set(format!("safe:{label}:{now_ms}"));
				});
			}))
	});
}

/// Forwards platform-neutral events to the mounted tree.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(node: i64, kind: i32, ptr: i32, len: i32) -> i32 {
	leptoskit_native::guest::dispatch(node, kind, ptr, len)
}

/// Allocates the interpreter's event payload buffer.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_alloc(len: i32) -> i32 {
	leptoskit_native::guest::alloc(len)
}

/// Advances queued async tasks after plugin replies arrive.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_poll() {
	leptoskit_native::guest::poll();
}

/// Settles reactive bindings after each turn.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_flush() {
	leptoskit_native::guest::flush();
}

/// Handles platform Back.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_system_back() -> i32 {
	if let Some(status) = STATUS.get() {
		status.set("backed".to_owned());
		1
	} else {
		0
	}
}

/// Declares the native UI ABI version.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_abi_version() -> i32 {
	leptoskit_native::guest::ABI_VERSION as i32
}
