//! Pure-Rust 3D rigid-body physics, spatial-hash broadphase, sequential impulse
//! contact solver, scene queries (`physics_raycast`, `physics_sphere_cast`),
//! and kinematic [`CharacterController`].
//!
//! Runs deterministically inside [`Stage::FixedUpdate`] via [`PhysicsPlugin`].

use glam::Quat;
use glam::Vec3;

use crate::collider_index::Form;
use crate::collider_index::Placed;
use crate::collider_index::Sweep;
use crate::ecs::Entity;
use crate::ecs::GameApp;
use crate::ecs::GamePlugin;
use crate::ecs::Stage;
use crate::ecs::SystemConfig;
use crate::ecs::Time;
use crate::ecs::hash::FastMap;
use crate::ecs::hash::FastSet;
use crate::hierarchy::Transform3d;
use crate::triangle_mesh::MeshCollider;
use crate::world::World;

/// Rigid-body motion class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BodyKind {
	/// Simulated by gravity, forces, impulses, and collision responses.
	#[default]
	Dynamic,
	/// Driven directly by gameplay/controller code; pushes dynamic bodies.
	Kinematic,
	/// Immovable world geometry (floors, walls, terrain).
	Static,
}

/// 3D rigid body dynamics component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigidBody {
	/// Simulation type (`Dynamic`, `Kinematic`, or `Static`).
	pub kind: BodyKind,
	/// World-space linear velocity (m/s).
	pub linear_velocity: Vec3,
	/// World-space angular velocity (rad/s).
	pub angular_velocity: Vec3,
	/// Accumulated linear force cleared after each physics step (N).
	pub force: Vec3,
	/// Body mass in kilograms (ignored for `Kinematic` / `Static`).
	pub mass: f32,
	/// Exponential linear velocity damping per second.
	pub linear_damping: f32,
	/// Exponential angular velocity damping per second.
	pub angular_damping: f32,
	/// Multiplier on world gravity (`0.0` floats, `1.0` standard).
	pub gravity_scale: f32,
	/// Coefficient of restitution (`0.0` inelastic .. `1.0` perfectly bouncy).
	pub restitution: f32,
	/// Coulomb friction coefficient (`0.0` ice .. `1.0+` rubber).
	pub friction: f32,
	/// Disables angular rotation from collisions (useful for characters/crates).
	pub lock_rotation: bool,
}

impl Default for RigidBody {
	fn default() -> Self {
		Self::dynamic(1.0)
	}
}

impl RigidBody {
	/// Creates a dynamic rigid body with `mass` kg.
	#[must_use]
	pub fn dynamic(mass: f32) -> Self {
		Self {
			kind: BodyKind::Dynamic,
			linear_velocity: Vec3::ZERO,
			angular_velocity: Vec3::ZERO,
			force: Vec3::ZERO,
			mass: mass.max(1.0e-3),
			linear_damping: 0.05,
			angular_damping: 0.1,
			gravity_scale: 1.0,
			restitution: 0.2,
			friction: 0.5,
			lock_rotation: false,
		}
	}

	/// Creates a kinematic rigid body (infinite mass, script-driven).
	#[must_use]
	pub const fn kinematic() -> Self {
		Self {
			kind: BodyKind::Kinematic,
			linear_velocity: Vec3::ZERO,
			angular_velocity: Vec3::ZERO,
			force: Vec3::ZERO,
			mass: 0.0,
			linear_damping: 0.0,
			angular_damping: 0.0,
			gravity_scale: 0.0,
			restitution: 0.0,
			friction: 0.5,
			lock_rotation: true,
		}
	}

	/// Creates an immovable static body.
	#[must_use]
	pub const fn static_body() -> Self {
		Self {
			kind: BodyKind::Static,
			linear_velocity: Vec3::ZERO,
			angular_velocity: Vec3::ZERO,
			force: Vec3::ZERO,
			mass: 0.0,
			linear_damping: 0.0,
			angular_damping: 0.0,
			gravity_scale: 0.0,
			restitution: 0.2,
			friction: 0.6,
			lock_rotation: true,
		}
	}

	/// Inverse mass (`0.0` for static and kinematic bodies).
	#[inline]
	#[must_use]
	pub fn inv_mass(&self) -> f32 {
		match self.kind {
			BodyKind::Dynamic => 1.0 / self.mass.max(1.0e-3),
			BodyKind::Kinematic | BodyKind::Static => 0.0,
		}
	}

	/// Applies an instantaneous linear impulse (`Δv = impulse / mass`).
	pub fn apply_impulse(&mut self, impulse: Vec3) {
		if self.kind == BodyKind::Dynamic {
			self.linear_velocity += impulse * self.inv_mass();
		}
	}

	/// Accumulates a continuous world-space force for the next physics step.
	pub fn apply_force(&mut self, force: Vec3) {
		if self.kind == BodyKind::Dynamic {
			self.force += force;
		}
	}
}

/// Collision primitive shape in local body space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColliderShape {
	/// Sphere centered at offset with `radius`.
	Sphere {
		/// Sphere radius in meters.
		radius: f32,
	},
	/// Oriented box centered at offset with `half_extents`.
	Box {
		/// Half-size along local X, Y, Z.
		half_extents: Vec3,
	},
	/// Vertical Y-axis capsule (`total_height = 2 * (half_height + radius)`).
	Capsule {
		/// Hemisphere radius.
		radius: f32,
		/// Half-length of central cylindrical segment.
		half_height: f32,
	},
	/// Infinite half-space plane `dot(p, normal) <= offset`.
	Plane {
		/// Outward unit normal.
		normal: Vec3,
		/// Signed plane offset along `normal`.
		offset: f32,
	},
}

/// Collision geometry and layer filtering component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collider {
	/// Collision primitive shape.
	pub shape: ColliderShape,
	/// Local offset relative to [`Transform3d::translation`].
	pub offset: Vec3,
	/// Sensors emit [`CollisionEvent`] without applying impulse responses.
	pub is_sensor: bool,
	/// Bitmask identifying which collision layers this collider belongs to.
	pub layer: u32,
	/// Bitmask selecting which collision layers this collider interacts with.
	pub mask: u32,
}

impl Collider {
	/// Creates a sphere collider on layer 1 colliding with all layers.
	#[must_use]
	pub fn sphere(radius: f32) -> Self {
		Self::from_shape(ColliderShape::Sphere {
			radius: radius.max(1.0e-4),
		})
	}

	/// Creates a box collider from `half_extents`.
	#[must_use]
	pub fn cuboid(half_extents: Vec3) -> Self {
		Self::from_shape(ColliderShape::Box {
			half_extents: half_extents.max(Vec3::splat(1.0e-4)),
		})
	}

	/// Creates a vertical capsule collider.
	#[must_use]
	pub fn capsule(radius: f32, half_height: f32) -> Self {
		Self::from_shape(ColliderShape::Capsule {
			radius: radius.max(1.0e-4),
			half_height: half_height.max(0.0),
		})
	}

	/// Creates an infinite static ground/wall half-space plane.
	#[must_use]
	pub fn plane(normal: Vec3, offset: f32) -> Self {
		Self::from_shape(ColliderShape::Plane {
			normal: normal.normalize_or(Vec3::Y),
			offset,
		})
	}

