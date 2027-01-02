//! Exact continuous swept-segment intersection against static triangles
//! (closed-form analytic for zero-radius blades and conservative advancement
//! for capsule shafts).

use glam::Vec3;

use super::geometry::AdvanceBounds;
use super::geometry::DENOM_EPS;
use super::geometry::HALF;
use super::geometry::LocalHit;
use super::geometry::SegmentContact;
use super::geometry::SegmentMotion;
use super::geometry::advance_segment_vs_convex;
use super::geometry::closest_point_on_segment_u;
use super::geometry::closest_points_segment_triangle;
use super::geometry::closest_points_segments_u;
use super::geometry::segment_intersects_triangle;
use super::geometry::triangle_edges;

/// Smallest non-zero normal squared length accepted for a triangle.
const TRI_NORMAL_SQ_MIN: f32 = 1.0e-18;

/// Barycentric and edge-crossing slack for floating-point boundaries.
const BARY_SLACK: f32 = 1.0e-5;

/// Squared distance threshold for coplanar vertex-segment crossing.
const COPLANAR_VERT_DIST_SQ: f32 = 1.0e-8;

/// Smallest normal-velocity dot product used to orient a triangle normal.
const NORMAL_APPROACH_MIN: f32 = 1.0e-7;

/// Smallest separation distance from which a contact normal can be derived.
const NORMAL_DIST_MIN: f32 = 1.0e-6;

/// Threshold for classifying a quadratic leading coefficient as linear.
const QUAD_LINEAR_EPS: f32 = 1.0e-10;

/// Discriminant negative slack for nearly tangent quadratic roots.
const QUAD_DISC_EPS: f32 = 1.0e-9;

/// Coplanarity threshold for moving segment against a static triangle edge.
const COPLANAR_TRIPLE_EPS: f32 = 1.0e-9;

/// Relative tolerance scale for checking edge-crossing quadratic roots.
const EDGE_ROOT_TOL_SCALE: f32 = 1.0e-4;

/// Maximum absolute tolerance for edge-crossing quadratic roots (metres).
const EDGE_ROOT_TOL_MAX: f32 = 2.0e-3;

/// Quadratic discriminant multiplier (`4ac`).
const FOUR: f32 = 4.0;

/// Reciprocal of triangle vertex count for centroid computation.
const THIRD: f32 = 1.0 / 3.0;

/// Exact continuous sweep of linear segment `motion` against static triangle `tri`.
pub(crate) fn sweep_segment_vs_triangle(
	motion: &SegmentMotion,
	tri: [Vec3; 3],
) -> Option<LocalHit> {
	let tri_n = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
	let normal_sq = tri_n.length_squared();

	if normal_sq <= TRI_NORMAL_SQ_MIN {
		return None;
	}

	if plane_rejects_sweep(motion, tri[0], tri_n) {
		return None;
	}

	let unit_n = tri_n * normal_sq.sqrt().recip();

	if motion.radius <= 0.0 {
		sweep_segment_vs_triangle_zero(motion, tri, tri_n, unit_n)
	} else {
		sweep_segment_vs_triangle_ca(motion, tri, tri_n, unit_n)
	}
}

fn plane_rejects_sweep(motion: &SegmentMotion, vertex: Vec3, tri_n: Vec3) -> bool {
	let (end_a, end_b) = motion.segment_at(motion.limit);
	let heights = [
		(motion.start_a - vertex).dot(tri_n),
		(motion.start_b - vertex).dot(tri_n),
		(end_a - vertex).dot(tri_n),
		(end_b - vertex).dot(tri_n),
	];
	let pad = (motion.radius + BARY_SLACK) * tri_n.length();

	heights.iter().all(|&height| height > pad) || heights.iter().all(|&height| height < -pad)
}

