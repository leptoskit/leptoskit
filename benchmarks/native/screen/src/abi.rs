//! The native ABI: the entry points the Wasm host calls.

use crate::Step;

#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	leptoskit_native::guest::mount(crate::screen);
}

/// Drives one step of the current screen. See the crate docs for the mapping.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(id: i64, kind: i32, pointer: i32, length: i32) -> i32 {
	const PRESS: i32 = 0;
	const CHANGE: i32 = 1;
	const SUBMIT: i32 = 2;
	const FOCUS: i32 = 3;
	const BLUR: i32 = 4;
	const SCROLL: i32 = 5;

	// A scroll reaches the list's own handler, as on a device.
	if kind == SCROLL {
		return leptoskit_native::guest::dispatch(id, kind, pointer, length);
	}

	let step = match kind {
		PRESS => Step::Tick,
		CHANGE => Step::CreateCards,
		SUBMIT => Step::MarkCards,
		FOCUS => Step::ClearCards,
		BLUR => Step::ShowFeed,
		_ => return 0,
	};

	if !crate::apply(step) {
		return 0;
	}

	leptoskit_native::guest::render();
	1
}

#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_alloc(length: i32) -> i32 {
	leptoskit_native::guest::alloc(length)
}

#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_abi_version() -> i32 {
	leptoskit_native::guest::ABI_VERSION as i32
}