	/// Wraps a [`ColliderShape`] with default layer filtering.
	#[must_use]
	pub const fn from_shape(shape: ColliderShape) -> Self {
		Self {
			shape,
			offset: Vec3::ZERO,
			is_sensor: false,
			layer: 1,
			mask: u32::MAX,
		}
	}

	/// Marks this collider as a trigger sensor (reports overlaps without impulses).
	#[must_use]
	pub const fn sensor(mut self) -> Self {
		self.is_sensor = true;
		self
	}

	#[inline]
	fn interacts_with(&self, other: &Self) -> bool {
		(self.layer & other.mask) != 0 && (other.layer & self.mask) != 0
	}
}

/// Global physics simulation settings resource stored in [`World`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsConfig {
	/// World gravity vector (default `[0, -9.81, 0]` m/s²).
	pub gravity: Vec3,
	/// Sequential impulse velocity solver iterations per substep.
	pub solver_iterations: u32,
	/// Number of fixed substeps per fixed update tick.
	pub substeps: u32,
	/// Broadphase spatial-hash grid cell size in meters.
	pub cell_size: f32,
}

impl Default for PhysicsConfig {
	fn default() -> Self {
		Self {
			gravity: Vec3::new(0.0, -9.81, 0.0),
			solver_iterations: 8,
			substeps: 2,
			cell_size: 4.0,
		}
	}
}

/// Contact event emitted into `Events<CollisionEvent>` whenever two colliders touch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CollisionEvent {
	/// First entity in the contact pair.
	pub entity_a: Entity,
	/// Second entity in the contact pair.
	pub entity_b: Entity,
	/// World-space contact point.
	pub point: Vec3,
	/// Unit contact normal pointing from `entity_a` toward `entity_b`.
	pub normal: Vec3,
	/// Overlap penetration depth in meters.
	pub penetration: f32,
	/// True if either collider was marked `is_sensor`.
	pub is_sensor: bool,
}

/// Result of a physics raycast or sphere-cast query.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsRaycastHit {
	/// Hit entity.
	pub entity: Entity,
	/// Distance along ray from origin.
	pub distance: f32,
	/// World-space intersection point.
	pub point: Vec3,
	/// Outward surface normal at `point`.
	pub normal: Vec3,
	/// Which triangle of a [`MeshCollider`] it is, for
	/// [`TriangleMesh::triangle`](crate::TriangleMesh::triangle) and
	/// [`TriangleMesh::material`](crate::TriangleMesh::material). `None` for a
	/// [`Collider`].
	pub triangle: Option<u32>,
}

impl PhysicsRaycastHit {
	/// The name that the material of the triangle it hit has in the model, so
	/// that a step on wood can sound like one. `None` for a [`Collider`].
	#[must_use]
	pub fn material<'a>(&self, world: &'a World) -> Option<&'a str> {
		let collider = world.get_component::<MeshCollider>(self.entity)?;
		collider.mesh.material(self.triangle?)
	}
}

/// Kinematic character controller with slope limits, step-up climbing, and
/// collide-and-slide movement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharacterController {
	/// Capsule radius in meters.
	pub radius: f32,
	/// Half-height of the central cylinder segment.
	pub half_height: f32,
	/// Maximum walkable slope angle in radians (default ~45°).
	pub max_slope_angle: f32,
	/// Maximum vertical ledge height the character automatically steps onto.
	pub step_height: f32,
	/// Small separation margin to prevent numerical sticking.
	pub skin_width: f32,
	/// Whether the character stood on walkable ground on the last move.
	pub grounded: bool,
	/// Surface normal of the ground beneath the character.
	pub ground_normal: Vec3,
}

impl Default for CharacterController {
	fn default() -> Self {
		Self {
			radius: 0.35,
			half_height: 0.55,
			max_slope_angle: std::f32::consts::FRAC_PI_4,
			step_height: 0.35,
			skin_width: 0.01,
			grounded: false,
			ground_normal: Vec3::Y,
		}
	}
}

/// Outcome of [`move_character`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharacterMoveResult {
	/// Actual world-space displacement applied after slide & step resolution.
	pub translation: Vec3,
	/// True if standing on walkable ground (`dot(normal, +Y) >= cos(max_slope_angle)`).
	pub grounded: bool,
	/// True if the character stepped up over a ledge during this move.
	pub stepped_up: bool,
	/// Ground surface normal when grounded.
	pub ground_normal: Vec3,
}

#[derive(Clone, Copy)]
struct BodySnap {
	entity: Entity,
	pos: Vec3,
	rot: Quat,
	lin_vel: Vec3,
	ang_vel: Vec3,
	inv_mass: f32,
	inv_inertia: f32,
	restitution: f32,
	friction: f32,
	lock_rotation: bool,
	collider: Collider,
	aabb_min: Vec3,
	aabb_max: Vec3,
}

impl BodySnap {
	fn posed(&self) -> Posed {
		Posed {
			pos: self.pos,
			rot: self.rot,
			shape: self.collider.shape,
		}
	}
}

/// A shape, and where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Posed {
	pos: Vec3,
	rot: Quat,
	shape: ColliderShape,
}

#[derive(Clone, Copy)]
struct Contact {
	idx_a: usize,
	idx_b: usize,
	point: Vec3,
	/// Unit normal pointing from A toward B.
	normal: Vec3,
	penetration: f32,
	is_sensor: bool,
}

/// Reusable scratch storage for zero-allocation physics stepping.
#[derive(Default)]
struct PhysicsScratch {
	bodies: Vec<BodySnap>,
	planes: Vec<usize>,
	grid: FastMap<(i32, i32, i32), Vec<usize>>,
	pairs: FastSet<(usize, usize)>,
	contacts: Vec<Contact>,
}

