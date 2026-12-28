//! Setting controls that hold a value but take no typing: an iPhone's picker
//! wheels and sliders, Android's sliders, and a Mac's sliders and pop-up menus.
//!
//! Swiping one to the right value takes many looks at the screen, so
//! `enter_text` sets it.

use std::time::Duration;
use std::time::Instant;

use super::Error;
use super::ExecutionContext;
use super::Locator;
use super::Point;
use super::StepValue;
use super::TargetKind;
use super::mouse;
use super::refs::Found;
use super::refs::POLL;
use super::refs::closest;
use super::refs::plain;
use super::snapshot;
use super::snapshot::Bounds;
use super::snapshot::RefEntry;
use super::snapshot::SnapshotOptions;

/// A native control as its driver knows it.
pub struct Control {
	/// The driver's id for it.
	pub id: String,
	pub bounds: Bounds,
	pub value: String,
}

const WHEEL: &str = "XCUIElementTypePickerWheel";
const SLIDER: &str = "XCUIElementTypeSlider";

/// How wide the thumb of a slider on a web page is, whose middle never gets to
/// the very ends of the track.
const THUMB: i64 = 28;

/// How far off a slider can be when `XCUITest` has set it.
const NEAR: f64 = 0.12;

/// How often its thumb is dragged after that.
const MAX_NUDGES: usize = 3;

/// How long a pop-up menu takes at most to show what was chosen.
const CHOSEN: Duration = Duration::from_secs(2);

impl ExecutionContext {
	/// Sets the control that was found to `wanted`, or answers nothing when it
	/// is something to type into.
	pub(super) fn adjust(
		&mut self,
		found: &Found,
		wanted: &str,
	) -> Result<Option<StepValue>, Error> {
		let role = found.entry().role.as_deref();
		let shown = match (self.target.kind, role) {
			(TargetKind::IosSimulator | TargetKind::IosDevice, Some("picker")) => {
				self.turn_wheel(found, wanted)?
			}
			(TargetKind::Macos, Some("popupbutton")) => self.choose(found, wanted)?,
			(
				TargetKind::IosSimulator | TargetKind::IosDevice | TargetKind::Macos,
				Some("slider"),
			) => self.slide(found, position(wanted)?)?,
			(TargetKind::Android, Some("slider")) => {
				self.touch_at(found, along(found.bounds(), position(wanted)?, 0))?;
				return Ok(Some(StepValue::text(format!(
					"set {}",
					snapshot::describe(found.entry())
				))));
			}
			_ => return Ok(None),
		};

		Ok(Some(StepValue::text(format!(
			"set {} to {shown:?}",
			snapshot::describe(found.entry())
		))))
	}

	fn slide(&mut self, found: &Found, position: f64) -> Result<String, Error> {
		let slider = only_one(self.driver()?.controls(SLIDER)?, found)?;

		if reads(&slider.value, position) {
			return Ok(slider.value);
		}

		let driver = self.driver()?;
		driver.set_control(&slider.id, &position.to_string())?;
		let mut value = driver.control_value(&slider.id)?;

		if value == slider.value {
			// One on a web page ignores that, but follows a touch on its track.
			self.touch_at(found, along(slider.bounds, position, THUMB))?;
			value = self.driver()?.control_value(&slider.id)?;
		} else {
			value = self.nudge(&slider, value, position)?;
		}

		if value != slider.value || near(&value, position).is_some() || reads(&value, position) {
			return Ok(value);
		}

		Err(Error::Configuration(format!(
			"{} stays at {value:?}; swipe from its thumb to the place it should be at",
			snapshot::describe(found.entry())
		)))
	}

	/// Drags the thumb the rest of the way, because `XCUITest` lets go of it a
	/// few percent off. In a page that scrolls the thumb follows only after
	/// some way, so what one drag loses the next one goes further.
	fn nudge(
		&mut self,
		slider: &Control,
		mut value: String,
		position: f64,
	) -> Result<String, Error> {
		let y = slider.bounds.center().1;
		let place = |share: f64| along(slider.bounds, share, THUMB);
		let mut lost = 0;

		for _ in 0..MAX_NUDGES {
			let Some(from) = near(&value, position).map(place) else {
				break;
			};
			let to = place(position) + lost;
			self.drag(Point { x: from, y }, Point { x: to, y })?;
			value = self.driver()?.control_value(&slider.id)?;
			let now = near(&value, position).map_or(place(position), place);
			lost = (to - from) - (now - from);
		}

		Ok(value)
	}

