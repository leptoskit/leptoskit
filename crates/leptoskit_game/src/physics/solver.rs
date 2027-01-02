//! Sequential impulse (Projected Gauss-Seidel) contact velocity solver with
//! warm-starting, 2D isotropic Coulomb friction cones, and split-impulse
//! positional stabilization (zero phantom energy gain).

use std::sync::Arc;

use glam::Mat3;
use glam::Quat;
use glam::Vec3;

use super::geometry::Posed;
use super::geometry::contact_tangent_basis;
use super::manifold::ContactManifold;
use super::manifold::MAX_MANIFOLD_POINTS;
use super::types::ColliderShape;
use super::types::collider_aabb;
use crate::ecs::Entity;
use crate::ecs::hash::FastMap;
use crate::triangle_mesh::TriangleMesh;

/// Fraction of cached contact impulses carried into the next substep.
const WARM_START_SCALE: f32 = 1.0;
/// Separating normal velocity (m/s) above which warm-starting is skipped so
/// newly impulse-kicked lifting supports do not receive stale impulses.
const WARM_SEPARATING_SPEED: f32 = 0.02;
/// Maximum speculative gap (meters) still allowed to receive warm-start impulses.
const WARM_MAX_GAP: f32 = 1.0e-3;
/// Maximum simultaneous sub-shape manifolds resolved during a single CCD hit.
const MAX_CCD_MANIFOLDS: usize = 8;
/// Default substep duration used when building instantaneous CCD manifolds.
const CCD_FALLBACK_DT: f32 = 1.0 / 120.0;
/// Closing speed threshold (m/s) below which restitution is suppressed so
/// resting bodies settle cleanly without micro-bouncing.
const RESTITUTION_THRESHOLD: f32 = 0.9;
/// Minimum normal alignment required to reuse cached warm-start impulses.
const WARM_NORMAL_COS: f32 = 0.94;
/// Maximum world-space point drift squared for proximity warm-start fallback.
const WARM_PROXIMITY_SQ: f32 = 0.025 * 0.025;
/// Allowed resting penetration slop (meters) ignored by position correction.
const PENETRATION_SLOP: f32 = 0.001;
/// Baumgarte split-impulse fraction resolved per substep.
const SPLIT_IMPULSE_BETA: f32 = 0.35;
/// Cap on split-impulse depenetration speed (m/s) to prevent deep-overlap pops.
const MAX_DEPENETRATION_SPEED: f32 = 4.0;
/// Number of split-impulse position solver iterations per substep.
const POSITION_ITERATIONS: u32 = 4;
/// Effective-mass denominator floor below which a constraint is skipped.
const EFF_MASS_EPSILON: f32 = 1.0e-8;
/// Minimum angular speed squared before quaternion integration is applied.
const ANGULAR_EPSILON_SQ: f32 = 1.0e-10;

/// One sub-shape stored in the body's center-of-mass local frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LocalShape {
	pub shape: ColliderShape,
	pub offset_from_com: Vec3,
	pub local_rot: Quat,
}

/// Static triangle-mesh snapshot referenced by [`SimBody::mesh_index`].
#[derive(Clone)]
pub(crate) struct MeshSnap {
	pub mesh: Arc<TriangleMesh>,
}

/// Bitflags packed into [`SimBody`] to keep body snapshots compact.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BodyFlags(u8);

impl BodyFlags {
	pub(crate) const LOCK_ROTATION: u8 = 1 << 0;
	pub(crate) const IS_SENSOR: u8 = 1 << 1;
	pub(crate) const SLEEPING: u8 = 1 << 2;
	pub(crate) const IS_PLANE: u8 = 1 << 3;
	pub(crate) const HAD_CONTACT: u8 = 1 << 4;

	#[inline]
	pub(crate) const fn has(self, bit: u8) -> bool {
		(self.0 & bit) != 0
	}

	#[inline]
	pub(crate) fn set(&mut self, bit: u8, enabled: bool) {
		if enabled {
			self.0 |= bit;
		} else {
			self.0 &= !bit;
		}
	}
}

