//! What an Apple accessibility tree says that a person looking at the screen
//! would not: keyboard keys, scroll bar stand-ins, whatever lies behind a
//! sheet, and switches whose frame is wider than the part that toggles.

use std::collections::HashMap;
use std::collections::HashSet;

use roxmltree::Node;
use roxmltree::NodeId;

use super::snapshot::Bounds;
use super::snapshot::apple_bounds;

/// How far above a switch its cell or its outer switch is looked for.
const MAX_SWITCH_ANCESTORS: usize = 8;

/// One Apple screen's layout, read in a single pass before it is printed.
#[derive(Debug, Default)]
pub(super) struct Layout {
	/// Elements left out with everything inside them.
	hidden: HashSet<NodeId>,
	/// Elements left out while their children are still read.
	skipped: HashSet<NodeId>,
	/// Where to touch an element, when that isn't the middle of its frame.
	touch: HashMap<NodeId, Bounds>,
	/// The part of the screen under the on-screen keyboard.
	keyboard: Option<Bounds>,
}

fn kind<'a>(node: Node<'a, '_>) -> &'a str {
	let kind = node
		.attribute("type")
		.filter(|value| !value.is_empty())
		.unwrap_or_else(|| node.tag_name().name());
	kind.strip_prefix("XCUIElementType").unwrap_or(kind)
}

/// Whether the element has this accessibility trait, as `XCUITest` names it.
pub(super) fn has_trait(node: Node<'_, '_>, name: &str) -> bool {
	node.attribute("traits")
		.is_some_and(|traits| traits.split(',').any(|one| one.trim() == name))
}

/// `XCUITest` adds an element for each scroll bar, named after its position.
fn is_scroll_bar(node: Node<'_, '_>) -> bool {
	node.attribute("label").is_some_and(|label| {
		(label.starts_with("Vertical scroll bar, ") || label.starts_with("Horizontal scroll bar, "))
			&& (label.ends_with(" page") || label.ends_with(" pages"))
	})
}

fn elements<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
	node.children().filter(Node::is_element)
}

fn contains(outer: Bounds, inner: Bounds) -> bool {
	let (x, y) = inner.center();
	(outer.x1..outer.x2).contains(&x) && (outer.y1..outer.y2).contains(&y)
}

impl Layout {
	pub(super) fn read(root: Node<'_, '_>) -> Self {
		let mut layout = Self::default();
		let mut keyboard: Option<Bounds> = None;
		let mut input_view: Option<Bounds> = None;

		for node in root.descendants().filter(Node::is_element) {
			match kind(node) {
				"Keyboard" => {
					keyboard = apple_bounds(node).filter(|bounds| !bounds.is_empty());
				}
				"Key" => {
					layout.hidden.insert(node.id());
				}
				"Switch" => layout.read_switch(node),
				"Window" => {
					let mut layers = node;
					while let (Some(only), true) =
						(elements(layers).next(), elements(layers).nth(1).is_none())
					{
						layers = only;
					}
					layout.read_layers(&elements(layers).collect::<Vec<_>>(), true);
				}
				"Application" => {
					layout.read_layers(&elements(node).collect::<Vec<_>>(), false);
				}
				_ if node.attribute("name") == Some("inputView") => {
					input_view = apple_bounds(node).filter(|bounds| !bounds.is_empty());
				}
				_ => {}
			}

			let other_key =
				has_trait(node, "KeyboardKey") && node.attribute("name") != Some("Return");

			if other_key || is_scroll_bar(node) {
				layout.hidden.insert(node.id());
			}
		}

		// The input view adds the bar above the keys. It is there without a
		// keyboard too, empty or off the screen.
		layout.keyboard = keyboard.map(|keys| match input_view {
			Some(view) if view.y1 < keys.y2 && view.y2 > keys.y1 => Bounds {
				x1: keys.x1.min(view.x1),
				y1: keys.y1.min(view.y1),
				x2: keys.x2.max(view.x2),
				y2: keys.y2.max(view.y2),
			},
			_ => keys,
		});
		layout
	}

	/// A row's switch is often two: one as wide as the row, which does nothing
	/// when its middle is touched, and the real one inside it. The cell around
	/// them repeats the name and does nothing either.
	fn read_switch(&mut self, switch: Node<'_, '_>) {
		let label = switch.attribute("label").filter(|label| !label.is_empty());

		for ancestor in switch
			.ancestors()
			.skip(1)
			.filter(Node::is_element)
			.take(MAX_SWITCH_ANCESTORS)
		{
			match kind(ancestor) {
				"Switch" => {
					if let Some(bounds) = apple_bounds(switch).filter(|bounds| !bounds.is_empty()) {
						self.touch.insert(ancestor.id(), bounds);
						self.hidden.insert(switch.id());
					}
				}
				"Cell" => {
					if label.is_some() && ancestor.attribute("label") == label {
						self.skipped.insert(ancestor.id());
					}
					return;
				}
				_ => {}
			}
		}
	}

	/// Leaves out what a later layer covers: the page behind a sheet, a full
	/// screen of its own, or an alert.
	fn read_layers(&mut self, layers: &[Node<'_, '_>], sheets: bool) {
		if layers.len() < 2 {
			return;
		}

		for (index, layer) in layers.iter().enumerate().skip(1) {
			let Some(cover) = cover(*layer, &layers[..index], sheets) else {
				continue;
			};

			for behind in layers[..index]
				.iter()
				.flat_map(|earlier| earlier.descendants())
				.filter(Node::is_element)
			{
				if apple_bounds(behind).is_some_and(|bounds| contains(cover, bounds)) {
					self.skipped.insert(behind.id());
				}
			}
		}
	}

	pub(super) fn is_hidden(&self, node: Node<'_, '_>) -> bool {
		self.hidden.contains(&node.id())
	}

	pub(super) fn is_skipped(&self, node: Node<'_, '_>) -> bool {
		self.skipped.contains(&node.id())
	}

	pub(super) fn touch(&self, node: Node<'_, '_>) -> Option<Bounds> {
		self.touch.get(&node.id()).copied()
	}

	pub(super) fn keyboard(&self) -> Option<Bounds> {
		self.keyboard
	}

	/// Whether the middle of `bounds` is under the keyboard. The keyboard's
	/// own keys are not.
	pub(super) fn under_keyboard(&self, node: Node<'_, '_>, bounds: Bounds) -> bool {
		self.keyboard.is_some_and(|keyboard| contains(keyboard, bounds))
			&& !has_trait(node, "KeyboardKey")
			&& !matches!(kind(node), "Keyboard" | "Alert" | "Sheet")
	}
}

/// The part of the screen `layer` takes from the ones before it, if it is a
/// sheet, an alert, or a page presented over another.
fn cover(layer: Node<'_, '_>, earlier: &[Node<'_, '_>], sheets: bool) -> Option<Bounds> {
	let mut bar = None;

	for node in layer.descendants().filter(Node::is_element) {
		match kind(node) {
			"Alert" => return apple_bounds(layer),
			"NavigationBar" => bar = bar.or(Some(node)),
			"Button" if sheets && node.attribute("name") == Some("SheetGrabber") => {
				return node.parent_element().and_then(apple_bounds);
			}
			_ => {}
		}
	}

	let bar_behind = || {
		earlier
			.iter()
			.flat_map(|one| one.descendants())
			.any(|node| node.is_element() && kind(node) == "NavigationBar")
	};

	// Two navigation bars mean two pages; side by side, neither covers the
	// other's elements.
	if sheets && bar.is_some() && bar_behind() {
		return apple_bounds(layer);
	}

	None
}
