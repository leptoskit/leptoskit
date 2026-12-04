//! Incremental commits: patching parts of a committed tree in place.
#![allow(clippy::float_cmp)]

use leptoskit_native::Color;
use leptoskit_native::ControlTreeError;
use leptoskit_native::Element;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::Mutation;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeSurface;
use leptoskit_native::Role;
use leptoskit_native::SourcePatch;
use leptoskit_yoga::NodeId;

fn mounted(tree: &Element) -> NativeSurface<HeadlessBackend> {
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(320.0, 240.0);
	surface.set_root(tree);
	surface.backend_mut().clear();
	surface
}

fn node(surface: &NativeSurface<HeadlessBackend>, path: &[usize]) -> NodeId {
	path.iter()
		.fold(surface.root().expect("a committed root"), |id, &index| {
			surface.children(id)[index]
		})
}

fn node_patch(node: NodeId, element: Element) -> SourcePatch {
	SourcePatch::Node { node, element }
}

fn subtree_patch(node: NodeId, element: Element) -> SourcePatch {
	SourcePatch::Subtree { node, element }
}

#[test]
fn patches_decline_without_a_tree_and_where_relationships_resolve() {
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	assert_eq!(surface.try_patch(Vec::new()), Ok(None));

	surface.set_root(&Element::view().id("screen").child(Element::text("Label")));
	assert!(surface.resolves_relationships());

	assert_eq!(
		surface.try_patch(vec![subtree_patch(
			surface.root().expect("root"),
			Element::view()
		)]),
		Ok(None)
	);
}

#[test]
fn patches_name_only_committed_nodes() {
	let mut surface =
		mounted(&Element::view().children([Element::text("one"), Element::text("two")]));
	let removed = node(&surface, &[1]);
	surface.set_root(&Element::view().child(Element::text("one")));

	assert!(!surface.children(surface.root().unwrap()).contains(&removed));
	assert_eq!(
		surface.try_patch(vec![node_patch(removed, Element::text("gone"))]),
		Ok(None)
	);
}

#[test]
fn a_node_patch_updates_one_node_and_ignores_its_children() {
	let mut surface =
		mounted(&Element::view().children([Element::text("Count: 0"), Element::text("Footer")]));
	let counter = node(&surface, &[0]);
	let footer = node(&surface, &[1]);

	assert_eq!(
		surface.try_patch(vec![node_patch(
			counter,
			Element::text("Count: 1").child(Element::text("ignored").class("font-bold")),
		)]),
		Ok(Some(vec![counter]))
	);
	assert_eq!(surface.props(counter).text.as_deref(), Some("Count: 1"));
	assert_eq!(surface.children(counter), [] as [NodeId; 0]);
	assert_eq!(surface.children(surface.root().unwrap()), [counter, footer]);
	assert_eq!(
		surface.backend().log(),
		[Mutation::UpdateProps {
			id: counter,
			props: Box::new(surface.props(counter).clone()),
		}]
	);
}

#[test]
fn a_kind_change_rebuilds_the_node_in_its_slot_and_keeps_its_children() {
	let mut surface = mounted(
		&Element::view().child(
			Element::view()
				.child(Element::text("Kept"))
				.child(Element::view()),
		),
	);
	let container = node(&surface, &[0]);
	let kept = node(&surface, &[0, 0]);
	let dropped = node(&surface, &[0, 1]);

	let patched = surface
		.try_patch(vec![node_patch(container, Element::button("Run"))])
		.expect("a valid patch")
		.expect("applied in place")
		.remove(0);
	assert_ne!(patched, container);
	assert_eq!(surface.kind(patched), NativeKind::Button);
	assert_eq!(surface.children(patched).len(), 2);
	assert_eq!(surface.props(patched).text.as_deref(), Some("Run"));
	assert_ne!(
		surface.children(patched),
		[kept, dropped],
		"a different kind builds fresh child widgets"
	);
	assert_eq!(
		surface.props(surface.children(patched)[0]).text.as_deref(),
		Some("Kept")
	);
	assert!(
		surface
			.backend()
			.log()
			.iter()
			.any(|mutation| matches!(mutation, Mutation::Delete { id } if *id == container))
	);
}

