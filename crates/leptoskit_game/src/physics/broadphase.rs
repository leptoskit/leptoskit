//! Body collection, spatial-hash broadphase, unbounded collider pairing, and
//! narrowphase manifold dispatch for [`step_physics`](super::step_physics).

use std::sync::Arc;

use glam::Mat3;
use glam::Quat;
use glam::Vec3;

use super::geometry::aabb_overlaps;
use super::manifold::SPECULATIVE_MARGIN;
use super::manifold::collide_shapes_with_margin;
use super::mesh_contact::collide_mesh_shape;
use super::sleep::PhysicsState;
use super::solver::BodyFlags;
use super::solver::LocalShape;
use super::solver::ManifoldKey;
use super::solver::MeshSnap;
use super::solver::SimBody;
use super::solver::build_solver_manifold;
use super::types::Collider;
use super::types::ColliderShape;
use super::types::CollisionEvent;
use super::types::CompoundCollider;
use super::types::MIN_BODY_MASS;
use super::types::MIN_SHAPE_EXTENT;
use super::types::RigidBody;
use super::types::collider_aabb;
use super::types::compound_aabb;
use super::types::compound_center_of_mass;
use super::types::compound_inertia_tensor;
use super::types::invert_inertia_tensor;
use super::types::shape_inertia_tensor;
use super::types::shape_min_extent;
use crate::ecs::Entity;
use crate::hierarchy::Transform3d;
use crate::triangle_mesh::MeshCollider;
use crate::world::World;

/// Maximum broadphase cells per axis before a collider is routed to the
/// unbounded large-collider list instead of the spatial hash grid.
const MAX_GRID_SPAN: i32 = 6;
/// Spatial-hash coordinate clamp to prevent integer overflow for extreme worlds.
const MAX_GRID_COORD: i32 = 10_000;

/// Populates contiguous simulation snapshots for all colliders in `world`.
pub(super) fn collect_simulation_bodies(world: &World, state: &mut PhysicsState) {
	state.bodies.clear();
	state.shapes.clear();
	state.meshes.clear();
	state.planes.clear();
	state.mesh_bodies.clear();

	collect_primitive_colliders(world, state);
	collect_compound_colliders(world, state);
	collect_mesh_colliders(world, state);
}

/// Builds snapshots for all entities carrying a single primitive [`Collider`].
fn collect_primitive_colliders(world: &World, state: &mut PhysicsState) {
	world.for_each_read::<(Entity, &Transform3d, &Collider)>(|(entity, transform, collider)| {
		let rigid_body = world
			.get_component::<RigidBody>(entity)
			.copied()
			.unwrap_or_else(RigidBody::static_body);
		let rotation = transform.rotation.normalize();
		let com_pos = transform.translation + rotation * collider.offset;
		let inv_mass = rigid_body.inv_mass();
		let local_inv_inertia = primitive_inv_inertia(&rigid_body, collider.shape, inv_mass);
		let sleeping = is_persisted_asleep(state, entity, inv_mass);

		let shape_start = state.shapes.len();
		state.shapes.push(LocalShape {
			shape: collider.shape,
			offset_from_com: Vec3::ZERO,
			local_rot: Quat::IDENTITY,
		});

		let (aabb_min, aabb_max) = collider_aabb(com_pos, rotation, collider.shape);
		let is_plane = matches!(collider.shape, ColliderShape::Plane { .. });
		let body_idx = state.bodies.len();

		if is_plane {
			state.planes.push(body_idx);
		}

		let mut sim_body = build_sim_body(
			entity,
			com_pos,
			rotation,
			collider.offset,
			&rigid_body,
			local_inv_inertia,
			sleeping,
			collider.is_sensor,
			collider.layer,
			collider.mask,
			is_plane,
			shape_start,
			1,
			shape_min_extent(collider.shape),
			(aabb_min, aabb_max),
		);
		sim_body.refresh_world_inertia();
		state.bodies.push(sim_body);
	});
}

