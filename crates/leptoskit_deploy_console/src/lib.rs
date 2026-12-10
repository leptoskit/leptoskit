//! <!-- {=deploy_consoleSummary|trim|linePrefix:"//! ":true} -->
//!
//! Internal operator deployment broker and durable operation queue backed by SQLite,
//! driving the `OpenTofu` and Kamal deployment engine through fixed CLI operations.
//!
//! <!-- {/deploy_consoleSummary} -->

#[cfg(feature = "server")]
pub mod control;

#[cfg(feature = "host")]
pub mod host;

#[cfg(feature = "server")]
pub mod hosted;

pub mod hosted_protocol;
pub mod model;
pub mod store;
pub mod view;

#[cfg(all(target_arch = "wasm32", feature = "web"))]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
	leptoskit_web::mount_element_to_body(|| store::read(view::screen)).forget();
}
