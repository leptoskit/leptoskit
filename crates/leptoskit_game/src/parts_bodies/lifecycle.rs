//! Runtime lifecycle for fractured piece bodies: TAA history snapshotting,
//! sleep-to-still promotion, re-waking (explicit and collision-triggered),
//! cleanup, and zero-waste multi-part scene posing.

use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::NodeId;
use leptoskit_3d::PartPose;

use super::DynamicPieceCollider;
use super::FractureGroup;
use super::FractureState;
use super::GroupRenderMode;
use super::MultiPartNodeState;
use super::PartBody;
use super::PartBodyState;
use super::PartSettledEvent;
use super::PartWokenEvent;
use super::PreviousTransform;
use super::SleepPolicy;
use super::bounds::mat4_to_part_pose;
use super::bounds::resolve_world_matrix;
use super::bounds::sanitize_vec3;
use crate::ecs::Entity;
use crate::ecs::hash::FastMap;
use crate::hierarchy::GlobalTransform;
use crate::hierarchy::Parent;
use crate::hierarchy::Transform3d;
use crate::interpolate::Interpolation;
use crate::interpolate::Placement;
use crate::physics::BodyKind;
use crate::physics::Collider;
use crate::physics::CollisionEvent;
use crate::physics::CompoundCollider;
use crate::physics::RigidBody;
use crate::physics::apply_impulse_at_point;
use crate::physics::body_center_of_mass;
use crate::physics::is_body_sleeping;
use crate::physics::wake_body;
use crate::scene_sync::SceneSync;
use crate::triangle_mesh::MeshCollider;
use crate::world::World;

/// Determinant threshold below which a parent world matrix is treated as
/// singular during pose inversion.
const MIN_INVERSE_DET: f32 = 1.0e-12;
/// Minimum impulse magnitude squared required to apply a collision wake kick.
const MIN_IMPULSE_SQ: f32 = 1.0e-10;
/// Minimum mass floor used when computing reduced impact mass.
const MIN_IMPACT_MASS: f32 = 1.0e-3;
/// Hidden part scale used when a detached piece entity was despawned.
const HIDDEN_PART_POSE: PartPose = PartPose {
	translation: Vec3::ZERO,
	rotation: Quat::IDENTITY,
	scale: Vec3::ZERO,
};

/// Cached pre-step rigid-body velocities recorded right before `physics_step`
/// so collision-triggered waking measures exact pre-impact closing speed even
/// after the solver bounces or stops the striker against a static still piece.
#[derive(Debug, Default)]
struct PreStepVelocities(FastMap<Entity, (Vec3, Vec3)>);

/// Records velocities of active dynamic/kinematic bodies before `physics_step`
/// whenever at least one still piece has `wake_on_impact` enabled.
pub(crate) fn capture_pre_step_velocities(world: &mut World) {
	if !has_any_wakeable_still_part(world) {
		if let Some(cache) = world.get_mut::<PreStepVelocities>() {
			cache.0.clear();
		}

		return;
	}

	let mut recorded: Vec<(Entity, Vec3, Vec3)> = Vec::new();
	world.for_each_read::<(Entity, &RigidBody)>(|(entity, body)| {
		if body.kind != BodyKind::Static && !is_body_sleeping(world, entity) {
			recorded.push((
				entity,
				sanitize_vec3(body.linear_velocity),
				sanitize_vec3(body.angular_velocity),
			));
		}
	});

	let cache = world.get_or_insert_default::<PreStepVelocities>();
	cache.0.clear();

	for (entity, lin, ang) in recorded {
		cache.0.insert(entity, (lin, ang));
	}
}

fn has_any_wakeable_still_part(world: &World) -> bool {
	let mut found = false;
	world.for_each_read::<&PartBody>(|part| {
		if part.state == PartBodyState::Still && part.wake_on_impact {
			found = true;
		}
	});

	found
}

/// Snapshots every entity's current world matrix into its [`PreviousTransform`]
/// component before the next simulation step moves bodies.
pub fn snapshot_previous_transforms(world: &mut World) {
	let mut updates: Vec<(Entity, Mat4)> = Vec::new();
	world.for_each_read::<(Entity, &PreviousTransform)>(|(entity, _)| {
		if let Some(matrix) = resolve_world_matrix(world, entity) {
			updates.push((entity, matrix));
		}
	});

	for (entity, matrix) in updates {
		if let Some(prev) = world.get_component_mut::<PreviousTransform>(entity) {
			prev.0 = matrix;
		}
	}
}

