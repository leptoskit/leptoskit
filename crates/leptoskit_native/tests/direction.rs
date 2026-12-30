//! Writing direction: how it passes down the tree, and what mirrors with it.

// Frames are exact floats produced by the same arithmetic the engine runs.
#![allow(clippy::float_cmp)]

use std::sync::Arc;
use std::sync::Mutex;

use leptoskit_native::CornerRadii;
use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::Mutation;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeEventSlot;
use leptoskit_native::NativeSurface;
use leptoskit_native::ScrollOffset;
use leptoskit_native::SourcePatch;
use leptoskit_native::components::ScrollView;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_native::tailwind::StyleContext;
use leptoskit_native::tailwind::Tailwind;
use leptoskit_yoga::Dimension;
use leptoskit_yoga::Direction;

fn mount(element: &Element) -> NativeSurface<HeadlessBackend> {
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(300.0, 200.0);
	surface.set_root(element);
	surface
}

/// The direction each node commits, in document order.
fn directions(surface: &NativeSurface<HeadlessBackend>) -> Vec<Option<Direction>> {
	let mut found = Vec::new();
	let mut pending = vec![surface.root().unwrap()];

	while let Some(id) = pending.pop() {
		found.push(surface.props(id).direction);
		pending.extend(surface.children(id).iter().rev());
	}

	found
}

fn row() -> Element {
	View().class("flex-row w-full").children([
		View().class("w-[40px] h-[10px]"),
		View().class("w-[60px] h-[10px]"),
	])
}

#[test]
fn a_direction_passes_to_everything_inside_until_one_sets_its_own() {
	let surface = mount(
		&View().direction(Direction::Rtl).children([
			Text("مرحبا"),
			View().child(Text("كيف")),
			View()
				.direction(Direction::Ltr)
				.child(Text("ana@example.com")),
		]),
	);

	assert_eq!(
		directions(&surface),
		[
			Some(Direction::Rtl),
			Some(Direction::Rtl),
			Some(Direction::Rtl),
			Some(Direction::Rtl),
			Some(Direction::Ltr),
			Some(Direction::Ltr),
		]
	);
}

#[test]
fn a_tree_without_a_direction_runs_left_to_right() {
	let surface = mount(&View().child(Text("Hello")));

	assert_eq!(
		directions(&surface),
		[Some(Direction::Ltr), Some(Direction::Ltr)]
	);
}

#[test]
fn a_nested_row_runs_from_the_right_edge() {
	let surface = mount(&View().direction(Direction::Rtl).child(row()));
	let row = surface.children(surface.root().unwrap())[0];
	let boxes = surface.children(row).to_vec();

	assert_eq!(surface.layout(boxes[0]).x, 260.0);
	assert_eq!(surface.layout(boxes[1]).x, 200.0);
}

#[test]
fn turning_the_root_around_moves_what_is_already_on_screen() {
	let tree = |direction| View().direction(direction).child(row());
	let mut surface = mount(&tree(Direction::Ltr));
	let row = surface.children(surface.root().unwrap())[0];
	let first = surface.children(row)[0];
	assert_eq!(surface.layout(first).x, 0.0);

	surface.set_root(&tree(Direction::Rtl));
	assert_eq!(surface.children(row)[0], first);
	assert_eq!(surface.layout(first).x, 260.0);
	assert_eq!(surface.props(first).direction, Some(Direction::Rtl));

	surface.set_root(&tree(Direction::Ltr));
	assert_eq!(surface.layout(first).x, 0.0);
}

#[test]
fn a_patched_element_keeps_the_direction_it_sits_in() {
	let mut surface = mount(
		&View()
			.direction(Direction::Rtl)
			.child(View().child(Text("one"))),
	);
	let node = surface.children(surface.root().unwrap())[0];
	surface
		.try_patch(vec![SourcePatch::Subtree {
			node,
			element: row(),
		}])
		.unwrap()
		.expect("the path is on screen");
	let row = surface.children(surface.root().unwrap())[0];
	let first = surface.children(row)[0];

	assert_eq!(surface.layout(first).x, 260.0);
}