/// Advances rigid-body physics by `dt` seconds across all entities with
/// `(Transform3d, Collider)` (and optional `RigidBody`).
#[allow(clippy::cognitive_complexity, clippy::too_many_lines)]
pub fn step_physics(world: &mut World, dt: f32) {
	if !dt.is_finite() || dt <= 0.0 {
		return;
	}

	let config = world.get::<PhysicsConfig>().copied().unwrap_or_default();
	let substeps = config.substeps.clamp(1, 8);
	let sub_dt = dt / substeps as f32;
	let cell_inv = 1.0 / config.cell_size.max(0.25);

	let mut scratch = world
		.remove_resource::<PhysicsScratch>()
		.unwrap_or_default();

	// Collect all physical bodies once; integrate across substeps.
	scratch.bodies.clear();
	scratch.planes.clear();

	world.for_each_read::<(Entity, &Transform3d, &Collider)>(|(entity, tf, collider)| {
		let rb = world
			.get_component::<RigidBody>(entity)
			.copied()
			.unwrap_or_else(RigidBody::static_body);
		let inv_mass = rb.inv_mass();
		let inv_inertia = if rb.lock_rotation || inv_mass == 0.0 {
			0.0
		} else {
			approx_inv_inertia(collider.shape, rb.mass)
		};

		let world_pos = tf.translation + tf.rotation * collider.offset;
		let (aabb_min, aabb_max) = collider_aabb(world_pos, tf.rotation, collider.shape);
		let idx = scratch.bodies.len();
		if matches!(collider.shape, ColliderShape::Plane { .. }) {
			scratch.planes.push(idx);
		}

		scratch.bodies.push(BodySnap {
			entity,
			pos: world_pos,
			rot: tf.rotation.normalize(),
			lin_vel: rb.linear_velocity,
			ang_vel: rb.angular_velocity,
			inv_mass,
			inv_inertia,
			restitution: rb.restitution.clamp(0.0, 1.0),
			friction: rb.friction.max(0.0),
			lock_rotation: rb.lock_rotation,
			collider: *collider,
			aabb_min,
			aabb_max,
		});
	});

	// Apply external forces once before substeps and clear them on components.
	for snap in &mut scratch.bodies {
		if snap.inv_mass > 0.0
			&& let Some(rb) = world.get_component_mut::<RigidBody>(snap.entity)
		{
			let force = rb.force;
			rb.force = Vec3::ZERO;
			snap.lin_vel += force * snap.inv_mass * dt;
		}
	}

	let mut emitted_events: Vec<CollisionEvent> = Vec::new();

	for step_idx in 0..substeps {
		// 1. Integrate velocities with gravity & damping.
		for snap in &mut scratch.bodies {
			if snap.inv_mass > 0.0 {
				let g_scale = world
					.get_component::<RigidBody>(snap.entity)
					.map_or(1.0, |rb| rb.gravity_scale);
				let (lin_damp, ang_damp) = world
					.get_component::<RigidBody>(snap.entity)
					.map_or((0.05, 0.1), |rb| (rb.linear_damping, rb.angular_damping));
				snap.lin_vel += config.gravity * g_scale * sub_dt;
				snap.lin_vel *= (1.0 - lin_damp * sub_dt).clamp(0.0, 1.0);
				snap.ang_vel *= (1.0 - ang_damp * sub_dt).clamp(0.0, 1.0);

				snap.pos += snap.lin_vel * sub_dt;

				if !snap.lock_rotation && snap.ang_vel.length_squared() > 1.0e-10 {
					let omega = snap.ang_vel;
					let dq = Quat::from_xyzw(omega.x, omega.y, omega.z, 0.0) * snap.rot;
					let next = Quat::from_xyzw(
						snap.rot.x + 0.5 * sub_dt * dq.x,
						snap.rot.y + 0.5 * sub_dt * dq.y,
						snap.rot.z + 0.5 * sub_dt * dq.z,
						snap.rot.w + 0.5 * sub_dt * dq.w,
					);
					snap.rot = next.normalize();
				}

				let (min, max) = collider_aabb(snap.pos, snap.rot, snap.collider.shape);
				snap.aabb_min = min;
				snap.aabb_max = max;
			}
		}

		// 2. Spatial-hash broadphase.
		for cell in scratch.grid.values_mut() {
			cell.clear();
		}

		scratch.pairs.clear();

		for (idx, snap) in scratch.bodies.iter().enumerate() {
			if matches!(snap.collider.shape, ColliderShape::Plane { .. }) {
				continue;
			}

			let min_c = (snap.aabb_min * cell_inv).floor();
			let max_c = (snap.aabb_max * cell_inv).floor();

			let min_x = (min_c.x as i32).clamp(-10_000, 10_000);
			let min_y = (min_c.y as i32).clamp(-10_000, 10_000);
			let min_z = (min_c.z as i32).clamp(-10_000, 10_000);
			let max_x = (max_c.x as i32).clamp(min_x, min_x + 8);
			let max_y = (max_c.y as i32).clamp(min_y, min_y + 8);
			let max_z = (max_c.z as i32).clamp(min_z, min_z + 8);

			for cx in min_x..=max_x {
				for cy in min_y..=max_y {
					for cz in min_z..=max_z {
						scratch.grid.entry((cx, cy, cz)).or_default().push(idx);
					}
				}
			}
		}

		for cell in scratch.grid.values() {
			for i in 0..cell.len() {
				for j in (i + 1)..cell.len() {
					let a = cell[i].min(cell[j]);
					let b = cell[i].max(cell[j]);
					scratch.pairs.insert((a, b));
				}
			}
		}

		// Add infinite planes against every non-plane body.
		for &plane_idx in &scratch.planes {
			for body_idx in 0..scratch.bodies.len() {
				if body_idx != plane_idx
					&& !matches!(
						scratch.bodies[body_idx].collider.shape,
						ColliderShape::Plane { .. }
					) {
					let a = plane_idx.min(body_idx);
					let b = plane_idx.max(body_idx);
					scratch.pairs.insert((a, b));
				}
			}
		}

		// 3. Narrowphase contact generation.
		scratch.contacts.clear();

		for &(idx_a, idx_b) in &scratch.pairs {
			let body_a = scratch.bodies[idx_a];
			let body_b = scratch.bodies[idx_b];

			if body_a.inv_mass == 0.0 && body_b.inv_mass == 0.0 {
				continue;
			}

			if !body_a.collider.interacts_with(&body_b.collider) {
				continue;
			}

			if !aabb_overlaps(
				body_a.aabb_min,
				body_a.aabb_max,
				body_b.aabb_min,
				body_b.aabb_max,
			) {
				continue;
			}

			if let Some((point, normal, penetration)) =
				narrowphase(&body_a.posed(), &body_b.posed())
			{
				let is_sensor = body_a.collider.is_sensor || body_b.collider.is_sensor;
				scratch.contacts.push(Contact {
					idx_a,
					idx_b,
					point,
					normal,
					penetration,
					is_sensor,
				});

				if step_idx == 0 {
					emitted_events.push(CollisionEvent {
						entity_a: body_a.entity,
						entity_b: body_b.entity,
						point,
						normal,
						penetration,
						is_sensor,
					});
				}
			}
		}

		// 4. Sequential impulse velocity resolution.
		let iters = config.solver_iterations.clamp(1, 32);

		for _ in 0..iters {
			for contact_idx in 0..scratch.contacts.len() {
				let c = scratch.contacts[contact_idx];

				if c.is_sensor {
					continue;
				}

				resolve_contact_velocity(&mut scratch.bodies, &c);
			}
		}

		// 5. Baumgarte positional projection to remove overlap.
		for contact_idx in 0..scratch.contacts.len() {
			let c = scratch.contacts[contact_idx];

			if c.is_sensor {
				continue;
			}

			resolve_contact_position(&mut scratch.bodies, &c);
		}
	}

	// Write updated transforms and velocities back into the ECS world.
	for snap in &scratch.bodies {
		if snap.inv_mass > 0.0 {
			if let Some(tf) = world.get_component_mut::<Transform3d>(snap.entity) {
				tf.rotation = snap.rot;
				tf.translation = snap.pos - snap.rot * snap.collider.offset;
			}

			if let Some(rb) = world.get_component_mut::<RigidBody>(snap.entity) {
				rb.linear_velocity = snap.lin_vel;
				rb.angular_velocity = snap.ang_vel;
			}
		}
	}

	for ev in emitted_events {
		world.send_event(ev);
	}

	world.insert(scratch);
}