/// Promotes a single dynamic [`PartBody`] into a still rendered part at its
/// exact current world transform, keeping `PreviousTransform == GlobalTransform`
/// so there is no flash, jump, or temporal AA trail.
///
/// Returns `true` if the piece transitioned from `Dynamic` to `Still`.
pub fn settle_part_body(world: &mut World, piece: Entity) -> bool {
	if !world.is_alive(piece) {
		return false;
	}

	let Some(part) = world.get_component::<PartBody>(piece).cloned() else {
		return false;
	};

	if part.state == PartBodyState::Still {
		return false;
	}

	promote_piece_to_still(world, piece, &part);
	refresh_group_counts(world, part.group, true);

	true
}

/// Watches every active [`FractureGroup`] via [`is_body_sleeping`] and
/// promotes sleeping dynamic pieces back to still rendered parts according to
/// each group's [`SleepPolicy`].
///
/// Returns the total number of pieces promoted from `Dynamic` to `Still`.
pub fn reabsorb_sleeping_parts(world: &mut World) -> usize {
	let mut groups: Vec<Entity> = Vec::new();
	world.for_each_read::<(Entity, &FractureGroup)>(|(entity, _)| groups.push(entity));
	groups.sort_unstable();

	let mut promoted = 0_usize;

	for group_entity in groups {
		promoted += reabsorb_group(world, group_entity);
	}

	promoted
}

/// Inspects one [`FractureGroup`]'s living pieces and promotes sleeping ones
/// according to `group.sleep_policy`, updating counts when anything settles or
/// despawns.
fn reabsorb_group(world: &mut World, group_entity: Entity) -> usize {
	let Some(group) = world.get_component::<FractureGroup>(group_entity).cloned() else {
		return 0;
	};

	let (dynamic_count, sleeping, any_dead) = partition_group_pieces(world, &group.pieces);
	let to_promote = select_promotions(group.sleep_policy, dynamic_count, sleeping);
	let mut promoted = 0_usize;

	for piece in to_promote {
		if let Some(part) = world.get_component::<PartBody>(piece).cloned() {
			promote_piece_to_still(world, piece, &part);
			promoted += 1;
		}
	}

	if promoted > 0 || any_dead {
		refresh_group_counts(world, group_entity, true);
	}

	promoted
}

fn partition_group_pieces(world: &World, pieces: &[Entity]) -> (usize, Vec<Entity>, bool) {
	let mut dynamic_count = 0_usize;
	let mut sleeping = Vec::new();
	let mut any_dead = false;

	for &piece in pieces {
		if !world.is_alive(piece) {
			any_dead = true;
			continue;
		}

		let is_dynamic = world
			.get_component::<PartBody>(piece)
			.is_some_and(|part| part.state == PartBodyState::Dynamic);

		if !is_dynamic {
			continue;
		}

		dynamic_count += 1;

		if is_body_sleeping(world, piece) {
			sleeping.push(piece);
		}
	}

	(dynamic_count, sleeping, any_dead)
}

fn select_promotions(
	policy: SleepPolicy,
	dynamic_count: usize,
	sleeping: Vec<Entity>,
) -> Vec<Entity> {
	match policy {
		SleepPolicy::PerPiece => sleeping,
		SleepPolicy::WholeGroup if dynamic_count > 0 && sleeping.len() == dynamic_count => sleeping,
		SleepPolicy::WholeGroup | SleepPolicy::Manual => Vec::new(),
	}
}

fn promote_piece_to_still(world: &mut World, piece: Entity, part: &PartBody) {
	let world_matrix = resolve_world_matrix(world, piece)
		.or_else(|| world.get_component::<GlobalTransform>(piece).map(|g| g.0))
		.unwrap_or(Mat4::IDENTITY);

	world.insert_component(piece, GlobalTransform(world_matrix));
	world.insert_component(piece, PreviousTransform(world_matrix));
	world.remove_component::<RigidBody>(piece);
	update_still_colliders(world, piece, part);

	if let Some(interp) = world.get_mut::<Interpolation>() {
		interp.snap(piece);
	}

	if let Some(part_mut) = world.get_component_mut::<PartBody>(piece) {
		part_mut.state = PartBodyState::Still;
	}

	world.send_event(PartSettledEvent {
		group: part.group,
		piece,
	});
}

