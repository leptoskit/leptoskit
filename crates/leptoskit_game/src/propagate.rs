//! World matrices, worked out again only for what moved.
//!
//! Most of a level never moves, so a propagation starts from the entities whose
//! transforms or parents changed since the last one and goes down from there.

use glam::Mat4;

use crate::ecs::Changed;
use crate::ecs::Entity;
use crate::ecs::With;
use crate::ecs::Without;
use crate::ecs::hash::FastMap;
use crate::ecs::hash::FastSet;
use crate::ecs::history::Seen;
use crate::ecs::history::for_each_new;
use crate::hierarchy::GlobalTransform;
use crate::hierarchy::Parent;
use crate::hierarchy::Transform3d;
use crate::world::Transform;
use crate::world::World;

/// An entity's place among its parent's children, by [`Parent`] alone, since a
/// game can insert one by hand.
#[derive(Debug, Default, Clone, Copy)]
struct Kin {
	/// The parent it names, which may be gone.
	parent: Option<Entity>,
	first_child: Option<Entity>,
	previous: Option<Entity>,
	next: Option<Entity>,
}

/// Entities in the order they were added, each of them once.
#[derive(Debug, Default)]
pub(crate) struct Roll {
	order: Vec<Entity>,
	members: FastSet<Entity>,
}

impl Roll {
	pub(crate) fn add(&mut self, entity: Entity) {
		if self.members.insert(entity) {
			self.order.push(entity);
		}
	}

	pub(crate) fn contains(&self, entity: Entity) -> bool {
		self.members.contains(&entity)
	}

	pub(crate) fn as_slice(&self) -> &[Entity] {
		&self.order
	}

	pub(crate) fn clear(&mut self) {
		self.order.clear();
		self.members.clear();
	}
}

/// Who is under whom, kept from one propagation to the next. A resource.
#[derive(Debug, Default)]
pub(crate) struct Family {
	/// Only the entities that have a parent or children.
	kin: FastMap<Entity, Kin>,
	/// What has been propagated, `None` before the first time.
	seen: Option<Seen>,
	/// The entities to work out this time.
	stale: Roll,
	/// The matrices worked out this time.
	resolved: FastMap<Entity, Mat4>,
	/// The entities being worked out, so a cycle built by hand ends.
	visiting: FastSet<Entity>,
}

/// Propagates local [`Transform3d`] (and legacy [`Transform`]) down [`Parent`]
/// chains into [`GlobalTransform`] components, inserting [`GlobalTransform`]
/// automatically on any entity that has a local transform.
///
/// The work follows what changed since the last call, so a level costs nothing
/// while it stands still, and [`Changed`]`<GlobalTransform>` finds the entities
/// that moved, whether by themselves or with a parent.
pub fn propagate_transforms(world: &mut World) {
	let mut family = std::mem::take(world.get_or_insert_default::<Family>());
	family.propagate(world);
	family.seen = Some(Seen::all(world));
	*world.get_or_insert_default() = family;
}

impl Family {
	/// Works out the matrices of what changed since the last call, or of
	/// everything when too much was lost since then to know what did.
	fn propagate(&mut self, world: &mut World) {
		let seen = self.seen.filter(|seen| seen.losses(world).is_some());
		let losses = seen.and_then(|seen| seen.losses(world));
		let mut stale = std::mem::take(&mut self.stale);

		if losses.is_none() {
			self.kin.clear();
		}

		for &entity in losses.unwrap_or_default() {
			if !world.has_component::<Parent>(entity) {
				self.link(entity, None);
			}

			stale.add(entity);
		}

		for_each_new::<Parent, ()>(world, seen, |entity, parent| {
			self.link(entity, Some(parent.0));
			stale.add(entity);
		});
		// Written by hand, and the hierarchy has the last word.
		for_each_new::<GlobalTransform, ()>(world, seen, |entity, _| stale.add(entity));
		for_each_new::<Transform, Without<Transform3d>>(world, seen, |entity, _| {
			stale.add(entity);
		});
		for_each_new::<Transform3d, With<Parent>>(world, seen, |entity, _| stale.add(entity));
		for_each_new::<Transform3d, Without<GlobalTransform>>(world, seen, |entity, _| {
			stale.add(entity);
		});

		// Most of what moves is under nothing and has been here before.
		if let Some(seen) = seen {
			type Moved = (Changed<Transform3d>, Without<Parent>);
			world.for_each_filtered::<(Entity, &mut GlobalTransform, &Transform3d), Moved>(
				seen.tick(),
				|(entity, global, local)| {
					global.0 = local.to_matrix();
					self.add_children(entity, &mut stale);
				},
			);
		}

		self.add_descendants(&mut stale);
		self.stale = stale;

		for index in 0..self.stale.as_slice().len() {
			let entity = self.stale.as_slice()[index];

			if local_matrix(world, entity).is_none() {
				continue;
			}

			let global = GlobalTransform(self.resolve(world, entity));

			if world.get_component::<GlobalTransform>(entity) != Some(&global) {
				world.insert_component(entity, global);
			}
		}

		self.stale.clear();
		self.resolved.clear();
	}

