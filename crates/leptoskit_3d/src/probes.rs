//! What light reaches each part of a place.
//!
//! [`LightProbes::bake`] sends rays around a place that stands still. At points
//! all over it, it keeps which directions of the sky are open, and what other
//! things there send on of the light they get from each direction. That says
//! nothing about the light itself, so one bake serves every hour and all
//! weather. While a scene has a [`Sky`](crate::Sky), its probes take from the
//! sky's light what roofs, trees, and walls hold back.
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
use self::file::Layer;
use self::file::Stored;
use self::grid::CELLS;
use self::grid::Grid;
use self::grid::PROBES;
use self::work::Threads;
use crate::asset::Asset;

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
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProbeSettings {
	/// Two opposite corners of where people get to, up to the roofs. Only there
	/// are probes closer together than a metre.
	pub near: [Vec3; 2],
	/// About how many bricks of 125 probes there may be. Each takes one kilobyte
	/// of the GPU's memory.
	pub bricks: usize,
	/// The most threads to work on, or one for each core.
	pub threads: Option<NonZero<usize>>,
}

impl Default for ProbeSettings {
	fn default() -> Self {
		Self {
			near: [Vec3::splat(-20.0), Vec3::splat(20.0)],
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

		let sky = Threads::new(None).map(&places, |_, (brick, place)| {
			let middle = (brick.place - corner).as_vec3() + brick.size as f32 * 0.5;
			let place = place.as_vec3() / CELLS as f32;
			sky_at(&stored.layers, middle, place).map(Share::pack)
		});
		Self {
			corner,
			bricks,
			probes,
			sky,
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

/// How much of the sky `layers` say is seen from `place`, in the bricks around
/// `middle`.
fn sky_at<'a>(
	layers: impl IntoIterator<Item = &'a Layer>,
	middle: Vec3,
	place: Vec3,
) -> [f32; SKY] {
	let mut sky = [1.0; SKY];

	for Layer {
		grid, sky: seen, ..
	} in layers
	{
		if let Some(brick) = grid.brick_at(middle) {
			modes::add(&mut sky, &grid.blend(seen, brick, place), 1.0);
		}
	}

	sky
}
