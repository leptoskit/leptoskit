//! A screen's name on a page the server renders.
#![cfg(all(feature = "ssr", not(target_arch = "wasm32")))]

use leptoskit_web::HtmlNode;
use leptoskit_web::SsrOptions;
use leptoskit_web::render_document_sync;
use leptoskit_web::set_title as set_page_title;

fn head(app: impl FnOnce() -> HtmlNode) -> String {
	render_document_sync(&SsrOptions::default(), || {}, app).html
}

#[test]
fn a_screen_names_the_page_in_place_of_the_app() {
	let page = head(|| {
		set_page_title("Hotel");
		leptoskit_router::set_title("Rooms & beds · Hotel");
		leptoskit_web::html::div().into()
	});

	assert_eq!(page.matches("<title>").count(), 1);
	assert!(page.contains("<title>Rooms &amp; beds · Hotel</title>"));
}

#[test]
fn a_name_outside_a_page_goes_nowhere() {
	leptoskit_router::set_title("Rooms");

	assert!(!head(|| leptoskit_web::html::div().into()).contains("<title>"));
}