#[test]
fn start_and_end_utilities_name_the_edge_the_direction_does() {
	let classes = "ms-1 me-2 ps-3 pe-4 absolute start-5 end-6 border-s-2 border-e-4";

	for (direction, start_is_left) in [(Direction::Ltr, true), (Direction::Rtl, false)] {
		let resolved = View()
			.direction(direction)
			.class(classes)
			.resolved(&StyleContext::default());
		let style = &resolved.style;
		let sides = |left: Dimension, right: Dimension| {
			if start_is_left {
				(left, right)
			} else {
				(right, left)
			}
		};
		let points = Dimension::Points;

		assert_eq!(
			sides(style.margin.left, style.margin.right),
			(points(4.0), points(8.0)),
			"{direction:?}"
		);
		assert_eq!(
			sides(style.padding.left, style.padding.right),
			(points(12.0), points(16.0)),
			"{direction:?}"
		);
		assert_eq!(
			sides(style.inset.left, style.inset.right),
			(points(20.0), points(24.0)),
			"{direction:?}"
		);

		let borders = resolved.props.border_widths.unwrap();
		let borders = if start_is_left {
			(borders.left, borders.right)
		} else {
			(borders.right, borders.left)
		};
		assert_eq!(borders, (2.0, 4.0), "{direction:?}");
	}
}

#[test]
fn logical_corners_mirror() {
	let radii = |direction| {
		View()
			.direction(direction)
			.class("rounded-s-[8px] rounded-ee-[2px]")
			.resolved(&StyleContext::default())
			.props
			.resolved_corner_radii()
	};

	assert_eq!(
		radii(Direction::Ltr),
		CornerRadii {
			top_left: 8.0,
			top_right: 0.0,
			bottom_right: 2.0,
			bottom_left: 8.0,
		}
	);
	assert_eq!(
		radii(Direction::Rtl),
		CornerRadii {
			top_left: 0.0,
			top_right: 8.0,
			bottom_right: 8.0,
			bottom_left: 2.0,
		}
	);
}

#[test]
fn ltr_and_rtl_rules_hold_in_one_direction() {
	let width = |direction| {
		View()
			.direction(direction)
			.child(View().class("w-[10px] ltr:w-[20px] rtl:w-[30px]"))
			.resolved(&StyleContext::default())
			.children[0]
			.style
			.width
	};

	assert_eq!(width(Direction::Ltr), Dimension::Points(20.0));
	assert_eq!(width(Direction::Rtl), Dimension::Points(30.0));
	assert_eq!(width(Direction::Inherit), Dimension::Points(20.0));
}

#[test]
fn the_context_gives_the_root_its_direction() {
	let context = StyleContext {
		direction: Direction::Rtl,
		..StyleContext::default()
	};
	let resolved = View().class("ps-1").child(Text("مرحبا")).resolved(&context);

	assert_eq!(resolved.style.padding.right, Dimension::Points(4.0));
	assert_eq!(resolved.children[0].props.direction, Some(Direction::Rtl));
}

#[test]
fn logical_css_uses_logical_properties() {
	let css = |classes: &str| Tailwind::parse(classes).unwrap().css();

	assert_eq!(css("ms-1"), ".ms-1{margin-inline-start:0.25rem;}");
	assert_eq!(css("-me-1"), ".-me-1{margin-inline-end:-0.25rem;}");
	assert_eq!(css("ps-1"), ".ps-1{padding-inline-start:0.25rem;}");
	assert_eq!(css("start-0"), ".start-0{inset-inline-start:0rem;}");
	assert_eq!(css("end-1"), ".end-1{inset-inline-end:0.25rem;}");
	assert!(css("border-s-2").contains("border-inline-start-width:2px;"));
	assert!(css("rounded-ss-none").contains("border-start-start-radius:0px;"));
	assert!(css("rtl:-scale-x-100").starts_with(".rtl\\3a -scale-x-100:where(:dir(rtl)){"));
}

#[test]
fn direction_classes_reject_what_they_cannot_mean() {
	for (class, reason) in [
		("ltr:rtl:p-1", "never hold together"),
		("ps-safe", "pl-safe"),
		("-ps-1", "negative"),
	] {
		let error = Tailwind::parse(class).unwrap_err();

		assert!(error.reason.contains(reason), "{class}: {}", error.reason);
	}
}

/// A 100-wide strip of `widths`, scrolled sideways, with its offset if the
/// app sets one.
fn strip(widths: &[f32], offset: Option<ScrollOffset>) -> Element {
	ScrollView()
		.direction(Direction::Rtl)
		.class("flex-row w-[100px] h-[40px]")
		.with_props(|props| props.scroll_offset = offset)
		.children(widths.iter().map(|&width| {
			View().class("h-[40px] shrink-0").with_style(|style| {
				style.width = Dimension::Points(width);
			})
		}))
}

