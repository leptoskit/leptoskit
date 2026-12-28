//! Puts what Appium's Mac driver tells about an app into the tree that a
//! snapshot prints.
//!
//! `XCTest` describes a Mac differently from an iPhone. Every closed menu is in
//! the tree with all its items, and so are scroll bars and the Touch Bar. Most
//! controls have their name in `title`, and texts have theirs in `value`.
//! Windows lie over each other, `enabled` is false on whatever takes no input,
//! and the name of a table's row is somewhere inside of it.

use std::fmt::Write as _;

use base64::Engine as _;
use roxmltree::Node;
use serde_json::Value;
use serde_json::json;

use super::ControlDriver;
use super::Error;
use super::Point;
use super::refs::plain;
use super::snapshot::Bounds;
use super::snapshot::apple_bounds;
use super::snapshot::parse_tree;
use crate::capture::CaptureError;
use crate::capture::Screenshot;
use crate::capture::keep_only;

const PREFIX: &str = "XCUIElementType";

/// How deep the tree is read. What is further down is left out, as it is from
/// every snapshot.
const MAX_DEPTH: usize = 96;

/// How high the bar of a window is on which it can be clicked to bring it to
/// the front, and how wide the steps are in which a free place is looked for.
const TITLE_BAR: i64 = 28;
const STEP: i64 = 12;

/// How far a control can be from the words in front of it, as a part of their
/// overlap: some frames touch.
const NEAR: i64 = 8;

/// The kind that the buttons at the top left of a window get here.
const WINDOW_BUTTON: &str = "WindowButton";

/// Parts of a control that a person doesn't use on their own.
const PARTS: [&str; 8] = [
	"DecrementArrow",
	"IncrementArrow",
	"Ruler",
	"RulerMarker",
	"ScrollBar",
	"Splitter",
	"TableColumn",
	"TouchBar",
];

/// One element the way a snapshot prints it.
#[derive(Debug, Clone, Default)]
struct Item {
	/// The driver's name for its kind, which the layout goes by.
	kind: String,
	/// What a snapshot calls it, where that isn't the name of its kind.
	role: Option<&'static str>,
	bounds: Bounds,
	label: Option<String>,
	value: Option<String>,
	hint: Option<String>,
	id: Option<String>,
	takes_input: bool,
	selected: bool,
	disabled: bool,
	inside: Vec<Self>,
}

/// What a snapshot calls the controls of a Mac, by the driver's name for them.
fn control(kind: &str) -> Option<&'static str> {
	Some(match kind {
		"Button" => "button",
		"CheckBox" => "checkbox",
		"ColorWell" => "colorwell",
		"ComboBox" => "combobox",
		"DatePicker" => "datepicker",
		"DisclosureTriangle" => "disclosure",
		"DockItem" => "dockitem",
		"Icon" => "icon",
		"Link" => "link",
		"MenuBarItem" => "menubaritem",
		"MenuButton" => "menubutton",
		"MenuItem" => "menuitem",
		"PopUpButton" => "popupbutton",
		"RadioButton" => "radio",
		"SearchField" | "SecureTextField" | "TextField" | "TextView" => "textfield",
		"Slider" => "slider",
		"StatusItem" => "statusitem",
		"Stepper" => "stepper",
		"Switch" | "Toggle" | "ToggleButton" => "switch",
		"Tab" => "tab",
		_ => return None,
	})
}

/// Controls that a form has a name in front of.
fn is_input(item: &Item) -> bool {
	matches!(
		item.role,
		Some(
			"checkbox"
				| "colorwell"
				| "combobox" | "datepicker"
				| "popupbutton"
				| "slider" | "stepper"
				| "switch" | "textfield"
		)
	)
}

fn kind<'a>(node: Node<'a, '_>) -> &'a str {
	let tag = node.tag_name().name();
	tag.strip_prefix(PREFIX).unwrap_or(tag)
}

fn elements<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
	node.children().filter(Node::is_element)
}

fn frame(node: Node<'_, '_>) -> Bounds {
	apple_bounds(node).unwrap_or_default()
}

/// An attribute without the marks that tell which way it is written.
fn told(node: Node<'_, '_>, name: &str) -> Option<String> {
	let text: String = node
		.attribute(name)?
		.chars()
		.filter(|letter| {
			!matches!(
				letter,
				'\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
			)
		})
		.collect();
	(!text.trim().is_empty()).then_some(text)
}

fn name(node: Node<'_, '_>) -> Option<String> {
	told(node, "label").or_else(|| told(node, "title"))
}

/// An id that the app gave the element, and not the driver or `AppKit`.
fn id(node: Node<'_, '_>) -> Option<String> {
	told(node, "identifier")
		.filter(|id| !id.starts_with("_NS:") && !id.starts_with("_XCUI:") && !id.ends_with(':'))
}

fn is(node: Node<'_, '_>, name: &str) -> bool {
	node.attribute(name) == Some("true")
}

fn holds(outer: Bounds, inner: Bounds) -> bool {
	let (x, y) = inner.center();
	(outer.x1..outer.x2).contains(&x) && (outer.y1..outer.y2).contains(&y)
}

/// Whether this is a menu that a person can see.
fn is_open_menu(node: Node<'_, '_>) -> bool {
	node.is_element() && kind(node) == "Menu" && !frame(node).is_empty()
}

