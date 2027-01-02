//! Pure-Rust 3D rigid-body physics: multi-point contact manifolds, BVH-backed
//! triangle-mesh collision, compound multi-shape colliders, warm-started
//! sequential impulse solver with split-impulse stabilization, sleeping,
//! swept CCD anti-tunneling, scene queries, and kinematic [`CharacterController`].
//!
//! Runs deterministically inside [`Stage::FixedUpdate`] via [`PhysicsPlugin`].

mod broadphase;
mod ccd;
mod character;
mod geometry;
mod manifold;
mod mesh_contact;
mod sleep;
mod solver;
mod types;

use glam::Mat3;
#[cfg(test)]
use glam::Quat;
use glam::Vec3;

use self::broadphase::collect_broadphase_pairs;
use self::broadphase::collect_simulation_bodies;
use self::broadphase::generate_narrowphase_manifolds;
use self::ccd::integrate_bodies_with_ccd;
#[cfg(test)]
use self::character::Around;
#[cfg(test)]
use self::character::collide_and_slide;
#[cfg(test)]
use self::character::in_line;
pub use self::character::move_character;
pub use self::character::physics_raycast;
pub use self::character::physics_sphere_cast;
#[cfg(test)]
use self::character::touch;
pub(crate) use self::geometry::closest_point_on_segment;
pub(crate) use self::geometry::closest_points_segments;
pub(crate) use self::geometry::ray_vs_shape;
use self::sleep::PersistentBody;
use self::sleep::PhysicsState;
use self::solver::SimBody;
use self::solver::solve_manifolds;
pub use self::types::BodyKind;
pub use self::types::CharacterController;
pub use self::types::CharacterMoveResult;
pub use self::types::Collider;
pub use self::types::ColliderShape;
pub use self::types::CollisionEvent;
pub use self::types::CompoundCollider;
pub use self::types::CompoundPart;
use self::types::MIN_BODY_MASS;
pub use self::types::PhysicsConfig;
pub use self::types::PhysicsRaycastHit;
pub use self::types::RigidBody;
pub(crate) use self::types::collider_aabb;
pub(crate) use self::types::compound_aabb;
use self::types::compound_inertia_tensor;
use self::types::invert_inertia_tensor;
use self::types::shape_inertia_tensor;
#[cfg(test)]
use crate::collider_index::Placed;
#[cfg(test)]
use crate::collider_index::Sweep;
use crate::ecs::Entity;
use crate::ecs::GameApp;
use crate::ecs::GamePlugin;
use crate::ecs::Stage;
use crate::ecs::SystemConfig;
use crate::ecs::Time;
use crate::hierarchy::Transform3d;
#[cfg(test)]
use crate::triangle_mesh::MeshCollider;
use crate::world::World;

/// Minimum allowed broadphase cell size in meters.
const MIN_CELL_SIZE: f32 = 0.25;
/// Maximum substeps allowed per tick.
const MAX_SUBSTEPS: u32 = 8;
/// Maximum solver iterations allowed per substep.
const MAX_SOLVER_ITERATIONS: u32 = 32;
/// Default fixed update step when [`Time`] resource is absent.
const DEFAULT_FIXED_DT: f32 = 1.0 / 60.0;

/// Returns whether a dynamic rigid body is currently asleep (deactivated).
#[must_use]
pub fn is_body_sleeping(world: &World, entity: Entity) -> bool {
	world
		.get::<PhysicsState>()
		.and_then(|state| state.persistent.get(&entity))
		.is_some_and(|entry| entry.sleeping)
}

/// Explicitly wakes a sleeping dynamic rigid body so it simulates on the next
/// physics step.
pub fn wake_body(world: &mut World, entity: Entity) {
	if let Some(state) = world.get_mut::<PhysicsState>()
		&& let Some(entry) = state.persistent.get_mut(&entity)
	{
		entry.wake();
	}
}

/// World-space center of mass of a physics entity with [`Transform3d`] and
/// either [`CompoundCollider`] or [`Collider`].
#[must_use]
pub fn body_center_of_mass(world: &World, entity: Entity) -> Option<Vec3> {
	let transform = world.get_component::<Transform3d>(entity)?;
	let rotation = transform.rotation.normalize();

	if let Some(compound) = world.get_component::<CompoundCollider>(entity) {
		return Some(transform.translation + rotation * compound.center_of_mass());
	}

	if let Some(collider) = world.get_component::<Collider>(entity) {
		return Some(transform.translation + rotation * collider.offset);
	}

	Some(transform.translation)
}

