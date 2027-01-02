//! Geometry, transform decomposition, numeric sanitization, and tight
//! collision-shape derivation for fractured model parts.

use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::PartPose;

use super::DynamicPieceCollider;
use super::PartColliderSpec;
use crate::ecs::Entity;
use crate::hierarchy::GlobalTransform;
use crate::hierarchy::Parent;
use crate::hierarchy::Transform3d;
use crate::physics::Collider;
use crate::physics::ColliderShape;
use crate::triangle_mesh::TriangleMesh;
use crate::world::Transform;
use crate::world::World;

/// Maximum parent-chain hops walked when resolving a world matrix.
const MAX_PARENT_DEPTH: usize = 1024;
/// Minimum matrix determinant magnitude accepted as invertible.
const MIN_MATRIX_DET: f32 = 1.0e-12;
/// Minimum piece half-extent in meters.
const MIN_HALF_EXTENT: f32 = 1.0e-3;
/// Fallback box half-extent (meters) when a piece has no geometry points.
const FALLBACK_HALF_EXTENT: f32 = 0.05;
/// Minimum volume (m³) used for proportional mass weighting.
pub(super) const MIN_PART_VOLUME: f32 = 1.0e-6;
/// Solid box volume factor (`2³`).
const BOX_VOLUME_FACTOR: f32 = 8.0;
/// Solid sphere volume factor (`4/3 * pi`).
const SPHERE_VOLUME_FACTOR: f32 = 4.0 * std::f32::consts::FRAC_PI_3;
/// Midpoint half factor.
const HALF: f32 = 0.5;
/// Full-height factor converting capsule half-height to cylinder height.
const DOUBLE: f32 = 2.0;

/// Derived collision shape, optional static mesh, local COM, and volume for a
/// fractured piece.
pub(super) struct DerivedPieceCollider {
	pub collider: DynamicPieceCollider,
	pub static_mesh: Option<Arc<TriangleMesh>>,
	pub local_com: Vec3,
	pub volume: f32,
}

/// Replaces any non-finite vector component with `0.0`.
#[inline]
pub(super) fn sanitize_vec3(value: Vec3) -> Vec3 {
	Vec3::new(
		if value.x.is_finite() { value.x } else { 0.0 },
		if value.y.is_finite() { value.y } else { 0.0 },
		if value.z.is_finite() { value.z } else { 0.0 },
	)
}

/// Returns `value` if finite and strictly positive, else `fallback`.
#[inline]
pub(super) fn sanitize_positive(value: f32, fallback: f32) -> f32 {
	if value.is_finite() && value > 0.0 {
		value
	} else {
		fallback
	}
}

/// Returns `value` if finite and non-negative, else `0.0`.
#[inline]
pub(super) fn sanitize_non_negative(value: f32) -> f32 {
	if value.is_finite() && value >= 0.0 {
		value
	} else {
		0.0
	}
}

/// Normalizes `quat`, returning [`Quat::IDENTITY`] when degenerate.
#[inline]
pub(super) fn normalize_quat_or_identity(quat: Quat) -> Quat {
	if quat.is_finite() && quat.length_squared() > MIN_MATRIX_DET {
		quat.normalize()
	} else {
		Quat::IDENTITY
	}
}

/// Resolves an entity's exact current world matrix by walking its local
/// transform and [`Parent`] chain, falling back to [`GlobalTransform`].
pub(super) fn resolve_world_matrix(world: &World, entity: Entity) -> Option<Mat4> {
	let chain = ancestor_chain(world, entity);
	let has_any_transform = chain.iter().any(|&item| {
		local_matrix(world, item).is_some() || world.has_component::<GlobalTransform>(item)
	});

	if !has_any_transform {
		return None;
	}

	let mut matrix = Mat4::IDENTITY;

	for &item in chain.iter().rev() {
		let step = local_matrix(world, item)
			.or_else(|| world.get_component::<GlobalTransform>(item).map(|g| g.0))
			.unwrap_or(Mat4::IDENTITY);
		matrix *= step;
	}

	matrix.is_finite().then_some(matrix)
}

/// Collects `entity` followed by living unique ancestors up to
/// [`MAX_PARENT_DEPTH`] so manual cycles terminate safely.
fn ancestor_chain(world: &World, entity: Entity) -> Vec<Entity> {
	let mut chain = Vec::new();
	let mut cursor = Some(entity);

	while let Some(current) = cursor {
		if chain.len() >= MAX_PARENT_DEPTH || !world.is_alive(current) || chain.contains(&current) {
			break;
		}

		chain.push(current);
		cursor = world.get_component::<Parent>(current).map(|p| p.0);
	}

	chain
}

