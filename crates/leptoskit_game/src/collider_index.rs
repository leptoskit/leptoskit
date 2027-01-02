//! Where the colliders of a world are, kept from one step to the next, so that
//! finding the ones around a point does not mean looking at all of them.

use std::ops::RangeInclusive;
use std::sync::Arc;

use glam::Quat;
use glam::Vec3;

use crate::ecs::EcsStore;
use crate::ecs::Entity;
use crate::ecs::Looked;
use crate::ecs::hash::FastMap;
use crate::hierarchy::Transform3d;
use crate::physics::Collider;
use crate::physics::ColliderShape;
use crate::physics::CompoundCollider;
use crate::physics::CompoundPart;
use crate::physics::collider_aabb;
use crate::physics::compound_aabb;
use crate::triangle_mesh::MeshCollider;
use crate::triangle_mesh::TriangleMesh;

/// How wide the cells of each level are, in metres. A collider is in one cell
/// only, the one its middle is in, of the first level that is wide enough.
const CELLS: [f32; 5] = [4.0, 16.0, 64.0, 256.0, 1024.0];
/// The level of what is wider than any cell, such as a plane. It has one cell.
const BOUNDLESS: usize = CELLS.len();
/// How much wider than what is in it a cell is, so that nothing is missed for
/// being rounded into the next one.
const LEEWAY: f32 = 1.1;
/// How much larger than it is a collider is taken to be: so many metres, and
/// so much of its size and of its distance from the origin. What arithmetic
/// rounds away is less than that.
const SLACK: [f32; 3] = [1.0e-3, 1.0e-3, 1.0e-6];
/// How far from its line a ray can still touch something round, for each metre
/// on the way. The squares it is worked out with are that coarse.
const COARSE: f32 = 2.0e-3;
/// How far the corner of a box that grew by a metre on all sides moved, and a
/// little more.
const CORNER: f32 = 1.75;
/// How many cells a ray is in at most, or near enough, for each row of them it
/// crosses.
const ABREAST: u64 = 4;

/// What a collider is made of.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Form {
	Shape(ColliderShape),
	Compound(Arc<[CompoundPart]>),
	Mesh(Arc<TriangleMesh>),
}

/// Which collider component on an entity this entry came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum ColliderKind {
	Shape,
	Compound,
	Mesh,
}

/// An entity's collider. It can have one of each kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Whose {
	pub entity: Entity,
	pub kind: ColliderKind,
}

/// A collider and where it is.
#[derive(Clone, Debug)]
pub(crate) struct Placed {
	pub whose: Whose,
	pub at: Vec3,
	pub turn: Quat,
	pub form: Form,
	pub layer: u32,
	pub is_sensor: bool,
	pub lowest: Vec3,
	pub highest: Vec3,
}

impl Placed {
	pub fn new(entity: Entity, place: &Transform3d, collider: &Collider) -> Self {
		let at = place.translation + place.rotation * collider.offset;
		let (lowest, highest) = reach(at, place.rotation, collider.shape);

		Self {
			whose: Whose {
				entity,
				kind: ColliderKind::Shape,
			},
			at,
			turn: place.rotation,
			form: Form::Shape(collider.shape),
			layer: collider.layer,
			is_sensor: collider.is_sensor,
			lowest,
			highest,
		}
	}

	pub fn of_compound(entity: Entity, place: &Transform3d, collider: &CompoundCollider) -> Self {
		let (at, turn) = (place.translation, place.rotation.normalize());
		let (raw_low, raw_high) = compound_aabb(at, turn, &collider.parts);
		let slack = SLACK[0] + (raw_high - raw_low) * SLACK[1] + at.abs().max_element() * SLACK[2];

		Self {
			whose: Whose {
				entity,
				kind: ColliderKind::Compound,
			},
			at,
			turn,
			form: Form::Compound(Arc::clone(&collider.parts)),
			layer: collider.layer,
			is_sensor: collider.is_sensor,
			lowest: raw_low - slack,
			highest: raw_high + slack,
		}
	}