	/// Opens a pop-up menu and clicks the item that is named `wanted`.
	fn choose(&mut self, found: &Found, wanted: &str) -> Result<String, Error> {
		let shown = found.entry().value.clone().unwrap_or_default();

		if plain(&shown) == plain(wanted) {
			return Ok(shown);
		}

		let (x, y) = found.bounds().center();
		self.driver()?.tap_at(x, y)?;
		self.acted();
		let (menu, _) = self.read_settled(&SnapshotOptions::default(), false)?;
		let items: Vec<RefEntry> = menu
			.shown
			.into_iter()
			.filter(|entry| entry.role.as_deref() == Some("menuitem"))
			.collect();

		if let [item] = closest(&items, &Locator::Text(wanted.to_owned())).as_slice() {
			let (x, y) = item.bounds.center();
			mouse::click_in_menu(self.driver()?, x, y)?;
			self.acted();
			let chosen = item.label.clone().unwrap_or_default();
			self.expect_chosen(found, &chosen)?;
			return Ok(chosen);
		}

		self.press_key("escape")?;
		let names: Vec<_> = items
			.iter()
			.filter_map(|item| item.label.as_deref())
			.map(|name| format!("{name:?}"))
			.collect();
		Err(Error::Configuration(format!(
			"{} has no {wanted:?}; it has {}",
			snapshot::describe(found.entry()),
			names.join(", ")
		)))
	}

	/// Makes sure that a pop-up menu doesn't show what it did before. It may be
	/// gone, or show the choice in other words.
	fn expect_chosen(&mut self, found: &Found, chosen: &str) -> Result<(), Error> {
		let before = found.entry().value.as_deref();
		let deadline = Instant::now() + CHOSEN;

		loop {
			let (screen, _) = self.read_settled(&SnapshotOptions::default(), false)?;
			let now = screen
				.shown
				.iter()
				.find(|entry| entry.role == found.entry().role && entry.bounds == found.bounds())
				.and_then(|entry| entry.value.as_deref());

			if now.is_none() || now != before || now.map(plain) == Some(plain(chosen)) {
				return Ok(());
			}

			if Instant::now() >= deadline {
				return Err(Error::Timeout(format!(
					"{} still shows {:?} after a click on {chosen:?} in its menu",
					snapshot::describe(found.entry()),
					now.unwrap_or_default(),
				)));
			}

			std::thread::sleep(POLL);
		}
	}

	fn turn_wheel(&mut self, found: &Found, wanted: &str) -> Result<String, Error> {
		let wheel = only_one(self.driver()?.controls(WHEEL)?, found)?;
		let driver = self.driver()?;

		if shows(&wheel.value, wanted) {
			return Ok(wheel.value);
		}

		for title in wheel_titles(&wheel.value, wanted) {
			// A title the wheel doesn't have is no error: the wheel just stays.
			driver.set_control(&wheel.id, &title)?;
			let value = driver.control_value(&wheel.id)?;

			if shows(&value, wanted) {
				return Ok(value);
			}
		}

		Err(Error::Configuration(format!(
			"the wheel that shows {:?} has no {wanted:?}; swipe it to see which values it has",
			wheel.value
		)))
	}
}

/// The control at the place of the element that was found, or the only one
/// inside it: a picker holds its wheels.
fn only_one(controls: Vec<Control>, found: &Found) -> Result<Control, Error> {
	let place = found.bounds();
	let inside = |outer: &Bounds, inner: &Bounds| {
		let (x, y) = inner.center();
		(outer.x1..=outer.x2).contains(&x) && (outer.y1..=outer.y2).contains(&y)
	};
	let mut here: Vec<Control> = controls
		.into_iter()
		.filter(|control| inside(&place, &control.bounds))
		.collect();

	match here.len() {
		1 => Ok(here.remove(0)),
		0 => Err(Error::Configuration(format!(
			"{} can't be set to a value; tap or swipe it instead",
			snapshot::describe(found.entry())
		))),
		_ => {
			let values = here
				.iter()
				.map(|control| format!("{:?}", control.value))
				.collect::<Vec<_>>()
				.join(", ");
			Err(Error::Configuration(format!(
				"this picker has {} wheels, showing {values}; set each one by its own ref",
				here.len()
			)))
		}
	}
}

/// What the row of a wheel for `wanted` may be titled, likeliest first. A wheel
/// that reads "00 minutes" has rows titled "00", "05", "10".
fn wheel_titles(current: &str, wanted: &str) -> Vec<String> {
	let wanted = wanted.trim();
	let (shown, unit) = split_number(current);
	let (number, _) = split_number(wanted);
	let mut titles = Vec::new();

	if !shown.is_empty() && !number.is_empty() {
		let bare = number.trim_start_matches('0');
		let bare = if bare.is_empty() { "0" } else { bare };
		titles.push(format!("{bare:0>width$}", width = shown.len()));
		titles.push(bare.to_owned());
		titles.push(format!("{bare}{unit}"));
	}

	if !titles.iter().any(|title| title == wanted) {
		titles.push(wanted.to_owned());
	}
	titles.dedup();
	titles
}

