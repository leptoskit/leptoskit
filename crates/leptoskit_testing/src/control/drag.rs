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

use super::Error;
use super::ExecutionContext;
use super::Locator;
use super::Point;
use super::StepValue;
use super::TargetKind;
use super::device;
use super::snapshot::Bounds;

/// How long the finger rests before it moves: past the long press of every
/// platform, half a second at most.
const HOLD_MS: u64 = 800;

/// How long the move takes.
const MOVE_MS: u64 = 600;

const HELP: &str = "a drag starts and ends at \"@e3\" for a snapshot ref, any other string for \
                    visible text, or \"120,300\" for a point";

/// Where a drag starts or ends.
///
/// Documents write a point as `"120,300"`, `[120, 300]`, or
/// `{"x": 120, "y": 300}`, an element the way every step does, and a place
/// between two rows as `{"before": "@e3"}` or `{"after": "@e3"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum DragEnd {
	/// A point, in the coordinates of a snapshot.
	Point(Point),
	/// The middle of an element. What is dropped there can end up inside it.
	Element(Locator),
	/// The upper edge of a row, so between it and the one above.
	Before {
		/// The row.
		before: Locator,
	},
	/// The lower edge of a row, so between it and the one below.
	After {
		/// The row.
		after: Locator,
	},
}

/// The edge of an element at which something is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
	/// The upper one.
	Top,
	/// The lower one.
	Bottom,
}

/// An end of a drag as a driver takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DragSpot {
	/// A point on the screen, or in a website's window.
	Point(Point),
	/// A driver's element: its middle, or one of its edges.
	Element {
		/// The driver's id for it.
		id: String,
		/// The edge, where it isn't the middle.
		edge: Option<Edge>,
	},
}

impl Edge {
	/// The middle of this edge.
	pub(super) fn of(self, bounds: Bounds) -> Point {
		Point {
			x: i64::midpoint(bounds.x1, bounds.x2),
			y: match self {
				Self::Top => bounds.y1,
				Self::Bottom => bounds.y2,
			},
		}
	}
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
			Value::Object(mut fields) => {
				let beside = ["before", "after"]
					.into_iter()
					.find_map(|side| Some((side, fields.remove(side)?)));
				let (side, value) = beside.unwrap_or(("", Value::Object(fields)));
				let locator = serde_json::from_value(value).map_err(D::Error::custom)?;

				Ok(match side {
					"before" => Self::Before { before: locator },
					"after" => Self::After { after: locator },
					_ => Self::Element(locator),
				})
			}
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
				snapshot, `120,300` a point, and any other string visible text. A drag onto a row \
				can put things inside of it; to move something in a list, end at \
				`{\"before\": \"@e3\"}` or `{\"after\": \"@e3\"}`.",
			"anyOf": [
				element,
				point,
				{
					"type": "object",
					"properties": { "before": element },
					"required": ["before"],
					"additionalProperties": false
				},
				{
					"type": "object",
					"properties": { "after": element },
					"required": ["after"],
					"additionalProperties": false
				}
			],
		})
	}
}

/// One end of a drag, found on the screen.
struct Spot {
	place: DragSpot,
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
		if matches!(start, DragEnd::Before { .. } | DragEnd::After { .. }) {
			return Err(Error::Configuration(
				"a drag starts on what it picks up; `before` and `after` say where it ends"
					.to_owned(),
			));
		}

		let hold = hold_ms.unwrap_or(HOLD_MS);
		let duration = duration_ms.unwrap_or(MOVE_MS);

		// The start comes last. Looking for an element can put the keyboard
		// away, and the finger has to go down on what is there now.
		let to = self.drag_end(end, "to")?;
		let from = self.drag_end(start, "dragged")?;

		if self.target.kind == TargetKind::Android
			&& self.driver.is_none()
			&& let (&DragSpot::Point(start), &DragSpot::Point(end)) = (&from.place, &to.place)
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
			self.driver()?
				.drag(&from.place, &to.place, hold, duration)?;
		}

		Ok(StepValue::text(format!("{} {}", from.words, to.words)))
	}

	fn drag_end(&mut self, place: &DragEnd, verb: &str) -> Result<Spot, Error> {
		let (locator, edge, verb) = match place {
			DragEnd::Point(point) => {
				return Ok(Spot {
					place: DragSpot::Point(*point),
					words: format!("{verb} {},{}", point.x, point.y),
				});
			}
			DragEnd::Element(locator) => (locator, None, verb),
			DragEnd::Before { before } => (before, Some(Edge::Top), "before"),
			DragEnd::After { after } => (after, Some(Edge::Bottom), "after"),
		};

		if let Some(found) = self.find(locator)? {
			let point = edge.map_or_else(|| found.middle(), |edge| edge.of(found.bounds()));

			return Ok(Spot {
				place: DragSpot::Point(point),
				words: found.words(verb),
			});
		}

		Ok(Spot {
			place: DragSpot::Element {
				id: self.driver()?.element(locator)?,
				edge,
			},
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
			assert_eq!(read(written), Ok(DragEnd::Element(locator.clone())));
		}

		let row = Locator::Ref("@e3".to_owned());
		assert_eq!(
			read(json!({"before": "@e3"})),
			Ok(DragEnd::Before {
				before: row.clone()
			})
		);
		assert_eq!(
			read(json!({"after": "@e3"})),
			Ok(DragEnd::After { after: row })
		);

		assert!(read(json!(3)).unwrap_err().contains("@e3"));
		assert!(read(json!({"x": 120})).unwrap_err().contains('y'));
	}

	#[test]
	fn an_end_reads_back_what_it_writes() {
		for place in [
			DragEnd::Point(Point { x: 1, y: 2 }),
			DragEnd::Element(Locator::Text("Clock".to_owned())),
			DragEnd::Element(Locator::Ref("@e3".to_owned())),
			DragEnd::Before {
				before: Locator::Text("Clock".to_owned()),
			},
			DragEnd::After {
				after: Locator::Id("row-1".to_owned()),
			},
		] {
			assert_eq!(read(serde_json::to_value(&place).unwrap()), Ok(place));
		}
	}
}