	fn add_children(&self, entity: Entity, roll: &mut Roll) {
		let mut child = self.kin.get(&entity).and_then(|kin| kin.first_child);

		while let Some(entity) = child {
			roll.add(entity);
			child = self.kin.get(&entity).and_then(|kin| kin.next);
		}
	}

	/// Adds everything that was under the entities on `roll` when the last
	/// propagation ended.
	pub(crate) fn add_descendants(&self, roll: &mut Roll) {
		if self.kin.is_empty() {
			return;
		}

		let mut index = 0;

		while let Some(&entity) = roll.as_slice().get(index) {
			self.add_children(entity, roll);
			index += 1;
		}
	}

	/// Puts `child` under `parent`, taking it from the one it was under.
	fn link(&mut self, child: Entity, parent: Option<Entity>) {
		let kin = self.kin.get(&child).copied().unwrap_or_default();

		if kin.parent == parent {
			return;
		}

		if let Some(old) = kin.parent {
			let before = match kin.previous {
				Some(previous) => &mut self.kin.entry(previous).or_default().next,
				None => &mut self.kin.entry(old).or_default().first_child,
			};
			*before = kin.next;

			if let Some(next) = kin.next {
				self.kin.entry(next).or_default().previous = kin.previous;
			}

			self.forget_if_alone(old);
		}

		let next = parent.and_then(|parent| {
			self.kin
				.entry(parent)
				.or_default()
				.first_child
				.replace(child)
		});

		if let Some(next) = next {
			self.kin.entry(next).or_default().previous = Some(child);
		}

		let kin = self.kin.entry(child).or_default();
		kin.parent = parent;
		kin.previous = None;
		kin.next = next;
		self.forget_if_alone(child);
	}

	fn forget_if_alone(&mut self, entity: Entity) {
		if self
			.kin
			.get(&entity)
			.is_some_and(|kin| kin.parent.is_none() && kin.first_child.is_none())
		{
			self.kin.remove(&entity);
		}
	}

	/// The world matrix of `entity`, which an entity without a local transform
	/// takes from its parent.
	fn resolve(&mut self, world: &World, entity: Entity) -> Mat4 {
		if let Some(matrix) = self.resolved.get(&entity) {
			return *matrix;
		}

		let local = local_matrix(world, entity);

		if !self.stale.contains(entity)
			&& local.is_some()
			&& let Some(global) = world.get_component::<GlobalTransform>(entity)
		{
			return global.0;
		}

		let local = local.unwrap_or(Mat4::IDENTITY);

		if !self.visiting.insert(entity) {
			return local;
		}

		let parent = world
			.get_component::<Parent>(entity)
			.filter(|parent| world.is_alive(parent.0));

		let matrix = match parent {
			Some(parent) => self.resolve(world, parent.0) * local,
			None => local,
		};

		self.visiting.remove(&entity);
		self.resolved.insert(entity, matrix);
		matrix
	}
}