#[test]
fn a_subtree_patch_replaces_every_descendant() {
	let mut surface = mounted(&Element::view().child(Element::view().child(Element::text("Old"))));
	let container = node(&surface, &[0]);
	let old = node(&surface, &[0, 0]);

	let patched = surface
		.try_patch(vec![subtree_patch(
			container,
			Element::view().children([Element::text("New"), Element::text("Second")]),
		)])
		.expect("a valid patch")
		.expect("applied in place");
	assert_eq!(patched, [container]);
	assert_eq!(surface.children(container).len(), 2);
	assert_eq!(
		surface.children(container)[0],
		old,
		"a positional child keeps its slot and is updated in place"
	);
	assert_eq!(surface.props(old).text.as_deref(), Some("New"));
	assert_eq!(
		surface
			.props(surface.children(container)[1])
			.text
			.as_deref(),
		Some("Second")
	);
}

#[test]
fn nested_node_patches_apply_together_while_subtree_overlaps_decline() {
	let mut surface = mounted(&Element::view().child(Element::view().child(Element::text("Old"))));
	let container = node(&surface, &[0]);
	let text = node(&surface, &[0, 0]);

	let applied = surface
		.try_patch(vec![
			node_patch(text, Element::text("New")),
			node_patch(container, Element::view().class("p-4")),
		])
		.expect("valid patches")
		.expect("applied in place");
	assert_eq!(applied, [text, container], "in the order given");
	assert_eq!(surface.props(text).text.as_deref(), Some("New"));
	assert_eq!(surface.children(container), [text]);

	let before = surface.props(text).clone();
	assert_eq!(
		surface.try_patch(vec![
			subtree_patch(container, Element::view()),
			node_patch(text, Element::text("Ignored")),
		]),
		Ok(None)
	);
	assert_eq!(surface.props(text), &before);
}

#[test]
fn self_contained_patches_decline_when_they_declare_relationships() {
	let mut surface = mounted(&Element::view().child(Element::text("one")));
	let text = node(&surface, &[0]);

	assert_eq!(
		surface.try_patch(vec![node_patch(text, Element::text("one").id("label"))]),
		Ok(None)
	);
	assert_eq!(
		surface.try_patch(vec![node_patch(
			text,
			Element::text("one").aria_controls(["panel"])
		)]),
		Ok(None)
	);
	assert_eq!(surface.props(text).text.as_deref(), Some("one"));
	assert_eq!(surface.backend().log(), []);
}

#[test]
fn invalid_patches_are_rejected_before_anything_changes() {
	let mut surface = mounted(&Element::view().child(Element::text("one")));
	let text = node(&surface, &[0]);

	assert_eq!(
		surface.try_patch(vec![node_patch(text, Element::text_input())]),
		Err(ControlTreeError::MissingInputLabel {
			kind: NativeKind::TextInput
		})
	);
	assert_eq!(surface.kind(text), NativeKind::Text);
	assert_eq!(surface.backend().log(), []);

	let mut surface = mounted(&Element::button("Outer").child(Element::view()));
	let inner = node(&surface, &[0]);
	assert_eq!(
		surface.try_patch(vec![node_patch(
			inner,
			Element::text_input().aria_label("Name")
		)]),
		Err(ControlTreeError::InteractiveDescendant {
			container: NativeKind::Button,
			descendant: NativeKind::TextInput,
		})
	);
	assert_eq!(surface.kind(inner), NativeKind::View);
}

