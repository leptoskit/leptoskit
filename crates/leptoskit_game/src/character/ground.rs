//! The ground under a character's feet: the simulation's colliders, looked at
//! from above.

use glam::Quat;
use glam::Vec3;

use super::Character;
use super::ancestors;
use crate::collider_index::ColliderIndex;
use crate::collider_index::Form;
use crate::collider_index::Placed;
use crate::collider_index::Sweep;
use crate::collider_index::Whose;
use crate::ecs::Entity;
use crate::physics::CharacterController;
use crate::physics::ColliderShape;
use crate::physics::collider_aabb;
use crate::physics::ray_vs_shape;
use crate::world::World;

/// Ground steeper than this is a wall: the least its normal points up.
const LEAST_UP: f32 = 0.6;
/// Boxes side by side leave no gap between them, but a ray can still fall
/// through where they meet. So each counts as this much larger, in metres.
const SEAM: f32 = 1.0e-3;
/// A ray that starts inside a collider hits it at once, which tells nothing.
const INSIDE: f32 = 1.0e-4;
/// Minimum protrusion above the baseline ground to count as a swing obstacle,
/// in leg lengths.
const OBSTACLE_MIN: f32 = 0.015;
/// Maximum height above the baseline ground a swinging foot steps over, in leg
/// lengths. Taller surfaces are walls or tables.
const MAX_STEP_OVER: f32 = 0.45;
/// Downward samples cast across a candidate obstacle's span along the stride.
const OBSTACLE_SAMPLES: usize = 7;
/// Shorter strides than this have no obstacle corridor.
const MIN_STRIDE: f32 = 0.05;
/// Small ray origin clearance above the step-over ceiling, in metres.
const RAY_HEADROOM: f32 = 0.02;
/// Minimum downward raycast depth for obstacle sampling, in metres.
const MIN_RAY_DEPTH: f32 = 0.05;
/// Tiny horizontal inset so clamped sample points stay inside solid bounds.
const BOUNDS_INSET: f32 = 1.0e-3;
/// Small leg length floor to avoid degenerate divisions.
const MIN_LEG: f32 = 1.0e-4;
/// Parallel ray delta threshold for 2D slab tests.
const SLAB_EPS: f32 = 1.0e-7;

/// A point on the ground and which way the ground faces there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spot {
	pub at: Vec3,
	pub normal: Vec3,
	/// The collider this ground came from, when it is a walkable surface.
	pub whose: Option<Whose>,
}

/// A low obstacle protruding above the ground along a foot's swing corridor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Obstacle {
	/// Highest point of the obstacle along the corridor, in world Y metres.
	pub top: f32,
	/// Where the obstacle begins along the stride (`0` = lift-off, `1` = landing).
	pub enter: f32,
	/// Where the obstacle ends along the stride (`0` = lift-off, `1` = landing).
	pub exit: f32,
}

impl Spot {
	pub const fn level(at: Vec3) -> Self {
		Self {
			at,
			normal: Vec3::Y,
			whose: None,
		}
	}

	/// How high this ground is under or over `point`, were it to go on.
	pub fn height(&self, point: Vec3) -> f32 {
		let away = point - self.at;
		self.at.y - (away.x * self.normal.x + away.z * self.normal.z) / self.normal.y
	}

	/// The same ground, seen over or under `point`.
	pub fn at(&self, point: Vec3) -> Self {
		Self {
			at: point.with_y(self.height(point)),
			normal: self.normal,
			whose: self.whose,
		}
	}

	/// How much it rises along `way`, a level direction, for each metre.
	pub fn grade(&self, way: Vec3) -> f32 {
		-(way.x * self.normal.x + way.z * self.normal.z) / self.normal.y
	}

	/// The turn that lays something level on it.
	pub fn tilt(&self) -> Quat {
		Quat::from_rotation_arc(Vec3::Y, self.normal)
	}
}

/// A collider to stand on.
#[derive(Clone, Debug, PartialEq)]
struct Solid {
	whose: Whose,
	at: Vec3,
	turn: Quat,
	form: Form,
	/// How much larger that is than the collider.
	seam: f32,
	lowest: Vec3,
	highest: Vec3,
}

