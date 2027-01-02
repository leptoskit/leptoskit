//! Sleeping, wake-on-disturbance / support-removal tracking, island-coherent
//! deactivation, and reusable zero-allocation scratch state for [`World`].

use glam::Quat;
use glam::Vec3;

use super::manifold::ContactManifold;
use super::solver::CachedManifold;
use super::solver::LocalShape;
use super::solver::ManifoldKey;
use super::solver::MeshSnap;
use super::solver::SimBody;
use super::solver::SolverManifold;
use super::types::BodyKind;
use super::types::Collider;
use super::types::CollisionEvent;
use super::types::CompoundCollider;
use super::types::PhysicsConfig;
use super::types::RigidBody;
use crate::ecs::Entity;
use crate::ecs::hash::FastMap;
use crate::hierarchy::Transform3d;
use crate::triangle_mesh::MeshCollider;
use crate::world::World;

/// Maximum linear speed (m/s) allowed to accumulate sleep settle time.
const SLEEP_LINEAR_THRESHOLD: f32 = 0.05;
/// Maximum angular speed (rad/s) allowed to accumulate sleep settle time.
const SLEEP_ANGULAR_THRESHOLD: f32 = 0.06;
/// Continuous calm duration (seconds) before a supported island goes to sleep.
const SLEEP_SETTLE_SECONDS: f32 = 0.45;
/// Maximum distinct supporting entities recorded per sleeping body.
const MAX_SUPPORTERS: usize = 4;
/// Minimum position or velocity diff squared counted as an external mutation.
const WAKE_DIFF_SQ: f32 = 1.0e-10;
/// Minimum quaternion dot below which an external rotation change wakes a body.
const WAKE_ROT_DOT: f32 = 0.999_999;
/// Minimum gravity scale treated as non-zero for midair sleep suppression.
const ZERO_GRAVITY_SCALE_EPS: f32 = 1.0e-5;
/// Extra dead persistent entries allowed before pruning despawned entities.
const PRUNE_EXCESS_THRESHOLD: usize = 64;

/// Kind of collider a supporting entity had when a body fell asleep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SupporterKind {
	Primitive,
	Compound,
	Mesh,
}

/// Snapshot of a supporter entity recorded when a body settles to sleep, so
/// support removal or motion wakes sleeping bodies in O(1).
#[derive(Clone, Copy, Debug)]
pub(crate) struct SupporterSnap {
	pub entity: Entity,
	pub translation: Vec3,
	pub rotation: Quat,
	pub kind: SupporterKind,
}

/// Persistent per-entity sleep and change-detection state across steps.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PersistentBody {
	pub sleeping: bool,
	pub sleep_timer: f32,
	pub last_translation: Vec3,
	pub last_rotation: Quat,
	pub last_lin_vel: Vec3,
	pub last_ang_vel: Vec3,
	pub last_kind: BodyKind,
	pub supporter_count: usize,
	pub supporters: [Option<SupporterSnap>; MAX_SUPPORTERS],
}

impl PersistentBody {
	pub(crate) fn new(transform: &Transform3d, body: &RigidBody) -> Self {
		Self {
			sleeping: false,
			sleep_timer: 0.0,
			last_translation: transform.translation,
			last_rotation: transform.rotation.normalize(),
			last_lin_vel: body.linear_velocity,
			last_ang_vel: body.angular_velocity,
			last_kind: body.kind,
			supporter_count: 0,
			supporters: [None; MAX_SUPPORTERS],
		}
	}

	pub(crate) fn wake(&mut self) {
		self.sleeping = false;
		self.sleep_timer = 0.0;
	}
}