/// Builds snapshots for all entities carrying a [`CompoundCollider`].
fn collect_compound_colliders(world: &World, state: &mut PhysicsState) {
	world.for_each_read::<(Entity, &Transform3d, &CompoundCollider)>(
		|(entity, transform, compound)| {
			if compound.parts.is_empty() {
				return;
			}

			let rigid_body = world
				.get_component::<RigidBody>(entity)
				.copied()
				.unwrap_or_else(RigidBody::static_body);
			let rotation = transform.rotation.normalize();
			let local_com = compound_center_of_mass(&compound.parts);
			let com_pos = transform.translation + rotation * local_com;
			let inv_mass = rigid_body.inv_mass();
			let local_inv_inertia =
				compound_inv_inertia(&rigid_body, compound, local_com, inv_mass);
			let sleeping = is_persisted_asleep(state, entity, inv_mass);

			let (shape_start, min_extent) = push_compound_parts(state, compound, local_com);
			let aabb = compound_aabb(transform.translation, rotation, &compound.parts);
			let mut sim_body = build_sim_body(
				entity,
				com_pos,
				rotation,
				local_com,
				&rigid_body,
				local_inv_inertia,
				sleeping,
				compound.is_sensor,
				compound.layer,
				compound.mask,
				false,
				shape_start,
				compound.parts.len(),
				min_extent,
				aabb,
			);
			sim_body.refresh_world_inertia();
			state.bodies.push(sim_body);
		},
	);
}

fn push_compound_parts(
	state: &mut PhysicsState,
	compound: &CompoundCollider,
	local_com: Vec3,
) -> (usize, f32) {
	let shape_start = state.shapes.len();
	let mut min_extent = f32::INFINITY;

	for part in compound.parts.iter() {
		min_extent = min_extent.min(shape_min_extent(part.shape));
		state.shapes.push(LocalShape {
			shape: part.shape,
			offset_from_com: part.offset - local_com,
			local_rot: part.rotation.normalize(),
		});
	}

	(shape_start, min_extent.max(MIN_SHAPE_EXTENT))
}

fn primitive_inv_inertia(rigid_body: &RigidBody, shape: ColliderShape, inv_mass: f32) -> Mat3 {
	if rigid_body.lock_rotation || inv_mass == 0.0 {
		return Mat3::ZERO;
	}

	invert_inertia_tensor(shape_inertia_tensor(shape, rigid_body.mass))
}

fn compound_inv_inertia(
	rigid_body: &RigidBody,
	compound: &CompoundCollider,
	local_com: Vec3,
	inv_mass: f32,
) -> Mat3 {
	if rigid_body.lock_rotation || inv_mass == 0.0 {
		return Mat3::ZERO;
	}

	let mass = rigid_body.mass.max(MIN_BODY_MASS);
	invert_inertia_tensor(compound_inertia_tensor(&compound.parts, mass, local_com))
}

fn is_persisted_asleep(state: &PhysicsState, entity: Entity, inv_mass: f32) -> bool {
	inv_mass > 0.0
		&& state
			.persistent
			.get(&entity)
			.is_some_and(|entry| entry.sleeping)
}

#[allow(clippy::too_many_arguments)]
fn build_sim_body(
	entity: Entity,
	com_pos: Vec3,
	rot: Quat,
	local_com: Vec3,
	rigid_body: &RigidBody,
	local_inv_inertia: Mat3,
	sleeping: bool,
	is_sensor: bool,
	layer: u32,
	mask: u32,
	is_plane: bool,
	shape_start: usize,
	shape_count: usize,
	min_extent: f32,
	aabb: (Vec3, Vec3),
) -> SimBody {
	let inv_mass = rigid_body.inv_mass();
	let mut flags = BodyFlags::default();
	flags.set(
		BodyFlags::LOCK_ROTATION,
		rigid_body.lock_rotation || inv_mass == 0.0,
	);
	flags.set(BodyFlags::IS_SENSOR, is_sensor);
	flags.set(BodyFlags::SLEEPING, sleeping);
	flags.set(BodyFlags::IS_PLANE, is_plane);

	SimBody {
		entity,
		com_pos,
		rot,
		local_com,
		lin_vel: rigid_body.linear_velocity,
		ang_vel: rigid_body.angular_velocity,
		pseudo_lin: Vec3::ZERO,
		pseudo_ang: Vec3::ZERO,
		inv_mass,
		local_inv_inertia,
		world_inv_inertia: Mat3::ZERO,
		restitution: rigid_body.restitution.clamp(0.0, 1.0),
		friction: rigid_body.friction.max(0.0),
		gravity_scale: rigid_body.gravity_scale,
		linear_damping: rigid_body.linear_damping,
		angular_damping: rigid_body.angular_damping,
		layer,
		mask,
		flags,
		shape_start,
		shape_count,
		mesh_index: None,
		min_extent,
		aabb_min: aabb.0,
		aabb_max: aabb.1,
	}
}