fn update_still_colliders(world: &mut World, piece: Entity, part: &PartBody) {
	if !part.keep_static_collider {
		world.remove_component::<Collider>(piece);
		world.remove_component::<CompoundCollider>(piece);
		world.remove_component::<MeshCollider>(piece);

		return;
	}

	if let Some(mesh) = &part.static_mesh {
		world.remove_component::<Collider>(piece);
		world.remove_component::<CompoundCollider>(piece);
		world.insert_component(
			piece,
			MeshCollider::new(Arc::clone(mesh)).on_layers(part.collider_layer),
		);
	}
}

/// Wakes a still (or sleeping) [`PartBody`] back into an active dynamic
/// [`RigidBody`], preserving its exact transform and temporal AA history and
/// applying optional `linear_impulse` (N·s) and `angular_kick` (rad/s).
///
/// Returns `true` when `piece` is a living [`PartBody`] and was woken.
pub fn wake_part_body(
	world: &mut World,
	piece: Entity,
	linear_impulse: Vec3,
	angular_kick: Vec3,
) -> bool {
	if !world.is_alive(piece) {
		return false;
	}

	let Some(part) = world.get_component::<PartBody>(piece).cloned() else {
		return false;
	};

	let impulse = sanitize_vec3(linear_impulse);
	let ang_kick = sanitize_vec3(angular_kick);

	match part.state {
		PartBodyState::Still => {
			restore_dynamic_piece(world, piece, &part, impulse, ang_kick);
			refresh_group_counts(world, part.group, true);
		}
		PartBodyState::Dynamic => {
			if let Some(body) = world.get_component_mut::<RigidBody>(piece) {
				body.apply_impulse(impulse);
				body.angular_velocity += ang_kick;
			}

			wake_body(world, piece);
			mark_group_dirty(world, part.group);
		}
	}

	world.send_event(PartWokenEvent {
		group: part.group,
		piece,
	});

	true
}

fn restore_dynamic_piece(
	world: &mut World,
	piece: Entity,
	part: &PartBody,
	impulse: Vec3,
	angular_kick: Vec3,
) {
	let world_matrix = resolve_world_matrix(world, piece)
		.or_else(|| world.get_component::<GlobalTransform>(piece).map(|g| g.0))
		.unwrap_or(Mat4::IDENTITY);
	world.insert_component(piece, GlobalTransform(world_matrix));

	if !world.has_component::<PreviousTransform>(piece) {
		world.insert_component(piece, PreviousTransform(world_matrix));
	}

	let mut body = part.body_template;
	body.apply_impulse(impulse);
	body.angular_velocity += angular_kick;
	world.insert_component(piece, body);
	world.remove_component::<MeshCollider>(piece);

	match &part.dynamic_collider {
		DynamicPieceCollider::Primitive(collider) => {
			world.insert_component(piece, *collider);
		}
		DynamicPieceCollider::Compound(compound) => {
			world.insert_component(piece, compound.clone());
		}
	}

	if let Some(part_mut) = world.get_component_mut::<PartBody>(piece) {
		part_mut.state = PartBodyState::Dynamic;
	}

	wake_body(world, piece);
}

/// Wakes every living piece belonging to `group`, returning how many pieces
/// were woken.
pub fn wake_fracture_group(
	world: &mut World,
	group: Entity,
	linear_impulse: Vec3,
	angular_kick: Vec3,
) -> usize {
	let Some(pieces) = world
		.get_component::<FractureGroup>(group)
		.map(|g| g.pieces.clone())
	else {
		return 0;
	};

	let mut woken = 0_usize;

	for piece in pieces {
		if wake_part_body(world, piece, linear_impulse, angular_kick) {
			woken += 1;
		}
	}

	woken
}

