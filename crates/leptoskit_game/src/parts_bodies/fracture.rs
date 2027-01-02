//! Atomic whole-to-pieces fracture planning, proportional mass distribution,
//! rigid-body velocity sharing, and TAA-clean [`PreviousTransform`] setup.

use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::PartPose;

use super::DynamicPieceCollider;
use super::FractureError;
use super::FractureGroup;
use super::FractureOptions;
use super::FractureReport;
use super::FractureState;
use super::GroupRenderMode;
use super::MultiPartNodeState;
use super::PartBody;
use super::PartBodyState;
use super::PartSpec;
use super::PartsFracturedEvent;
use super::PreviousTransform;
use super::bounds::MIN_PART_VOLUME;
use super::bounds::build_piece_collider;
use super::bounds::collect_node_body_points;
use super::bounds::collect_standalone_body_points;
use super::bounds::mat4_to_transform3d;
use super::bounds::normalize_quat_or_identity;
use super::bounds::resolve_world_matrix;
use super::bounds::sanitize_non_negative;
use super::bounds::sanitize_positive;
use super::bounds::sanitize_vec3;
use crate::ecs::Entity;
use crate::hierarchy::GlobalTransform;
use crate::hierarchy::Transform3d;
use crate::hierarchy::detach_parent;
use crate::interpolate::Interpolation;
use crate::parts::Part3d;
use crate::parts::Parts3d;
use crate::parts::rest_model_matrices;
use crate::parts::topological_node_order;
use crate::physics::BodyKind;
use crate::physics::Collider;
use crate::physics::CompoundCollider;
use crate::physics::RigidBody;
use crate::physics::body_center_of_mass;
use crate::render3d::Mesh3d;
use crate::triangle_mesh::MeshCollider;
use crate::triangle_mesh::TriangleMesh;
use crate::world::World;

/// Minimum piece mass in kilograms (matches physics solver floor).
const MIN_PART_MASS: f32 = 1.0e-3;
/// Minimum lever length squared for radial outward direction normalization.
const MIN_OUTWARD_LEN_SQ: f32 = 1.0e-10;
/// Default total mass (kg) when neither options nor whole body specify one.
const DEFAULT_TOTAL_MASS: f32 = 1.0;

/// Snapshot of the whole entity before atomic mutation.
struct WholeSnapshot {
	world_matrix: Mat4,
	prev_world: Option<Mat4>,
	lin_vel: Vec3,
	ang_vel: Vec3,
	rigid_body: Option<RigidBody>,
	body_com: Option<Vec3>,
	layer: u32,
	mask: u32,
	tint: [f32; 4],
}

/// Planned geometry, mass, and rendering metadata for one piece before spawn.
struct PiecePlan {
	name: String,
	asset_node: Option<usize>,
	piece_asset: Option<Arc<Asset>>,
	rest_local: Transform3d,
	rest_local_matrix: Mat4,
	world_transform: Transform3d,
	world_matrix: Mat4,
	collider: DynamicPieceCollider,
	static_mesh: Option<Arc<TriangleMesh>>,
	local_com: Vec3,
	world_com: Vec3,
	volume: f32,
	explicit_mass: Option<f32>,
	extra_lin_vel: Vec3,
	extra_ang_vel: Vec3,
}

/// Shared spawn parameters bundled to keep internal spawn helpers concise.
struct SpawnContext<'a> {
	whole: Entity,
	snapshot: &'a WholeSnapshot,
	total_mass: f32,
	whole_com: Vec3,
	options: &'a FractureOptions,
}

/// Mode-specific data collected during validation before mutating the world.
enum PlannedMode {
	MultiPartNode {
		asset: Arc<Asset>,
		swap_to_pieces: bool,
		rest_poses: Vec<PartPose>,
		parents: Vec<Option<usize>>,
		topo_order: Vec<usize>,
	},
	PieceEntities,
}

