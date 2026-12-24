//! <!-- {=adminPagesSummary|trim|linePrefix:"//! ":true} -->
//!
//! Shared component trees for `leptoskit_admin` that render on the server from a typed
//! `Model` and hydrate in the browser as WebAssembly with no hand-written JavaScript.
//!
//! <!-- {/adminPagesSummary} -->
//!
//! The leptoskit admin's pages, built from one component tree on both
//! sides.
//!
//! `leptoskit_admin` renders a page on the server from a [`Model`], a small
//! value it builds from the signed-in admin and the page's data, and writes
//! the same value into the document. The browser runs this crate compiled
//! to Wasm, reads the value back, builds the same tree, and attaches to the
//! markup: the theme, the account menu, search, and the keyboard shortcuts
//! are this crate's Rust, on both sides.
//!
//! Pages move here one at a time. Until a page has, the admin renders it
//! the old way, with the pieces this crate shares ([`style`],
//! [`components`], [`workings`], [`charts`], and the rail).

pub mod analytics;
pub mod audience;
pub mod charts;
pub mod components;
pub mod confirm;
pub mod model;
pub mod ops;
pub mod pages;

pub mod send_code;
pub mod send_workings;
pub mod shell;
pub mod style;
pub mod workings;

pub use model::Environment;
pub use model::Model;

/// Where the admin mounts: every page and endpoint lives under this path.
pub const BASE: &str = "/_leptoskit/admin";

/// Runs `task` on the page's own thread.
pub(crate) fn spawn(task: impl Future<Output = ()> + 'static) {
	leptoskit_reactive::spawn_local(task);
}

/// Points the rpc client at the admin's own endpoints and live connection,
/// once: configuring it again would start a second connection.
#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
pub(crate) fn live_connection() {
	static ONCE: std::sync::Once = std::sync::Once::new();

	ONCE.call_once(|| {
		leptoskit::rpc::client::configure(
			leptoskit::rpc::client::ClientConfig::new()
				.rpc_path(format!("{BASE}/rpc"))
				.live_path(format!("{BASE}/live")),
		);
	});
}

/// Leaves this page for `address`, as a full page load. On the server there
/// is no page to leave. `hydrate` is also on for a host `--all-features`
/// build, which has no window, so this is the Wasm build alone.
pub(crate) fn go(address: &str) {
	#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
	if let Some(window) = web_sys::window() {
		let _ = window.location().assign(address);
	}

	#[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
	let _ = address;
}

/// The page the browser is on: its path and query. On the server there is
/// no page, as in [`go`].
pub(crate) fn here() -> Option<String> {
	#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
	{
		let location = web_sys::window()?.location();
		Some(format!(
			"{}{}",
			location.pathname().ok()?,
			location.search().ok()?
		))
	}
	#[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
	None
}

/// A key that makes a retried action count once.
pub(crate) fn idempotency_key() -> String {
	#[cfg(feature = "hydrate")]
	{
		web_sys::window()
			.and_then(|window| window.crypto().ok())
			.map(|crypto| crypto.random_uuid())
			.unwrap_or_default()
	}
	#[cfg(not(feature = "hydrate"))]
	String::new()
}

/// Posts `body` as JSON to `path` on this site: whether the answer was a
/// success, and its JSON. `None` when nothing came back.
#[cfg_attr(
	not(feature = "hydrate"),
	expect(clippy::unused_async, reason = "only a browser sends anything")
)]
pub(crate) async fn post_json(path: &str, body: &str) -> Option<(bool, serde_json::Value)> {
	#[cfg(feature = "hydrate")]
	{
		use wasm_bindgen::JsCast as _;
		use wasm_bindgen_futures::JsFuture;

		let init = web_sys::RequestInit::new();
		init.set_method("POST");
		init.set_credentials(web_sys::RequestCredentials::SameOrigin);
		init.set_body(&wasm_bindgen::JsValue::from_str(body));
		let request = web_sys::Request::new_with_str_and_init(path, &init).ok()?;
		request
			.headers()
			.set("content-type", "application/json")
			.ok()?;
		let response: web_sys::Response =
			JsFuture::from(web_sys::window()?.fetch_with_request(&request))
				.await
				.ok()?
				.dyn_into()
				.ok()?;

		let text = JsFuture::from(response.text().ok()?).await.ok()?;
		let data = text
			.as_string()
			.and_then(|text| serde_json::from_str(&text).ok())
			.unwrap_or(serde_json::Value::Null);

		Some((response.ok(), data))
	}
	#[cfg(not(feature = "hydrate"))]
	{
		let _ = (path, body);
		None
	}
}

/// The header that asks a page's address for its [`model::Page`] as JSON,
/// so a builder can put the next page in place of this one.
pub const PAGE_HEADER: &str = "x-admin-page";

