//! Moving through what doesn't fit on the screen.

use std::time::Duration;

use serde::Deserialize;
use serde::Serialize;
use serde_json::json;

use super::Error;
use super::ExecutionContext;
use super::Locator;
use super::Point;
use super::StepValue;
use super::TargetKind;
use super::device;
use super::refs::closest;
use super::refs::way_to;
use super::snapshot::Bounds;
use super::snapshot::RefEntry;
use super::snapshot::SnapshotOptions;
use super::snapshot::SnapshotResult;

/// How far through a long list `scroll_to` looks before it gives up.
const MAX_SCROLLS: usize = 40;

/// A drag slow enough that the content stops where the finger does.
const DRAG_MS: u64 = 500;

/// Which part of the content to move towards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Direction {
	/// Towards the start of the page.
	Up,
	/// Towards the end of the page.
	Down,
	/// Towards what is left of the screen.
	Left,
	/// Towards what is right of the screen.
	Right,
}

impl Direction {
	const fn as_str(self) -> &'static str {
		match self {
			Self::Up => "up",
			Self::Down => "down",
			Self::Left => "left",
			Self::Right => "right",
		}
	}

	/// The drag that reveals this part of the content of `area`: the finger
	/// moves the other way.
	fn drag(self, area: Bounds, share: f64) -> (Point, Point) {
		let (x, y) = area.center();
		let half = |length: i64| ((length as f64) * share.clamp(0.05, 0.8) / 2.0).round() as i64;

		let (dx, dy) = match self {
			Self::Up => (0, -half(area.y2 - area.y1)),
			Self::Down => (0, half(area.y2 - area.y1)),
			Self::Left => (-half(area.x2 - area.x1), 0),
			Self::Right => (half(area.x2 - area.x1), 0),
		};

		(
			Point {
				x: x + dx,
				y: y + dy,
			},
			Point {
				x: x - dx,
				y: y - dy,
			},
		)
	}
}

/// The part of the screen a scroll drags over, clear of the bars at its edges
/// and of the keyboard.
fn page(screen: &SnapshotResult) -> Bounds {
	let bottom = screen
		.keyboard
		.map_or(screen.height * 9 / 10, |keyboard| keyboard.y1);
	Bounds {
		x1: screen.width / 20,
		y1: screen.height / 10,
		x2: screen.width * 19 / 20,
		y2: bottom.max(screen.height / 4),
	}
}

/// Whether an element's name, value, or id has what `locator` asks for.
/// Scrolling looks for a part of the name, because a row's name is often all of
/// its text.
fn mentions(entry: &RefEntry, locator: &Locator) -> bool {
	let has = |field: &Option<String>, text: &str| {
		field
			.as_deref()
			.is_some_and(|field| field.to_lowercase().contains(&text.trim().to_lowercase()))
	};

	match locator {
		Locator::Text(text) => has(&entry.label, text) || has(&entry.value, text),
		Locator::Id(id) | Locator::AccessibilityId(id) => entry.id.as_deref() == Some(id.as_str()),
		_ => false,
	}
}

/// What the screen shows of what `locator` names. A name that is further on is
/// meant more likely than a sentence here that has the word.
pub(super) fn found_on<'a>(screen: &'a SnapshotResult, locator: &Locator) -> Option<&'a RefEntry> {
	let named = closest(&screen.shown, locator);
	let is_beside = way_to(screen, locator).is_some();
	let open = || screen.shown.iter().filter(|entry| !entry.covered);

	open()
		.find(|entry| named.contains(entry))
		.or_else(|| open().find(|entry| !is_beside && mentions(entry, locator)))
}

pub(super) fn not_found(locator: &Locator) -> Error {
	let what = match locator {
		Locator::Text(text) => format!("the text {text:?}"),
		Locator::Id(id) | Locator::AccessibilityId(id) => format!("the id {id:?}"),
		_ => "that".to_owned(),
	};

	Error::Timeout(format!(
		"scrolled to the end without finding {what}; take a snapshot to see where the screen is \
		 now"
	))
}