/// Simulation body snapshot kept in contiguous memory during a physics tick.
#[derive(Clone, Copy)]
pub(crate) struct SimBody {
	pub entity: Entity,
	pub com_pos: Vec3,
	pub rot: Quat,
	pub local_com: Vec3,
	pub lin_vel: Vec3,
	pub ang_vel: Vec3,
	pub pseudo_lin: Vec3,
	pub pseudo_ang: Vec3,
	pub inv_mass: f32,
	pub local_inv_inertia: Mat3,
	pub world_inv_inertia: Mat3,
	pub restitution: f32,
	pub friction: f32,
	pub gravity_scale: f32,
	pub linear_damping: f32,
	pub angular_damping: f32,
	pub layer: u32,
	pub mask: u32,
	pub flags: BodyFlags,
	pub shape_start: usize,
	pub shape_count: usize,
	pub mesh_index: Option<usize>,
	pub min_extent: f32,
	pub aabb_min: Vec3,
	pub aabb_max: Vec3,
}

impl SimBody {
	#[inline]
	pub(crate) const fn lock_rotation(&self) -> bool {
		self.flags.has(BodyFlags::LOCK_ROTATION)
	}

	#[inline]
	pub(crate) const fn is_sensor(&self) -> bool {
		self.flags.has(BodyFlags::IS_SENSOR)
	}

	#[inline]
	pub(crate) const fn sleeping(&self) -> bool {
		self.flags.has(BodyFlags::SLEEPING)
	}

	#[inline]
	pub(crate) fn set_sleeping(&mut self, sleeping: bool) {
		self.flags.set(BodyFlags::SLEEPING, sleeping);
	}

	#[inline]
	pub(crate) const fn is_plane(&self) -> bool {
		self.flags.has(BodyFlags::IS_PLANE)
	}

	#[inline]
	pub(crate) const fn had_contact(&self) -> bool {
		self.flags.has(BodyFlags::HAD_CONTACT)
	}

	#[inline]
	pub(crate) fn set_had_contact(&mut self, contacted: bool) {
		self.flags.set(BodyFlags::HAD_CONTACT, contacted);
	}

	/// Recomputes world inverse inertia tensor from current rotation.
	#[inline]
	pub(crate) fn refresh_world_inertia(&mut self) {
		if self.lock_rotation() || self.inv_mass == 0.0 {
			self.world_inv_inertia = Mat3::ZERO;
			return;
		}

		let rot_mat = Mat3::from_quat(self.rot);
		self.world_inv_inertia = rot_mat * self.local_inv_inertia * rot_mat.transpose();
	}

	/// World pose of sub-shape `local`.
	#[inline]
	pub(crate) fn posed_part(&self, local: &LocalShape) -> Posed {
		Posed {
			pos: self.com_pos + self.rot * local.offset_from_com,
			rot: (self.rot * local.local_rot).normalize(),
			shape: local.shape,
		}
	}

	/// Recomputes the world AABB across all primitive sub-shapes.
	pub(crate) fn refresh_aabb(&mut self, shapes: &[LocalShape]) {
		if self.shape_count == 0 {
			return;
		}

		let mut lowest = Vec3::INFINITY;
		let mut highest = Vec3::NEG_INFINITY;

		for local in &shapes[self.shape_start..self.shape_start + self.shape_count] {
			let posed = self.posed_part(local);
			let (part_min, part_max) = collider_aabb(posed.pos, posed.rot, posed.shape);
			lowest = lowest.min(part_min);
			highest = highest.max(part_max);
		}

		self.aabb_min = lowest;
		self.aabb_max = highest;
	}

	/// Applies a real velocity impulse at lever arm `arm = point - com_pos`.
	#[inline]
	pub(crate) fn apply_velocity_impulse(&mut self, impulse: Vec3, arm: Vec3) {
		if self.inv_mass <= 0.0 {
			return;
		}

		self.lin_vel += impulse * self.inv_mass;

		if !self.lock_rotation() {
			self.ang_vel += self.world_inv_inertia * arm.cross(impulse);
		}
	}

