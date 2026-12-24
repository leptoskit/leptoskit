//! A select shows the value it is given, also when its options change in the
//! same update.

#![cfg(target_arch = "wasm32")]

use leptoskit_native::SelectOption;
use leptoskit_native::components::Select;
use leptoskit_native::components::View;
use leptoskit_reactive::Get as _;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set as _;
use leptoskit_testing_library::render;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen_test::wasm_bindgen_test;
use wasm_bindgen_test::wasm_bindgen_test_configure;

wasm_bindgen_test_configure!(run_in_browser);

/// The first select on the page inside `root`.
fn find(root: &web_sys::Element) -> JsValue {
	root.get_elements_by_tag_name("select")
		.item(0)
		.expect("a select")
		.unchecked_into()
}

fn value(select: &JsValue) -> String {
	js_sys::Reflect::get(select, &"value".into())
		.expect("value")
		.as_string()
		.expect("text")
}

/// Picks an option as a person does, which marks it in a way that outlives
/// the attributes on the page.
fn pick(select: &JsValue, value: &str) {
	js_sys::Reflect::set(select, &"value".into(), &value.into()).expect("set value");
	let init = web_sys::EventInit::new();
	init.set_bubbles(true);
	let change = web_sys::Event::new_with_event_init_dict("change", &init).expect("event");
	select
		.unchecked_ref::<web_sys::Element>()
		.dispatch_event(&change)
		.expect("dispatch");
}

/// Lists `one` to `three`, after a placeholder while nothing is chosen.
fn picker(chosen: RwSignal<String>) -> leptoskit_native::Element {
	let now = chosen.get();
	let mut options = Vec::new();

	if now.is_empty() {
		options.push(SelectOption::new("", "Choose").disabled(true));
	}

	options.extend(["one", "two", "three"].map(|name| SelectOption::new(name, name)));
	View().child(
		Select()
			.aria_label("Number")
			.options(options)
			.value(now)
			.on_change(move |picked| chosen.set(picked.to_owned())),
	)
}

#[wasm_bindgen_test]
async fn a_select_follows_its_value_when_its_options_change_with_it() {
	let chosen = RwSignal::new(String::new());
	let screen = render(move || picker(chosen));
	let select = find(screen.container());
	assert_eq!(value(&select), "");

	for name in ["one", "two", "three"] {
		pick(&select, name);
		screen.pump().await;
		assert_eq!(chosen.get(), name);
		assert_eq!(value(&select), name, "the pick shows");

		chosen.set(String::new());
		screen.pump().await;
		assert_eq!(
			value(&select),
			"",
			"nothing is chosen after {name} is cleared"
		);
	}
}

#[wasm_bindgen_test]
async fn a_select_keeps_its_value_when_options_arrive_before_it() {
	let names = RwSignal::new(vec!["two"]);
	let screen = render(move || {
		View().child(
			Select()
				.aria_label("Number")
				.options(
					names
						.get()
						.into_iter()
						.map(|name| SelectOption::new(name, name)),
				)
				.value("two"),
		)
	});
	let select = find(screen.container());
	names.set(vec!["one", "two"]);
	screen.pump().await;
	assert_eq!(value(&select), "two");

	// The value's own option arrives last.
	names.set(vec!["one"]);
	screen.pump().await;
	names.set(vec!["one", "three", "two"]);
	screen.pump().await;
	assert_eq!(value(&select), "two");
}
