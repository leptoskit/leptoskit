//! Continuous sweeps against [`TriangleMesh`] BVHs and top-level dispatch over
//! [`Placed`] colliders.

use glam::Quat;
use glam::Vec3;

use super::geometry::HALF;
use super::geometry::LocalHit;
use super::geometry::SegmentMotion;
use super::motion::PreparedSweep;
use super::motion::SubSweep;
use super::primitive::PointMotion;
use super::primitive::TargetPose;
use super::primitive::sweep_point_vs_shape;
use super::primitive::sweep_segment_vs_shape;
use super::triangle::sweep_segment_vs_triangle;
use crate::collider_index::Form;
use crate::collider_index::Placed;
use crate::collider_index::Sweep;
use crate::physics::ColliderShape;
use crate::triangle_mesh::TriangleMesh;

/// Extra margin on the BVH candidate envelope so grazing triangles are never
/// skipped by floating-point rounding.
const ENVELOPE_SLACK: f32 = 2.0e-3;

/// Squared quaternion norm below which a collider rotation defaults to identity.
const QUAT_NORM_SQ_MIN: f32 = 1.0e-12;

/// Smallest displacement treated as non-stationary in point sweeps.
const MOVE_DIST_MIN: f32 = 1.0e-7;

/// Smallest direction length used for normalizing an envelope axis.
const ENVELOPE_DIST_MIN: f32 = 1.0e-6;

/// World-space hit candidate returned by testing one [`Placed`] collider.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlacedHit {
	pub time_frac: f32,
	pub seg_u: f32,
	pub point: Vec3,
	pub normal: Vec3,
	pub triangle: Option<u32>,
}

/// Tests `sweep` against `placed` up to global time `max_t`.
pub(crate) fn test_placed(sweep: &PreparedSweep, placed: &Placed, max_t: f32) -> Option<PlacedHit> {
	if !placed.at.is_finite() || !placed.turn.is_finite() {
		return None;
	}

	let rot = if placed.turn.length_squared() > QUAT_NORM_SQ_MIN {
		placed.turn.normalize()
	} else {
		Quat::IDENTITY
	};
	let pose = TargetPose {
		pos: placed.at,
		rot,
	};

	match &placed.form {
		Form::Shape(shape) => test_shape(sweep, placed, pose, *shape, max_t),
		Form::Mesh(mesh) => test_mesh(sweep, placed, pose, mesh, max_t),
	}
}

/// Walks chronological sub-sweeps against a primitive shape, pruning any
/// sub-interval beyond `max_t` or outside the collider's AABB.
fn test_shape(
	sweep: &PreparedSweep,
	placed: &Placed,
	pose: TargetPose,
	shape: ColliderShape,
	max_t: f32,
) -> Option<PlacedHit> {
	let is_plane = matches!(shape, ColliderShape::Plane { .. });

	for step in sweep.steps() {
		if step.start_t > max_t {
			break;
		}

		if !is_plane && !step.overlaps_aabb(placed.lowest, placed.highest) {
			continue;
		}

		let limit = step.local_limit(max_t);

		if let Some(hit) = test_shape_step(sweep, step, limit, pose, shape) {
			return to_placed_hit(step, hit, max_t, None);
		}
	}

	None
}

fn to_placed_hit(
	step: &SubSweep,
	local: LocalHit,
	max_t: f32,
	triangle: Option<u32>,
) -> Option<PlacedHit> {
	let time_frac = step.global_t(local.frac);

	(time_frac <= max_t).then_some(PlacedHit {
		time_frac,
		seg_u: local.seg_u,
		point: local.point,
		normal: local.normal,
		triangle,
	})
}

fn test_shape_step(
	sweep: &PreparedSweep,
	step: &SubSweep,
	limit: f32,
	pose: TargetPose,
	shape: ColliderShape,
) -> Option<LocalHit> {
	if sweep.is_point {
		let motion = PointMotion {
			start: step.start_a,
			end: step.end_a,
			radius: sweep.radius,
			limit,
		};

		return sweep_point_vs_shape(motion, pose, shape);
	}

	let motion = SegmentMotion {
		start_a: step.start_a,
		start_b: step.start_b,
		delta_a: step.end_a - step.start_a,
		delta_b: step.end_b - step.start_b,
		radius: sweep.radius,
		limit,
	};

	sweep_segment_vs_shape(&motion, pose, shape)
}