	/// Applies a split-impulse position pseudo-impulse at lever arm `arm`.
	#[inline]
	pub(crate) fn apply_pseudo_impulse(&mut self, impulse: Vec3, arm: Vec3) {
		if self.inv_mass <= 0.0 {
			return;
		}

		self.pseudo_lin += impulse * self.inv_mass;

		if !self.lock_rotation() {
			self.pseudo_ang += self.world_inv_inertia * arm.cross(impulse);
		}
	}

	/// Advances orientation by angular velocity `omega` over `step_dt`.
	#[inline]
	pub(crate) fn integrate_rotation(&mut self, omega: Vec3, step_dt: f32) {
		if self.lock_rotation() || omega.length_squared() <= ANGULAR_EPSILON_SQ {
			return;
		}

		let delta_q = Quat::from_xyzw(omega.x, omega.y, omega.z, 0.0) * self.rot;
		let half_dt = 0.5 * step_dt;
		self.rot = Quat::from_xyzw(
			self.rot.x + half_dt * delta_q.x,
			self.rot.y + half_dt * delta_q.y,
			self.rot.z + half_dt * delta_q.z,
			self.rot.w + half_dt * delta_q.w,
		)
		.normalize();
	}
}

/// Stable key for persistent warm-starting across substeps and frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ManifoldKey {
	pub entity_a: Entity,
	pub entity_b: Entity,
	pub part_a: u16,
	pub part_b: u16,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CachedPoint {
	pub world_point: Vec3,
	pub normal_impulse: f32,
	pub tangent_u_impulse: f32,
	pub tangent_v_impulse: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CachedManifold {
	pub normal: Vec3,
	pub tangent_u: Vec3,
	pub tangent_v: Vec3,
	pub points: [CachedPoint; MAX_MANIFOLD_POINTS],
	pub count: usize,
}

/// One precomputed contact point inside a [`SolverManifold`].
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SolverContact {
	pub point: Vec3,
	pub arm_a: Vec3,
	pub arm_b: Vec3,
	pub depth: f32,
	pub eff_mass_n: f32,
	pub eff_mass_u: f32,
	pub eff_mass_v: f32,
	pub restitution_bias: f32,
	pub normal_impulse: f32,
	pub tangent_u_impulse: f32,
	pub tangent_v_impulse: f32,
	pub pseudo_impulse: f32,
}

/// Precomputed contact manifold between `idx_a` and `idx_b`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SolverManifold {
	pub key: ManifoldKey,
	pub idx_a: usize,
	pub idx_b: usize,
	pub normal: Vec3,
	pub tangent_u: Vec3,
	pub tangent_v: Vec3,
	pub friction: f32,
	pub min_y: f32,
	pub contacts: [SolverContact; MAX_MANIFOLD_POINTS],
	pub count: usize,
}

/// Builds a [`SolverManifold`] from a raw [`ContactManifold`], looking up any
/// cached warm-start impulses from the previous substep.
pub(crate) fn build_solver_manifold(
	bodies: &[SimBody],
	key: ManifoldKey,
	idx_a: usize,
	idx_b: usize,
	manifold: &ContactManifold,
	sub_dt: f32,
	cache: &FastMap<ManifoldKey, CachedManifold>,
) -> SolverManifold {
	let body_a = &bodies[idx_a];
	let body_b = &bodies[idx_b];
	let (tangent_u, tangent_v) = contact_tangent_basis(manifold.normal);
	let friction = (body_a.friction * body_b.friction).sqrt();
	let restitution = body_a.restitution.max(body_b.restitution);
	let inv_dt = 1.0 / sub_dt.max(1.0e-5);
	let cached = cache
		.get(&key)
		.filter(|entry| entry.normal.dot(manifold.normal) >= WARM_NORMAL_COS);

	let mut contacts = [SolverContact::default(); MAX_MANIFOLD_POINTS];
	let mut min_y = f32::INFINITY;

	for (slot, raw) in manifold.as_slice().iter().enumerate() {
		let arm_a = raw.point - body_a.com_pos;
		let arm_b = raw.point - body_b.com_pos;
		min_y = min_y.min(raw.point.y);
		let rel_normal_vel = point_normal_speed(body_a, body_b, arm_a, arm_b, manifold.normal);
		let velocity_bias = if raw.depth < 0.0 {
			raw.depth * inv_dt
		} else if restitution > 0.0 && rel_normal_vel < -RESTITUTION_THRESHOLD {
			-restitution * rel_normal_vel
		} else {
			0.0
		};
		let mut contact = SolverContact {
			point: raw.point,
			arm_a,
			arm_b,
			depth: raw.depth,
			eff_mass_n: effective_mass(body_a, body_b, arm_a, arm_b, manifold.normal),
			eff_mass_u: effective_mass(body_a, body_b, arm_a, arm_b, tangent_u),
			eff_mass_v: effective_mass(body_a, body_b, arm_a, arm_b, tangent_v),
			restitution_bias: velocity_bias,
			..SolverContact::default()
		};

		if raw.depth >= -WARM_MAX_GAP
			&& rel_normal_vel <= WARM_SEPARATING_SPEED
			&& let Some(prev) = cached
		{
			apply_warm_cache(prev, tangent_u, tangent_v, &mut contact);
		}

		contacts[slot] = contact;
	}

	SolverManifold {
		key,
		idx_a,
		idx_b,
		normal: manifold.normal,
		tangent_u,
		tangent_v,
		friction,
		min_y,
		contacts,
		count: manifold.count,
	}
}