/// Checks current [`CollisionEvent`]s and wakes any [`PartBodyState::Still`]
/// piece struck by a moving dynamic body faster than its
/// [`PartBody::wake_impact_speed`], transferring a realistic impulse at the
/// contact point.
///
/// Returns the number of still pieces woken.
pub fn wake_struck_still_parts(world: &mut World) -> usize {
	let hits = collect_impact_wake_hits(world);
	apply_impact_wake_hits(world, hits)
}

fn collect_impact_wake_hits(world: &World) -> Vec<(Entity, Vec3, Vec3)> {
	let Some(events) = world.events::<CollisionEvent>() else {
		return Vec::new();
	};

	let mut hits = Vec::new();

	for event in events.iter_current() {
		if event.is_sensor {
			continue;
		}

		let forward = evaluate_impact_wake(
			world,
			event.entity_a,
			event.entity_b,
			event.point,
			event.normal,
		);
		let reverse = evaluate_impact_wake(
			world,
			event.entity_b,
			event.entity_a,
			event.point,
			-event.normal,
		);
		hits.extend(forward);
		hits.extend(reverse);
	}

	hits.sort_by_key(|(piece, _, _)| *piece);

	hits
}

fn apply_impact_wake_hits(world: &mut World, hits: Vec<(Entity, Vec3, Vec3)>) -> usize {
	let mut woken = 0_usize;
	let mut last_piece: Option<Entity> = None;

	for (piece, impulse, point) in hits {
		if last_piece == Some(piece) {
			continue;
		}

		last_piece = Some(piece);

		if !wake_part_body(world, piece, Vec3::ZERO, Vec3::ZERO) {
			continue;
		}

		if impulse.length_squared() > MIN_IMPULSE_SQ {
			apply_impulse_at_point(world, piece, impulse, point);
		}

		woken += 1;
	}

	woken
}

/// Evaluates whether `striker` colliding against `target` at `contact_point`
/// carries enough closing speed to wake a `Still` piece and computes the
/// reduced-mass impulse to transfer.
fn evaluate_impact_wake(
	world: &World,
	striker: Entity,
	target: Entity,
	contact_point: Vec3,
	normal_to_target: Vec3,
) -> Option<(Entity, Vec3, Vec3)> {
	let part = world.get_component::<PartBody>(target)?;

	if part.state != PartBodyState::Still || !part.wake_on_impact {
		return None;
	}

	let striker_body = world.get_component::<RigidBody>(striker)?;

	if striker_body.kind == BodyKind::Static {
		return None;
	}

	let unit_normal = normal_to_target.try_normalize()?;
	let closing_speed =
		impact_closing_speed(world, striker, striker_body, contact_point, unit_normal);

	if closing_speed < part.wake_impact_speed {
		return None;
	}

	let impulse = compute_wake_impulse(
		striker_body,
		&part.body_template,
		closing_speed,
		unit_normal,
	);

	Some((target, impulse, contact_point))
}

fn impact_closing_speed(
	world: &World,
	striker: Entity,
	striker_body: &RigidBody,
	contact_point: Vec3,
	unit_normal: Vec3,
) -> f32 {
	let striker_com = body_center_of_mass(world, striker).unwrap_or(contact_point);
	let cached = world
		.get::<PreStepVelocities>()
		.and_then(|cache| cache.0.get(&striker).copied());
	let (lin_vel, ang_vel, from_cache) = match cached {
		Some((lin, ang)) => (lin, ang, true),
		None => (
			sanitize_vec3(striker_body.linear_velocity),
			sanitize_vec3(striker_body.angular_velocity),
			false,
		),
	};
	let striker_vel = lin_vel + ang_vel.cross(contact_point - striker_com);

	if from_cache {
		striker_vel.dot(unit_normal)
	} else {
		striker_vel.dot(unit_normal).abs()
	}
}

fn compute_wake_impulse(
	striker_body: &RigidBody,
	piece_body: &RigidBody,
	closing_speed: f32,
	unit_normal: Vec3,
) -> Vec3 {
	let piece_mass = piece_body.mass.max(MIN_IMPACT_MASS);
	let effective_mass = if striker_body.kind == BodyKind::Dynamic {
		let striker_mass = striker_body.mass.max(MIN_IMPACT_MASS);
		(striker_mass * piece_mass) / (striker_mass + piece_mass)
	} else {
		piece_mass
	};
	let restitution = striker_body
		.restitution
		.max(piece_body.restitution)
		.clamp(0.0, 1.0);

	unit_normal * ((1.0 + restitution) * closing_speed * effective_mass)
}

