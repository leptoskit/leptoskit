//! A server-rendered leptoskit app with an analytics service beside it.
//!
//! The page renders on the server, which asks the service for the first
//! summary over HTTP. In the browser, the buttons send events to the service
//! and the summary updates live, both through the app's own origin.

pub mod app;
#[cfg(feature = "ssr")]
pub mod server;

/// The client entry point: the shell loader calls it once the wasm loads.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
	console_error_panic_hook::set_once();
	// `configure` opens the live connection at once, so the browser's task
	// executor has to be running first.
	leptoskit::reactive::Executor::init_wasm_bindgen();
	// The page's own origin: service calls go to
	// `/_leptoskit/services/analytics/` on it.
	leptoskit_rpc::client::configure(leptoskit_rpc::client::ClientConfig::new());

	let payload = web_sys::window()
		.and_then(|window| window.document())
		.and_then(|doc| doc.get_element_by_id(leptoskit::web::HYDRATION_SCRIPT_ID))
		.and_then(|el| el.text_content())
		.map(|json| leptoskit::web::dom::parse_hydration_payload(&json))
		.unwrap_or_default();
	let shared = leptoskit::reactive::MemorySharedContext::new_hydrate(payload);
	let owner = leptoskit::reactive::Owner::new_root(Some(shared));
	let state = owner.with(app::DashboardState::provide);
	leptoskit::web::hydrate_html_body(move || {
		let _ = &owner;
		app::dashboard_view(state)
	})
	.forget();
}
