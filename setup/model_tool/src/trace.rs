//! What somebody saw in each picture of one thing: where the marks of a basis are, the
//! outline against the background, and about where the camera stood. A view that is held
//! out moves nothing and says how well the rest was understood.
use crate::{
	lens::Stand,
	strict::{self, Fault, join},
};
use glam::DVec2;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const VERSION: u32 = 1;
pub const VIEWS: [usize; 2] = [2, 8];
pub const MAX_HELD_OUT: usize = 8;
/// Fewer leave a camera free to slide.
pub const LEAST_MARKS: usize = 6;
pub const OUTLINE: [usize; 2] = [8, 4096];
/// Places along an outline that a fit compares, evenly spaced.
pub const SAMPLES: usize = 256;
const SIDE: [u32; 2] = [16, 16_384];
const FOV_DEG: [f64; 2] = [1., 120.];

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Traces {
	version: u32,
	pub views: Vec<View>,
	#[serde(default)]
	pub held_out: Vec<View>,
}

/// One traced picture. Pixels are measured from its top left corner.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct View {
	pub name: String,
	pub size_px: [u32; 2],
	/// About where the camera stood. The fit moves it from here, and not far.
	pub camera: Stand,
	/// One entry for each mark of the basis, null where the mark is hidden.
	pub marks_px: Vec<Option<[f64; 2]>>,
	/// The closed outline of the whole thing, in order and either way round.
	pub outline_px: Vec<[f64; 2]>,
}

/// A view in picture heights from the middle of the picture.
#[derive(Clone, Debug)]
pub struct Drawn {
	/// The index of each visible mark, and where it is.
	pub marks: Vec<(usize, DVec2)>,
	pub outline: Vec<DVec2>,
	/// Evenly spaced places on the outline, with the way out of it at each.
	pub samples: Vec<(DVec2, DVec2)>,
}

impl Traces {
	pub fn new(views: Vec<View>, held_out: Vec<View>) -> Self {
		Self {
			version: VERSION,
			views,
			held_out,
		}
	}

	pub fn read(bytes: &[u8]) -> Result<Self, Fault> {
		let text = std::str::from_utf8(bytes).map_err(|_| Fault::at("", "it is not UTF-8 text"))?;
		let traces: Self = strict::parse(text).and_then(strict::read)?;
		traces.check()?;
		Ok(traces)
	}

	fn check(&self) -> Result<(), Fault> {
		if self.version != VERSION {
			return Err(Fault::at("version", "this tool reads traces of version 1"));
		}

		let [low, high] = VIEWS;

		if !(low..=high).contains(&self.views.len()) {
			return Err(Fault::at(
				"views",
				format!("{} views; trace {low} to {high}", self.views.len()),
			));
		}

		if self.held_out.len() > MAX_HELD_OUT {
			return Err(Fault::at(
				"heldOut",
				format!("more than {MAX_HELD_OUT} views are held out"),
			));
		}

		let mut names = BTreeSet::new();

		for (path, view) in self.paths() {
			view.check().map_err(|fault| fault.under(&path))?;

			if !names.insert(&view.name) {
				return Err(Fault::at(
					join(&path, "name"),
					"another view already has this name",
				));
			}
		}

		Ok(())
	}

	/// Every view with its path in the file, those that are fitted first.
	pub fn paths(&self) -> impl Iterator<Item = (String, &View)> {
		let fitted = self.views.iter().enumerate();
		let held = self.held_out.iter().enumerate();
		fitted
			.map(|(index, view)| (format!("views[{index}]"), view))
			.chain(held.map(|(index, view)| (format!("heldOut[{index}]"), view)))
	}
}

