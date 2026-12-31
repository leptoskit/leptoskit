//! Styled runs of text look the same on a page whose policy forbids `style`
//! attributes.

#![cfg(target_arch = "wasm32")]

use std::cell::RefCell;
use std::rc::Rc;

use leptoskit_native::TextSpan;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_reactive::Get as _;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set as _;
use leptoskit_testing_library::Screen;
use leptoskit_testing_library::render;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::prelude::Closure;
use wasm_bindgen_test::wasm_bindgen_test;
use wasm_bindgen_test::wasm_bindgen_test_configure;

wasm_bindgen_test_configure!(run_in_browser);

fn document() -> web_sys::Document {
	web_sys::window()
		.and_then(|window| window.document())
		.expect("a document")
}

/// Forbids `style` attributes on this page, and returns what it refuses.
fn forbid_style_attributes() -> Rc<RefCell<Vec<String>>> {
	let refused = Rc::new(RefCell::new(Vec::new()));
	let seen = Rc::clone(&refused);
	let listener = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
		let directive = js_sys::Reflect::get(&event, &"violatedDirective".into());
		let directive = directive.ok().and_then(|name| name.as_string());
		seen.borrow_mut().push(directive.unwrap_or_default());
	});
	document()
		.add_event_listener_with_callback(
			"securitypolicyviolation",
			listener.as_ref().unchecked_ref(),
		)
		.expect("a listener");
	listener.forget();

	let policy = document().create_element("meta").expect("a meta element");
	for (name, value) in [
		("http-equiv", "Content-Security-Policy"),
		("content", "style-src-attr 'none'"),
	] {
		policy.set_attribute(name, value).expect("an attribute");
	}
	let head = document().query_selector("head").expect("a selector");
	head.expect("a head")
		.append_child(&policy)
		.expect("the policy");
	refused
}

/// The computed `property` of the run at `index`.
fn look(screen: &Screen, index: u32, property: &str) -> String {
	let runs = screen
		.container()
		.query_selector_all("[data-lk-style] > span:not([data-lk-style])");
	let run = runs.expect("runs").item(index).expect("a run");
	web_sys::window()
		.expect("a window")
		.get_computed_style(run.unchecked_ref())
		.expect("a style")
		.expect("a style")
		.get_property_value(property)
		.expect("a property")
}

#[wasm_bindgen_test]
async fn runs_keep_their_style_where_style_attributes_are_forbidden() {
	let refused = forbid_style_attributes();
	let bold = RwSignal::new(false);
	let screen = render(move || {
		let total = TextSpan::new("total");
		let total = if bold.get() { total.bold() } else { total };
		View().child(Text("").spans([TextSpan::new("The ").bold().italic(), total]))
	});
	assert_eq!(look(&screen, 0, "font-weight"), "700");
	assert_eq!(look(&screen, 0, "font-style"), "italic");
	assert_eq!(look(&screen, 1, "font-weight"), "400");

	bold.set(true);
	screen.pump().await;
	assert_eq!(look(&screen, 1, "font-weight"), "700");

	bold.set(false);
	screen.pump().await;
	assert_eq!(look(&screen, 1, "font-weight"), "400");
	assert!(refused.borrow().is_empty(), "{:?}", refused.borrow());
}