/// Persistent physics world state and reusable scratch buffers for zero
/// steady-state heap allocation.
#[derive(Default)]
pub(crate) struct PhysicsState {
	pub persistent: FastMap<Entity, PersistentBody>,
	pub last_gravity: Option<Vec3>,
	pub warm_cache: FastMap<ManifoldKey, CachedManifold>,
	pub bodies: Vec<SimBody>,
	pub shapes: Vec<LocalShape>,
	pub meshes: Vec<MeshSnap>,
	pub planes: Vec<usize>,
	pub mesh_bodies: Vec<usize>,
	pub large_bodies: Vec<usize>,
	pub grid: FastMap<(i32, i32, i32), Vec<usize>>,
	pub pairs: Vec<(usize, usize)>,
	pub manifolds: Vec<SolverManifold>,
	pub mesh_buf: Vec<ContactManifold>,
	pub ccd_candidates: Vec<usize>,
	pub ccd_impacts: Vec<ContactManifold>,
	pub events: Vec<CollisionEvent>,
	pub wake_queue: Vec<Entity>,
	pub uf_parent: Vec<usize>,
	pub island_calm: Vec<bool>,
}

impl PhysicsState {
	/// Fast O(1)-per-body wake check at the start of a tick. Returns `false`
	/// when every dynamic body is asleep and undisturbed so the step exits early.
	pub(crate) fn check_wakes_and_any_awake(
		&mut self,
		world: &World,
		config: &PhysicsConfig,
	) -> bool {
		let gravity_changed = self.last_gravity.is_some_and(|prev| prev != config.gravity);
		self.last_gravity = Some(config.gravity);
		let mut any_awake = false;
		let mut awake_entities = std::mem::take(&mut self.wake_queue);
		awake_entities.clear();

		world.for_each_read::<(Entity, &Transform3d, &RigidBody)>(|(entity, transform, body)| {
			match body.kind {
				BodyKind::Kinematic => {
					if check_kinematic_moved(&mut self.persistent, entity, transform, body) {
						any_awake = true;
					}
				}
				BodyKind::Dynamic => {
					if check_dynamic_body(
						&mut self.persistent,
						world,
						entity,
						transform,
						body,
						gravity_changed,
					) {
						any_awake = true;
						awake_entities.push(entity);
					}
				}
				BodyKind::Static => {}
			}
		});

		if !awake_entities.is_empty() {
			self.propagate_supporter_wakes(&mut awake_entities);
		}

		self.wake_queue = awake_entities;
		any_awake
	}

	/// Wakes any sleeping body whose recorded supporter just woke up (handles
	/// stacks when the bottom box is pushed or loses its floor).
	fn propagate_supporter_wakes(&mut self, newly_awake: &mut Vec<Entity>) {
		let mut cursor = 0;

		while cursor < newly_awake.len() {
			let moved = newly_awake[cursor];
			cursor += 1;

			for (&entity, entry) in &mut self.persistent {
				if entry.sleeping && is_supported_by(entry, moved) {
					entry.wake();
					newly_awake.push(entity);
				}
			}
		}
	}

	/// Updates island-coherent sleep timers and records supporters after a tick.
	pub(crate) fn update_sleep_states(&mut self, world: &World, step_dt: f32, gravity: Vec3) {
		self.build_contact_islands();
		self.mark_active_islands(gravity);
		self.advance_sleep_timers(world, step_dt);
	}

	fn build_contact_islands(&mut self) {
		let body_count = self.bodies.len();
		self.uf_parent.clear();
		self.uf_parent.extend(0..body_count);
		self.island_calm.clear();
		self.island_calm.resize(body_count, true);

		for manifold in &self.manifolds {
			let a_dyn = self.bodies[manifold.idx_a].inv_mass > 0.0;
			let b_dyn = self.bodies[manifold.idx_b].inv_mass > 0.0;

			if a_dyn && b_dyn {
				uf_union(&mut self.uf_parent, manifold.idx_a, manifold.idx_b);
			}
		}
	}