/// Gets `path` on this site as JSON: whether the answer was a success, and
/// its JSON, or `Null` when it wasn't JSON. With `page`, asks a page's
/// address for its model. `None` when nothing came back.
#[cfg_attr(
	not(feature = "hydrate"),
	expect(clippy::unused_async, reason = "only a browser fetches anything")
)]
pub(crate) async fn get_json(path: &str, page: bool) -> Option<(bool, serde_json::Value)> {
	#[cfg(feature = "hydrate")]
	{
		use wasm_bindgen::JsCast as _;
		use wasm_bindgen_futures::JsFuture;

		let init = web_sys::RequestInit::new();
		init.set_method("GET");
		init.set_credentials(web_sys::RequestCredentials::SameOrigin);
		let request = web_sys::Request::new_with_str_and_init(path, &init).ok()?;
		request.headers().set("accept", "application/json").ok()?;

		if page {
			request.headers().set(PAGE_HEADER, "json").ok()?;
		}

		let response: web_sys::Response =
			JsFuture::from(web_sys::window()?.fetch_with_request(&request))
				.await
				.ok()?
				.dyn_into()
				.ok()?;
		// A sign-in the session lost answers with a redirect to a page.
		if response.redirected() {
			return Some((false, serde_json::Value::Null));
		}

		let text = JsFuture::from(response.text().ok()?).await.ok()?;
		let data = text
			.as_string()
			.and_then(|text| serde_json::from_str(&text).ok())
			.unwrap_or(serde_json::Value::Null);

		Some((response.ok(), data))
	}
	#[cfg(not(feature = "hydrate"))]
	{
		let _ = (path, page);
		None
	}
}

/// The HTML document body and `<head>` metadata for the page's [`Model`].
///
/// The admin provides the page's [`Model`] as context for the request it is
/// answering, and `leptoskit_web` assembles the full document around the
/// returned [`leptoskit_web::HtmlNode`].
#[must_use]
pub fn document() -> leptoskit_web::HtmlNode {
	let model = leptoskit_reactive::use_context::<Model>()
		.expect("the route provides the page it is rendering");

	if let Some(meta) = leptoskit_web::MetaContext::current() {
		meta.set_title(model.document_title());
		meta.set_meta(
			"viewport",
			"width=device-width, initial-scale=1, viewport-fit=cover",
		);
		meta.set_meta("color-scheme", "light dark");
		meta.set_meta("robots", "noindex");

		if let Some(appearance) = &model.viewer.appearance {
			meta.set_html_attr("data-lk-appearance", appearance);
		}

		meta.add_head_node(
			leptoskit_web::html::style()
				.raw_html(leptoskit_web::RawHtml::trusted(shell::stylesheet())),
		);
	}

	if let Some(shared) = leptoskit_reactive::Owner::current_shared_context()
		&& !shared.is_browser()
		&& shared.is_hydrating()
	{
		let id = shared.next_id();

		if let Ok(json) = serde_json::to_string(&model) {
			shared.write_data(id, json);
		}
	}

	// Signing out is a mutation, which keeps its state here.
	leptoskit::query::QueryClient::new().provide();
	pages::provide_auth_screens();
	let shell = shell::Shell::new(model);
	let build = pages::screen_of(&shell);

	leptoskit_web::screen(build)
}

/// The client entry point: the shell's loader calls it once the Wasm loads.
#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
	console_error_panic_hook::set_once();
	#[cfg(target_arch = "wasm32")]
	{
		leptoskit_reactive::Executor::init_wasm_bindgen();
		hydrate_in_browser();
	}

	// From here a press is heard. Tests read this to know the page is more
	// than the server's drawing.
	if let Some(root) = web_sys::window()
		.and_then(|window| window.document())
		.and_then(|document| document.document_element())
	{
		let _ = root.set_attribute("data-hydrated", "");
	}
}

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
fn hydrate_in_browser() {
	let model: Model = web_sys::window()
		.and_then(|window| window.document())
		.and_then(|document| document.get_element_by_id(leptoskit_web::HYDRATION_SCRIPT_ID))
		.and_then(|script| script.text_content())
		.map(|json| leptoskit_web::dom::parse_hydration_payload(&json))
		.and_then(|mut payloads| payloads.remove(&0))
		.and_then(|raw| serde_json::from_str(&raw).ok())
		.expect("the server embeds the page model in the hydration payload");

	let app_owner = leptoskit_reactive::Owner::new_root(None);
	let build = app_owner.with(|| {
		// Signing out is a mutation, which keeps its state here.
		leptoskit::query::QueryClient::new().provide();
		pages::provide_auth_screens();
		let shell = shell::Shell::new(model);
		pages::screen_of(&shell)
	});
	let screen_owner = app_owner.child();
	let screen_state = screen_owner.with(|| {
		let state = leptoskit::native::remember::ScreenState::new();
		state.provide();
		state
	});

	leptoskit_web::hydrate_element_body(move || {
		let _ = &app_owner;
		screen_owner.with(|| {
			leptoskit::native::reactive::defer_regions_scope(|| screen_state.build(&build))
		})
	})
	.forget();
}
