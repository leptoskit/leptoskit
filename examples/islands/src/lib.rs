//! A leptoskit islands app.
//!
//! Every page renders on the server. The wasm client carries only the island
//! components, and hydrates only the `<lk-island>` boundaries they render: the
//! prose around them never ships a byte of wasm.

pub mod app;
#[cfg(feature = "ssr")]
pub mod server;

/// The client entry point: the shell loader calls it once the wasm loads in
/// islands mode.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate_islands() {
	console_error_panic_hook::set_once();
	app::register_islands();
	leptoskit::web::hydrate_islands();
}

/// Alias for callers that invoke the standard `hydrate` entry point.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
	hydrate_islands();
}