#[test]
fn a_role_change_rebuilds_the_node_in_its_slot() {
	let mut surface = mounted(&Element::view().child(Element::view().child(Element::text("Body"))));
	let content = node(&surface, &[0]);

	let patched = surface
		.try_patch(vec![node_patch(content, Element::view().role(Role::Main))])
		.expect("a valid patch")
		.expect("applied in place")
		.remove(0);
	assert_ne!(patched, content);
	assert_eq!(surface.kind(patched), NativeKind::View);
	assert_eq!(
		surface.props(patched).aria().role,
		Some(Role::Main),
		"the rebuilt node carries its new role"
	);
	assert_eq!(surface.children(patched).len(), 1);
	assert_eq!(
		surface.props(surface.children(patched)[0]).text.as_deref(),
		Some("Body")
	);
}

#[test]
fn a_parent_patch_resolves_inherited_props_for_its_descendants() {
	let red = Color::rgba(255, 0, 0, 255);
	let mut surface = mounted(&Element::view().child(Element::text("Body")));
	let root = surface.root().expect("root");
	let text = node(&surface, &[0]);
	assert_eq!(surface.props(text).color, None);

	assert_eq!(
		surface.try_patch(vec![node_patch(
			root,
			Element::view().color(red).child(Element::text("Body")),
		)]),
		Ok(Some(vec![root]))
	);
	assert_eq!(surface.props(text).color, Some(red));
	assert_eq!(surface.props(text).text.as_deref(), Some("Body"));
}

#[test]
fn patching_under_a_held_control_recommits_the_whole_source() {
	let mut surface = mounted(&Element::view().children([
		Element::button("Hold").class("bg-black active:bg-white"),
		Element::text("Label"),
	]));
	let button = node(&surface, &[0]);
	let label = node(&surface, &[1]);
	surface.press_in(button);
	assert_eq!(surface.pressed(), Some(button));

	let active = surface.props(button).background;
	assert_eq!(
		surface.try_patch(vec![node_patch(label, Element::text("Changed"))]),
		Ok(Some(vec![label]))
	);
	assert_eq!(surface.props(label).text.as_deref(), Some("Changed"));
	assert_eq!(surface.pressed(), Some(button));
	assert_eq!(surface.props(button).background, active);
}

#[test]
fn patching_the_root_replaces_it() {
	let mut surface = mounted(&Element::view().child(Element::text("Old")));
	let root = surface.root().expect("root");

	let patched = surface
		.try_patch(vec![subtree_patch(
			root,
			Element::scroll_view().child(Element::text("New")),
		)])
		.expect("a valid patch")
		.expect("applied in place")
		.remove(0);
	assert_ne!(patched, root);
	assert_eq!(surface.root(), Some(patched));
	assert_eq!(surface.kind(patched), NativeKind::ScrollView);
	assert_eq!(surface.children(patched).len(), 1);
	assert_eq!(
		surface.props(surface.children(patched)[0]).text.as_deref(),
		Some("New")
	);
}

#[test]
fn an_empty_patch_list_is_a_no_op() {
	let mut surface = mounted(&Element::view().child(Element::text("Unchanged")));
	assert_eq!(surface.try_patch(Vec::new()), Ok(Some(Vec::new())));
	assert_eq!(surface.backend().log(), []);
}