/// Builds static snapshots for all [`MeshCollider`] entities in `world`.
fn collect_mesh_colliders(world: &World, state: &mut PhysicsState) {
	world.for_each_read::<(Entity, &Transform3d, &MeshCollider)>(
		|(entity, transform, mesh_collider)| {
			let rigid_body = world
				.get_component::<RigidBody>(entity)
				.copied()
				.unwrap_or_else(RigidBody::static_body);
			let rotation = transform.rotation.normalize();
			let [low, high] = mesh_collider.mesh.corners();
			let half_extents = (high - low) * 0.5;
			let center = transform.translation + rotation * low.midpoint(high);
			let (aabb_min, aabb_max) =
				collider_aabb(center, rotation, ColliderShape::Box { half_extents });
			let mesh_idx = state.meshes.len();
			state.meshes.push(MeshSnap {
				mesh: Arc::clone(&mesh_collider.mesh),
			});

			let body_idx = state.bodies.len();
			state.mesh_bodies.push(body_idx);

			let mut sim_body = build_sim_body(
				entity,
				transform.translation,
				rotation,
				Vec3::ZERO,
				&RigidBody {
					kind: super::types::BodyKind::Static,
					restitution: rigid_body.restitution,
					friction: rigid_body.friction,
					..RigidBody::static_body()
				},
				Mat3::ZERO,
				false,
				false,
				mesh_collider.layer,
				u32::MAX,
				false,
				0,
				0,
				half_extents.min_element().max(MIN_SHAPE_EXTENT),
				(aabb_min, aabb_max),
			);
			sim_body.mesh_index = Some(mesh_idx);
			state.bodies.push(sim_body);
		},
	);
}

/// Populates deduplicated, canonically ordered broadphase candidate pairs into
/// `state.pairs` using a spatial hash grid plus unbounded lists for planes,
/// oversized boxes, and triangle meshes.
pub(super) fn collect_broadphase_pairs(state: &mut PhysicsState, cell_inv: f32) {
	for cell in state.grid.values_mut() {
		cell.clear();
	}

	state.pairs.clear();
	state.large_bodies.clear();

	for idx in 0..state.bodies.len() {
		let body = &state.bodies[idx];

		if body.is_plane() || body.mesh_index.is_some() {
			continue;
		}

		insert_body_into_grid(state, idx, cell_inv);
	}

	emit_grid_pairs(state);
	emit_large_body_pairs(state);
	emit_plane_pairs(state);
	emit_mesh_pairs(state);
	state.pairs.sort_unstable();
	state.pairs.dedup();
}

/// Inserts a bounded body into overlapping hash cells, or into `large_bodies`
/// when its footprint spans more than [`MAX_GRID_SPAN`] cells on any axis.
fn insert_body_into_grid(state: &mut PhysicsState, body_idx: usize, cell_inv: f32) {
	let body = &state.bodies[body_idx];
	let min_cell = (body.aabb_min * cell_inv).floor();
	let max_cell = (body.aabb_max * cell_inv).floor();
	let min_x = (min_cell.x as i32).clamp(-MAX_GRID_COORD, MAX_GRID_COORD);
	let min_y = (min_cell.y as i32).clamp(-MAX_GRID_COORD, MAX_GRID_COORD);
	let min_z = (min_cell.z as i32).clamp(-MAX_GRID_COORD, MAX_GRID_COORD);
	let max_x = (max_cell.x as i32).clamp(min_x, MAX_GRID_COORD);
	let max_y = (max_cell.y as i32).clamp(min_y, MAX_GRID_COORD);
	let max_z = (max_cell.z as i32).clamp(min_z, MAX_GRID_COORD);

	if max_x - min_x > MAX_GRID_SPAN
		|| max_y - min_y > MAX_GRID_SPAN
		|| max_z - min_z > MAX_GRID_SPAN
	{
		state.large_bodies.push(body_idx);
		return;
	}

	for cell_x in min_x..=max_x {
		for cell_y in min_y..=max_y {
			for cell_z in min_z..=max_z {
				state
					.grid
					.entry((cell_x, cell_y, cell_z))
					.or_default()
					.push(body_idx);
			}
		}
	}
}

/// Emits active candidate pairs sharing at least one spatial-hash cell.
fn emit_grid_pairs(state: &mut PhysicsState) {
	for cell in state.grid.values() {
		let count = cell.len();

		for first in 0..count {
			for second in (first + 1)..count {
				let idx_a = cell[first].min(cell[second]);
				let idx_b = cell[first].max(cell[second]);

				if pair_needs_narrowphase(&state.bodies[idx_a], &state.bodies[idx_b]) {
					state.pairs.push((idx_a, idx_b));
				}
			}
		}
	}
}