	pub fn of_mesh(entity: Entity, place: &Transform3d, collider: &MeshCollider) -> Self {
		let (at, turn) = (place.translation, place.rotation.normalize());
		let [low, high] = collider.mesh.corners();
		let half_extents = (high - low) / 2.0;
		let middle = at + turn * low.midpoint(high);
		let (lowest, highest) = reach(middle, turn, ColliderShape::Box { half_extents });

		Self {
			whose: Whose {
				entity,
				kind: ColliderKind::Mesh,
			},
			at,
			turn,
			form: Form::Mesh(Arc::clone(&collider.mesh)),
			layer: collider.layer,
			is_sensor: false,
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

/// Between which corners something is, with some slack. A plane has no end.
fn reach(at: Vec3, turn: Quat, shape: ColliderShape) -> (Vec3, Vec3) {
	if let ColliderShape::Plane { .. } = shape {
		return (Vec3::NEG_INFINITY, Vec3::INFINITY);
	}

	let (lowest, highest) = collider_aabb(at, turn, shape);

	if !at.is_finite() {
		return (lowest, highest);
	}

	let slack = SLACK[0] + (highest - lowest) * SLACK[1] + at.abs().max_element() * SLACK[2];

	(lowest - slack, highest + slack)
}

/// The rows of cells that what reaches between `from` and `to` can be in.
fn lines(from: f32, to: f32, level: usize) -> RangeInclusive<i32> {
	let half = CELLS[level] / 2.0 + from.abs().max(to.abs()) * SLACK[2];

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
	homes: FastMap<Whose, Cell>,
	/// How many there are in each level.
	in_level: [usize; BOUNDLESS + 1],
	/// How many there are on each layer, sensors aside.
	on_layer: [usize; u32::BITS as usize],
	/// Cells that emptied, for the next ones to fill.
	spare: Vec<Vec<Placed>>,
	looked: Looked,
	looked_at_compounds: Looked,
	looked_at_meshes: Looked,
}

/// The way of a ball through the world, or of a ray, which is a ball without
/// size.
pub(crate) struct Sweep {
	pub from: Vec3,
	/// A direction, one metre long.
	pub way: Vec3,
	pub radius: f32,
	/// The axis along the ground that it covers more of: 0 for x, or 2 for z.
	along: usize,
}

impl Sweep {
	pub fn new(from: Vec3, way: Vec3, radius: f32) -> Self {
		let along = if way.x.abs() >= way.z.abs() { 0 } else { 2 };

		Self {
			from,
			way,
			radius,
			along,
		}
	}

	/// The same way in the space of what is `at` some place, with a `turn`.
	pub fn seen_from(&self, at: Vec3, turn: Quat) -> Self {
		let back = turn.conjugate();
		Self::new(back * (self.from - at), back * self.way, self.radius)
	}

	/// How far from its line it can touch something that is `distance` away.
	fn margin(&self, distance: f32) -> f32 {
		self.radius * CORNER + distance * COARSE + self.from.abs().max_element() * SLACK[2]
	}

	/// The rows of cells it crosses within `furthest`.
	fn rows(&self, level: usize, furthest: f32) -> RangeInclusive<i32> {
		let from = self.from[self.along];
		let to = from + self.way[self.along] * furthest;
		let margin = self.margin(furthest);

		lines(from.min(to) - margin, from.max(to) + margin, level)
	}

	/// The cells of `row` in which there can be something for it within
	/// `furthest`. `None` when the row is further off than that.
	fn cells(
		&self,
		level: usize,
		row: i32,
		furthest: f32,
	) -> Option<impl Iterator<Item = Cell> + use<>> {
		let margin = self.margin(furthest);
		let reach = CELLS[level] / 2.0 + margin;
		let (from, way) = (self.from[self.along], self.way[self.along]);
		let first = row as f32 * CELLS[level] - reach - from;
		let last = (row as f32 + 1.0) * CELLS[level] + reach - from;
		let (enters, leaves) = if way.abs() < 1.0e-6 {
			(0.0, furthest)
		} else {
			let (first, last) = (first / way, last / way);
			(first.min(last).max(0.0), first.max(last).min(furthest))
		};

		// A row may also lie behind the start, when `furthest` was more before.
		if enters > furthest {
			return None;
		}

		let across = 2 - self.along;
		let place = |distance: f32| self.from[across] + self.way[across] * distance;
		let (enters, leaves) = (place(enters), place(leaves));
		let others = lines(
			enters.min(leaves) - margin,
			enters.max(leaves) + margin,
			level,
		);
		let is_x = self.along == 0;

		Some(others.map(move |other| {
			let (x, z) = if is_x { (row, other) } else { (other, row) };
			Cell { level, x, z }
		}))
	}

	/// Whether it can touch `placed` within `furthest`.
	fn may_touch(&self, placed: &Placed, furthest: f32) -> bool {
		let margin = self.margin(self.from.distance(placed.at));
		let first = (placed.lowest - margin - self.from) / self.way;
		let last = (placed.highest + margin - self.from) / self.way;
		let enters = first.min(last).max_element().max(0.0);
		let leaves = first.max(last).min_element().min(furthest);

		enters <= leaves
	}
}

impl ColliderIndex {
	/// Takes in what moved, changed, came, and went since the last time.
	pub fn update(&mut self, ecs: &EcsStore) {
		let mut looked = std::mem::take(&mut self.looked);
		let shapes = ecs.for_each_written(&mut looked, |entity, place, collider| {
			self.put(Placed::new(entity, place, collider));
		});
		self.looked = looked;

		let mut looked = std::mem::take(&mut self.looked_at_compounds);
		let compounds = ecs.for_each_written(&mut looked, |entity, place, collider| {
			self.put(Placed::of_compound(entity, place, collider));
		});
		self.looked_at_compounds = looked;

		let mut looked = std::mem::take(&mut self.looked_at_meshes);
		let meshes = ecs.for_each_written(&mut looked, |entity, place, collider| {
			self.put(Placed::of_mesh(entity, place, collider));
		});
		self.looked_at_meshes = looked;

		// Everything there is has been put in, so if the numbers differ, some of
		// it is gone.
		if self.homes.len() != shapes + compounds + meshes {
			self.forget_what_is_gone(ecs);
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

	/// Shows `found` every collider that `sweep` may touch within `furthest`
	/// metres, those further on later, by and large. `found` returns how far
	/// it is still of interest, which may be less each time.
	pub fn along(&self, sweep: &Sweep, mut furthest: f32, mut found: impl FnMut(&Placed) -> f32) {
		let mut look = |cell: &Vec<Placed>, furthest: &mut f32| {
			for placed in cell {
				if sweep.may_touch(placed, *furthest) {
					*furthest = found(placed);
				}
			}
		};

		// The ground is often among these, and ends the way of what comes down.
		if let Some(cell) = self.cells.get(&Cell::BOUNDLESS) {
			look(cell, &mut furthest);
		}

		let levels = (0..BOUNDLESS)
			.rev()
			.filter(|level| self.in_level[*level] > 0);
		let wanted = levels
			.clone()
			.map(|level| count(&sweep.rows(level, furthest)).saturating_mul(ABREAST))
			.fold(0, u64::saturating_add);

		// So far that it is quicker to look into every cell there is.
		if wanted > self.cells.len() as u64 {
			self.cells
				.iter()
				.filter(|(cell, _)| **cell != Cell::BOUNDLESS)
				.for_each(|(_, cell)| look(cell, &mut furthest));

			return;
		}

		for level in levels {
			let rows = sweep.rows(level, furthest);
			let is_ahead = sweep.way[sweep.along] >= 0.0;

			for step in 0..=(rows.end() - rows.start()) {
				let row = if is_ahead {
					rows.start() + step
				} else {
					rows.end() - step
				};
				let Some(cells) = sweep.cells(level, row, furthest) else {
					break;
				};

				cells
					.filter_map(|cell| self.cells.get(&cell))
					.for_each(|cell| look(cell, &mut furthest));
			}
		}
	}

	/// Every layer with a collider on it that is no sensor and not of `except`.
	pub fn layers(&self, except: &[Entity]) -> u32 {
		let mut on_layer = self.on_layer;

		let except = except.iter().flat_map(|entity| {
			[
				ColliderKind::Shape,
				ColliderKind::Compound,
				ColliderKind::Mesh,
			]
			.map(|kind| Whose {
				entity: *entity,
				kind,
			})
		});

		for placed in except.filter_map(|whose| self.get(whose)) {
			each_layer(placed, |layer| on_layer[layer] -= 1);
		}

		(0..u32::BITS)
			.filter(|layer| on_layer[*layer as usize] > 0)
			.fold(0, |layers, layer| layers | (1 << layer))
	}

	fn get(&self, whose: Whose) -> Option<&Placed> {
		let cell = self.cells.get(self.homes.get(&whose)?)?;

		cell.iter().find(|placed| placed.whose == whose)
	}

	fn put(&mut self, placed: Placed) {
		let home = placed.cell();
		let stays = self.homes.get(&placed.whose) == Some(&home);
		let cell = self.cells.get_mut(&home).filter(|_| stays);
		let known = cell.and_then(|cell| cell.iter_mut().find(|known| known.whose == placed.whose));
		each_layer(&placed, |layer| self.on_layer[layer] += 1);

		if let Some(known) = known {
			each_layer(known, |layer| self.on_layer[layer] -= 1);
			*known = placed;

			return;
		}

		self.take_out(placed.whose);
		self.in_level[home.level] += 1;
		self.homes.insert(placed.whose, home);
		self.cells
			.entry(home)
			.or_insert_with(|| self.spare.pop().unwrap_or_default())
			.push(placed);
	}

	fn take_out(&mut self, whose: Whose) {
		let Some(home) = self.homes.remove(&whose) else {
			return;
		};
		let Some(cell) = self.cells.get_mut(&home) else {
			return;
		};

		if let Some(index) = cell.iter().position(|placed| placed.whose == whose) {
			let placed = cell.swap_remove(index);
			each_layer(&placed, |layer| self.on_layer[layer] -= 1);
			self.in_level[home.level] -= 1;
		}

		if cell.is_empty() {
			self.spare.extend(self.cells.remove(&home));
		}
	}

	fn forget_what_is_gone(&mut self, ecs: &EcsStore) {
		let is_gone = |whose: &Whose| {
			let has_collider = match whose.kind {
				ColliderKind::Shape => ecs.has_component::<Collider>(whose.entity),
				ColliderKind::Compound => ecs.has_component::<CompoundCollider>(whose.entity),
				ColliderKind::Mesh => ecs.has_component::<MeshCollider>(whose.entity),
			};

			!has_collider || !ecs.has_component::<Transform3d>(whose.entity)
		};
		let gone: Vec<Whose> = self.homes.keys().copied().filter(is_gone).collect();

		for whose in gone {
			self.take_out(whose);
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
	use crate::world::World;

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
		index.near(lowest, highest, |placed| shown.push(placed.whose.entity));
		shown.sort_unstable();
		let everything = index.cells.values().flatten();
		let mut there: Vec<_> = everything
			.filter(|placed| {
				placed.lowest.cmple(highest).all() && placed.highest.cmpge(lowest).all()
			})
			.map(|placed| placed.whose.entity)
			.collect();
		there.sort_unstable();

		[shown, there]
	}

	#[test]
	fn a_few_cells_hold_all_that_is_around() {
		let mut index = ColliderIndex::default();
		index.update(town().ecs_ref());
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

	#[test]
	fn a_ray_is_shown_what_is_on_its_way_once() {
		let mut index = ColliderIndex::default();
		index.update(town().ecs_ref());
		let mut shown = 0;

		for step in 0..100 {
			let turn = step as f32 * 0.7;
			let way = Vec3::new(turn.cos(), 0.0, turn.sin());
			let from = way * (step as f32 - 50.0);
			let sweep = Sweep::new(from, way, 0.0);
			let mut seen = Vec::new();
			index.along(&sweep, 100.0, |placed| {
				seen.push(placed.whose.entity);
				100.0
			});
			shown += seen.len();
			seen.sort_unstable();
			let times = seen.len();
			seen.dedup();
			assert_eq!(times, seen.len(), "it is shown each of them once");
			let mut there: Vec<_> = (index.cells.values().flatten())
				.filter(|placed| sweep.may_touch(placed, 100.0))
				.map(|placed| placed.whose.entity)
				.collect();
			there.sort_unstable();
			assert_eq!(seen, there, "from {from}");
		}

		assert!(shown > 200, "{shown} are hardly any");
	}

	#[test]
	fn a_hit_ends_the_way() {
		let mut world = World::new();

		for step in 0..500 {
			let place = Transform3d::from_xyz(step as f32 * 4.0, 0.0, 0.0);
			world.spawn((place, Collider::sphere(0.5)));
		}

		let mut index = ColliderIndex::default();
		index.update(world.ecs_ref());

		for (from, way) in [(0.0, Vec3::X), (1996.0, Vec3::NEG_X)] {
			let sweep = Sweep::new(Vec3::X * from, way, 0.0);
			let mut shown = 0;
			index.along(&sweep, 450.0, |_| {
				shown += 1;
				10.0
			});
			assert!((1..=6).contains(&shown), "{shown} from {from}");
		}
	}
}