/// Patches apply in tree order, whatever order they come in, but each answer
/// is the node at the position of the patch in the same place in the list.
/// The wasm host pairs answers with its patches by position; answering in
/// tree order once paired a subtree's wire ids with a different widget, and
/// a Seeker stopped with "surface and wire tree diverged".
#[test]
fn patched_nodes_come_back_in_the_order_the_patches_were_given() {
	let tree = Element::view()
		.child(Element::text("label"))
		.child(Element::view().child(Element::text("old")))
		.child(Element::text("becomes a button"));
	let patches = [
		// The label's text: the same widget.
		(vec![0], false, Element::text("relabelled")),
		// The box and everything in it: a new child list.
		(
			vec![1],
			true,
			Element::view()
				.child(Element::text("new"))
				.child(Element::text("added")),
		),
		// Another kind: a new widget under a new id.
		(vec![2], false, Element::button("Go")),
	];

	for order in [
		[0, 1, 2],
		[0, 2, 1],
		[1, 0, 2],
		[1, 2, 0],
		[2, 0, 1],
		[2, 1, 0],
	] {
		let mut surface = mounted(&tree);
		let sent: Vec<SourcePatch> = order
			.iter()
			.map(|&index| {
				let (path, subtree, element) = &patches[index];
				let at = node(&surface, path);

				if *subtree {
					subtree_patch(at, element.clone())
				} else {
					node_patch(at, element.clone())
				}
			})
			.collect();

		let answered = surface
			.try_patch(sent)
			.expect("valid patches")
			.expect("applied in place");
		let expected: Vec<NodeId> = order
			.iter()
			.map(|&index| node(&surface, &patches[index].0))
			.collect();
		assert_eq!(answered, expected, "patches sent in the order {order:?}");

		let root = surface.root().expect("a committed root");
		assert_eq!(surface.children(surface.children(root)[1]).len(), 2);
		assert_eq!(surface.kind(surface.children(root)[2]), NativeKind::Button);
	}
}

fn row(key: u32, label: &str) -> Element {
	Element::view().key(key).child(Element::text(label))
}

fn touched(surface: &NativeSurface<HeadlessBackend>) -> Vec<NodeId> {
	surface
		.backend()
		.log()
		.iter()
		.filter_map(|mutation| match mutation {
			Mutation::Create { id, .. } | Mutation::UpdateProps { id, .. } => Some(*id),
			_ => None,
		})
		.collect()
}

#[test]
fn kept_children_keep_their_widgets_without_being_compared() {
	let mut surface = mounted(&Element::view().children([
		row(1, "One"),
		row(2, "Two"),
		row(3, "Three"),
		row(4, "Four"),
	]));
	let list = surface.root().expect("root");
	let [one, two, three, four] = [0, 1, 2, 3].map(|index| node(&surface, &[index]));
	let labels = [1, 2, 3].map(|index| node(&surface, &[index, 0]));

	let patched = surface
		.try_patch(vec![subtree_patch(
			list,
			Element::view().children([
				Element::kept(NativeKind::View, 2),
				Element::kept(NativeKind::View, 3),
				row(5, "Five"),
				Element::kept(NativeKind::View, 4),
			]),
		)])
		.expect("a valid patch")
		.expect("applied in place");

	assert_eq!(patched, [list]);
	let children = surface.children(list);
	assert_eq!(children.len(), 4);
	assert_eq!([children[0], children[1], children[3]], [two, three, four]);
	assert!(!children.contains(&one), "the dropped row is gone");
	assert_eq!(
		labels.map(|label| surface.props(label).text.clone()),
		[
			Some("Two".into()),
			Some("Three".into()),
			Some("Four".into())
		]
	);
	assert_eq!(
		surface.props(node(&surface, &[2, 0])).text.as_deref(),
		Some("Five")
	);

	let touched = touched(&surface);
	for kept in [two, three, four].into_iter().chain(labels) {
		assert!(
			!touched.contains(&kept),
			"a kept node is neither rebuilt nor updated"
		);
	}

	// The committed source holds the kept rows themselves, so a later patch
	// that changes them compares against what they were.
	surface.backend_mut().clear();
	assert_eq!(
		surface.try_patch(vec![node_patch(
			node(&surface, &[1, 0]),
			Element::text("Three!")
		)]),
		Ok(Some(vec![labels[1]]))
	);
	assert_eq!(surface.props(labels[1]).text.as_deref(), Some("Three!"));
	assert_eq!(surface.props(labels[0]).text.as_deref(), Some("Two"));
}