/// The left edge of each child of the root, as the backend has it.
fn lefts(surface: &NativeSurface<HeadlessBackend>) -> Vec<f32> {
	surface
		.children(surface.root().unwrap())
		.iter()
		.map(|&child| surface.frame(child).unwrap().x)
		.collect()
}

/// The sideways offsets the backend was told to scroll to since last asked.
fn sent_offsets(surface: &mut NativeSurface<HeadlessBackend>) -> Vec<f32> {
	surface
		.backend_mut()
		.take_log()
		.iter()
		.filter_map(|mutation| match mutation {
			Mutation::UpdateProps { props, .. } => props.scroll_offset.map(|offset| offset.x),
			_ => None,
		})
		.collect()
}

fn scroll_to(surface: &NativeSurface<HeadlessBackend>, offset_x: f32) {
	surface.dispatch_event(
		surface.root().unwrap(),
		&NativeEvent::Scroll {
			offset_x,
			offset_y: 0.0,
		},
	);
}

#[test]
fn a_right_to_left_strip_starts_at_its_right_end() {
	let mut surface = mount(&strip(&[80.0, 80.0, 80.0], None));

	// Everything is right of zero, where a platform can scroll to, and the
	// first box is the last on the way there.
	assert_eq!(lefts(&surface), [160.0, 80.0, 0.0]);
	assert_eq!(sent_offsets(&mut surface), [240.0]);

	// One that fits needs no scrolling.
	let mut surface = mount(&strip(&[30.0, 30.0], None));
	assert_eq!(lefts(&surface), [70.0, 40.0]);
	assert_eq!(sent_offsets(&mut surface), [] as [f32; 0]);
}

#[test]
fn a_right_to_left_strip_keeps_its_place_when_it_grows() {
	let mut surface = mount(&strip(&[80.0, 80.0, 80.0], None));
	sent_offsets(&mut surface);

	// 240 wide in 100: the platform's 110 is 30 from the right.
	scroll_to(&surface, 110.0);
	surface.set_root(&strip(&[80.0, 80.0, 80.0, 80.0], None));

	assert_eq!(lefts(&surface), [240.0, 160.0, 80.0, 0.0]);
	assert_eq!(sent_offsets(&mut surface), [190.0]);
}

#[test]
fn an_app_counts_a_right_to_left_offset_from_the_right() {
	let heard = Arc::new(Mutex::new(Vec::new()));
	let build = |offset| {
		let heard = Arc::clone(&heard);
		strip(&[80.0, 80.0, 80.0], Some(ScrollOffset::new(offset, 0.0))).on(
			NativeEventSlot::Scroll,
			move |event| {
				if let NativeEvent::Scroll { offset_x, .. } = event {
					heard.lock().unwrap().push(*offset_x);
				}

				EventOutcome::Handled
			},
		)
	};

	let mut surface = mount(&build(50.0));
	assert_eq!(sent_offsets(&mut surface).last(), Some(&90.0));
	surface.set_root(&build(120.0));
	assert_eq!(sent_offsets(&mut surface), [20.0]);

	scroll_to(&surface, 140.0);
	scroll_to(&surface, 40.0);
	assert_eq!(*heard.lock().unwrap(), [0.0, 100.0]);
}

#[test]
fn a_grid_places_its_columns_from_the_right() {
	let mut surface = mount(
		&View()
			.direction(Direction::Rtl)
			.class("grid grid-cols-[60px_100px_140px] w-[300px]")
			.children([
				View().class("h-[10px]"),
				View().class("h-[10px] col-span-2"),
				View().class("h-[10px]"),
			]),
	);
	assert_eq!(lefts(&surface), [240.0, 0.0, 240.0]);

	surface.set_root(
		&View()
			.direction(Direction::Rtl)
			.class("grid grid-cols-3 gap-x-[30px] w-[300px]")
			.child(View().class("h-[10px] col-start-3")),
	);
	assert_eq!(lefts(&surface), [0.0]);

	// Checked against Chromium: the tracks centre as a group, a margin stays
	// on its own side, and `justify-self: end` is the left.
	surface.set_root(
		&View()
			.direction(Direction::Rtl)
			.class("grid grid-cols-[60px_80px] gap-x-[10px] justify-center w-[300px] pr-[20px]")
			.children([
				View().class("h-[10px] w-[20px] justify-self-end"),
				View().class("h-[10px] ml-[5px]"),
			]),
	);
	assert_eq!(lefts(&surface), [155.0, 70.0]);
}