fn resolve_contact_velocity(bodies: &mut [BodySnap], contact: &Contact) {
	let body_a = bodies[contact.idx_a];
	let body_b = bodies[contact.idx_b];
	let inv_mass_sum = body_a.inv_mass + body_b.inv_mass;

	if inv_mass_sum <= 0.0 {
		return;
	}

	let ra = contact.point - body_a.pos;
	let rb = contact.point - body_b.pos;
	let vel_a = body_a.lin_vel + body_a.ang_vel.cross(ra);
	let vel_b = body_b.lin_vel + body_b.ang_vel.cross(rb);
	let rel_vel = vel_b - vel_a;
	let vel_along_normal = rel_vel.dot(contact.normal);

	if vel_along_normal > 0.0 {
		return;
	}

	let restitution = if vel_along_normal < -0.5 {
		body_a.restitution.max(body_b.restitution)
	} else {
		0.0
	};

	let norm_cross_first = ra.cross(contact.normal);
	let norm_cross_second = rb.cross(contact.normal);
	let denom = inv_mass_sum
		+ norm_cross_first.length_squared() * body_a.inv_inertia
		+ norm_cross_second.length_squared() * body_b.inv_inertia;

	if denom <= 1.0e-8 {
		return;
	}

	let j_n = -(1.0 + restitution) * vel_along_normal / denom;
	let impulse_n = contact.normal * j_n;

	bodies[contact.idx_a].lin_vel -= impulse_n * body_a.inv_mass;
	bodies[contact.idx_b].lin_vel += impulse_n * body_b.inv_mass;

	if body_a.inv_inertia > 0.0 {
		bodies[contact.idx_a].ang_vel -= ra.cross(impulse_n) * body_a.inv_inertia;
	}

	if body_b.inv_inertia > 0.0 {
		bodies[contact.idx_b].ang_vel += rb.cross(impulse_n) * body_b.inv_inertia;
	}

	// Coulomb tangential friction impulse.
	let updated_a = bodies[contact.idx_a];
	let updated_b = bodies[contact.idx_b];
	let rel_after = (updated_b.lin_vel + updated_b.ang_vel.cross(rb))
		- (updated_a.lin_vel + updated_a.ang_vel.cross(ra));
	let tangent_vec = rel_after - contact.normal * rel_after.dot(contact.normal);

	if tangent_vec.length_squared() > 1.0e-8 {
		let tangent = tangent_vec.normalize();
		let tan_cross_first = ra.cross(tangent);

		let tan_cross_second = rb.cross(tangent);
		let denom_t = inv_mass_sum
			+ tan_cross_first.length_squared() * updated_a.inv_inertia
			+ tan_cross_second.length_squared() * updated_b.inv_inertia;

		if denom_t > 1.0e-8 {
			let mu = (updated_a.friction * updated_b.friction).sqrt();
			let j_t = (-rel_after.dot(tangent) / denom_t).clamp(-j_n * mu, j_n * mu);
			let impulse_t = tangent * j_t;
			bodies[contact.idx_a].lin_vel -= impulse_t * updated_a.inv_mass;
			bodies[contact.idx_b].lin_vel += impulse_t * updated_b.inv_mass;

			if updated_a.inv_inertia > 0.0 {
				bodies[contact.idx_a].ang_vel -= ra.cross(impulse_t) * updated_a.inv_inertia;
			}

			if updated_b.inv_inertia > 0.0 {
				bodies[contact.idx_b].ang_vel += rb.cross(impulse_t) * updated_b.inv_inertia;
			}
		}
	}
}

fn resolve_contact_position(bodies: &mut [BodySnap], contact: &Contact) {
	const SLOP: f32 = 0.002;
	const PERCENT: f32 = 0.8;
	let inv_a = bodies[contact.idx_a].inv_mass;
	let inv_b = bodies[contact.idx_b].inv_mass;
	let sum = inv_a + inv_b;

	if sum <= 0.0 {
		return;
	}

	let depth = (contact.penetration - SLOP).max(0.0);

	if depth <= 0.0 {
		return;
	}

	let corr = contact.normal * (depth * PERCENT / sum);
	bodies[contact.idx_a].pos -= corr * inv_a;
	bodies[contact.idx_b].pos += corr * inv_b;
}

fn approx_inv_inertia(shape: ColliderShape, mass: f32) -> f32 {
	let inertia = match shape {
		ColliderShape::Sphere { radius } => 0.4 * mass * radius * radius,
		ColliderShape::Box { half_extents } => {
			let s = half_extents * 2.0;
			mass * (s.x * s.x + s.y * s.y + s.z * s.z) / 9.0
		}
		ColliderShape::Capsule {
			radius,
			half_height,
		} => {
			let len = (half_height + radius) * 2.0;
			mass * (0.25 * radius * radius + len * len / 12.0)
		}
		ColliderShape::Plane { .. } => return 0.0,
	};

	1.0 / inertia.max(1.0e-4)
}

pub(crate) fn collider_aabb(pos: Vec3, rot: Quat, shape: ColliderShape) -> (Vec3, Vec3) {
	match shape {
		ColliderShape::Sphere { radius } => {
			let r = Vec3::splat(radius);
			(pos - r, pos + r)
		}
		ColliderShape::Box { half_extents } => {
			let ax = (rot * Vec3::X).abs() * half_extents.x;
			let ay = (rot * Vec3::Y).abs() * half_extents.y;
			let az = (rot * Vec3::Z).abs() * half_extents.z;
			let ext = ax + ay + az;
			(pos - ext, pos + ext)
		}
		ColliderShape::Capsule {
			radius,
			half_height,
		} => {
			let up = (rot * Vec3::Y).abs() * half_height;
			let ext = up + Vec3::splat(radius);
			(pos - ext, pos + ext)
		}
		ColliderShape::Plane { .. } => (Vec3::splat(-1.0e6), Vec3::splat(1.0e6)),
	}
}

#[inline]
fn aabb_overlaps(min_a: Vec3, max_a: Vec3, min_b: Vec3, max_b: Vec3) -> bool {
	min_a.x <= max_b.x
		&& max_a.x >= min_b.x
		&& min_a.y <= max_b.y
		&& max_a.y >= min_b.y
		&& min_a.z <= max_b.z
		&& max_a.z >= min_b.z
}