/// Walks chronological sub-sweeps against a `TriangleMesh` in mesh-local space,
/// transforming the earliest hit back to world space.
fn test_mesh(
	sweep: &PreparedSweep,
	placed: &Placed,
	pose: TargetPose,
	mesh: &TriangleMesh,
	max_t: f32,
) -> Option<PlacedHit> {
	let inv_rot = pose.rot.conjugate();
	let mesh_bounds = mesh.corners();

	for step in sweep.steps() {
		if step.start_t > max_t {
			break;
		}

		if !step.overlaps_aabb(placed.lowest, placed.highest) {
			continue;
		}

		let limit = step.local_limit(max_t);
		let found = test_mesh_step(sweep, step, limit, pose.pos, inv_rot, mesh, mesh_bounds);

		if let Some((local, tri)) = found {
			let world_local = LocalHit {
				point: pose.pos + pose.rot * local.point,
				normal: (pose.rot * local.normal).normalize_or(Vec3::Y),
				..local
			};

			return to_placed_hit(step, world_local, max_t, Some(tri));
		}
	}

	None
}

fn test_mesh_step(
	sweep: &PreparedSweep,
	step: &SubSweep,
	limit: f32,
	origin: Vec3,
	inv_rot: Quat,
	mesh: &TriangleMesh,
	mesh_bounds: [Vec3; 2],
) -> Option<(LocalHit, u32)> {
	let local_start_a = inv_rot * (step.start_a - origin);
	let local_end_a = inv_rot * (step.end_a - origin);

	if sweep.is_point {
		let motion = PointMotion {
			start: local_start_a,
			end: local_end_a,
			radius: sweep.radius,
			limit,
		};

		return sweep_point_vs_mesh(motion, mesh, mesh_bounds);
	}

	let local_start_b = inv_rot * (step.start_b - origin);
	let local_end_b = inv_rot * (step.end_b - origin);
	let motion = SegmentMotion {
		start_a: local_start_a,
		start_b: local_start_b,
		delta_a: local_end_a - local_start_a,
		delta_b: local_end_b - local_start_b,
		radius: sweep.radius,
		limit,
	};

	sweep_segment_vs_mesh(&motion, mesh, mesh_bounds)
}

fn sweep_point_vs_mesh(
	motion: PointMotion,
	mesh: &TriangleMesh,
	[mesh_low, mesh_high]: [Vec3; 2],
) -> Option<(LocalHit, u32)> {
	let pad = Vec3::splat(motion.radius + ENVELOPE_SLACK);
	let end_pt = motion.start.lerp(motion.end, motion.limit);

	if !aabb_overlaps(
		motion.start.min(end_pt) - pad,
		motion.start.max(end_pt) + pad,
		mesh_low,
		mesh_high,
	) {
		return None;
	}

	let delta = motion.delta();
	let dist = delta.length();

	if dist <= MOVE_DIST_MIN {
		return stationary_sphere_vs_mesh(motion.start, motion.radius, mesh);
	}

	let query = Sweep::new(motion.start, delta / dist, motion.radius);
	let touch = mesh.first(&query, dist * motion.limit)?;
	let frac = (touch.distance / dist).clamp(0.0, motion.limit);
	let center = motion.start + delta * frac;

	Some((
		LocalHit {
			frac,
			seg_u: 0.0,
			point: center - touch.normal * motion.radius,
			normal: touch.normal,
		},
		touch.triangle,
	))
}

fn stationary_sphere_vs_mesh(
	center: Vec3,
	radius: f32,
	mesh: &TriangleMesh,
) -> Option<(LocalHit, u32)> {
	if radius <= 0.0 {
		return None;
	}

	let query = Sweep::new(center, Vec3::X, radius);
	let touch = mesh.first(&query, 0.0)?;

	Some((
		LocalHit {
			frac: 0.0,
			seg_u: 0.0,
			point: center - touch.normal * radius,
			normal: touch.normal,
		},
		touch.triangle,
	))
}

