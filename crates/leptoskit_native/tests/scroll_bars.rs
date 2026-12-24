//! Scroll views whose backend puts a bar beside the content, as Windows does.

// Frames are exact floats produced by the same arithmetic the engine runs.
#![allow(clippy::float_cmp)]

use leptoskit_native::Element;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::ScrollView;
use leptoskit_native::components::View;

const BAR: f32 = 17.0;

fn surface(element: &Element) -> NativeSurface<HeadlessBackend> {
	let mut surface = NativeSurface::new(HeadlessBackend::new().with_scroll_bars(BAR));
	surface.set_viewport(300.0, 200.0);
	surface.set_root(element);
	surface
}

fn page(height: f32) -> Element {
	ScrollView()
		.class("w-full h-full border-2 p-[10px]")
		.child(View().class(format!("w-full h-[{height}px] shrink-0")))
}

/// How wide the content of the root is.
fn content(surface: &NativeSurface<HeadlessBackend>) -> f32 {
	let root = surface.root().unwrap();

	surface.layout(surface.children(root)[0]).width
}

#[test]
fn content_that_scrolls_leaves_room_for_the_bar() {
	let mut surface = surface(&page(150.0));
	assert_eq!(content(&surface), 276.0, "it fits, so there is no bar");

	surface.set_root(&page(400.0));
	assert_eq!(content(&surface), 276.0 - BAR);
	assert_eq!(
		surface.layout(surface.root().unwrap()).width,
		300.0,
		"the bar is inside the view"
	);

	surface.set_root(&page(400.0).class("bg-white"));
	assert_eq!(content(&surface), 276.0 - BAR, "a new style keeps the room");

	surface.set_root(&page(150.0));
	assert_eq!(content(&surface), 276.0);

	surface.set_viewport(300.0, 100.0);
	assert_eq!(content(&surface), 276.0 - BAR);
}

/// Boxes that wrap take one more line once the bar is there. A view that has
/// one keeps it while they do, instead of losing it and getting it back.
#[test]
fn a_view_keeps_its_bar_while_the_content_is_too_high_beside_it() {
	let boxes = |count: usize| {
		ScrollView().class("w-full h-full").child(
			View()
				.class("w-full flex-row flex-wrap shrink-0")
				.children((0..count).map(|_| View().class("w-[100px] h-[100px]"))),
		)
	};
	let mut surface = surface(&boxes(6));
	assert_eq!(content(&surface), 300.0, "two lines of three");

	surface.set_root(&boxes(7));
	assert_eq!(content(&surface), 300.0 - BAR);

	surface.set_root(&boxes(6));
	assert_eq!(content(&surface), 300.0 - BAR, "three lines of two");

	surface.set_root(&boxes(4));
	assert_eq!(content(&surface), 300.0);
}

/// The list inside is narrower beside the page's bar, and needs one itself.
#[test]
fn a_bar_can_bring_another_one_up() {
	let surface = surface(
		&ScrollView().class("w-full h-full").children([
			ScrollView().class("w-full h-[100px] shrink-0").child(
				View()
					.class("w-full flex-row flex-wrap shrink-0")
					.children((0..3).map(|_| View().class("w-[100px] h-[100px]"))),
			),
			View().class("w-full h-[300px] shrink-0"),
		]),
	);
	let root = surface.root().unwrap();
	let list = surface.children(root)[0];
	assert_eq!(surface.layout(list).width, 300.0 - BAR);
	assert_eq!(
		surface.layout(surface.children(list)[0]).width,
		300.0 - BAR * 2.0
	);
}

/// A mouse that is plugged in while the app runs brings bars that take room,
/// also in a scroll view from before.
#[test]
fn the_room_follows_the_bars() {
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(300.0, 200.0);
	surface.set_root(&page(400.0));
	assert_eq!(content(&surface), 276.0, "the bars float");

	for (bar, width) in [(BAR, 276.0 - BAR), (15.0, 261.0), (0.0, 276.0)] {
		surface.backend_mut().set_scroll_bar_width(bar);
		surface.scroll_bars_changed();
		assert_eq!(content(&surface), width, "bars of {bar}");
	}
}
