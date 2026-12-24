//! A text field without a value keeps what a person types, and one with a
//! value shows that value.

#![cfg(target_arch = "wasm32")]

use leptoskit_native::components::Text;
use leptoskit_native::components::TextArea;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_reactive::Get as _;
use leptoskit_reactive::GetUntracked as _;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set as _;
use leptoskit_testing_library::render;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen_test::wasm_bindgen_test;
use wasm_bindgen_test::wasm_bindgen_test_configure;

wasm_bindgen_test_configure!(run_in_browser);

fn find(root: &web_sys::Element, tag: &str) -> JsValue {
	root.get_elements_by_tag_name(tag)
		.item(0)
		.expect("a field")
		.unchecked_into()
}

fn value(field: &JsValue) -> String {
	js_sys::Reflect::get(field, &"value".into())
		.expect("value")
		.as_string()
		.expect("text")
}

fn type_text(field: &JsValue, text: &str) {
	js_sys::Reflect::set(field, &"value".into(), &text.into()).expect("set value");
	send_input(field);
}

/// The person has typed: the field shows `text` with the caret at `caret`.
fn type_at(field: &JsValue, text: &str, caret: u32) {
	js_sys::Reflect::set(field, &"value".into(), &text.into()).expect("set value");
	place_caret(field, caret);
	send_input(field);
}

fn place_caret(field: &JsValue, caret: u32) {
	for name in ["selectionStart", "selectionEnd"] {
		js_sys::Reflect::set(field, &name.into(), &caret.into()).expect("place the caret");
	}
}

fn caret(field: &JsValue) -> Option<f64> {
	js_sys::Reflect::get(field, &"selectionEnd".into())
		.expect("selectionEnd")
		.as_f64()
}

fn send_input(field: &JsValue) {
	let init = web_sys::EventInit::new();
	init.set_bubbles(true);
	let input = web_sys::Event::new_with_event_init_dict("input", &init).expect("event");
	field
		.unchecked_ref::<web_sys::Element>()
		.dispatch_event(&input)
		.expect("dispatch");
}

#[wasm_bindgen_test]
fn a_field_without_a_value_keeps_what_was_typed() {
	for tag in ["input", "textarea"] {
		let typed = RwSignal::new(String::new());
		let screen = render(move || {
			let field = if tag == "input" {
				TextInput()
			} else {
				TextArea()
			};

			// Reading the text here draws the field again after each letter.
			let hint = format!("{} letters", typed.get().len());
			View()
				.child(
					field
						.aria_label("Note")
						.placeholder(hint)
						.on_change(move |text| typed.set(text.to_owned())),
				)
				.child(Text(move || typed.get()))
		});
		let field = find(screen.container(), tag);
		type_text(&field, "Hi");
		assert_eq!(typed.get_untracked(), "Hi");
		assert_eq!(value(&field), "Hi", "{tag}");
	}
}

#[wasm_bindgen_test]
fn a_field_with_a_value_shows_it() {
	let shown = RwSignal::new(Some(String::from("one")));
	let screen = render(move || {
		let field = TextInput().aria_label("Word").on_change(|_| {});
		View().child(match shown.get() {
			Some(text) => field.value(text),
			None => field,
		})
	});
	let field = find(screen.container(), "input");
	assert_eq!(value(&field), "one");

	// The app refuses what was typed.
	type_text(&field, "won");
	assert_eq!(value(&field), "one");

	// Taking the value away empties the field, and it is the person's own
	// from then on.
	shown.set(None);
	assert_eq!(value(&field), "");
	type_text(&field, "mine");
	assert_eq!(value(&field), "mine");
}

#[wasm_bindgen_test]
fn the_caret_stays_at_what_is_typed_when_the_app_rewrites_it() {
	for tag in ["input", "textarea"] {
		let digits = RwSignal::new(String::from("1234"));
		let screen =
			render(move || {
				let field = if tag == "input" {
					TextInput()
				} else {
					TextArea()
				};

				// The app groups the digits it is given.
				let mut grouped = digits.get();

				if let Some(thousands) = grouped.len().checked_sub(3).filter(|at| *at > 0) {
					grouped.insert(thousands, ',');
				}

				View().child(field.aria_label("Amount").value(grouped).on_change(
					move |text: &str| {
						digits.set(text.replace(',', ""));
					},
				))
			});
		let field = find(screen.container(), tag);
		field
			.unchecked_ref::<web_sys::HtmlElement>()
			.focus()
			.expect("focus the field");

		type_at(&field, "1,2934", 4);
		assert_eq!(value(&field), "12,934", "{tag}");
		assert_eq!(caret(&field), Some(4.0), "{tag}");

		type_at(&field, "12,9345", 7);
		assert_eq!(value(&field), "129,345", "{tag}");
		assert_eq!(caret(&field), Some(7.0), "{tag}");

		// The same text as before: the letter was refused.
		type_at(&field, "129,,345", 4);
		assert_eq!(value(&field), "129,345", "{tag}");
		assert_eq!(caret(&field), Some(3.0), "{tag}");
	}
}
