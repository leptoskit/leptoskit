//! Continuous point/sphere and segment/capsule sweeps against primitive
//! [`ColliderShape`]s (`Sphere`, `Box`, `Capsule`, `Plane`).

use glam::Quat;
use glam::Vec3;

use super::geometry::AdvanceBounds;
use super::geometry::HALF;
use super::geometry::LocalHit;
use super::geometry::MAX_CA_ITERS;
use super::geometry::SegmentContact;
use super::geometry::SegmentMotion;
use super::geometry::advance_segment_vs_convex;
use super::geometry::ca_hit_tolerance;
use super::geometry::closest_point_on_segment_u;
use super::geometry::closest_points_segment_box;
use super::geometry::closest_points_segments_u;
use crate::physics::ColliderShape;

/// Smallest non-zero squared length accepted in quadratic ray checks.
const RAY_LEN_SQ_MIN: f32 = 1.0e-12;

/// Smallest slab axis component treated as non-parallel in box raycasts.
const SLAB_DIR_MIN: f32 = 1.0e-9;

/// Smallest separation distance from which a surface normal is derived.
const NORMAL_DIST_MIN: f32 = 1.0e-6;

/// Smallest approach speed accepted in point-vs-box corner advancement.
const APPROACH_VEL_MIN: f32 = 1.0e-8;

/// Endpoint tie tolerance when a flat segment meets a plane simultaneously.
const PLANE_TIE_EPS: f32 = 1.0e-5;

/// Linear motion of a point or sphere over `[0, limit]`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PointMotion {
	pub start: Vec3,
	pub end: Vec3,
	pub radius: f32,
	pub limit: f32,
}

impl PointMotion {
	#[inline]
	pub(crate) fn delta(&self) -> Vec3 {
		self.end - self.start
	}
}

/// Rigid pose of a target primitive collider in world space.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TargetPose {
	pub pos: Vec3,
	pub rot: Quat,
}

/// Sweeps a point or sphere against a primitive [`ColliderShape`] in world space.
pub(crate) fn sweep_point_vs_shape(
	motion: PointMotion,
	pose: TargetPose,
	shape: ColliderShape,
) -> Option<LocalHit> {
	match shape {
		ColliderShape::Sphere { radius } => sweep_point_vs_sphere(motion, pose.pos, radius),
		ColliderShape::Plane { normal, offset } => sweep_point_vs_plane(motion, normal, offset),
		ColliderShape::Box { half_extents } => sweep_point_vs_box(motion, pose, half_extents),
		ColliderShape::Capsule {
			radius,
			half_height,
		} => sweep_point_vs_capsule(motion, pose, radius, half_height),
	}
}

/// Sweeps a line segment or capsule against a primitive [`ColliderShape`] in world space.
pub(crate) fn sweep_segment_vs_shape(
	motion: &SegmentMotion,
	pose: TargetPose,
	shape: ColliderShape,
) -> Option<LocalHit> {
	match shape {
		ColliderShape::Plane { normal, offset } => sweep_segment_vs_plane(motion, normal, offset),
		ColliderShape::Sphere { radius } => sweep_segment_vs_sphere(motion, pose.pos, radius),
		ColliderShape::Capsule {
			radius,
			half_height,
		} => sweep_segment_vs_capsule(motion, pose, radius, half_height),
		ColliderShape::Box { half_extents } => sweep_segment_vs_box(motion, pose, half_extents),
	}
}

fn sweep_point_vs_sphere(motion: PointMotion, center: Vec3, target_r: f32) -> Option<LocalHit> {
	let sum_r = motion.radius + target_r;
	let offset = motion.start - center;
	let delta = motion.delta();

	if offset.length_squared() <= sum_r * sum_r {
		let normal = offset.normalize_or((-delta).normalize_or(Vec3::Y));

		return Some(LocalHit {
			frac: 0.0,
			seg_u: 0.0,
			point: center + normal * target_r,
			normal,
		});
	}

	let frac = ray_sphere_entry(offset, delta, sum_r, motion.limit)?;
	let hit_pos = motion.start + delta * frac;
	let normal = (hit_pos - center).normalize_or(Vec3::Y);

	Some(LocalHit {
		frac,
		seg_u: 0.0,
		point: center + normal * target_r,
		normal,
	})
}