/// Atomically breaks `whole` into independent rigid-body piece entities.
///
/// In the same tick:
/// 1. Removes whole-body physics (`RigidBody`, `Collider`, `CompoundCollider`,
///    `MeshCollider`) and hides the whole (either via `Mesh3d.visible = false`
///    for standalone piece assets, via `Parts3d` for `hide_whole_nodes`, or via
///    `World::swap_model` for `pieces_asset`).
/// 2. Spawns each piece at its exact world-space rest transform
///    (`whole_world * piece_local`) with proportional mass, tight collision
///    shape, exact rigid-body velocity share
///    (`v_whole + omega_whole × (r_piece - r_whole) + impulses`), and clean
///    temporal AA history ([`PreviousTransform`]).
pub fn break_into_parts(
	world: &mut World,
	whole: Entity,
	mut options: FractureOptions,
) -> Result<FractureReport, FractureError> {
	let snapshot = capture_whole_snapshot(world, whole, &options)?;
	let (mode, plans) = plan_pieces(world, whole, &snapshot, &mut options)?;
	let masses = distribute_masses(&plans, &snapshot, &options);
	let total_mass: f32 = masses.iter().sum();
	let whole_com = resolve_whole_com(&snapshot, &plans, &masses, total_mass);

	prepare_whole_entity(world, whole, &snapshot, &mode, &options);

	let ctx = SpawnContext {
		whole,
		snapshot: &snapshot,
		total_mass,
		whole_com,
		options: &options,
	};
	let pieces = spawn_piece_entities(world, &ctx, &plans, &masses);
	install_fracture_group(world, whole, &pieces, &plans, mode, &options);

	world.send_event(PartsFracturedEvent {
		group: whole,
		piece_count: pieces.len(),
	});

	Ok(FractureReport {
		group: whole,
		pieces,
		total_mass,
	})
}

fn capture_whole_snapshot(
	world: &World,
	whole: Entity,
	options: &FractureOptions,
) -> Result<WholeSnapshot, FractureError> {
	if !world.is_alive(whole) {
		return Err(FractureError::EntityNotAlive(whole));
	}

	if world.has_component::<FractureGroup>(whole) {
		return Err(FractureError::AlreadyFractured(whole));
	}

	let world_matrix =
		resolve_world_matrix(world, whole).ok_or(FractureError::MissingTransform(whole))?;

	if mat4_to_transform3d(world_matrix).is_none() {
		return Err(FractureError::MissingTransform(whole));
	}

	let prev_world = world
		.get_component::<PreviousTransform>(whole)
		.filter(|prev| prev.is_finite())
		.map(|prev| prev.0);
	let rigid_body = world.get_component::<RigidBody>(whole).copied();
	let lin_vel = rigid_body.map_or(Vec3::ZERO, |body| sanitize_vec3(body.linear_velocity));
	let ang_vel = rigid_body.map_or(Vec3::ZERO, |body| sanitize_vec3(body.angular_velocity));
	let body_com = (world.has_component::<Collider>(whole)
		|| world.has_component::<CompoundCollider>(whole))
	.then(|| body_center_of_mass(world, whole))
	.flatten()
	.filter(|com| com.is_finite());

	let (default_layer, default_mask) = read_whole_layers(world, whole);
	let tint = world
		.get_component::<Mesh3d>(whole)
		.map_or([1.0; 4], |mesh| mesh.tint);

	Ok(WholeSnapshot {
		world_matrix,
		prev_world,
		lin_vel,
		ang_vel,
		rigid_body,
		body_com,
		layer: options.layer.unwrap_or(default_layer),
		mask: options.mask.unwrap_or(default_mask),
		tint,
	})
}

fn read_whole_layers(world: &World, whole: Entity) -> (u32, u32) {
	if let Some(collider) = world.get_component::<Collider>(whole) {
		return (collider.layer, collider.mask);
	}

	if let Some(compound) = world.get_component::<CompoundCollider>(whole) {
		return (compound.layer, compound.mask);
	}

	if let Some(mesh) = world.get_component::<MeshCollider>(whole) {
		return (mesh.layer, u32::MAX);
	}

	(1, u32::MAX)
}

