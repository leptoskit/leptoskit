//! Motion between fixed steps, for the picture only.
//!
//! The simulation moves in fixed steps while the display refreshes at its own
//! rate, so drawing the simulation's own transforms judders. [`Interpolation`]
//! remembers where every moving entity stood before and after the last fixed
//! step, and [`Placement`] answers where to draw it at
//! [`Time::alpha`](crate::Time::alpha) between the two. Neither writes to the
//! world: gameplay always reads the transforms it set.

use glam::Mat4;
use glam::Vec3;

use crate::ecs::Entity;
use crate::ecs::Time;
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

/// The deepest chain of parents followed, so a cycle built by hand ends.
const MAX_DEPTH: usize = 1024;

/// Draws entities that move in [`Stage::FixedUpdate`](crate::Stage::FixedUpdate)
/// smoothly at any display rate.
///
/// A resource. `GameWindow` and `GameCanvas` insert one; insert
/// `Interpolation::default()` yourself to get the same from
/// [`GameApp::update`](crate::GameApp::update) and
/// `GameSession`.
///
/// Only the picture changes, and only for a transform a fixed step wrote. One
/// that [`Stage::Update`](crate::Stage::Update) writes is drawn as it is, so a
/// camera that follows a character belongs in the same stage as the character.
///
/// An entity that changes [`Parent`](crate::Parent), loses it, or outlives it
/// is drawn where the change puts it: its transforms before and after are
/// measured from different places, and there is no way between them.
#[derive(Debug, Default)]
pub struct Interpolation {
	/// Where every entity stood when it was last looked at, which is only when
	/// it has changed.
	standing: FastMap<Entity, Standing>,
	/// What `standing` is up to date with, `None` before the first step.
	seen: Option<Seen>,
	moving: FastMap<Entity, Moving>,
	snapped: FastSet<Entity>,
	/// [`Time::alpha`](crate::Time::alpha) for the steps `moving` is from. The
	/// time's own is already the next frame's while that frame's first stages
	/// run.
	alpha: f32,
}

/// An entity's local transform, and the parent it names, which may be gone.
#[derive(Debug, Clone, Copy)]
struct Standing {
	local: Transform3d,
	parent: Option<Entity>,
}

impl Standing {
	/// Where `entity` stands now, unless it has no local transform, the
	/// position-only [`Transform`] included.
	fn of(world: &World, entity: Entity) -> Option<Self> {
		Some(Self {
			local: local(world, entity)?,
			parent: world.get_component::<Parent>(entity).map(|parent| parent.0),
		})
	}
}

/// Where an entity stood on either side of the last fixed step, under one
/// parent.
#[derive(Debug, Clone, Copy)]
struct Moving {
	from: Transform3d,
	to: Transform3d,
	parent: Option<Entity>,
}

impl Interpolation {
	/// Draws `entity` where this fixed step puts it, not on the way there. Call
	/// it in the step that teleports or respawns the entity.
	pub fn snap(&mut self, entity: Entity) {
		self.snapped.insert(entity);
	}

	/// Whether this fixed step does that with `entity`.
	pub(crate) fn is_snapped(&self, entity: Entity) -> bool {
		self.snapped.contains(&entity)
	}

	/// How far the picture is from the step before last to the last.
	pub(crate) const fn alpha(&self) -> f32 {
		self.alpha
	}

	/// Catches up with what has changed before the frame's last fixed step.
	pub(crate) fn before_step(world: &mut World) {
		let Some(mut state) = world.get_mut::<Self>().map(std::mem::take) else {
			return;
		};
		let seen = state.seen.filter(|seen| seen.losses(world).is_some());

		if seen.is_none() {
			state.standing.clear();
		}

		for_each_change(world, seen, |entity| {
			state.stand(entity, Standing::of(world, entity));
		});
		state.snapped.clear();
		state.seen = Some(Seen::all(world));
		*world.get_or_insert_default() = state;
	}

