//! One application shared by the browser, server, and native runners.

pub mod components;
pub mod routes;
pub mod services;

pub use services::Store;

/// Renders the portable application tree for any host.
pub fn screen(app: &Store) -> leptoskit::prelude::Element {
	routes::screen(app)
}

/// Renders the server-side document body and `<head>` metadata for SSR.
#[cfg(feature = "web")]
pub fn shell() -> leptoskit::web::HtmlNode {
	leptoskit::web::set_title("tier");

	if let Some(meta) = leptoskit::web::MetaContext::current() {
		meta.add_link(
			leptoskit::web::html::link()
				.attr("rel", "icon")
				.attr("href", "data:,"),
		);
		meta.add_head_node(leptoskit::web::html::style().raw_html(
			leptoskit::web::RawHtml::trusted(include_str!("../../assets/app.css")),
		));
	}

	let app = Store::default();
	leptoskit::web::render(screen(&app))
}

#[cfg(all(target_arch = "wasm32", any(feature = "csr", feature = "hydrate")))]
fn web_view() -> impl Fn() -> leptoskit::prelude::Element + Send + Sync + 'static {
	use leptoskit::reactive::Get as _;
	use leptoskit::reactive::RwSignal;
	use leptoskit::reactive::Update as _;

	let changed = RwSignal::new(0_u32);
	let app =
		Store::default().on_change(move || changed.update(|value| *value = value.wrapping_add(1)));

	move || {
		changed.get();
		screen(&app)
	}
}

/// Hydrates server markup when the document's hydration script calls it.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
	leptoskit::web::hydrate_element_body(web_view()).forget();
}

/// Mounts the CSR application when the browser loads its Wasm module.
#[cfg(all(target_arch = "wasm32", feature = "csr", not(feature = "hydrate")))]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
	leptoskit::web::mount_element_to_body(web_view()).forget();
}

/// Mounts the same application in the native Wasm runtime.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	let app = Store::default();
	leptoskit::guest::mount(move || screen(&app));
}

/// Forwards platform-neutral events to the shared tree's handlers.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(node: i64, kind: i32, ptr: i32, len: i32) -> i32 {
	leptoskit::guest::dispatch(node, kind, ptr, len)
}

/// Allocates the native runtime's event payload buffer.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_alloc(len: i32) -> i32 {
	leptoskit::guest::alloc(len)
}

/// Reports the native UI bridge ABI implemented by this app.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_abi_version() -> i32 {
	leptoskit::guest::ABI_VERSION as i32
}