fn plan_pieces(
	world: &World,
	whole: Entity,
	snapshot: &WholeSnapshot,
	options: &mut FractureOptions,
) -> Result<(PlannedMode, Vec<PiecePlan>), FractureError> {
	let parts = std::mem::take(&mut options.parts);

	if parts.iter().any(|spec| spec.asset.is_some()) {
		let plans = plan_standalone_pieces(snapshot, parts)?;

		return Ok((PlannedMode::PieceEntities, plans));
	}

	plan_multipart_node_pieces(world, whole, snapshot, parts, options)
}

fn plan_standalone_pieces(
	snapshot: &WholeSnapshot,
	parts: Vec<PartSpec>,
) -> Result<Vec<PiecePlan>, FractureError> {
	let mut plans = Vec::with_capacity(parts.len());

	for mut spec in parts {
		let asset = spec
			.asset
			.take()
			.ok_or_else(|| FractureError::MissingPieceAsset(spec.name.clone()))?;
		let rest_local = spec.local_transform.unwrap_or(Transform3d::IDENTITY);
		let rest_local_matrix = rest_local.to_matrix();
		let world_matrix = snapshot.world_matrix * rest_local_matrix;
		let world_transform = fallback_transform(world_matrix);
		let points = collect_standalone_body_points(&asset, world_matrix, &world_transform);

		plans.push(build_piece_plan(
			&spec,
			None,
			Some(asset),
			(rest_local, rest_local_matrix),
			(world_transform, world_matrix),
			&points,
			(snapshot.layer, snapshot.mask),
		));
	}

	Ok(plans)
}

fn plan_multipart_node_pieces(
	world: &World,
	whole: Entity,
	snapshot: &WholeSnapshot,
	parts: Vec<PartSpec>,
	options: &mut FractureOptions,
) -> Result<(PlannedMode, Vec<PiecePlan>), FractureError> {
	let (asset, swap_to_pieces) = resolve_multipart_asset(world, whole, options)?;
	let rest_matrices = rest_model_matrices(&asset);
	let topo_order = topological_node_order(&asset);
	let rest_poses: Vec<PartPose> = asset.parts().map(|part| part.rest).collect();
	let parents: Vec<Option<usize>> = asset.parts().map(|part| part.parent).collect();
	let names: Vec<String> = asset.parts().map(|part| part.name.to_owned()).collect();
	let selected = select_multipart_specs(&asset, &names, whole, parts, &options.hide_whole_nodes)?;

	if selected.is_empty() {
		return Err(FractureError::NoParts(whole));
	}

	let mut plans = Vec::with_capacity(selected.len());

	for (node_idx, spec) in selected {
		let rest_local_matrix = spec
			.local_transform
			.as_ref()
			.map_or(rest_matrices[node_idx], Transform3d::to_matrix);
		let rest_local = mat4_to_transform3d(rest_local_matrix).unwrap_or(Transform3d::IDENTITY);
		let world_matrix = snapshot.world_matrix * rest_local_matrix;
		let world_transform = fallback_transform(world_matrix);
		let points =
			collect_node_body_points(&asset, node_idx, snapshot.world_matrix, &world_transform);

		plans.push(build_piece_plan(
			&spec,
			Some(node_idx),
			None,
			(rest_local, rest_local_matrix),
			(world_transform, world_matrix),
			&points,
			(snapshot.layer, snapshot.mask),
		));
	}

	let mode = PlannedMode::MultiPartNode {
		asset,
		swap_to_pieces,
		rest_poses,
		parents,
		topo_order,
	};

	Ok((mode, plans))
}

fn fallback_transform(matrix: Mat4) -> Transform3d {
	mat4_to_transform3d(matrix)
		.unwrap_or_else(|| Transform3d::from_translation(sanitize_vec3(matrix.w_axis.truncate())))
}

