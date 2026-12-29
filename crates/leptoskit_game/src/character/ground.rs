//! The ground under a character's feet: the simulation's colliders, looked at
//! from above.

use glam::Quat;
use glam::Vec3;

use super::Character;
use super::ancestors;
use crate::collider_index::ColliderIndex;
use crate::collider_index::Placed;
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

/// A point on the ground and which way the ground faces there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spot {
	pub at: Vec3,
	pub normal: Vec3,
}

impl Spot {
	pub const fn level(at: Vec3) -> Self {
		Self {
			at,
			normal: Vec3::Y,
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
#[derive(Clone, Copy, Debug, PartialEq)]
struct Solid {
	entity: Entity,
	at: Vec3,
	turn: Quat,
	shape: ColliderShape,
	/// How much larger that is than the collider.
	seam: f32,
	lowest: Vec3,
	highest: Vec3,
}

impl Solid {
	fn new(placed: &Placed) -> Self {
		let (shape, seam) = match placed.shape {
			ColliderShape::Box { half_extents } => {
				let half_extents = half_extents + SEAM;
				(ColliderShape::Box { half_extents }, SEAM)
			}
			shape => (shape, 0.0),
		};
		let (lowest, highest) = collider_aabb(placed.at, placed.turn, shape);

		Self {
			entity: placed.entity,
			at: placed.at,
			turn: placed.turn,
			shape,
			seam,
			lowest,
			highest,
		}
	}

	/// Whether any of it may be straight under or over `point`.
	fn is_in_line(&self, point: Vec3) -> bool {
		let (lowest, highest) = (self.lowest, self.highest);

		(lowest.x..=highest.x).contains(&point.x) && (lowest.z..=highest.z).contains(&point.z)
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
	/// Looks at where every collider is now.
	pub fn survey(&mut self, world: &World) {
		self.bodies.clear();
		let bodies = &mut self.bodies;
		world.for_each_read::<(Entity, &CharacterController)>(|(entity, _)| bodies.push(entity));
		world.for_each_read::<(Entity, &Character)>(|(entity, _)| {
			bodies.extend(ancestors(world, entity));
		});
		bodies.sort_unstable();
		bodies.dedup();

		self.colliders.update(world);
		self.layers = self.colliders.layers(&self.bodies);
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
				|| bodies.binary_search(&placed.entity).is_ok()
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
		near.sort_unstable_by_key(|solid| solid.entity);

		self.layers & layers != 0
	}

	/// The highest ground under `point`, no further than `depth` below it. Where
	/// there are only walls, a foot stands level on the edge of one.
	pub fn under(&self, point: Vec3, depth: f32) -> Option<Spot> {
		let mut furthest = depth;
		let mut found = None;
		let mut wall: Option<f32> = None;

		for solid in self.near.iter().filter(|solid| solid.is_in_line(point)) {
			let hit = ray_vs_shape(
				point,
				Vec3::NEG_Y,
				furthest,
				solid.at,
				solid.turn,
				solid.shape,
			);
			let Some((distance, normal)) = hit.filter(|(distance, _)| *distance > INSIDE) else {
				continue;
			};

			if normal.y > LEAST_UP {
				furthest = distance;
				let depth = distance + solid.seam / normal.y;
				found = Some(Spot {
					at: point - Vec3::Y * depth,
					normal,
				});
			} else {
				wall = Some(wall.map_or(distance, |nearest| nearest.min(distance)));
			}
		}

		found.or_else(|| wall.map(|distance| Spot::level(point - Vec3::Y * distance)))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::hierarchy::Transform3d;
	use crate::physics::Collider;

	fn ground(blocks: &[(Transform3d, Collider)]) -> Ground {
		let mut world = World::new();

		for (place, collider) in blocks {
			world.spawn((*place, *collider));
		}

		let mut ground = Ground::default();
		ground.survey(&world);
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

	/// Numbers that look random and are the same every time.
	struct Dice(u64);

	impl Dice {
		fn roll(&mut self, from: f32, to: f32) -> f32 {
			self.0 = self
				.0
				.wrapping_mul(0x5851_f42d_4c95_7f2d)
				.wrapping_add(0x1405_7b7e_f767_814f);

			from + (to - from) * ((self.0 >> 40) as f32 / (1_u64 << 24) as f32)
		}

		fn below(&mut self, count: usize) -> usize {
			self.roll(0.0, count as f32) as usize % count
		}

		/// Most are close together. Some are far off, or nowhere.
		fn point(&mut self) -> Vec3 {
			let far = [30.0, 30.0, 30.0, 30.0, 3.0e3, 3.0e7, f32::INFINITY][self.below(7)];

			Vec3::new(
				self.roll(-1.0, 1.0),
				self.roll(-0.1, 0.1),
				self.roll(-1.0, 1.0),
			) * far
		}

		fn place(&mut self) -> Transform3d {
			let mut place = Transform3d::from_translation(self.point());
			place.rotation = Quat::from_rotation_y(self.roll(0.0, 6.0));

			if self.below(2) == 0 {
				place.rotation *= Quat::from_rotation_x(self.roll(-1.0, 1.0));
			}

			place
		}

		fn collider(&mut self) -> Collider {
			let size = [0.1, 1.0, 1.0, 1.0, 9.0, 70.0, 900.0][self.below(7)];
			let mut half = || self.roll(0.05, 1.0) * size;
			let half = Vec3::new(half(), half(), half());
			let mut collider = match self.below(8) {
				0 => Collider::plane(Vec3::Y, self.roll(-2.0, 2.0)),
				1 => Collider::sphere(half.x),
				2 => Collider::capsule(half.x, half.y),
				_ => Collider::cuboid(half),
			};
			collider.offset = half * self.roll(-0.5, 0.5);
			collider.is_sensor = self.below(6) == 0;
			collider.layer = [1, 1, 2, 6, 1 << 31, 0][self.below(6)];

			collider
		}
	}

	/// Something that can happen to a world between two steps.
	fn happen(world: &mut World, dice: &mut Dice, all: &mut Vec<Entity>) {
		let any = all.get(dice.below(all.len().max(1))).copied();
		let Some(entity) = any.filter(|_| dice.below(3) > 0) else {
			all.push(world.spawn((dice.place(), dice.collider())));
			return;
		};

		match dice.below(10) {
			0 => {
				world.despawn(entity);
			}
			1 | 2 => {
				let by = Vec3::new(dice.roll(-3.0, 3.0), 0.0, dice.roll(-3.0, 3.0));

				if let Some(place) = world.get_component_mut::<Transform3d>(entity) {
					place.translation += by;
				}
			}
			3 => {
				world.insert_component(entity, dice.place());
			}
			4 => {
				world.insert_component(entity, dice.collider());
			}
			5 => {
				world.remove_component::<Collider>(entity);
			}
			6 => {
				world.remove_component::<Transform3d>(entity);
			}
			7 => {
				world.insert_component(entity, CharacterController::default());
			}
			8 => {
				world.remove_component::<CharacterController>(entity);
			}
			_ => world.for_each::<(&mut Transform3d, &Collider)>(|(place, _)| {
				place.translation.x += 0.7;
			}),
		}
	}

	/// What [`Ground::approach`] says and finds, from a look at every collider.
	fn search(world: &World, at: Vec3, reach: f32, layers: u32) -> (bool, Vec<Solid>) {
		let mut any = false;
		let mut near = Vec::new();
		world.for_each_read::<(Entity, &Transform3d, &Collider)>(|(entity, place, collider)| {
			if collider.is_sensor
				|| collider.layer & layers == 0
				|| world.has_component::<CharacterController>(entity)
			{
				return;
			}

			let middle = place.translation + place.rotation * collider.offset;
			let (shape, seam) = match collider.shape {
				ColliderShape::Box { half_extents } => {
					let half_extents = half_extents + SEAM;
					(ColliderShape::Box { half_extents }, SEAM)
				}
				shape => (shape, 0.0),
			};
			let (lowest, highest) = collider_aabb(middle, place.rotation, shape);
			any = true;

			if lowest.cmple(at + reach).all() && highest.cmpge(at - reach).all() {
				near.push(Solid {
					entity,
					at: middle,
					turn: place.rotation,
					shape,
					seam,
					lowest,
					highest,
				});
			}
		});
		near.sort_unstable_by_key(|solid| solid.entity);

		(any, near)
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
			let mut dice = Dice(seed);
			let mut world = World::new();
			let mut ground = Ground::default();
			let mut all = Vec::new();

			for _ in 0..60 {
				(0..dice.below(9)).for_each(|_| happen(&mut world, &mut dice, &mut all));

				// A system may have run since, or not.
				if dice.below(2) == 0 {
					world.increment_change_tick();
				}

				ground.survey(&world);
				found += compare(&mut ground, &world, &mut dice, &all);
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
		let mut order = |world: &World| {
			ground.survey(world);
			ground.approach(Vec3::ZERO, 2.0, u32::MAX);
			ground
				.near
				.iter()
				.map(|solid| solid.entity)
				.collect::<Vec<_>>()
		};
		assert_eq!(order(&world), [first, second]);

		// It leaves and comes back, so it is the last to be put in.
		let away = |world: &mut World, x: f32| {
			world
				.get_component_mut::<Transform3d>(first)
				.unwrap()
				.translation
				.x = x;
		};
		away(&mut world, 50.0);
		assert_eq!(order(&world), [second]);
		away(&mut world, 0.0);
		assert_eq!(order(&world), [first, second]);
	}
}