	/// Keeps the entities that step moved.
	pub(crate) fn after_step(world: &mut World) {
		let Some(mut state) = world.get_mut::<Self>().map(std::mem::take) else {
			return;
		};
		let lost = state.seen.and_then(|seen| seen.losses(world));
		state.moving.clear();

		for_each_change(world, state.seen, |entity| {
			let after = Standing::of(world, entity);
			let before = state.stand(entity, after);
			let (Some(before), Some(after)) = (before, after) else {
				return;
			};
			// A parent that this step despawned was there before it.
			let parent = before.parent.filter(|parent| {
				world.is_alive(*parent) || lost.is_none_or(|lost| lost.contains(parent))
			});

			if before.local != after.local
				&& parent == after.parent.filter(|parent| world.is_alive(*parent))
				&& !state.snapped.contains(&entity)
			{
				state.moving.insert(
					entity,
					Moving {
						from: before.local,
						to: after.local,
						parent,
					},
				);
			}
		});
		// Without knowing what is gone, the next step starts over.
		state.seen = lost.is_some().then(|| Seen::all(world));
		*world.get_or_insert_default() = state;
	}

	/// Remembers where `entity` stands, and returns where it stood.
	fn stand(&mut self, entity: Entity, standing: Option<Standing>) -> Option<Standing> {
		match standing {
			Some(standing) => self.standing.insert(entity, standing),
			None => self.standing.remove(&entity),
		}
	}

	/// The entities the last fixed step moved.
	pub(crate) fn moving(&self) -> impl Iterator<Item = Entity> + '_ {
		self.moving.keys().copied()
	}

	/// Moves the picture to where the frame's steps have left the time.
	pub(crate) fn after_steps(world: &mut World) {
		let alpha = world.get::<Time>().map_or(1.0, |time| time.alpha);

		if let Some(state) = world.get_mut::<Self>() {
			state.alpha = alpha;
		}
	}

	/// Where to draw `entity`, part of the way through the last step, when that
	/// step moved it and neither it nor its parent has changed since.
	fn between(
		&self,
		entity: Entity,
		now: &Transform3d,
		parent: Option<Entity>,
	) -> Option<Transform3d> {
		let moving = self.moving.get(&entity)?;

		(moving.to == *now && moving.parent == parent).then(|| Transform3d {
			translation: moving
				.from
				.translation
				.lerp(moving.to.translation, self.alpha),
			rotation: moving.from.rotation.slerp(moving.to.rotation, self.alpha),
			scale: moving.from.scale.lerp(moving.to.scale, self.alpha),
		})
	}
}

/// Visits every entity whose local transform or parent may have changed since a
/// look that has `seen` that much, some of them more than once.
fn for_each_change(world: &World, seen: Option<Seen>, mut visit: impl FnMut(Entity)) {
	for_each_new::<Transform3d, ()>(world, seen, |entity, _| visit(entity));
	for_each_new::<Transform, Without<Transform3d>>(world, seen, |entity, _| visit(entity));
	for_each_new::<Parent, ()>(world, seen, |entity, _| visit(entity));

	for &entity in seen.and_then(|seen| seen.losses(world)).unwrap_or_default() {
		visit(entity);
	}
}

/// The local transform of `entity`, from its position alone if that is all it
/// has.
fn local(world: &World, entity: Entity) -> Option<Transform3d> {
	world
		.get_component::<Transform3d>(entity)
		.copied()
		.or_else(|| {
			world
				.get_component::<Transform>(entity)
				.map(|local| Transform3d::from(*local))
		})
}

/// Answers where each entity is drawn this frame, and so where a pointer finds
/// it. Gameplay asks the simulation instead, through the transforms themselves.
pub(crate) struct Placement<'a> {
	world: &'a World,
	interpolation: Option<&'a Interpolation>,
	/// Interpolated world matrices already worked out, `None` for an entity
	/// that no fixed step is moving.
	resolved: FastMap<Entity, Option<Mat4>>,
}

impl<'a> Placement<'a> {
	pub(crate) fn new(world: &'a World) -> Self {
		Self {
			world,
			interpolation: world
				.get::<Interpolation>()
				.filter(|state| !state.moving.is_empty()),
			resolved: FastMap::default(),
		}
	}

	/// The world matrix `entity` is drawn at.
	pub(crate) fn of(&mut self, entity: Entity) -> Mat4 {
		self.interpolated(entity, 0)
			.or_else(|| self.settled(entity, 0))
			.unwrap_or(Mat4::IDENTITY)
	}

