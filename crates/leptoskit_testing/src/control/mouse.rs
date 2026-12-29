//! The mouse of a Mac: clicks, drags, and the wheel.
//!
//! These are the Mac driver's own commands. Of the W3C actions it takes only
//! the simplest: it never comes back from a move that follows a pause or
//! another move while the button is down.

use std::time::Duration;
use std::time::Instant;

use serde_json::Value;
use serde_json::json;

use super::ControlDriver;
use super::Error;
use super::ExecutionContext;
use super::Locator;
use super::Point;
use super::StepValue;
use super::mac;
use super::refs::POLL;
use super::refs::closest;
use super::scroll::Direction;
use super::scroll::found_on;
use super::scroll::not_found;
use super::snapshot;
use super::snapshot::Bounds;
use super::snapshot::RefEntry;
use super::snapshot::SnapshotOptions;
use super::snapshot::SnapshotResult;

/// How long the button is down before a drag moves, for what needs a moment
/// to be picked up, such as marked text. Many web pages wait 200 ms before they
/// pick up a row.
pub(super) const REST_MS: u64 = 350;

/// How long it stays down at the end, for what is under it to make room. Over a
/// folder of Finder it must not be long, or the folder opens.
const SETTLE_MS: u64 = 100;

/// How many points a second a drag moves at least and at most.
const SLOWEST: f64 = 50.0;
const FASTEST: f64 = 4000.0;

/// How often a list that has the row somewhere is scrolled towards it.
const MAX_AIMS: usize = 4;

/// How often a menu is scrolled at most to get to an item of it. The first turn
/// of the wheel also makes the menu higher.
const MAX_MENU_TURNS: usize = 4;

/// How long it takes at most until a menu marks the item under the mouse.
const MENU_PATIENCE: Duration = Duration::from_secs(1);

/// The driver's number for the `option` key.
const OPTION: u32 = 1 << 3;

/// How many pages `scroll_to` looks through in each part of a window.
const MAX_PAGES: usize = 40;

/// How much of a part of the window one turn of the wheel moves while
/// looking for something.
const LOOKING: f64 = 0.8;

/// A part of the screen that scrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Area {
	place: Bounds,
	/// How far the wheel moves it for each point: a menu by a whole item.
	step: i64,
}

impl From<Bounds> for Area {
	fn from(place: Bounds) -> Self {
		Self { place, step: 1 }
	}
}

fn send(driver: &dyn ControlDriver, command: &str, arguments: &Value) -> Result<(), Error> {
	driver
		.execute(&format!("macos: {command}"), arguments)
		.map(|_| ())
}

/// The same places counted from the corner of the screen that has the focus,
/// as these commands count. Everything else counts from the first screen.
fn on_focused_screen<const N: usize>(
	driver: &dyn ControlDriver,
	places: [Point; N],
) -> Result<[Point; N], Error> {
	let (left, top) = driver.screen_corner()?;

	Ok(places.map(|place| Point {
		x: place.x - left,
		y: place.y - top,
	}))
}

pub(super) fn click(driver: &dyn ControlDriver, x: i64, y: i64) -> Result<(), Error> {
	let [Point { x, y }] = on_focused_screen(driver, [Point { x, y }])?;
	send(driver, "click", &json!({ "x": x, "y": y }))
}

fn hover(driver: &dyn ControlDriver, place: Point) -> Result<(), Error> {
	let [Point { x, y }] = on_focused_screen(driver, [place])?;
	send(driver, "hover", &json!({ "x": x, "y": y }))
}

/// Clicks an item of an open menu without crossing the names of other menus. A
/// long menu shows only some of its items, and is scrolled to the others.
pub(super) fn click_in_menu(
	driver: &dyn ControlDriver,
	wanted: &RefEntry,
	place: Point,
) -> Result<(), Error> {
	let mut tree = driver.source()?;
	let mut item = place;
	let mut found = mac::menu_item_at(&tree, item);

	for _ in 0..MAX_MENU_TURNS {
		let Some(hidden) = found.filter(|item| item.way != 0) else {
			break;
		};
		let menu = Area {
			place: hidden.menu,
			step: hidden.place.y2 - hidden.place.y1,
		};
		wheel(driver, menu, (0, hidden.way))?;
		tree = driver.source()?;
		found = mac::menu_item_again(&tree, hidden);
		let (x, y) = found.map_or((place.x, place.y), |item| item.place.center());
		item = Point { x, y };
	}

	if found.is_some_and(|item| item.way != 0) {
		return Err(Error::Timeout(
			"the item is in a part of the menu that doesn't show, and the menu didn't scroll there; \
			 type the first letters of its name, and press `enter`"
				.to_owned(),
		));
	}

	let (first, item) = mac::way_to_item(&tree, item);

	if let Some(first) = first {
		hover(driver, first)?;
	}

	if mac::names_in_menu_at(&tree, item).len() < 2 || !needs_option(driver, wanted, item)? {
		return click(driver, item.x, item.y);
	}

	let [Point { x, y }] = on_focused_screen(driver, [item])?;
	let held = json!({ "x": x, "y": y, "keyModifierFlags": OPTION });
	send(driver, "click", &held)
}