fn local_matrix(world: &World, entity: Entity) -> Option<Mat4> {
	world
		.get_component::<Transform3d>(entity)
		.map(Transform3d::to_matrix)
		.or_else(|| {
			world
				.get_component::<Transform>(entity)
				.map(|local| Mat4::from_translation(Vec3::from_array(local.position)))
		})
}

/// Safely decomposes a finite invertible `Mat4` into a [`Transform3d`].
pub(super) fn mat4_to_transform3d(matrix: Mat4) -> Option<Transform3d> {
	let det = matrix.determinant();

	if !matrix.is_finite() || !det.is_finite() || det.abs() <= MIN_MATRIX_DET {
		return None;
	}

	let (scale, rotation, translation) = matrix.to_scale_rotation_translation();

	if !scale.is_finite() || !rotation.is_finite() || !translation.is_finite() {
		return None;
	}

	Some(Transform3d {
		translation,
		rotation: normalize_quat_or_identity(rotation),
		scale,
	})
}

/// Safely decomposes a `Mat4` into a [`PartPose`], falling back to identity on
/// degenerate input.
pub(super) fn mat4_to_part_pose(matrix: Mat4) -> PartPose {
	mat4_to_transform3d(matrix).map_or(
		PartPose {
			translation: Vec3::ZERO,
			rotation: Quat::IDENTITY,
			scale: Vec3::ONE,
		},
		|transform| PartPose {
			translation: transform.translation,
			rotation: transform.rotation,
			scale: transform.scale,
		},
	)
}

/// Transforms a multi-part node's vertices into the piece's unscaled
/// rigid-body local frame (world meters relative to `piece_transform`).
pub(super) fn collect_node_body_points(
	asset: &Asset,
	node_idx: usize,
	whole_world: Mat4,
	piece_transform: &Transform3d,
) -> Vec<Vec3> {
	let inv_rot = piece_transform.rotation.conjugate();
	let origin = piece_transform.translation;

	asset
		.part_points(node_idx)
		.into_iter()
		.map(|point| inv_rot * (whole_world.transform_point3(point) - origin))
		.filter(|pt| pt.is_finite())
		.collect()
}

/// Transforms a standalone piece asset's vertices into the piece's unscaled
/// rigid-body local frame (world meters relative to `piece_transform`).
pub(super) fn collect_standalone_body_points(
	asset: &Asset,
	piece_world: Mat4,
	piece_transform: &Transform3d,
) -> Vec<Vec3> {
	let inv_rot = piece_transform.rotation.conjugate();
	let origin = piece_transform.translation;

	asset
		.pieces()
		.flat_map(|piece| piece.triangles())
		.flatten()
		.map(|point| inv_rot * (piece_world.transform_point3(point) - origin))
		.filter(|pt| pt.is_finite())
		.collect()
}

/// Builds the collision geometry, local COM, and volume for one piece.
pub(super) fn build_piece_collider(
	spec: &PartColliderSpec,
	points: &[Vec3],
	layer: u32,
	mask: u32,
) -> DerivedPieceCollider {
	match spec {
		PartColliderSpec::AutoBox => build_auto_box_collider(points, layer, mask),
		PartColliderSpec::AutoSphere => build_auto_sphere_collider(points, layer, mask),
		PartColliderSpec::Primitive { shape, offset } => {
			build_primitive_collider(*shape, *offset, layer, mask)
		}
		PartColliderSpec::Compound(compound) => build_compound_collider(compound),
		PartColliderSpec::Mesh(mesh) => build_mesh_piece_collider(mesh, layer, mask),
	}
}

fn build_auto_box_collider(points: &[Vec3], layer: u32, mask: u32) -> DerivedPieceCollider {
	let (center, half) = points_aabb(points);
	let mut collider = Collider::cuboid(half);
	collider.offset = center;
	collider.layer = layer;
	collider.mask = mask;
	let volume = BOX_VOLUME_FACTOR * half.x * half.y * half.z;

	DerivedPieceCollider {
		collider: DynamicPieceCollider::Primitive(collider),
		static_mesh: None,
		local_com: center,
		volume: volume.max(MIN_PART_VOLUME),
	}
}

fn build_auto_sphere_collider(points: &[Vec3], layer: u32, mask: u32) -> DerivedPieceCollider {
	let (center, half) = points_aabb(points);
	let radius = points
		.iter()
		.map(|pt| pt.distance(center))
		.fold(0.0_f32, f32::max)
		.max(half.max_element())
		.max(MIN_HALF_EXTENT);
	let mut collider = Collider::sphere(radius);
	collider.offset = center;
	collider.layer = layer;
	collider.mask = mask;
	let volume = SPHERE_VOLUME_FACTOR * radius * radius * radius;

	DerivedPieceCollider {
		collider: DynamicPieceCollider::Primitive(collider),
		static_mesh: None,
		local_com: center,
		volume: volume.max(MIN_PART_VOLUME),
	}
}