fn resolve_multipart_asset(
	world: &World,
	whole: Entity,
	options: &mut FractureOptions,
) -> Result<(Arc<Asset>, bool), FractureError> {
	let current_mesh = world.get_component::<Mesh3d>(whole);

	if let Some(pieces_asset) = options.pieces_asset.take() {
		let needs_swap = current_mesh.is_some_and(|mesh| !Arc::ptr_eq(&mesh.asset, &pieces_asset));

		return Ok((pieces_asset, needs_swap));
	}

	let mesh = current_mesh.ok_or(FractureError::MissingAsset(whole))?;

	Ok((Arc::clone(&mesh.asset), false))
}

/// Resolves which multi-part asset nodes become rigid-body pieces: either every
/// non-hidden mesh-bearing node in file order, or the exact caller-listed names.
fn select_multipart_specs(
	asset: &Asset,
	names: &[String],
	whole: Entity,
	parts: Vec<PartSpec>,
	hide_whole_nodes: &[String],
) -> Result<Vec<(usize, PartSpec)>, FractureError> {
	if parts.is_empty() {
		return Ok(auto_discover_mesh_nodes(asset, names, hide_whole_nodes));
	}

	let mut chosen = Vec::with_capacity(parts.len());

	for spec in parts {
		let idx = names
			.iter()
			.position(|name| name == &spec.name)
			.ok_or_else(|| FractureError::UnknownPart {
				entity: whole,
				part: spec.name.clone(),
			})?;
		chosen.push((idx, spec));
	}

	Ok(chosen)
}

fn auto_discover_mesh_nodes(
	asset: &Asset,
	names: &[String],
	hide_whole_nodes: &[String],
) -> Vec<(usize, PartSpec)> {
	names
		.iter()
		.enumerate()
		.filter(|(idx, name)| {
			!hide_whole_nodes.iter().any(|hidden| hidden == *name)
				&& !asset.part_points(*idx).is_empty()
		})
		.map(|(idx, name)| (idx, PartSpec::named(name.as_str())))
		.collect()
}

fn build_piece_plan(
	spec: &PartSpec,
	asset_node: Option<usize>,
	piece_asset: Option<Arc<Asset>>,
	rest: (Transform3d, Mat4),
	world_pose: (Transform3d, Mat4),
	points: &[Vec3],
	layers: (u32, u32),
) -> PiecePlan {
	let derived = build_piece_collider(&spec.collider, points, layers.0, layers.1);
	let world_com = world_pose.0.translation + world_pose.0.rotation * derived.local_com;
	let explicit_mass = spec
		.mass
		.filter(|mass| mass.is_finite() && *mass > 0.0)
		.map(|mass| mass.max(MIN_PART_MASS));

	PiecePlan {
		name: spec.name.clone(),
		asset_node,
		piece_asset,
		rest_local: rest.0,
		rest_local_matrix: rest.1,
		world_transform: world_pose.0,
		world_matrix: world_pose.1,
		collider: derived.collider,
		static_mesh: derived.static_mesh,
		local_com: derived.local_com,
		world_com,
		volume: derived.volume.max(MIN_PART_VOLUME),
		explicit_mass,
		extra_lin_vel: sanitize_vec3(spec.extra_linear_velocity),
		extra_ang_vel: sanitize_vec3(spec.extra_angular_velocity),
	}
}

fn distribute_masses(
	plans: &[PiecePlan],
	snapshot: &WholeSnapshot,
	options: &FractureOptions,
) -> Vec<f32> {
	let whole_mass = snapshot
		.rigid_body
		.filter(|body| body.kind == BodyKind::Dynamic)
		.map(|body| sanitize_positive(body.mass, DEFAULT_TOTAL_MASS));
	let target_total = options
		.total_mass
		.map(|mass| sanitize_positive(mass, DEFAULT_TOTAL_MASS))
		.or(whole_mass)
		.unwrap_or(DEFAULT_TOTAL_MASS)
		.max(plans.len() as f32 * MIN_PART_MASS);

	let explicit_sum: f32 = plans.iter().filter_map(|plan| plan.explicit_mass).sum();
	let auto_count = plans
		.iter()
		.filter(|plan| plan.explicit_mass.is_none())
		.count();
	let auto_volume: f32 = plans
		.iter()
		.filter(|plan| plan.explicit_mass.is_none())
		.map(|plan| plan.volume)
		.sum();
	let remaining_mass = (target_total - explicit_sum).max(auto_count as f32 * MIN_PART_MASS);

	plans
		.iter()
		.map(|plan| piece_mass(plan, remaining_mass, auto_volume, auto_count))
		.collect()
}