/// Closed-form exact sweep for a zero-radius segment against a triangle: checks
/// `frac = 0`, both endpoint rays, and all three edge coplanarity quadratics.
fn sweep_segment_vs_triangle_zero(
	motion: &SegmentMotion,
	tri: [Vec3; 3],
	tri_n: Vec3,
	unit_n: Vec3,
) -> Option<LocalHit> {
	if let Some((seg_u, point)) =
		segment_intersects_triangle(motion.start_a, motion.start_b, tri, tri_n)
	{
		let normal = orient_triangle_normal(
			unit_n,
			motion.point_delta(seg_u),
			[motion.start_a, motion.start_b],
			tri[0],
		);

		return Some(LocalHit {
			frac: 0.0,
			seg_u,
			point,
			normal,
		});
	}

	let (best_frac, seg_u, point) = earliest_zero_radius_contact(motion, tri, unit_n)?;
	let normal = orient_triangle_normal(
		unit_n,
		motion.point_delta(seg_u),
		[motion.start_a, motion.start_b],
		tri[0],
	);

	Some(LocalHit {
		frac: best_frac,
		seg_u,
		point,
		normal,
	})
}

/// Checks endpoint rays and all three triangle edges to find the earliest
/// contact for a zero-radius sweeping segment.
fn earliest_zero_radius_contact(
	motion: &SegmentMotion,
	tri: [Vec3; 3],
	unit_n: Vec3,
) -> Option<(f32, f32, Vec3)> {
	let mut best_frac = motion.limit;
	let mut best: Option<(f32, Vec3)> = None;

	if let Some(frac) = ray_vs_triangle(motion.start_a, motion.delta_a, best_frac, tri) {
		best_frac = frac;
		best = Some((0.0, motion.start_a + motion.delta_a * frac));
	}

	if let Some(frac) = ray_vs_triangle(motion.start_b, motion.delta_b, best_frac, tri)
		&& (best.is_none() || frac < best_frac)
	{
		best_frac = frac;
		best = Some((1.0, motion.start_b + motion.delta_b * frac));
	}

	for edge in triangle_edges(tri) {
		let edge_motion = SegmentMotion {
			limit: best_frac,
			..*motion
		};

		if let Some((frac, seg_u, point)) = sweep_segment_vs_edge(&edge_motion, edge, unit_n)
			&& (best.is_none() || frac < best_frac)
		{
			best_frac = frac;
			best = Some((seg_u, point));
		}
	}

	best.map(|(seg_u, point)| (best_frac, seg_u, point))
}

/// Möller–Trumbore intersection for segment `origin + delta * frac` in
/// `[0, max_frac]` against triangle `[v0, v1, v2]`.
fn ray_vs_triangle(
	origin: Vec3,
	delta: Vec3,
	max_frac: f32,
	[v0, v1, v2]: [Vec3; 3],
) -> Option<f32> {
	let edge1 = v1 - v0;
	let edge2 = v2 - v0;
	let pvec = delta.cross(edge2);
	let det = edge1.dot(pvec);

	if det.abs() <= DENOM_EPS {
		return None;
	}

	let inv_det = 1.0 / det;
	let tvec = origin - v0;
	let bary_u = tvec.dot(pvec) * inv_det;

	if !(-BARY_SLACK..=1.0 + BARY_SLACK).contains(&bary_u) {
		return None;
	}

	let qvec = tvec.cross(edge1);
	let bary_v = delta.dot(qvec) * inv_det;

	if bary_v < -BARY_SLACK || bary_u + bary_v > 1.0 + BARY_SLACK {
		return None;
	}

	let frac = edge2.dot(qvec) * inv_det;
	(0.0..=max_frac).contains(&frac).then_some(frac)
}

/// Solves the coplanarity quadratic `det(A(t) - e0, B(t) - e0, e1 - e0) = 0`
/// for a moving zero-radius segment crossing static edge `[edge_a, edge_b]`.
fn sweep_segment_vs_edge(
	motion: &SegmentMotion,
	[edge_a, edge_b]: [Vec3; 2],
	tri_unit_n: Vec3,
) -> Option<(f32, f32, Vec3)> {
	let edge = edge_b - edge_a;
	let rel_a = motion.start_a - edge_a;
	let rel_b = motion.start_b - edge_a;
	let coeff0 = rel_a.cross(rel_b).dot(edge);
	let coeff1 = (rel_a.cross(motion.delta_b) + motion.delta_a.cross(rel_b)).dot(edge);
	let coeff2 = motion.delta_a.cross(motion.delta_b).dot(edge);

	let scale =
		rel_a.length() + rel_b.length() + motion.delta_a.length() + motion.delta_b.length() + 1.0;
	let coplanar_eps = COPLANAR_TRIPLE_EPS * edge.length() * scale;

	if coeff0.abs() <= coplanar_eps && coeff1.abs() <= coplanar_eps && coeff2.abs() <= coplanar_eps
	{
		return sweep_coplanar_edge(motion, [edge_a, edge_b], tri_unit_n);
	}

	let (roots, count) = solve_quadratic_in_range(coeff2, coeff1, coeff0, motion.limit);
	let seg_len = motion.start_a.distance(motion.start_b);
	let tol = (EDGE_ROOT_TOL_SCALE
		* (motion.delta_a.length() + motion.delta_b.length() + seg_len + 1.0))
		.min(EDGE_ROOT_TOL_MAX);
	let tol_sq = tol * tol;

	for &frac in &roots[..count] {
		let (seg_a, seg_b) = motion.segment_at(frac);
		let (seg_u, on_seg, on_edge) = closest_points_segments_u(seg_a, seg_b, edge_a, edge_b);

		if on_seg.distance_squared(on_edge) <= tol_sq {
			return Some((frac, seg_u, on_edge));
		}
	}

	None
}