/// Returns `(contact_point, normal_a_to_b, penetration)` if `a` and `b` overlap.
fn narrowphase(a: &Posed, b: &Posed) -> Option<(Vec3, Vec3, f32)> {
	use ColliderShape as S;

	match (a.shape, b.shape) {
		(S::Sphere { radius: ra }, S::Sphere { radius: rb }) => sphere_sphere(a.pos, ra, b.pos, rb),
		(S::Sphere { radius }, S::Box { half_extents }) => {
			sphere_box(a.pos, radius, b.pos, b.rot, half_extents)
		}
		(S::Box { half_extents }, S::Sphere { radius }) => {
			sphere_box(b.pos, radius, a.pos, a.rot, half_extents).map(|(p, n, d)| (p, -n, d))
		}
		(S::Sphere { radius }, S::Plane { normal, offset }) => {
			sphere_plane(a.pos, radius, normal, offset).map(|(p, n, d)| (p, -n, d))
		}
		(S::Plane { normal, offset }, S::Sphere { radius }) => {
			sphere_plane(b.pos, radius, normal, offset)
		}
		(S::Box { half_extents }, S::Plane { normal, offset }) => {
			box_plane(a.pos, a.rot, half_extents, normal, offset).map(|(p, n, d)| (p, -n, d))
		}
		(S::Plane { normal, offset }, S::Box { half_extents }) => {
			box_plane(b.pos, b.rot, half_extents, normal, offset)
		}
		(
			S::Capsule {
				radius,
				half_height,
			},
			S::Plane { normal, offset },
		) => capsule_plane(a.pos, a.rot, radius, half_height, normal, offset)
			.map(|(p, n, d)| (p, -n, d)),
		(
			S::Plane { normal, offset },
			S::Capsule {
				radius,
				half_height,
			},
		) => capsule_plane(b.pos, b.rot, radius, half_height, normal, offset),
		(
			S::Capsule {
				radius: cr,
				half_height: ch,
			},
			S::Sphere { radius: sr },
		) => {
			let seg = capsule_segment(a.pos, a.rot, ch);
			let closest = closest_point_on_segment(seg.0, seg.1, b.pos);
			sphere_sphere(closest, cr, b.pos, sr)
		}
		(
			S::Sphere { radius: sr },
			S::Capsule {
				radius: cr,
				half_height: ch,
			},
		) => {
			let seg = capsule_segment(b.pos, b.rot, ch);
			let closest = closest_point_on_segment(seg.0, seg.1, a.pos);
			sphere_sphere(a.pos, sr, closest, cr)
		}
		(
			S::Capsule {
				radius: cr,
				half_height: ch,
			},
			S::Box { half_extents },
		) => capsule_box(a.pos, a.rot, cr, ch, b.pos, b.rot, half_extents),
		(
			S::Box { half_extents },
			S::Capsule {
				radius: cr,
				half_height: ch,
			},
		) => capsule_box(b.pos, b.rot, cr, ch, a.pos, a.rot, half_extents)
			.map(|(p, n, d)| (p, -n, d)),
		(
			S::Capsule {
				radius: r1,
				half_height: h1,
			},
			S::Capsule {
				radius: r2,
				half_height: h2,
			},
		) => {
			let (a0, a1) = capsule_segment(a.pos, a.rot, h1);
			let (b0, b1) = capsule_segment(b.pos, b.rot, h2);
			let (ca, cb) = closest_points_segments(a0, a1, b0, b1);
			sphere_sphere(ca, r1, cb, r2)
		}
		(S::Box { half_extents: ea }, S::Box { half_extents: eb }) => {
			box_box_sat(a.pos, a.rot, ea, b.pos, b.rot, eb)
		}
		(S::Plane { .. }, S::Plane { .. }) => None,
	}
}

fn sphere_sphere(pos_a: Vec3, ra: f32, pos_b: Vec3, rb: f32) -> Option<(Vec3, Vec3, f32)> {
	let delta = pos_b - pos_a;
	let dist_sq = delta.length_squared();
	let rad_sum = ra + rb;

	if dist_sq >= rad_sum * rad_sum {
		return None;
	}

	let dist = dist_sq.sqrt();
	let normal = if dist > 1.0e-6 { delta / dist } else { Vec3::Y };
	let pen = rad_sum - dist;

	let point = pos_a + normal * (ra - pen * 0.5);
	Some((point, normal, pen))
}

fn sphere_box(
	sphere_pos: Vec3,
	radius: f32,
	box_pos: Vec3,
	box_rot: Quat,
	half: Vec3,
) -> Option<(Vec3, Vec3, f32)> {
	let local = box_rot.conjugate() * (sphere_pos - box_pos);
	let clamped = local.clamp(-half, half);
	let diff = local - clamped;
	let dist_sq = diff.length_squared();

	if dist_sq >= radius * radius {
		return None;
	}

	if dist_sq > 1.0e-10 {
		let dist = dist_sq.sqrt();
		let local_n = -diff / dist; // from sphere toward box
		let normal = (box_rot * local_n).normalize();
		let point = box_pos + box_rot * clamped;
		Some((point, normal, radius - dist))
	} else {
		// Sphere center is inside box: push out along nearest face.
		let dists = half - local.abs();

		let (axis, min_d) = if dists.x <= dists.y && dists.x <= dists.z {
			(Vec3::X * if local.x >= 0.0 { -1.0 } else { 1.0 }, dists.x)
		} else if dists.y <= dists.z {
			(Vec3::Y * if local.y >= 0.0 { -1.0 } else { 1.0 }, dists.y)
		} else {
			(Vec3::Z * if local.z >= 0.0 { -1.0 } else { 1.0 }, dists.z)
		};

		let normal = (box_rot * axis).normalize();
		Some((sphere_pos, normal, radius + min_d))
	}
}

/// Normal returned points from Plane (A) toward Sphere (B), i.e. `+plane_normal`.
fn sphere_plane(
	sphere_pos: Vec3,
	radius: f32,
	plane_n: Vec3,
	plane_off: f32,
) -> Option<(Vec3, Vec3, f32)> {
	let n = plane_n.normalize_or(Vec3::Y);
	let signed = sphere_pos.dot(n) - plane_off;

	if signed >= radius {
		return None;
	}

	let pen = radius - signed;
	let point = sphere_pos - n * signed;
	Some((point, n, pen))
}

/// Normal returned points from Plane (A) toward Box (B).
fn box_plane(
	box_pos: Vec3,
	box_rot: Quat,
	half: Vec3,
	plane_n: Vec3,
	plane_off: f32,
) -> Option<(Vec3, Vec3, f32)> {
	let n = plane_n.normalize_or(Vec3::Y);
	let ax = box_rot * Vec3::X;
	let ay = box_rot * Vec3::Y;
	let az = box_rot * Vec3::Z;
	let extent = half.x * ax.dot(n).abs() + half.y * ay.dot(n).abs() + half.z * az.dot(n).abs();
	let center_dist = box_pos.dot(n) - plane_off;
	let min_dist = center_dist - extent;

	if min_dist >= 0.0 {
		return None;
	}

	// Deepest vertex in direction `-n`.
	let deepest = box_pos
		- ax * (half.x * ax.dot(n).signum())
		- ay * (half.y * ay.dot(n).signum())
		- az * (half.z * az.dot(n).signum());
	Some((deepest, n, -min_dist))
}

fn capsule_plane(
	cap_pos: Vec3,
	cap_rot: Quat,
	radius: f32,
	half_height: f32,
	plane_n: Vec3,
	plane_off: f32,
) -> Option<(Vec3, Vec3, f32)> {
	let n = plane_n.normalize_or(Vec3::Y);
	let (p0, p1) = capsule_segment(cap_pos, cap_rot, half_height);
	let d0 = p0.dot(n) - plane_off;
	let d1 = p1.dot(n) - plane_off;
	let (deepest, dist) = if d0 <= d1 { (p0, d0) } else { (p1, d1) };

	if dist >= radius {
		return None;
	}

	Some((deepest - n * dist, n, radius - dist))
}

fn capsule_box(
	cap_pos: Vec3,
	cap_rot: Quat,
	radius: f32,
	half_height: f32,
	box_pos: Vec3,
	box_rot: Quat,
	half: Vec3,
) -> Option<(Vec3, Vec3, f32)> {
	let (p0, p1) = capsule_segment(cap_pos, cap_rot, half_height);
	// Sample endpoints and midpoint + closest point to box center; keep deepest contact.
	let c_box = closest_point_on_segment(p0, p1, box_pos);
	let mut best: Option<(Vec3, Vec3, f32)> = None;

	for sample in [p0, p1, c_box, (p0 + p1) * 0.5] {
		if let Some(hit) = sphere_box(sample, radius, box_pos, box_rot, half)
			&& best.is_none_or(|b| hit.2 > b.2)
		{
			best = Some(hit);
		}
	}

	best
}

