//! The console as a web app: rendered on the server, hydrated in the
//! browser, with one tree of leptoskit components for both.

use leptoskit::reactive::Effect;
use leptoskit::reactive::Get as _;
use leptoskit::reactive::GetUntracked as _;
use leptoskit::reactive::GetValue as _;
use leptoskit::reactive::Set as _;
use leptoskit::reactive::SetValue as _;
use leptoskit::reactive::StoredValue;
use leptoskit::reactive::provide_context;
#[cfg(feature = "ssr")]
use leptoskit::reactive::use_context;
use leptoskit::rpc::client::LiveState;

use crate::components::Connection;
use crate::console::Console;
use crate::routes::Navigation;
use crate::routes::Route;

/// The route the browser or the request is on.
fn navigation() -> Navigation {
	#[cfg(target_arch = "wasm32")]
	{
		Navigation::from_browser().unwrap_or_else(|_| Navigation::new(Route::Home))
	}

	#[cfg(all(not(target_arch = "wasm32"), feature = "ssr"))]
	{
		leptoskit_router::ssr::navigation_from_request::<Route>()
			.unwrap_or_else(|_| Navigation::new(Route::Home))
	}

	#[cfg(all(not(target_arch = "wasm32"), not(feature = "ssr")))]
	{
		Navigation::new(Route::Home)
	}
}

/// Where the console is, as the address bar shows it: the request's `Host`
/// on the server and the page's host in the browser, so both render the
/// same words.
fn host() -> String {
	#[cfg(target_arch = "wasm32")]
	{
		web_sys::window()
			.and_then(|window| window.location().host().ok())
			.unwrap_or_default()
	}

	#[cfg(all(not(target_arch = "wasm32"), feature = "ssr"))]
	{
		use_context::<leptoskit::server::axum::http::request::Parts>()
			.and_then(|parts| {
				parts
					.headers
					.get(leptoskit::server::axum::http::header::HOST)
					.and_then(|host| host.to_str().ok())
					.map(str::to_owned)
			})
			.unwrap_or_default()
	}

	#[cfg(all(not(target_arch = "wasm32"), not(feature = "ssr")))]
	{
		String::new()
	}
}

/// Installs the console's `QueryClient`, `Navigation`, and `Console` once on
/// the current reactive owner, returning the navigation and console handles.
#[must_use]
pub fn init_console() -> (Navigation, Console) {
	leptoskit::query::QueryClient::new().provide();
	let navigation = navigation();
	provide_context(navigation.clone());
	let console = Console::new(&navigation, host()).provide();
	(navigation, console)
}

/// What only the browser knows: that the page is live, so the server's page
/// and the browser's first render agree; and whether the live connection
/// is up, for the offline chip. Offline counts only after the connection
/// has been open: before that there's nothing to say.
pub fn start_live(console: &Console) {
	let console = *console;
	console.mounted.set(true);
	crate::components::theme_toggle::start(&console);

	let live = leptoskit::rpc::client::use_live_status();
	let was_live = StoredValue::new(false);
	Effect::new(move |_| {
		let connection = match live.get().state {
			LiveState::Live { .. } => {
				was_live.set_value(true);
				Connection::Fine
			}
			LiveState::Reconnecting { next_in, .. } => Connection::Reconnecting { next_in },
			LiveState::Offline if was_live.get_value() => Connection::Offline,
			LiveState::Connecting | LiveState::Offline => Connection::Fine,
		};

		if console.connection.get_untracked() != connection {
			console.connection.set(connection);
		}
	});
}

/// Renders the console for SSR: populates the document's `<head>` metadata
/// (tokens, fonts, favicon, title) on each Async SSR pass, reuses the request
/// owner's `Navigation` and `Console` across settlement passes, and returns
/// the current route's page.
#[cfg(feature = "ssr")]
#[must_use]
pub fn render_ssr() -> leptoskit::web::HtmlNode {
	if let Some(meta) = leptoskit::web::MetaContext::current() {
		meta.set_title("LeptosKit Cloud");
		meta.set_meta("color-scheme", "light dark");
		for face in [crate::style::SKETCH_FONT, crate::style::MONO_FONT] {
			meta.add_link(
				leptoskit::web::html::link()
					.attr("rel", "preload")
					.attr("as", "font")
					.attr("type", "font/woff2")
					.attr("crossorigin", "anonymous")
					.attr("href", format!("{}/{face}", crate::style::FONT_PATH)),
			);
		}
		meta.add_link(
			leptoskit::web::html::link()
				.attr("rel", "icon")
				.attr("type", "image/svg+xml")
				.attr("href", crate::style::FAVICON_PATH),
		);
		meta.add_head_node(leptoskit::web::html::style().raw_html(
			leptoskit::web::RawHtml::trusted(crate::style::document_css()),
		));
	}

	let navigation = use_context::<Navigation>().unwrap_or_else(|| init_console().0);
	leptoskit::web::render(navigation.render())
}