impl View {
	fn check(&self) -> Result<(), Fault> {
		if self.name.is_empty() || self.name.chars().any(char::is_control) {
			return Err(Fault::at("name", "a view needs a printable name"));
		}

		let [low, high] = SIDE;

		if !self.size_px.iter().all(|side| (low..=high).contains(side)) {
			return Err(Fault::at(
				"sizePx",
				format!("each side must be {low} to {high}"),
			));
		}

		let Stand {
			yaw_deg,
			pitch_deg,
			roll_deg,
			fov_y_deg,
			target_m,
		} = self.camera;
		let turns = [yaw_deg, pitch_deg, roll_deg];

		if turns.iter().any(|turn| turn.is_nan() || turn.abs() > 360.)
			|| pitch_deg.abs() >= 90.
			|| !(FOV_DEG[0]..=FOV_DEG[1]).contains(&fov_y_deg)
			|| target_m.is_some_and(|target| !target.iter().all(|axis| axis.is_finite()))
		{
			return Err(Fault::at(
				"camera",
				"turns must be within 360 degrees, pitch within 90 and fovYDeg 1 to 120",
			));
		}

		let visible = self.marks_px.iter().flatten().count();

		if visible < LEAST_MARKS {
			return Err(Fault::at(
				"marksPx",
				format!("{visible} marks are visible; a camera needs {LEAST_MARKS}"),
			));
		}

		let [low, high] = OUTLINE;

		if !(low..=high).contains(&self.outline_px.len()) {
			return Err(Fault::at(
				"outlinePx",
				format!("{} points; give {low} to {high}", self.outline_px.len()),
			));
		}

		if area(&self.drawn().outline).abs() > 0. {
			return Ok(());
		}

		Err(Fault::at("outlinePx", "the outline encloses nothing"))
	}

	/// This view in the units of a camera.
	pub fn drawn(&self) -> Drawn {
		let [width, height] = self.size_px.map(f64::from);
		let place =
			|[x, y]: [f64; 2]| DVec2::new((x - width / 2.) / height, (height / 2. - y) / height);
		let marks = self.marks_px.iter().enumerate();
		let outline: Vec<_> = self.outline_px.iter().copied().map(place).collect();
		Drawn {
			marks: marks
				.filter_map(|(mark, seen)| seen.map(|seen| (mark, place(seen))))
				.collect(),
			samples: samples(&outline),
			outline,
		}
	}
}

/// What a closed line encloses, positive when it runs anticlockwise.
fn area(line: &[DVec2]) -> f64 {
	let next = line.iter().cycle().skip(1);
	line.iter()
		.zip(next)
		.fold(0., |sum, (a, b)| sum + a.perp_dot(*b))
		/ 2.
}

// The way out is square to the line. Which of the two sides that is follows from the way
// the whole line runs.
fn samples(line: &[DVec2]) -> Vec<(DVec2, DVec2)> {
	let sides: Vec<_> = line
		.iter()
		.zip(line.iter().cycle().skip(1))
		.map(|(&from, &to)| (from, to - from))
		.collect();
	let length = sides.iter().fold(0., |sum, (_, side)| sum + side.length());
	let turn = area(line).signum();
	let mut found = Vec::with_capacity(SAMPLES);
	let mut behind = 0.;
	let mut side = 0;

	for index in 0..SAMPLES {
		let along = length * (index as f64 + 0.5) / SAMPLES as f64;

		while side + 1 < sides.len() && behind + sides[side].1.length() < along {
			behind += sides[side].1.length();
			side += 1;
		}

		let (from, way) = sides[side];
		let way_on = way.normalize_or_zero();
		let out = DVec2::new(way_on.y, -way_on.x) * turn;
		found.push((from + way_on * (along - behind), out));
	}

	found
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn samples_are_even_and_face_out() {
		let mut square = vec![
			DVec2::new(0., 0.),
			DVec2::new(1., 0.),
			DVec2::new(1., 1.),
			DVec2::new(0., 1.),
		];
		assert!((area(&square) - 1.).abs() < 1e-12);

		for _ in 0..2 {
			let samples = samples(&square);
			assert_eq!(samples.len(), SAMPLES);

			for (place, out) in samples {
				let way = place - DVec2::splat(0.5);
				assert!(way.dot(out) > 0.49, "{place} faces {out}");
			}

			square.reverse();
		}
	}
}