	/// As [`Self::of`], or `None` for an entity that has no transform and is
	/// under nothing that has one.
	pub(crate) fn find(&mut self, entity: Entity) -> Option<Mat4> {
		self.interpolated(entity, 0)
			.or_else(|| self.settled(entity, 0))
	}

	/// Where a quick-start cube is drawn: at its own position, whatever its
	/// parent.
	pub(crate) fn position(&self, entity: Entity, local: &Transform) -> Vec3 {
		let now = Transform3d::from(*local);

		self.interpolation
			.and_then(|state| state.between(entity, &now, self.parent(entity)))
			.unwrap_or(now)
			.translation
	}

	fn parent(&self, entity: Entity) -> Option<Entity> {
		self.world
			.get_component::<Parent>(entity)
			.map(|parent| parent.0)
			.filter(|parent| self.world.is_alive(*parent))
	}

	/// The matrix the last transform propagation gave `entity`.
	fn settled(&self, entity: Entity, depth: usize) -> Option<Mat4> {
		if let Some(global) = self.world.get_component::<GlobalTransform>(entity) {
			return Some(global.0);
		}

		if let Some(local) = local(self.world, entity) {
			return Some(local.to_matrix());
		}

		self.parent(entity)
			.filter(|_| depth < MAX_DEPTH)
			.and_then(|parent| self.settled(parent, depth + 1))
	}

	/// The matrix between two fixed steps, when one is moving `entity` or
	/// something it is parented to.
	fn interpolated(&mut self, entity: Entity, depth: usize) -> Option<Mat4> {
		let interpolation = self.interpolation?;

		if let Some(matrix) = self.resolved.get(&entity) {
			return *matrix;
		}

		let local = local(self.world, entity);
		let parent = self.parent(entity).filter(|_| depth < MAX_DEPTH);
		let moved = local.and_then(|local| interpolation.between(entity, &local, parent));
		let parent_moved = parent.and_then(|parent| self.interpolated(parent, depth + 1));
		let matrix = (moved.is_some() || parent_moved.is_some()).then(|| {
			let above = parent_moved
				.or_else(|| parent.and_then(|parent| self.settled(parent, 0)))
				.unwrap_or(Mat4::IDENTITY);
			let local = moved.or(local).unwrap_or(Transform3d::IDENTITY);
			above * local.to_matrix()
		});
		self.resolved.insert(entity, matrix);
		matrix
	}
}

#[cfg(test)]
mod tests {
	use glam::Quat;

	use super::*;
	use crate::dice::Dice;
	use crate::dice::change_a_few;
	use crate::ecs::GameApp;
	use crate::ecs::Stage;
	use crate::hierarchy::detach_parent;
	use crate::hierarchy::propagate_transforms;
	use crate::hierarchy::set_parent;

	#[derive(Clone, Copy)]
	struct Slides(f32);

	/// 10 fixed steps a second, each sliding `Slides` entities along X.
	fn sliding() -> GameApp {
		let mut app = GameApp::new().with_fixed_hz(10);
		app.insert_resource(Interpolation::default());
		app.add_fn(Stage::FixedUpdate, "slide", |world| {
			world.for_each::<(&mut Transform3d, &Slides)>(|(local, slides)| {
				local.translation.x += slides.0;
			});
		});
		app
	}

	fn drawn(app: &mut GameApp, entity: Entity) -> Vec3 {
		propagate_transforms(app.world_mut());
		Placement::new(app.world())
			.of(entity)
			.transform_point3(Vec3::ZERO)
	}

	fn assert_near(actual: Vec3, expected: Vec3) {
		assert!(
			(actual - expected).length() < 1.0e-4,
			"{actual} is not {expected}"
		);
	}

	#[test]
	fn a_frame_between_steps_draws_between_them() {
		let mut app = sliding();
		let entity = app.world_mut().spawn((Transform3d::IDENTITY, Slides(1.0)));

		// One step to x = 1, with a quarter of the next step gone by.
		app.update(0.1);
		app.update(0.025);
		assert_near(drawn(&mut app, entity), Vec3::new(0.25, 0.0, 0.0));
		app.update(0.05);
		assert_near(drawn(&mut app, entity), Vec3::new(0.75, 0.0, 0.0));

		// Gameplay still reads the step's own transform.
		let simulated = app.world().get_component::<Transform3d>(entity).unwrap();
		assert_near(simulated.translation, Vec3::X);

		// The next step carries on from where the last one was heading.
		app.update(0.05);
		assert_near(drawn(&mut app, entity), Vec3::new(1.25, 0.0, 0.0));
	}

