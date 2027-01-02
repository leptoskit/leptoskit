//! Low-level geometric queries: posed shapes, segment/triangle closest points,
//! AABB overlap, orthonormal contact tangent basis, and primitive raycasts.

use glam::Quat;
use glam::Vec3;

use super::types::ColliderShape;

/// Squared-length epsilon for degenerate segments and vectors.
const SEGMENT_EPSILON: f32 = 1.0e-8;
/// Direction component threshold below which a ray is treated as parallel.
const RAY_PARALLEL_EPSILON: f32 = 1.0e-7;
/// Threshold for picking an orthogonal reference axis when building a tangent frame.
const TANGENT_REF_THRESHOLD: f32 = 0.85;

/// A primitive shape placed at world position `pos` with unit rotation `rot`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Posed {
	pub pos: Vec3,
	pub rot: Quat,
	pub shape: ColliderShape,
}

/// Returns whether two closed AABBs overlap.
#[inline]
pub(crate) fn aabb_overlaps(min_a: Vec3, max_a: Vec3, min_b: Vec3, max_b: Vec3) -> bool {
	min_a.x <= max_b.x
		&& max_a.x >= min_b.x
		&& min_a.y <= max_b.y
		&& max_a.y >= min_b.y
		&& min_a.z <= max_b.z
		&& max_a.z >= min_b.z
}

/// Endpoints of a capsule's central line segment in world space.
#[inline]
pub(crate) fn capsule_segment(pos: Vec3, rot: Quat, half_height: f32) -> (Vec3, Vec3) {
	let half_axis = rot * Vec3::Y * half_height;
	(pos - half_axis, pos + half_axis)
}

/// World-space local X, Y, Z unit axes of an oriented box.
#[inline]
pub(crate) fn box_axes(rot: Quat) -> [Vec3; 3] {
	[rot * Vec3::X, rot * Vec3::Y, rot * Vec3::Z]
}

/// Deterministic orthonormal tangent pair `(tangent_u, tangent_v)` perpendicular
/// to unit `normal`.
#[inline]
pub(crate) fn contact_tangent_basis(normal: Vec3) -> (Vec3, Vec3) {
	let reference = if normal.y.abs() < TANGENT_REF_THRESHOLD {
		Vec3::Y
	} else {
		Vec3::X
	};
	let tangent_u = normal.cross(reference).normalize_or(Vec3::X);
	let tangent_v = normal.cross(tangent_u).normalize_or(Vec3::Z);
	(tangent_u, tangent_v)
}

/// Closest point on closed segment `[start, end]` to `point`.
#[inline]
pub(crate) fn closest_point_on_segment(start: Vec3, end: Vec3, point: Vec3) -> Vec3 {
	let edge = end - start;
	let denom = edge.length_squared();

	if denom <= SEGMENT_EPSILON {
		return start;
	}

	let fraction = ((point - start).dot(edge) / denom).clamp(0.0, 1.0);
	start + edge * fraction
}

/// Closest pair of points `(on_first, on_second)` between segments
/// `[first_start, first_end]` and `[second_start, second_end]`.
pub(crate) fn closest_points_segments(
	first_start: Vec3,
	first_end: Vec3,
	second_start: Vec3,
	second_end: Vec3,
) -> (Vec3, Vec3) {
	let dir_a = first_end - first_start;
	let dir_b = second_end - second_start;
	let offset = first_start - second_start;
	let len_a = dir_a.dot(dir_a);
	let len_b = dir_b.dot(dir_b);
	let (param_a, param_b) = segment_pair_params(dir_a, dir_b, offset, len_a, len_b);
	(
		first_start + dir_a * param_a,
		second_start + dir_b * param_b,
	)
}

fn segment_pair_params(
	dir_a: Vec3,
	dir_b: Vec3,
	offset: Vec3,
	len_a: f32,
	len_b: f32,
) -> (f32, f32) {
	if len_a <= SEGMENT_EPSILON && len_b <= SEGMENT_EPSILON {
		return (0.0, 0.0);
	}

	let proj_b = dir_b.dot(offset);

	if len_a <= SEGMENT_EPSILON {
		return (0.0, (proj_b / len_b).clamp(0.0, 1.0));
	}

	let proj_a = dir_a.dot(offset);

	if len_b <= SEGMENT_EPSILON {
		return ((-proj_a / len_a).clamp(0.0, 1.0), 0.0);
	}

	let dot_ab = dir_a.dot(dir_b);
	let denom = len_a * len_b - dot_ab * dot_ab;
	let mut frac_a = if denom.abs() > SEGMENT_EPSILON {
		((dot_ab * proj_b - proj_a * len_b) / denom).clamp(0.0, 1.0)
	} else {
		0.0
	};
	let mut frac_b = (dot_ab * frac_a + proj_b) / len_b;

	if frac_b < 0.0 {
		frac_b = 0.0;
		frac_a = (-proj_a / len_a).clamp(0.0, 1.0);
	} else if frac_b > 1.0 {
		frac_b = 1.0;
		frac_a = ((dot_ab - proj_a) / len_a).clamp(0.0, 1.0);
	}

	(frac_a, frac_b)
}