fn ray_sphere_entry(offset: Vec3, delta: Vec3, radius: f32, limit: f32) -> Option<f32> {
	let quad_a = delta.length_squared();

	if quad_a <= RAY_LEN_SQ_MIN {
		return None;
	}

	let half_b = offset.dot(delta);
	let quad_c = offset.length_squared() - radius * radius;
	let disc = half_b * half_b - quad_a * quad_c;

	if disc < 0.0 {
		return None;
	}

	let frac = (-half_b - disc.sqrt()) / quad_a;
	(0.0..=limit).contains(&frac).then_some(frac)
}

fn sweep_point_vs_plane(motion: PointMotion, normal: Vec3, offset: f32) -> Option<LocalHit> {
	let unit_n = normal.normalize_or(Vec3::Y);
	let dist_start = motion.start.dot(unit_n) - offset;

	if dist_start <= motion.radius {
		return Some(LocalHit {
			frac: 0.0,
			seg_u: 0.0,
			point: motion.start - unit_n * dist_start,
			normal: unit_n,
		});
	}

	let dist_end = motion.end.dot(unit_n) - offset;
	let denom = dist_start - dist_end;

	if denom <= RAY_LEN_SQ_MIN {
		return None;
	}

	let frac = (dist_start - motion.radius) / denom;

	if !(0.0..=motion.limit).contains(&frac) {
		return None;
	}

	let center = motion.start.lerp(motion.end, frac);

	Some(LocalHit {
		frac,
		seg_u: 0.0,
		point: center - unit_n * motion.radius,
		normal: unit_n,
	})
}

/// Exact Minkowski sphere-vs-OBB sweep: checks initial overlap, solves flat
/// faces via an inflated slab test, and advances rounded edge/corner regions.
fn sweep_point_vs_box(motion: PointMotion, pose: TargetPose, half: Vec3) -> Option<LocalHit> {
	let inv_rot = pose.rot.conjugate();
	let local_start = inv_rot * (motion.start - pose.pos);
	let local_delta = inv_rot * motion.delta();

	let clamped = local_start.clamp(-half, half);
	let diff = local_start - clamped;

	if diff.length_squared() <= motion.radius * motion.radius {
		let (local_pt, local_n) = box_overlap_contact(local_start, clamped, diff, half);

		return Some(world_box_hit(pose, [0.0, 0.0], local_pt, local_n));
	}

	let (enter_t, face_n) = ray_aabb_slab(
		local_start,
		local_delta,
		half + Vec3::splat(motion.radius),
		motion.limit,
	)?;
	let entry_pos = local_start + local_delta * enter_t;

	if motion.radius <= 0.0 {
		return Some(world_box_hit(pose, [enter_t, 0.0], entry_pos, face_n));
	}

	let outside = usize::from(entry_pos.x.abs() > half.x)
		+ usize::from(entry_pos.y.abs() > half.y)
		+ usize::from(entry_pos.z.abs() > half.z);

	if outside <= 1 {
		let local_pt = entry_pos - face_n * motion.radius;

		return Some(world_box_hit(pose, [enter_t, 0.0], local_pt, face_n));
	}

	let (frac, local_pt, local_n) = point_box_ca(
		local_start,
		local_delta,
		half,
		motion.radius,
		[enter_t, motion.limit],
	)?;

	Some(world_box_hit(pose, [frac, 0.0], local_pt, local_n))
}

fn world_box_hit(pose: TargetPose, params: [f32; 2], local_pt: Vec3, local_n: Vec3) -> LocalHit {
	LocalHit {
		frac: params[0],
		seg_u: params[1],
		point: pose.pos + pose.rot * local_pt,
		normal: (pose.rot * local_n).normalize_or(Vec3::Y),
	}
}

/// Computes the surface contact point and outward face normal when a point
/// starts inside or touching an axis-aligned box `[-half, half]`.
fn box_overlap_contact(point: Vec3, clamped: Vec3, diff: Vec3, half: Vec3) -> (Vec3, Vec3) {
	if diff.length_squared() > RAY_LEN_SQ_MIN {
		return (clamped, diff.normalize());
	}

	let dists = half - point.abs();

	if dists.x <= dists.y && dists.x <= dists.z {
		let sign = if point.x >= 0.0 { 1.0 } else { -1.0 };

		return (Vec3::new(sign * half.x, point.y, point.z), Vec3::X * sign);
	}

	if dists.y <= dists.z {
		let sign = if point.y >= 0.0 { 1.0 } else { -1.0 };

		return (Vec3::new(point.x, sign * half.y, point.z), Vec3::Y * sign);
	}

	let sign = if point.z >= 0.0 { 1.0 } else { -1.0 };
	(Vec3::new(point.x, point.y, sign * half.z), Vec3::Z * sign)
}