fn piece_mass(plan: &PiecePlan, remaining_mass: f32, auto_volume: f32, auto_count: usize) -> f32 {
	if let Some(mass) = plan.explicit_mass {
		return mass.max(MIN_PART_MASS);
	}

	let share = if auto_volume > 0.0 {
		plan.volume / auto_volume
	} else {
		1.0 / auto_count.max(1) as f32
	};

	(remaining_mass * share).max(MIN_PART_MASS)
}

fn resolve_whole_com(
	snapshot: &WholeSnapshot,
	plans: &[PiecePlan],
	masses: &[f32],
	total_mass: f32,
) -> Vec3 {
	if let Some(com) = snapshot.body_com {
		return com;
	}

	if total_mass <= 0.0 {
		return snapshot.world_matrix.w_axis.truncate();
	}

	let weighted: Vec3 = plans
		.iter()
		.zip(masses)
		.map(|(plan, &mass)| plan.world_com * mass)
		.sum();

	weighted / total_mass
}

fn prepare_whole_entity(
	world: &mut World,
	whole: Entity,
	snapshot: &WholeSnapshot,
	mode: &PlannedMode,
	options: &FractureOptions,
) {
	world.remove_component::<RigidBody>(whole);
	world.remove_component::<Collider>(whole);
	world.remove_component::<CompoundCollider>(whole);
	world.remove_component::<MeshCollider>(whole);
	detach_parent(world, whole);

	if let Some(frozen) = mat4_to_transform3d(snapshot.world_matrix) {
		world.insert_component(whole, frozen);
	}

	world.insert_component(whole, GlobalTransform(snapshot.world_matrix));

	if let Some(interp) = world.get_mut::<Interpolation>() {
		interp.snap(whole);
	}

	apply_whole_visibility(world, whole, mode, &options.hide_whole_nodes);
}

fn apply_whole_visibility(
	world: &mut World,
	whole: Entity,
	mode: &PlannedMode,
	hide_nodes: &[String],
) {
	match mode {
		PlannedMode::PieceEntities => {
			if let Some(mesh) = world.get_component_mut::<Mesh3d>(whole) {
				mesh.visible = false;
			}
		}
		PlannedMode::MultiPartNode {
			asset,
			swap_to_pieces,
			..
		} => {
			if let Some(mesh) = world.get_component_mut::<Mesh3d>(whole) {
				mesh.visible = true;
			} else {
				world.insert_component(whole, Mesh3d::new(Arc::clone(asset)));
			}

			if !*swap_to_pieces {
				hide_whole_shell_nodes(world, whole, hide_nodes);
			}
		}
	}
}

fn hide_whole_shell_nodes(world: &mut World, whole: Entity, hide_nodes: &[String]) {
	if hide_nodes.is_empty() {
		return;
	}

	let mut parts = world
		.get_component::<Parts3d>(whole)
		.cloned()
		.unwrap_or_default();

	for name in hide_nodes {
		*parts.part(name) = Part3d::HIDDEN;
	}

	world.insert_component(whole, parts);
}