	fn mark_active_islands(&mut self, gravity: Vec3) {
		let gravity_active = gravity.length_squared() > WAKE_DIFF_SQ;
		let lin_limit_sq = SLEEP_LINEAR_THRESHOLD * SLEEP_LINEAR_THRESHOLD;
		let ang_limit_sq = SLEEP_ANGULAR_THRESHOLD * SLEEP_ANGULAR_THRESHOLD;

		for idx in 0..self.bodies.len() {
			let body = &self.bodies[idx];

			if body.inv_mass <= 0.0 || body.sleeping() {
				continue;
			}

			let supported = body.had_contact()
				|| !gravity_active
				|| body.gravity_scale.abs() < ZERO_GRAVITY_SCALE_EPS;
			let calm = supported
				&& body.lin_vel.length_squared() <= lin_limit_sq
				&& body.ang_vel.length_squared() <= ang_limit_sq;

			if !calm {
				let root = uf_find(&mut self.uf_parent, idx);
				self.island_calm[root] = false;
			}
		}
	}

	fn advance_sleep_timers(&mut self, world: &World, step_dt: f32) {
		for idx in 0..self.bodies.len() {
			if self.bodies[idx].inv_mass <= 0.0 {
				continue;
			}

			let root = uf_find(&mut self.uf_parent, idx);
			let island_calm = self.island_calm[root];
			let entity = self.bodies[idx].entity;

			let Some(entry) = self.persistent.get_mut(&entity) else {
				continue;
			};

			if !island_calm {
				entry.wake();
				self.bodies[idx].set_sleeping(false);
				continue;
			}

			if entry.sleeping {
				continue;
			}

			entry.sleep_timer += step_dt;

			if entry.sleep_timer >= SLEEP_SETTLE_SECONDS {
				entry.sleeping = true;
				self.bodies[idx].set_sleeping(true);
				self.bodies[idx].lin_vel = Vec3::ZERO;
				self.bodies[idx].ang_vel = Vec3::ZERO;
				record_supporters(idx, &self.bodies, &self.manifolds, world, entry);
			}
		}
	}

	/// Drops persistent entries for despawned entities so maps never leak.
	pub(crate) fn prune_dead(&mut self, world: &World) {
		if self.persistent.len() > self.bodies.len().saturating_add(PRUNE_EXCESS_THRESHOLD) {
			self.persistent.retain(|entity, _| world.is_alive(*entity));
		}
	}
}

fn check_kinematic_moved(
	persistent: &mut FastMap<Entity, PersistentBody>,
	entity: Entity,
	transform: &Transform3d,
	body: &RigidBody,
) -> bool {
	let entry = persistent
		.entry(entity)
		.or_insert_with(|| PersistentBody::new(transform, body));
	let rotation = transform.rotation.normalize();
	let moved = transform
		.translation
		.distance_squared(entry.last_translation)
		> WAKE_DIFF_SQ
		|| rotation.dot(entry.last_rotation).abs() < WAKE_ROT_DOT
		|| body.linear_velocity.length_squared() > WAKE_DIFF_SQ;

	if moved {
		entry.last_translation = transform.translation;
		entry.last_rotation = rotation;
	}

	moved
}

/// Checks one dynamic body for external disturbances or support changes,
/// returning `true` when it must simulate on this step.
fn check_dynamic_body(
	persistent: &mut FastMap<Entity, PersistentBody>,
	world: &World,
	entity: Entity,
	transform: &Transform3d,
	body: &RigidBody,
	gravity_changed: bool,
) -> bool {
	if let Some(entry) = persistent.get_mut(&entity) {
		if entry.sleeping && should_wake_body(world, transform, body, entry, gravity_changed) {
			entry.wake();
		}

		return !entry.sleeping;
	}

	let has_collider =
		world.has_component::<Collider>(entity) || world.has_component::<CompoundCollider>(entity);

	if !has_collider {
		return false;
	}

	persistent.insert(entity, PersistentBody::new(transform, body));
	true
}

#[inline]
fn is_supported_by(entry: &PersistentBody, target: Entity) -> bool {
	entry.supporters[..entry.supporter_count]
		.iter()
		.flatten()
		.any(|snap| snap.entity == target)
}

