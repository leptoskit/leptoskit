//! What an Apple accessibility tree says that a person looking at the screen
//! would not: keyboard keys, scroll bar stand-ins, whatever lies behind a
//! sheet, and switches whose frame is wider than the part that toggles.

use std::collections::HashMap;
use std::collections::HashSet;
use std::ops::Range;

use roxmltree::Node;
use roxmltree::NodeId;

use super::snapshot::Bounds;
use super::snapshot::apple_bounds;

/// How far above a control the row it is in is looked for.
const MAX_ROW_DEPTH: usize = 8;

/// Elements a row is only the frame of.
const TAKES_INPUT: [&str; 10] = [
	"Button",
	"DatePicker",
	"Link",
	"Picker",
	"SearchField",
	"SecureTextField",
	"Slider",
	"Switch",
	"TextField",
	"TextView",
];

/// How far apart the keyboard and the bar on top of it can be.
const MAX_BAR_GAP: i64 = 24;

/// The most elements that are compared with each other for overlaps.
const MAX_OVERLAP_CHECKS: usize = 800;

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
	/// The elements around the keys and those of the bar on top of them, by
	/// where the tree has them.
	keyboard_view: Range<usize>,
	keyboard_bar: Range<usize>,
	/// The part of the screen that shows an element inside something that
	/// scrolls.
	windows: HashMap<NodeId, Bounds>,
	/// Where web pages are.
	pages: Vec<Bounds>,
	/// Whether elements lie over each other, without word of which can be seen.
	overlapping: bool,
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

/// Whether this is a `<select>` on a web page. Safari tells only that it has a
/// name and a value.
pub(super) fn is_web_select(node: Node<'_, '_>) -> bool {
	let says = |name: &str| node.attribute(name).is_some_and(|value| !value.is_empty());

	kind(node) == "Other"
		&& says("label")
		&& says("value")
		&& node.attribute("traits") == Some("")
		&& is_on_web_page(node)
}

/// `XCUITest` adds an element for each scroll bar, named after its position.
fn is_scroll_bar(node: Node<'_, '_>) -> bool {
	node.attribute("label").is_some_and(|label| {
		(label.starts_with("Vertical scroll bar, ") || label.starts_with("Horizontal scroll bar, "))
			&& (label.ends_with(" page") || label.ends_with(" pages"))
	})
}

fn is_scroller(node: Node<'_, '_>) -> bool {
	matches!(kind(node), "ScrollView" | "Table" | "CollectionView")
}

fn is_on_web_page(node: Node<'_, '_>) -> bool {
	node.ancestors()
		.any(|outer| outer.is_element() && kind(outer) == "WebView")
}

fn elements<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
	node.children().filter(Node::is_element)
}

pub(super) fn contains(outer: Bounds, inner: Bounds) -> bool {
	let (x, y) = inner.center();
	(outer.x1..outer.x2).contains(&x) && (outer.y1..outer.y2).contains(&y)
}

/// The elements around those that can be seen.
fn holding_visible(root: Node<'_, '_>) -> HashSet<NodeId> {
	let mut holding = HashSet::new();

	for node in root
		.descendants()
		.filter(|node| node.attribute("visible") == Some("true"))
	{
		for around in node.ancestors().skip(1) {
			if !holding.insert(around.id()) {
				break;
			}
		}
	}

	holding
}

impl Layout {
	pub(super) fn read(root: Node<'_, '_>) -> Self {
		let mut layout = Self::default();
		let mut keyboard: Option<Bounds> = None;
		// Asking for this takes the driver longer, so most trees come without.
		let tells_visible = root
			.descendants()
			.any(|node| node.attribute("visible").is_some());
		let mut input_view: Option<(Node<'_, '_>, Bounds)> = None;
		let mut bottom: Option<i64> = None;
		let holding = holding_visible(root);
		layout.read_windows(root);

		for node in root.descendants().filter(Node::is_element) {
			match kind(node) {
				"Keyboard" => {
					keyboard = apple_bounds(node).filter(|bounds| !bounds.is_empty());
				}
				"Key" => {
					layout.hidden.insert(node.id());
				}
				"WebView" => layout.pages.extend(apple_bounds(node)),
				"Switch" => layout.read_switch(node),
				"Button" => layout.read_button(node),
				"Cell" => layout.read_cell(node),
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
					bottom = bottom.max(apple_bounds(node).map(|bounds| bounds.y2));
					layout.read_layers(&elements(node).collect::<Vec<_>>(), false);
				}
				_ if node.attribute("name") == Some("inputView") => {
					input_view = apple_bounds(node)
						.filter(|bounds| !bounds.is_empty())
						.map(|bounds| (node, bounds));
				}
				_ => {}
			}

			let other_key =
				has_trait(node, "KeyboardKey") && node.attribute("name") != Some("Return");

			if other_key || is_scroll_bar(node) {
				layout.hidden.insert(node.id());
			}
		}