impl ExecutionContext {
	pub(super) fn drag(&mut self, start: Point, end: Point) -> Result<(), Error> {
		if self.reads_tree() && self.target.kind == TargetKind::Android {
			device::swipe_with_cache(
				&self.target,
				self.remote.as_ref(),
				start,
				end,
				Some(DRAG_MS),
				self.tool_timeout(),
				&mut self.android_cache,
			)?;
			// The content settles after the finger is gone.
			std::thread::sleep(Duration::from_millis(300));

			return Ok(());
		}

		self.driver()?.pan(start, end, DRAG_MS)
	}

	/// Scrolls the page, or the element that `within` names, by a share of its
	/// size.
	pub(super) fn scroll(
		&mut self,
		direction: Direction,
		within: Option<&Locator>,
		pages: Option<f64>,
	) -> Result<StepValue, Error> {
		let share = pages.unwrap_or(0.6);

		if !(share.is_finite() && share > 0.0) {
			return Err(Error::Configuration(
				"pages must be a positive number".to_owned(),
			));
		}

		if self.target.kind == TargetKind::Web {
			let moved = self.driver()?.execute(
				"const [x, y] = arguments[0]; const page = document.scrollingElement; const at = \
				 [page.scrollLeft, page.scrollTop]; page.scrollBy({left: x * innerWidth, top: y * \
				 innerHeight, behavior: 'instant'}); return at[0] !== page.scrollLeft || at[1] \
				 !== page.scrollTop;",
				&match direction {
					Direction::Up => json!([0, -share]),
					Direction::Down => json!([0, share]),
					Direction::Left => json!([-share, 0]),
					Direction::Right => json!([share, 0]),
				},
			)?;

			return Ok(scrolled(direction, moved == json!(true)));
		}

		let area = match within {
			None => None,
			Some(locator) => Some(
				self.find(locator)?
					.ok_or_else(|| {
						Error::Configuration(
							"scroll within an element by its snapshot ref".to_owned(),
						)
					})?
					.bounds(),
			),
		};

		if self.target.kind == TargetKind::Macos {
			return self
				.scroll_by_wheel(area, direction, share)
				.map(|moved| scrolled(direction, moved));
		}

		let (before, _) = self.read_settled(&SnapshotOptions::default(), false)?;
		let area = area.unwrap_or_else(|| page(&before));
		let mut left = share;

		while left > 0.0 {
			let (start, end) = direction.drag(area, left.min(0.8));
			self.drag(start, end)?;
			left -= 0.8;
		}

		let (after, _) = self.read_screen(&SnapshotOptions::default(), false)?;
		Ok(scrolled(direction, after.hash != before.hash))
	}

	/// Scrolls until the screen shows what `locator` names: down to the end and
	/// then up to the start, or only in the given direction.
	pub(super) fn scroll_to(
		&mut self,
		locator: &Locator,
		direction: Option<Direction>,
	) -> Result<StepValue, Error> {
		if matches!(
			locator,
			Locator::Ref(_) | Locator::Css(_) | Locator::Xpath(_)
		) {
			return Err(Error::Configuration(
				"scroll_to looks for a `text` or an `id`; what a ref names is on the screen already"
					.to_owned(),
			));
		}

		if self.target.kind == TargetKind::Macos {
			return self.scroll_by_wheel_to(locator, direction);
		}

		let (mut screen, _) = self.read_settled(&SnapshotOptions::default(), false)?;
		// The name itself further on is meant more likely than a sentence here
		// that has the word.
		let way = way_to(&screen, locator).filter(|_| closest(&screen.shown, locator).is_empty());

		let directions = match direction.or(way) {
			Some(one) => vec![one],
			None => vec![Direction::Down, Direction::Up],
		};

		for direction in directions {
			for _ in 0..MAX_SCROLLS {
				let area = page(&screen);

				if let Some(entry) = found_on(&screen, locator) {
					let (x, y) = entry.bounds.center();
					// Out from under a bar at the edge, if there is more to
					// scroll.
					let text = format!("{} is at {x},{y}", super::snapshot::describe(entry));
					let nudge = if y > area.y2 {
						Some(Direction::Down)
					} else if y < area.y1 {
						Some(Direction::Up)
					} else {
						None
					};

					if let Some(nudge) = nudge.filter(|nudge| *nudge == direction) {
						let (start, end) = nudge.drag(area, 0.2);
						self.drag(start, end)?;
						return Ok(StepValue::text(format!(
							"{} is on the screen",
							super::snapshot::describe(entry)
						)));
					}

					return Ok(StepValue::text(text));
				}

				let (start, end) = direction.drag(area, 0.6);
				self.drag(start, end)?;
				let (next, _) = self.read_screen(&SnapshotOptions::default(), false)?;
				let moved = next.hash != screen.hash;
				screen = next;

				if !moved {
					break;
				}
			}
		}

		Err(not_found(locator))
	}