fn spawn_piece_entities(
	world: &mut World,
	ctx: &SpawnContext<'_>,
	plans: &[PiecePlan],
	masses: &[f32],
) -> Vec<Entity> {
	let outward_speed = sanitize_non_negative(ctx.options.outward_speed);
	let impact_origin = ctx
		.options
		.impact_point
		.map_or(ctx.whole_com, sanitize_vec3);
	let impact_dv = sanitize_vec3(ctx.options.impact_impulse) / ctx.total_mass.max(MIN_PART_MASS);
	let angular_kick = sanitize_vec3(ctx.options.angular_kick);
	let back_project_dt = sanitize_non_negative(ctx.options.back_project_dt);
	let wake_speed = sanitize_non_negative(ctx.options.wake_impact_speed);
	let mut pieces = Vec::with_capacity(plans.len());

	for (piece_index, (plan, &mass)) in plans.iter().zip(masses).enumerate() {
		let pre_break_vel =
			ctx.snapshot.lin_vel + ctx.snapshot.ang_vel.cross(plan.world_com - ctx.whole_com);
		let outward_vel = radial_outward_velocity(plan.world_com, impact_origin, outward_speed);
		let template = build_piece_body_template(mass, ctx.snapshot.rigid_body, ctx.options);
		let mut active_body = template;
		active_body.linear_velocity = pre_break_vel + outward_vel + impact_dv + plan.extra_lin_vel;
		active_body.angular_velocity = ctx.snapshot.ang_vel + angular_kick + plan.extra_ang_vel;

		let prev_transform = initial_previous_transform(
			ctx.snapshot.prev_world,
			plan,
			pre_break_vel,
			ctx.snapshot.ang_vel,
			back_project_dt,
		);
		let part_body = PartBody {
			group: ctx.whole,
			name: plan.name.clone(),
			piece_index,
			asset_node: plan.asset_node,
			rest_local: plan.rest_local,
			state: PartBodyState::Dynamic,
			keep_static_collider: ctx.options.keep_static_collider,
			wake_on_impact: ctx.options.wake_on_impact,
			wake_impact_speed: wake_speed,
			body_template: template,
			dynamic_collider: plan.collider.clone(),
			static_mesh: plan.static_mesh.clone(),
			collider_layer: ctx.snapshot.layer,
		};

		let entity = spawn_single_piece(
			world,
			plan,
			active_body,
			prev_transform,
			part_body,
			ctx.snapshot.tint,
		);
		pieces.push(entity);
	}

	pieces
}

fn radial_outward_velocity(piece_com: Vec3, impact_origin: Vec3, outward_speed: f32) -> Vec3 {
	if outward_speed <= 0.0 {
		return Vec3::ZERO;
	}

	let delta = piece_com - impact_origin;

	if delta.length_squared() <= MIN_OUTWARD_LEN_SQ {
		return Vec3::ZERO;
	}

	delta.normalize() * outward_speed
}

fn build_piece_body_template(
	mass: f32,
	whole_body: Option<RigidBody>,
	options: &FractureOptions,
) -> RigidBody {
	let base = whole_body.unwrap_or_else(|| RigidBody::dynamic(mass));
	let mut body = RigidBody::dynamic(mass);
	body.restitution = options
		.restitution
		.map_or(base.restitution, |val| sanitize_non_negative(val).min(1.0));
	body.friction = options
		.friction
		.map_or(base.friction, sanitize_non_negative);
	body.linear_damping = options
		.linear_damping
		.map_or(base.linear_damping, sanitize_non_negative);
	body.angular_damping = options
		.angular_damping
		.map_or(base.angular_damping, sanitize_non_negative);
	body.gravity_scale = options
		.gravity_scale
		.filter(|val| val.is_finite())
		.unwrap_or(if whole_body.is_some() {
			base.gravity_scale
		} else {
			1.0
		});

	body
}

