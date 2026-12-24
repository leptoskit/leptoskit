//! One application shared by the browser, server, and native runners.

pub mod components;
pub mod notes;
pub mod routes;
pub mod services;

pub use notes::Notes;

/// Where native apps find the server; browsers use the page's own origin.
/// An Android emulator reaches the computer running `leptoskit dev` at
/// `http://10.0.2.2:3000`. Change this to your site's origin before you ship.
pub const SERVER: &str = "http://localhost:3000";

/// The browser and server adapter for the same application tree.
#[cfg(feature = "web")]
#[allow(non_snake_case)]
pub fn App() -> leptoskit::web::HtmlNode {
	let _notes = leptoskit::reactive::use_context::<Notes>().unwrap_or_else(|| {
		let notes = provide();
		leptoskit::reactive::provide_context(notes.clone());
		notes
	});
	let navigation =
		leptoskit::reactive::use_context::<routes::Navigation>().unwrap_or_else(|| {
			let navigation = {
				#[cfg(target_arch = "wasm32")]
				{
					routes::Navigation::from_browser()
						.unwrap_or_else(|_| routes::Navigation::new(routes::Route::Home))
				}
				#[cfg(not(target_arch = "wasm32"))]
				{
					#[cfg(feature = "ssr")]
					{
						leptoskit_router::ssr::navigation_from_request::<routes::Route>()
							.unwrap_or_else(|_| routes::Navigation::new(routes::Route::Home))
					}
					#[cfg(not(feature = "ssr"))]
					{
						routes::Navigation::new(routes::Route::Home)
					}
				}
			};
			#[cfg(feature = "devtools")]
			leptoskit::devtools::track_router(&navigation);
			leptoskit::reactive::provide_context(navigation.clone());
			navigation
		});

	leptoskit_router::set_title(title(&navigation.current()));
	leptoskit::web::render(navigation.render())
}

/// Starts the app's shared state in the current reactive owner: the query
/// cache the notes screen keeps its list in, and the list itself.
///
/// During SSR, query data loads in process and dehydrates into the browser
/// cache. Async SSR waits for route queries to settle before emitting the
/// document; rendering never calls the server through its own relative URL.
pub fn provide() -> Notes {
	leptoskit::query::QueryClient::new().provide();
	Notes::shared()
}

/// Renders the portable application tree for any host.
pub fn screen(notes: &Notes) -> leptoskit::prelude::Element {
	leptoskit::reactive::provide_context(notes.clone());
	routes::Navigation::new(routes::Route::Home).render()
}

/// What the browser calls the page: on its tab, in its history, and to a
/// screen reader when someone comes to the screen.
#[cfg(feature = "web")]
fn title(route: &routes::Route) -> &'static str {
	match route {
		routes::Route::Kit => "Kit · __NAME__",
		routes::Route::Platforms => "Platforms · __NAME__",
		routes::Route::NotFound(_) => "Not found · __NAME__",
		_ => "__NAME__",
	}
}

/// Document `<head>` metadata and application body sent by the SSR server.
#[cfg(feature = "web")]
pub fn shell() -> leptoskit::web::HtmlNode {
	if let Some(meta) = leptoskit::web::MetaContext::current() {
		meta.set_title("__NAME__");
		meta.add_link(
			leptoskit::web::html::link()
				.attr("rel", "icon")
				.attr("href", "data:,"),
		);
		meta.add_head_node(leptoskit::web::html::style().raw_html(
			leptoskit::web::RawHtml::trusted(include_str!("../../assets/app.css")),
		));
	}

	App()
}

/// Hydrates server markup when the document's hydration script calls it.
#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
	#[cfg(feature = "devtools")]
	leptoskit::devtools::install(env!("CARGO_PKG_NAME"));
	// The browser talks to the page's own origin, with the session cookie
	// when the app has sign-in. This configures the RPC client and the live
	// socket too.
	let root = std::sync::OnceLock::new();
	leptoskit::web::hydrate_html_body(move || {
		let owner = root.get_or_init(|| {
			let owner = leptoskit::reactive::Owner::new_root(
				leptoskit::reactive::Owner::current_shared_context(),
			);
			owner.with(|| {
				leptoskit::rpc::client::configure(leptoskit::rpc::client::ClientConfig::new());
			});
			owner
		});
		owner.with(App)
	})
	.forget();
}

/// Mounts the CSR application when the browser loads its Wasm module.
#[cfg(all(target_arch = "wasm32", feature = "web", not(feature = "hydrate")))]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
	#[cfg(feature = "devtools")]
	leptoskit::devtools::install(env!("CARGO_PKG_NAME"));
	let root = std::sync::OnceLock::new();
	leptoskit::web::mount_html_to_body(move || {
		let owner = root.get_or_init(|| {
			let owner = leptoskit::reactive::Owner::new_root(None);
			owner.with(|| {
				leptoskit::rpc::client::configure(leptoskit::rpc::client::ClientConfig::new());
			});
			owner
		});
		owner.with(App)
	})
	.forget();
}

/// The native guest's executor for requests the query client starts itself.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
mod tasks;

/// Mounts the same application in the native Wasm runtime.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	tasks::start();
	// A native app has to be told where its server is.
	leptoskit::rpc::client::configure(leptoskit::rpc::client::ClientConfig::new().origin(SERVER));
	let owner = leptoskit::reactive::Owner::new();
	let notes = owner.with(provide);
	let navigation = routes::Navigation::new(routes::Route::Home);
	navigation.bind_system_back();
	#[cfg(feature = "devtools")]
	leptoskit::devtools::track_router(&navigation);
	leptoskit::guest::mount(move || {
		owner.with(|| {
			leptoskit::reactive::provide_context(notes.clone());
			navigation.render()
		})
	});
	tasks::poll();
}

/// Android system Back and similar host signals: 1 when the router popped a
/// route, 0 when the host should leave the app.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_system_back() -> i32 {
	match leptoskit_router::dispatch_system_back() {
		leptoskit_router::SystemBack::Consumed => 1,
		leptoskit_router::SystemBack::Propagate => 0,
	}
}

/// Forwards platform-neutral events to the shared tree's handlers, then runs
/// the tasks they started.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(node: i64, kind: i32, ptr: i32, len: i32) -> i32 {
	let handled = leptoskit::guest::dispatch(node, kind, ptr, len);
	tasks::poll();
	handled
}

/// Settles the values application state bound, after a turn.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_flush() {
	leptoskit::guest::flush();
}

/// Runs the tasks a plugin reply woke, such as the notes list's answer.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_poll() {
	tasks::poll();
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
