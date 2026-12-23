//! The device's text size reaches every backend through the surface.
#![allow(clippy::float_cmp)]

use leptoskit_native::Element;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::LineHeight;
use leptoskit_native::Mutation;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeSurface;
use leptoskit_native::TextScale;
use leptoskit_native::components::Button;
use leptoskit_native::components::Image;
use leptoskit_native::components::ScrollView;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_yoga::NodeId;

const TWICE: f32 = 2.0;

/// The font sizes the last commits told widgets to draw, in order.
fn sizes(surface: &mut NativeSurface<HeadlessBackend>) -> Vec<(NodeId, Option<f32>)> {
	surface
		.backend_mut()
		.take_log()
		.iter()
		.filter_map(|mutation| match mutation {
			Mutation::Create { id, props, .. } | Mutation::UpdateProps { id, props } => {
				Some((*id, props.font_size))
			}
			_ => None,
		})
		.collect()
}

fn note(size: f32, text: &str) -> Element {
	View().child(Text(text).with_props(|props| {
		props.font_size = Some(size);
		props.line_height = Some(LineHeight::Fixed(size * 1.5));
	}))
}

fn surface(tree: &Element) -> NativeSurface<HeadlessBackend> {
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(320.0, 480.0);
	surface.set_root(tree);
	surface
}

#[test]
fn text_is_drawn_and_measured_larger() {
	let mut surface = surface(&note(14.0, "Hello"));
	let label = surface.children(surface.root().unwrap())[0];
	let before = surface.frame(label).unwrap();
	assert_eq!(before.height, 21.0);
	surface.backend_mut().take_log();

	surface.set_text_scale(TextScale::new(TWICE));
	assert_eq!(surface.text_scale().factor(), TWICE);
	assert_eq!(surface.frame(label).unwrap().height, 42.0);
	assert_eq!(sizes(&mut surface), [(label, Some(28.0))]);

	// The same setting again is no work.
	surface.set_text_scale(TextScale::new(TWICE));
	assert_eq!(surface.backend_mut().take_log(), [] as [Mutation; 0]);

	surface.set_text_scale(TextScale::default());
	assert_eq!(surface.frame(label), Some(before));
	assert_eq!(sizes(&mut surface), [(label, Some(14.0))]);
}

#[test]
fn a_new_size_or_new_text_is_scaled_once() {
	let mut surface = surface(&note(14.0, "Hello"));
	surface.set_text_scale(TextScale::new(TWICE));
	let label = surface.children(surface.root().unwrap())[0];
	surface.backend_mut().take_log();

	surface.set_root(&note(14.0, "Hello again"));
	assert_eq!(sizes(&mut surface), [(label, Some(28.0))]);
	assert_eq!(surface.frame(label).unwrap().height, 42.0);

	surface.set_root(&note(10.0, "Hello again"));
	assert_eq!(sizes(&mut surface), [(label, Some(20.0))]);
	assert_eq!(surface.frame(label).unwrap().height, 30.0);
}

#[test]
fn an_inherited_size_is_scaled_once() {
	let tree = View()
		.class("text-sm")
		.child(View().child(Text("Note")).child(Button("Send")));
	let mut started = NativeSurface::new(HeadlessBackend::new());
	started.set_text_scale(TextScale::new(TWICE));
	started.set_root(&tree);
	let mut changed = surface(&tree);
	changed.set_text_scale(TextScale::new(TWICE));

	for surface in [&mut started, &mut changed] {
		let row = surface.children(surface.root().unwrap())[0];
		let texts = surface.children(row).to_vec();
		let sizes = sizes(surface);

		for text in texts {
			let (_, last) = sizes.iter().rfind(|(id, _)| *id == text).unwrap();
			assert_eq!(*last, Some(28.0));
		}
	}
}

#[test]
fn text_with_no_size_of_its_own_grows_from_the_default() {
	let mut surface = surface(&View().child(Text("Plain")));
	surface.backend_mut().take_log();
	surface.set_text_scale(TextScale::new(1.5));
	let label = surface.children(surface.root().unwrap())[0];
	assert_eq!(sizes(&mut surface), [(label, Some(21.0))]);
}

#[test]
fn only_widgets_that_show_text_are_told() {
	let mut surface = surface(
		&ScrollView()
			.child(Image("cat.png"))
			.child(View().child(TextInput().placeholder("Your name"))),
	);
	surface.backend_mut().take_log();
	let field = surface.children(surface.children(surface.root().unwrap())[1])[0];
	surface.set_text_scale(TextScale::new(TWICE));
	assert_eq!(sizes(&mut surface), [(field, Some(28.0))]);
}

#[test]
fn a_person_keeps_their_place_and_focus() {
	let tree = ScrollView().class("h-[100px]").children((0..20).map(|row| {
		Text(format!("Row {row}")).with_props(|props| props.focus_request = (row == 3).then_some(4))
	}));
	let mut surface = surface(&tree);
	let view = surface.root().unwrap();
	surface.dispatch_event(
		view,
		&NativeEvent::Scroll {
			offset_x: 0.0,
			offset_y: 48.0,
		},
	);
	surface.backend_mut().take_log();
	surface.set_text_scale(TextScale::new(TWICE));

	for mutation in &surface.backend_mut().take_log() {
		if let Mutation::UpdateProps { id, props } = mutation {
			assert_ne!(*id, view, "the scroll view was sent an offset");
			assert_eq!(props.focus_request, None);
		}
	}
}
