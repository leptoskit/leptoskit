//! The mouse of a Mac: clicks, drags, and the wheel.
//!
//! These are the Mac driver's own commands. Of the W3C actions it takes only
//! the simplest: it never comes back from a move that follows a pause or
//! another move while the button is down.

use std::time::Duration;

use serde_json::Value;
use serde_json::json;

use super::ControlDriver;
use super::Error;
use super::ExecutionContext;
use super::Locator;
use super::Point;
use super::StepValue;
use super::mac;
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
/// to be picked up, such as marked text.
pub(super) const REST_MS: u64 = 200;

/// How long it stays down at the end, for what is under it to make room. Over a
/// folder of Finder it must not be long, or the folder opens.
const SETTLE_MS: u64 = 100;

/// How many points a second a drag moves at least and at most.
const SLOWEST: f64 = 50.0;
const FASTEST: f64 = 4000.0;

/// How often a list that has the row somewhere is scrolled towards it.
const MAX_AIMS: usize = 4;

/// How often a menu is scrolled at most to get to an item of it, and how long
/// it takes to come to rest.
const MAX_MENU_TURNS: usize = 8;
const MENU_TURN: Duration = Duration::from_millis(250);

/// How many pages `scroll_to` looks through in each part of a window.
const MAX_PAGES: usize = 40;

/// How much of a part of the window one turn of the wheel moves while
/// looking for something.
const LOOKING: f64 = 0.8;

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

/// Clicks an item of an open menu without crossing the names of other menus. A
/// long menu shows only some of its items, and is scrolled to the others.
pub(super) fn click_in_menu(driver: &dyn ControlDriver, x: i64, y: i64) -> Result<(), Error> {
	let mut tree = driver.source()?;
	let mut item = Point { x, y };
	let mut found = mac::menu_item_at(&tree, item);

	for _ in 0..MAX_MENU_TURNS {
		let Some(hidden) = found.filter(|item| item.way != 0) else {
			break;
		};
		wheel(driver, hidden.menu, (0, hidden.way))?;
		std::thread::sleep(MENU_TURN);
		tree = driver.source()?;
		found = mac::menu_item_again(&tree, hidden);
		let (x, y) = found.map_or((x, y), |item| item.place.center());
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
		let [Point { x, y }] = on_focused_screen(driver, [first])?;
		send(driver, "hover", &json!({ "x": x, "y": y }))?;
	}

	click(driver, item.x, item.y)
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

fn seconds(milliseconds: u64) -> f64 {
	Duration::from_millis(milliseconds).as_secs_f64()
}

/// The parts of the front window that scroll, the largest first, or else the
/// window itself. While a menu is open only that scrolls.
fn scroll_areas(screen: &SnapshotResult) -> Vec<Bounds> {
	let menu = screen
		.shown
		.iter()
		.filter(|entry| entry.role.as_deref() == Some("menuitem"))
		.map(|entry| entry.bounds)
		.reduce(Bounds::around);

	if let Some(menu) = menu {
		return vec![menu];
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

	areas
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
fn aim(screen: &SnapshotResult, locator: &Locator) -> Option<(Bounds, (i64, i64))> {
	let beside: Vec<RefEntry> = screen
		.beside
		.iter()
		.map(|(_, entry)| entry.clone())
		.collect();
	let (x, y) = closest(&beside, locator).first()?.bounds.center();
	let area = scroll_areas(screen)
		.into_iter()
		.rev()
		.find(|area| (area.x1..area.x2).contains(&x) || (area.y1..area.y2).contains(&y))?;
	let (middle, height) = area.center();
	let across = if (area.x1..area.x2).contains(&x) {
		0
	} else {
		x - middle
	};

	let down = if (area.y1..area.y2).contains(&y) {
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
	area: Bounds,
	(across, down): (i64, i64),
) -> Result<(), Error> {
	let (x, y) = area.center();
	let [Point { x, y }] = on_focused_screen(driver, [Point { x, y }])?;
	send(
		driver,
		"scroll",
		&json!({ "x": x, "y": y, "deltaX": -across, "deltaY": -down }),
	)
}

impl ExecutionContext {
	fn roll(&mut self, area: Bounds, way: (i64, i64)) -> Result<(), Error> {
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
		let area = area.unwrap_or_else(|| scroll_areas(&before)[0]);
		self.roll(area, distance(area, direction, share))?;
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
		area: Bounds,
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
			self.roll(area, distance(area, direction, LOOKING))?;
		}

		Ok(None)
	}
}

fn is_at(entry: &RefEntry) -> StepValue {
	let (x, y) = entry.bounds.center();
	StepValue::text(format!("{} is at {x},{y}", snapshot::describe(entry)))
}