/// Standard Kay–Kajiya slab intersection for ray `origin + delta * t` in
/// `[0, limit]` against `[-half, half]`, tracking the entering face normal.
fn ray_aabb_slab(origin: Vec3, delta: Vec3, half: Vec3, limit: f32) -> Option<(f32, Vec3)> {
	let mut min_t = 0.0_f32;
	let mut max_t = limit;
	let mut hit_normal = Vec3::Y;

	for axis in 0..3 {
		let coord = origin[axis];
		let step = delta[axis];
		let extent = half[axis];

		if step.abs() < SLAB_DIR_MIN {
			if coord < -extent || coord > extent {
				return None;
			}

			continue;
		}

		let (enter, leave, sign) = slab_interval(coord, step, extent);

		if enter > min_t {
			min_t = enter;
			hit_normal = axis_normal(axis, sign);
		}

		max_t = max_t.min(leave);

		if min_t > max_t {
			return None;
		}
	}

	Some((min_t, hit_normal))
}

fn slab_interval(coord: f32, step: f32, extent: f32) -> (f32, f32, f32) {
	let inv = 1.0 / step;
	let first = (-extent - coord) * inv;
	let second = (extent - coord) * inv;

	if first <= second {
		(first, second, -1.0)
	} else {
		(second, first, 1.0)
	}
}

fn axis_normal(axis: usize, sign: f32) -> Vec3 {
	let mut normal = Vec3::ZERO;
	normal[axis] = sign;
	normal
}

/// Conservative advancement for a moving sphere entering an OBB's rounded edge
/// or corner Voronoi region.
fn point_box_ca(
	start: Vec3,
	delta: Vec3,
	half: Vec3,
	radius: f32,
	range: [f32; 2],
) -> Option<(f32, Vec3, Vec3)> {
	let hit_tol = ca_hit_tolerance(radius);
	let mut frac = range[0];
	let limit = range[1];
	let mut last_normal = Vec3::Y;

	for _ in 0..MAX_CA_ITERS {
		let point = start + delta * frac;
		let clamped = point.clamp(-half, half);
		let diff = point - clamped;
		let dist = diff.length();

		if dist <= radius + hit_tol {
			let normal = select_box_ca_normal(diff, dist, last_normal);

			return Some((frac, clamped, normal));
		}

		let normal = diff / dist;
		last_normal = normal;
		let approach = -delta.dot(normal);

		if approach <= APPROACH_VEL_MIN {
			return None;
		}

		frac += (dist - radius) / approach;

		if frac > limit {
			return None;
		}
	}

	None
}

fn select_box_ca_normal(diff: Vec3, dist: f32, last_normal: Vec3) -> Vec3 {
	if dist > NORMAL_DIST_MIN {
		diff / dist
	} else {
		last_normal
	}
}

fn sweep_point_vs_capsule(
	motion: PointMotion,
	pose: TargetPose,
	cap_r: f32,
	half_height: f32,
) -> Option<LocalHit> {
	let inv_rot = pose.rot.conjugate();
	let local_start = inv_rot * (motion.start - pose.pos);
	let local_delta = inv_rot * motion.delta();
	let sum_r = motion.radius + cap_r;

	let clamped_y = local_start.y.clamp(-half_height, half_height);
	let axis_pt = Vec3::new(0.0, clamped_y, 0.0);
	let diff = local_start - axis_pt;

	if diff.length_squared() <= sum_r * sum_r {
		let local_n = diff.normalize_or((-local_delta).normalize_or(Vec3::X));
		let local_pt = axis_pt + local_n * cap_r;

		return Some(world_box_hit(pose, [0.0, 0.0], local_pt, local_n));
	}

	let (frac, local_n) =
		ray_capsule_entry(local_start, local_delta, sum_r, half_height, motion.limit)?;
	let local_pt = local_start + local_delta * frac - local_n * motion.radius;

	Some(world_box_hit(pose, [frac, 0.0], local_pt, local_n))
}