/// Applies an instantaneous world-space `impulse` (N·s) at `world_point`,
/// updating both linear and angular velocity using the body's exact 3×3
/// world-space inertia tensor and waking the body if asleep.
pub fn apply_impulse_at_point(world: &mut World, entity: Entity, impulse: Vec3, world_point: Vec3) {
	let Some(transform) = world.get_component::<Transform3d>(entity).copied() else {
		return;
	};
	let Some(body) = world.get_component::<RigidBody>(entity).copied() else {
		return;
	};

	if body.kind != BodyKind::Dynamic {
		return;
	}

	let rotation = transform.rotation.normalize();
	let (local_com, local_inv_inertia) = body_mass_properties(world, entity, &body);
	let com_pos = transform.translation + rotation * local_com;
	let inv_mass = body.inv_mass();
	let rot_mat = Mat3::from_quat(rotation);
	let world_inv_inertia = if body.lock_rotation {
		Mat3::ZERO
	} else {
		rot_mat * local_inv_inertia * rot_mat.transpose()
	};

	let lever_arm = world_point - com_pos;
	let delta_lin = impulse * inv_mass;
	let delta_ang = world_inv_inertia * lever_arm.cross(impulse);

	if let Some(body_mut) = world.get_component_mut::<RigidBody>(entity) {
		body_mut.linear_velocity += delta_lin;
		body_mut.angular_velocity += delta_ang;
	}

	wake_body(world, entity);
}

/// Computes `(local_center_of_mass, local_inverse_inertia)` for either a
/// [`CompoundCollider`] or single [`Collider`] entity.
fn body_mass_properties(world: &World, entity: Entity, body: &RigidBody) -> (Vec3, Mat3) {
	let mass = body.mass.max(MIN_BODY_MASS);
	let no_rotation = body.lock_rotation || body.inv_mass() == 0.0;

	if let Some(compound) = world.get_component::<CompoundCollider>(entity) {
		let local_com = compound.center_of_mass();
		let inv_inertia = if no_rotation {
			Mat3::ZERO
		} else {
			invert_inertia_tensor(compound_inertia_tensor(&compound.parts, mass, local_com))
		};
		return (local_com, inv_inertia);
	}

	if let Some(collider) = world.get_component::<Collider>(entity) {
		let inv_inertia = if no_rotation {
			Mat3::ZERO
		} else {
			invert_inertia_tensor(shape_inertia_tensor(collider.shape, mass))
		};
		return (collider.offset, inv_inertia);
	}

	(Vec3::ZERO, Mat3::ZERO)
}

/// Advances rigid-body physics by `dt` seconds across all entities with
/// `(Transform3d, Collider | CompoundCollider | MeshCollider)` and optional
/// [`RigidBody`].
pub fn step_physics(world: &mut World, dt: f32) {
	if !dt.is_finite() || dt <= 0.0 {
		return;
	}

	let config = world.get::<PhysicsConfig>().copied().unwrap_or_default();
	let mut state = world.remove_resource::<PhysicsState>().unwrap_or_default();

	if !state.check_wakes_and_any_awake(world, &config) {
		world.insert(state);
		return;
	}

	collect_simulation_bodies(world, &mut state);
	apply_external_forces(world, &mut state.bodies, dt);
	state.events.clear();

	let substeps = config.substeps.clamp(1, MAX_SUBSTEPS);
	let sub_dt = dt / substeps as f32;
	let iterations = config.solver_iterations.clamp(1, MAX_SOLVER_ITERATIONS);
	let cell_inv = 1.0 / config.cell_size.max(MIN_CELL_SIZE);

	for step_idx in 0..substeps {
		run_substep(
			&mut state,
			&config,
			sub_dt,
			iterations,
			cell_inv,
			step_idx == 0,
		);
	}

	state.update_sleep_states(world, dt, config.gravity);
	write_back_bodies(world, &mut state);
	state.prune_dead(world);

	for event in state.events.drain(..) {
		world.send_event(event);
	}

	world.insert(state);
}

fn apply_external_forces(world: &mut World, bodies: &mut [SimBody], step_dt: f32) {
	for body in bodies {
		if body.inv_mass <= 0.0 || body.sleeping() {
			continue;
		}

		if let Some(rigid_body) = world.get_component_mut::<RigidBody>(body.entity) {
			let force = rigid_body.force;
			rigid_body.force = Vec3::ZERO;
			body.lin_vel += force * body.inv_mass * step_dt;
		}
	}
}