#[test]
fn a_kept_child_resolves_again_when_what_it_inherits_changes() {
	let red = Color::rgba(255, 0, 0, 255);
	let mut surface = mounted(&Element::view().children([row(1, "One"), row(2, "Two")]));
	let list = surface.root().expect("root");
	let label = node(&surface, &[1, 0]);
	assert_eq!(surface.props(label).color, None);

	assert_eq!(
		surface.try_patch(vec![subtree_patch(
			list,
			Element::view()
				.color(red)
				.children([row(1, "One"), Element::kept(NativeKind::View, 2)]),
		)]),
		Ok(Some(vec![list]))
	);
	assert_eq!(surface.props(label).color, Some(red));
	assert_eq!(surface.props(label).text.as_deref(), Some("Two"));
}

#[test]
fn a_kept_child_is_told_apart_from_a_cousin_with_its_key() {
	let mut surface = mounted(&Element::view().children([
		Element::view().key(10).child(row(1, "Kept")),
		Element::view().key(20).child(row(1, "Old")),
	]));
	let root = surface.root().expect("root");
	let kept = node(&surface, &[0, 0, 0]);
	let cousin = node(&surface, &[1, 0, 0]);

	assert_eq!(
		surface.try_patch(vec![subtree_patch(
			root,
			Element::view().children([
				Element::view()
					.key(10)
					.child(Element::kept(NativeKind::View, 1)),
				Element::view().key(20).child(row(1, "New")),
			]),
		)]),
		Ok(Some(vec![root]))
	);
	assert_eq!(surface.props(kept).text.as_deref(), Some("Kept"));
	assert_eq!(surface.props(cousin).text.as_deref(), Some("New"));
}

#[test]
fn a_stand_in_must_name_a_committed_child_of_its_kind() {
	let tree =
		Element::view().children([row(1, "One"), Element::view().key(2).child(row(3, "Three"))]);
	let mut surface = mounted(&tree);
	let list = surface.root().expect("root");

	for element in [
		// No committed child has the key.
		Element::view().child(Element::kept(NativeKind::View, 9)),
		// The committed child is of another kind.
		Element::view().child(Element::kept(NativeKind::Text, 1)),
		// A new parent holds no committed children.
		Element::view().child(
			Element::view()
				.key(7)
				.child(Element::kept(NativeKind::View, 3)),
		),
		// A parent of another kind is built anew, with its children.
		Element::view().child(
			Element::button("Two")
				.key(2)
				.child(Element::kept(NativeKind::View, 3)),
		),
	] {
		assert_eq!(
			surface.try_patch(vec![subtree_patch(list, element)]),
			Ok(None)
		);
		assert_eq!(surface.backend().log(), []);
	}
}

#[test]
fn patching_from_a_list_empties_it_and_keeps_its_capacity() {
	let mut surface =
		mounted(&Element::view().children([Element::text("Count: 0"), Element::text("Footer")]));
	let counter = node(&surface, &[0]);
	let mut patches = Vec::with_capacity(8);
	patches.push(node_patch(counter, Element::text("Count: 1")));

	assert_eq!(
		surface.try_patch_from(&mut patches),
		Ok(Some(vec![counter]))
	);
	assert!(patches.is_empty());
	assert!(patches.capacity() >= 8);
	assert_eq!(surface.props(counter).text.as_deref(), Some("Count: 1"));

	// A list the surface declines is emptied too.
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	patches.push(node_patch(counter, Element::text("Count: 2")));
	assert_eq!(surface.try_patch_from(&mut patches), Ok(None));
	assert!(patches.is_empty());
}

#[test]
fn an_element_filled_in_place_matches_one_built_by_value() {
	let text = || Element::text("Row");
	let mut filled = text();
	filled.set_key(7_i64);
	filled.try_add_class("p-2").expect("a valid class");
	filled.try_add_class("font-bold").expect("a valid class");
	let built = text().key(7_i64).class("p-2").class("font-bold");
	assert_eq!(format!("{filled:?}"), format!("{built:?}"));

	// An invalid class leaves the classes as they were.
	assert!(filled.try_add_class("md:hover:totally-unknown").is_err());
	assert_eq!(filled.classes().classes(), built.classes().classes());
}