impl Solid {
	fn new(placed: &Placed) -> Self {
		let (form, seam) = match &placed.form {
			Form::Shape(ColliderShape::Box { half_extents }) => {
				let half_extents = half_extents + SEAM;
				(Form::Shape(ColliderShape::Box { half_extents }), SEAM)
			}
			form => (form.clone(), 0.0),
		};
		let (lowest, highest) = match form {
			Form::Shape(shape) => collider_aabb(placed.at, placed.turn, shape),
			Form::Mesh(_) => (placed.lowest, placed.highest),
		};

		Self {
			whose: placed.whose,
			at: placed.at,
			turn: placed.turn,
			form,
			seam,
			lowest,
			highest,
		}
	}

	/// Tells `found` how far down from `point` there is any of it within
	/// `furthest`, and which way it faces there. `found` returns how far down
	/// that is still of interest.
	fn below(&self, point: Vec3, furthest: f32, mut found: impl FnMut(f32, Vec3) -> f32) {
		let (at, turn) = (self.at, self.turn);

		match &self.form {
			Form::Shape(shape) => {
				let hit = ray_vs_shape(point, Vec3::NEG_Y, furthest, at, turn, *shape);

				if let Some((distance, normal)) = hit {
					found(distance, normal);
				}
			}
			Form::Mesh(mesh) => {
				let down = Sweep::new(point, Vec3::NEG_Y, 0.0).seen_from(at, turn);
				mesh.along(&down, furthest, |touch| {
					found(touch.distance, turn * touch.normal)
				});
			}
		}
	}

	/// Whether any of it may be straight under or over `point`.
	fn is_in_line(&self, point: Vec3) -> bool {
		let (lowest, highest) = (self.lowest, self.highest);

		(lowest.x..=highest.x).contains(&point.x) && (lowest.z..=highest.z).contains(&point.z)
	}

	/// Whether this solid is a convex planar primitive whose top face can never
	/// bulge above a plane touching it.
	const fn is_planar(&self) -> bool {
		matches!(
			self.form,
			Form::Shape(ColliderShape::Box { .. } | ColliderShape::Plane { .. })
		)
	}

	/// Highest upward-facing surface on this solid below `point` within `depth`.
	fn highest_below(&self, point: Vec3, depth: f32) -> Option<f32> {
		let mut nearest = depth;
		let mut hit_y = None;

		self.below(point, depth, |distance, normal| {
			if distance > INSIDE && distance < nearest && normal.y > 0.0 {
				nearest = distance;
				hit_y = Some(point.y - distance - self.seam);
			}

			nearest
		});

		hit_y
	}
}

/// Everything in a world there is to stand on.
#[derive(Debug, Default)]
pub(super) struct Ground {
	colliders: ColliderIndex,
	/// The ones around the character that is being stepped.
	near: Vec<Solid>,
	/// The bodies of characters, which are nothing to stand on.
	bodies: Vec<Entity>,
	/// The layers there is anything to stand on in.
	layers: u32,
}

impl Ground {
	/// Looks at where every collider is now. The world's own list of them stays
	/// here until [`Self::leave`].
	pub fn survey(&mut self, world: &mut World) {
		self.bodies.clear();
		let bodies = &mut self.bodies;
		world.for_each_read::<(Entity, &CharacterController)>(|(entity, _)| bodies.push(entity));
		world.for_each_read::<(Entity, &Character)>(|(entity, _)| {
			bodies.extend(ancestors(world, entity));
		});
		bodies.sort_unstable();
		bodies.dedup();

		self.colliders = world.take_colliders();
		self.layers = self.colliders.layers(&self.bodies);
	}

	/// Gives the world back its list of colliders.
	pub fn leave(&mut self, world: &mut World) {
		world.return_colliders(std::mem::take(&mut self.colliders));
	}

	/// Narrows what [`Self::under`] looks at down to `layers` and to what is
	/// within `reach` of `at`. Whether there is any ground in the world.
	pub fn approach(&mut self, at: Vec3, reach: f32, layers: u32) -> bool {
		let (from, to) = (at - reach, at + reach);
		let (near, bodies) = (&mut self.near, &self.bodies);
		near.clear();
		// A box that leans grows by more than its seam.
		let margin = SEAM * 2.0;

		self.colliders.near(from - margin, to + margin, |placed| {
			if placed.is_sensor
				|| placed.layer & layers == 0
				|| bodies.binary_search(&placed.whose.entity).is_ok()
			{
				return;
			}

			let solid = Solid::new(placed);

			if solid.lowest.cmple(to).all() && solid.highest.cmpge(from).all() {
				near.push(solid);
			}
		});

		// Where two of them are as high as each other, the last one counts. So
		// the order must not come from what moved when.
		near.sort_unstable_by_key(|solid| solid.whose);

		self.layers & layers != 0
	}

