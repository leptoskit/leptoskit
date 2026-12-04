//! The browser build: the same screens through the `leptoskit_web` DOM renderer.
//!
//! The harness calls [`step`] by name and scrolls the feed's real scroll
//! container; [`viewport_height`] reads the window the screen fills.

use std::cell::Cell;

use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Track as _;
use leptoskit_reactive::Update as _;
use wasm_bindgen::prelude::wasm_bindgen;

thread_local! {
	/// Bumped whenever the screen's plain state changes, so the screen
	/// renders again.
	static VERSION: Cell<Option<RwSignal<u64>>> = const { Cell::new(None) };
}

/// Mounts the screen when the module loads.
#[wasm_bindgen(start)]
pub fn start() {
	let version = RwSignal::new(0_u64);
	VERSION.set(Some(version));

	leptoskit_web::mount_element_to_body(move || {
		version.track();
		crate::screen()
	})
	.forget();
}

/// Applies the step the harness names and renders. Returns false for an
/// unknown step or one the current screen cannot take.
#[wasm_bindgen]
pub fn step(name: &str) -> bool {
	let Some(step) = crate::Step::named(name) else {
		return false;
	};

	if !crate::apply(step) {
		return false;
	}

	changed();
	true
}

/// Renders the screen again.
pub(crate) fn changed() {
	if let Some(version) = VERSION.get() {
		version.update(|value| *value = value.wrapping_add(1));
	}
}

/// The window's height in CSS pixels.
pub(crate) fn viewport_height() -> Option<f64> {
	web_sys::window()?.inner_height().ok()?.as_f64()
}
