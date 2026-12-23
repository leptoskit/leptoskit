//! Labels and text fields learn the padding layout reserved around their text.
//!
//! A backend is given each widget's border box. Children are placed inside
//! their parent's padding, but text is drawn by the widget itself.

use leptoskit_native::Element;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::NativeSurface;
use leptoskit_yoga::Rect;

fn sent(element: Element) -> NativeProps {
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(320.0, 240.0);
	surface.set_root(&Element::view().child(element));
	let root = surface.root().unwrap();
	let child = surface.children(root)[0];

	surface.props(child).clone()
}

fn insets(top: f32, right: f32, bottom: f32, left: f32) -> Rect<f32> {
	Rect {
		top,
		right,
		bottom,
		left,
	}
}

#[test]
fn text_carries_its_padding_and_borders() {
	for element in [
		Element::text("Label"),
		Element::text_input().accessibility_label("Name"),
		Element::new(NativeKind::PasswordInput).accessibility_label("Password"),
		Element::text_area().accessibility_label("Notes"),
	] {
		assert_eq!(
			sent(element.class("px-3 pt-1 pb-2 border border-l-4")).content_insets,
			Some(insets(5.0, 13.0, 9.0, 16.0)),
		);
	}
}

#[test]
fn unpadded_text_and_containers_carry_nothing() {
	assert_eq!(sent(Element::text("Label")).content_insets, None);
	assert_eq!(
		sent(
			Element::view()
				.class("p-4 border")
				.child(Element::text("Inside"))
		)
		.content_insets,
		None
	);
	assert_eq!(
		sent(Element::button("Save").class("px-4 py-2")).content_insets,
		None
	);
}

#[test]
fn a_new_padding_reaches_the_backend_and_so_does_none() {
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(320.0, 240.0);
	let mut show = |class: &str| {
		surface.set_root(&Element::view().child(Element::text("Label").class(class)));
		let root = surface.root().unwrap();
		let child = surface.children(root)[0];

		surface.props(child).content_insets
	};

	assert_eq!(show("p-2"), Some(insets(8.0, 8.0, 8.0, 8.0)));
	assert_eq!(show("pl-1"), Some(insets(0.0, 0.0, 0.0, 4.0)));
	assert_eq!(show(""), None);
}