#[inline]
fn point_normal_speed(
	body_a: &SimBody,
	body_b: &SimBody,
	arm_a: Vec3,
	arm_b: Vec3,
	normal: Vec3,
) -> f32 {
	let vel_a = body_a.lin_vel + body_a.ang_vel.cross(arm_a);
	let vel_b = body_b.lin_vel + body_b.ang_vel.cross(arm_b);
	(vel_b - vel_a).dot(normal)
}

#[inline]
fn effective_mass(body_a: &SimBody, body_b: &SimBody, arm_a: Vec3, arm_b: Vec3, axis: Vec3) -> f32 {
	let cross_a = arm_a.cross(axis);
	let cross_b = arm_b.cross(axis);
	let ang_a = if body_a.lock_rotation() {
		0.0
	} else {
		cross_a.dot(body_a.world_inv_inertia * cross_a)
	};
	let ang_b = if body_b.lock_rotation() {
		0.0
	} else {
		cross_b.dot(body_b.world_inv_inertia * cross_b)
	};
	let denom = body_a.inv_mass + body_b.inv_mass + ang_a + ang_b;

	if denom > EFF_MASS_EPSILON {
		1.0 / denom
	} else {
		0.0
	}
}

fn apply_warm_cache(
	prev: &CachedManifold,
	tangent_u: Vec3,
	tangent_v: Vec3,
	contact: &mut SolverContact,
) {
	let prev_slice = &prev.points[..prev.count];
	let mut best_dist_sq = WARM_PROXIMITY_SQ;
	let mut matched: Option<&CachedPoint> = None;

	for pt in prev_slice {
		let dist_sq = pt.world_point.distance_squared(contact.point);

		if dist_sq < best_dist_sq {
			best_dist_sq = dist_sq;
			matched = Some(pt);
		}
	}

	let Some(old) = matched else {
		return;
	};

	contact.normal_impulse = old.normal_impulse * WARM_START_SCALE;
	let world_tangent =
		prev.tangent_u * old.tangent_u_impulse + prev.tangent_v * old.tangent_v_impulse;
	contact.tangent_u_impulse = world_tangent.dot(tangent_u) * WARM_START_SCALE;
	contact.tangent_v_impulse = world_tangent.dot(tangent_v) * WARM_START_SCALE;
}

/// Solves velocity and split-impulse position constraints for all active
/// manifolds in deterministic bottom-to-top order, updating `cache` for warm
/// starting the next substep.
pub(crate) fn solve_manifolds(
	bodies: &mut [SimBody],
	manifolds: &mut [SolverManifold],
	cache: &mut FastMap<ManifoldKey, CachedManifold>,
	velocity_iterations: u32,
	sub_dt: f32,
) {
	// Deterministic bottom-to-top order lets stack support propagate upward cleanly.
	manifolds.sort_by(|left, right| {
		left.min_y
			.total_cmp(&right.min_y)
			.then_with(|| left.key.cmp(&right.key))
	});

	for manifold in manifolds.iter() {
		warm_start_manifold(bodies, manifold);
	}

	for _ in 0..velocity_iterations {
		for manifold in manifolds.iter_mut() {
			solve_manifold_velocity(bodies, manifold);
		}
	}

	for _ in 0..POSITION_ITERATIONS {
		for manifold in manifolds.iter_mut() {
			solve_manifold_position(bodies, manifold, sub_dt);
		}
	}

	store_warm_cache(manifolds, cache);
}

