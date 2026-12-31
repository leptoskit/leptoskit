//! What light reaches each part of a place.
//!
//! [`LightProbes::bake`] sends rays around a place that stands still. At points
//! all over it, it keeps which directions of the sky are open, and what other
//! things there send on of the light they get from each direction. That says
//! nothing about the light itself, so one bake serves every hour and all
//! weather. While a scene has a [`Sky`](crate::Sky), its probes take from the
//! sky's light what roofs, trees, and walls hold back, and add what those and
//! the ground send on.
//!
//! - `obstacles.rs` and `colors.rs`: the place, for rays.
//! - `patches.rs` and `modes.rs`: the light that its surfaces send on.
//! - `samples.rs`: what points in it see.
//! - `grid.rs`, `fit.rs`, and `bake.rs`: probes between which that comes out.
//! - `file.rs`: the same as bytes. `gpu.rs`: as textures.

use std::collections::HashMap;
use std::num::NonZero;

use glam::IVec3;
use glam::Mat4;
use glam::Vec3;

use self::bake::Bake;
use self::directions::SKY;
use self::file::Basis;
use self::file::Layer;
use self::file::PART_STEP;
use self::file::PARTS;
use self::file::Stored;
use self::grid::CELLS;
use self::grid::Grid;
use self::grid::PROBES;
use self::work::Threads;
use crate::asset::Asset;

pub(crate) mod air;
mod bake;
mod colors;
mod directions;
mod file;
mod fit;
pub(crate) mod gpu;
mod grid;
mod modes;
mod obstacles;
mod patches;
mod samples;
#[cfg(test)]
mod tests;
mod work;

/// Something that stands in a place, for [`LightProbes::bake`].
#[derive(Clone, Copy, Debug)]
pub struct Standing<'a> {
	/// The model.
	pub asset: &'a Asset,
	/// Where it stands.
	pub place: Mat4,
	/// Names of the nodes that can move, such as a door or a basket. They and
	/// everything under them are left out: they neither hold light back nor send
	/// it on. What is baked leaves its shade behind when it moves.
	pub moving: &'a [String],
}

/// What [`LightProbes::bake`] aims for.
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeSettings {
	/// Two opposite corners of where people get to, up to the roofs. Only there
	/// are probes closer together than a metre.
	pub near: [Vec3; 2],
	/// The directions the sun comes from in the course of a day, in order, with up
	/// to 24 of them. What light it sends into the shade is then right for each of
	/// these. Between two that follow each other, it goes over from one to the
	/// next, so leave about ten degrees between them, and less near the horizon.
	/// The light of a sun elsewhere is spread over some 20 degrees, which is too
	/// much for a low one among trees or walls.
	pub suns: Vec<Vec3>,
	/// How high the water stands, if there is any. What lies below it gets light
	/// and sends none back up.
	pub water: Option<f32>,
	/// About how many bricks of 125 probes there may be. Each takes three
	/// kilobytes of the GPU's memory.
	pub bricks: usize,
	/// The most threads to work on, or one for each core.
	pub threads: Option<NonZero<usize>>,
}

impl Default for ProbeSettings {
	fn default() -> Self {
		Self {
			near: [Vec3::splat(-20.0), Vec3::splat(20.0)],
			suns: Vec::new(),
			water: None,
			bricks: 2_500,
			threads: None,
		}
	}
}

/// Why bytes are not probes that can be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProbesError {
	/// They are something else.
	#[error("the file has no light probes")]
	NotProbes,
	/// Another version of the engine baked them. Bake the place again.
	#[error("the light probes have version {0}, which this engine doesn't know")]
	Version(u32),
	/// Some are missing or changed.
	#[error("the file with light probes is damaged")]
	Broken,
}

/// What light reaches each part of a place. Bake it once, keep it in a file, and
/// give it to a scene with
/// [`World::set_light_probes`](crate::World::set_light_probes).
#[derive(Debug)]
pub struct LightProbes {
	/// Where a brick could start.
	corner: IVec3,
	bricks: Vec<Brick>,
	/// The numbers of each brick's probes.
	probes: Vec<[u32; PROBES]>,
	/// For each probe, how much of the sky is seen in each direction, as
	/// [`Share`] packs it.
	sky: Vec<[u8; SKY]>,
	/// And how much there is of each part of the light that other things send
	/// on, in steps of [`PART_STEP`].
	parts: Vec<[i16; PARTS]>,
	/// What those parts are.
	basis: Basis,
}

/// How much of a direction is seen, in a byte. A probe inside a wall can say less
/// than nothing, and one in the open more than all. What lies between the two is
/// then right, close to the wall too.
struct Share;

impl Share {
	const STEPS: f32 = 128.0;
	const LEAST: f32 = -0.5;
	/// All of it.
	const OPEN: u8 = ((1.0 - Self::LEAST) * Self::STEPS) as u8;

	fn pack(share: f32) -> u8 {
		((share - Self::LEAST) * Self::STEPS + 0.5) as u8
	}