	/// The highest ground under `point`, no further than `depth` below it. Where
	/// there are only walls, a foot stands level on the edge of one.
	pub fn under(&self, point: Vec3, depth: f32) -> Option<Spot> {
		let mut furthest = depth;
		let mut found = None;
		let mut wall: Option<f32> = None;

		for solid in self.near.iter().filter(|solid| solid.is_in_line(point)) {
			solid.below(point, furthest, |distance, normal| {
				if distance <= INSIDE {
					return furthest;
				}

				if normal.y > LEAST_UP {
					furthest = distance;
					let depth = distance + solid.seam / normal.y;
					found = Some(Spot {
						at: point - Vec3::Y * depth,
						normal,
						whose: Some(solid.whose),
					});
				} else {
					wall = Some(wall.map_or(distance, |nearest| nearest.min(distance)));
				}

				furthest
			});
		}

		found.or_else(|| wall.map(|distance| Spot::level(point - Vec3::Y * distance)))
	}

	/// Finds the highest low obstacle protruding above the ground between
	/// `from` (lift-off) and `to` (landing) within `half_width` of the stride
	/// centerline. Returns `None` without casting rays when no collider's
	/// bounds intersect the corridor above the baseline ground.
	pub fn obstacle_along(
		&self,
		from: &Spot,
		to: &Spot,
		half_width: f32,
		leg: f32,
	) -> Option<Obstacle> {
		let way = Vec3::new(to.at.x - from.at.x, 0.0, to.at.z - from.at.z);
		let length = way.length();

		if length <= MIN_STRIDE || leg <= MIN_LEG || self.near.is_empty() {
			return None;
		}

		let side = Vec3::Y.cross(way / length);
		let pad = (half_width * side.x.abs(), half_width * side.z.abs());
		let corridor = Corridor {
			from,
			to,
			way,
			pad,
			half_width,
			floor_low: from.at.y.min(to.at.y),
			ceiling: from.at.y.max(to.at.y) + MAX_STEP_OVER * leg,
			min_bump: OBSTACLE_MIN * leg,
		};

		let mut merged: Option<Obstacle> = None;

		for solid in &self.near {
			if let Some(found) = check_obstacle_solid(solid, &corridor) {
				merged = Some(merge_obstacle(merged, found));
			}
		}

		merged
	}
}

/// Parameters for sampling obstacles along one stride segment.
struct Corridor<'a> {
	from: &'a Spot,
	to: &'a Spot,
	way: Vec3,
	pad: (f32, f32),
	half_width: f32,
	floor_low: f32,
	ceiling: f32,
	min_bump: f32,
}

fn merge_obstacle(previous: Option<Obstacle>, next: Obstacle) -> Obstacle {
	match previous {
		Some(prev) => Obstacle {
			top: prev.top.max(next.top),
			enter: prev.enter.min(next.enter),
			exit: prev.exit.max(next.exit),
		},
		None => next,
	}
}

/// Rejects non-obstacle solids cheaply via planar identity and AABB checks,
/// then samples candidate solids along their corridor span.
fn check_obstacle_solid(solid: &Solid, corridor: &Corridor<'_>) -> Option<Obstacle> {
	let is_endpoint =
		Some(solid.whose) == corridor.from.whose || Some(solid.whose) == corridor.to.whose;

	if solid.is_planar() && is_endpoint {
		return None;
	}

	if solid.highest.y <= corridor.floor_low + corridor.min_bump
		|| solid.lowest.y >= corridor.ceiling
	{
		return None;
	}

	let span = segment_box_xz(
		(corridor.from.at, corridor.way),
		(solid.lowest, solid.highest),
		corridor.pad,
	)?;

	sample_obstacle(solid, corridor, span)
}

