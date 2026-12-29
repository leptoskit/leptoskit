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
#[derive(Debug, Default)]
pub struct Interpolation {
	before: Vec<(Entity, Transform3d)>,
	moving: FastMap<Entity, Moving>,
	snapped: FastSet<Entity>,
}

/// Where an entity stood on either side of the last fixed step.
#[derive(Debug, Clone, Copy)]
struct Moving {
	from: Transform3d,
	to: Transform3d,
}

impl Interpolation {
	/// Draws `entity` where this fixed step puts it, not on the way there. Call
	/// it in the step that teleports or respawns the entity.
	pub fn snap(&mut self, entity: Entity) {
		self.snapped.insert(entity);
	}

	/// Remembers every local transform before the frame's last fixed step.
	pub(crate) fn before_step(world: &mut World) {
		let Some(mut state) = world.remove_resource::<Self>() else {
			return;
		};
		state.snapped.clear();
		state.before.clear();
		for_each_local(world, |entity, local| state.before.push((entity, local)));
		world.insert(state);
	}

	/// Keeps the entities that step moved.
	pub(crate) fn after_step(world: &mut World) {
		let Some(mut state) = world.remove_resource::<Self>() else {
			return;
		};
		state.moving.clear();

		// Entities usually keep their order through a step, so each finds its
		// earlier transform at its own index. The map is built only when one
		// does not.
		let mut index = 0;
		let mut by_entity: Option<FastMap<Entity, Transform3d>> = None;
		for_each_local(world, |entity, to| {
			let from = match state.before.get(index) {
				Some((earlier, from)) if *earlier == entity => Some(*from),
				_ => by_entity
					.get_or_insert_with(|| state.before.iter().copied().collect())
					.get(&entity)
					.copied(),
			};
			index += 1;

			if let Some(from) = from
				&& from != to
				&& !state.snapped.contains(&entity)
			{
				state.moving.insert(entity, Moving { from, to });
			}
		});
		world.insert(state);
	}

	/// Where to draw `entity`, `alpha` of the way through the last step, when
	/// that step moved it and nothing has moved it since.
	fn between(&self, entity: Entity, now: &Transform3d, alpha: f32) -> Option<Transform3d> {
		let moving = self.moving.get(&entity)?;

		(moving.to == *now).then(|| Transform3d {
			translation: moving.from.translation.lerp(moving.to.translation, alpha),
			rotation: moving.from.rotation.slerp(moving.to.rotation, alpha),
			scale: moving.from.scale.lerp(moving.to.scale, alpha),
		})
	}
}

/// Visits every entity with a local transform, the position-only
/// [`Transform`] included.
fn for_each_local(world: &World, mut visit: impl FnMut(Entity, Transform3d)) {
	world.for_each_read::<(Entity, &Transform3d)>(|(entity, local)| visit(entity, *local));
	world.for_each_read_filtered::<(Entity, &Transform), Without<Transform3d>>(
		0,
		|(entity, local)| visit(entity, Transform3d::from(*local)),
	);
}

/// Answers where each entity is drawn this frame.
pub(crate) struct Placement<'a> {
	world: &'a World,
	interpolation: Option<&'a Interpolation>,
	alpha: f32,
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
			alpha: world.get::<Time>().map_or(1.0, |time| time.alpha),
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
			.and_then(|state| state.between(entity, &now, self.alpha))
			.unwrap_or(now)
			.translation
	}

	fn local(&self, entity: Entity) -> Option<Transform3d> {
		self.world
			.get_component::<Transform3d>(entity)
			.copied()
			.or_else(|| {
				self.world
					.get_component::<Transform>(entity)
					.map(|local| Transform3d::from(*local))
			})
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

		if let Some(local) = self.local(entity) {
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

		let local = self.local(entity);
		let moved = local.and_then(|local| interpolation.between(entity, &local, self.alpha));
		let parent = self.parent(entity).filter(|_| depth < MAX_DEPTH);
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
	use crate::ecs::GameApp;
	use crate::ecs::Stage;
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

	#[test]
	fn without_the_resource_the_simulation_is_drawn_as_it_stands() {
		let mut app = sliding();
		app.world_mut().remove_resource::<Interpolation>();
		let entity = app.world_mut().spawn((Transform3d::IDENTITY, Slides(1.0)));
		app.update(0.1);
		app.update(0.05);
		assert_near(drawn(&mut app, entity), Vec3::X);
	}
}