fn run_substep(
	state: &mut PhysicsState,
	config: &PhysicsConfig,
	sub_dt: f32,
	iterations: u32,
	cell_inv: f32,
	emit_events: bool,
) {
	collect_broadphase_pairs(state, cell_inv);
	generate_narrowphase_manifolds(state, sub_dt, emit_events);
	integrate_velocities(&mut state.bodies, config.gravity, sub_dt);
	solve_manifolds(
		&mut state.bodies,
		&mut state.manifolds,
		&mut state.warm_cache,
		iterations,
		sub_dt,
	);
	integrate_bodies_with_ccd(state, sub_dt);
}

fn integrate_velocities(bodies: &mut [SimBody], gravity: Vec3, sub_dt: f32) {
	for body in bodies {
		if body.inv_mass <= 0.0 || body.sleeping() {
			continue;
		}

		body.lin_vel += gravity * body.gravity_scale * sub_dt;
		body.lin_vel *= (1.0 - body.linear_damping * sub_dt).clamp(0.0, 1.0);
		body.ang_vel *= (1.0 - body.angular_damping * sub_dt).clamp(0.0, 1.0);
	}
}

/// Writes active dynamic bodies back to ECS components and refreshes their
/// change-detection snapshots; skips already-asleep bodies to avoid waking
/// ECS change ticks unnecessarily.
fn write_back_bodies(world: &mut World, state: &mut PhysicsState) {
	for body in &state.bodies {
		if body.inv_mass <= 0.0 {
			continue;
		}

		let translation = body.com_pos - body.rot * body.local_com;

		if body.sleeping() && is_already_synced_asleep(&state.persistent, body, translation) {
			continue;
		}

		if let Some(transform) = world.get_component_mut::<Transform3d>(body.entity) {
			transform.rotation = body.rot;
			transform.translation = translation;
		}

		if let Some(rigid_body) = world.get_component_mut::<RigidBody>(body.entity) {
			rigid_body.linear_velocity = body.lin_vel;
			rigid_body.angular_velocity = body.ang_vel;
		}

		sync_persistent_entry(&mut state.persistent, body, translation);
	}
}

fn is_already_synced_asleep(
	persistent: &crate::ecs::hash::FastMap<Entity, PersistentBody>,
	body: &SimBody,
	translation: Vec3,
) -> bool {
	persistent.get(&body.entity).is_some_and(|entry| {
		entry.sleeping
			&& entry.last_translation == translation
			&& entry.last_rotation == body.rot
			&& entry.last_lin_vel == Vec3::ZERO
			&& entry.last_ang_vel == Vec3::ZERO
	})
}

fn sync_persistent_entry(
	persistent: &mut crate::ecs::hash::FastMap<Entity, PersistentBody>,
	body: &SimBody,
	translation: Vec3,
) {
	let entry = persistent.entry(body.entity).or_insert_with(|| {
		PersistentBody::new(
			&Transform3d::from_translation(translation).with_rotation(body.rot),
			&RigidBody::dynamic(1.0),
		)
	});
	entry.last_translation = translation;
	entry.last_rotation = body.rot;
	entry.last_lin_vel = body.lin_vel;
	entry.last_ang_vel = body.ang_vel;
	entry.last_kind = BodyKind::Dynamic;
	entry.sleeping = body.sleeping();
}

/// Plugin installing [`PhysicsConfig`], `Events<CollisionEvent>`, and running
/// [`step_physics`] every [`Stage::FixedUpdate`].
#[derive(Debug, Default, Clone, Copy)]
pub struct PhysicsPlugin;

impl GamePlugin for PhysicsPlugin {
	fn build(&self, app: &mut GameApp) {
		app.insert_resource(PhysicsConfig::default())
			.add_event::<CollisionEvent>()
			.add_system(
				Stage::FixedUpdate,
				SystemConfig::new("physics_step", |world: &mut World| {
					let fixed_dt = world
						.get::<Time>()
						.map_or(DEFAULT_FIXED_DT, |time| time.fixed_dt);
					step_physics(world, fixed_dt);
				}),
			);
	}
}

#[cfg(test)]
mod search_tests;

#[cfg(test)]
mod tests {
	use super::*;