/// Closest point on closed triangle `[vert_a, vert_b, vert_c]` to `point`,
/// using Ericson's Voronoi region test. Also returns `true` when the closest
/// point lies strictly inside the face interior (as opposed to an edge/vertex).
pub(crate) fn closest_point_on_triangle(corners: [Vec3; 3], point: Vec3) -> (Vec3, bool) {
	let [vert_a, vert_b, vert_c] = corners;
	let edge_first = vert_b - vert_a;
	let edge_second = vert_c - vert_a;
	let from_a = point - vert_a;
	let dot_1 = edge_first.dot(from_a);
	let dot_2 = edge_second.dot(from_a);

	if dot_1 <= 0.0 && dot_2 <= 0.0 {
		return (vert_a, false);
	}

	let from_b = point - vert_b;
	let dot_3 = edge_first.dot(from_b);
	let dot_4 = edge_second.dot(from_b);

	if dot_3 >= 0.0 && dot_4 <= dot_3 {
		return (vert_b, false);
	}

	let bary_c = dot_1 * dot_4 - dot_3 * dot_2;

	if bary_c <= 0.0 && dot_1 >= 0.0 && dot_3 <= 0.0 {
		let ratio = dot_1 / (dot_1 - dot_3);
		return (vert_a + edge_first * ratio, false);
	}

	triangle_voronoi_tail(
		corners,
		point,
		edge_first,
		edge_second,
		[dot_1, dot_2, dot_3, dot_4, bary_c],
	)
}

fn triangle_voronoi_tail(
	[vert_a, vert_b, vert_c]: [Vec3; 3],
	point: Vec3,
	edge_first: Vec3,
	edge_second: Vec3,
	dots: [f32; 5],
) -> (Vec3, bool) {
	let [dot_1, dot_2, dot_3, dot_4, bary_c] = dots;
	let from_c = point - vert_c;
	let dot_5 = edge_first.dot(from_c);
	let dot_6 = edge_second.dot(from_c);

	if dot_6 >= 0.0 && dot_5 <= dot_6 {
		return (vert_c, false);
	}

	let bary_b = dot_5 * dot_2 - dot_1 * dot_6;

	if bary_b <= 0.0 && dot_2 >= 0.0 && dot_6 <= 0.0 {
		let ratio = dot_2 / (dot_2 - dot_6);
		return (vert_a + edge_second * ratio, false);
	}

	let bary_a = dot_3 * dot_6 - dot_5 * dot_4;

	if bary_a <= 0.0 && (dot_4 - dot_3) >= 0.0 && (dot_5 - dot_6) >= 0.0 {
		let ratio = (dot_4 - dot_3) / ((dot_4 - dot_3) + (dot_5 - dot_6));
		return (vert_b + (vert_c - vert_b) * ratio, false);
	}

	let inv_sum = 1.0 / (bary_a + bary_b + bary_c).max(SEGMENT_EPSILON);
	let weight_b = bary_b * inv_sum;
	let weight_c = bary_c * inv_sum;
	(
		vert_a + edge_first * weight_b + edge_second * weight_c,
		true,
	)
}