	fn unpack(byte: u8) -> f32 {
		f32::from(byte) / Self::STEPS + Self::LEAST
	}
}

/// A cube of probes.
#[derive(Clone, Copy, Debug)]
struct Brick {
	/// Its lowest corner, in metres.
	place: IVec3,
	/// Its edge, in metres.
	size: i32,
}

impl LightProbes {
	/// Looks around from all over `things`, and gives what a file should hold,
	/// for [`Self::from_bytes`]. The same things always give the same bytes. It
	/// takes about a minute on eight cores.
	///
	/// Probes go as far as 250 m to each side of the middle of
	/// [`ProbeSettings::near`]. Further away the sky counts as open, and a warning
	/// in the log says how much of `things` is there.
	#[must_use]
	pub fn bake(things: &[Standing<'_>], settings: &ProbeSettings) -> Vec<u8> {
		Bake::new(things, settings).run().to_bytes()
	}

	/// The probes in a file that [`Self::bake`] made.
	pub fn from_bytes(bytes: &[u8]) -> Result<Self, ProbesError> {
		Stored::from_bytes(bytes).map(|stored| Self::new(&stored))
	}

	/// How many bricks of each size there are, for a report.
	#[must_use]
	pub fn describe(&self) -> String {
		let counts = grid::SIZES.map(|size| {
			let bricks = self.bricks.iter().filter(|brick| brick.size == size);
			format!("{} of {size} m", bricks.count())
		});
		format!("{} probes in bricks: {}", self.sky.len(), counts.join(", "))
	}

	/// Adds the layers up in the finest brick at each place.
	fn new(stored: &Stored) -> Self {
		let bricks = finest(stored);
		let corner = stored.origin;

		// Where bricks of two sizes meet, the smaller one has it right.
		let mut ids: HashMap<IVec3, u32> = HashMap::new();
		let mut places: Vec<(Brick, IVec3)> = Vec::new();
		let mut probes = vec![[0; PROBES]; bricks.len()];

		for (brick, probes) in bricks.iter().zip(&mut probes).rev() {
			for (index, id) in probes.iter_mut().enumerate() {
				let place = (brick.place - corner) * CELLS + grid::inside(index) * brick.size;
				*id = *ids.entry(place).or_insert_with(|| {
					places.push((*brick, place));
					places.len() as u32 - 1
				});
			}
		}

		let (sky, parts) = Threads::new(None)
			.map(&places, |_, (brick, place)| {
				let middle = (brick.place - corner).as_vec3() + brick.size as f32 * 0.5;
				let place = place.as_vec3() / CELLS as f32;
				let layers = stored.layers.iter();
				let sky = layers.clone().map(|layer| (&layer.grid, &layer.sky));
				let parts = layers.map(|layer| (&layer.grid, &layer.parts));
				(
					sum_at([1.0; SKY], sky, middle, place).map(Share::pack),
					sum_at([0.0; PARTS], parts, middle, place)
						.map(|part| (part / PART_STEP).round() as i16),
				)
			})
			.into_iter()
			.unzip();
		Self {
			corner,
			bricks,
			probes,
			sky,
			parts,
			basis: stored.basis.clone(),
		}
	}
}

/// The smallest bricks at each place, from large ones to small ones.
fn finest(stored: &Stored) -> Vec<Brick> {
	let mut bricks = Vec::new();

	for (index, Layer { grid, .. }) in stored.layers.iter().enumerate() {
		let finer = stored.layers.get(index + 1).map(|layer| &layer.grid);
		let all = grid.bricks.iter();
		let all = all.flat_map(|brick| grid::together(*brick, grid.size));
		let mut places: Vec<IVec3> = all.filter(|brick| !is_split(*brick, finer)).collect();
		places.sort_unstable_by_key(IVec3::to_array);
		places.dedup();
		bricks.extend(places.into_iter().map(|brick| Brick {
			place: stored.origin + brick * grid.size,
			size: grid.size,
		}));
	}

	bricks
}

/// Whether smaller bricks are in place of `brick`.
fn is_split(brick: IVec3, finer: Option<&Grid>) -> bool {
	let Some(finer) = finer else {
		return false;
	};
	let mut halves = grid::halves(brick).map(|half| finer.has(half));

	// One of the smallest brings the others.
	if finer.size == grid::SMALLEST {
		halves.any(|has| has)
	} else {
		halves.all(|has| has)
	}
}

/// What the grids of `layers` add to `sum` at `place`, in the bricks around
/// `middle`.
fn sum_at<'a, const N: usize>(
	mut sum: [f32; N],
	layers: impl IntoIterator<Item = (&'a Grid, &'a Vec<[f32; N]>)>,
	middle: Vec3,
	place: Vec3,
) -> [f32; N] {
	for (grid, added) in layers {
		if let Some(brick) = grid.brick_at(middle) {
			modes::add(&mut sum, &grid.blend(added, brick, place), 1.0);
		}
	}

	sum
}