/// Pairs oversized static/dynamic colliders against all other primitive bodies.
fn emit_large_body_pairs(state: &mut PhysicsState) {
	let body_count = state.bodies.len();
	let large_count = state.large_bodies.len();

	for slot in 0..large_count {
		let large_idx = state.large_bodies[slot];

		for other_idx in 0..body_count {
			if other_idx == large_idx || state.bodies[other_idx].mesh_index.is_some() {
				continue;
			}

			let idx_a = large_idx.min(other_idx);
			let idx_b = large_idx.max(other_idx);

			if pair_needs_narrowphase(&state.bodies[idx_a], &state.bodies[idx_b]) {
				state.pairs.push((idx_a, idx_b));
			}
		}
	}
}

/// Pairs infinite planes with every awake dynamic body.
fn emit_plane_pairs(state: &mut PhysicsState) {
	let body_count = state.bodies.len();

	for &plane_idx in &state.planes {
		for other_idx in 0..body_count {
			let other = &state.bodies[other_idx];

			if other.inv_mass > 0.0 && !other.sleeping() && !other.is_plane() {
				state
					.pairs
					.push((plane_idx.min(other_idx), plane_idx.max(other_idx)));
			}
		}
	}
}

/// Pairs triangle-mesh colliders with every awake dynamic body whose AABB
/// overlaps the mesh bounds.
fn emit_mesh_pairs(state: &mut PhysicsState) {
	let body_count = state.bodies.len();
	let pad = Vec3::splat(SPECULATIVE_MARGIN);

	for &mesh_idx in &state.mesh_bodies {
		let mesh_body = &state.bodies[mesh_idx];

		for other_idx in 0..body_count {
			let other = &state.bodies[other_idx];
			let eligible = other.inv_mass > 0.0
				&& !other.sleeping()
				&& !other.is_plane()
				&& other.mesh_index.is_none()
				&& Collider::layers_interact(
					mesh_body.layer,
					mesh_body.mask,
					other.layer,
					other.mask,
				);

			if eligible
				&& aabb_overlaps(
					mesh_body.aabb_min - pad,
					mesh_body.aabb_max + pad,
					other.aabb_min,
					other.aabb_max,
				) {
				state.pairs.push((mesh_idx, other_idx));
			}
		}
	}
}

/// Filters a candidate pair by entity identity, sleep/static status, collision
/// masks, and expanded AABB overlap.
#[inline]
fn pair_needs_narrowphase(body_a: &SimBody, body_b: &SimBody) -> bool {
	if body_a.entity == body_b.entity || (body_a.inv_mass == 0.0 && body_b.inv_mass == 0.0) {
		return false;
	}

	if inactive_pair_can_skip(body_a, body_b) {
		return false;
	}

	if !Collider::layers_interact(body_a.layer, body_a.mask, body_b.layer, body_b.mask) {
		return false;
	}

	let pad = Vec3::splat(SPECULATIVE_MARGIN);
	body_a.is_plane()
		|| body_b.is_plane()
		|| aabb_overlaps(
			body_a.aabb_min - pad,
			body_a.aabb_max + pad,
			body_b.aabb_min,
			body_b.aabb_max,
		)
}

#[inline]
fn inactive_pair_can_skip(body_a: &SimBody, body_b: &SimBody) -> bool {
	let a_inactive = body_a.inv_mass == 0.0 || body_a.sleeping();
	let b_inactive = body_b.inv_mass == 0.0 || body_b.sleeping();

	if !a_inactive || !b_inactive {
		return false;
	}

	let a_moving_kinematic = body_a.inv_mass == 0.0 && body_a.lin_vel.length_squared() > 0.0;
	let b_moving_kinematic = body_b.inv_mass == 0.0 && body_b.lin_vel.length_squared() > 0.0;
	!a_moving_kinematic && !b_moving_kinematic
}

/// Runs narrowphase collision detection on all broadphase pairs, populating
/// `state.manifolds` and appending first-substep [`CollisionEvent`]s.
pub(super) fn generate_narrowphase_manifolds(
	state: &mut PhysicsState,
	sub_dt: f32,
	emit_events: bool,
) {
	state.manifolds.clear();
	let pair_count = state.pairs.len();

	for pair_idx in 0..pair_count {
		let (idx_a, idx_b) = state.pairs[pair_idx];
		let is_sensor = state.bodies[idx_a].is_sensor() || state.bodies[idx_b].is_sensor();

		if let Some(mesh_idx) = state.bodies[idx_a].mesh_index {
			collide_mesh_pair(
				state,
				idx_a,
				mesh_idx,
				idx_b,
				sub_dt,
				is_sensor,
				emit_events,
			);
			continue;
		}

		collide_primitive_pair(state, idx_a, idx_b, sub_dt, is_sensor, emit_events);
	}
}