	/// Goes back one page: Android's back button, the browser's, an iPhone
	/// app's own back button or edge swipe, or a Mac's key for it.
	pub(super) fn back(&mut self) -> Result<StepValue, Error> {
		match self.target.kind {
			TargetKind::Android => {
				device::key_with_cache(
					&self.target,
					self.remote.as_ref(),
					"BACK",
					self.tool_timeout(),
					&mut self.android_cache,
				)?;
				Ok(StepValue::default())
			}
			TargetKind::IosSimulator | TargetKind::IosDevice => {
				let (screen, _) = self.read_settled(&SnapshotOptions::default(), false)?;

				if let Some(button) = screen
					.shown
					.iter()
					.find(|entry| entry.id.as_deref() == Some("BackButton"))
				{
					let (x, y) = button.bounds.center();
					self.driver()?.tap_at(x, y)?;
					return Ok(StepValue::text(format!(
						"tapped {} at {x},{y}",
						super::snapshot::describe(button)
					)));
				}

				let y = screen.height / 2;
				self.driver()?.pan(
					Point { x: 1, y },
					Point {
						x: screen.width * 4 / 5,
						y,
					},
					300,
				)?;
				Ok(StepValue::text(
					"swiped from the left edge; this page has no back button".to_owned(),
				))
			}
			TargetKind::Web => {
				self.driver()?
					.execute("history.back()", &serde_json::Value::Null)?;
				Ok(StepValue::default())
			}
			TargetKind::Macos => {
				self.press_key("cmd+[")?;
				Ok(StepValue::text(
					"pressed cmd+[, which goes back in Finder, Safari, and most apps that have \
					 pages"
						.to_owned(),
				))
			}
			kind => Err(Error::Configuration(format!(
				"{} apps have no common way back; press a key or tap a button instead",
				kind.as_str()
			))),
		}
	}
}

fn scrolled(direction: Direction, moved: bool) -> StepValue {
	StepValue::text(if moved {
		format!("scrolled {}", direction.as_str())
	} else {
		format!(
			"nothing moved: this is the end, or what the finger touched doesn't scroll {}",
			direction.as_str()
		)
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	const PHONE: Bounds = Bounds {
		x1: 0,
		y1: 100,
		x2: 400,
		y2: 700,
	};

	#[test]
	fn the_finger_moves_against_the_direction() {
		let (start, end) = Direction::Down.drag(PHONE, 0.5);
		assert_eq!((start.x, start.y), (200, 550));
		assert_eq!((end.x, end.y), (200, 250));
		let (start, end) = Direction::Right.drag(PHONE, 0.5);
		assert_eq!((start.x, end.x), (300, 100));
		assert_eq!(start.y, end.y);
	}

	#[test]
	fn a_drag_stays_inside_its_area() {
		for direction in [
			Direction::Up,
			Direction::Down,
			Direction::Left,
			Direction::Right,
		] {
			let (start, end) = direction.drag(PHONE, 5.0);

			for point in [start, end] {
				assert!((PHONE.x1..PHONE.x2).contains(&point.x), "{point:?}");
				assert!((PHONE.y1..PHONE.y2).contains(&point.y), "{point:?}");
			}
		}
	}
}
