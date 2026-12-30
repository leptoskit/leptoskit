//! Elements under the pointer through the production renderer: `hover:`
//! utilities, which widgets ask to be told, and how hovering ends.

use leptoskit_native::Color;
use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::HoverTracking;
use leptoskit_native::Mutation;
use leptoskit_native::NativeProps;
use leptoskit_native::NativeSurface;
use leptoskit_native::StyleContext;
use leptoskit_native::Tailwind;
use leptoskit_native::components::*;
use leptoskit_native::flatten::is_layout_only;
use leptoskit_yoga::NodeId;
use leptoskit_yoga::Style;

fn color(class: &str) -> Option<Color> {
	let mut props = NativeProps::default();
	Tailwind::parse(class).unwrap().apply(
		&mut Style::default(),
		&mut props,
		&StyleContext::default(),
	);
	props.background.or(props.color)
}

fn mounted(tree: &Element) -> NativeSurface<HeadlessBackend> {
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(320.0, 480.0);
	surface.set_root(tree);
	surface.backend_mut().clear();
	surface
}

fn child(surface: &NativeSurface<HeadlessBackend>, index: usize) -> NodeId {
	surface.children(surface.root().unwrap())[index]
}

/// A list row that lights up, holding a button that does too.
fn row(name: &str) -> Element {
	View()
		.class("bg-slate-900 hover:bg-slate-800")
		.child(Text(name.to_owned()))
		.child(Pressable("Delete").class("bg-black hover:bg-red-600 active:bg-white"))
}

#[test]
fn an_element_under_the_pointer_takes_its_hover_utilities_until_it_leaves() {
	let mut surface = mounted(&View().children([row("First"), row("Second")]));
	let first = child(&surface, 0);
	let resting = surface.props(first).clone();
	assert_eq!(resting.background, color("bg-slate-900"));

	surface.hover(first, true);
	assert_eq!(surface.hovered(), [first]);
	assert_eq!(surface.props(first).background, color("bg-slate-800"));
	// Only the hovered element changes, in place.
	assert_eq!(
		surface.backend().log(),
		[Mutation::UpdateProps {
			id: first,
			props: Box::new(surface.props(first).clone()),
		}]
	);

	surface.backend_mut().clear();
	surface.hover(first, true);
	assert_eq!(surface.backend().log(), [], "a repeated enter does nothing");

	surface.hover(first, false);
	assert_eq!(surface.hovered(), []);
	assert_eq!(surface.props(first), &resting);
	surface.backend_mut().clear();
	surface.hover(first, false);
	assert_eq!(surface.backend().log(), [], "a repeated leave does nothing");
}

#[test]
fn a_row_stays_lit_while_the_pointer_is_on_its_button() {
	let mut surface = mounted(&View().child(row("First")));
	let row = child(&surface, 0);
	let button = surface.children(row)[1];
	surface.hover(row, true);
	surface.hover(button, true);
	assert_eq!(surface.props(row).background, color("bg-slate-800"));
	assert_eq!(surface.props(button).background, color("bg-red-600"));

	// Holding the button wins over hovering it, and the hover shows again
	// once it is released.
	surface.press_in(button);
	assert_eq!(surface.props(button).background, color("bg-white"));
	surface.press_out(button);
	assert_eq!(surface.props(button).background, color("bg-red-600"));

	surface.hover(button, false);
	assert_eq!(surface.props(button).background, color("bg-black"));
	assert_eq!(surface.props(row).background, color("bg-slate-800"));
}

#[test]
fn a_colour_children_inherit_reaches_them_and_goes_again() {
	let mut surface = mounted(
		&View().child(
			View()
				.class("text-slate-400 hover:text-white")
				.child(Text("Rename")),
		),
	);
	let outer = child(&surface, 0);
	let label = surface.children(outer)[0];
	surface.hover(outer, true);
	assert_eq!(surface.props(label).color, color("text-white"));
	surface.hover(outer, false);
	assert_eq!(surface.props(label).color, color("text-slate-400"));
}

#[test]
fn hovering_outlives_a_render_and_ends_with_the_element() {
	let mut surface = mounted(&View().children([row("First"), row("Second")]));
	let second = child(&surface, 1);
	surface.hover(second, true);
	surface.set_root(&View().children([row("First"), row("Renamed")]));
	assert_eq!(surface.props(second).background, color("bg-slate-800"));

	surface.set_root(&View().children([row("First")]));
	assert_eq!(surface.hovered(), [], "a removed element is not hovered");
	surface.set_root(&View().children([row("First"), row("Third")]));
	assert_eq!(
		surface.props(child(&surface, 1)).background,
		color("bg-slate-900")
	);
}

#[test]
fn disabled_and_hidden_elements_do_not_light_up() {
	let mut surface = mounted(&View().children([
		row("Disabled").enabled(false),
		row("Hidden").with_props(|props| props.hidden = Some(true)),
	]));

	for index in 0..2 {
		surface.hover(child(&surface, index), true);
		assert_eq!(surface.hovered(), []);
	}

	assert_eq!(surface.backend().log(), []);
}

/// A backend reports the pointer only where the props ask, so a plain tree
/// costs nothing when the pointer crosses it.
#[test]
fn only_elements_that_use_the_pointer_ask_for_it() {
	let surface = mounted(&View().children([
		View().class("bg-black"),
		View().class("bg-black hover:bg-white"),
		View().class("hover:bg-white").on_hover(|_| {}),
		View().on_context_menu(|_, _| EventOutcome::Handled),
		View().tooltip("Rename"),
	]));
	let asks = |index| {
		let props = surface.props(child(&surface, index));
		(
			props.tracks_hover,
			props.tracks_context_menu,
			props.tooltip.clone(),
		)
	};
	assert_eq!(asks(0), (None, None, None));
	assert_eq!(asks(1), (Some(HoverTracking::Style), None, None));
	assert_eq!(asks(2), (Some(HoverTracking::Handler), None, None));
	assert_eq!(asks(3), (None, Some(true), None));
	assert_eq!(asks(4), (None, None, Some("Rename".to_owned())));

	// Each needs a view of its own to hear the pointer.
	for index in 1..5 {
		let id = child(&surface, index);
		assert!(!is_layout_only(surface.kind(id), surface.props(id)));
	}
}

#[test]
fn an_empty_tooltip_is_none() {
	assert_eq!(View().tooltip("Rename").tooltip("").props.tooltip, None);
}
