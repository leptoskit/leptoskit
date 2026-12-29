//! Worlds full of colliders at random, in which things happen, for tests that
//! compare a quick search with a look at everything.

use glam::Quat;
use glam::Vec3;

use crate::ecs::Entity;
use crate::hierarchy::Transform3d;
use crate::physics::CharacterController;
use crate::physics::Collider;
use crate::world::World;

/// Numbers that look random and are the same every time.
pub(crate) struct Dice {
	state: u64,
	/// How far away anything is at most, in metres.
	furthest: f32,
}

impl Dice {
	pub fn new(seed: u64, furthest: f32) -> Self {
		Self {
			state: seed,
			furthest,
		}
	}

	/// A number between the two.
	pub fn roll(&mut self, from: f32, to: f32) -> f32 {
		self.state = self
			.state
			.wrapping_mul(0x5851_f42d_4c95_7f2d)
			.wrapping_add(0x1405_7b7e_f767_814f);

		from + (to - from) * ((self.state >> 40) as f32 / (1_u64 << 24) as f32)
	}

	/// One of the first `count` numbers from 0.
	pub fn below(&mut self, count: usize) -> usize {
		self.roll(0.0, count as f32) as usize % count
	}

	/// Most are close together. Some are far off, or nowhere.
	pub fn point(&mut self) -> Vec3 {
		let far = [30.0, 30.0, 30.0, 30.0, 3.0e3, 3.0e7, f32::INFINITY][self.below(7)];
		let far = far.min(self.furthest);

		Vec3::new(
			self.roll(-1.0, 1.0),
			self.roll(-0.1, 0.1),
			self.roll(-1.0, 1.0),
		) * far
	}

	pub fn place(&mut self) -> Transform3d {
		let mut place = Transform3d::from_translation(self.point());
		place.rotation = Quat::from_rotation_y(self.roll(0.0, 6.0));

		if self.below(2) == 0 {
			place.rotation *= Quat::from_rotation_x(self.roll(-1.0, 1.0));
		}

		place
	}

	pub fn collider(&mut self) -> Collider {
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
pub(crate) fn happen(world: &mut World, dice: &mut Dice, all: &mut Vec<Entity>) {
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