/// Handles the coplanar case where segment motion stays in the plane of `edge`.
fn sweep_coplanar_edge(
	motion: &SegmentMotion,
	edge: [Vec3; 2],
	plane_n: Vec3,
) -> Option<(f32, f32, Vec3)> {
	let mut best: Option<(f32, f32, Vec3)> = None;
	let mut best_frac = motion.limit;

	for (origin, delta, seg_u) in [
		(motion.start_a, motion.delta_a, 0.0),
		(motion.start_b, motion.delta_b, 1.0),
	] {
		if let Some((frac, point)) =
			coplanar_ray_vs_segment(origin, delta, best_frac, edge, plane_n)
		{
			best_frac = frac;
			best = Some((frac, seg_u, point));
		}
	}

	for vertex in edge {
		if let Some((frac, seg_u)) = coplanar_vertex_vs_segment(motion, vertex, best_frac, plane_n)
		{
			best_frac = frac;
			best = Some((frac, seg_u, vertex));
		}
	}

	best
}

fn coplanar_vertex_vs_segment(
	motion: &SegmentMotion,
	vertex: Vec3,
	max_frac: f32,
	plane_n: Vec3,
) -> Option<(f32, f32)> {
	let rel_a = motion.start_a - vertex;
	let rel_b = motion.start_b - vertex;
	let coeff0 = rel_a.cross(rel_b).dot(plane_n);
	let coeff1 = (rel_a.cross(motion.delta_b) + motion.delta_a.cross(rel_b)).dot(plane_n);
	let coeff2 = motion.delta_a.cross(motion.delta_b).dot(plane_n);
	let (roots, count) = solve_quadratic_in_range(coeff2, coeff1, coeff0, max_frac);

	for &frac in &roots[..count] {
		let (seg_a, seg_b) = motion.segment_at(frac);
		let (closest, seg_u) = closest_point_on_segment_u(seg_a, seg_b, vertex);

		if closest.distance_squared(vertex) <= COPLANAR_VERT_DIST_SQ {
			return Some((frac, seg_u));
		}
	}

	None
}

fn coplanar_ray_vs_segment(
	origin: Vec3,
	delta: Vec3,
	max_frac: f32,
	[edge_a, edge_b]: [Vec3; 2],
	plane_n: Vec3,
) -> Option<(f32, Vec3)> {
	let edge = edge_b - edge_a;
	let denom = delta.cross(edge).dot(plane_n);

	if denom.abs() <= DENOM_EPS {
		return None;
	}

	let diff = edge_a - origin;
	let frac = diff.cross(edge).dot(plane_n) / denom;
	let edge_u = diff.cross(delta).dot(plane_n) / denom;

	if (0.0..=max_frac).contains(&frac) && (-BARY_SLACK..=1.0 + BARY_SLACK).contains(&edge_u) {
		Some((frac, origin + delta * frac))
	} else {
		None
	}
}