fn build_primitive_collider(
	shape: ColliderShape,
	offset: Vec3,
	layer: u32,
	mask: u32,
) -> DerivedPieceCollider {
	let clean_offset = sanitize_vec3(offset);
	let clean_shape = sanitize_shape(shape);
	let mut collider = Collider::from_shape(clean_shape);
	collider.offset = clean_offset;
	collider.layer = layer;
	collider.mask = mask;

	DerivedPieceCollider {
		collider: DynamicPieceCollider::Primitive(collider),
		static_mesh: None,
		local_com: clean_offset,
		volume: primitive_volume(clean_shape),
	}
}

fn build_compound_collider(compound: &crate::physics::CompoundCollider) -> DerivedPieceCollider {
	let local_com = sanitize_vec3(compound.center_of_mass());
	let volume: f32 = compound
		.parts
		.iter()
		.map(|part| primitive_volume(part.shape))
		.sum();

	DerivedPieceCollider {
		collider: DynamicPieceCollider::Compound(compound.clone()),
		static_mesh: None,
		local_com,
		volume: volume.max(MIN_PART_VOLUME),
	}
}

fn build_mesh_piece_collider(
	mesh: &Arc<TriangleMesh>,
	layer: u32,
	mask: u32,
) -> DerivedPieceCollider {
	let [low, high] = mesh.corners();
	let center = sanitize_vec3(low.midpoint(high));
	let half = sanitize_vec3((high - low) * HALF).max(Vec3::splat(MIN_HALF_EXTENT));
	let mut collider = Collider::cuboid(half);
	collider.offset = center;
	collider.layer = layer;
	collider.mask = mask;
	let volume = BOX_VOLUME_FACTOR * half.x * half.y * half.z;

	DerivedPieceCollider {
		collider: DynamicPieceCollider::Primitive(collider),
		static_mesh: Some(Arc::clone(mesh)),
		local_com: center,
		volume: volume.max(MIN_PART_VOLUME),
	}
}

fn points_aabb(points: &[Vec3]) -> (Vec3, Vec3) {
	if points.is_empty() {
		return (Vec3::ZERO, Vec3::splat(FALLBACK_HALF_EXTENT));
	}

	let mut low = Vec3::splat(f32::INFINITY);
	let mut high = Vec3::splat(f32::NEG_INFINITY);

	for &point in points {
		low = low.min(point);
		high = high.max(point);
	}

	let center = low.midpoint(high);
	let half = ((high - low) * HALF).max(Vec3::splat(MIN_HALF_EXTENT));

	(center, half)
}

fn sanitize_shape(shape: ColliderShape) -> ColliderShape {
	match shape {
		ColliderShape::Sphere { radius } => ColliderShape::Sphere {
			radius: sanitize_positive(radius, FALLBACK_HALF_EXTENT).max(MIN_HALF_EXTENT),
		},
		ColliderShape::Box { half_extents } => ColliderShape::Box {
			half_extents: Vec3::new(
				sanitize_positive(half_extents.x, FALLBACK_HALF_EXTENT),
				sanitize_positive(half_extents.y, FALLBACK_HALF_EXTENT),
				sanitize_positive(half_extents.z, FALLBACK_HALF_EXTENT),
			)
			.max(Vec3::splat(MIN_HALF_EXTENT)),
		},
		ColliderShape::Capsule {
			radius,
			half_height,
		} => ColliderShape::Capsule {
			radius: sanitize_positive(radius, FALLBACK_HALF_EXTENT).max(MIN_HALF_EXTENT),
			half_height: sanitize_non_negative(half_height),
		},
		ColliderShape::Plane { .. } => ColliderShape::Box {
			half_extents: Vec3::splat(FALLBACK_HALF_EXTENT),
		},
	}
}

fn primitive_volume(shape: ColliderShape) -> f32 {
	match shape {
		ColliderShape::Sphere { radius } => {
			(SPHERE_VOLUME_FACTOR * radius * radius * radius).max(MIN_PART_VOLUME)
		}
		ColliderShape::Box { half_extents } => {
			(BOX_VOLUME_FACTOR * half_extents.x * half_extents.y * half_extents.z)
				.max(MIN_PART_VOLUME)
		}
		ColliderShape::Capsule {
			radius,
			half_height,
		} => {
			let cyl = std::f32::consts::PI * radius * radius * (half_height * DOUBLE);
			let caps = SPHERE_VOLUME_FACTOR * radius * radius * radius;
			(cyl + caps).max(MIN_PART_VOLUME)
		}
		ColliderShape::Plane { .. } => MIN_PART_VOLUME,
	}
}
