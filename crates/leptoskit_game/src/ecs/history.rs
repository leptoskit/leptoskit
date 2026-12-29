//! What changed in a world since a reader last looked.
//!
//! A reader that keeps something for each entity, such as its node in a
//! scene, only has to look again at the entities that changed. Change ticks
//! name the ones that were written to. They cannot name one that is gone, so
//! the world keeps a short record of those as well.

use crate::ecs::Changed;
use crate::ecs::QueryFilter;
use crate::ecs::component::Component;
use crate::ecs::entity::Entity;
use crate::world::World;

/// The most losses a world remembers. A reader that missed more has so much
/// to do that it may as well look at everything.
const REMEMBERED: usize = 4096;

/// The entities that were despawned or lost a component, oldest first.
#[derive(Debug, Default)]
pub(crate) struct Losses {
	recent: Vec<Entity>,
	/// How many came before the first of `recent`.
	forgotten: u64,
}

impl Losses {
	pub(crate) fn push(&mut self, entity: Entity) {
		if self.recent.len() == REMEMBERED {
			self.recent.drain(..REMEMBERED / 2);
			self.forgotten += (REMEMBERED / 2) as u64;
		}

		self.recent.push(entity);
	}

	fn count(&self) -> u64 {
		self.forgotten + self.recent.len() as u64
	}
}

/// How much of a world's history a reader has read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Seen {
	tick: u32,
	losses: u64,
}

impl Seen {
	/// Everything `world` has been through up to now. What is written next is
	/// new to the reader.
	pub(crate) fn all(world: &mut World) -> Self {
		let seen = Self {
			tick: world.change_tick(),
			losses: world.ecs_ref().losses.count(),
		};
		world.increment_change_tick();
		seen
	}

	/// The tick to filter by: what [`Changed`] after it is new to the reader.
	pub(crate) const fn tick(self) -> u32 {
		self.tick
	}

	/// The entities that were despawned or lost a component since, or `None`
	/// when there were too many to remember. An entity can be in it twice, and
	/// one that only lost a component is still alive.
	pub(crate) fn losses(self, world: &World) -> Option<&[Entity]> {
		let losses = &world.ecs_ref().losses;
		let start = self.losses.checked_sub(losses.forgotten)?;
		losses.recent.get(usize::try_from(start).ok()?..)
	}
}

/// Visits every `T` on an entity matching `F` that a reader who has `seen` that
/// much has yet to look at, which is all of them for one who has seen nothing.
pub(crate) fn for_each_new<T: Component, F: QueryFilter>(
	world: &World,
	seen: Option<Seen>,
	mut visit: impl FnMut(Entity, &T),
) {
	match seen {
		Some(seen) => world.for_each_read_filtered::<(Entity, &T), (Changed<T>, F)>(
			seen.tick(),
			|(entity, value)| visit(entity, value),
		),
		None => world.for_each_read_filtered::<(Entity, &T), F>(0, |(entity, value)| {
			visit(entity, value);
		}),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_reader_is_told_what_is_gone_until_it_has_missed_too_much() {
		let mut world = World::new();
		let (first, second) = (world.spawn((1_u8, 1_u16)), world.spawn((2_u8,)));
		let seen = Seen::all(&mut world);
		assert_eq!(seen.losses(&world), Some(&[][..]));

		world.remove_component::<u16>(first);
		assert_eq!(world.remove_component::<u16>(first), None);
		world.despawn(second);
		assert!(!world.despawn(second));
		assert_eq!(seen.losses(&world), Some(&[first, second][..]));
		assert_eq!(Seen::all(&mut world).losses(&world), Some(&[][..]));

		for _ in 2..REMEMBERED {
			let entity = world.spawn((3_u8,));
			world.despawn(entity);
		}

		assert_eq!(seen.losses(&world).unwrap().len(), REMEMBERED);
		let last = world.spawn((3_u8,));
		let late = Seen::all(&mut world);
		world.despawn(last);
		assert_eq!(seen.losses(&world), None);
		assert_eq!(late.losses(&world), Some(&[last][..]));
	}

	#[test]
	fn what_is_written_after_a_look_is_new() {
		let mut world = World::new();
		let entity = world.spawn((1_u8,));
		world.spawn((2_u8, 'a'));
		let new = |world: &World, seen| {
			let mut values = Vec::new();
			for_each_new::<u8, ()>(world, seen, |_, value| values.push(*value));
			values
		};
		let seen = Seen::all(&mut world);
		assert_eq!(new(&world, Some(seen)), [0_u8; 0]);

		*world.get_component_mut::<u8>(entity).unwrap() = 3;
		assert_eq!(new(&world, Some(seen)), [3]);
		assert_eq!(new(&world, None), [3, 2]);
	}
}
