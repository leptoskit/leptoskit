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
use serde_json::Map;
use serde_json::Value;

use super::Error;
use super::ExecutionContext;
use super::Locator;
use super::Point;
use super::StepValue;
use super::TargetKind;
use super::apple;
use super::device;
use super::mac;
use super::snapshot::Bounds;
use super::snapshot::SnapshotOptions;

/// How long the finger rests before it moves: past the long press of every
/// platform, half a second at most. A web page on an iPhone needs 700.
const HOLD_MS: u64 = 800;

/// The same in an iPhone's apps, which lift a row after about 0.4 seconds and
/// open its menu a moment later. With the menu open, the row is dropped on one
/// of the menu's buttons, and in Reminders that was "Delete".
const HOLD_IN_APP_MS: u64 = 450;

/// How long the move takes.
const MOVE_MS: u64 = 600;

/// The part of a row's height by which a drop misses the edge of the row.
const INSET: i64 = 6;

const HELP: &str = "write \"@e3\" for a snapshot ref, \"120,300\" for a point, or visible text";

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
	/// Between a row and the one above.
	Before {
		/// The row.
		before: Locator,
	},
	/// Between a row and the one below.
	After {
		/// The row.
		after: Locator,
	},
}

/// The side of a row on which something is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
	/// Between it and the row above.
	Above,
	/// Between it and the row below.
	Below,
}

/// What is at one end of a drag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DragPlace {
	/// A part of the screen, or a point of it when it has no size.
	Bounds(Bounds),
	/// A driver's element, by the driver's id for it.
	Element(String),
}

/// An end of a drag as a driver takes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DragSpot {
	/// What is there.
	pub place: DragPlace,
	/// The side of it, where it isn't the middle.
	pub side: Option<Side>,
}

impl Side {
	/// The point at which `dragged` ends up on this side of `row`.
	///
	/// A list closes the gap that a dragged row leaves and opens one where it
	/// would land. Coming from above, that gap is above the edge between the two
	/// rows, and coming from below it is below. On the edge itself either of its
	/// neighbours can win.
	fn point(self, row: Bounds, dragged: Bounds) -> Point {
		let (x, middle) = row.center();
		let (from_x, from_y) = dragged.center();
		let same_list = (row.x1..=row.x2).contains(&from_x);
		let height = match dragged.y2 - dragged.y1 {
			0 => row.y2 - row.y1,
			height => height.min(row.y2 - row.y1),
		};
		let inset = (height / INSET).max(1);

		let y = match (self, same_list, from_y < middle) {
			(Self::Above, true, true) => row.y1 - inset,
			(Self::Above, ..) => row.y1 + inset,
			(Self::Below, true, false) => row.y2 + inset,
			(Self::Below, ..) => row.y2 - inset,
		};

		Point { x, y }
	}
}