		// One that waits below the screen, as it does with a hardware keyboard
		// and before it slides in, covers nothing.
		let keyboard = keyboard.filter(|keys| bottom.is_none_or(|bottom| keys.y1 < bottom));

		// The input view adds the bar above the keys. It is there without a
		// keyboard too, empty or off the screen, and for a moment after typing
		// it is as large as the screen.
		layout.keyboard = keyboard.map(|keys| match input_view {
			Some((node, view))
				if view.y1 < keys.y2
					&& view.y2 > keys.y1
					&& keys.y1 - view.y1 <= keys.y2 - keys.y1 =>
			{
				layout.keyboard_view = node.range();
				Bounds {
					x1: keys.x1.min(view.x1),
					y1: keys.y1.min(view.y1),
					x2: keys.x2.max(view.x2),
					y2: keys.y2.max(view.y2),
				}
			}
			_ => keys,
		});

		for node in root
			.descendants()
			.filter(|node| node.attribute("visible") == Some("false"))
		{
			// What holds something visible tells what that belongs to, though
			// its own middle may be off the screen.
			if !holding.contains(&node.id())
				&& !layout.is_further_on(node, &holding)
				&& !layout.is_behind_keyboard(node, &holding)
			{
				layout.skipped.insert(node.id());
			}
		}