/// Generates world-space contact manifolds for one `(MeshCollider, Dynamic)` pair.
fn collide_mesh_pair(
	state: &mut PhysicsState,
	mesh_body_idx: usize,
	mesh_idx: usize,
	dyn_idx: usize,
	sub_dt: f32,
	is_sensor: bool,
	emit_events: bool,
) {
	let mesh_body = state.bodies[mesh_body_idx];
	let dyn_body = state.bodies[dyn_idx];
	let mut reported = false;

	for local_idx in 0..dyn_body.shape_count {
		let posed = dyn_body.posed_part(&state.shapes[dyn_body.shape_start + local_idx]);
		state.mesh_buf.clear();
		collide_mesh_shape(
			&state.meshes[mesh_idx].mesh,
			mesh_body.com_pos,
			mesh_body.rot,
			&posed,
			SPECULATIVE_MARGIN,
			&mut state.mesh_buf,
		);

		for cluster_idx in 0..state.mesh_buf.len() {
			let manifold = state.mesh_buf[cluster_idx];
			let deepest = manifold.deepest();

			if emit_events && !reported && deepest.depth > 0.0 {
				state.events.push(CollisionEvent {
					entity_a: mesh_body.entity,
					entity_b: dyn_body.entity,
					point: deepest.point,
					normal: manifold.normal,
					penetration: deepest.depth,
					is_sensor,
				});
				reported = true;
			}

			if is_sensor {
				continue;
			}

			state.bodies[dyn_idx].set_had_contact(true);
			let key = ManifoldKey {
				entity_a: mesh_body.entity,
				entity_b: dyn_body.entity,
				part_a: cluster_idx as u16,
				part_b: local_idx as u16,
			};
			let solver_manifold = build_solver_manifold(
				&state.bodies,
				key,
				mesh_body_idx,
				dyn_idx,
				&manifold,
				sub_dt,
				&state.warm_cache,
			);
			state.manifolds.push(solver_manifold);
		}
	}
}

/// Generates contact manifolds across all primitive/compound sub-shape pairs.
fn collide_primitive_pair(
	state: &mut PhysicsState,
	idx_a: usize,
	idx_b: usize,
	sub_dt: f32,
	is_sensor: bool,
	emit_events: bool,
) {
	let body_a = state.bodies[idx_a];
	let body_b = state.bodies[idx_b];
	let margin = if is_sensor { 0.0 } else { SPECULATIVE_MARGIN };
	let mut reported = false;

	for part_a in 0..body_a.shape_count {
		let posed_a = body_a.posed_part(&state.shapes[body_a.shape_start + part_a]);

		for part_b in 0..body_b.shape_count {
			let posed_b = body_b.posed_part(&state.shapes[body_b.shape_start + part_b]);

			let Some(manifold) = collide_shapes_with_margin(&posed_a, &posed_b, margin) else {
				continue;
			};

			let deepest = manifold.deepest();

			if emit_events && !reported && deepest.depth > 0.0 {
				state.events.push(CollisionEvent {
					entity_a: body_a.entity,
					entity_b: body_b.entity,
					point: deepest.point,
					normal: manifold.normal,
					penetration: deepest.depth,
					is_sensor,
				});
				reported = true;
			}

			if is_sensor {
				continue;
			}

			wake_pair_if_touched(&mut state.bodies, idx_a, idx_b, deepest.depth);
			let key = ManifoldKey {
				entity_a: body_a.entity,
				entity_b: body_b.entity,
				part_a: part_a as u16,
				part_b: part_b as u16,
			};
			let solver_manifold = build_solver_manifold(
				&state.bodies,
				key,
				idx_a,
				idx_b,
				&manifold,
				sub_dt,
				&state.warm_cache,
			);
			state.manifolds.push(solver_manifold);
		}
	}
}

fn wake_pair_if_touched(bodies: &mut [SimBody], idx_a: usize, idx_b: usize, deepest_depth: f32) {
	bodies[idx_a].set_had_contact(true);
	bodies[idx_b].set_had_contact(true);

	if deepest_depth <= 0.0 {
		return;
	}

	if bodies[idx_a].inv_mass > 0.0 && bodies[idx_a].sleeping() {
		bodies[idx_a].set_sleeping(false);
	}

	if bodies[idx_b].inv_mass > 0.0 && bodies[idx_b].sleeping() {
		bodies[idx_b].set_sleeping(false);
	}
}