fn initial_previous_transform(
	whole_prev: Option<Mat4>,
	plan: &PiecePlan,
	pre_break_vel: Vec3,
	whole_ang_vel: Vec3,
	back_project_dt: f32,
) -> PreviousTransform {
	if let Some(prev_whole) = whole_prev {
		let projected = prev_whole * plan.rest_local_matrix;

		if projected.is_finite() {
			return PreviousTransform(projected);
		}
	}

	let has_motion = pre_break_vel.length_squared() > MIN_OUTWARD_LEN_SQ
		|| whole_ang_vel.length_squared() > MIN_OUTWARD_LEN_SQ;

	if back_project_dt > 0.0 && has_motion {
		let delta_rot = Quat::from_scaled_axis(-whole_ang_vel * back_project_dt);
		let prev_rot = normalize_quat_or_identity(delta_rot * plan.world_transform.rotation);
		let prev_com = plan.world_com - pre_break_vel * back_project_dt;
		let prev_origin = prev_com - prev_rot * plan.local_com;
		let matrix = Mat4::from_scale_rotation_translation(
			plan.world_transform.scale,
			prev_rot,
			prev_origin,
		);

		if matrix.is_finite() {
			return PreviousTransform(matrix);
		}
	}

	PreviousTransform(plan.world_matrix)
}

fn spawn_single_piece(
	world: &mut World,
	plan: &PiecePlan,
	body: RigidBody,
	prev_transform: PreviousTransform,
	part_body: PartBody,
	tint: [f32; 4],
) -> Entity {
	let entity = world.spawn((
		plan.world_transform,
		GlobalTransform(plan.world_matrix),
		prev_transform,
		body,
		part_body,
	));

	match &plan.collider {
		DynamicPieceCollider::Primitive(collider) => {
			world.insert_component(entity, *collider);
		}
		DynamicPieceCollider::Compound(compound) => {
			world.insert_component(entity, compound.clone());
		}
	}

	if let Some(asset) = &plan.piece_asset {
		world.insert_component(entity, Mesh3d::new(Arc::clone(asset)).with_tint(tint));
	}

	if let Some(interp) = world.get_mut::<Interpolation>() {
		interp.snap(entity);
	}

	entity
}

fn install_fracture_group(
	world: &mut World,
	whole: Entity,
	pieces: &[Entity],
	plans: &[PiecePlan],
	mode: PlannedMode,
	options: &FractureOptions,
) {
	let render = build_group_render_mode(mode, pieces, plans, &options.hide_whole_nodes);

	world.insert_component(
		whole,
		FractureGroup {
			pieces: pieces.to_vec(),
			state: FractureState::Active,
			sleep_policy: options.sleep_policy,
			dynamic_count: pieces.len(),
			still_count: 0,
			render,
		},
	);
}

fn build_group_render_mode(
	mode: PlannedMode,
	pieces: &[Entity],
	plans: &[PiecePlan],
	hide_whole_nodes: &[String],
) -> GroupRenderMode {
	let PlannedMode::MultiPartNode {
		asset,
		swap_to_pieces,
		rest_poses,
		parents,
		topo_order,
	} = mode
	else {
		return GroupRenderMode::PieceEntities;
	};

	let node_to_piece = map_nodes_to_pieces(rest_poses.len(), plans, pieces);
	let hidden_nodes =
		resolve_hidden_nodes(&asset, rest_poses.len(), swap_to_pieces, hide_whole_nodes);

	GroupRenderMode::MultiPartNode(Box::new(MultiPartNodeState {
		asset,
		swap_to_pieces,
		rest_poses,
		parents,
		topo_order,
		node_to_piece,
		hidden_nodes,
		last_posed_poses: Vec::new(),
		needs_pose: true,
	}))
}

fn map_nodes_to_pieces(
	node_count: usize,
	plans: &[PiecePlan],
	pieces: &[Entity],
) -> Vec<Option<Entity>> {
	let mut node_to_piece = vec![None; node_count];

	for (plan, &piece) in plans.iter().zip(pieces) {
		if let Some(node_idx) = plan.asset_node {
			node_to_piece[node_idx] = Some(piece);
		}
	}

	node_to_piece
}

fn resolve_hidden_nodes(
	asset: &Asset,
	node_count: usize,
	swap_to_pieces: bool,
	hide_whole_nodes: &[String],
) -> Vec<bool> {
	if !swap_to_pieces {
		return vec![false; node_count];
	}

	asset
		.parts()
		.map(|part| hide_whole_nodes.iter().any(|hidden| hidden == part.name))
		.collect()
}