/// Separating Axis Theorem (SAT) for two oriented boxes (face axes + cross-edge axes).
fn box_box_sat(
	pos_a: Vec3,
	rot_a: Quat,
	ext_a: Vec3,
	pos_b: Vec3,
	rot_b: Quat,
	ext_b: Vec3,
) -> Option<(Vec3, Vec3, f32)> {
	let axes_a = [rot_a * Vec3::X, rot_a * Vec3::Y, rot_a * Vec3::Z];
	let axes_b = [rot_b * Vec3::X, rot_b * Vec3::Y, rot_b * Vec3::Z];
	let delta = pos_b - pos_a;
	let mut min_pen = f32::INFINITY;
	let mut best_axis = Vec3::Y;

	let project = |axis: Vec3, axes: &[Vec3; 3], ext: Vec3| -> f32 {
		ext.x * axes[0].dot(axis).abs()
			+ ext.y * axes[1].dot(axis).abs()
			+ ext.z * axes[2].dot(axis).abs()
	};

	let mut candidates = [Vec3::ZERO; 15];
	candidates[0..3].copy_from_slice(&axes_a);
	candidates[3..6].copy_from_slice(&axes_b);
	let mut cursor = 6;

	for ax in &axes_a {
		for bx in &axes_b {
			candidates[cursor] = ax.cross(*bx);
			cursor += 1;
		}
	}

	for raw_axis in candidates {
		let len_sq = raw_axis.length_squared();

		if len_sq < 1.0e-6 {
			continue;
		}

		let mut axis = raw_axis * len_sq.sqrt().recip();

		if delta.dot(axis) < 0.0 {
			axis = -axis;
		}

		let ra = project(axis, &axes_a, ext_a);
		let rb = project(axis, &axes_b, ext_b);

		let dist = delta.dot(axis).abs();
		let pen = ra + rb - dist;

		if pen <= 0.0 {
			return None;
		}

		if pen < min_pen {
			min_pen = pen;
			best_axis = axis;
		}
	}

	if !min_pen.is_finite() {
		return None;
	}

	let point = (pos_a + pos_b) * 0.5;
	Some((point, best_axis, min_pen))
}

#[inline]
fn capsule_segment(pos: Vec3, rot: Quat, half_height: f32) -> (Vec3, Vec3) {
	let up = rot * Vec3::Y * half_height;
	(pos - up, pos + up)
}

#[inline]
pub(crate) fn closest_point_on_segment(a: Vec3, b: Vec3, p: Vec3) -> Vec3 {
	let ab = b - a;
	let denom = ab.length_squared();

	if denom <= 1.0e-8 {
		return a;
	}

	let t = ((p - a).dot(ab) / denom).clamp(0.0, 1.0);
	a + ab * t
}

pub(crate) fn closest_points_segments(a0: Vec3, a1: Vec3, b0: Vec3, b1: Vec3) -> (Vec3, Vec3) {
	let da = a1 - a0;
	let db = b1 - b0;
	let diff = a0 - b0;
	let len_a = da.dot(da);
	let len_b = db.dot(db);
	let proj_second = db.dot(diff);
	let (frac_a, frac_b) = if len_a <= 1.0e-8 && len_b <= 1.0e-8 {
		(0.0, 0.0)
	} else if len_a <= 1.0e-8 {
		(0.0, (proj_second / len_b).clamp(0.0, 1.0))
	} else {
		let proj_first = da.dot(diff);

		if len_b <= 1.0e-8 {
			((-proj_first / len_a).clamp(0.0, 1.0), 0.0)
		} else {
			let dot_ab = da.dot(db);
			let denom = len_a * len_b - dot_ab * dot_ab;
			let mut s_val = if denom.abs() > 1.0e-8 {
				((dot_ab * proj_second - proj_first * len_b) / denom).clamp(0.0, 1.0)
			} else {
				0.0
			};

			let mut t_val = (dot_ab * s_val + proj_second) / len_b;

			if t_val < 0.0 {
				t_val = 0.0;
				s_val = (-proj_first / len_a).clamp(0.0, 1.0);
			} else if t_val > 1.0 {
				t_val = 1.0;
				s_val = ((dot_ab - proj_first) / len_a).clamp(0.0, 1.0);
			}

			(s_val, t_val)
		}
	};

	(a0 + da * frac_a, b0 + db * frac_b)
}

/// Casts a ray `(origin, direction)` up to `max_distance` against all colliders
/// matching `layer_mask`, returning the closest hit.
///
/// It meets the simulation, not the picture: colliders are where their
/// transforms put them, however far between two fixed steps the frame is drawn.
///
/// It looks only at what is near its way, so a large world costs no more than a
/// small one. A ray that goes on forever looks at every collider: give it the
/// distance that matters.
#[must_use]
pub fn physics_raycast(
	world: &World,
	origin: Vec3,
	direction: Vec3,
	max_distance: f32,
	layer_mask: u32,
) -> Option<PhysicsRaycastHit> {
	let sweep = Sweep::new(origin, direction.try_normalize()?, 0.0);
	first_touched(world, &sweep, max_distance, layer_mask)
}

/// The first collider of `layer_mask` that `sweep` touches, and where its
/// middle is then. Of two at once, it is the one that queries come to first.
fn first_touched(
	world: &World,
	sweep: &Sweep,
	max_distance: f32,
	layer_mask: u32,
) -> Option<PhysicsRaycastHit> {
	let mut furthest = max_distance.max(0.0);
	let mut best: Option<PhysicsRaycastHit> = None;
	let mut first = None;

	world.colliders().along(sweep, furthest, |placed| {
		if placed.layer & layer_mask == 0 {
			return furthest;
		}

		let Some((distance, normal, triangle)) = touch(placed, sweep, furthest) else {
			return furthest;
		};
		let place = in_line(world, placed);
		let is_first = distance < furthest
			|| (distance == furthest && first.is_some_and(|first| place < first));

		if is_first {
			furthest = distance;
			first = Some(place);
			best = Some(PhysicsRaycastHit {
				entity: placed.whose.entity,
				distance,
				point: sweep.from + sweep.way * distance,
				normal,
				triangle,
			});
		}

		furthest
	});

	best
}

/// Queries come to colliders in this order.
fn in_line(world: &World, placed: &Placed) -> impl Ord + Copy + use<> {
	(world.order(placed.whose.entity), placed.whose.is_mesh)
}

/// How far on `sweep` touches it within `furthest`, the normal there, and the
/// triangle if it has any.
fn touch(placed: &Placed, sweep: &Sweep, furthest: f32) -> Option<(f32, Vec3, Option<u32>)> {
	let Placed { at, turn, form, .. } = placed;

	match form {
		Form::Shape(shape) => {
			let shape = grown(*shape, sweep.radius);
			let hit = ray_vs_shape(sweep.from, sweep.way, furthest, *at, *turn, shape);
			hit.map(|(distance, normal)| (distance, normal, None))
		}
		Form::Mesh(mesh) => {
			let touch = mesh.first(&sweep.seen_from(*at, *turn), furthest)?;
			Some((touch.distance, *turn * touch.normal, Some(touch.triangle)))
		}
	}
}

/// Sweeps a sphere of `radius` along `(origin, direction)` up to `max_distance`
/// against all colliders matching `layer_mask`, returning the closest hit.
///
/// It meets the simulation, not the picture: colliders are where their
/// transforms put them, however far between two fixed steps the frame is drawn.
#[must_use]
pub fn physics_sphere_cast(
	world: &World,
	origin: Vec3,
	radius: f32,
	direction: Vec3,
	max_distance: f32,
	layer_mask: u32,
) -> Option<PhysicsRaycastHit> {
	let radius = radius.max(1.0e-4);
	let sweep = Sweep::new(origin, direction.try_normalize()?, radius);
	let hit = first_touched(world, &sweep, max_distance, layer_mask)?;

	Some(PhysicsRaycastHit {
		point: hit.point - hit.normal * radius,
		..hit
	})
}