/// Sweeps a local-space segment against a `TriangleMesh` by enclosing it in a
/// tight swept-ball BVH query and testing each candidate triangle exactly.
fn sweep_segment_vs_mesh(
	motion: &SegmentMotion,
	mesh: &TriangleMesh,
	[mesh_low, mesh_high]: [Vec3; 2],
) -> Option<(LocalHit, u32)> {
	let (end_a, end_b) = motion.segment_at(motion.limit);
	let pad = Vec3::splat(motion.radius + ENVELOPE_SLACK);
	let sub_bounds = [
		motion.start_a.min(motion.start_b).min(end_a).min(end_b) - pad,
		motion.start_a.max(motion.start_b).max(end_a).max(end_b) + pad,
	];

	if !aabb_overlaps(sub_bounds[0], sub_bounds[1], mesh_low, mesh_high) {
		return None;
	}

	let (env_sweep, env_dist, prunes_by_time) = build_mesh_envelope(
		[motion.start_a, motion.start_b],
		[end_a, end_b],
		motion.radius,
	);

	let mut best_frac = motion.limit;
	let mut best: Option<(LocalHit, u32)> = None;
	let limit_safe = motion.limit.max(ENVELOPE_DIST_MIN);

	mesh.along(&env_sweep, env_dist, |touch| {
		let candidate = test_mesh_triangle(motion, best_frac, sub_bounds, mesh, touch.triangle);

		if let Some(hit) = candidate
			&& is_earlier_triangle_hit(hit.frac, touch.triangle, best)
		{
			best_frac = hit.frac;
			best = Some((hit, touch.triangle));
		}

		if prunes_by_time {
			env_dist * (best_frac / limit_safe).min(1.0)
		} else {
			env_dist
		}
	});

	best
}

fn test_mesh_triangle(
	motion: &SegmentMotion,
	best_frac: f32,
	sub_bounds: [Vec3; 2],
	mesh: &TriangleMesh,
	triangle: u32,
) -> Option<LocalHit> {
	let corners = mesh.triangle(triangle)?;
	let tri_low = corners[0].min(corners[1]).min(corners[2]);
	let tri_high = corners[0].max(corners[1]).max(corners[2]);

	if !aabb_overlaps(sub_bounds[0], sub_bounds[1], tri_low, tri_high) {
		return None;
	}

	let bounded = SegmentMotion {
		limit: best_frac,
		..*motion
	};

	sweep_segment_vs_triangle(&bounded, corners)
}

fn is_earlier_triangle_hit(frac: f32, triangle: u32, best: Option<(LocalHit, u32)>) -> bool {
	best.is_none_or(|(prev, prev_tri)| {
		frac < prev.frac || (frac == prev.frac && triangle < prev_tri)
	})
}

/// Builds a tight enclosing swept-ball query for `TriangleMesh::along`.
///
/// Chooses the smaller cross-section radius between sweeping along the
/// segment's motion (prunable chronologically) and sweeping along the blade's
/// own axis.
fn build_mesh_envelope(start: [Vec3; 2], end: [Vec3; 2], radius: f32) -> (Sweep, f32, bool) {
	let max_len = start[0].distance(start[1]).max(end[0].distance(end[1]));
	let max_disp = start[0].distance(end[0]).max(start[1].distance(end[1]));

	if max_len <= max_disp {
		let mid_start = start[0].midpoint(start[1]);
		let mid_end = end[0].midpoint(end[1]);
		let (way, dist) = direction_and_length(mid_end - mid_start);
		let env_rad = HALF * max_len + radius + ENVELOPE_SLACK;

		return (
			Sweep::new(mid_start, way, env_rad),
			dist,
			dist > ENVELOPE_DIST_MIN,
		);
	}

	let mid_a = start[0].midpoint(end[0]);
	let mid_b = start[1].midpoint(end[1]);
	let (way, dist) = direction_and_length(mid_b - mid_a);
	let env_rad = HALF * max_disp + radius + ENVELOPE_SLACK;

	(Sweep::new(mid_a, way, env_rad), dist, false)
}

fn direction_and_length(delta: Vec3) -> (Vec3, f32) {
	let dist = delta.length();

	if dist > ENVELOPE_DIST_MIN {
		(delta / dist, dist)
	} else {
		(Vec3::X, 0.0)
	}
}

#[inline]
fn aabb_overlaps(min_a: Vec3, max_a: Vec3, min_b: Vec3, max_b: Vec3) -> bool {
	min_a.cmple(max_b).all() && max_a.cmpge(min_b).all()
}