/// Whether an item shows only while `option` is held. The tree has all items of
/// one place, and marks the one that shows once the mouse is over it, unless
/// that is disabled.
fn needs_option(
	driver: &dyn ControlDriver,
	wanted: &RefEntry,
	place: Point,
) -> Result<bool, Error> {
	hover(driver, place)?;
	let start = Instant::now();

	loop {
		let marked = mac::names_in_menu_at(&driver.source()?, place)
			.into_iter()
			.find(|(_, is_marked)| *is_marked);

		if let Some((shown, _)) = marked {
			return Ok(wanted.label.as_deref() != Some(shown.as_str()));
		}

		if start.elapsed() >= MENU_PATIENCE {
			return Ok(!wanted.disabled);
		}

		std::thread::sleep(POLL);
	}
}

pub(super) fn double_click(driver: &dyn ControlDriver, x: i64, y: i64) -> Result<(), Error> {
	let [Point { x, y }] = on_focused_screen(driver, [Point { x, y }])?;
	send(driver, "doubleClick", &json!({ "x": x, "y": y }))
}

pub(super) fn right_click(driver: &dyn ControlDriver, x: i64, y: i64) -> Result<(), Error> {
	let [Point { x, y }] = on_focused_screen(driver, [Point { x, y }])?;
	send(driver, "rightClick", &json!({ "x": x, "y": y }))
}

/// Presses the button at `start` for `rest_ms` and lets go of it at `end`,
/// where the pointer gets in `move_ms`.
pub(super) fn drag(
	driver: &dyn ControlDriver,
	start: Point,
	end: Point,
	rest_ms: u64,
	move_ms: u64,
) -> Result<(), Error> {
	#[expect(clippy::cast_precision_loss, reason = "places on a screen")]
	let distance = ((end.x - start.x) as f64).hypot((end.y - start.y) as f64);
	let velocity = (distance / seconds(move_ms.max(1))).clamp(SLOWEST, FASTEST);
	let [start, end] = on_focused_screen(driver, [start, end])?;

	send(
		driver,
		"clickAndDragAndHold",
		&json!({
			"startX": start.x,
			"startY": start.y,
			"endX": end.x,
			"endY": end.y,
			"duration": seconds(rest_ms),
			"holdDuration": seconds(SETTLE_MS),
			"velocity": velocity,
		}),
	)
}

/// Keeps the button down on one place, as to unlock something.
pub(super) fn hold(
	driver: &dyn ControlDriver,
	place: Point,
	duration_ms: u64,
) -> Result<(), Error> {
	drag(driver, place, place, duration_ms, 0)
}

fn seconds(milliseconds: u64) -> f64 {
	Duration::from_millis(milliseconds).as_secs_f64()
}

/// The parts of the front window that scroll, the largest first, or else the
/// window itself. While a menu is open only that scrolls.
fn scroll_areas(screen: &SnapshotResult) -> Vec<Area> {
	let items = || {
		screen
			.shown
			.iter()
			.filter(|entry| entry.role.as_deref() == Some("menuitem"))
			.map(|entry| entry.bounds)
	};

	if let Some(place) = items().reduce(Bounds::around) {
		// By the highest item, so that none is skipped.
		let step = items().map(|item| item.y2 - item.y1).max().unwrap_or(1);
		return vec![Area { place, step }];
	}

	let mut is_behind = false;
	let mut window = None;
	let mut areas: Vec<Bounds> = Vec::new();

	for entry in &screen.shown {
		match entry.role.as_deref() {
			Some("window" | "dialog") => {
				is_behind = entry
					.value
					.as_deref()
					.is_some_and(|value| value.ends_with("behind another window"));
				window = window.or(Some(entry.bounds));
			}

			Some("scroll" | "list" | "webview") if !is_behind && !areas.contains(&entry.bounds) => {
				areas.push(entry.bounds);
			}

			_ => {}
		}
	}

	areas.sort_by_key(|area| -((area.x2 - area.x1) * (area.y2 - area.y1)));

	if areas.is_empty() {
		areas.push(window.unwrap_or(Bounds {
			x1: 0,
			y1: 0,
			x2: screen.width,
			y2: screen.height,
		}));
	}

	areas.into_iter().map(Area::from).collect()
}