/// Cleanly despawns all living piece entities and the owning `group` entity,
/// returning how many piece entities were despawned.
pub fn despawn_fracture_group(world: &mut World, group: Entity) -> usize {
	let pieces = world
		.get_component::<FractureGroup>(group)
		.map(|g| g.pieces.clone())
		.unwrap_or_default();

	let mut removed = 0_usize;

	for piece in pieces {
		if world.is_alive(piece) {
			world.despawn(piece);
			removed += 1;
		}
	}

	if world.is_alive(group) {
		world.despawn(group);
	}

	removed
}

/// Refreshes [`GlobalTransform`] on root [`PartBody`] entities and flags their
/// owning multi-part groups dirty when any piece moves.
pub(super) fn refresh_piece_transforms_and_dirty_flags(world: &mut World) {
	let mut moved_groups: Vec<Entity> = Vec::new();
	let mut global_updates: Vec<(Entity, Mat4)> = Vec::new();

	world.for_each_read::<(Entity, &PartBody, &Transform3d)>(|(entity, part, local)| {
		if world.has_component::<Parent>(entity) {
			return;
		}

		let matrix = local.to_matrix();
		let unchanged = world
			.get_component::<GlobalTransform>(entity)
			.is_some_and(|global| global.0 == matrix);

		if !unchanged {
			global_updates.push((entity, matrix));
			moved_groups.push(part.group);
		}
	});

	for (entity, matrix) in global_updates {
		world.insert_component(entity, GlobalTransform(matrix));
	}

	moved_groups.sort_unstable();
	moved_groups.dedup();

	for group in moved_groups {
		mark_group_dirty(world, group);
	}
}

/// Recounts living dynamic and still pieces for `group_entity` and updates its
/// [`FractureState`] and multi-part dirty flag.
fn refresh_group_counts(world: &mut World, group_entity: Entity, mark_dirty: bool) {
	let Some(pieces) = world
		.get_component::<FractureGroup>(group_entity)
		.map(|group| group.pieces.clone())
	else {
		return;
	};

	let (dynamic_count, still_count) = count_piece_states(world, &pieces);
	let Some(group) = world.get_component_mut::<FractureGroup>(group_entity) else {
		return;
	};

	group.dynamic_count = dynamic_count;
	group.still_count = still_count;
	group.state = if dynamic_count == 0 {
		FractureState::Settled
	} else {
		FractureState::Active
	};

	if mark_dirty && let GroupRenderMode::MultiPartNode(state) = &mut group.render {
		state.needs_pose = true;
	}
}

fn count_piece_states(world: &World, pieces: &[Entity]) -> (usize, usize) {
	let mut dynamic_count = 0_usize;
	let mut still_count = 0_usize;

	for &piece in pieces {
		if !world.is_alive(piece) {
			continue;
		}

		match world.get_component::<PartBody>(piece).map(|p| p.state) {
			Some(PartBodyState::Dynamic) => dynamic_count += 1,
			Some(PartBodyState::Still) => still_count += 1,
			None => {}
		}
	}

	(dynamic_count, still_count)
}

fn mark_group_dirty(world: &mut World, group_entity: Entity) {
	if let Some(group) = world.get_component_mut::<FractureGroup>(group_entity)
		&& let GroupRenderMode::MultiPartNode(state) = &mut group.render
	{
		state.needs_pose = true;
	}
}

/// Poses every multi-part [`FractureGroup`] inside `scene` after `sync` has
/// applied this frame's scene ops, releasing models whose [`FractureGroup`]
/// was removed.
pub(crate) fn pose_part_bodies(
	world: &mut World,
	sync: &mut SceneSync,
	scene: &mut leptoskit_3d::World,
) {
	let mut groups: Vec<Entity> = Vec::new();
	world.for_each_read::<(Entity, &FractureGroup)>(|(entity, group)| {
		if group.uses_shared_model_node() {
			groups.push(entity);
		}
	});
	groups.sort_unstable();

	let mut active_nodes: Vec<NodeId> = Vec::with_capacity(groups.len());

	for group_entity in groups {
		let Some(node) = sync.model_node(group_entity) else {
			continue;
		};
		active_nodes.push(node);
		pose_one_group(world, group_entity, node, scene);
	}

	active_nodes.sort_unstable();
	let previous = std::mem::replace(&mut sync.posed_part_groups, active_nodes);

	for old_node in previous {
		if sync.posed_part_groups.binary_search(&old_node).is_err() {
			scene.release_model(old_node);
		}
	}
}

