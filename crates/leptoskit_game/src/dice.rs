//! Repeatable random choices for tests that try many worlds.

use glam::Quat;
use glam::Vec3;

use crate::ecs::Entity;
use crate::hierarchy::GlobalTransform;
use crate::hierarchy::Parent;
use crate::hierarchy::Transform3d;
use crate::hierarchy::detach_parent;
use crate::hierarchy::set_parent;
use crate::world::Transform;
use crate::world::World;

pub(crate) struct Dice(u64);

impl Dice {
	pub(crate) const fn new(seed: u64) -> Self {
		Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
	}

	/// A number below `sides`.
	pub(crate) fn roll(&mut self, sides: usize) -> usize {
		self.0 ^= self.0 << 13;
		self.0 ^= self.0 >> 7;
		self.0 ^= self.0 << 17;
		(self.0 >> 16) as usize % sides
	}

	pub(crate) fn pick<T: Copy>(&mut self, from: &[T]) -> Option<T> {
		(!from.is_empty()).then(|| from[self.roll(from.len())])
	}
}

fn is_under(world: &World, entity: Entity, ancestor: Entity) -> bool {
	entity == ancestor
		|| world
			.get_component::<Parent>(entity)
			.is_some_and(|parent| is_under(world, parent.0, ancestor))
}

fn anywhere(dice: &mut Dice) -> Transform3d {
	Transform3d::from_xyz(dice.roll(9) as f32, dice.roll(9) as f32, 1.0)
		.with_rotation(Quat::from_rotation_y(dice.roll(7) as f32))
		.with_scale(Vec3::splat(1.0 + dice.roll(3) as f32))
}

/// Changes `world` fewer than `most` times, in the ways a game can.
pub(crate) fn change_a_few(
	world: &mut World,
	entities: &mut Vec<Entity>,
	dice: &mut Dice,
	most: usize,
) {
	for _ in 0..dice.roll(most) {
		change(world, entities, dice);
	}
}

/// Changes `world` in one of the ways a game can.
pub(crate) fn change(world: &mut World, entities: &mut Vec<Entity>, dice: &mut Dice) {
	let (Some(entity), Some(other)) = (dice.pick(entities), dice.pick(entities)) else {
		let place = anywhere(dice);
		entities.push(world.spawn((place,)));

		return;
	};

	match dice.roll(14) {
		0 | 1 => {
			let place = anywhere(dice);
			entities.push(world.spawn((place, 0_u8)));
		}
		2 => entities.push(world.spawn((Transform {
			position: [dice.roll(9) as f32, 0.0, 0.0],
		},))),
		3 => {
			let place = anywhere(dice);
			entities.push(world.spawn((place, Parent(entity))));
		}
		4 => {
			world.despawn(entity);
			entities.retain(|kept| *kept != entity);
		}
		5 | 6 => {
			set_parent(world, entity, other);
		}
		7 => detach_parent(world, entity),

		8 if !is_under(world, other, entity) => {
			world.insert_component(entity, Parent(other));
		}

		9 => {
			world.remove_component::<Transform3d>(entity);
		}
		10 => {
			let place = anywhere(dice);
			world.insert_component(entity, place);
		}
		11 => {
			world.remove_component::<GlobalTransform>(entity);
		}
		12 => {
			world.insert_component(entity, GlobalTransform::IDENTITY);
		}
		_ => {
			if let Some(place) = world.get_component_mut::<Transform3d>(entity) {
				*place = anywhere(dice);
			}
		}
	}
}