/// Real roots of `coeff2 * x^2 + coeff1 * x + coeff0 = 0` inside `[0, max_frac]`,
/// sorted ascending. Uses the sign-preserving Citardauq form for stability.
fn solve_quadratic_in_range(
	coeff2: f32,
	coeff1: f32,
	coeff0: f32,
	max_frac: f32,
) -> ([f32; 2], usize) {
	let scale = coeff1.abs() + coeff0.abs() + 1.0;

	if coeff2.abs() <= QUAD_LINEAR_EPS * scale {
		return solve_linear_in_range(coeff1, coeff0, max_frac);
	}

	let disc = coeff1 * coeff1 - FOUR * coeff2 * coeff0;
	let disc_tol = QUAD_DISC_EPS * (coeff1 * coeff1 + (FOUR * coeff2 * coeff0).abs());

	if disc < -disc_tol {
		return ([0.0; 2], 0);
	}

	let sqrt_disc = disc.max(0.0).sqrt();
	let stable = -HALF * (coeff1 + sqrt_disc.copysign(coeff1));
	let (cand, cand_len) = if stable.abs() > DENOM_EPS {
		([stable / coeff2, coeff0 / stable], 2)
	} else {
		([-HALF * coeff1 / coeff2, 0.0], 1)
	};

	collect_sorted_roots(&cand[..cand_len], max_frac)
}

fn solve_linear_in_range(coeff1: f32, coeff0: f32, max_frac: f32) -> ([f32; 2], usize) {
	if coeff1.abs() <= DENOM_EPS {
		return ([0.0; 2], 0);
	}

	let root = -coeff0 / coeff1;

	if (0.0..=max_frac).contains(&root) {
		([root, 0.0], 1)
	} else {
		([0.0; 2], 0)
	}
}

fn collect_sorted_roots(candidates: &[f32], max_frac: f32) -> ([f32; 2], usize) {
	let mut roots = [0.0_f32; 2];
	let mut count = 0;

	for &root in candidates {
		if root.is_finite() && (0.0..=max_frac).contains(&root) {
			roots[count] = root;
			count += 1;
		}
	}

	if count == 2 && roots[0] > roots[1] {
		roots.swap(0, 1);
	}

	(roots, count)
}

/// Conservative advancement sweep of a capsule segment (`radius > 0`) against a
/// static triangle.
fn sweep_segment_vs_triangle_ca(
	motion: &SegmentMotion,
	tri: [Vec3; 3],
	tri_n: Vec3,
	unit_n: Vec3,
) -> Option<LocalHit> {
	let center = (tri[0] + tri[1] + tri[2]) * THIRD;
	let tri_rad = center
		.distance(tri[0])
		.max(center.distance(tri[1]))
		.max(center.distance(tri[2]));
	let bounds = AdvanceBounds {
		bound_center: center,
		bound_radius: tri_rad + motion.radius,
		sum_radius: motion.radius,
		fallback_normal: unit_n,
	};

	let (frac, seg_u, contact, last_normal) =
		advance_segment_vs_convex(motion, bounds, |seg_a, seg_b| {
			closest_points_segment_triangle(seg_a, seg_b, tri, tri_n)
		})?;
	let normal = resolve_triangle_contact_normal(
		motion,
		[frac, seg_u],
		contact,
		[last_normal, unit_n, tri[0]],
	);

	Some(LocalHit {
		frac,
		seg_u,
		point: contact.on_target,
		normal,
	})
}

fn resolve_triangle_contact_normal(
	motion: &SegmentMotion,
	params: [f32; 2],
	contact: SegmentContact,
	refs: [Vec3; 3],
) -> Vec3 {
	let [frac, seg_u] = params;
	let [last_normal, unit_n, vertex] = refs;

	if contact.dist > NORMAL_DIST_MIN {
		return (contact.on_seg - contact.on_target) / contact.dist;
	}

	if frac > 0.0 {
		return last_normal;
	}

	let (seg_a, seg_b) = motion.segment_at(frac);
	orient_triangle_normal(unit_n, motion.point_delta(seg_u), [seg_a, seg_b], vertex)
}

fn orient_triangle_normal(unit_n: Vec3, vel: Vec3, segment: [Vec3; 2], vertex: Vec3) -> Vec3 {
	let approach = vel.dot(unit_n);

	if approach.abs() > NORMAL_APPROACH_MIN {
		if approach > 0.0 { -unit_n } else { unit_n }
	} else {
		let side = ((segment[0] - vertex).dot(unit_n) + (segment[1] - vertex).dot(unit_n)).signum();
		unit_n * side
	}
}
