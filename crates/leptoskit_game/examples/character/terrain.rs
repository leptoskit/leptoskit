//! Ground to walk on, and where its surface is.

use glam::Quat;
use glam::Vec3;
use leptoskit_game::Collider;
use leptoskit_game::Transform3d;
use leptoskit_game::World;

/// Half the size of the largest pieces of ground, in metres.
const FAR: f32 = 30.0;
/// How thick they are, half of it.
const THICK: f32 = 0.5;

/// Something to walk on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Terrain {
	Flat,
	/// Rises towards `+Z` by this many degrees.
	Slope(f32),
	/// Goes up by this many metres past `z`.
	Step {
		rise: f32,
		from: f32,
	},
	/// Tiles of a quarter of a metre, up to `depth` metres deep, as ground full
	/// of prints is. It rises towards `+Z` by so many degrees.
	Prints {
		depth: f32,
		slope: f32,
	},
	/// Level ground, a slope up and one down, and a step, one after the other.
	Course,
}

/// The corners of the course: how far along each is, and how high.
const COURSE: [(f32, f32); 6] = [
	(-FAR, 0.0),
	(1.4, 0.0),
	(3.0, 0.35),
	(4.0, 0.35),
	(5.6, 0.0),
	(FAR, 0.0),
];
/// Where its step is, and how high.
const COURSE_STEP: (f32, f32) = (7.0, 0.15);

impl Terrain {
	pub fn parse(text: &str) -> Option<Self> {
		let (name, number) = text.split_once(':').unwrap_or((text, "0"));
		let number: f32 = number.parse().ok()?;

		Some(match name {
			"flat" => Self::Flat,
			"course" => Self::Course,
			"slope" => Self::Slope(number),
			"step" => Self::Step {
				rise: number,
				from: 1.1,
			},
			"prints" => Self::Prints {
				depth: number,
				slope: 0.0,
			},
			"bank" => Self::Prints {
				depth: 0.04,
				slope: number,
			},
			_ => return None,
		})
	}

	/// The blocks it is made of: where each is, and half its size.
	pub fn blocks(self) -> Vec<(Transform3d, Vec3)> {
		let wide = Vec3::new(FAR, THICK, FAR);
		let under = |at: Vec3| Transform3d::from_translation(at - Vec3::Y * THICK);

		match self {
			Self::Flat => vec![(under(Vec3::ZERO), wide)],
			Self::Slope(degrees) => {
				vec![(tilted(degrees, Vec3::ZERO), wide)]
			}
			Self::Step { rise, from } => vec![
				(under(Vec3::ZERO), wide),
				(under(Vec3::new(0.0, rise, from + FAR)), wide),
			],
			Self::Course => {
				let (from, rise) = COURSE_STEP;
				let step = (under(Vec3::new(0.0, rise, from + FAR)), wide);
				let pieces = COURSE.windows(2).map(|ends| {
					let (from, to) = (ends[0], ends[1]);
					let (run, rise) = (to.0 - from.0, to.1 - from.1);
					let middle = Vec3::new(0.0, from.1 + rise / 2.0, from.0 + run / 2.0);
					let turn = Quat::from_rotation_x(-rise.atan2(run));
					let mut place =
						Transform3d::from_translation(middle - turn * (Vec3::Y * THICK));
					place.rotation = turn;
					(place, Vec3::new(FAR, THICK, run.hypot(rise) / 2.0))
				});

				pieces.chain([step]).collect()
			}
			Self::Prints { depth, slope } => tiles()
				.map(|(x, z)| {
					let deep = dent(x, z) * depth;
					let top = Vec3::new(f32::from(x) * TILE, -deep, f32::from(z) * TILE);
					(tilted(slope, top), Vec3::new(TILE / 2.0, THICK, TILE / 2.0))
				})
				.collect(),
		}
	}

	/// How the ground is tilted at a place.
	pub fn turn(self, at: Vec3) -> Quat {
		match self {
			Self::Slope(degrees) | Self::Prints { slope: degrees, .. } => tilt(degrees),
			Self::Flat | Self::Step { .. } => Quat::IDENTITY,
			Self::Course => {
				let (from, to) = course_piece(at.z);
				Quat::from_rotation_x(-(to.1 - from.1).atan2(to.0 - from.0))
			}
		}
	}

	/// The height of the ground at a place.
	pub fn height(self, at: Vec3) -> f32 {
		match self {
			Self::Flat => 0.0,
			Self::Slope(degrees) => at.z * degrees.to_radians().tan(),
			Self::Step { rise, from } => step(at.z, from, rise),
			Self::Course => {
				let (from, to) = course_piece(at.z);
				let share = (at.z - from.0) / (to.0 - from.0);

				from.1 + (to.1 - from.1) * share + step(at.z, COURSE_STEP.0, COURSE_STEP.1)
			}
			Self::Prints { depth, slope } => {
				let (rise, run) = slope.to_radians().sin_cos();
				let tile = |along: f32| (along / TILE).round() as i16;
				let deep = |along: f32| dent(tile(at.x), tile(along)) * depth;
				// A dent goes straight into the slope, so what is in it is a
				// little further along than what is over it.
				let along = at.z / run;
				let along = along - deep(along) * rise / run;

				at.z * rise / run - deep(along) / run
			}
		}
	}

	pub fn build(self, world: &mut World) {
		for (place, half) in self.blocks() {
			world.spawn((place, Collider::cuboid(half)));
		}
	}
}

/// How high ground is at `z` that goes up by `rise` past `from`.
fn step(z: f32, from: f32, rise: f32) -> f32 {
	if z >= from { rise } else { 0.0 }
}

/// The two corners of the course that `z` is between.
fn course_piece(z: f32) -> ((f32, f32), (f32, f32)) {
	let last = COURSE.len() - 2;
	let piece = COURSE.iter().skip(1).position(|corner| z < corner.0);
	let piece = piece.unwrap_or(last);

	(COURSE[piece], COURSE[piece + 1])
}

const TILE: f32 = 0.25;

fn tilt(degrees: f32) -> Quat {
	Quat::from_rotation_x(-degrees.to_radians())
}

/// A block on ground tilted by so many degrees, with its top at `top` before
/// that.
fn tilted(degrees: f32, top: Vec3) -> Transform3d {
	Transform3d {
		translation: tilt(degrees) * (top - Vec3::Y * THICK),
		rotation: tilt(degrees),
		scale: Vec3::ONE,
	}
}

fn tiles() -> impl Iterator<Item = (i16, i16)> {
	(-24..24).flat_map(|x| (-24..24).map(move |z| (x, z)))
}

/// How deep a tile is, from 0 to 1, without a pattern that shows.
fn dent(x: i16, z: i16) -> f32 {
	let mixed = i32::from(x) * 7919 + i32::from(z) * 104_729;
	(mixed.wrapping_mul(mixed).rem_euclid(97)) as f32 / 97.0
}