		layout.read_keyboard_bar(root);
		layout.overlapping = !tells_visible && layout.overlaps(root);
		layout
	}

	/// A screen of which only the keyboard's place is known.
	pub(super) fn with_keyboard(keyboard: Option<Bounds>) -> Self {
		Self {
			keyboard,
			..Self::default()
		}
	}

	/// Notes where on the screen the content of each scroll view shows. What
	/// is beyond, a tab bar covers or nothing draws.
	fn read_windows(&mut self, root: Node<'_, '_>) {
		for node in root.descendants().filter(Node::is_element) {
			let Some(around) = node.parent_element() else {
				continue;
			};
			let outer = self.window(around);
			// Frames on a web page don't move with its scrolling.
			let own = Some(around)
				.filter(|around| is_scroller(*around) && !is_on_web_page(*around))
				.and_then(apple_bounds);
			let window = match (outer, own) {
				(Some(outer), Some(own)) => outer.overlap(own).or(Some(outer)),
				(outer, own) => outer.or(own).filter(|window| !window.is_empty()),
			};

			if let Some(window) = window {
				self.windows.insert(node.id(), window);
			}
		}
	}

	/// The part of the screen that an element can show in, when that isn't all
	/// of it.
	pub(super) fn window(&self, node: Node<'_, '_>) -> Option<Bounds> {
		self.windows.get(&node.id()).copied()
	}

	/// Whether an element can't be seen because the page around it, of which
	/// something can be, has to be scrolled first.
	fn is_further_on(&self, node: Node<'_, '_>, holding: &HashSet<NodeId>) -> bool {
		let (Some(window), Some(bounds)) = (self.window(node), apple_bounds(node)) else {
			return false;
		};

		!bounds.is_empty()
			&& bounds.overlap(window).is_none()
			&& node
				.ancestors()
				.skip(1)
				.find(|outer| outer.is_element() && is_scroller(*outer))
				.is_some_and(|scroller| holding.contains(&scroller.id()))
	}

	/// Whether an element can't be seen because the keyboard is over it, and not
	/// because its whole page is behind another.
	fn is_behind_keyboard(&self, node: Node<'_, '_>, holding: &HashSet<NodeId>) -> bool {
		apple_bounds(node).is_some_and(|bounds| self.under_keyboard(node, bounds))
			&& node
				.ancestors()
				.skip(1)
				.find(|outer| outer.is_element() && is_scroller(*outer))
				.is_some_and(|scroller| holding.contains(&scroller.id()))
	}

	/// Counts the bar with "Done" on it as a part of the keyboard. `XCUITest`
	/// says its buttons can't be seen, but they can be touched. A page has bars
	/// of its own, some of them as large as the screen.
	fn read_keyboard_bar(&mut self, root: Node<'_, '_>) {
		let Some(keyboard) = self.keyboard else {
			return;
		};

		let bar = root
			.descendants()
			.filter(|node| node.is_element() && kind(*node) == "Toolbar")
			.filter_map(|node| Some((node, apple_bounds(node)?)))
			.find(|(_, bounds)| {
				bounds.y1 < keyboard.y1
					&& bounds.y2 > bounds.y1
					&& bounds.y2 - bounds.y1 <= keyboard.y2 - keyboard.y1
					&& (keyboard.y1 - bounds.y2).abs() <= MAX_BAR_GAP
			});

		if let Some((bar, bounds)) = bar {
			for node in bar.descendants() {
				self.skipped.remove(&node.id());
			}

			self.keyboard_bar = bar.range();
			self.keyboard = Some(Bounds {
				y1: bounds.y1,
				..keyboard
			});
		}
	}

	/// Whether two elements that a person would read or touch are in the same
	/// place, as when a welcome page covers the app. A system alert is left
	/// out: it is always on top, and asking what is visible can stall there.
	fn overlaps(&self, root: Node<'_, '_>) -> bool {
		let mut placed: Vec<(Node<'_, '_>, Bounds)> = Vec::new();

		for node in root.descendants().filter(Node::is_element) {
			if node.attribute("bundleId") == Some("com.apple.springboard") {
				return false;
			}

			let told = TAKES_INPUT.contains(&kind(node)) || kind(node) == "StaticText";
			let bounds = apple_bounds(node)
				.and_then(|bounds| match self.window(node) {
					Some(window) => bounds.overlap(window),
					None => Some(bounds),
				})
				.filter(|bounds| !bounds.is_empty());

			if let Some(bounds) = bounds
				&& told && ["label", "placeholderValue"]
				.into_iter()
				.any(|name| node.attribute(name).is_some_and(|value| !value.is_empty()))
				&& !self.is_hidden(node)
				&& !self.is_skipped(node)
				&& !self.under_keyboard(node, bounds)
			{
				placed.push((node, bounds));
			}
		}

		placed.truncate(MAX_OVERLAP_CHECKS);
		placed.iter().enumerate().any(|(index, (below, under))| {
			let inside = below.range();
			placed[index + 1..]
				.iter()
				.filter(|(above, _)| !inside.contains(&above.range().start))
				.any(|(above, over)| {
					(contains(*over, *under) || contains(*under, *over))
						&& above.attribute("label") != below.attribute("label")
				})
		})
	}

	/// Where on the screen web pages are.
	pub(super) fn pages(&self) -> &[Bounds] {
		&self.pages
	}

	pub(super) fn is_overlapping(&self) -> bool {
		self.overlapping
	}

	/// A row without a name of its own only holds the controls in it. One
	/// with nothing in it either is a gap between groups.
	fn read_cell(&mut self, cell: Node<'_, '_>) {
		let named = |node: Node<'_, '_>| {
			["label", "name", "value"]
				.into_iter()
				.any(|name| node.attribute(name).is_some_and(|value| !value.is_empty()))
		};

		if cell
			.attribute("label")
			.is_some_and(|label| !label.is_empty())
		{
			return;
		}

		let mut inside = cell.descendants().filter(Node::is_element).skip(1);

		if inside.clone().any(|node| TAKES_INPUT.contains(&kind(node))) {
			self.skipped.insert(cell.id());
		} else if !named(cell) && !inside.any(named) {
			self.hidden.insert(cell.id());
		}
	}

	/// A list row and the button that fills it are one control, which is
	/// touched on the button. The arrow at a row's end is only a picture.
	fn read_button(&mut self, button: Node<'_, '_>) {
		let Some(label) = button.attribute("label").filter(|label| !label.is_empty()) else {
			return;
		};

		if label == "chevron" && button.attribute("enabled") == Some("false") {
			self.hidden.insert(button.id());
			return;
		}

		let row = button
			.ancestors()
			.skip(1)
			.filter(Node::is_element)
			.take(MAX_ROW_DEPTH)
			.find(|ancestor| matches!(kind(*ancestor), "Cell" | "Switch"));

		if let Some(row) = row.filter(|row| row.attribute("label") == Some(label)) {
			if kind(row) == "Cell"
				&& let Some(bounds) = apple_bounds(button).filter(|bounds| !bounds.is_empty())
			{
				self.touch.entry(row.id()).or_insert(bounds);
			}
			self.skipped.insert(button.id());
		}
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
			.take(MAX_ROW_DEPTH)
		{
			match kind(ancestor) {
				"Switch" => {
					if let Some(bounds) = apple_bounds(switch).filter(|bounds| !bounds.is_empty()) {
						self.touch.insert(ancestor.id(), bounds);
						self.hidden.insert(switch.id());
					}
				}
				"Cell" => {
					let name = ancestor.attribute("label").filter(|name| !name.is_empty());
					if name.is_none() || name == label {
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
				.flat_map(Node::descendants)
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
		self.keyboard
			.is_some_and(|keyboard| contains(keyboard, bounds))
			&& !has_trait(node, "KeyboardKey")
			&& !self.keyboard_view.contains(&node.range().start)
			&& !self.keyboard_bar.contains(&node.range().start)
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
			.flat_map(Node::descendants)
			.any(|node| node.is_element() && kind(node) == "NavigationBar")
	};

	// Two navigation bars mean two pages; side by side, neither covers the
	// other's elements.
	if sheets && bar.is_some() && bar_behind() {
		return apple_bounds(layer);
	}

	None
}

#[cfg(test)]
mod tests {
	use super::super::scroll::Direction;
	use super::super::snapshot::Bounds;
	use super::super::snapshot::SnapshotOptions;
	use super::super::snapshot::SnapshotResult;
	use super::super::snapshot::render_snapshot;

	/// One element: its type, its frame, more attributes, and what is in it.
	fn element(kind: &str, frame: [i64; 4], attributes: &str, inside: &str) -> String {
		let [x, y, width, height] = frame;
		format!(
			r#"<XCUIElementType{kind} type="XCUIElementType{kind}" enabled="true" x="{x}" y="{y}" width="{width}" height="{height}" {attributes}>{inside}</XCUIElementType{kind}>"#
		)
	}

	fn screen(inside: &str) -> SnapshotResult {
		let window = element("Window", [0, 0, 400, 800], "", inside);
		let app = element("Application", [0, 0, 400, 800], r#"label="Demo""#, &window);
		render_snapshot(
			&format!("<AppiumAUT>{app}</AppiumAUT>"),
			&SnapshotOptions::default(),
		)
		.unwrap()
	}

	fn body(screen: &SnapshotResult) -> Vec<&str> {
		screen.output.lines().skip(1).map(str::trim).collect()
	}

	#[test]
	fn a_wide_switch_is_touched_where_it_toggles() {
		let bold = r#"label="Bold Text" value="0""#;
		let inner = element("Switch", [320, 110, 60, 30], bold, "");
		let words = element("Button", [20, 110, 200, 30], r#"label="Bold Text""#, "");
		let outer = element("Switch", [0, 100, 400, 50], bold, &(words + &inner));
		let row = element("Cell", [0, 100, 400, 50], r#"name="BOLD""#, &outer);
		let screen = screen(&row);
		assert_eq!(body(&screen), [r#"@e1 switch "Bold Text""#]);
		assert_eq!(screen.refs["e1"].bounds.center(), (350, 125));
	}

	#[test]
	fn a_row_and_its_button_are_one_element_without_its_arrow() {
		let motion = r#"label="Motion""#;
		let button = element("Button", [20, 110, 100, 30], motion, "");
		let arrow = r#"<XCUIElementTypeButton type="XCUIElementTypeButton" label="chevron" enabled="false" x="370" y="110" width="10" height="30"/>"#;
		let row = element("Cell", [0, 100, 400, 50], motion, &(button + arrow));
		let screen = screen(&row);
		assert!(!screen.overlapping);
		assert_eq!(body(&screen), [r#"@e1 cell "Motion""#]);
		assert_eq!(screen.refs["e1"].bounds.center(), (70, 125));
	}

	#[test]
	fn a_page_over_another_asks_what_can_be_seen() {
		let page = |visible: &str| {
			let more = element(
				"Button",
				[300, 740, 80, 40],
				&format!(r#"label="New" {visible}"#),
				"",
			);
			let next = element("Button", [20, 730, 360, 60], r#"label="Continue""#, "");
			let title = element("StaticText", [20, 100, 360, 60], r#"label="Welcome""#, "");
			let app = element("Other", [0, 0, 400, 800], "", &more);
			let welcome = element("ScrollView", [0, 40, 400, 760], "", &(title + &next));
			screen(&(app + &welcome))
		};
		let guess = page("");
		assert!(guess.overlapping);
		assert!(guess.output.contains(r#"button "New""#));
		let told = page(r#"visible="false""#);
		assert!(!told.overlapping);
		assert!(!told.output.contains(r#"button "New""#));
		assert!(told.output.contains(r#"button "Continue""#));
	}

	#[test]
	fn a_row_without_a_name_gives_way_to_what_is_in_it() {
		let name = element(
			"TextField",
			[20, 110, 300, 30],
			r#"placeholderValue="Name""#,
			"",
		);
		let field = element("Cell", [0, 100, 400, 50], "", &name);
		let gap = element("Cell", [0, 150, 400, 30], "", "");
		let words = element("StaticText", [20, 190, 300, 30], r#"label="Ringtone""#, "");
		let words = element("Cell", [0, 180, 400, 50], "", &words);
		assert_eq!(
			body(&screen(&(field + &gap + &words))),
			[r#"@e1 textfield "Name""#, r#"@e2 cell "Ringtone""#]
		);
	}

	#[test]
	fn a_row_with_another_button_keeps_both() {
		let info = element("Button", [340, 110, 30, 30], r#"label="More Info""#, "");
		let row = element("Cell", [0, 100, 400, 50], r#"label="Home Network""#, &info);
		assert_eq!(
			body(&screen(&row)),
			[r#"@e1 cell "Home Network""#, r#"@e2 button "More Info""#]
		);
	}

	#[test]
	fn a_sheet_hides_the_page_behind_it() {
		let behind = element("Button", [20, 300, 100, 40], r#"label="Lists""#, "");
		let above = element("Button", [20, 20, 100, 40], r#"label="Help""#, "");
		let page = element("Other", [0, 0, 400, 800], "", &(behind + &above));
		let grabber = element("Button", [180, 82, 40, 10], r#"name="SheetGrabber""#, "");
		let save = element("Button", [300, 100, 80, 40], r#"label="Save""#, "");
		let sheet = element("Other", [0, 80, 400, 720], "", &(grabber + &save));
		let layer = element("Other", [0, 0, 400, 800], "", &sheet);
		let shown = screen(&(page + &layer));
		let printed = body(&shown).join("\n");
		assert!(
			printed.contains("Save") && printed.contains("Help"),
			"{printed}"
		);
		assert!(!printed.contains("Lists"), "{printed}");
	}

	#[test]
	fn the_keyboard_is_one_line_and_marks_what_it_covers() {
		let field = element("TextField", [20, 100, 300, 40], r#"label="Name""#, "");
		let terms = element(
			"Switch",
			[300, 600, 60, 30],
			r#"label="Terms" value="0""#,
			"",
		);
		let key = element("Key", [0, 500, 40, 40], r#"label="q""#, "");
		let go = element(
			"Button",
			[300, 740, 90, 40],
			r#"name="Return" label="return" traits="KeyboardKey""#,
			"",
		);
		let keyboard = element("Keyboard", [0, 500, 400, 300], "", &(key + &go));
		let screen = screen(&(field + &terms + &keyboard));
		assert_eq!(
			body(&screen),
			[
				r#"@e1 textfield "Name""#,
				r#"@e2 switch "Terms" under-keyboard"#,
				r#"@e3 button "return" id=Return"#,
				"… the keyboard is open and covers the screen from y=500; just act on what is \
				 under it, which uncovers it first",
			]
		);
		assert_eq!(screen.keyboard.unwrap().y1, 500);
	}

	#[test]
	fn an_input_view_as_large_as_the_screen_covers_nothing() {
		let keys = element("Keyboard", [0, 590, 402, 226], "", "");
		let done = element("Button", [340, 80, 40, 36], r#"label="Done""#, "");
		let covered_from = |view: [i64; 4]| {
			let view = element("Other", view, r#"name="inputView""#, "");
			screen(&(done.clone() + &view + &keys)).keyboard.unwrap().y1
		};

		assert_eq!(covered_from([0, 573, 402, 301]), 573);
		assert_eq!(covered_from([0, 0, 402, 874]), 590);
	}

	#[test]
	fn a_keyboard_below_the_screen_covers_nothing() {
		let done = element("Button", [340, 80, 40, 36], r#"label="Done""#, "");
		let bar = element("Toolbar", [0, 0, 400, 800], r#"label="Toolbar""#, "");
		let phone = element("Button", [20, 565, 360, 50], r#"label="add phone""#, "");
		let screen_with = |keys: [i64; 4]| {
			let keys = element("Keyboard", keys, "", "");
			screen(&(done.clone() + &bar + &phone + &keys))
		};

		let waiting = screen_with([0, 817, 400, 226]);
		assert!(waiting.keyboard.is_none());
		assert_eq!(
			body(&waiting),
			[r#"@e1 button "Done""#, r#"@e2 button "add phone""#]
		);

		// Nor is a bar as large as the page a part of the keyboard.
		let open = screen_with([0, 574, 400, 226]);
		assert_eq!(open.keyboard.unwrap().y1, 574);
		assert_eq!(
			body(&open)[..2],
			[
				r#"@e1 button "Done""#,
				r#"@e2 button "add phone" under-keyboard"#
			]
		);
	}

	#[test]
	fn what_the_keyboard_hides_is_still_on_the_page() {
		let row = |name: &str, y: i64, visible: bool| {
			element(
				"Button",
				[20, y, 360, 40],
				&format!(r#"label="{name}" visible="{visible}""#),
				"",
			)
		};
		let list = |inside: &str, visible: bool| {
			element(
				"Table",
				[0, 60, 400, 740],
				&format!(r#"visible="{visible}""#),
				inside,
			)
		};
		let behind = list(&(row("Kate", 200, false) + &row("Sam", 600, false)), false);
		let front = list(
			&(row("Company", 200, true) + &row("Phone", 600, false)),
			true,
		);
		let keys = element("Keyboard", [0, 500, 400, 300], r#"visible="true""#, "");
		let shown = screen(&(behind + &front + &keys));
		let names: Vec<&str> = body(&shown)
			.into_iter()
			.filter(|line| line.contains("button"))
			.collect();
		assert_eq!(
			names,
			[
				r#"@e2 button "Company""#,
				r#"@e3 button "Phone" under-keyboard"#
			]
		);
	}

	#[test]
	fn the_bar_on_the_keyboard_covers_and_can_be_touched() {
		let email = element("TextField", [20, 150, 300, 40], r#"label="Email""#, "");
		let done = element(
			"Button",
			[340, 160, 40, 36],
			r#"label="Done" visible="false""#,
			"",
		);
		let bar = element("Toolbar", [0, 156, 400, 48], r#"label="Toolbar""#, &done);
		let keyboard = element("Keyboard", [0, 212, 400, 300], "", "");
		let screen = screen(&(email + &bar + &keyboard));
		let lines = body(&screen);
		assert!(
			lines.contains(&r#"@e1 textfield "Email" under-keyboard"#),
			"{lines:?}"
		);
		assert!(
			lines.iter().any(|line| line.ends_with(r#"button "Done""#)),
			"{lines:?}"
		);
		assert_eq!(screen.keyboard.unwrap().y1, 156);
	}

	#[test]
	fn a_button_is_under_the_name_of_its_card_when_that_is_scrolled_away() {
		let card = |name: &str, y: i64, visible: bool| {
			let title = element(
				"StaticText",
				[10, y, 80, 20],
				&format!(r#"label="{name}" visible="{visible}" traits="Header, StaticText""#),
				"",
			);
			let heading = element(
				"Other",
				[10, y, 300, 20],
				&format!(r#"label="{name}" value="2" visible="{visible}" traits="Header""#),
				&title,
			);
			let choose = element(
				"Button",
				[10, y + 60, 80, 40],
				r#"label="Choose" visible="true""#,
				"",
			);
			element(
				"Other",
				[10, y, 300, 100],
				&format!(r#"label="{name}, article" visible="{visible}""#),
				&format!("{heading}{choose}"),
			)
		};

		let shown = screen(&format!(
			"{}{}",
			card("Sketch", -50, false),
			card("Studio", 60, true)
		));

		let lines: Vec<&str> = shown.output.lines().skip(1).take(5).collect();
		assert_eq!(
			lines,
			[
				"view \"Sketch, article\"",
				"  @e1 button \"Choose\"",
				"view \"Studio, article\"",
				"  heading \"Studio\"",
				"  @e2 button \"Choose\"",
			]
		);
	}

	#[test]
	fn what_a_scroll_view_does_not_show_is_further_on() {
		let page = |visible: [&str; 2]| {
			let [seen, unseen] = visible;
			let name = element(
				"TextField",
				[20, 640, 360, 80],
				&format!(r#"label="Name" {seen}"#),
				"",
			);
			let notes = element(
				"TextField",
				[20, 730, 360, 40],
				&format!(r#"label="Notes" {unseen}"#),
				"",
			);
			let send = element(
				"Button",
				[20, 900, 360, 40],
				&format!(r#"label="Send" {unseen}"#),
				"",
			);
			let form = element("Other", [0, 60, 400, 1000], seen, &(name + &notes + &send));
			let form = element("ScrollView", [0, 60, 400, 640], seen, &form);
			let tab = element(
				"Button",
				[0, 700, 400, 60],
				&format!(r#"label="Home" {seen}"#),
				"",
			);
			screen(&(form + &element("TabBar", [0, 700, 400, 60], "", &tab)))
		};

		for told in [["", ""], [r#"visible="true""#, r#"visible="false""#]] {
			let shown = page(told);
			assert!(!shown.overlapping);
			assert_eq!(
				body(&shown),
				[
					"@e1 scroll scrollable",
					r#"@e2 textfield "Name""#,
					r#"@e3 button "Home""#,
					r#"… below the screen, scroll down to reach: "Notes", "Send""#,
				]
			);
			// The part of it above the tab bar is what can be touched.
			assert_eq!(shown.refs["e2"].bounds.center(), (200, 670));
		}
	}

	#[test]
	fn a_long_web_page_stays_when_its_first_screen_is_scrolled_away() {
		let row = |name: &str, y: i64| {
			element(
				"StaticText",
				[16, y, 200, 40],
				&format!(r#"label="{name}""#),
				"",
			)
		};
		let people = element(
			"Other",
			[0, -933, 402, 3934],
			r#"label="People""#,
			&[row("Ana", -815), row("Bo", 100), row("Zara", 2845)].concat(),
		);
		let seen = screen(&element("Other", [0, -933, 402, 874], "", &people));
		assert!(
			seen.output.contains(r#"text "Bo""#) && !seen.output.contains(r#"text "Ana""#),
			"{}",
			seen.output
		);
		assert!(seen.beside.iter().any(|(way, entry)| {
			*way == Direction::Down && entry.label.as_deref() == Some("Zara")
		}));
	}

	#[test]
	fn a_web_pages_drop_down_takes_input() {
		let plan = r#"label="Plan" value="Solo" traits="""#;
		let heading = r#"label="Sign up" value="1" traits="Header""#;
		let page = element("Other", [16, 300, 300, 33], plan, "")
			+ &element("Other", [16, 100, 300, 50], heading, "");
		let web = element("WebView", [0, 60, 400, 700], "", &page);
		let shown = screen(&web);
		assert!(
			body(&shown).contains(&r#"@e1 select "Plan" value="Solo""#),
			"{:?}",
			body(&shown)
		);
		let place = Bounds {
			x1: 0,
			y1: 60,
			x2: 400,
			y2: 760,
		};
		assert_eq!(shown.pages, [place]);
		// Elsewhere it is only a view that says something.
		let outside = screen(&element("Other", [16, 300, 300, 33], plan, ""));
		assert!(outside.refs.is_empty());
		assert!(outside.pages.is_empty());
	}
}