fn should_wake_body(
	world: &World,
	transform: &Transform3d,
	body: &RigidBody,
	entry: &PersistentBody,
	gravity_changed: bool,
) -> bool {
	if gravity_changed || body.force.length_squared() > WAKE_DIFF_SQ || body.kind != entry.last_kind
	{
		return true;
	}

	if body.linear_velocity.distance_squared(entry.last_lin_vel) > WAKE_DIFF_SQ
		|| body.angular_velocity.distance_squared(entry.last_ang_vel) > WAKE_DIFF_SQ
	{
		return true;
	}

	if transform
		.translation
		.distance_squared(entry.last_translation)
		> WAKE_DIFF_SQ
		|| transform
			.rotation
			.normalize()
			.dot(entry.last_rotation)
			.abs() < WAKE_ROT_DOT
	{
		return true;
	}

	supporter_disturbed(world, entry)
}

/// Checks whether any recorded supporting entity was despawned, stripped of its
/// collider, or moved since the sleeping body settled.
fn supporter_disturbed(world: &World, entry: &PersistentBody) -> bool {
	for snap in entry.supporters[..entry.supporter_count].iter().flatten() {
		if !supporter_intact(world, snap) {
			return true;
		}
	}

	false
}

fn supporter_intact(world: &World, snap: &SupporterSnap) -> bool {
	if !world.is_alive(snap.entity) {
		return false;
	}

	let still_solid = match snap.kind {
		SupporterKind::Primitive => world
			.get_component::<Collider>(snap.entity)
			.is_some_and(|collider| !collider.is_sensor),
		SupporterKind::Compound => world
			.get_component::<CompoundCollider>(snap.entity)
			.is_some_and(|collider| !collider.is_sensor),
		SupporterKind::Mesh => world.has_component::<MeshCollider>(snap.entity),
	};

	if !still_solid {
		return false;
	}

	let Some(transform) = world.get_component::<Transform3d>(snap.entity) else {
		return false;
	};

	transform.translation.distance_squared(snap.translation) <= WAKE_DIFF_SQ
		&& transform.rotation.normalize().dot(snap.rotation).abs() >= WAKE_ROT_DOT
}

/// Records up to [`MAX_SUPPORTERS`] entities currently supporting `body_idx`
/// when it transitions into sleep so support removal wakes it in O(1).
fn record_supporters(
	body_idx: usize,
	bodies: &[SimBody],
	manifolds: &[SolverManifold],
	world: &World,
	entry: &mut PersistentBody,
) {
	entry.supporter_count = 0;
	entry.supporters = [None; MAX_SUPPORTERS];

	for manifold in manifolds {
		let Some(other_idx) = other_body_index(manifold, body_idx) else {
			continue;
		};

		let other_entity = bodies[other_idx].entity;

		if entry.supporter_count >= MAX_SUPPORTERS || is_supported_by(entry, other_entity) {
			continue;
		}

		if let Some(snap) = snapshot_supporter(world, &bodies[other_idx]) {
			entry.supporters[entry.supporter_count] = Some(snap);
			entry.supporter_count += 1;
		}
	}
}

#[inline]
fn other_body_index(manifold: &SolverManifold, body_idx: usize) -> Option<usize> {
	if manifold.idx_a == body_idx {
		Some(manifold.idx_b)
	} else if manifold.idx_b == body_idx {
		Some(manifold.idx_a)
	} else {
		None
	}
}

fn snapshot_supporter(world: &World, body: &SimBody) -> Option<SupporterSnap> {
	let transform = world.get_component::<Transform3d>(body.entity)?;
	let kind = if body.mesh_index.is_some() {
		SupporterKind::Mesh
	} else if world.has_component::<CompoundCollider>(body.entity) {
		SupporterKind::Compound
	} else {
		SupporterKind::Primitive
	};

	Some(SupporterSnap {
		entity: body.entity,
		translation: transform.translation,
		rotation: transform.rotation.normalize(),
		kind,
	})
}

fn uf_find(parent: &mut [usize], mut idx: usize) -> usize {
	while parent[idx] != idx {
		let next = parent[idx];
		parent[idx] = parent[next];
		idx = next;
	}

	idx
}

fn uf_union(parent: &mut [usize], first: usize, second: usize) {
	let root_a = uf_find(parent, first);
	let root_b = uf_find(parent, second);

	if root_a != root_b {
		parent[root_b] = root_a;
	}
}
