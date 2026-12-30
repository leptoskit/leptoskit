//! Probes on grids that get finer where the light changes faster.
//!
//! Each grid adds what the coarser ones miss, and adds nothing at the edges of
//! where it is. So the light has no steps where two of them meet, and none at
//! the edge of the coarsest one, around which the sky is open.

use std::collections::HashMap;

use glam::BVec3;
use glam::IVec3;
use glam::UVec3;
use glam::Vec3;

use super::modes::add;

/// The edges of the bricks, in metres, from large to small.
pub(super) const SIZES: [i32; 5] = [16, 8, 4, 2, 1];
/// The renderer finds these by the cube of twice the size that they are in.
pub(super) const SMALLEST: i32 = SIZES[SIZES.len() - 1];
/// Cells along a brick's edge. It has one probe more.
pub(super) const CELLS: i32 = 4;
/// Probes along a brick's edge.
pub(super) const SIDE: usize = CELLS as usize + 1;
/// Probes in a brick.
pub(super) const PROBES: usize = SIDE * SIDE * SIDE;

/// Bricks of one size.
#[derive(Clone, Debug)]
pub(super) struct Grid {
	/// A brick's edge, in metres.
	pub size: i32,
	/// The place of each brick, in brick edges, in order.
	pub bricks: Vec<IVec3>,
	/// The numbers of each brick's probes. Bricks side by side share some.
	pub probes: Vec<[u32; PROBES]>,
	/// How many probes there are.
	pub count: usize,
	places: HashMap<IVec3, u32>,
}

/// A place between eight probes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Between {
	/// Which of the brick's probes they are.
	pub corners: [u8; 8],
	/// How much each counts.
	pub parts: [f32; 8],
}

/// The cube of `size` that `place` is in.
pub(super) fn cube(place: Vec3, size: i32) -> IVec3 {
	(place / size as f32).floor().as_ivec3()
}

/// The steps to a cube's neighbours, and to itself.
pub(super) fn neighbours() -> impl Iterator<Item = IVec3> {
	(0..27).map(|index| IVec3::new(index % 3, index / 3 % 3, index / 9) - 1)
}

/// The cubes of half the size that a cube is made of.
pub(super) fn halves(cube: IVec3) -> impl Iterator<Item = IVec3> {
	(0..8).map(move |half| cube * 2 + IVec3::new(half & 1, half >> 1 & 1, half >> 2))
}

/// The bricks of `size` that come together with `brick`: eight of the smallest,
/// or only itself.
pub(super) fn together(brick: IVec3, size: i32) -> impl Iterator<Item = IVec3> {
	let across = if size == SMALLEST { 2 } else { 1 };
	let first = brick.div_euclid(IVec3::splat(across)) * across;
	(0..across * across * across).map(move |index| {
		first
			+ IVec3::new(
				index % across,
				index / across % across,
				index / (across * across),
			)
	})
}

/// Where probe `index` of a brick is, in cells.
pub(super) fn inside(index: usize) -> IVec3 {
	IVec3::new(
		(index % SIDE) as i32,
		(index / SIDE % SIDE) as i32,
		(index / (SIDE * SIDE)) as i32,
	)
}

impl Grid {
	/// The bricks at `places`.
	pub fn new(size: i32, places: impl IntoIterator<Item = IVec3>) -> Self {
		let mut bricks: Vec<IVec3> = places.into_iter().collect();
		// In an order of its own, so that a scene always bakes the same.
		bricks.sort_unstable_by_key(IVec3::to_array);
		bricks.dedup();

		let mut ids: HashMap<IVec3, u32> = HashMap::new();
		let probes = bricks
			.iter()
			.map(|brick| {
				std::array::from_fn(|index| {
					let next = ids.len() as u32;
					*ids.entry(brick * CELLS + inside(index)).or_insert(next)
				})
			})
			.collect();
		Self {
			size,
			places: bricks.iter().copied().zip(0..).collect(),
			count: ids.len(),
			probes,
			bricks,
		}
	}

	pub fn has(&self, brick: IVec3) -> bool {
		self.places.contains_key(&brick)
	}

	/// The brick that `place` is in.
	pub fn brick_at(&self, place: Vec3) -> Option<usize> {
		let brick = self.places.get(&cube(place, self.size))?;
		Some(*brick as usize)
	}

	/// The probes around `place`, which `brick` holds.
	pub fn between(&self, brick: usize, place: Vec3) -> Between {
		let place = place / self.size as f32 - self.bricks[brick].as_vec3();
		let place = place * CELLS as f32;
		let cell = place
			.floor()
			.clamp(Vec3::ZERO, Vec3::splat((CELLS - 1) as f32));
		let part = place - cell;
		let cell = cell.as_uvec3();
		let step = |corner: usize| {
			let corner = corner as u32;
			UVec3::new(corner & 1, corner >> 1 & 1, corner >> 2)
		};
		Between {
			corners: std::array::from_fn(|corner| {
				let at = (cell + step(corner)).as_usizevec3();
				(at.x + SIDE * (at.y + SIDE * at.z)) as u8
			}),
			parts: std::array::from_fn(|corner| {
				let step = step(corner).as_vec3();
				(step * part + (1.0 - step) * (1.0 - part)).element_product()
			}),
		}
	}

	/// What `values`, one for each probe, come to at `place` in `brick`.
	pub fn blend<const N: usize>(
		&self,
		values: &[[f32; N]],
		brick: usize,
		place: Vec3,
	) -> [f32; N] {
		let Between { corners, parts } = self.between(brick, place);
		let probes = &self.probes[brick];
		let mut sum = [0.0; N];

		for (corner, part) in corners.into_iter().zip(parts) {
			add(
				&mut sum,
				&values[probes[usize::from(corner)] as usize],
				part,
			);
		}

		sum
	}

	/// The probes at an edge of the bricks beside which `open` says that a
	/// brick is missing. They must add nothing.
	pub fn edges(&self, open: impl Fn(IVec3) -> bool) -> Vec<bool> {
		let across = IVec3::splat(CELLS);
		let is_outer = |index: &usize| {
			let place = inside(*index);
			place.cmpeq(IVec3::ZERO).any() || place.cmpeq(across).any()
		};
		let outer: Vec<usize> = (0..PROBES).filter(is_outer).collect();
		let mut still = vec![false; self.count];

		for (brick, probes) in self.bricks.iter().zip(&self.probes) {
			for index in &outer {
				let place = brick * CELLS + inside(*index);
				let low = (place - 1).div_euclid(across);
				let high = place.div_euclid(across);
				still[probes[*index] as usize] = (0..8).any(|corner| {
					let is_low = BVec3::new(corner & 1 == 0, corner & 2 == 0, corner & 4 == 0);
					let beside = IVec3::select(is_low, low, high);
					!self.has(beside) && open(beside)
				});
			}
		}

		still
	}
}