/// What the middle of a sphere of `radius` cannot enter when the sphere meets
/// `shape`. The corners of a box stay sharp.
fn grown(shape: ColliderShape, radius: f32) -> ColliderShape {
	match shape {
		ColliderShape::Sphere { radius: own } => ColliderShape::Sphere {
			radius: own + radius,
		},
		ColliderShape::Box { half_extents } => ColliderShape::Box {
			half_extents: half_extents + Vec3::splat(radius),
		},
		ColliderShape::Capsule {
			radius: own,
			half_height,
		} => ColliderShape::Capsule {
			radius: own + radius,
			half_height,
		},
		ColliderShape::Plane { normal, offset } => ColliderShape::Plane {
			normal,
			offset: offset + radius,
		},
	}
}

pub(crate) fn ray_vs_shape(
	origin: Vec3,
	dir: Vec3,
	max_t: f32,
	pos: Vec3,
	rot: Quat,
	shape: ColliderShape,
) -> Option<(f32, Vec3)> {
	match shape {
		ColliderShape::Sphere { radius } => {
			let oc = origin - pos;
			let b = oc.dot(dir);
			let c = oc.length_squared() - radius * radius;
			let disc = b * b - c;
			if disc < 0.0 {
				return None;
			}

			let t = (-b - disc.sqrt()).max(0.0);
			if t <= max_t && (-b + disc.sqrt()) >= 0.0 {
				let hit = origin + dir * t;
				Some((t, (hit - pos).normalize_or(-dir)))
			} else {
				None
			}
		}
		ColliderShape::Box { half_extents } => {
			let inv_rot = rot.conjugate();
			let lo = inv_rot * (origin - pos);
			let ld = inv_rot * dir;
			let mut t_min = 0.0_f32;
			let mut t_max = max_t;
			let mut hit_normal_local = Vec3::Y;
			for axis in 0..3 {
				let o = lo[axis];
				let d = ld[axis];
				let h = half_extents[axis];

				if d.abs() < 1.0e-7 {
					if o < -h || o > h {
						return None;
					}
				} else {
					let inv_d = 1.0 / d;
					let mut t1 = (-h - o) * inv_d;
					let mut t2 = (h - o) * inv_d;
					let mut sign = -1.0;

					if t1 > t2 {
						std::mem::swap(&mut t1, &mut t2);
						sign = 1.0;
					}

					if t1 > t_min {
						t_min = t1;
						let mut n = Vec3::ZERO;
						n[axis] = sign;
						hit_normal_local = n;
					}

					t_max = t_max.min(t2);

					if t_min > t_max {
						return None;
					}
				}
			}

			Some((t_min, (rot * hit_normal_local).normalize()))
		}
		ColliderShape::Plane { normal, offset } => {
			let n = normal.normalize_or(Vec3::Y);
			let denom = dir.dot(n);
			if denom.abs() < 1.0e-7 {
				return None;
			}

			let t = (offset - origin.dot(n)) / denom;
			if t >= 0.0 && t <= max_t {
				Some((t, if denom < 0.0 { n } else { -n }))
			} else {
				None
			}
		}
		ColliderShape::Capsule {
			radius,
			half_height,
		} => {
			// Approximate capsule raycast via bounding sphere-swept segment test (exact
			// on cylinder wall + hemispherical endcaps).
			let inv_rot = rot.conjugate();
			let lo = inv_rot * (origin - pos);
			let ld = inv_rot * dir;
			let mut best: Option<(f32, Vec3)> = None;
			// Infinite cylinder x^2 + z^2 = r^2 clipped to |y| <= half_height.
			let quad_a = ld.x * ld.x + ld.z * ld.z;
			let quad_b = lo.x * ld.x + lo.z * ld.z;
			let quad_c = lo.x * lo.x + lo.z * lo.z - radius * radius;
			if quad_a > 1.0e-8 {
				let disc = quad_b * quad_b - quad_a * quad_c;

				if disc >= 0.0 {
					let hit_dist = (-quad_b - disc.sqrt()) / quad_a;

					if hit_dist >= 0.0 && hit_dist <= max_t {
						let hit_local = lo + ld * hit_dist;

						if hit_local.y.abs() <= half_height {
							let ln = Vec3::new(hit_local.x, 0.0, hit_local.z).normalize_or(Vec3::X);
							best = Some((hit_dist, (rot * ln).normalize()));
						}
					}
				}
			}

			// Top & bottom hemispherical caps.
			for cap_y in [-half_height, half_height] {
				let cap_center = pos + rot * Vec3::new(0.0, cap_y, 0.0);
				if let Some((t, n)) = ray_vs_shape(
					origin,
					dir,
					best.map_or(max_t, |(bt, _)| bt),
					cap_center,
					Quat::IDENTITY,
					ColliderShape::Sphere { radius },
				) && best.is_none_or(|(bt, _)| t < bt)
				{
					best = Some((t, n));
				}
			}

			best
		}
	}
}

/// How much further than a character reaches its surroundings are looked at, in
/// metres, so that a step seldom takes a second look.
const ROOM: f32 = 1.0;

/// What a character can bump into where it is, in the order queries come to it.
struct Around {
	/// The character itself, which is not in its own way.
	entity: Entity,
	lowest: Vec3,
	highest: Vec3,
	solids: Vec<Placed>,
}

impl Around {
	fn new(entity: Entity) -> Self {
		Self {
			entity,
			lowest: Vec3::INFINITY,
			highest: Vec3::NEG_INFINITY,
			solids: Vec::new(),
		}
	}

	/// All there is between `lowest` and `highest`, and maybe more.
	fn reaching(
		&mut self,
		world: &World,
		lowest: Vec3,
		highest: Vec3,
	) -> impl Iterator<Item = &Placed> {
		if lowest.cmplt(self.lowest).any() || highest.cmpgt(self.highest).any() {
			self.look(world, lowest - ROOM, highest + ROOM);
		}

		self.solids.iter()
	}

	fn look(&mut self, world: &World, lowest: Vec3, highest: Vec3) {
		(self.lowest, self.highest) = (lowest, highest);
		self.solids.clear();
		world.colliders().near(lowest, highest, |placed| {
			if placed.is_sensor || placed.whose.entity == self.entity {
				return;
			}

			self.solids.push(Placed {
				turn: placed.turn.normalize(),
				..placed.clone()
			});
		});
		self.solids
			.sort_unstable_by_key(|solid| in_line(world, solid));
	}
}

/// Which way and how far an upright capsule at `at` has to go to be out of
/// `solid`, if it is in there.
fn way_out(at: Vec3, radius: f32, half_height: f32, solid: &Placed) -> Option<(Vec3, f32)> {
	match &solid.form {
		Form::Shape(shape) => {
			let character = Posed {
				pos: at,
				rot: Quat::IDENTITY,
				shape: ColliderShape::Capsule {
					radius,
					half_height,
				},
			};
			let solid = Posed {
				pos: solid.at,
				rot: solid.turn,
				shape: *shape,
			};
			let (_, inwards, depth) = narrowphase(&character, &solid)?;

			Some((-inwards, depth))
		}
		Form::Mesh(mesh) => {
			let ends = [-half_height, half_height]
				.map(|height| solid.turn.conjugate() * (at + Vec3::Y * height - solid.at));
			let contact = mesh.deepest(ends, radius)?;

			Some((solid.turn * contact.normal, contact.depth))
		}
	}
}