/// Exact ray intersection against the cylindrical wall and both hemispherical
/// endcaps of a local Y-aligned capsule.
fn ray_capsule_entry(
	start: Vec3,
	delta: Vec3,
	radius: f32,
	half_height: f32,
	limit: f32,
) -> Option<(f32, Vec3)> {
	let mut best = ray_cylinder_wall_entry(start, delta, radius, half_height, limit);

	for cap_y in [-half_height, half_height] {
		let cap = Vec3::new(0.0, cap_y, 0.0);
		let cap_limit = best.map_or(limit, |(best_frac, _)| best_frac);

		if let Some(frac) = ray_sphere_entry(start - cap, delta, radius, cap_limit)
			&& best.is_none_or(|(best_frac, _)| frac < best_frac)
		{
			let hit_pos = start + delta * frac;
			best = Some((frac, (hit_pos - cap).normalize_or(Vec3::Y)));
		}
	}

	best
}

fn ray_cylinder_wall_entry(
	start: Vec3,
	delta: Vec3,
	radius: f32,
	half_height: f32,
	limit: f32,
) -> Option<(f32, Vec3)> {
	let quad_a = delta.x * delta.x + delta.z * delta.z;

	if quad_a <= RAY_LEN_SQ_MIN {
		return None;
	}

	let half_b = start.x * delta.x + start.z * delta.z;
	let quad_c = start.x * start.x + start.z * start.z - radius * radius;
	let disc = half_b * half_b - quad_a * quad_c;

	if disc < 0.0 {
		return None;
	}

	let frac = (-half_b - disc.sqrt()) / quad_a;

	if !(0.0..=limit).contains(&frac) {
		return None;
	}

	let hit_pos = start + delta * frac;

	if hit_pos.y.abs() > half_height {
		return None;
	}

	let normal = Vec3::new(hit_pos.x, 0.0, hit_pos.z).normalize_or(Vec3::X);
	Some((frac, normal))
}

fn sweep_segment_vs_plane(motion: &SegmentMotion, normal: Vec3, offset: f32) -> Option<LocalHit> {
	let unit_n = normal.normalize_or(Vec3::Y);
	let dist_a = motion.start_a.dot(unit_n) - offset;
	let dist_b = motion.start_b.dot(unit_n) - offset;

	if dist_a <= motion.radius || dist_b <= motion.radius {
		return Some(initial_segment_plane_hit(motion, unit_n, dist_a, dist_b));
	}

	let hit_a = sweep_point_vs_plane(
		PointMotion {
			start: motion.start_a,
			end: motion.start_a + motion.delta_a,
			radius: motion.radius,
			limit: motion.limit,
		},
		unit_n,
		offset,
	);
	let hit_b = sweep_point_vs_plane(
		PointMotion {
			start: motion.start_b,
			end: motion.start_b + motion.delta_b,
			radius: motion.radius,
			limit: motion.limit,
		},
		unit_n,
		offset,
	)
	.map(|mut hit| {
		hit.seg_u = 1.0;
		hit
	});

	merge_endpoint_plane_hits(hit_a, hit_b, unit_n)
}

fn initial_segment_plane_hit(
	motion: &SegmentMotion,
	unit_n: Vec3,
	dist_a: f32,
	dist_b: f32,
) -> LocalHit {
	let (seg_u, point, depth) = if (dist_a - dist_b).abs() <= PLANE_TIE_EPS {
		(
			HALF,
			motion.start_a.midpoint(motion.start_b),
			f32::midpoint(dist_a, dist_b),
		)
	} else if dist_a < dist_b {
		(0.0, motion.start_a, dist_a)
	} else {
		(1.0, motion.start_b, dist_b)
	};

	LocalHit {
		frac: 0.0,
		seg_u,
		point: point - unit_n * depth,
		normal: unit_n,
	}
}

fn merge_endpoint_plane_hits(
	hit_a: Option<LocalHit>,
	hit_b: Option<LocalHit>,
	unit_n: Vec3,
) -> Option<LocalHit> {
	match (hit_a, hit_b) {
		(Some(first), Some(second)) => Some(earlier_plane_hit(first, second, unit_n)),
		(Some(first), None) => Some(first),
		(None, Some(second)) => Some(second),
		(None, None) => None,
	}
}

fn earlier_plane_hit(first: LocalHit, second: LocalHit, unit_n: Vec3) -> LocalHit {
	if (first.frac - second.frac).abs() <= PLANE_TIE_EPS {
		return LocalHit {
			frac: first.frac.min(second.frac),
			seg_u: HALF,
			point: first.point.midpoint(second.point),
			normal: unit_n,
		};
	}

	if first.frac < second.frac {
		first
	} else {
		second
	}
}

