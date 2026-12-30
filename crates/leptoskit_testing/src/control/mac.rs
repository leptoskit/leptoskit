//! Puts what Appium's Mac driver tells about an app into the tree that a
//! snapshot prints.
//!
//! `XCTest` describes a Mac differently from an iPhone. Every closed menu is in
//! the tree with all its items, and so are scroll bars and the Touch Bar. Most
//! controls have their name in `title`, and texts have theirs in `value`.
//! Windows lie over each other, `enabled` is false on whatever takes no input,
//! and the name of a table's row is somewhere inside of it.

use std::borrow::Cow;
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
use crate::capture::Pixels;
use crate::capture::Screenshot;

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

/// How much of a menu that is longer than its place the arrow at its end
/// takes, and how far an item can reach into it.
const MENU_ARROW: i64 = 24;
const MENU_SLACK: i64 = 4;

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
		note = Some("the app has no open window; `open_app` (`open`) brings one, or File, `New`");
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
				&& (matches!(kind(*node), "OutlineRow" | "TableRow") || is_in_column(*node))
				&& frame(*node).encloses(row)
		})
		.flat_map(|row| row.descendants())
		.filter(|node| node.is_element() && matches!(kind(*node), "StaticText" | "TextField"))
		.map(frame)
		.find(|place| !place.is_empty())
}

/// An item of an open menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MenuItem {
	/// Which of the app's menu items it is. That stays the same when the menu
	/// scrolls.
	nth: usize,
	/// Where the item is, or would be if the menu showed all of it.
	pub(super) place: Bounds,
	/// Where its menu is.
	pub(super) menu: Bounds,
	/// How far down its menu has to scroll before the item can be clicked, or
	/// up when it is less than zero.
	pub(super) way: i64,
}

/// The innermost item at `point`.
pub(super) fn menu_item_at(tree: &str, point: Point) -> Option<MenuItem> {
	menu_items(tree)
		.into_iter()
		.rfind(|item| item.place.contains(point.x, point.y))
}

/// Where an item is after its menu has scrolled.
pub(super) fn menu_item_again(tree: &str, item: MenuItem) -> Option<MenuItem> {
	menu_items(tree).into_iter().find(|now| now.nth == item.nth)
}

/// The names of the items at one place of an open menu, and whether the mouse
/// is over each. There can be more than one: "Save As…" takes the place of
/// "Duplicate" while `option` is held.
pub(super) fn names_in_menu_at(tree: &str, point: Point) -> Vec<(String, bool)> {
	let Ok(doc) = parse_tree(tree) else {
		return Vec::new();
	};
	let is_there = |node: &Node<'_, '_>| {
		node.is_element()
			&& kind(*node) == "MenuItem"
			&& frame(*node).contains(point.x, point.y)
			&& node.parent_element().is_some_and(is_open_menu)
	};
	let Some(item) = doc.root_element().descendants().rfind(is_there) else {
		return Vec::new();
	};

	elements(item.parent_element().unwrap_or(item))
		.filter(|node| kind(*node) == "MenuItem" && frame(*node) == frame(item))
		.filter_map(|node| Some((name(node)?, is(node, "selected"))))
		.collect()
}