/// Inflates a primitive shape by `radius` for sphere-cast queries.
pub(crate) fn grown(shape: ColliderShape, radius: f32) -> ColliderShape {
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

/// Ray intersection against a posed primitive shape within `[0, max_t]`.
pub(crate) fn ray_vs_shape(
	origin: Vec3,
	dir: Vec3,
	max_t: f32,
	pos: Vec3,
	rot: Quat,
	shape: ColliderShape,
) -> Option<(f32, Vec3)> {
	match shape {
		ColliderShape::Sphere { radius } => ray_vs_sphere(origin, dir, max_t, pos, radius),
		ColliderShape::Box { half_extents } => {
			ray_vs_box(origin, dir, max_t, pos, rot, half_extents)
		}
		ColliderShape::Plane { normal, offset } => ray_vs_plane(origin, dir, max_t, normal, offset),
		ColliderShape::Capsule {
			radius,
			half_height,
		} => ray_vs_capsule(origin, dir, max_t, pos, rot, radius, half_height),
	}
}

fn ray_vs_sphere(
	origin: Vec3,
	dir: Vec3,
	max_t: f32,
	center: Vec3,
	radius: f32,
) -> Option<(f32, Vec3)> {
	let offset = origin - center;
	let half_b = offset.dot(dir);
	let coeff_c = offset.length_squared() - radius * radius;
	let disc = half_b * half_b - coeff_c;

	if disc < 0.0 {
		return None;
	}

	let root = disc.sqrt();
	let hit_t = (-half_b - root).max(0.0);

	if hit_t <= max_t && (-half_b + root) >= 0.0 {
		let hit_point = origin + dir * hit_t;
		Some((hit_t, (hit_point - center).normalize_or(-dir)))
	} else {
		None
	}
}

fn ray_vs_box(
	origin: Vec3,
	dir: Vec3,
	max_t: f32,
	pos: Vec3,
	rot: Quat,
	half_extents: Vec3,
) -> Option<(f32, Vec3)> {
	let inv_rot = rot.conjugate();
	let local_origin = inv_rot * (origin - pos);
	let local_dir = inv_rot * dir;
	let mut t_min = 0.0_f32;
	let mut t_max = max_t;
	let mut hit_normal = Vec3::Y;

	for axis in 0..3 {
		let (next_min, next_max, axis_normal) = ray_slab(
			local_origin[axis],
			local_dir[axis],
			half_extents[axis],
			axis,
			t_min,
			t_max,
		)?;

		if let Some(normal) = axis_normal {
			hit_normal = normal;
		}

		t_min = next_min;
		t_max = next_max;
	}

	Some((t_min, (rot * hit_normal).normalize()))
}

fn ray_slab(
	origin_axis: f32,
	dir_axis: f32,
	half: f32,
	axis: usize,
	t_min: f32,
	t_max: f32,
) -> Option<(f32, f32, Option<Vec3>)> {
	if dir_axis.abs() < RAY_PARALLEL_EPSILON {
		return (origin_axis >= -half && origin_axis <= half).then_some((t_min, t_max, None));
	}

	let inv_dir = 1.0 / dir_axis;
	let mut enter = (-half - origin_axis) * inv_dir;
	let mut exit = (half - origin_axis) * inv_dir;
	let mut sign = -1.0;

	if enter > exit {
		std::mem::swap(&mut enter, &mut exit);
		sign = 1.0;
	}

	let mut normal = None;
	let mut next_min = t_min;

	if enter > t_min {
		next_min = enter;
		let mut candidate = Vec3::ZERO;
		candidate[axis] = sign;
		normal = Some(candidate);
	}

	let next_max = t_max.min(exit);
	(next_min <= next_max).then_some((next_min, next_max, normal))
}

fn ray_vs_plane(
	origin: Vec3,
	dir: Vec3,
	max_t: f32,
	plane_normal: Vec3,
	offset: f32,
) -> Option<(f32, Vec3)> {
	let normal = plane_normal.normalize_or(Vec3::Y);
	let denom = dir.dot(normal);

	if denom.abs() < RAY_PARALLEL_EPSILON {
		return None;
	}

	let hit_t = (offset - origin.dot(normal)) / denom;

	if hit_t >= 0.0 && hit_t <= max_t {
		Some((hit_t, if denom < 0.0 { normal } else { -normal }))
	} else {
		None
	}
}

fn ray_vs_capsule(
	origin: Vec3,
	dir: Vec3,
	max_t: f32,
	pos: Vec3,
	rot: Quat,
	radius: f32,
	half_height: f32,
) -> Option<(f32, Vec3)> {
	let inv_rot = rot.conjugate();
	let local_origin = inv_rot * (origin - pos);
	let local_dir = inv_rot * dir;
	let mut best = ray_vs_capsule_wall(local_origin, local_dir, max_t, rot, radius, half_height);

	for cap_y in [-half_height, half_height] {
		let cap_center = pos + rot * Vec3::new(0.0, cap_y, 0.0);
		let limit = best.map_or(max_t, |(best_t, _)| best_t);

		if let Some((hit_t, normal)) = ray_vs_sphere(origin, dir, limit, cap_center, radius)
			&& best.is_none_or(|(best_t, _)| hit_t < best_t)
		{
			best = Some((hit_t, normal));
		}
	}

	best
}

fn ray_vs_capsule_wall(
	local_origin: Vec3,
	local_dir: Vec3,
	max_t: f32,
	rot: Quat,
	radius: f32,
	half_height: f32,
) -> Option<(f32, Vec3)> {
	let quad_a = local_dir.x * local_dir.x + local_dir.z * local_dir.z;

	if quad_a <= SEGMENT_EPSILON {
		return None;
	}

	let quad_b = local_origin.x * local_dir.x + local_origin.z * local_dir.z;
	let quad_c =
		local_origin.x * local_origin.x + local_origin.z * local_origin.z - radius * radius;
	let disc = quad_b * quad_b - quad_a * quad_c;

	if disc < 0.0 {
		return None;
	}

	let hit_t = (-quad_b - disc.sqrt()) / quad_a;

	if hit_t < 0.0 || hit_t > max_t {
		return None;
	}

	let hit_local = local_origin + local_dir * hit_t;

	if hit_local.y.abs() > half_height {
		return None;
	}

	let local_normal = Vec3::new(hit_local.x, 0.0, hit_local.z).normalize_or(Vec3::X);
	Some((hit_t, (rot * local_normal).normalize()))
}
