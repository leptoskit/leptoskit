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

pub mod hub;
pub mod model;
pub mod panel;
pub mod store;
pub mod view;

/// Mounts the interface when the page loads its Wasm module. The extension's
/// pages start the panel instead, through `entry!`.
#[cfg(all(target_arch = "wasm32", not(feature = "extension")))]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
	leptoskit_web::mount_element_to_body(view::page).forget();
	hub::start();
}

// The panel's two pages; see `panel`.
#[cfg(feature = "extension")]
leptoskit_extension::entry!(main: panel::main);
