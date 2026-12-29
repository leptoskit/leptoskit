//! Where the colliders of a world are, kept from one step to the next, so that
//! finding the ones around a point does not mean looking at all of them.

use std::ops::RangeInclusive;

use glam::Quat;
use glam::Vec3;

use crate::ecs::Changed;
use crate::ecs::Entity;
use crate::ecs::hash::FastMap;
use crate::hierarchy::Transform3d;
use crate::physics::Collider;
use crate::physics::ColliderShape;
use crate::physics::collider_aabb;
use crate::world::World;

/// How wide the cells of each level are, in metres. A collider is in one cell
/// only, the one its middle is in, of the first level that is wide enough.
const CELLS: [f32; 5] = [4.0, 16.0, 64.0, 256.0, 1024.0];
/// The level of what is wider than any cell, such as a plane. It has one cell.
const BOUNDLESS: usize = CELLS.len();
/// How much wider than what is in it a cell is, so that nothing is missed for
/// being rounded into the next one.
const LEEWAY: f32 = 1.1;

/// A collider and where it is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Placed {
	pub entity: Entity,
	pub at: Vec3,
	pub turn: Quat,
	pub shape: ColliderShape,
	pub layer: u32,
	pub is_sensor: bool,
	lowest: Vec3,
	highest: Vec3,
}

impl Placed {
	fn new(entity: Entity, place: &Transform3d, collider: &Collider) -> Self {
		let at = place.translation + place.rotation * collider.offset;
		let (lowest, highest) = collider_aabb(at, place.rotation, collider.shape);

		Self {
			entity,
			at,
			turn: place.rotation,
			shape: collider.shape,
			layer: collider.layer,
			is_sensor: collider.is_sensor,
			lowest,
			highest,
		}
	}

	/// The cell it belongs in.
	fn cell(&self) -> Cell {
		let size = self.highest - self.lowest;
		let width = size.x.max(size.z) * LEEWAY;
		let Some(level) = CELLS.iter().position(|cell| width <= *cell) else {
			return Cell::BOUNDLESS;
		};
		let middle = (self.lowest + self.highest) / 2.0;

		Cell {
			level,
			x: line(middle.x, level),
			z: line(middle.z, level),
		}
	}
}

/// A square of ground, from as deep as there is anything to as high.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Cell {
	level: usize,
	x: i32,
	z: i32,
}

impl Cell {
	const BOUNDLESS: Self = Self {
		level: BOUNDLESS,
		x: 0,
		z: 0,
	};
}

/// Which row of cells `along` is in.
fn line(along: f32, level: usize) -> i32 {
	(along / CELLS[level]).floor() as i32
}

/// The rows of cells that what reaches between `from` and `to` can be in.
fn lines(from: f32, to: f32, level: usize) -> RangeInclusive<i32> {
	let half = CELLS[level] / 2.0;

	line(from - half, level)..=line(to + half, level)
}

/// How many rows that is.
fn count(lines: &RangeInclusive<i32>) -> u64 {
	(i64::from(*lines.end()) - i64::from(*lines.start()) + 1).unsigned_abs()
}

/// Every collider of one world. It belongs to that world, so keep it there.
#[derive(Debug, Default)]
pub(crate) struct ColliderIndex {
	cells: FastMap<Cell, Vec<Placed>>,
	/// The cell each collider is in.
	homes: FastMap<Entity, Cell>,
	/// How many there are in each level.
	in_level: [usize; BOUNDLESS + 1],
	/// How many there are on each layer, sensors aside.
	on_layer: [usize; u32::BITS as usize],
	/// Cells that emptied, for the next ones to fill.
	spare: Vec<Vec<Placed>>,
	/// What was written after this change tick is yet to be looked at. `None`
	/// before anything was.
	seen: Option<u32>,
}

impl ColliderIndex {
	/// Takes in what moved, changed, came, and went since the last time.
	pub fn update(&mut self, world: &World) {
		type Found<'a> = (Entity, &'a Transform3d, &'a Collider);

		let seen = self.seen;
		let mut put = |(entity, place, collider): Found| {
			self.put(Placed::new(entity, place, collider));
		};

		if let Some(seen) = seen {
			world.for_each_read_filtered::<Found, Changed<Transform3d>>(seen, &mut put);
			world.for_each_read_filtered::<Found, Changed<Collider>>(seen, &mut put);
		} else {
			world.for_each_read::<Found>(&mut put);
		}

		// The tick goes on when the next system starts. Until then, what is
		// written has this one.
		self.seen = Some(world.change_tick().wrapping_sub(1));

		// Everything there is has been put in, so if the numbers differ, some of
		// it is gone.
		if self.homes.len() != world.ecs_ref().count::<Found>() {
			self.forget_what_is_gone(world);
		}
	}

	/// Shows `found` every collider that may reach between `lowest` and
	/// `highest`, in no order.
	pub fn near(&self, lowest: Vec3, highest: Vec3, mut found: impl FnMut(&Placed)) {
		let levels = (0..BOUNDLESS)
			.filter(|level| self.in_level[*level] > 0)
			.map(|level| {
				(
					level,
					lines(lowest.x, highest.x, level),
					lines(lowest.z, highest.z, level),
				)
			});
		let mut look = |placed: &[Placed]| {
			placed
				.iter()
				.filter(|placed| {
					placed.lowest.cmple(highest).all() && placed.highest.cmpge(lowest).all()
				})
				.for_each(&mut found);
		};
		let wanted = levels
			.clone()
			.map(|(_, x, z)| count(&x).saturating_mul(count(&z)))
			.fold(0, u64::saturating_add);

		// So far around that it is quicker to look into every cell there is.
		if wanted > self.cells.len() as u64 {
			self.cells.values().for_each(|cell| look(cell));

			return;
		}

		let cells = levels.flat_map(|(level, across, along)| {
			across.flat_map(move |x| along.clone().map(move |z| Cell { level, x, z }))
		});

		cells
			.chain([Cell::BOUNDLESS])
			.filter_map(|cell| self.cells.get(&cell))
			.for_each(|cell| look(cell));
	}

