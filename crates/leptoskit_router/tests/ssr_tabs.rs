//! A tab bar on a page the server renders.
#![cfg(all(feature = "ssr", not(target_arch = "wasm32")))]

use leptoskit_native::Element;
use leptoskit_native::components::View;
use leptoskit_reactive::Owner;
use leptoskit_reactive::provide_context;
use leptoskit_router::Href;
use leptoskit_router::NoMatch;
use leptoskit_router::Pattern;
use leptoskit_router::Render;
use leptoskit_router::Routable;
use leptoskit_router::RouteUrl;
use leptoskit_router::Router;
use leptoskit_router::Segment;
use leptoskit_router::navigators::Tab;
use leptoskit_router::navigators::Tabs;
use leptoskit_router::ssr::navigation_from_request;
use leptoskit_web::ssr::render_element_to_string;

const HOME: Pattern = Pattern::new(&[]);
const NOTES: Pattern = Pattern::new(&[Segment::Static("notes")]);

#[derive(Clone, Debug, PartialEq)]
enum Screen {
	Home,
	Notes,
}

impl Routable for Screen {
	fn from_url(url: &RouteUrl) -> Result<Self, NoMatch> {
		if HOME.capture(url.segments()).is_some() {
			return Ok(Self::Home);
		}

		NOTES
			.capture(url.segments())
			.map(|_| Self::Notes)
			.ok_or(NoMatch)
	}

	fn href(&self) -> Href {
		match self {
			Self::Home => HOME.static_href(),
			Self::Notes => NOTES.static_href(),
		}
	}
}

impl Render for Screen {
	fn render(&self, _navigation: &Router<Self>) -> Element {
		View()
	}
}

#[test]
fn a_page_has_links_where_an_app_has_tabs() {
	let html = Owner::new().with(|| {
		let (parts, ()) = http::Request::get("https://hotel.example/notes")
			.body(())
			.expect("a request")
			.into_parts();
		provide_context(parts);
		let router = navigation_from_request::<Screen>().expect("a route");
		let tabs = Tabs::new([
			Tab::root(Screen::Home).title("Home"),
			Tab::root(Screen::Notes).title("Notes"),
		]);

		render_element_to_string(tabs.shell(View(), &router, &router.current()))
	});

	assert!(html.contains("<nav "), "{html}");
	assert_eq!(html.matches("<a ").count(), 2, "{html}");
	assert_eq!(html.matches("aria-current=\"page\"").count(), 1, "{html}");
	assert!(!html.contains("role=\"tab"), "{html}");
}