/// The items of all open menus. A menu with more of them than there is room for
/// has an arrow at the end that has the rest, and scrolls.
fn menu_items(tree: &str) -> Vec<MenuItem> {
	let Ok(doc) = parse_tree(tree) else {
		return Vec::new();
	};

	doc.root_element()
		.descendants()
		.filter(|node| node.is_element() && kind(*node) == "MenuItem")
		.enumerate()
		.filter_map(|(nth, node)| {
			let menu = node.parent_element().filter(|menu| is_open_menu(*menu))?;
			let first = elements(menu).next().map(frame)?;
			let last = elements(menu).last().map(frame)?;
			let place = frame(node);
			let menu = frame(menu);
			let arrow = |is_there: bool| if is_there { MENU_ARROW } else { 0 };
			let top = menu.y1 + arrow(first.y1 < menu.y1);
			let bottom = menu.y2 - arrow(last.y2 > menu.y2);
			let way = if place.y2 > bottom + MENU_SLACK {
				place.y2 - bottom
			} else if place.y1 < top - MENU_SLACK {
				place.y1 - top
			} else {
				0
			};

			Some(MenuItem {
				nth,
				place,
				menu,
				way,
			})
		})
		.collect()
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
		node.is_element() && kind(*node) == "MenuItem" && frame(*node).contains(item.x, item.y)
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

/// What to do to get to an item of a closed menu with this name (in the words
/// of [`plain`]).
pub(super) fn way_to_closed_menu(tree: &str, wanted: &str) -> Option<String> {
	let doc = parse_tree(tree).ok()?;
	let root = doc.root_element();
	let item = root.descendants().find(|node| {
		node.is_element()
			&& kind(*node) == "MenuItem"
			&& name(*node).is_some_and(|name| plain(&name) == wanted)
	})?;
	let mut menus: Vec<_> = item
		.ancestors()
		.skip(1)
		.filter(|node| node.is_element() && matches!(kind(*node), "MenuItem" | "MenuBarItem"))
		.filter_map(|node| Some((elements(node).any(is_open_menu), name(node)?)))
		.collect();
	menus.reverse();
	let names: Vec<_> = menus.iter().map(|(_, menu)| menu.as_str()).collect();
	let taps: Vec<_> = menus
		.iter()
		.filter(|(is_open, _)| !is_open)
		.map(|(_, menu)| format!("{menu:?}"))
		.collect();

	if taps.is_empty() {
		return None;
	}

	let is_other_open = taps.len() == menus.len() && root.descendants().any(is_open_menu);
	Some(format!(
		"{:?} is in the closed menu {}; {}tap {} first",
		name(item)?,
		names.join(" > "),
		if is_other_open {
			"press `escape` to close the menu that is open, then "
		} else {
			""
		},
		taps.join(", then ")
	))
}

/// What a Mac's app looks like.
pub(super) struct Picture {
	/// With one pixel for each point, so that the place of something in it is
	/// easy to work out.
	pub(super) png: Vec<u8>,
	/// With all pixels of a Retina screen, and how many there are for a point.
	pub(super) sharp: Option<(usize, Vec<u8>)>,
	/// Which part of a snapshot's coordinates it shows.
	pub(super) place: String,
}

/// A picture of the app on the screen that shows most of it. What lies between
/// its windows and isn't this app's is grey: a person has other windows open,
/// and nobody asked for those.
pub(super) fn picture(driver: &dyn ControlDriver) -> Result<Picture, Error> {
	let tree = driver.source()?;
	let doc = parse_tree(&tree)?;
	let shown = shown_places(doc.root_element());
	let screens = driver.execute("macos: listDisplays", &json!({}))?;
	let (id, screen) = screen_of(&shown, &screens)?;
	let picture = picture_of(driver, id)?;

	let (pixels, _) = picture.dimensions();
	let scale = f64::from(pixels) / (screen.x2 - screen.x1).max(1) as f64;
	let in_pixels = |place: Bounds| {
		[
			place.x1 - screen.x1,
			place.y1 - screen.y1,
			place.x2 - screen.x1,
			place.y2 - screen.y1,
		]
		.map(|side| (side as f64 * scale).round() as usize)
	};
	let parts: Vec<_> = shown
		.into_iter()
		.filter_map(|place| place.overlap(screen))
		.collect();
	let all = parts
		.iter()
		.copied()
		.reduce(Bounds::around)
		.unwrap_or(screen);
	let parts: Vec<_> = parts.into_iter().map(in_pixels).collect();
	let encode = |pixels: &Pixels| pixels.png().map_err(|error| not_a_picture(&error));
	let pixels = Pixels::read(picture.png())
		.map_err(|error| not_a_picture(&error))?
		.keep_only(&parts, in_pixels(all));
	let place = format!(
		"starts at {},{} and has one pixel for each point of a snapshot's coordinates. To click \
		 on something in it, add {} to its x and {} to its y",
		all.x1, all.y1, all.x1, all.y1
	);
	// Screens have one, two, or three pixels for a point.
	let by = (scale.round() as usize).max(1);

	Ok(Picture {
		png: encode(&pixels.shrink(by))?,
		sharp: match by {
			1 => None,
			_ => Some((by, encode(&pixels)?)),
		},
		place,
	})
}

/// Where the app's windows and open menus are. The names in the menu bar count
/// only while a menu is open or there is no window: they are far from a window,
/// and a snapshot lists them.
fn shown_places(root: Node<'_, '_>) -> Vec<Bounds> {
	let places = |kinds: &[&str]| -> Vec<Bounds> {
		root.descendants()
			.filter(|node| node.is_element() && kinds.contains(&kind(*node)))
			.map(frame)
			.filter(|place| !place.is_empty())
			.collect()
	};
	let mut shown = places(&["Window", "Dialog", "Sheet", "Popover"]);
	let menus = places(&["Menu"]);

	if shown.is_empty() || !menus.is_empty() {
		shown.extend(places(&["MenuBarItem"]));
	}

	shown.extend(menus);
	shown
}

/// The tree with the line breaks of its texts. The driver writes them as they
/// are, and a line break between quotes counts as a space in XML.
pub(super) fn keep_line_breaks(tree: &str) -> String {
	tree.split('"')
		.enumerate()
		.map(|(index, part)| match index % 2 {
			0 => part.to_owned(),
			_ => part.replace('\n', "&#10;"),
		})
		.collect::<Vec<_>>()
		.join("\"")
}

/// The tree without what Apple's Game Center lays over a game's window. Its
/// button says something else every few seconds, whatever is clicked.
pub(super) fn without_game_center(tree: &str) -> Cow<'_, str> {
	const BUTTON: &str = "GameOverlayViewService";

	if !tree.contains(BUTTON) {
		return Cow::Borrowed(tree);
	}

	let Ok(doc) = parse_tree(tree) else {
		return Cow::Borrowed(tree);
	};
	let is_button = |node: &Node<'_, '_>| {
		node.attribute("identifier")
			.is_some_and(|id| id.starts_with(BUTTON))
	};
	let window = doc
		.root_element()
		.descendants()
		.find(is_button)
		.and_then(|button| {
			button
				.ancestors()
				.find(|outer| outer.is_element() && kind(*outer) == "Window")
		});

	window.map_or(Cow::Borrowed(tree), |window| {
		let place = window.range();
		Cow::Owned(format!("{}{}", &tree[..place.start], &tree[place.end..]))
	})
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

			screen.around(window)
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

	if sheets.is_empty() {
		leave_out_hidden(&mut item.inside, item.bounds);
	}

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

/// Leaves out what lies beside its window, where nobody sees it and a click
/// would go to whatever else is there. Finder keeps its bar at the bottom there
/// while that is hidden. Lists tell about the rows to scroll to in the same way,
/// and what pops up can be larger than the window.
fn leave_out_hidden(items: &mut Vec<Item>, window: Bounds) {
	items.retain_mut(|item| {
		if matches!(
			item.kind.as_str(),
			"Browser"
				| "CollectionView"
				| "ComboBox" | "Dialog"
				| "Outline" | "Popover"
				| "ScrollView"
				| "Table" | "WebView"
		) {
			return true;
		}

		leave_out_hidden(&mut item.inside, window);
		!item.inside.is_empty() || item.bounds.is_empty() || item.bounds.overlap(window).is_some()
	});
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
		"Group" if is_in_column(node) => read_row(node, "row", depth),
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
		// A question of a web page, which waits for the answer.
		"Dialog" => vec![Item {
			label: name(node).or_else(|| told(node, "value")),
			value: None,
			id: None,
			inside: inside(),
			..Item::new(node).role("dialog")
		}],

		"Outline" | "Table" => vec![Item {
			inside: without_header(inside()),
			..Item::new(node)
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

/// Leaves out the row with the names of the columns when each of them is a
/// button too, which sorts by it.
fn without_header(mut inside: Vec<Item>) -> Vec<Item> {
	let columns: Vec<_> = inside
		.iter()
		.filter(|item| item.role == Some("button"))
		.filter_map(|item| item.label.clone())
		.collect();
	let is_column = |name: &str| columns.iter().any(|column| column == name);

	inside.retain(|item| {
		let names = item.value.iter().flat_map(|value| value.split(", "));
		item.role != Some("row")
			|| !item
				.label
				.as_deref()
				.into_iter()
				.chain(names)
				.all(is_column)
	});
	inside
}

/// Whether this is a row of a column view, as Finder has one.
fn is_in_column(node: Node<'_, '_>) -> bool {
	node.is_element()
		&& kind(node) == "Group"
		&& elements(node).any(|inner| kind(inner) == "TextField")
		&& node
			.ancestors()
			.skip(1)
			.take(5)
			.any(|outer| outer.is_element() && kind(outer) == "Browser")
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
		// Whether it is held down.
		"button" => item.value = item.value.filter(|value| value != "0"),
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
				selected |= is(node, "selected");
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
/// "Save As:" and its field, and leaves out those texts. Without the colon it is
/// only a name for a control that has none, and only the text right in front.
fn named(mut items: Vec<Item>) -> Vec<Item> {
	let texts: Vec<_> = items
		.iter()
		.filter(|item| item.kind == "StaticText" && item.role.is_none())
		.filter_map(|item| Some((item.label.clone()?, item.bounds)))
		.collect();
	let mut used = Vec::new();

	for (label, place) in &texts {
		let Some(name) = label.trim().strip_suffix(':').map(str::trim_end) else {
			let is_between =
				|other: Bounds| other != *place && is_beside(other, *place) && other.x1 >= place.x2;
			let input = items
				.iter_mut()
				.filter(|item| is_input(item) && is_beside(item.bounds, *place))
				.min_by_key(|item| item.bounds.x1)
				.filter(|item| item.label.is_none() && item.hint.is_none())
				.filter(|item| {
					!texts
						.iter()
						.any(|(_, other)| is_between(*other) && other.x1 < item.bounds.x1)
				});

			if let Some(input) = input.filter(|_| label.chars().any(char::is_alphabetic)) {
				input.label = Some(label.trim().to_owned());
				used.push(*place);
			}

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
	use super::menu_item_again;
	use super::menu_item_at;
	use super::name_in_row;
	use super::way_to_closed_menu;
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
	fn a_file_in_a_column_is_a_row_with_its_name() {
		let columns = r#"<XCUIElementTypeBrowser label="columns" x="100" y="80" width="400" height="200">
				<XCUIElementTypeScrollView x="100" y="80" width="400" height="200">
					<XCUIElementTypeOther x="100" y="80" width="400" height="200">
						<XCUIElementTypeGroup x="110" y="90" width="190" height="22">
							<XCUIElementTypeImage x="110" y="92" width="16" height="16"/>
							<XCUIElementTypeTextField value="Archive" selected="true" x="130" y="92" width="52" height="18"/>
						</XCUIElementTypeGroup>
					</XCUIElementTypeOther>
				</XCUIElementTypeScrollView>
			</XCUIElementTypeBrowser>"#;
		let lines = shown(&format!(
			r#"<XCUIElementTypeWindow title="Trip" x="100" y="50" width="400" height="300">{columns}</XCUIElementTypeWindow>"#
		));

		assert_eq!(
			lines[lines.len() - 2],
			r#"      @e2 row "Archive" selected"#,
			"{lines:?}"
		);

		let place = |x1, y1, x2, y2| Bounds { x1, y1, x2, y2 };
		assert_eq!(
			name_in_row(&app(columns), place(110, 90, 300, 112)),
			Some(place(130, 92, 182, 110))
		);
	}

	#[test]
	fn the_names_of_columns_are_only_buttons() {
		let row = |y: i64, first: &str, second: &str| {
			format!(
				r#"<XCUIElementTypeOutlineRow x="110" y="{y}" width="300" height="20">
					<XCUIElementTypeStaticText value="{first}" x="110" y="{y}" width="100" height="20"/>
					<XCUIElementTypeStaticText value="{second}" x="240" y="{y}" width="60" height="20"/>
				</XCUIElementTypeOutlineRow>"#
			)
		};
		let lines = shown(&format!(
			r#"<XCUIElementTypeWindow title="Trip" x="100" y="50" width="400" height="300">
				<XCUIElementTypeOutline label="Files" x="110" y="100" width="300" height="60">
					{}{}
					<XCUIElementTypeButton title="Name" x="110" y="100" width="100" height="20"/>
					<XCUIElementTypeButton title="Size" x="240" y="100" width="60" height="20"/>
				</XCUIElementTypeOutline>
			</XCUIElementTypeWindow>"#,
			row(100, "Name", "Size"),
			row(120, "Name", "2 kB"),
		));

		assert_eq!(
			lines[2..5],
			[
				r#"    @e1 row "Name" value="2 kB""#,
				r#"    @e2 button "Name""#,
				r#"    @e3 button "Size""#,
			]
		);
	}

	#[test]
	fn what_lies_beside_its_window_is_not_on_the_screen() {
		let lines = shown(
			r#"<XCUIElementTypeWindow title="Trip" x="100" y="50" width="400" height="300">
				<XCUIElementTypeButton title="Pack" x="110" y="100" width="80" height="20"/>
				<XCUIElementTypeStaticText value="3 items" x="110" y="352" width="80" height="16"/>
				<XCUIElementTypeSlider label="icon size" value="24" x="400" y="352" width="80" height="16"/>
				<XCUIElementTypePopover label="more" x="450" y="340" width="100" height="80">
					<XCUIElementTypeButton title="Share" x="460" y="380" width="80" height="20"/>
				</XCUIElementTypePopover>
			</XCUIElementTypeWindow>"#,
		);
		let has = |name: &str| lines.iter().any(|line| line.contains(name));

		assert!(has("Pack") && has("Share"), "{lines:?}");
		assert!(!has("3 items") && !has("icon size"), "{lines:?}");
	}

	#[test]
	fn a_question_of_a_web_page_is_a_dialog() {
		let lines = shown(
			r#"<XCUIElementTypeWindow title="Trip" x="100" y="50" width="400" height="300">
				<XCUIElementTypeTabGroup x="100" y="50" width="400" height="300">
					<XCUIElementTypeDialog value="Delete it?" identifier="AXSafariModalDialog" x="200" y="100" width="200" height="90">
						<XCUIElementTypeButton title="OK" value="0" x="300" y="160" width="40" height="20"/>
					</XCUIElementTypeDialog>
				</XCUIElementTypeTabGroup>
			</XCUIElementTypeWindow>"#,
		);

		assert_eq!(
			lines[1..3],
			[r#"  dialog "Delete it?""#, r#"    @e1 button "OK""#]
		);
	}

	#[test]
	fn a_control_without_a_name_has_that_of_the_text_in_front() {
		let lines = shown(
			r#"<XCUIElementTypeWindow title="Look" x="100" y="50" width="400" height="300">
				<XCUIElementTypeStaticText value="Icon size" x="110" y="100" width="80" height="20"/>
				<XCUIElementTypePopUpButton value="Medium" x="300" y="98" width="90" height="24"/>
				<XCUIElementTypeStaticText value="Highlight" x="110" y="140" width="80" height="20"/>
				<XCUIElementTypeStaticText value="in all apps" x="200" y="140" width="80" height="20"/>
				<XCUIElementTypePopUpButton label="Color" value="Blue" x="300" y="138" width="90" height="24"/>
			</XCUIElementTypeWindow>"#,
		);

		assert_eq!(
			lines[1..5],
			[
				r#"  @e1 popupbutton "Icon size" value="Medium""#,
				r#"  text "Highlight""#,
				r#"  text "in all apps""#,
				r#"  @e2 popupbutton "Color" value="Blue""#,
			]
		);
	}

	#[test]
	fn a_long_menu_has_to_scroll_to_its_last_items() {
		// Room for four items and the arrow.
		let menu = |first: i64| {
			let items: Vec<_> = (0..8)
				.map(|nth| {
					let y = first + 20 * nth;
					format!(
						r#"<XCUIElementTypeMenuItem title="{nth}" x="300" y="{y}" width="100" height="20"/>"#
					)
				})
				.collect();
			app(&format!(
				r#"<XCUIElementTypePopUpButton x="300" y="100" width="100" height="20">
					<XCUIElementTypeMenu x="300" y="100" width="100" height="104">{}</XCUIElementTypeMenu>
				</XCUIElementTypePopUpButton>"#,
				items.concat()
			))
		};
		let way = |y| menu_item_at(&menu(100), Point { x: 350, y }).map(|item| item.way);

		assert_eq!(way(110), Some(0));
		assert_eq!(way(170), Some(0));
		// This one is under the arrow, and the last one below the menu.
		assert_eq!(way(190), Some(20));
		assert_eq!(way(250), Some(80));
		assert_eq!(way(300), None);

		let last = menu_item_at(&menu(100), Point { x: 350, y: 250 }).expect("it is there");
		let there = menu_item_again(&menu(44), last).expect("the menu is still open");
		assert_eq!((there.way, there.place.center()), (0, (350, 194)));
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
		let way = |tree: &str| way_to_closed_menu(tree, "show fonts");
		let closed = r#""Show Fonts…" is in the closed menu Format > Font; "#;

		assert_eq!(
			way(&app("")),
			Some(format!(r#"{closed}tap "Format", then "Font" first"#))
		);
		assert_eq!(way_to_closed_menu(&app(""), "format"), None);

		let format = app("").replacen(
			r#"<XCUIElementTypeMenu x="0" y="600" width="0" height="0">"#,
			r#"<XCUIElementTypeMenu x="40" y="24" width="240" height="60">"#,
			1,
		);
		assert_eq!(way(&format), Some(format!(r#"{closed}tap "Font" first"#)));

		let other = app(r#"<XCUIElementTypeMenu x="300" y="200" width="90" height="60"/>"#);
		assert_eq!(
			way(&other),
			Some(format!(
				r#"{closed}press `escape` to close the menu that is open, then tap "Format", then "Font" first"#
			))
		);
	}
}