/// Casts downward samples across `span` on `solid` and returns the protruding
/// obstacle envelope, if any point rises above the baseline ground.
fn sample_obstacle(
	solid: &Solid,
	corridor: &Corridor<'_>,
	(seg_in, seg_out): (f32, f32),
) -> Option<Obstacle> {
	let ray_top = corridor.ceiling + RAY_HEADROOM;
	let depth = (ray_top - corridor.floor_low).max(MIN_RAY_DEPTH);
	let half_step = 0.5 * (seg_out - seg_in) / (OBSTACLE_SAMPLES - 1) as f32;
	let low_x = (solid.lowest.x + BOUNDS_INSET).min(solid.highest.x);
	let high_x = (solid.highest.x - BOUNDS_INSET).max(low_x);
	let low_z = (solid.lowest.z + BOUNDS_INSET).min(solid.highest.z);
	let high_z = (solid.highest.z - BOUNDS_INSET).max(low_z);
	let radius = corridor.half_width + INSIDE;
	let max_dist_sq = radius * radius;

	let mut best: Option<Obstacle> = None;

	for step in 0..OBSTACLE_SAMPLES {
		let share = step as f32 / (OBSTACLE_SAMPLES - 1) as f32;
		let progress = seg_in + (seg_out - seg_in) * share;
		let point_x = corridor.from.at.x + corridor.way.x * progress;
		let point_z = corridor.from.at.z + corridor.way.z * progress;
		let sample_x = point_x.clamp(low_x, high_x);
		let sample_z = point_z.clamp(low_z, high_z);

		if (sample_x - point_x).hypot(sample_z - point_z).powi(2) > max_dist_sq {
			continue;
		}

		let sample = Vec3::new(sample_x, ray_top, sample_z);
		let Some(hit_y) = solid.highest_below(sample, depth) else {
			continue;
		};

		let baseline = corridor.from.height(sample).max(corridor.to.height(sample));

		if hit_y <= baseline + corridor.min_bump || hit_y > corridor.ceiling {
			continue;
		}

		let found = Obstacle {
			top: hit_y,
			enter: (progress - half_step).max(0.0),
			exit: (progress + half_step).min(1.0),
		};
		best = Some(merge_obstacle(best, found));
	}

	best
}

/// 2D slab intersection of horizontal segment `from + t * way` (`t in 0..=1`)
/// with an AABB padded laterally by `(pad_x, pad_z)`.
fn segment_box_xz(
	(from, way): (Vec3, Vec3),
	(lowest, highest): (Vec3, Vec3),
	(pad_x, pad_z): (f32, f32),
) -> Option<(f32, f32)> {
	let range = slab(
		(from.x, way.x),
		(lowest.x - pad_x, highest.x + pad_x),
		(0.0, 1.0),
	)?;
	slab(
		(from.z, way.z),
		(lowest.z - pad_z, highest.z + pad_z),
		range,
	)
}

