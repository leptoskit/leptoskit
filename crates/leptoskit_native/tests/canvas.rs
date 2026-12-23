//! The `Canvas` element: a leaf that names a host-owned 2D GPU canvas and must
//! say what it shows or mark itself decorative.

use leptoskit_canvas::CanvasId;
use leptoskit_native::ControlTreeError;
use leptoskit_native::NativeKind;
use leptoskit_native::Role;
use leptoskit_native::components::Canvas;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
#[cfg(feature = "serde")]
use leptoskit_native::wire;

#[test]
fn a_canvas_names_its_id_and_needs_a_label_or_hidden() {
	let canvas = Canvas(CanvasId(4)).aria_label("Sales trend chart");
	assert_eq!(canvas.kind, NativeKind::Canvas);
	assert_eq!(canvas.props.canvas, Some(4));
	canvas.validate().unwrap();

	Canvas(CanvasId(4)).aria_hidden(true).validate().unwrap();
	View()
		.child(
			Canvas(CanvasId(1))
				.aria_label("Histogram")
				.class("w-full h-96"),
		)
		.validate()
		.unwrap();
}

#[test]
fn a_canvas_without_a_label_is_refused() {
	assert_eq!(
		Canvas(CanvasId(4)).validate(),
		Err(ControlTreeError::InvalidCanvas)
	);
	assert_eq!(
		Canvas(CanvasId(4)).aria_label("  ").validate(),
		Err(ControlTreeError::InvalidCanvas)
	);
	assert!(
		ControlTreeError::InvalidCanvas
			.to_string()
			.contains("Canvas")
	);
}

#[test]
fn canvas_prop_and_kind_must_match_and_it_is_a_leaf() {
	let mut view = View();
	view.props.canvas = Some(1);
	assert_eq!(view.validate(), Err(ControlTreeError::InvalidCanvas));

	let tag = Canvas::builder().aria_hidden(true);
	assert_eq!(tag.validate(), Err(ControlTreeError::InvalidCanvas));

	let with_id = Canvas::builder().canvas_id(CanvasId(7)).aria_hidden(true);
	assert_eq!(with_id.props.canvas, Some(7));
	with_id.validate().unwrap();

	let parent = Canvas(CanvasId(1)).aria_hidden(true).child(Text("no"));
	assert_eq!(
		parent.validate(),
		Err(ControlTreeError::Children {
			kind: NativeKind::Canvas
		})
	);
}

#[test]
fn canvas_wire_name_role_and_abi_code() {
	assert_eq!(Role::implicit(NativeKind::Canvas), Some(Role::Img));
	assert_eq!(NativeKind::Canvas.wire_name(), "canvas");
	#[cfg(feature = "serde")]
	{
		assert_eq!(wire::kind_code(NativeKind::Canvas), Some(33));
		assert_eq!(wire::KINDS[33], NativeKind::Canvas);
	}
}