fn sweep_segment_vs_sphere(
	motion: &SegmentMotion,
	center: Vec3,
	target_r: f32,
) -> Option<LocalHit> {
	let sum_r = motion.radius + target_r;
	let bounds = AdvanceBounds {
		bound_center: center,
		bound_radius: sum_r,
		sum_radius: sum_r,
		fallback_normal: Vec3::Y,
	};
	let (frac, seg_u, contact, last_normal) =
		advance_segment_vs_convex(motion, bounds, |seg_a, seg_b| {
			let (on_seg, local_u) = closest_point_on_segment_u(seg_a, seg_b, center);
			SegmentContact {
				seg_u: local_u,
				on_seg,
				on_target: center,
				dist: on_seg.distance(center),
			}
		})?;
	let normal = resolve_radial_normal(
		contact,
		frac,
		last_normal,
		-motion.point_delta(seg_u),
		Vec3::Y,
	);

	Some(LocalHit {
		frac,
		seg_u,
		point: center + normal * target_r,
		normal,
	})
}

fn sweep_segment_vs_capsule(
	motion: &SegmentMotion,
	pose: TargetPose,
	cap_r: f32,
	half_height: f32,
) -> Option<LocalHit> {
	let up = pose.rot * Vec3::Y * half_height;
	let cap_a = pose.pos - up;
	let cap_b = pose.pos + up;
	let sum_r = motion.radius + cap_r;
	let bounds = AdvanceBounds {
		bound_center: pose.pos,
		bound_radius: half_height + sum_r,
		sum_radius: sum_r,
		fallback_normal: Vec3::X,
	};

	let (frac, seg_u, contact, last_normal) =
		advance_segment_vs_convex(motion, bounds, |seg_a, seg_b| {
			let (local_u, on_seg, on_cap) = closest_points_segments_u(seg_a, seg_b, cap_a, cap_b);
			SegmentContact {
				seg_u: local_u,
				on_seg,
				on_target: on_cap,
				dist: on_seg.distance(on_cap),
			}
		})?;
	let normal = resolve_radial_normal(
		contact,
		frac,
		last_normal,
		-motion.point_delta(seg_u),
		Vec3::X,
	);

	Some(LocalHit {
		frac,
		seg_u,
		point: contact.on_target + normal * cap_r,
		normal,
	})
}

fn resolve_radial_normal(
	contact: SegmentContact,
	frac: f32,
	last_normal: Vec3,
	oppose_vel: Vec3,
	fallback: Vec3,
) -> Vec3 {
	if contact.dist > NORMAL_DIST_MIN {
		return (contact.on_seg - contact.on_target) / contact.dist;
	}

	if frac > 0.0 {
		return last_normal;
	}

	oppose_vel.normalize_or(fallback)
}

fn sweep_segment_vs_box(motion: &SegmentMotion, pose: TargetPose, half: Vec3) -> Option<LocalHit> {
	let inv_rot = pose.rot.conjugate();
	let local_motion = SegmentMotion {
		start_a: inv_rot * (motion.start_a - pose.pos),
		start_b: inv_rot * (motion.start_b - pose.pos),
		delta_a: inv_rot * motion.delta_a,
		delta_b: inv_rot * motion.delta_b,
		radius: motion.radius,
		limit: motion.limit,
	};
	let bounds = AdvanceBounds {
		bound_center: Vec3::ZERO,
		bound_radius: half.length() + motion.radius,
		sum_radius: motion.radius,
		fallback_normal: Vec3::Y,
	};

	let (frac, seg_u, contact, last_normal) =
		advance_segment_vs_convex(&local_motion, bounds, |seg_a, seg_b| {
			closest_points_segment_box(seg_a, seg_b, half)
		})?;
	let (local_pt, local_n) = resolve_box_contact(contact, frac, last_normal, half);

	Some(world_box_hit(pose, [frac, seg_u], local_pt, local_n))
}

fn resolve_box_contact(
	contact: SegmentContact,
	frac: f32,
	last_normal: Vec3,
	half: Vec3,
) -> (Vec3, Vec3) {
	if contact.dist > NORMAL_DIST_MIN {
		return (
			contact.on_target,
			(contact.on_seg - contact.on_target) / contact.dist,
		);
	}

	if frac > 0.0 {
		return (contact.on_target, last_normal);
	}

	box_overlap_contact(
		contact.on_seg,
		contact.on_target,
		contact.on_seg - contact.on_target,
		half,
	)
}
