//! Picking something up and putting it down elsewhere.
//!
//! A swipe moves at once, which scrolls the page. A phone picks up an app's
//! icon or a row of a list only after the finger has rested on it, so a drag
//! rests first, moves, and rests again before it lets go.

use std::time::Duration;

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::de::Error as _;
use serde_json::Value;
use serde_json::json;

use super::Error;
use super::ExecutionContext;
use super::Locator;
use super::Point;
use super::StepValue;
use super::TargetKind;
use super::device;
use super::gestures;

/// How long the finger rests before it moves: past the long press of every
/// platform, half a second at most.
const HOLD_MS: u64 = 800;

/// How long the move takes.
const MOVE_MS: u64 = 600;

const HELP: &str = "a drag starts and ends at \"@e3\" for a snapshot ref, any other string for \
                    visible text, or \"120,300\" for a point";

/// Where a drag starts or ends: a point, or the middle of an element.
///
/// Documents write a point as `"120,300"`, `[120, 300]`, or
/// `{"x": 120, "y": 300}`, and an element the way every step does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum DragEnd {
	/// A point, in the coordinates of a snapshot.
	Point(Point),
	/// The middle of an element.
	Element(Locator),
}

impl DragEnd {
	/// Reads the short form: `120,300` is a point, and anything else is what
	/// [`Locator::from_short`] takes it for.
	#[must_use]
	pub fn from_short(text: &str) -> Self {
		let point = text.split_once(',').and_then(|(x, y)| {
			Some(Point {
				x: x.trim().parse().ok()?,
				y: y.trim().parse().ok()?,
			})
		});

		point.map_or_else(|| Self::Element(Locator::from_short(text)), Self::Point)
	}
}

impl<'de> Deserialize<'de> for DragEnd {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		match Value::deserialize(deserializer)? {
			Value::String(text) => Ok(Self::from_short(&text)),
			value if value.is_array() || value.get("x").is_some() || value.get("y").is_some() => {
				serde_json::from_value(value)
					.map(Self::Point)
					.map_err(D::Error::custom)
			}
			value @ Value::Object(_) => serde_json::from_value(value)
				.map(Self::Element)
				.map_err(D::Error::custom),
			_ => Err(D::Error::custom(HELP)),
		}
	}
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for DragEnd {
	fn schema_name() -> std::borrow::Cow<'static, str> {
		"DragEnd".into()
	}

	fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
		let point = generator.subschema_for::<Point>();
		let element = generator.subschema_for::<Locator>();
		schemars::json_schema!({
			"description": "Where a drag starts or ends. A string: `@e3` is a ref from the last \
				snapshot, `120,300` a point, and any other string visible text. Or an object.",
			"anyOf": [element, point],
		})
	}
}

/// One end of a drag, found on the screen.
struct Spot {
	/// Where the driver's pointer goes: a point, or the middle of its element.
	target: Value,
	/// The point, which is all that `adb` can be told.
	point: Option<Point>,
	/// `to` or `dragged`, and what is there.
	words: String,
}

impl ExecutionContext {
	pub(super) fn pick_and_drop(
		&mut self,
		start: &DragEnd,
		end: &DragEnd,
		hold_ms: Option<u64>,
		duration_ms: Option<u64>,
	) -> Result<StepValue, Error> {
		let hold = hold_ms.unwrap_or(HOLD_MS);
		let duration = duration_ms.unwrap_or(MOVE_MS);

		// The start comes last. Looking for an element can put the keyboard
		// away, and the finger has to go down on what is there now.
		let to = self.drag_end(end, "to")?;
		let from = self.drag_end(start, "dragged")?;

		if self.target.kind == TargetKind::Android
			&& self.driver.is_none()
			&& let (Some(start), Some(end)) = (from.point, to.point)
		{
			device::drag(
				&self.target,
				self.remote.as_ref(),
				start,
				end,
				hold,
				duration,
				self.tool_timeout() + Duration::from_millis(hold + duration),
			)?;
		} else {
			let driver = self.driver()?;
			driver.perform_actions(&gestures::drag_actions(
				driver.dragging_pointer(),
				&from.target,
				&to.target,
				hold,
				duration,
			)?)?;
		}

		Ok(StepValue::text(format!("{} {}", from.words, to.words)))
	}

	fn drag_end(&mut self, place: &DragEnd, verb: &str) -> Result<Spot, Error> {
		let at = |point: Point| json!({ "x": point.x, "y": point.y });
		let locator = match place {
			DragEnd::Point(point) => {
				return Ok(Spot {
					target: at(*point),
					point: Some(*point),
					words: format!("{verb} {},{}", point.x, point.y),
				});
			}
			DragEnd::Element(locator) => locator,
		};

		if let Some(found) = self.find(locator)? {
			let point = found.middle();
			return Ok(Spot {
				target: at(point),
				point: Some(point),
				words: found.words(verb),
			});
		}

		let element = self.driver()?.element(locator)?;

		Ok(Spot {
			target: json!({
				"origin": { crate::webdriver::ELEMENT_KEY: element },
				"x": 0,
				"y": 0
			}),
			point: None,
			words: format!("{verb} {}", super::refs::name(locator)),
		})
	}
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	fn read(value: Value) -> Result<DragEnd, String> {
		serde_json::from_value(value).map_err(|error| error.to_string())
	}

	#[test]
	fn an_end_is_a_point_or_an_element() {
		let point = DragEnd::Point(Point { x: 120, y: 300 });

		for written in [
			json!("120,300"),
			json!("120, 300"),
			json!([120, 300]),
			json!({"x": 120, "y": 300}),
		] {
			assert_eq!(read(written), Ok(point.clone()));
		}

		for (written, locator) in [
			(json!("@e3"), Locator::Ref("@e3".to_owned())),
			(json!("Clock"), Locator::Text("Clock".to_owned())),
			// A name with a comma in it is still a name.
			(
				json!("Paris, France"),
				Locator::Text("Paris, France".to_owned()),
			),
			(
				json!({"by": "id", "value": "row-1"}),
				Locator::Id("row-1".to_owned()),
			),
		] {
			assert_eq!(read(written), Ok(DragEnd::Element(locator)));
		}

		assert!(read(json!(3)).unwrap_err().contains("@e3"));
		assert!(read(json!({"x": 120})).unwrap_err().contains('y'));
	}

	#[test]
	fn an_end_reads_back_what_it_writes() {
		for place in [
			DragEnd::Point(Point { x: 1, y: 2 }),
			DragEnd::Element(Locator::Text("Clock".to_owned())),
			DragEnd::Element(Locator::Ref("@e3".to_owned())),
		] {
			assert_eq!(read(serde_json::to_value(&place).unwrap()), Ok(place));
		}
	}
}