fn warm_start_manifold(bodies: &mut [SimBody], manifold: &SolverManifold) {
	for contact in &manifold.contacts[..manifold.count] {
		let impulse = manifold.normal * contact.normal_impulse
			+ manifold.tangent_u * contact.tangent_u_impulse
			+ manifold.tangent_v * contact.tangent_v_impulse;

		if impulse.length_squared() <= 0.0 {
			continue;
		}

		bodies[manifold.idx_a].apply_velocity_impulse(-impulse, contact.arm_a);
		bodies[manifold.idx_b].apply_velocity_impulse(impulse, contact.arm_b);
	}
}

fn solve_manifold_velocity(bodies: &mut [SimBody], manifold: &mut SolverManifold) {
	let idx_a = manifold.idx_a;
	let idx_b = manifold.idx_b;
	let normal = manifold.normal;
	let tangent_u = manifold.tangent_u;
	let tangent_v = manifold.tangent_v;
	let friction = manifold.friction;

	for contact in &mut manifold.contacts[..manifold.count] {
		let rel_vel = relative_point_velocity(&bodies[idx_a], &bodies[idx_b], contact);
		let delta_n = (-rel_vel.dot(normal) + contact.restitution_bias) * contact.eff_mass_n;
		let next_n = (contact.normal_impulse + delta_n).max(0.0);
		let applied_n = next_n - contact.normal_impulse;
		contact.normal_impulse = next_n;

		if applied_n != 0.0 {
			let imp_n = normal * applied_n;
			bodies[idx_a].apply_velocity_impulse(-imp_n, contact.arm_a);
			bodies[idx_b].apply_velocity_impulse(imp_n, contact.arm_b);
		}

		solve_contact_friction(
			bodies, idx_a, idx_b, tangent_u, tangent_v, friction, contact,
		);
	}
}

fn solve_contact_friction(
	bodies: &mut [SimBody],
	idx_a: usize,
	idx_b: usize,
	tangent_u: Vec3,
	tangent_v: Vec3,
	friction: f32,
	contact: &mut SolverContact,
) {
	let max_friction = friction * contact.normal_impulse;

	if max_friction <= 0.0 {
		return;
	}

	let rel_vel = relative_point_velocity(&bodies[idx_a], &bodies[idx_b], contact);
	let mut next_u = contact.tangent_u_impulse - rel_vel.dot(tangent_u) * contact.eff_mass_u;
	let mut next_v = contact.tangent_v_impulse - rel_vel.dot(tangent_v) * contact.eff_mass_v;
	let mag_sq = next_u * next_u + next_v * next_v;

	if mag_sq > max_friction * max_friction {
		let scale = max_friction / mag_sq.sqrt();
		next_u *= scale;
		next_v *= scale;
	}

	let applied_u = next_u - contact.tangent_u_impulse;
	let applied_v = next_v - contact.tangent_v_impulse;
	contact.tangent_u_impulse = next_u;
	contact.tangent_v_impulse = next_v;

	let imp_t = tangent_u * applied_u + tangent_v * applied_v;
	bodies[idx_a].apply_velocity_impulse(-imp_t, contact.arm_a);
	bodies[idx_b].apply_velocity_impulse(imp_t, contact.arm_b);
}

#[inline]
fn relative_point_velocity(body_a: &SimBody, body_b: &SimBody, contact: &SolverContact) -> Vec3 {
	let vel_a = body_a.lin_vel + body_a.ang_vel.cross(contact.arm_a);
	let vel_b = body_b.lin_vel + body_b.ang_vel.cross(contact.arm_b);
	vel_b - vel_a
}

