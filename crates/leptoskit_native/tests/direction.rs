//! Writing direction: how it passes down the tree, and what mirrors with it.

// Frames are exact floats produced by the same arithmetic the engine runs.
#![allow(clippy::float_cmp)]

use leptoskit_native::CornerRadii;
use leptoskit_native::Element;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeSurface;
use leptoskit_native::SourcePatch;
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