	#[test]
	fn children_follow_a_parent_between_steps() {
		let mut app = sliding();
		let parent = app.world_mut().spawn((
			Transform3d::from_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)),
			Slides(2.0),
		));
		// An entity without a transform passes its parent's place on.
		let link = app.world_mut().spawn((Slides(0.0),));
		let child = app
			.world_mut()
			.spawn((Transform3d::from_xyz(0.0, 0.0, 1.0),));
		assert!(set_parent(app.world_mut(), link, parent));
		assert!(set_parent(app.world_mut(), child, link));

		app.update(0.1);
		app.update(0.05);
		assert_near(drawn(&mut app, parent), Vec3::new(1.0, 0.0, 0.0));
		assert_near(drawn(&mut app, child), Vec3::new(2.0, 0.0, 0.0));
	}

	#[test]
	fn what_the_last_step_did_not_move_is_drawn_where_it_is() {
		let mut app = sliding();
		let still = app
			.world_mut()
			.spawn((Transform3d::from_xyz(3.0, 0.0, 0.0), Slides(0.0)));
		let nudged = app.world_mut().spawn((Transform3d::IDENTITY, Slides(1.0)));
		let snapped = app.world_mut().spawn((Transform3d::IDENTITY, Slides(50.0)));
		app.add_fn(Stage::FixedUpdate, "snap", move |world| {
			world.get_mut::<Interpolation>().unwrap().snap(snapped);
		});
		app.update(0.1);
		app.update(0.05);

		assert_near(drawn(&mut app, still), Vec3::new(3.0, 0.0, 0.0));
		assert_near(drawn(&mut app, snapped), Vec3::new(50.0, 0.0, 0.0));

		// A frame-rate system that moves it after the step wins.
		app.world_mut()
			.get_component_mut::<Transform3d>(nudged)
			.unwrap()
			.translation
			.x = 9.0;
		assert_near(drawn(&mut app, nudged), Vec3::new(9.0, 0.0, 0.0));
	}

	#[test]
	fn an_entity_spawned_by_a_step_does_not_fly_in_from_the_origin() {
		let mut app = sliding();
		let first = app.world_mut().spawn((Transform3d::IDENTITY, Slides(1.0)));
		app.add_fn(Stage::FixedUpdate, "spawn", |world| {
			if world.tick() == 0 {
				world.spawn_named("late", (Transform3d::from_xyz(8.0, 0.0, 0.0),));
			}
		});
		// Removing a component moves an entity to another archetype, so the
		// order the step left differs from the order it found.
		app.add_fn(Stage::FixedUpdate, "reorder", move |world| {
			world.insert_component(first, 0_u8);
		});
		app.update(0.1);
		app.update(0.05);

		let late = app.world().named("late").unwrap();
		assert_near(drawn(&mut app, late), Vec3::new(8.0, 0.0, 0.0));
		assert_near(drawn(&mut app, first), Vec3::new(0.5, 0.0, 0.0));
	}

	/// A still entity that changes parent in a step: its place in the world
	/// stays, so its place under the parent jumps.
	#[test]
	fn changing_parent_does_not_fly_an_entity_between_them() {
		let mut app = GameApp::new().with_fixed_hz(10);
		app.insert_resource(Interpolation::default());
		let world = app.world_mut();
		let near = world.spawn((Transform3d::IDENTITY,));
		let far = world.spawn((Transform3d::from_xyz(100.0, 0.0, 0.0),));
		let carried = world.spawn((Transform3d::from_xyz(1.0, 0.0, 0.0),));
		assert!(set_parent(world, carried, near));
		app.add_fn(Stage::FixedUpdate, "carry", move |world| {
			let x = match world.tick() {
				0 | 2 => {
					assert!(set_parent(world, carried, far));
					-99.0
				}
				1 => {
					detach_parent(world, carried);
					1.0
				}
				_ => {
					world.despawn(far);
					1.0
				}
			};
			world
				.get_component_mut::<Transform3d>(carried)
				.unwrap()
				.translation
				.x = x;
		});
		// Every frame from here runs one step and lands half way to the next.
		app.update(0.05);

		for change in ["another", "none", "one again", "one that is gone"] {
			app.update(0.1);
			let at = drawn(&mut app, carried);
			assert!(
				(at - Vec3::X).length() < 1.0e-3,
				"parent {change}: drawn at {at}"
			);
		}
	}

	/// A parent changed after the step, by a system that runs every frame,
	/// leaves the step's own movement in the old parent's space.
	#[test]
	fn a_parent_changed_after_the_step_ends_its_movement() {
		let mut app = sliding();
		let far = app
			.world_mut()
			.spawn((Transform3d::from_xyz(100.0, 0.0, 0.0),));
		let mover = app.world_mut().spawn((Transform3d::IDENTITY, Slides(1.0)));
		app.update(0.1);
		app.update(0.05);
		assert_near(drawn(&mut app, mover), Vec3::new(0.5, 0.0, 0.0));

		assert!(set_parent(app.world_mut(), mover, far));
		assert_near(drawn(&mut app, mover), Vec3::new(101.0, 0.0, 0.0));
	}

	#[test]
	fn without_the_resource_the_simulation_is_drawn_as_it_stands() {
		let mut app = sliding();
		app.world_mut().remove_resource::<Interpolation>();
		let entity = app.world_mut().spawn((Transform3d::IDENTITY, Slides(1.0)));
		app.update(0.1);
		app.update(0.05);
		assert_near(drawn(&mut app, entity), Vec3::X);
	}

	fn stands(world: &World, entities: &[Entity]) -> Vec<Option<Standing>> {
		let standing = entities.iter().map(|entity| {
			let mut standing = Standing::of(world, *entity)?;
			standing.parent = standing.parent.filter(|parent| world.is_alive(*parent));
			Some(standing)
		});
		standing.collect()
	}

	fn follow_changes(seed: u64) {
		let mut dice = Dice::new(seed);
		let mut world = World::new();
		world.insert(Interpolation::default());
		let mut entities = Vec::new();

		for frame in 0..60 {
			change_a_few(&mut world, &mut entities, &mut dice, 4);
			Interpolation::before_step(&mut world);
			let before = stands(&world, &entities);
			let stood = entities.clone();
			change_a_few(&mut world, &mut entities, &mut dice, 6);
			Interpolation::after_step(&mut world);
			let after = stands(&world, &stood);
			let state = world.get::<Interpolation>().unwrap();
			let mut moved = 0;

			for ((entity, before), after) in stood.iter().zip(before).zip(after) {
				let expected = before.zip(after).filter(|(before, after)| {
					before.local != after.local && before.parent == after.parent
				});
				let found = state.moving.get(entity);
				moved += usize::from(found.is_some());
				assert_eq!(
					found.map(|moving| (moving.from, moving.to, moving.parent)),
					expected.map(|(before, after)| (before.local, after.local, after.parent)),
					"seed {seed}, frame {frame}: {entity}"
				);
			}

			let standing = stands(&world, &entities);
			assert_eq!(moved, state.moving.len());
			assert_eq!(state.standing.len(), standing.iter().flatten().count());
		}
	}

	/// Every entity a step moves, found by comparing all of them.
	#[test]
	fn following_changes_finds_what_comparing_everything_finds() {
		(0..40).for_each(follow_changes);
	}

	#[test]
	fn an_entity_goes_on_smoothly_through_more_losses_than_are_remembered() {
		let mut app = sliding();
		let entity = app.world_mut().spawn((Transform3d::IDENTITY, Slides(1.0)));
		app.add_fn(Stage::FixedUpdate, "burst", |world| {
			for _ in 0..5000 {
				let spark = world.spawn((Transform3d::IDENTITY,));
				world.despawn(spark);
			}
		});
		app.update(0.05);

		for step in 0..3 {
			app.update(0.1);
			assert_near(
				drawn(&mut app, entity),
				Vec3::new(step as f32 + 0.5, 0.0, 0.0),
			);
		}

		let state = app.world().get::<Interpolation>().unwrap();
		assert_eq!(state.standing.len(), 1);
	}
}
