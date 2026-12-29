//! The ground under a character's feet: the simulation's colliders, looked at
//! from above.

use glam::Quat;
use glam::Vec3;

use super::Character;
use super::ancestors;
use crate::ecs::Entity;
use crate::hierarchy::Transform3d;
use crate::physics::CharacterController;
use crate::physics::Collider;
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
#[derive(Clone, Copy, Debug)]
struct Solid {
	at: Vec3,
	turn: Quat,
	shape: ColliderShape,
	/// How much larger that is than the collider.
	seam: f32,
	lowest: Vec3,
	highest: Vec3,
	layer: u32,
}

impl Solid {
	/// Whether any of it may be straight under or over `point`.
	fn is_in_line(&self, point: Vec3) -> bool {
		let (lowest, highest) = (self.lowest, self.highest);

		(lowest.x..=highest.x).contains(&point.x) && (lowest.z..=highest.z).contains(&point.z)
	}
}

/// Everything in a world there is to stand on.
#[derive(Debug, Default)]
pub(super) struct Ground {
	solids: Vec<Solid>,
	/// The ones around the character that is being stepped.
	near: Vec<Solid>,
	/// The bodies of characters, which are nothing to stand on.
	bodies: Vec<Entity>,
}

impl Ground {
	/// Looks at where every collider is now.
	pub fn survey(&mut self, world: &World) {
		self.solids.clear();
		self.bodies.clear();
		let bodies = &mut self.bodies;
		world.for_each_read::<(Entity, &CharacterController)>(|(entity, _)| bodies.push(entity));
		world.for_each_read::<(Entity, &Character)>(|(entity, _)| {
			bodies.extend(ancestors(world, entity));
		});
		bodies.sort_unstable();

		world.for_each_read::<(Entity, &Transform3d, &Collider)>(|(entity, place, collider)| {
			if collider.is_sensor || self.bodies.binary_search(&entity).is_ok() {
				return;
			}

			let at = place.translation + place.rotation * collider.offset;
			let (shape, seam) = match collider.shape {
				ColliderShape::Box { half_extents } => {
					let half_extents = half_extents + SEAM;
					(ColliderShape::Box { half_extents }, SEAM)
				}
				shape => (shape, 0.0),
			};

			let (lowest, highest) = collider_aabb(at, place.rotation, shape);
			self.solids.push(Solid {
				at,
				turn: place.rotation,
				shape,
				seam,
				lowest,
				highest,
				layer: collider.layer,
			});
		});
	}

	/// Narrows what [`Self::under`] looks at down to `layers` and to what is
	/// within `reach` of `at`. Whether there is any ground in the world.
	pub fn approach(&mut self, at: Vec3, reach: f32, layers: u32) -> bool {
		let (from, to) = (at - reach, at + reach);
		let mut any = false;
		self.near.clear();

		for solid in &self.solids {
			if solid.layer & layers == 0 {
				continue;
			}

			any = true;

			if solid.lowest.cmple(to).all() && solid.highest.cmpge(from).all() {
				self.near.push(*solid);
			}
		}

		any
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
}