/// The buttons at the top left of a window, by the driver's name for them.
fn window_button(node: Node<'_, '_>) -> Option<&'static str> {
	Some(
		match node.attribute("identifier")?.strip_prefix("_XCUI:")? {
			"CloseWindow" => "close window",
			"MinimizeWindow" => "minimize window",
			"FullScreenWindow" => "full screen",
			"ZoomWindow" => "zoom window",
			_ => return None,
		},
	)
}

/// Whether a window is one that hides what is behind it. Some apps have
/// another without a title or buttons, which nobody sees, over all of it.
fn is_solid(window: Node<'_, '_>) -> bool {
	name(window).is_some() || elements(window).any(|child| window_button(child).is_some())
}

impl Item {
	fn new(node: Node<'_, '_>) -> Self {
		Self {
			kind: kind(node).to_owned(),
			bounds: frame(node),
			label: name(node),
			value: told(node, "value"),
			id: id(node),
			selected: is(node, "selected"),
			..Self::default()
		}
	}

	fn role(mut self, role: &'static str) -> Self {
		self.role = Some(role);
		self
	}

	fn write(&self, out: &mut String) {
		let _ = write!(
			out,
			r#"<{PREFIX}{} x="{}" y="{}" width="{}" height="{}""#,
			self.kind,
			self.bounds.x1,
			self.bounds.y1,
			self.bounds.x2 - self.bounds.x1,
			self.bounds.y2 - self.bounds.y1
		);
		let texts = [
			("role", self.role),
			("label", self.label.as_deref()),
			("value", self.value.as_deref()),
			("placeholderValue", self.hint.as_deref()),
			("identifier", self.id.as_deref()),
			("clickable", self.takes_input.then_some("true")),
			("selected", self.selected.then_some("true")),
			("enabled", self.disabled.then_some("false")),
		];

		for (name, text) in texts {
			if let Some(text) = text {
				let _ = write!(out, r#" {name}="{}""#, escape(text));
			}
		}

		out.push('>');
		self.inside.iter().for_each(|item| item.write(out));
		let _ = write!(out, "</{PREFIX}{}>", self.kind);
	}
}

fn escape(text: &str) -> String {
	let mut out = String::with_capacity(text.len());

	for letter in text.chars() {
		match letter {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'"' => out.push_str("&quot;"),
			'\n' => out.push_str("&#10;"),
			other => out.push(other),
		}
	}

	out
}

/// The app's tree in the words of a snapshot, or nothing when `root` is not
/// from the Mac's driver.
pub(super) fn tidy(root: Node<'_, '_>) -> Option<String> {
	root.attribute("elementType")
		.filter(|_| kind(root) == "Application")?;
	let app = name(root);
	let windows: Vec<_> = elements(root)
		.filter(|node| matches!(kind(*node), "Window" | "Dialog") && !frame(*node).is_empty())
		.collect();
	let screen = screen(root, &windows);
	let has_menu = root.descendants().any(is_open_menu);
	let mut note = None;
	let mut inside = if has_menu {
		note = Some("a menu is open and takes every click and key; `escape` closes it");

		root.descendants()
			.filter(|node| is_open_menu(*node) && !is_in_menu(*node))
			.flat_map(|menu| read(menu, 1))
			.collect()
	} else {
		read_windows(&windows, app.as_deref())
	};

	let fields = open_fields(root).flat_map(|field| read(field, 1));
	inside.splice(0..0, fields.collect::<Vec<_>>());

	if windows.is_empty() && !has_menu {
		note = Some("the app has no open window");
		// Finder still shows the desktop.
		inside.extend(
			elements(root)
				.filter(|node| !matches!(kind(*node), "MenuBar" | "Menu" | "TextField"))
				.flat_map(|node| read(node, 1)),
		);
	}

	inside.extend(
		elements(root)
			.filter(|node| kind(*node) == "MenuBar")
			.flat_map(|bar| read(bar, 1)),
	);

	let whole = Item {
		kind: "Application".to_owned(),
		bounds: screen,
		inside,
		..Item::default()
	};
	let mut out = String::new();
	whole.write(&mut out);

	if let Some(note) = note {
		out.insert_str(
			PREFIX.len() + "<Application".len(),
			&format!(r#" note="{note}""#),
		);
	}

	Some(out)
}

/// Fields that lie over a window instead of in it, as while Finder renames a
/// file.
fn open_fields<'a, 'input>(root: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
	elements(root).filter(|node| kind(*node) == "TextField" && !frame(*node).is_empty())
}

/// Where the name of a row is written. Finder picks up a file by its name, and
/// the rest of the row only selects.
pub(super) fn name_in_row(tree: &str, row: Bounds) -> Option<Bounds> {
	let doc = parse_tree(tree).ok()?;

	doc.root_element()
		.descendants()
		.filter(|node| {
			node.is_element()
				&& matches!(kind(*node), "OutlineRow" | "TableRow")
				&& frame(*node).encloses(row)
		})
		.flat_map(|row| row.descendants())
		.filter(|node| node.is_element() && matches!(kind(*node), "StaticText" | "TextField"))
		.map(frame)
		.find(|place| !place.is_empty())
}

/// The way of the mouse from where a menu was opened to an item of it: a point
/// to pass first, if any, and the one to click. On the straight line from
/// "Format" to its first item lies the corner of "View", which would open.
pub(super) fn way_to_item(tree: &str, item: Point) -> (Option<Point>, Point) {
	/// How far from its ends an item is clicked at least.
	const END: i64 = 8;

	let straight = (None, item);
	let Ok(doc) = parse_tree(tree) else {
		return straight;
	};
	let is_there = |node: &Node<'_, '_>| {
		let place = frame(*node);
		node.is_element()
			&& kind(*node) == "MenuItem"
			&& (place.x1..place.x2).contains(&item.x)
			&& (place.y1..place.y2).contains(&item.y)
	};
	let Some(node) = doc.root_element().descendants().rfind(is_there) else {
		return straight;
	};
	let from = node
		.ancestors()
		.skip(1)
		.find(|outer| outer.is_element() && matches!(kind(*outer), "MenuItem" | "MenuBarItem"));

	match from {
		// Straight down from the name in the menu bar.
		Some(name) if kind(name) == "MenuBarItem" => {
			let place = frame(node);
			let (x, _) = frame(name).center();
			let x = x.min(place.x2 - END).max(place.x1 + END);
			(None, Point { x, y: item.y })
		}
		// Into the submenu first, and then down.
		Some(outer) => {
			let (_, y) = frame(outer).center();
			(Some(Point { x: item.x, y }), item)
		}
		None => straight,
	}
}

/// The menus to open, one after the other, for an item with this name (in the
/// words of [`plain`]), and the item as the app calls it.
pub(super) fn menu_with(tree: &str, wanted: &str) -> Option<(Vec<String>, String)> {
	let doc = parse_tree(tree).ok()?;
	let item = doc.root_element().descendants().find(|node| {
		node.is_element()
			&& kind(*node) == "MenuItem"
			&& name(*node).is_some_and(|name| plain(&name) == wanted)
	})?;
	let mut menus: Vec<_> = item
		.ancestors()
		.skip(1)
		.filter(|node| node.is_element() && matches!(kind(*node), "MenuItem" | "MenuBarItem"))
		.filter_map(name)
		.collect();
	menus.reverse();
	(!menus.is_empty()).then_some((menus, name(item)?))
}

/// A picture of the screen that shows most of the app, with everything that
/// isn't this app's in grey: a person has other windows open, and nobody asked
/// for those. Also says where that screen is.
pub(super) fn picture(driver: &dyn ControlDriver) -> Result<(Vec<u8>, Bounds), Error> {
	let tree = driver.source()?;
	let doc = parse_tree(&tree)?;
	let shown = shown_places(doc.root_element());
	let screens = driver.execute("macos: listDisplays", &json!({}))?;
	let (id, screen) = screen_of(&shown, &screens)?;
	let picture = picture_of(driver, id)?;

	let (pixels, _) = picture.dimensions();
	let scale = f64::from(pixels) / (screen.x2 - screen.x1).max(1) as f64;
	let parts: Vec<_> = shown
		.into_iter()
		.filter_map(|place| place.overlap(screen))
		.map(|place| {
			[
				place.x1 - screen.x1,
				place.y1 - screen.y1,
				place.x2 - screen.x1,
				place.y2 - screen.y1,
			]
			.map(|side| (side as f64 * scale).round() as usize)
		})
		.collect();

	let picture = keep_only(picture.png(), &parts).map_err(|error| not_a_picture(&error))?;
	Ok((picture, screen))
}

/// Where the app's windows, open menus, and names in the menu bar are.
fn shown_places(root: Node<'_, '_>) -> Vec<Bounds> {
	root.descendants()
		.filter(|node| {
			node.is_element()
				&& matches!(
					kind(*node),
					"Window" | "Dialog" | "Sheet" | "Popover" | "Menu" | "MenuBarItem"
				)
		})
		.map(frame)
		.filter(|place| !place.is_empty())
		.collect()
}

/// The screen with most of these places, by the driver's id for it, and where
/// it is.
fn screen_of(places: &[Bounds], screens: &Value) -> Result<(i64, Bounds), Error> {
	let shown_on = |screen: Bounds| -> i64 {
		places
			.iter()
			.filter_map(|place| place.overlap(screen))
			.map(|part| (part.x2 - part.x1) * (part.y2 - part.y1))
			.sum()
	};

	screens
		.as_object()
		.into_iter()
		.flat_map(|screens| screens.values())
		.filter_map(|screen| Some((screen["id"].as_i64()?, bounds_of(&screen["rect"])?)))
		.max_by_key(|(_, screen)| shown_on(*screen))
		.filter(|(_, screen)| shown_on(*screen) > 0)
		.ok_or_else(|| {
			Error::Response(
				"the app shows nothing on any screen, so there is nothing to take a picture of; \
				 open a window of it first"
					.to_owned(),
			)
		})
}

/// A rectangle as the driver describes it.
fn bounds_of(rect: &Value) -> Option<Bounds> {
	let side = |name: &str| rect[name].as_f64().map(|side| side.round() as i64);
	let (x, y) = (side("x")?, side("y")?);

	Some(Bounds {
		x1: x,
		y1: y,
		x2: x + side("width")?,
		y2: y + side("height")?,
	})
}

/// Everything on one screen.
fn picture_of(driver: &dyn ControlDriver, screen: i64) -> Result<Screenshot, Error> {
	let pictures = driver.execute("macos: screenshots", &json!({ "displayId": screen }))?;
	let encoded = pictures[screen.to_string()]["payload"]
		.as_str()
		.ok_or_else(|| Error::Response("the Mac gave no picture of its screen".to_owned()))?;
	let bytes = base64::engine::general_purpose::STANDARD
		.decode(encoded)
		.map_err(|error| Error::Response(format!("invalid screenshot base64: {error}")))?;

	Screenshot::from_png(bytes).map_err(|error| not_a_picture(&error))
}

fn not_a_picture(error: &CaptureError) -> Error {
	Error::Response(error.to_string())
}

/// Where the app can be: the screen with the menu bar, and the parts of other
/// screens that have a window of it. The driver gives the app itself no size,
/// but puts closed menus in the corner below the screen.
fn screen(root: Node<'_, '_>, windows: &[Node<'_, '_>]) -> Bounds {
	let bar = elements(root).find(|node| kind(*node) == "MenuBar");
	let width = bar.map_or(0, |bar| frame(bar).x2);
	let height = bar
		.into_iter()
		.flat_map(|bar| bar.descendants())
		.filter(|node| node.is_element() && kind(*node) == "Menu")
		.map(frame)
		.find(|place| place.is_empty() && place.y1 > 0)
		.map_or(0, |place| place.y1);
	let main = Bounds {
		x1: 0,
		y1: 0,
		x2: width,
		y2: height,
	};

	windows
		.iter()
		.map(|window| frame(*window))
		.fold(main, |screen, window| {
			if !main.is_empty() && holds(main, window) {
				return screen;
			}

			Bounds {
				x1: screen.x1.min(window.x1),
				y1: screen.y1.min(window.y1),
				x2: screen.x2.max(window.x2),
				y2: screen.y2.max(window.y2),
			}
		})
}

/// Whether an open menu is printed with something else: with the menu that it
/// is a part of, or with the menu bar.
fn is_in_menu(menu: Node<'_, '_>) -> bool {
	menu.ancestors()
		.skip(1)
		.any(|outer| is_open_menu(outer) || (outer.is_element() && kind(outer) == "MenuBar"))
}

/// Prints windows from the front to the back, those further back without what
/// others cover.
fn read_windows(windows: &[Node<'_, '_>], app: Option<&str>) -> Vec<Item> {
	let front = windows.iter().position(|window| is_solid(*window));
	let mut above: Vec<Bounds> = Vec::new();
	let mut items = Vec::new();

	for (index, window) in windows.iter().enumerate() {
		let is_behind = front.is_some_and(|front| index > front);
		items.push(read_window(*window, app, is_behind.then_some(&above)));

		if is_solid(*window) {
			above.push(frame(*window));
		}
	}

	items
}

/// One window. `above` are the windows in front of it, if it isn't the first.
fn read_window(window: Node<'_, '_>, app: Option<&str>, above: Option<&Vec<Bounds>>) -> Item {
	let mut item = Item::new(window).role(if kind(window) == "Dialog" {
		"dialog"
	} else {
		"window"
	});
	"Pane".clone_into(&mut item.kind);
	item.label = item.label.or_else(|| app.map(str::to_owned));
	item.value = None;
	item.selected = false;

	// A sheet has to be answered before anything else in its window.
	let sheets: Vec<_> = elements(window)
		.filter(|node| kind(*node) == "Sheet" && !frame(*node).is_empty())
		.collect();

	item.inside = match sheets.last() {
		Some(sheet) => read(*sheet, 2),
		None => named(elements(window).flat_map(|node| read(node, 2)).collect()),
	};

	// The bar on top has the title once more, and its picture.
	let title = item.label.clone();
	item.inside.retain(|inner| {
		!(matches!(inner.kind.as_str(), "Image" | "StaticText") && inner.label == title)
	});

	for popover in window
		.descendants()
		.filter(|node| node.is_element() && kind(*node) == "Popover")
	{
		uncover(&mut item.inside, &[frame(popover)]);
	}

	let Some(above) = above else {
		return item;
	};

	item.inside
		.retain(|inner| inner.kind != WINDOW_BUTTON && !inner.disabled);
	uncover(&mut item.inside, above);

	if let Some((x, y)) = free_place(item.bounds, above) {
		item.takes_input = true;
		item.value = Some("behind another window".to_owned());
		item.bounds = Bounds {
			x1: x,
			y1: y,
			x2: x + 1,
			y2: y + 1,
		};
	} else {
		let hidden = if item.inside.is_empty() {
			"hidden behind another window"
		} else {
			"mostly hidden behind another window"
		};
		item.value = Some(hidden.to_owned());
	}

	item
}

/// Leaves out what other parts of the screen lie over.
fn uncover(items: &mut Vec<Item>, covers: &[Bounds]) {
	*items = std::mem::take(items)
		.into_iter()
		.flat_map(|mut item| {
			if item.kind == "Popover" {
				return vec![item];
			}

			uncover(&mut item.inside, covers);

			if covers.iter().any(|cover| holds(*cover, item.bounds)) {
				item.inside
			} else {
				vec![item]
			}
		})
		.collect();
}

/// A point on the bar of a window that no other window is over. Its buttons
/// are on the left.
fn free_place(window: Bounds, above: &[Bounds]) -> Option<(i64, i64)> {
	let y = window.y1 + TITLE_BAR / 2;
	let mut x = window.x2 - STEP;

	while x > window.x1 {
		let is_covered = above
			.iter()
			.any(|other| (other.x1..other.x2).contains(&x) && (other.y1..other.y2).contains(&y));

		if !is_covered {
			return Some((x, y));
		}

		x -= STEP;
	}

	None
}

/// An element with what is in it, only the latter, or nothing at all.
fn read(node: Node<'_, '_>, depth: usize) -> Vec<Item> {
	let kind = kind(node);

	if depth > MAX_DEPTH || PARTS.contains(&kind) {
		return Vec::new();
	}

	let inside = || {
		named(
			elements(node)
				.flat_map(|inner| read(inner, depth + 1))
				.collect(),
		)
	};

	if let Some(label) = window_button(node) {
		return vec![Item {
			label: Some(label.to_owned()),
			disabled: node.attribute("enabled") == Some("false"),
			takes_input: true,
			id: None,
			value: None,
			kind: WINDOW_BUTTON.to_owned(),
			..Item::new(node).role("button")
		}];
	}

	match kind {
		// A closed menu has no size.
		"Menu" if frame(node).is_empty() => Vec::new(),
		"Menu" => inside(),
		"MenuItem" => read_menu_item(node, inside()),
		"OutlineRow" | "TableRow" => read_row(node, "row", depth),
		"Cell" => read_row(node, "cell", depth),
		"Tab" => vec![Item {
			selected: is(node, "selected") || node.attribute("value") == Some("1"),
			value: None,
			takes_input: true,
			inside: inside()
				.into_iter()
				.filter(|inner| inner.takes_input)
				.collect(),
			..Item::new(node).role("tab")
		}],
		"StaticText" => vec![read_text(node, inside())],
		"Image" if is_in_collection(node) && name(node).is_some() => vec![Item {
			takes_input: true,
			selected: is(node, "selected")
				|| node
					.parent_element()
					.is_some_and(|around| is(around, "selected")),
			id: None,
			inside: inside(),
			..Item::new(node).role("icon")
		}],
		"Stepper" => {
			let mut item = read_control(node, "stepper", inside());
			item.inside.extend(read_arrows(node));
			vec![item]
		}
		"Sheet" => vec![Item {
			inside: inside(),
			..Item::new(node).role("sheet")
		}],

		// The view around the one that scrolls, as large as it.
		"ScrollView" if repeats_scroll_view(node) => inside(),

		_ => match control(kind) {
			Some(role) => vec![read_control(node, role, inside())],
			None => vec![Item {
				inside: inside(),
				..Item::new(node)
			}],
		},
	}
}

fn is_in_collection(node: Node<'_, '_>) -> bool {
	node.ancestors()
		.skip(1)
		.take(4)
		.any(|outer| outer.is_element() && kind(outer) == "CollectionView")
}

fn repeats_scroll_view(node: Node<'_, '_>) -> bool {
	name(node).is_none()
		&& node
			.parent_element()
			.is_some_and(|around| kind(around) == "ScrollView" && frame(around) == frame(node))
}

/// A control in the words that a person has for its parts and its state.
fn read_control(node: Node<'_, '_>, role: &'static str, inside: Vec<Item>) -> Item {
	let mut item = Item {
		takes_input: true,
		// It is false on a document that can be edited, too.
		disabled: node.attribute("enabled") == Some("false") && kind(node) != "TextView",
		hint: told(node, "placeholderValue"),
		inside,
		..Item::new(node).role(role)
	};

	match role {
		"disclosure" => {
			item.value = item.value.map(|value| match value.as_str() {
				"0" => "closed".to_owned(),
				"1" => "open".to_owned(),
				_ => value,
			});
		}
		"combobox" => {
			let buttons = item
				.inside
				.iter_mut()
				.filter(|inner| inner.role == Some("button"));
			buttons.for_each(|button| button.label = Some("choices".to_owned()));
		}
		// The title is what the button says beside its name, as "Edited" is.
		"menubutton" | "popupbutton" if item.value.is_none() => {
			item.value = told(node, "title").filter(|title| Some(title) != item.label.as_ref());
		}

		_ => {}
	}

	if item.kind == "SearchField" {
		without_glass(item)
	} else {
		item
	}
}

/// A search field without its magnifying glass, which only says what the field
/// is.
fn without_glass(mut field: Item) -> Item {
	field.inside.retain(|inner| {
		let is_glass = inner
			.label
			.as_deref()
			.is_some_and(|label| label.eq_ignore_ascii_case("search"));
		!(inner.role == Some("button") && is_glass)
	});

	if field.label.is_none() && field.hint.is_none() {
		field.label = Some("Search".to_owned());
	}

	field
}

/// The two halves of a stepper, which are the parts that can be clicked.
fn read_arrows(stepper: Node<'_, '_>) -> impl Iterator<Item = Item> {
	elements(stepper).filter_map(|node| {
		let label = match kind(node) {
			"IncrementArrow" => "increase",
			"DecrementArrow" => "decrease",
			_ => return None,
		};

		Some(Item {
			label: Some(label.to_owned()),
			takes_input: true,
			..Item::new(node).role("button")
		})
	})
}

/// A line between groups of items has no name.
fn read_menu_item(node: Node<'_, '_>, inside: Vec<Item>) -> Vec<Item> {
	if name(node).is_none() {
		return inside;
	}

	let opens = elements(node).any(|inner| kind(inner) == "Menu");
	let mut item = read_control(node, "menuitem", inside);
	item.value = item.value.or_else(|| opens.then(|| "submenu".to_owned()));
	vec![item]
}

fn read_text(node: Node<'_, '_>, inside: Vec<Item>) -> Item {
	let mut item = Item {
		inside,
		..Item::new(node)
	};

	// On a web page a heading's value is its level.
	let is_heading = item.label.is_some()
		&& matches!(
			item.value.as_deref(),
			Some("1" | "2" | "3" | "4" | "5" | "6")
		) && node
		.ancestors()
		.any(|outer| outer.is_element() && kind(outer) == "WebView");

	if is_heading {
		item.value = None;
		item.role = Some("heading");
	} else if item.label.is_none() {
		item.label = item.value.take();
	}

	item
}

/// A row of a table or a list: named after the first text in it, with the
/// others as what it says, and with the controls that are in it.
fn read_row(row: Node<'_, '_>, role: &'static str, depth: usize) -> Vec<Item> {
	if frame(row).is_empty() {
		return Vec::new();
	}

	let field =
		open_fields(row.document().root_element()).find(|field| holds(frame(row), frame(*field)));
	let mut texts: Vec<String> = field
		.and_then(|field| told(field, "value"))
		.or_else(|| name(row))
		.into_iter()
		.collect();
	let mut pictures = Vec::new();
	let mut inside = Vec::new();
	let mut is_header = false;
	let mut selected = is(row, "selected");
	let mut open: Vec<_> = elements(row).collect();
	open.reverse();

	while let Some(node) = open.pop() {
		match kind(node) {
			"StaticText" | "TextField" => {
				is_header |= node.attribute("identifier") == Some("xSidebarHeader");
				let text = name(node).or_else(|| told(node, "value"));
				texts.extend(text.filter(|text| !texts.contains(text)));
			}
			"Image" => pictures.extend(name(node)),
			"Cell" | "Group" | "Other" => {
				selected |= is(node, "selected");
				texts.extend(name(node).filter(|text| !texts.contains(text)));
				let mut inner: Vec<_> = elements(node).collect();
				inner.reverse();
				open.extend(inner);
			}
			_ => inside.extend(read(node, depth + 1)),
		}
	}

	if texts.is_empty() && inside.is_empty() {
		texts.extend(pictures.into_iter().take(1));
	}

	if texts.is_empty() {
		return inside;
	}

	let label = Some(texts.remove(0));

	if is_header {
		return vec![Item {
			kind: "StaticText".to_owned(),
			label,
			value: None,
			..Item::new(row).role("heading")
		}];
	}

	vec![Item {
		kind: "Row".to_owned(),
		label,
		value: (!texts.is_empty()).then(|| texts.join(", ")),
		takes_input: true,
		selected,
		inside: named(inside),
		..Item::new(row).role(role)
	}]
}

/// Gives a form's controls the names that are written in front of them, as in
/// "Save As:" and its field, and leaves out those texts.
fn named(mut items: Vec<Item>) -> Vec<Item> {
	let texts: Vec<_> = items
		.iter()
		.filter(|item| item.kind == "StaticText" && item.role.is_none())
		.filter_map(|item| Some((item.label.clone()?, item.bounds)))
		.collect();
	let mut used = Vec::new();

	for (label, place) in &texts {
		let Some(name) = label.trim().strip_suffix(':').map(str::trim_end) else {
			continue;
		};
		let input = items
			.iter_mut()
			.filter(|item| is_input(item) && is_beside(item.bounds, *place))
			.min_by_key(|item| item.bounds.x1);
		let Some(input) = input else {
			continue;
		};
		let is_same = input
			.label
			.as_deref()
			.is_none_or(|own| own.trim_end_matches(':') == name);

		if is_same && input.hint.is_none() {
			input.label = Some(name.to_owned());
			used.push(*place);
		}
	}

	items.retain(|item| item.kind != "StaticText" || !used.contains(&item.bounds));
	items
}

/// Whether a control is to the right of a text, on the same line.
fn is_beside(control: Bounds, text: Bounds) -> bool {
	let (_, middle) = control.center();
	let (_, own) = text.center();
	control.x1 + NEAR >= text.x2
		&& ((text.y1..text.y2).contains(&middle) || (control.y1..control.y2).contains(&own))
}

#[cfg(test)]
mod tests {
	use super::menu_with;
	use super::name_in_row;
	use super::way_to_item;
	use crate::control::Point;
	use crate::control::snapshot::Bounds;
	use crate::control::snapshot::SnapshotOptions;
	use crate::control::snapshot::render_snapshot;

	const MENU_BAR: &str = r#"
		<XCUIElementTypeMenuBar x="0" y="0" width="800" height="24">
			<XCUIElementTypeMenuBarItem title="Format" x="40" y="0" width="60" height="24">
				<XCUIElementTypeMenu x="0" y="600" width="0" height="0">
					<XCUIElementTypeMenuItem title="Font" x="0" y="600" width="0" height="0">
						<XCUIElementTypeMenu x="0" y="600" width="0" height="0">
							<XCUIElementTypeMenuItem title="Show Fonts…" x="0" y="600" width="0" height="0"/>
						</XCUIElementTypeMenu>
					</XCUIElementTypeMenuItem>
				</XCUIElementTypeMenu>
			</XCUIElementTypeMenuBarItem>
		</XCUIElementTypeMenuBar>"#;

	fn app(inside: &str) -> String {
		format!(
			r#"<XCUIElementTypeApplication elementType="2" title="Notes" x="0" y="0" width="0" height="0">
				{inside}{MENU_BAR}
			</XCUIElementTypeApplication>"#
		)
	}

	/// The lines of the snapshot, without the first, which has the hash.
	fn shown(inside: &str) -> Vec<String> {
		render_snapshot(&app(inside), &SnapshotOptions::default())
			.expect("the tree can be read")
			.output
			.lines()
			.skip(1)
			.filter(|line| !line.trim().is_empty())
			.map(str::to_owned)
			.collect()
	}

	#[test]
	fn a_window_has_what_a_person_sees_of_it() {
		let lines = shown(
			r#"<XCUIElementTypeWindow title="Trip" x="100" y="50" width="400" height="300">
				<XCUIElementTypeButton identifier="_XCUI:CloseWindow" x="110" y="60" width="14" height="14"/>
				<XCUIElementTypeStaticText value="Trip" x="250" y="55" width="40" height="16"/>
				<XCUIElementTypeStaticText value="Nights:" x="110" y="100" width="60" height="20"/>
				<XCUIElementTypeTextField identifier="_NS:12" value="3" x="180" y="100" width="60" height="20"/>
				<XCUIElementTypeStepper value="3" x="245" y="98" width="20" height="24">
					<XCUIElementTypeIncrementArrow x="245" y="98" width="20" height="12"/>
					<XCUIElementTypeDecrementArrow x="245" y="110" width="20" height="12"/>
				</XCUIElementTypeStepper>
				<XCUIElementTypeScrollBar value="0" x="490" y="130" width="10" height="200"/>
				<XCUIElementTypeTable label="Things" x="110" y="130" width="300" height="60">
					<XCUIElementTypeTableRow selected="true" x="110" y="130" width="300" height="20">
						<XCUIElementTypeCell x="110" y="130" width="300" height="20">
							<XCUIElementTypeImage label="folder" x="110" y="130" width="20" height="20"/>
							<XCUIElementTypeStaticText value="&#x202A;Tent&#x202C;" x="130" y="130" width="100" height="20"/>
							<XCUIElementTypeStaticText value="2 kg" x="240" y="130" width="60" height="20"/>
						</XCUIElementTypeCell>
					</XCUIElementTypeTableRow>
				</XCUIElementTypeTable>
			</XCUIElementTypeWindow>"#,
		);

		assert_eq!(
			lines,
			[
				r#"window "Trip""#,
				r#"  @e1 button "close window""#,
				r#"  @e2 textfield "Nights" value="3""#,
				r#"  @e3 stepper value="3""#,
				r#"    @e4 button "increase""#,
				r#"    @e5 button "decrease""#,
				r#"  @e6 list "Things" scrollable"#,
				r#"    @e7 row "Tent" value="2 kg" selected"#,
				r#"@e8 menubaritem "Format""#,
			]
		);
	}

	#[test]
	fn an_open_menu_hides_the_windows() {
		let lines = shown(
			r#"<XCUIElementTypeWindow title="Trip" x="100" y="50" width="400" height="300">
				<XCUIElementTypeButton title="Pack" x="110" y="100" width="80" height="20">
					<XCUIElementTypeMenu x="110" y="120" width="120" height="60">
						<XCUIElementTypeMenuItem title="Now" x="110" y="120" width="120" height="20"/>
						<XCUIElementTypeMenuItem title="" x="110" y="140" width="120" height="8"/>
						<XCUIElementTypeMenuItem title="Later" enabled="false" x="110" y="148" width="120" height="20"/>
					</XCUIElementTypeMenu>
				</XCUIElementTypeButton>
			</XCUIElementTypeWindow>"#,
		);

		assert_eq!(
			lines,
			[
				r#"@e1 menuitem "Now""#,
				r#"@e2 menuitem "Later" disabled"#,
				r#"@e3 menubaritem "Format""#,
				"… a menu is open and takes every click and key; `escape` closes it",
			]
		);
	}

	#[test]
	fn a_sheet_is_all_there_is_to_answer_in_its_window() {
		let lines = shown(
			r#"<XCUIElementTypeWindow title="Trip" x="100" y="50" width="400" height="300">
				<XCUIElementTypeButton title="Pack" x="110" y="100" width="80" height="20"/>
				<XCUIElementTypeSheet label="save" x="150" y="80" width="300" height="200">
					<XCUIElementTypeButton title="Cancel" x="160" y="250" width="80" height="20"/>
				</XCUIElementTypeSheet>
			</XCUIElementTypeWindow>"#,
		);

		assert_eq!(
			lines,
			[
				r#"window "Trip""#,
				r#"  sheet "save""#,
				r#"    @e1 button "Cancel""#,
				r#"@e2 menubaritem "Format""#,
			]
		);
	}

	#[test]
	fn a_window_behind_has_only_what_is_not_covered() {
		let lines = shown(
			r#"<XCUIElementTypeWindow title="Front" x="100" y="50" width="300" height="300"/>
			<XCUIElementTypeWindow title="Back" x="200" y="50" width="400" height="300">
				<XCUIElementTypeButton title="Covered" x="210" y="100" width="80" height="20"/>
				<XCUIElementTypeButton title="Free" x="450" y="100" width="80" height="20"/>
			</XCUIElementTypeWindow>
			<XCUIElementTypeWindow title="Under" x="110" y="60" width="200" height="200"/>
			<XCUIElementTypeWindow title="Long" x="110" y="60" width="200" height="400">
				<XCUIElementTypeButton title="Below" x="110" y="400" width="80" height="20"/>
			</XCUIElementTypeWindow>"#,
		);

		assert_eq!(
			lines,
			[
				r#"window "Front""#,
				r#"@e1 window "Back" value="behind another window""#,
				r#"  @e2 button "Free""#,
				r#"window "Under" value="hidden behind another window""#,
				r#"window "Long" value="mostly hidden behind another window""#,
				r#"  @e3 button "Below""#,
				r#"@e4 menubaritem "Format""#,
			]
		);
	}

	#[test]
	fn a_file_keeps_its_name_while_it_is_renamed() {
		let lines = shown(
			r#"<XCUIElementTypeTextField value="draft.txt" x="130" y="131" width="80" height="17"/>
			<XCUIElementTypeWindow title="Trip" x="100" y="50" width="400" height="300">
				<XCUIElementTypeTable label="Files" x="110" y="130" width="300" height="60">
					<XCUIElementTypeTableRow selected="true" x="110" y="130" width="300" height="20">
						<XCUIElementTypeStaticText value="2 kB" x="240" y="130" width="60" height="20"/>
					</XCUIElementTypeTableRow>
				</XCUIElementTypeTable>
			</XCUIElementTypeWindow>"#,
		);

		assert_eq!(
			lines,
			[
				r#"@e1 textfield value="draft.txt""#,
				r#"window "Trip""#,
				r#"  @e2 list "Files" scrollable"#,
				r#"    @e3 row "draft.txt" value="2 kB" selected"#,
				r#"@e4 menubaritem "Format""#,
			]
		);
	}

	#[test]
	fn a_row_is_picked_up_by_its_name() {
		let at = |x1, x2| Bounds {
			x1,
			y1: 130,
			x2,
			y2: 150,
		};
		let tree = app(
			r#"<XCUIElementTypeTable x="110" y="130" width="300" height="60">
				<XCUIElementTypeTableRow x="110" y="130" width="300" height="20">
					<XCUIElementTypeImage x="112" y="130" width="16" height="20"/>
					<XCUIElementTypeTextField value="draft.txt" x="130" y="130" width="80" height="20"/>
					<XCUIElementTypeStaticText value="2 kB" x="240" y="130" width="60" height="20"/>
				</XCUIElementTypeTableRow>
			</XCUIElementTypeTable>"#,
		);

		assert_eq!(name_in_row(&tree, at(110, 410)), Some(at(130, 210)));
		assert_eq!(name_in_row(&tree, at(0, 50)), None);
	}

	#[test]
	fn the_mouse_gets_to_an_item_without_crossing_other_menus() {
		let tree = MENU_BAR
			.replace(
				r#"<XCUIElementTypeMenu x="0" y="600" width="0" height="0">
					<XCUIElementTypeMenuItem title="Font" x="0" y="600" width="0" height="0">"#,
				r#"<XCUIElementTypeMenu x="40" y="24" width="240" height="60">
					<XCUIElementTypeMenuItem title="Font" x="40" y="30" width="240" height="20">"#,
			)
			.replace(
				r#"title="Show Fonts…" x="0" y="600" width="0" height="0""#,
				r#"title="Show Fonts…" x="280" y="50" width="200" height="20""#,
			);

		// Down from the middle of "Format".
		assert_eq!(
			way_to_item(&tree, Point { x: 160, y: 40 }),
			(None, Point { x: 70, y: 40 })
		);
		// To the side, and then down.
		assert_eq!(
			way_to_item(&tree, Point { x: 380, y: 60 }),
			(Some(Point { x: 380, y: 40 }), Point { x: 380, y: 60 })
		);
		// Not in a menu.
		let elsewhere = Point { x: 600, y: 300 };
		assert_eq!(way_to_item(&tree, elsewhere), (None, elsewhere));
	}

	#[test]
	fn an_app_without_a_window_says_so() {
		let output = render_snapshot(&app(""), &SnapshotOptions::default())
			.expect("the tree can be read")
			.output;

		assert!(output.contains("the app has no open window"), "{output}");
	}

	#[test]
	fn an_item_of_a_closed_menu_is_found_with_the_way_to_it() {
		assert_eq!(
			menu_with(&app(""), "show fonts"),
			Some((
				vec!["Format".to_owned(), "Font".to_owned()],
				"Show Fonts…".to_owned()
			))
		);
		assert_eq!(menu_with(&app(""), "format"), None);
	}
}
