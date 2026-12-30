//! The leptoskit `DevTools` interface.
//!
//! A leptoskit app, written with leptoskit's own components, that shows what
//! every app running under `leptoskit dev` reports to the `DevTools` hub: the
//! element tree on each platform, a node's source, frame, and styles, the
//! route, queries, forms, named state, calls, and commits. The hub serves it
//! at `/`, and the browser `DevTools` panel frames it with `?embed=panel`
//! (see [`hub`]).
//!
//! [`model`] holds the rules, [`view`] draws them, [`store`] runs the
//! controls' actions, and [`hub`] talks to the hub.
//!
//! [`panel`] is the browser `DevTools` panel: the extension build of this app,
//! a small shell that frames the hub's interface rather than bundling it.
//!
//! [`review`] is the page of a guided review, which `lk review` serves from
//! the same build.

pub mod hub;
pub mod model;
pub mod panel;
pub mod review;
pub mod store;
pub mod style;
pub mod view;

/// Mounts the interface when the page loads its Wasm module. The extension's
/// pages start the panel instead, through `entry!`, and the desktop debugger
/// starts through `leptoskit_main`.
#[cfg(all(target_arch = "wasm32", feature = "web", not(feature = "extension")))]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
	store::restore_appearance();
	store::restore_settings();

	let is_review = web_sys::window()
		.and_then(|window| window.location().pathname().ok())
		.is_some_and(|path| path == review::ROUTE);

	if is_review {
		leptoskit_web::mount_element_to_body(review::view::page).forget();
		review::browser::start();
		return;
	}

	leptoskit_web::mount_element_to_body(view::page).forget();
	hub::start();
}

// The panel's two pages; see `panel`.
#[cfg(feature = "extension")]
leptoskit_extension::entry!(main: panel::main);

/// Mounts the standalone desktop debugger in the native Wasm runtime.
#[cfg(all(target_arch = "wasm32", feature = "native", not(feature = "web")))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	store::init_desktop(hub::native::DEFAULT_ADDRESS);
	leptoskit::guest::mount(view::page);
	hub::start();
}

/// Forwards platform-neutral events to the shared tree's handlers.
#[cfg(all(target_arch = "wasm32", feature = "native", not(feature = "web")))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(node: i64, kind: i32, ptr: i32, len: i32) -> i32 {
	leptoskit::guest::dispatch(node, kind, ptr, len)
}

/// Settles the values application state bound, after a turn.
#[cfg(all(target_arch = "wasm32", feature = "native", not(feature = "web")))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_flush() {
	leptoskit::guest::flush();
}

/// Runs tasks the runtime queued, then settles what they wrote. The host calls
/// this after a plugin reply or timer wakeup.
#[cfg(all(target_arch = "wasm32", feature = "native", not(feature = "web")))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_poll() {
	leptoskit::guest::poll();
}

/// Allocates the native runtime's event payload buffer.
#[cfg(all(target_arch = "wasm32", feature = "native", not(feature = "web")))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_alloc(len: i32) -> i32 {
	leptoskit::guest::alloc(len)
}

/// Reports the native UI bridge ABI implemented by this app.
#[cfg(all(target_arch = "wasm32", feature = "native", not(feature = "web")))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_abi_version() -> i32 {
	leptoskit::guest::ABI_VERSION as i32
}