	/// Every layer with a collider on it that is no sensor and not of `except`.
	pub fn layers(&self, except: &[Entity]) -> u32 {
		let mut on_layer = self.on_layer;

		for placed in except.iter().filter_map(|entity| self.get(*entity)) {
			each_layer(placed, |layer| on_layer[layer] -= 1);
		}

		(0..u32::BITS)
			.filter(|layer| on_layer[*layer as usize] > 0)
			.fold(0, |layers, layer| layers | (1 << layer))
	}

	fn get(&self, entity: Entity) -> Option<&Placed> {
		let cell = self.cells.get(self.homes.get(&entity)?)?;

		cell.iter().find(|placed| placed.entity == entity)
	}

	fn put(&mut self, placed: Placed) {
		let home = placed.cell();
		let stays = self.homes.get(&placed.entity) == Some(&home);
		let cell = self.cells.get_mut(&home).filter(|_| stays);
		let known =
			cell.and_then(|cell| cell.iter_mut().find(|known| known.entity == placed.entity));
		each_layer(&placed, |layer| self.on_layer[layer] += 1);

		if let Some(known) = known {
			each_layer(known, |layer| self.on_layer[layer] -= 1);
			*known = placed;

			return;
		}

		self.take_out(placed.entity);
		self.in_level[home.level] += 1;
		self.homes.insert(placed.entity, home);
		self.cells
			.entry(home)
			.or_insert_with(|| self.spare.pop().unwrap_or_default())
			.push(placed);
	}

	fn take_out(&mut self, entity: Entity) {
		let Some(home) = self.homes.remove(&entity) else {
			return;
		};
		let Some(cell) = self.cells.get_mut(&home) else {
			return;
		};

		if let Some(index) = cell.iter().position(|placed| placed.entity == entity) {
			let placed = cell.swap_remove(index);
			each_layer(&placed, |layer| self.on_layer[layer] -= 1);
			self.in_level[home.level] -= 1;
		}

		if cell.is_empty() {
			self.spare.extend(self.cells.remove(&home));
		}
	}

	fn forget_what_is_gone(&mut self, world: &World) {
		let is_gone = |entity: &Entity| {
			!world.has_component::<Collider>(*entity)
				|| !world.has_component::<Transform3d>(*entity)
		};
		let gone: Vec<Entity> = self.homes.keys().copied().filter(is_gone).collect();

		for entity in gone {
			self.take_out(entity);
		}
	}
}

/// Tells `found` the number of each layer `placed` is on. A sensor is on none.
fn each_layer(placed: &Placed, mut found: impl FnMut(usize)) {
	let mut left = if placed.is_sensor { 0 } else { placed.layer };

	while left != 0 {
		found(left.trailing_zeros() as usize);
		left &= left - 1;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A town of a thousand things, half a metre to 90 metres wide.
	fn town() -> World {
		let mut world = World::new();

		for index in 0..1000 {
			let spread = |step: u32| ((index * step) % 1000) as f32 * 0.6 - 300.0;
			let half = match index % 50 {
				0 => 45.0,
				1..5 => 12.0,
				5..15 => 3.0,
				_ => 0.25,
			};
			let place = Transform3d::from_xyz(spread(617), 0.0, spread(391));
			world.spawn((place, Collider::cuboid(Vec3::new(half, 1.0, half))));
		}

		world
	}

	/// What `index` shows around `at`, and what there is.
	fn around(index: &ColliderIndex, at: Vec3, reach: f32) -> [Vec<Entity>; 2] {
		let (lowest, highest) = (at - reach, at + reach);
		let mut shown = Vec::new();
		index.near(lowest, highest, |placed| shown.push(placed.entity));
		shown.sort_unstable();
		let everything = index.cells.values().flatten();
		let mut there: Vec<_> = everything
			.filter(|placed| {
				placed.lowest.cmple(highest).all() && placed.highest.cmpge(lowest).all()
			})
			.map(|placed| placed.entity)
			.collect();
		there.sort_unstable();

		[shown, there]
	}

	#[test]
	fn a_few_cells_hold_all_that_is_around() {
		let mut index = ColliderIndex::default();
		index.update(&town());
		assert_eq!(index.homes.len(), 1000);
		assert!(index.in_level[..4].iter().all(|count| *count >= 20));
		let most = index.cells.values().map(Vec::len).max();
		assert!(most < Some(20), "{most:?} are in one cell");
		// The town is as wide as three of the cells for its widest things.
		let widest = index.cells.keys().filter(|cell| cell.level == 3);
		assert!(widest.count() <= 9);
		let mut found = 0;

		for step in 0..1000 {
			let at = Vec3::new(
				step as f32 * 0.6 - 300.0,
				0.0,
				(step % 97) as f32 * 6.0 - 290.0,
			);
			let [shown, there] = around(&index, at, 1.5);
			assert_eq!(shown, there, "at {at}");
			found += shown.len();
		}

		assert!(found > 500, "{found} is hardly any");
	}
}