/// How far the content of `area` moves for `share` of its size.
fn distance(area: Bounds, direction: Direction, share: f64) -> (i64, i64) {
	#[expect(
		clippy::cast_possible_truncation,
		clippy::cast_precision_loss,
		reason = "a place on a screen"
	)]
	let part = |length: i64| (length as f64 * share).round() as i64;

	match direction {
		Direction::Up => (0, -part(area.y2 - area.y1)),
		Direction::Down => (0, part(area.y2 - area.y1)),
		Direction::Left => (-part(area.x2 - area.x1), 0),
		Direction::Right => (part(area.x2 - area.x1), 0),
	}
}

/// Where the row that `locator` names is, and the part of the window to
/// scroll for it, when the app tells about rows beside the screen.
fn aim(screen: &SnapshotResult, locator: &Locator) -> Option<(Area, (i64, i64))> {
	let beside: Vec<RefEntry> = screen
		.beside
		.iter()
		.map(|(_, entry)| entry.clone())
		.collect();
	let (x, y) = closest(&beside, locator).first()?.bounds.center();
	let area = scroll_areas(screen)
		.into_iter()
		.rev()
		.find(|Area { place, .. }| {
			(place.x1..place.x2).contains(&x) || (place.y1..place.y2).contains(&y)
		})?;
	let Area { place, .. } = area;
	let (middle, height) = place.center();
	let across = if (place.x1..place.x2).contains(&x) {
		0
	} else {
		x - middle
	};

	let down = if (place.y1..place.y2).contains(&y) {
		0
	} else {
		y - height
	};

	Some((area, (across, down)))
}

/// Turns the wheel over the middle of `area`, so that what is `across` to the
/// right and `down` below comes there.
fn wheel(
	driver: &dyn ControlDriver,
	Area { place, step }: Area,
	(across, down): (i64, i64),
) -> Result<(), Error> {
	let step = step.max(1);
	// Rather a bit too far than a part of an item too little.
	let turn = |way: i64| way.signum() * ((way.abs() + step - 1) / step);
	let (x, y) = place.center();
	let [Point { x, y }] = on_focused_screen(driver, [Point { x, y }])?;
	send(
		driver,
		"scroll",
		&json!({ "x": x, "y": y, "deltaX": -turn(across), "deltaY": -turn(down) }),
	)
}

impl ExecutionContext {
	fn roll(&mut self, area: Area, way: (i64, i64)) -> Result<(), Error> {
		wheel(self.driver()?, area, way)?;
		self.acted();
		Ok(())
	}

	/// Scrolls `area`, or the largest part of the front window that scrolls, by
	/// `share` of its size, and returns whether anything moved.
	pub(super) fn scroll_by_wheel(
		&mut self,
		area: Option<Bounds>,
		direction: Direction,
		share: f64,
	) -> Result<bool, Error> {
		let (before, _) = self.read_settled(&SnapshotOptions::default(), false)?;
		let area = area.map_or_else(|| scroll_areas(&before)[0], Area::from);
		self.roll(area, distance(area.place, direction, share))?;
		let (after, _) = self.read_settled(&SnapshotOptions::default(), false)?;
		Ok(after.hash != before.hash)
	}

	/// Scrolls until the front window shows what `locator` names. Most lists
	/// tell where their rows are. The others are looked through, one part of
	/// the window after the other.
	pub(super) fn scroll_by_wheel_to(
		&mut self,
		locator: &Locator,
		direction: Option<Direction>,
	) -> Result<StepValue, Error> {
		let (mut screen, _) = self.read_settled(&SnapshotOptions::default(), false)?;

		for _ in 0..MAX_AIMS {
			if let Some(entry) = found_on(&screen, locator) {
				return Ok(is_at(entry));
			}

			let Some((area, way)) = aim(&screen, locator) else {
				break;
			};
			self.roll(area, way)?;
			(screen, _) = self.read_settled(&SnapshotOptions::default(), false)?;
		}

		let directions = match direction {
			Some(direction) => vec![direction],
			None => vec![Direction::Down, Direction::Up],
		};

		for area in scroll_areas(&screen) {
			for direction in &directions {
				if let Some(place) = self.look_through(area, *direction, locator)? {
					return Ok(place);
				}
			}
		}

		Err(not_found(locator))
	}

	/// Scrolls one part of the window to its end, unless what `locator` names
	/// shows up on the way.
	fn look_through(
		&mut self,
		area: Area,
		direction: Direction,
		locator: &Locator,
	) -> Result<Option<StepValue>, Error> {
		let mut last = String::new();

		for _ in 0..MAX_PAGES {
			let (screen, _) = self.read_settled(&SnapshotOptions::default(), false)?;

			if let Some(entry) = found_on(&screen, locator) {
				return Ok(Some(is_at(entry)));
			}

			if screen.hash == last {
				break;
			}

			last = screen.hash;
			self.roll(area, distance(area.place, direction, LOOKING))?;
		}

		Ok(None)
	}
}

fn is_at(entry: &RefEntry) -> StepValue {
	let (x, y) = entry.bounds.center();
	StepValue::text(format!("{} is at {x},{y}", snapshot::describe(entry)))
}