	const BALL_DROP_HEIGHT: f32 = 3.0;
	const BALL_RADIUS: f32 = 0.5;
	const BALL_MIN_Y: f32 = 0.45;
	const BALL_SETTLE_TOL: f32 = 0.05;
	const STEP_HALF_HEIGHT: f32 = 0.125;
	const RAY_START_HEIGHT: f32 = 5.0;
	const RAY_MAX_DIST: f32 = 10.0;
	const CHAR_START_Y: f32 = 0.9;
	const CHAR_STEP_X: f32 = 0.15;
	const CHAR_STEP_Y: f32 = -0.05;
	const CHAR_MIN_X: f32 = 1.5;
	const CHAR_MIN_Y: f32 = 1.1;

	#[test]
	fn falling_sphere_bounces_and_rests_on_ground_plane_and_emits_collision() {
		let mut app = GameApp::new();
		app.add_plugin(PhysicsPlugin);

		app.world_mut()
			.spawn((Transform3d::IDENTITY, Collider::plane(Vec3::Y, 0.0)));
		let ball = app.world_mut().spawn((
			Transform3d::from_xyz(0.0, BALL_DROP_HEIGHT, 0.0),
			RigidBody {
				restitution: BALL_RADIUS,
				..RigidBody::dynamic(1.0)
			},
			Collider::sphere(BALL_RADIUS),
		));

		let mut saw_collision = false;
		let mut min_y = f32::INFINITY;

		for _ in 0..180 {
			app.step_fixed();
			let height = app
				.world()
				.get_component::<Transform3d>(ball)
				.unwrap()
				.translation
				.y;
			min_y = min_y.min(height);

			if app
				.world()
				.events::<CollisionEvent>()
				.is_some_and(|events| !events.is_empty())
			{
				saw_collision = true;
			}
		}

		let final_y = app
			.world()
			.get_component::<Transform3d>(ball)
			.unwrap()
			.translation
			.y;
		assert!(saw_collision, "sphere must report collision with ground");
		assert!(
			min_y >= BALL_MIN_Y,
			"sphere must not tunnel through ground (min_y={min_y})"
		);
		assert!(
			(final_y - BALL_RADIUS).abs() < BALL_SETTLE_TOL,
			"sphere should rest at y=0.5, got {final_y}"
		);
	}

	#[test]
	fn raycast_sphere_cast_and_character_step_up_work() {
		let mut world = World::new();
		world.spawn((Transform3d::IDENTITY, Collider::plane(Vec3::Y, 0.0)));
		let step = world.spawn((
			Transform3d::from_xyz(2.0, STEP_HALF_HEIGHT, 0.0),
			Collider::cuboid(Vec3::new(1.0, STEP_HALF_HEIGHT, 2.0)),
		));

		let hit = physics_raycast(
			&world,
			Vec3::new(2.0, RAY_START_HEIGHT, 0.0),
			Vec3::NEG_Y,
			RAY_MAX_DIST,
			u32::MAX,
		)
		.expect("ray must hit step block");
		assert_eq!(hit.entity, step);
		assert!((hit.point.y - STEP_HALF_HEIGHT * 2.0).abs() < 1.0e-3);

		let sweep = physics_sphere_cast(
			&world,
			Vec3::new(2.0, RAY_START_HEIGHT, 0.0),
			BALL_RADIUS,
			Vec3::NEG_Y,
			RAY_MAX_DIST,
			u32::MAX,
		)
		.expect("sphere cast must hit step block");
		assert_eq!(sweep.entity, step);
		assert!(
			(sweep.distance - (RAY_START_HEIGHT - STEP_HALF_HEIGHT * 2.0 - BALL_RADIUS)).abs()
				< 1.0e-3
		);

		let player = world.spawn((
			Transform3d::from_xyz(BALL_RADIUS, CHAR_START_Y, 0.0),
			CharacterController::default(),
		));
		let mut climbed = false;

		for _ in 0..12 {
			let outcome =
				move_character(&mut world, player, Vec3::new(CHAR_STEP_X, CHAR_STEP_Y, 0.0))
					.unwrap();

			if outcome.stepped_up {
				climbed = true;
			}
		}

		let final_pos = world
			.get_component::<Transform3d>(player)
			.unwrap()
			.translation;
		assert!(climbed, "character must step up onto 0.25m ledge");
		assert!(
			final_pos.x > CHAR_MIN_X && final_pos.y > CHAR_MIN_Y,
			"character must be standing atop the ledge, got {final_pos:?}"
		);
	}
}