/// The points at which a drag starts and ends.
pub(super) fn points(start: Bounds, end: Bounds, side: Option<Side>) -> (Point, Point) {
	let middle = |bounds: Bounds| {
		let (x, y) = bounds.center();

		Point { x, y }
	};

	(
		middle(start),
		side.map_or_else(|| middle(end), |side| side.point(end, start)),
	)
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

	fn from_fields(mut fields: Map<String, Value>) -> Result<Self, serde_json::Error> {
		if let Some(row) = fields.remove("before") {
			return serde_json::from_value(row).map(|before| Self::Before { before });
		}

		if let Some(row) = fields.remove("after") {
			return serde_json::from_value(row).map(|after| Self::After { after });
		}

		serde_json::from_value(Value::Object(fields)).map(Self::Element)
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
			Value::Object(fields) => Self::from_fields(fields).map_err(D::Error::custom),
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

fn hold_on_iphone(place: &DragPlace, pages: &[Bounds]) -> u64 {
	let on_page = pages.iter().any(|page| match place {
		DragPlace::Bounds(bounds) => apple::contains(*page, *bounds),
		DragPlace::Element(_) => true,
	});

	if on_page { HOLD_MS } else { HOLD_IN_APP_MS }
}

/// One end of a drag, found on the screen.
struct End {
	spot: DragSpot,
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

		let duration = duration_ms.unwrap_or(MOVE_MS);

		// The start comes last. Looking for an element can put the keyboard
		// away, and the finger has to go down on what is there now.
		let to = self.drag_end(end, "to")?;
		let from = self.drag_end(start, "dragged")?;
		let hold = hold_ms.map_or_else(|| self.hold_for(&from.spot.place), Ok)?;

		if self.target.kind == TargetKind::Android
			&& self.driver.is_none()
			&& let (&DragPlace::Bounds(start), &DragPlace::Bounds(end)) =
				(&from.spot.place, &to.spot.place)
		{
			let (start, end) = points(start, end, to.spot.side);

			device::drag_with_cache(
				&self.target,
				self.remote.as_ref(),
				start,
				end,
				hold,
				duration,
				self.tool_timeout() + Duration::from_millis(hold + duration),
				&mut self.android_cache,
			)?;
		} else {
			self.clicked = !matches!((start, end), (DragEnd::Point(_), DragEnd::Point(_)));
			self.driver()?.drag(&from.spot, &to.spot, hold, duration)?;
		}

		Ok(StepValue::text(format!("{} {}", from.words, to.words)))
	}

	/// How long the finger rests on what it picks up.
	fn hold_for(&mut self, place: &DragPlace) -> Result<u64, Error> {
		if self.target.kind == TargetKind::Macos {
			return Ok(super::mouse::REST_MS);
		}

		if !self.is_apple_phone() {
			return Ok(HOLD_MS);
		}

		// A point is dragged without a look at the screen.
		if self.seen.is_none() {
			self.read_tree(&SnapshotOptions::default(), false)?;
		}

		Ok(hold_on_iphone(place, &self.pages))
	}

	fn drag_end(&mut self, end: &DragEnd, verb: &str) -> Result<End, Error> {
		let (locator, side, verb) = match end {
			DragEnd::Point(Point { x, y }) => {
				return Ok(End {
					spot: DragSpot {
						place: DragPlace::Bounds(Bounds {
							x1: *x,
							y1: *y,
							x2: *x,
							y2: *y,
						}),
						side: None,
					},
					words: format!("{verb} {x},{y}"),
				});
			}
			DragEnd::Element(locator) => (locator, None, verb),
			DragEnd::Before { before } => (before, Some(Side::Above), "before"),
			DragEnd::After { after } => (after, Some(Side::Below), "after"),
		};

		let (place, words) = match self.find(locator)? {
			Some(found) if side.is_some() => (DragPlace::Bounds(found.bounds()), found.words(verb)),
			Some(found) if self.target.kind == TargetKind::Macos => {
				let row = found.touchable();
				let name = mac::name_in_row(&self.driver()?.source()?, row);
				(DragPlace::Bounds(name.unwrap_or(row)), found.words(verb))
			}
			Some(found) => (DragPlace::Bounds(found.touchable()), found.words(verb)),
			None => (
				DragPlace::Element(self.driver()?.element(locator)?),
				format!("{verb} {}", super::refs::name(locator)),
			),
		};

		Ok(End {
			spot: DragSpot { place, side },
			words,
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
	#[test]
	fn a_finger_rests_longer_on_a_web_page_than_in_an_app() {
		let at = |y: i64| {
			DragPlace::Bounds(Bounds {
				x1: 100,
				y1: y,
				x2: 100,
				y2: y,
			})
		};
		let page = Bounds {
			x1: 0,
			y1: 60,
			x2: 400,
			y2: 700,
		};

		assert_eq!(hold_on_iphone(&at(300), &[]), HOLD_IN_APP_MS);
		assert_eq!(hold_on_iphone(&at(300), &[page]), HOLD_MS);
		// The browser's own bar is a part of the app.
		assert_eq!(hold_on_iphone(&at(750), &[page]), HOLD_IN_APP_MS);
	}

	#[test]
	fn a_row_lands_in_the_gap_that_the_list_opens() {
		// Rows of 40 points, one below the other: 0, 1, 2 and so on.
		let row = |index: i64| Bounds {
			x1: 0,
			y1: index * 40,
			x2: 300,
			y2: (index + 1) * 40,
		};
		let lands = |from: i64, side: Side, to: i64| {
			let (start, end) = points(row(from), row(to), Some(side));
			assert_eq!(
				start,
				Point {
					x: 150,
					y: from * 40 + 20
				}
			);

			end.y.div_euclid(40)
		};

		// Down the list the other rows move up, so the gap is one row higher.
		assert_eq!(lands(0, Side::Below, 2), 2);
		assert_eq!(lands(0, Side::Above, 3), 2);
		// Up the list the rows above stay where they are.
		assert_eq!(lands(3, Side::Above, 1), 1);
		assert_eq!(lands(3, Side::Below, 0), 1);
	}

	#[test]
	fn what_comes_from_another_list_is_dropped_on_the_row() {
		let row = Bounds {
			x1: 0,
			y1: 100,
			x2: 100,
			y2: 180,
		};
		let card = Bounds {
			x1: 200,
			y1: 300,
			x2: 300,
			y2: 340,
		};

		assert_eq!(
			points(card, row, Some(Side::Below)).1,
			Point { x: 50, y: 174 }
		);
		assert_eq!(
			points(card, row, Some(Side::Above)).1,
			Point { x: 50, y: 106 }
		);
		assert_eq!(points(card, row, None).1, Point { x: 50, y: 140 });
	}
}