fn slab(
	(origin, delta): (f32, f32),
	(min_bound, max_bound): (f32, f32),
	(t_min, t_max): (f32, f32),
) -> Option<(f32, f32)> {
	if delta.abs() < SLAB_EPS {
		return (origin >= min_bound && origin <= max_bound).then_some((t_min, t_max));
	}

	let inv = 1.0 / delta;
	let first = (min_bound - origin) * inv;
	let second = (max_bound - origin) * inv;
	let next_min = t_min.max(first.min(second));
	let next_max = t_max.min(first.max(second));

	(next_min <= next_max).then_some((next_min, next_max))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::hierarchy::Transform3d;
	use crate::physics::Collider;
	use crate::random_world::Dice;
	use crate::random_world::happen;
	use crate::triangle_mesh::MeshCollider;

	fn ground(blocks: &[(Transform3d, Collider)]) -> Ground {
		let mut world = World::new();

		for (place, collider) in blocks {
			world.spawn((*place, *collider));
		}

		let mut ground = Ground::default();
		ground.survey(&mut world);
		assert!(ground.approach(Vec3::ZERO, 2.0, u32::MAX));

		ground
	}

	fn block(x: f32, top: f32, tilt: f32) -> (Transform3d, Collider) {
		let turn = Quat::from_rotation_z(tilt);
		let mut place = Transform3d::from_translation(Vec3::new(x, top, 0.0) - turn * Vec3::Y);
		place.rotation = turn;

		(place, Collider::cuboid(Vec3::new(0.5, 1.0, 2.0)))
	}

	#[test]
	fn ground_goes_on_the_way_it_faces() {
		let spot = Spot {
			at: Vec3::new(1.0, 2.0, 3.0),
			normal: Vec3::new(-1.0, 2.0, 0.0).normalize(),
			whose: None,
		};
		let point = Vec3::new(3.0, 0.0, 5.0);
		assert!((spot.height(point) - 3.0).abs() < 1.0e-5);
		assert!((spot.grade(Vec3::X) - 0.5).abs() < 1.0e-5);
		assert!(spot.grade(Vec3::Z).abs() < 1.0e-5);
		assert!(spot.at(point).at.distance(Vec3::new(3.0, 3.0, 5.0)) < 1.0e-5);
		assert!((spot.tilt() * Vec3::Y).distance(spot.normal) < 1.0e-5);
	}

	#[test]
	fn finds_the_highest_ground_within_reach() {
		let ground = ground(&[
			block(0.0, 0.0, 0.0),
			block(0.2, 0.3, 0.0),
			block(0.9, 0.5, 0.2),
		]);
		let under = |x: f32, depth| ground.under(Vec3::new(x, 1.0, 0.0), depth);
		let near = |found: Option<Spot>, height: f32| {
			let found = found.unwrap();
			assert!((found.at.y - height).abs() < 1.0e-4, "{found:?}");
		};
		near(under(-0.4, 2.0), 0.0);
		near(under(0.0, 2.0), 0.3);
		assert_eq!(under(-0.4, 0.9), None, "that far down there is none");
		assert_eq!(under(-0.7, 2.0), None);
		// What it is inside of is not under it.
		near(ground.under(Vec3::new(0.2, 0.1, 0.0), 1.0), 0.0);

		let tilted = under(0.9, 2.0).unwrap();
		near(Some(tilted), 0.5);
		let faces = Vec3::new(-0.2_f32.sin(), 0.2_f32.cos(), 0.0);
		assert!(tilted.normal.distance(faces) < 1.0e-4, "{tilted:?}");
	}

	#[test]
	fn a_seam_is_no_hole_and_a_wall_no_floor() {
		let side_by_side = ground(&[block(-0.5, 0.0, 0.0), block(0.5, 0.0, 0.0)]);
		let seam = side_by_side.under(Vec3::Y, 2.0).unwrap();
		assert!(seam.at.y.abs() < 1.0e-5, "{seam:?}");

		// The steep side of a block that leans, with a floor below it or not.
		let leaning = block(0.0, 0.0, 0.3);
		let over = Vec3::new(0.7, 1.0, 0.0);
		let wall = ground(&[leaning]).under(over, 3.0).unwrap();
		assert_eq!(wall.normal, Vec3::Y);
		assert!((-0.6..-0.5).contains(&wall.at.y), "{wall:?}");
		let floor = ground(&[leaning, block(0.7, -0.9, 0.0)]).under(over, 3.0);
		assert!((floor.unwrap().at.y + 0.9).abs() < 1.0e-4, "{floor:?}");
	}

	#[test]
	fn only_what_is_near_and_on_the_layer_is_looked_at() {
		let mut ground = ground(&[block(0.0, 0.0, 0.0)]);
		let under = |ground: &Ground| ground.under(Vec3::Y, 2.0).is_some();
		assert!(under(&ground));
		assert!(ground.approach(Vec3::X * 9.0, 2.0, u32::MAX));
		assert!(!under(&ground), "it is out of reach, but there is ground");
		let other = !Collider::sphere(1.0).layer;
		assert!(
			!ground.approach(Vec3::ZERO, 2.0, other),
			"none on that layer"
		);
		assert!(!under(&ground));
	}

	/// What [`Ground::approach`] says and finds, from a look at every collider.
	fn search(world: &World, at: Vec3, reach: f32, layers: u32) -> (bool, Vec<Solid>) {
		let mut all = Vec::new();
		world.for_each_read::<(Entity, &Transform3d, &Collider)>(|(entity, place, collider)| {
			all.push(Placed::new(entity, place, collider));
		});
		world.for_each_read::<(Entity, &Transform3d, &MeshCollider)>(
			|(entity, place, collider)| all.push(Placed::of_mesh(entity, place, collider)),
		);
		all.retain(|placed| {
			!placed.is_sensor
				&& placed.layer & layers != 0
				&& !world.has_component::<CharacterController>(placed.whose.entity)
		});
		let mut near: Vec<_> = all.iter().map(Solid::new).collect();
		near.retain(|solid| {
			solid.lowest.cmple(at + reach).all() && solid.highest.cmpge(at - reach).all()
		});
		near.sort_unstable_by_key(|solid| solid.whose);

		(!all.is_empty(), near)
	}

	/// Looks around in a few places, and compares with a look at everything.
	/// Returns how much it found.
	fn compare(ground: &mut Ground, world: &World, dice: &mut Dice, all: &[Entity]) -> usize {
		let mut found = 0;

		for _ in 0..8 {
			let entity = all.get(dice.below(all.len().max(1)));
			let place = entity.and_then(|entity| world.get_component::<Transform3d>(*entity));
			let by = Vec3::new(dice.roll(-4.0, 4.0), 0.0, dice.roll(-4.0, 4.0));
			let at = place.map_or(Vec3::ZERO, |place| place.translation) + by;
			let reach = [0.3, 2.7, 2.7, 40.0, 5.0e4][dice.below(5)];
			let layers = [1, 2, 4, u32::MAX][dice.below(4)];
			let any = ground.approach(at, reach, layers);
			assert_eq!((any, ground.near.clone()), search(world, at, reach, layers));
			found += ground.near.len();
		}

		found
	}

	#[test]
	fn finds_what_a_look_at_every_collider_finds() {
		let mut found = 0;

		for seed in 0..40 {
			let mut dice = Dice::new(seed, f32::INFINITY);
			let mut world = World::new();
			let mut ground = Ground::default();
			let mut all = Vec::new();

			for _ in 0..60 {
				(0..dice.below(9)).for_each(|_| happen(&mut world, &mut dice, &mut all));

				// A system may have run since, or not.
				if dice.below(2) == 0 {
					world.increment_change_tick();
				}

				ground.survey(&mut world);
				found += compare(&mut ground, &world, &mut dice, &all);
				ground.leave(&mut world);
			}
		}

		assert!(found > 20_000, "{found} is hardly any");
	}

	#[test]
	fn of_two_as_high_the_same_one_counts_whatever_moved() {
		let mut world = World::new();
		let ramp = |turn: f32| {
			let mut place = Transform3d::from_translation(Vec3::ZERO);
			place.rotation = Quat::from_rotation_z(turn);
			(place, Collider::sphere(1.0))
		};
		let first = world.spawn(ramp(0.0));
		world.spawn((Transform3d::from_xyz(9.0, 0.0, 0.0), Collider::sphere(1.0)));
		let second = world.spawn(ramp(0.1));
		let mut ground = Ground::default();
		let mut order = |world: &mut World| {
			ground.survey(world);
			ground.approach(Vec3::ZERO, 2.0, u32::MAX);
			ground.leave(world);
			ground
				.near
				.iter()
				.map(|solid| solid.whose.entity)
				.collect::<Vec<_>>()
		};
		assert_eq!(order(&mut world), [first, second]);

		// It leaves and comes back, so it is the last to be put in.
		let away = |world: &mut World, x: f32| {
			world
				.get_component_mut::<Transform3d>(first)
				.unwrap()
				.translation
				.x = x;
		};
		away(&mut world, 50.0);
		assert_eq!(order(&mut world), [second]);
		away(&mut world, 0.0);
		assert_eq!(order(&mut world), [first, second]);
	}

	const TEST_HALF_WIDTH: f32 = 0.05;
	const TEST_LEG: f32 = 0.84;
	const TEST_FLOOR_HALF: Vec3 = Vec3::new(4.0, 0.5, 4.0);
	const TEST_STRIDE_HALF: f32 = 0.4;
	const TEST_PROBE_Y: f32 = 0.5;
	const TEST_PROBE_DEPTH: f32 = 1.0;

	fn flat_floor() -> (Transform3d, Collider) {
		(
			Transform3d::from_xyz(0.0, -TEST_FLOOR_HALF.y, 0.0),
			Collider::cuboid(TEST_FLOOR_HALF),
		)
	}

	fn stride_ends(ground: &Ground) -> (Spot, Spot) {
		let from = ground
			.under(
				Vec3::new(0.0, TEST_PROBE_Y, -TEST_STRIDE_HALF),
				TEST_PROBE_DEPTH,
			)
			.unwrap();
		let to = ground
			.under(
				Vec3::new(0.0, TEST_PROBE_Y, TEST_STRIDE_HALF),
				TEST_PROBE_DEPTH,
			)
			.unwrap();
		(from, to)
	}

	#[test]
	fn obstacle_along_ignores_flat_slopes_off_path_and_walls() {
		const SLOPE_TILT: f32 = 0.25;
		const SIDE_X: f32 = 0.5;
		const WALL_HALF: Vec3 = Vec3::new(0.3, 1.0, 0.08);
		const SIDE_HALF: Vec3 = Vec3::new(0.1, 0.09, 0.08);

		let floor = flat_floor();
		let flat = ground(&[floor]);
		let (from, to) = stride_ends(&flat);
		assert_eq!(
			flat.obstacle_along(&from, &to, TEST_HALF_WIDTH, TEST_LEG),
			None
		);

		let slope = ground(&[block(0.0, 0.0, SLOPE_TILT)]);
		let slope_from = slope.under(Vec3::new(-0.3, 1.0, 0.0), 2.0).unwrap();
		let slope_to = slope.under(Vec3::new(0.3, 1.0, 0.0), 2.0).unwrap();
		assert_eq!(
			slope.obstacle_along(&slope_from, &slope_to, TEST_HALF_WIDTH, TEST_LEG),
			None
		);

		let side_box = (
			Transform3d::from_xyz(SIDE_X, SIDE_HALF.y, 0.0),
			Collider::cuboid(SIDE_HALF),
		);
		assert_eq!(
			ground(&[floor, side_box]).obstacle_along(&from, &to, TEST_HALF_WIDTH, TEST_LEG),
			None
		);

		let wall = (
			Transform3d::from_xyz(0.0, WALL_HALF.y, 0.0),
			Collider::cuboid(WALL_HALF),
		);
		assert_eq!(
			ground(&[floor, wall]).obstacle_along(&from, &to, TEST_HALF_WIDTH, TEST_LEG),
			None
		);
	}

	#[test]
	fn obstacle_along_detects_box_capsule_and_mesh_obstacles() {
		use std::f32::consts::FRAC_PI_2;
		use std::sync::Arc;

		use leptoskit_3d::Asset;
		use leptoskit_3d::ProceduralMaterial;

		use crate::triangle_mesh::TriangleMesh;

		const BOX_TOP: f32 = 0.18;
		const BOX_HALF: Vec3 = Vec3::new(0.3, BOX_TOP * 0.5, 0.08);
		const LOG_RADIUS: f32 = 0.08;
		const LOG_HALF_LENGTH: f32 = 0.35;
		const STOOL_SIZE: [f32; 3] = [0.35, 0.20, 0.16];
		const TOLERANCE: f32 = 0.01;
		const APPROACH_REACH: f32 = 2.0;

		let floor = flat_floor();
		let flat = ground(&[floor]);
		let (from, to) = stride_ends(&flat);

		let box_obs = (
			Transform3d::from_xyz(0.0, BOX_HALF.y, 0.0),
			Collider::cuboid(BOX_HALF),
		);
		let found = ground(&[floor, box_obs])
			.obstacle_along(&from, &to, TEST_HALF_WIDTH, TEST_LEG)
			.expect("box obstacle detected");
		assert!((found.top - BOX_TOP).abs() < TOLERANCE, "{found:?}");
		assert!(found.enter < found.exit, "{found:?}");

		let mut log_place = Transform3d::from_xyz(0.0, LOG_RADIUS, 0.0);
		log_place.rotation = Quat::from_rotation_z(FRAC_PI_2);
		let log = (log_place, Collider::capsule(LOG_RADIUS, LOG_HALF_LENGTH));
		let found = ground(&[floor, log])
			.obstacle_along(&from, &to, TEST_HALF_WIDTH, TEST_LEG)
			.expect("capsule log detected");
		assert!(
			(found.top - LOG_RADIUS * 2.0).abs() < TOLERANCE,
			"{found:?}"
		);

		let mut world = World::new();
		world.spawn(floor);
		let stool_model = Asset::box_mesh(STOOL_SIZE, ProceduralMaterial::new());
		let stool_mesh = Arc::new(TriangleMesh::new(stool_model.pieces()).unwrap());
		world.spawn((
			Transform3d::from_xyz(0.0, STOOL_SIZE[1] * 0.5, 0.0),
			MeshCollider::new(stool_mesh),
		));

		let mut mesh_ground = Ground::default();
		mesh_ground.survey(&mut world);
		assert!(mesh_ground.approach(Vec3::ZERO, APPROACH_REACH, u32::MAX));
		let (mesh_from, mesh_to) = stride_ends(&mesh_ground);
		let found = mesh_ground
			.obstacle_along(&mesh_from, &mesh_to, TEST_HALF_WIDTH, TEST_LEG)
			.expect("mesh obstacle detected");
		assert!((found.top - STOOL_SIZE[1]).abs() < TOLERANCE, "{found:?}");
	}
}