fn local_matrix(world: &World, entity: Entity) -> Option<Mat4> {
	world
		.get_component::<Transform3d>(entity)
		.map(Transform3d::to_matrix)
		.or_else(|| {
			world
				.get_component::<Transform>(entity)
				.map(|local| Mat4::from_translation(local.position.into()))
		})
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dice::Dice;
	use crate::dice::change_a_few;
	use crate::hierarchy::set_parent;

	/// What `entity`'s matrix should be, from its transforms and parents alone.
	fn from_scratch(world: &World, entity: Entity) -> Mat4 {
		let local = local_matrix(world, entity).unwrap_or(Mat4::IDENTITY);

		match world.get_component::<Parent>(entity) {
			Some(parent) if world.is_alive(parent.0) => from_scratch(world, parent.0) * local,
			_ => local,
		}
	}

	fn follow_changes(seed: u64) {
		let mut dice = Dice::new(seed);
		let mut world = World::new();
		let mut entities = Vec::new();

		for frame in 0..60 {
			change_a_few(&mut world, &mut entities, &mut dice, 6);
			propagate_transforms(&mut world);
			let placed = entities
				.iter()
				.filter(|entity| local_matrix(&world, **entity).is_some());

			for &entity in placed {
				let global = world.get_component::<GlobalTransform>(entity).unwrap().0;
				let expected = from_scratch(&world, entity);
				assert_eq!(global, expected, "seed {seed}, frame {frame}: {entity}");
			}
		}
	}

	#[test]
	fn following_changes_gives_what_starting_over_gives() {
		(0..40).for_each(follow_changes);
	}

	#[test]
	fn a_world_that_stands_still_is_left_alone() {
		let mut world = World::new();
		let root = world.spawn((Transform3d::from_xyz(1.0, 0.0, 0.0),));
		let child = world.spawn((Transform3d::from_xyz(2.0, 0.0, 0.0),));
		let other = world.spawn((Transform3d::from_xyz(3.0, 0.0, 0.0),));
		assert!(set_parent(&mut world, child, root));
		let moved = |world: &mut World| {
			let seen = Seen::all(world);
			propagate_transforms(world);
			let mut moved = Vec::new();
			for_each_new::<GlobalTransform, ()>(world, Some(seen), |entity, _| moved.push(entity));
			moved.sort_unstable();
			moved
		};
		assert_eq!(moved(&mut world), [root, child, other]);
		assert_eq!(moved(&mut world), []);

		world
			.get_component_mut::<Transform3d>(root)
			.unwrap()
			.translation
			.y = 1.0;
		assert_eq!(moved(&mut world), [root, child]);
		assert_eq!(moved(&mut world), []);
	}

	#[test]
	fn a_circle_of_parents_ends() {
		let mut world = World::new();
		let first = world.spawn((Transform3d::from_xyz(1.0, 0.0, 0.0),));
		let second = world.spawn((Transform3d::from_xyz(2.0, 0.0, 0.0), Parent(first)));
		world.insert_component(first, Parent(second));

		for x in [1.0, 5.0] {
			world
				.get_component_mut::<Transform3d>(first)
				.unwrap()
				.translation
				.x = x;
			propagate_transforms(&mut world);
			assert!(world.get_component::<GlobalTransform>(first).is_some());
			assert!(world.get_component::<GlobalTransform>(second).is_some());
		}

		// Out of the circle, each is where its own transforms put it.
		world.remove_component::<Parent>(first);
		propagate_transforms(&mut world);

		for entity in [first, second] {
			assert_eq!(
				world.get_component::<GlobalTransform>(entity).unwrap().0,
				from_scratch(&world, entity)
			);
		}
	}

	/// Thousands of parts of one thing can go at once.
	#[test]
	fn a_family_is_forgotten_when_it_is_gone() {
		let mut world = World::new();
		let root = world.spawn((Transform3d::IDENTITY,));
		let children: Vec<Entity> = (0..5000)
			.map(|_| world.spawn((Transform3d::IDENTITY, Parent(root))))
			.collect();
		propagate_transforms(&mut world);
		let kin = |world: &World| world.get::<Family>().unwrap().kin.len();
		assert_eq!(kin(&world), 5001);

		for child in &children[..3] {
			world.despawn(*child);
		}

		propagate_transforms(&mut world);
		assert_eq!(kin(&world), 4998);

		// More than the world remembers.
		for child in &children[3..4999] {
			world.despawn(*child);
		}

		propagate_transforms(&mut world);
		assert_eq!(kin(&world), 2);

		world.despawn(children[4999]);
		propagate_transforms(&mut world);
		assert_eq!(kin(&world), 0);
	}
}