/// Whether a wheel that reads `value` is where `wanted` says.
fn shows(value: &str, wanted: &str) -> bool {
	let (value, wanted) = (plain(value), plain(wanted));
	let (number, unit) = split_number(&value);
	let (wanted_number, wanted_unit) = split_number(&wanted);

	if number.is_empty() || wanted_number.is_empty() {
		return value == wanted;
	}

	number.trim_start_matches('0') == wanted_number.trim_start_matches('0')
		&& (wanted_unit.is_empty() || wanted_unit == unit)
}

fn split_number(value: &str) -> (&str, &str) {
	let end = value
		.find(|letter: char| !letter.is_ascii_digit())
		.unwrap_or(value.len());
	value.split_at(end)
}

/// Where on a slider `position` is, from its left end.
fn along(track: Bounds, position: f64, thumb: i64) -> i64 {
	let length = (track.x2 - track.x1 - thumb).max(0);
	#[expect(
		clippy::cast_possible_truncation,
		clippy::cast_precision_loss,
		reason = "a place on a screen"
	)]
	let part = (length as f64 * position).round() as i64;
	track.x1 + thumb / 2 + part
}

/// Whether a slider's value is `position` in percent, give or take one.
fn reads(value: &str, position: f64) -> bool {
	value
		.trim()
		.trim_end_matches('%')
		.trim()
		.parse::<f64>()
		.is_ok_and(|value| (value - position * 100.0).abs() <= 1.0)
}

/// Where a slider that was just set stands instead of at `position`, when it is
/// close: its value says so in percent or as a part of one.
fn near(value: &str, position: f64) -> Option<f64> {
	let number: f64 = value.trim().trim_end_matches('%').trim().parse().ok()?;
	[number / 100.0, number]
		.into_iter()
		.find(|share| (share - position).abs() <= NEAR)
		.filter(|_| !reads(value, position))
}

/// A slider's position from 0 to 1, from `70%`, `70`, or `0.7`.
fn position(wanted: &str) -> Result<f64, Error> {
	let text = wanted.trim();
	let percent = text.strip_suffix('%').map(str::trim);
	percent
		.unwrap_or(text)
		.parse::<f64>()
		.ok()
		.map(|number| {
			if percent.is_some() || number > 1.0 {
				number / 100.0
			} else {
				number
			}
		})
		.filter(|position| (0.0..=1.0).contains(position))
		.ok_or_else(|| {
			Error::Configuration(format!(
				"a slider is set to a part of its length, such as 70%, not {wanted:?}"
			))
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_wheel_is_set_by_its_number_alone() {
		assert_eq!(wheel_titles("21 o’clock", "15")[0], "15");
		assert_eq!(wheel_titles("00 minutes", "5")[0], "05");
		assert_eq!(wheel_titles("12", "7"), ["07", "7"]);
		assert!(shows("05 minutes", "5"));
		assert!(shows("00 minutes", "0"));
		assert!(!shows("15 o’clock", "5"));
	}

	#[test]
	fn a_wheels_own_words_are_kept() {
		assert_eq!(wheel_titles("21 o’clock", "15 o'clock")[0], "15");
		assert!(shows("15 o’clock", "15 o'clock"));
		assert_eq!(wheel_titles("AM", "PM"), ["PM"]);
		assert_eq!(wheel_titles("Today", "Thu 14 Jan"), ["Thu 14 Jan"]);
		assert!(!shows("2 days", "2 weeks"));
	}

	#[test]
	fn a_slider_is_touched_where_its_thumb_should_be() {
		let track = Bounds {
			x1: 18,
			y1: 211,
			x2: 388,
			y2: 228,
		};
		assert_eq!(along(track, 0.0, THUMB), 32);
		assert_eq!(along(track, 1.0, THUMB), 374);
		assert_eq!(along(track, 0.5, 0), 203);
		assert!(reads("70.00", 0.7));
		assert!(reads("70 %", 0.7));
		assert!(!reads("20.00", 0.7));
		assert!(!reads("quiet", 0.7));
	}

	#[test]
	fn a_slider_that_was_set_a_little_off_is_taken_the_rest_of_the_way() {
		let near = |value: &str| near(value, 0.35).map(|share| (share * 100.0).round());

		assert_eq!(near("38.356686"), Some(38.0));
		assert_eq!(near("31%"), Some(31.0));
		assert_eq!(near("0.38"), Some(38.0));
		assert_eq!(near("35.4"), None);
		// A volume from 0 to 11 doesn't tell where its thumb is.
		assert_eq!(near("4"), None);
		assert_eq!(near("quiet"), None);
	}

	#[test]
	fn a_slider_takes_a_percentage_or_a_fraction() {
		for (text, expected) in [
			("70%", 0.7),
			("70", 0.7),
			("0.7", 0.7),
			("1", 1.0),
			("1%", 0.01),
		] {
			assert!((position(text).unwrap() - expected).abs() < 1e-9, "{text}");
		}
		assert!(position("loud").is_err());
		assert!(position("170%").is_err());
	}
}