fn solve_manifold_position(bodies: &mut [SimBody], manifold: &mut SolverManifold, sub_dt: f32) {
	let idx_a = manifold.idx_a;
	let idx_b = manifold.idx_b;
	let normal = manifold.normal;
	let inv_dt = 1.0 / sub_dt.max(1.0e-5);

	for contact in &mut manifold.contacts[..manifold.count] {
		let excess = (contact.depth - PENETRATION_SLOP).max(0.0);

		if excess <= 0.0 {
			continue;
		}

		let target = (SPLIT_IMPULSE_BETA * inv_dt * excess).min(MAX_DEPENETRATION_SPEED);
		let body_a = &bodies[idx_a];
		let body_b = &bodies[idx_b];
		let rel_pseudo = (body_b.pseudo_lin + body_b.pseudo_ang.cross(contact.arm_b))
			- (body_a.pseudo_lin + body_a.pseudo_ang.cross(contact.arm_a));
		let delta_p = (target - rel_pseudo.dot(normal)) * contact.eff_mass_n;
		let next_p = (contact.pseudo_impulse + delta_p).max(0.0);
		let applied = next_p - contact.pseudo_impulse;
		contact.pseudo_impulse = next_p;

		if applied != 0.0 {
			let imp = normal * applied;
			bodies[idx_a].apply_pseudo_impulse(-imp, contact.arm_a);
			bodies[idx_b].apply_pseudo_impulse(imp, contact.arm_b);
		}
	}
}

fn store_warm_cache(
	manifolds: &[SolverManifold],
	cache: &mut FastMap<ManifoldKey, CachedManifold>,
) {
	cache.clear();

	for manifold in manifolds {
		let mut points = [CachedPoint::default(); MAX_MANIFOLD_POINTS];

		for (slot, contact) in manifold.contacts[..manifold.count].iter().enumerate() {
			points[slot] = CachedPoint {
				world_point: contact.point,
				normal_impulse: contact.normal_impulse,
				tangent_u_impulse: contact.tangent_u_impulse,
				tangent_v_impulse: contact.tangent_v_impulse,
			};
		}

		cache.insert(
			manifold.key,
			CachedManifold {
				normal: manifold.normal,
				tangent_u: manifold.tangent_u,
				tangent_v: manifold.tangent_v,
				points,
				count: manifold.count,
			},
		);
	}
}

/// Resolves an instantaneous CCD impact between `idx_a` (obstacle) and `idx_b`
/// (moving body) across all simultaneously touching manifolds (`normal` from A
/// toward B), so multi-legged compound bodies land evenly without bogus torque.
pub(crate) fn resolve_ccd_impacts(
	bodies: &mut [SimBody],
	idx_a: usize,
	idx_b: usize,
	manifolds: &[ContactManifold],
) {
	if manifolds.is_empty() {
		return;
	}

	let empty_cache = FastMap::default();
	let count = manifolds.len().min(MAX_CCD_MANIFOLDS);
	let mut solver_manifolds = [SolverManifold {
		key: ManifoldKey {
			entity_a: bodies[idx_a].entity,
			entity_b: bodies[idx_b].entity,
			part_a: 0,
			part_b: 0,
		},
		idx_a,
		idx_b,
		normal: Vec3::Y,
		tangent_u: Vec3::X,
		tangent_v: Vec3::Z,
		friction: 0.0,
		min_y: 0.0,
		contacts: [SolverContact::default(); MAX_MANIFOLD_POINTS],
		count: 0,
	}; MAX_CCD_MANIFOLDS];

	for (slot, manifold) in manifolds.iter().take(count).enumerate() {
		let key = ManifoldKey {
			entity_a: bodies[idx_a].entity,
			entity_b: bodies[idx_b].entity,
			part_a: 0,
			part_b: slot as u16,
		};
		solver_manifolds[slot] = build_solver_manifold(
			bodies,
			key,
			idx_a,
			idx_b,
			manifold,
			CCD_FALLBACK_DT,
			&empty_cache,
		);
	}

	for _ in 0..8 {
		for solver_manifold in &mut solver_manifolds[..count] {
			solve_manifold_velocity(bodies, solver_manifold);
		}
	}
}