fn pose_one_group(
	world: &mut World,
	group_entity: Entity,
	node: NodeId,
	scene: &mut leptoskit_3d::World,
) {
	let Some(mut group) = world.get_component::<FractureGroup>(group_entity).cloned() else {
		return;
	};
	let GroupRenderMode::MultiPartNode(state) = &mut group.render else {
		return;
	};

	if state.swap_to_pieces {
		scene.swap_model(node, &state.asset);
		state.swap_to_pieces = false;
		state.needs_pose = true;
		state.last_posed_poses.clear();
	}

	let any_gliding = any_piece_gliding(world, &group.pieces);

	if group.state == FractureState::Settled && !state.needs_pose && !any_gliding {
		return;
	}

	let (ordered_poses, indexed_poses) = compute_group_poses(world, group_entity, state);

	if state.last_posed_poses != ordered_poses {
		scene.pose_model(node, indexed_poses);
		state.last_posed_poses = ordered_poses;
	}

	state.needs_pose = false;
	write_back_pose_state(world, group_entity, state);
}

fn write_back_pose_state(world: &mut World, group_entity: Entity, state: &mut MultiPartNodeState) {
	if let Some(group_mut) = world.get_component_mut::<FractureGroup>(group_entity)
		&& let GroupRenderMode::MultiPartNode(target) = &mut group_mut.render
	{
		target.swap_to_pieces = state.swap_to_pieces;
		target.needs_pose = state.needs_pose;
		target.last_posed_poses = std::mem::take(&mut state.last_posed_poses);
	}
}

fn any_piece_gliding(world: &World, pieces: &[Entity]) -> bool {
	let Some(interpolation) = world.get::<Interpolation>() else {
		return false;
	};

	let mut moving = interpolation.moving();

	moving.any(|entity| pieces.contains(&entity))
}

fn compute_group_poses(
	world: &World,
	group_entity: Entity,
	state: &MultiPartNodeState,
) -> (Vec<PartPose>, Vec<(usize, PartPose)>) {
	let node_count = state.rest_poses.len();
	let mut placement = Placement::new(world);
	let root_world = placement.of(group_entity);
	let mut actual_worlds = vec![Mat4::IDENTITY; node_count];
	let mut ordered_poses = vec![HIDDEN_PART_POSE; node_count];
	let mut indexed_poses = Vec::with_capacity(node_count);

	for &idx in &state.topo_order {
		let parent_world = state.parents[idx].map_or(root_world, |p| actual_worlds[p]);
		let (world_mat, pose) = resolve_node_pose(world, &mut placement, state, idx, parent_world);
		actual_worlds[idx] = world_mat;
		ordered_poses[idx] = pose;
		indexed_poses.push((idx, pose));
	}

	(ordered_poses, indexed_poses)
}

fn resolve_node_pose(
	world: &World,
	placement: &mut Placement<'_>,
	state: &MultiPartNodeState,
	idx: usize,
	parent_world: Mat4,
) -> (Mat4, PartPose) {
	let Some(piece) = state.node_to_piece[idx] else {
		if state.hidden_nodes[idx] {
			return (parent_world, HIDDEN_PART_POSE);
		}

		let rest = state.rest_poses[idx];

		return (parent_world * rest.to_matrix(), rest);
	};

	if !world.is_alive(piece) {
		return (parent_world, HIDDEN_PART_POSE);
	}

	let target_world = placement.of(piece);
	let local_mat = safe_inverse(parent_world) * target_world;

	(target_world, mat4_to_part_pose(local_mat))
}

fn safe_inverse(matrix: Mat4) -> Mat4 {
	let det = matrix.determinant();

	if det.is_finite() && det.abs() > MIN_INVERSE_DET {
		let inv = matrix.inverse();

		if inv.is_finite() {
			return inv;
		}
	}

	Mat4::IDENTITY
}