/// Moves a kinematic entity with [`CharacterController`] and [`Transform3d`] by
/// `desired_delta`, applying collide-and-slide, slope clamping, and automatic
/// step-up over low ledges.
pub fn move_character(
	world: &mut World,
	entity: Entity,
	desired_delta: Vec3,
) -> Option<CharacterMoveResult> {
	collide_and_slide(world, desired_delta, Around::new(entity))
}

fn collide_and_slide(
	world: &mut World,
	desired_delta: Vec3,
	mut around: Around,
) -> Option<CharacterMoveResult> {
	let entity = around.entity;
	let mut ctrl = *world.get_component::<CharacterController>(entity)?;
	let start_pos = world.get_component::<Transform3d>(entity)?.translation;
	let min_ground_dot = ctrl.max_slope_angle.clamp(0.05, 1.5).cos();
	let body =
		Vec3::new(ctrl.radius, ctrl.half_height + ctrl.radius, ctrl.radius) + ctrl.skin_width;

	let mut resolve_pos = |pos: Vec3| -> (Vec3, bool, Vec3, bool) {
		let mut p = pos;
		let mut hit_any = false;
		let mut grounded = false;
		let mut ground_normal = Vec3::Y;

		for _ in 0..4 {
			let from = p;
			let mut depenetrated = false;

			for solid in around.reaching(world, p - body, p + body) {
				if let Some((push, depth)) =
					way_out(from, ctrl.radius + ctrl.skin_width, ctrl.half_height, solid)
				{
					p += push * depth;
					hit_any = true;
					depenetrated = true;

					if push.y >= min_ground_dot {
						grounded = true;
						ground_normal = push;
					}
				}
			}

			if !depenetrated {
				break;
			}
		}

		(p, grounded, ground_normal, hit_any)
	};

	// First try direct horizontal + vertical move.
	let horiz = Vec3::new(desired_delta.x, 0.0, desired_delta.z);
	let (mut final_pos, mut grounded, mut ground_normal, hit_direct) =
		resolve_pos(start_pos + desired_delta);
	let mut stepped_up = false;

	// If horizontal progress was blocked by a low step, try lifting by step_height,
	// moving horizontally, then snapping back down onto the ledge.
	let direct_horiz = Vec3::new(final_pos.x - start_pos.x, 0.0, final_pos.z - start_pos.z);

	if hit_direct
		&& ctrl.step_height > 0.01
		&& horiz.length_squared() > 1.0e-6
		&& direct_horiz.length_squared() < horiz.length_squared() * 0.85
	{
		let lifted = start_pos + Vec3::Y * ctrl.step_height + horiz;
		let (step_pos, _, _, _) = resolve_pos(lifted);
		let step_horiz = Vec3::new(step_pos.x - start_pos.x, 0.0, step_pos.z - start_pos.z);

		if step_horiz.length_squared() > direct_horiz.length_squared() + 1.0e-5 {
			// Drop down by up to step_height + small margin to land cleanly on the step.
			let (landed, step_grounded, step_gn, _) =
				resolve_pos(step_pos - Vec3::Y * (ctrl.step_height + 0.02));

			if step_grounded {
				final_pos = landed;

				grounded = true;
				ground_normal = step_gn;
				stepped_up = true;
			}
		}
	}

	ctrl.grounded = grounded;
	ctrl.ground_normal = ground_normal;

	if let Some(c) = world.get_component_mut::<CharacterController>(entity) {
		*c = ctrl;
	}

	if let Some(tf) = world.get_component_mut::<Transform3d>(entity) {
		tf.translation = final_pos;
	}

	Some(CharacterMoveResult {
		translation: final_pos - start_pos,
		grounded,
		stepped_up,
		ground_normal,
	})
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
					let dt = world.get::<Time>().map_or(1.0 / 60.0, |t| t.fixed_dt);
					step_physics(world, dt);
				}),
			);
	}
}

#[cfg(test)]
mod search_tests;

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn falling_sphere_bounces_and_rests_on_ground_plane_and_emits_collision() {
		let mut app = GameApp::new();
		app.add_plugin(PhysicsPlugin);

		// Ground plane at y = 0.
		app.world_mut()
			.spawn((Transform3d::IDENTITY, Collider::plane(Vec3::Y, 0.0)));
		// Dynamic sphere dropped from y = 3.0 with radius = 0.5.
		let ball = app.world_mut().spawn((
			Transform3d::from_xyz(0.0, 3.0, 0.0),
			RigidBody {
				restitution: 0.5,
				..RigidBody::dynamic(1.0)
			},
			Collider::sphere(0.5),
		));

		let mut saw_collision = false;
		let mut min_y = f32::INFINITY;

		for _ in 0..180 {
			app.step_fixed();
			let y = app
				.world()
				.get_component::<Transform3d>(ball)
				.unwrap()
				.translation
				.y;
			min_y = min_y.min(y);

			if app
				.world()
				.events::<CollisionEvent>()
				.is_some_and(|ev| !ev.is_empty())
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
			min_y >= 0.45,
			"sphere must not tunnel through ground (min_y={min_y})"
		);
		assert!(
			(final_y - 0.5).abs() < 0.05,
			"sphere should rest at y=0.5, got {final_y}"
		);
	}

	#[test]
	fn raycast_sphere_cast_and_character_step_up_work() {
		let mut world = World::new();
		// Floor at y = 0 and a 0.25m high step block starting at x = 1.0.
		world.spawn((Transform3d::IDENTITY, Collider::plane(Vec3::Y, 0.0)));
		let step = world.spawn((
			Transform3d::from_xyz(2.0, 0.125, 0.0),
			Collider::cuboid(Vec3::new(1.0, 0.125, 2.0)),
		));

		let hit = physics_raycast(
			&world,
			Vec3::new(2.0, 5.0, 0.0),
			Vec3::NEG_Y,
			10.0,
			u32::MAX,
		)
		.expect("ray must hit step block");
		assert_eq!(hit.entity, step);
		assert!((hit.point.y - 0.25).abs() < 1.0e-3);

		let sweep = physics_sphere_cast(
			&world,
			Vec3::new(2.0, 5.0, 0.0),
			0.5,
			Vec3::NEG_Y,
			10.0,
			u32::MAX,
		)
		.expect("sphere cast must hit step block");
		assert_eq!(sweep.entity, step);
		assert!((sweep.distance - 4.25).abs() < 1.0e-3);

		// Character walking across x = 1.0 climbs the 0.25m step cleanly.
		let player = world.spawn((
			Transform3d::from_xyz(0.5, 0.9, 0.0),
			CharacterController::default(),
		));
		let mut climbed = false;

		for _ in 0..12 {
			let res = move_character(&mut world, player, Vec3::new(0.15, -0.05, 0.0)).unwrap();

			if res.stepped_up {
				climbed = true;
			}
		}

		let final_pos = world
			.get_component::<Transform3d>(player)
			.unwrap()
			.translation;
		assert!(climbed, "character must step up onto 0.25m ledge");

		assert!(
			final_pos.x > 1.5 && final_pos.y > 1.1,
			"character must be standing atop the ledge, got {final_pos:?}"
		);
	}
}
