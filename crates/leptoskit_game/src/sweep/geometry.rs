//! Exact closest-point and conservative-advancement primitives for segments,
//! triangles, and boxes.

use glam::Vec3;

/// Maximum conservative advancement iterations per sub-step/primitive pair.
pub(crate) const MAX_CA_ITERS: usize = 64;

/// Smallest non-zero denominator accepted in segment/ray divisions.
pub(crate) const DENOM_EPS: f32 = 1.0e-12;

/// Plane-crossing epsilon for static segment-triangle intersection.
pub(crate) const PLANE_EPS: f32 = 1.0e-6;

/// Squared distance threshold for static coplanar segment-edge intersection.
const COPLANAR_EDGE_DIST_SQ: f32 = 1.0e-10;

/// Smallest non-zero approach speed accepted in conservative advancement.
const APPROACH_VEL_MIN: f32 = 1.0e-8;

/// Quadratic coefficient minimum in segment-sphere clipping.
const CLIP_QUAD_MIN: f32 = 1.0e-8;

/// Safety pad added to bounding sphere radius during segment clipping.
const CLIP_RADIUS_PAD: f32 = 1.0e-4;

/// Minimum interval width checked in piecewise-quadratic box distance.
const BOX_INTERVAL_MIN: f32 = 1.0e-9;

/// Maximum number of sorted slab breakpoints for segment-vs-box distance.
const BOX_MAX_BREAKS: usize = 8;

/// Minimum CA hit tolerance relative to radius.
const CA_TOL_REL: f32 = 1.0e-4;

/// Lower clamp on CA contact tolerance (metres).
const CA_TOL_MIN: f32 = 1.0e-6;

/// Upper clamp on CA contact tolerance (metres).
const CA_TOL_MAX: f32 = 5.0e-5;

/// Contact tolerance used when sweeping a zero-radius segment against a box.
pub(crate) const ZERO_RADIUS_CA_TOL: f32 = 1.0e-5;

/// Half factor for midpoint calculations.
pub(crate) const HALF: f32 = 0.5;

/// Linear motion of a segment over `[0, limit]` with capsule radius `radius`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SegmentMotion {
	pub start_a: Vec3,
	pub start_b: Vec3,
	pub delta_a: Vec3,
	pub delta_b: Vec3,
	pub radius: f32,
	pub limit: f32,
}

impl SegmentMotion {
	/// Evaluates the segment endpoints at sub-step parameter `frac`.
	#[inline]
	pub(crate) fn segment_at(&self, frac: f32) -> (Vec3, Vec3) {
		(
			self.start_a + self.delta_a * frac,
			self.start_b + self.delta_b * frac,
		)
	}

	/// Restricts this motion to the sub-segment `[u_lo, u_hi]`.
	#[inline]
	pub(crate) fn slice(&self, u_lo: f32, u_hi: f32) -> Self {
		Self {
			start_a: self.start_a.lerp(self.start_b, u_lo),
			start_b: self.start_a.lerp(self.start_b, u_hi),
			delta_a: self.delta_a.lerp(self.delta_b, u_lo),
			delta_b: self.delta_a.lerp(self.delta_b, u_hi),
			radius: self.radius,
			limit: self.limit,
		}
	}

	/// Tightest conservative approach speed along separating normal `normal`.
	#[inline]
	pub(crate) fn approach_speed(&self, normal: Vec3) -> f32 {
		(-self.delta_a.dot(normal)).max(-self.delta_b.dot(normal))
	}

	/// Instantaneous displacement vector of segment parameter `seg_u`.
	#[inline]
	pub(crate) fn point_delta(&self, seg_u: f32) -> Vec3 {
		self.delta_a.lerp(self.delta_b, seg_u)
	}
}

/// Local-space hit produced by a single swept geometry test.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LocalHit {
	/// Normalized time inside the current sub-sweep `[0, 1]`.
	pub frac: f32,
	/// Normalized parameter along the tool segment `[0, 1]`.
	pub seg_u: f32,
	/// Contact point in the target collider's local space.
	pub point: Vec3,
	/// Outward unit normal in the target collider's local space.
	pub normal: Vec3,
}

/// Result of a single conservative-advancement closest-point evaluation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SegmentContact {
	pub seg_u: f32,
	pub on_seg: Vec3,
	pub on_target: Vec3,
	pub dist: f32,
}

/// Bounding-sphere and radius configuration for conservative advancement.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AdvanceBounds {
	pub bound_center: Vec3,
	pub bound_radius: f32,
	pub sum_radius: f32,
	pub fallback_normal: Vec3,
}

/// Standard conservative advancement tolerance for effective contact `sum_radius`.
#[inline]
pub(crate) fn ca_hit_tolerance(sum_radius: f32) -> f32 {
	if sum_radius > 0.0 {
		(sum_radius * CA_TOL_REL).clamp(CA_TOL_MIN, CA_TOL_MAX)
	} else {
		ZERO_RADIUS_CA_TOL
	}
}

/// Runs conservative advancement for a moving segment against a static convex
/// target, clipping the segment to the target's bounding sphere first so hits
/// near a slow rotational pivot still converge in a few iterations.
pub(crate) fn advance_segment_vs_convex(
	motion: &SegmentMotion,
	bounds: AdvanceBounds,
	mut closest: impl FnMut(Vec3, Vec3) -> SegmentContact,
) -> Option<(f32, f32, SegmentContact, Vec3)> {
	let (u_lo, u_hi) = clip_segment_to_sphere(motion, bounds.bound_center, bounds.bound_radius)?;
	let clipped = motion.slice(u_lo, u_hi);
	let hit_tol = ca_hit_tolerance(bounds.sum_radius);
	let mut frac = 0.0_f32;
	let mut last_normal = bounds.fallback_normal;

	for _ in 0..MAX_CA_ITERS {
		let (seg_a, seg_b) = clipped.segment_at(frac);
		let contact = closest(seg_a, seg_b);

		if contact.dist <= bounds.sum_radius + hit_tol {
			let seg_u = u_lo + (u_hi - u_lo) * contact.seg_u;

			return Some((frac, seg_u, contact, last_normal));
		}

		let normal = (contact.on_seg - contact.on_target) / contact.dist;
		last_normal = normal;
		let approach = clipped.approach_speed(normal);

		if approach <= APPROACH_VEL_MIN {
			return None;
		}

		frac += (contact.dist - bounds.sum_radius) / approach;

		if frac > clipped.limit {
			return None;
		}
	}

	None
}

/// Clips segment parameter `u` in `[0, 1]` to `[u_lo, u_hi]` whose points can
/// reach within `target_radius` of `target_center` during `[0, motion.limit]`.
/// Returns `None` when the entire segment is proven to miss.
pub(crate) fn clip_segment_to_sphere(
	motion: &SegmentMotion,
	target_center: Vec3,
	target_radius: f32,
) -> Option<(f32, f32)> {
	let half_limit = HALF * motion.limit;
	let mid_a = motion.start_a + motion.delta_a * half_limit;
	let mid_b = motion.start_b + motion.delta_b * half_limit;
	let span = mid_b - mid_a;
	let offset = mid_a - target_center;
	let half_disp_a = half_limit * motion.delta_a.length();
	let half_disp_b = half_limit * motion.delta_b.length();
	let base_rad = target_radius + CLIP_RADIUS_PAD + half_disp_a;
	let rad_slope = half_disp_b - half_disp_a;

	let quad_a = span.length_squared() - rad_slope * rad_slope;
	let half_b = offset.dot(span) - base_rad * rad_slope;
	let quad_c = offset.length_squared() - base_rad * base_rad;

	if quad_a <= CLIP_QUAD_MIN {
		return Some((0.0, 1.0));
	}

	let disc = half_b * half_b - quad_a * quad_c;

	if disc < 0.0 {
		return None;
	}

	let sqrt_disc = disc.sqrt();
	let u_lo = ((-half_b - sqrt_disc) / quad_a).max(0.0);
	let u_hi = ((-half_b + sqrt_disc) / quad_a).min(1.0);

	(u_lo <= u_hi).then_some((u_lo, u_hi))
}

/// Closest point on segment `[start, end]` to `point`, returning `(point, u)`.
#[inline]
pub(crate) fn closest_point_on_segment_u(start: Vec3, end: Vec3, point: Vec3) -> (Vec3, f32) {
	let edge = end - start;
	let denom = edge.length_squared();

	if denom <= DENOM_EPS {
		return (start, 0.0);
	}

	let frac = ((point - start).dot(edge) / denom).clamp(0.0, 1.0);
	(start + edge * frac, frac)
}

/// Closest points between segments `[first_a, first_b]` and
/// `[second_a, second_b]`, returning `(u_first, point_first, point_second)`.
pub(crate) fn closest_points_segments_u(
	first_a: Vec3,
	first_b: Vec3,
	second_a: Vec3,
	second_b: Vec3,
) -> (f32, Vec3, Vec3) {
	let edge_a = first_b - first_a;
	let edge_b = second_b - second_a;
	let diff = first_a - second_a;
	let len_a = edge_a.dot(edge_a);
	let len_b = edge_b.dot(edge_b);
	let proj_b = edge_b.dot(diff);

	let (frac_a, frac_b) = if len_a <= DENOM_EPS && len_b <= DENOM_EPS {
		(0.0, 0.0)
	} else if len_a <= DENOM_EPS {
		(0.0, (proj_b / len_b).clamp(0.0, 1.0))
	} else {
		solve_non_degenerate_first(len_a, len_b, edge_a.dot(edge_b), edge_a.dot(diff), proj_b)
	};

	(
		frac_a,
		first_a + edge_a * frac_a,
		second_a + edge_b * frac_b,
	)
}

fn solve_non_degenerate_first(
	len_a: f32,
	len_b: f32,
	dot_ab: f32,
	proj_a: f32,
	proj_b: f32,
) -> (f32, f32) {
	if len_b <= DENOM_EPS {
		return ((-proj_a / len_a).clamp(0.0, 1.0), 0.0);
	}

	let denom = len_a * len_b - dot_ab * dot_ab;
	let mut frac_a = if denom.abs() > DENOM_EPS {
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

/// Exact closest point on triangle `[v0, v1, v2]` to `point` via Ericson's
/// Voronoi region partitioning (split into vertex vs edge/face helpers).
pub(crate) fn closest_point_on_triangle(point: Vec3, [v0, v1, v2]: [Vec3; 3]) -> Vec3 {
	let first_edge = v1 - v0;
	let second_edge = v2 - v0;
	let rel_a = point - v0;
	let first_a = first_edge.dot(rel_a);
	let second_a = second_edge.dot(rel_a);

	if first_a <= 0.0 && second_a <= 0.0 {
		return v0;
	}

	let rel_b = point - v1;
	let first_b = first_edge.dot(rel_b);
	let second_b = second_edge.dot(rel_b);

	if first_b >= 0.0 && second_b <= first_b {
		return v1;
	}

	let rel_c = point - v2;
	let first_c = first_edge.dot(rel_c);
	let second_c = second_edge.dot(rel_c);

	if second_c >= 0.0 && first_c <= second_c {
		return v2;
	}

	closest_on_triangle_edges_or_face(
		[v0, v1, v2],
		[first_edge, second_edge],
		[first_a, second_a, first_b, second_b, first_c, second_c],
	)
}

fn closest_on_triangle_edges_or_face(
	[v0, v1, v2]: [Vec3; 3],
	[first_edge, second_edge]: [Vec3; 2],
	proj: [f32; 6],
) -> Vec3 {
	let [first_a, second_a, first_b, second_b, first_c, second_c] = proj;
	let bary_c = first_a * second_b - first_b * second_a;

	if bary_c <= 0.0 && first_a >= 0.0 && first_b <= 0.0 {
		return v0 + first_edge * (first_a / (first_a - first_b));
	}

	let bary_b = first_c * second_a - first_a * second_c;

	if bary_b <= 0.0 && second_a >= 0.0 && second_c <= 0.0 {
		return v0 + second_edge * (second_a / (second_a - second_c));
	}

	let bary_a = first_b * second_c - first_c * second_b;

	if bary_a <= 0.0 && (second_b - first_b) >= 0.0 && (first_c - second_c) >= 0.0 {
		let frac = (second_b - first_b) / ((second_b - first_b) + (first_c - second_c));

		return v1 + (v2 - v1) * frac;
	}

	let denom = 1.0 / (bary_a + bary_b + bary_c);
	v0 + first_edge * (bary_b * denom) + second_edge * (bary_c * denom)
}

/// Tests whether `point` projects inside triangle `[v0, v1, v2]` with normal `tri_n`.
#[inline]
pub(crate) fn point_in_triangle(point: Vec3, [v0, v1, v2]: [Vec3; 3], tri_n: Vec3) -> bool {
	let edge0 = (v1 - v0).cross(point - v0).dot(tri_n);
	let edge1 = (v2 - v1).cross(point - v1).dot(tri_n);
	let edge2 = (v0 - v2).cross(point - v2).dot(tri_n);

	edge0 >= -PLANE_EPS && edge1 >= -PLANE_EPS && edge2 >= -PLANE_EPS
}

/// Tests whether static segment `[start, end]` intersects triangle `tri`,
/// returning `(seg_u, point)`.
pub(crate) fn segment_intersects_triangle(
	start: Vec3,
	end: Vec3,
	tri: [Vec3; 3],
	tri_n: Vec3,
) -> Option<(f32, Vec3)> {
	let height_a = (start - tri[0]).dot(tri_n);
	let height_b = (end - tri[0]).dot(tri_n);
	let eps = PLANE_EPS * tri_n.length();

	if (height_a > eps && height_b > eps) || (height_a < -eps && height_b < -eps) {
		return None;
	}

	let diff = height_a - height_b;

	if diff.abs() > DENOM_EPS {
		let frac = (height_a / diff).clamp(0.0, 1.0);
		let point = start.lerp(end, frac);

		return point_in_triangle(point, tri, tri_n).then_some((frac, point));
	}

	coplanar_segment_intersects_triangle(start, end, tri, tri_n)
}

fn coplanar_segment_intersects_triangle(
	start: Vec3,
	end: Vec3,
	tri: [Vec3; 3],
	tri_n: Vec3,
) -> Option<(f32, Vec3)> {
	if point_in_triangle(start, tri, tri_n) {
		return Some((0.0, start));
	}

	if point_in_triangle(end, tri, tri_n) {
		return Some((1.0, end));
	}

	for [edge_a, edge_b] in triangle_edges(tri) {
		let (frac, on_seg, on_edge) = closest_points_segments_u(start, end, edge_a, edge_b);

		if on_seg.distance_squared(on_edge) <= COPLANAR_EDGE_DIST_SQ {
			return Some((frac, on_edge));
		}
	}

	None
}

/// Exact closest points between segment `[start, end]` and triangle `tri`.
pub(crate) fn closest_points_segment_triangle(
	start: Vec3,
	end: Vec3,
	tri: [Vec3; 3],
	tri_n: Vec3,
) -> SegmentContact {
	if let Some((seg_u, point)) = segment_intersects_triangle(start, end, tri, tri_n) {
		return SegmentContact {
			seg_u,
			on_seg: point,
			on_target: point,
			dist: 0.0,
		};
	}

	let on_tri_a = closest_point_on_triangle(start, tri);
	let mut best = (0.0, start, on_tri_a, start.distance_squared(on_tri_a));

	let on_tri_b = closest_point_on_triangle(end, tri);
	let dist_sq_b = end.distance_squared(on_tri_b);

	if dist_sq_b < best.3 {
		best = (1.0, end, on_tri_b, dist_sq_b);
	}

	for [edge_a, edge_b] in triangle_edges(tri) {
		let (seg_u, on_seg, on_edge) = closest_points_segments_u(start, end, edge_a, edge_b);
		let dist_sq = on_seg.distance_squared(on_edge);

		if dist_sq < best.3 {
			best = (seg_u, on_seg, on_edge, dist_sq);
		}
	}

	SegmentContact {
		seg_u: best.0,
		on_seg: best.1,
		on_target: best.2,
		dist: best.3.sqrt(),
	}
}

/// Exact closest points between segment `[start, end]` and axis-aligned box
/// `[-half, half]` via piecewise-quadratic minimization over slab breakpoints.
pub(crate) fn closest_points_segment_box(start: Vec3, end: Vec3, half: Vec3) -> SegmentContact {
	let delta = end - start;

	if delta.length_squared() <= DENOM_EPS {
		let clamped = start.clamp(-half, half);

		return SegmentContact {
			seg_u: 0.0,
			on_seg: start,
			on_target: clamped,
			dist: start.distance(clamped),
		};
	}

	let (breaks, count) = box_segment_breakpoints(start, delta, half);
	let mut best = initial_box_contact(start, half);

	for idx in 0..(count - 1) {
		if breaks[idx + 1] - breaks[idx] <= BOX_INTERVAL_MIN {
			continue;
		}

		let opt_u = minimize_box_interval(start, delta, half, breaks[idx], breaks[idx + 1]);
		let seg_pt = start + delta * opt_u;
		let box_pt = seg_pt.clamp(-half, half);
		let dist_sq = seg_pt.distance_squared(box_pt);

		if dist_sq < best.3 {
			best = (opt_u, seg_pt, box_pt, dist_sq);
		}

		if best.3 == 0.0 {
			break;
		}
	}

	SegmentContact {
		seg_u: best.0,
		on_seg: best.1,
		on_target: best.2,
		dist: best.3.sqrt(),
	}
}

fn initial_box_contact(start: Vec3, half: Vec3) -> (f32, Vec3, Vec3, f32) {
	let clamped = start.clamp(-half, half);
	(0.0, start, clamped, start.distance_squared(clamped))
}

/// Collects and sorts the at most 6 box-slab entry/exit breakpoints inside `(0, 1)`.
fn box_segment_breakpoints(start: Vec3, delta: Vec3, half: Vec3) -> ([f32; BOX_MAX_BREAKS], usize) {
	let mut breaks = [0.0_f32; BOX_MAX_BREAKS];
	breaks[0] = 0.0;
	breaks[1] = 1.0;
	let mut count = 2;

	for axis in 0..3 {
		let step = delta[axis];

		if step.abs() <= DENOM_EPS {
			continue;
		}

		let inv = 1.0 / step;

		for bound in [-half[axis], half[axis]] {
			let frac = (bound - start[axis]) * inv;

			if frac > 0.0 && frac < 1.0 {
				breaks[count] = frac;
				count += 1;
			}
		}
	}

	insertion_sort_f32(&mut breaks[..count]);
	(breaks, count)
}

fn insertion_sort_f32(values: &mut [f32]) {
	for idx in 1..values.len() {
		let key = values[idx];
		let mut pos = idx;

		while pos > 0 && values[pos - 1] > key {
			values[pos] = values[pos - 1];
			pos -= 1;
		}

		values[pos] = key;
	}
}

fn minimize_box_interval(start: Vec3, delta: Vec3, half: Vec3, low_u: f32, high_u: f32) -> f32 {
	let mid_pt = start + delta * f32::midpoint(low_u, high_u);
	let mut quad_a = 0.0_f32;
	let mut half_b = 0.0_f32;

	for axis in 0..3 {
		if mid_pt[axis] < -half[axis] {
			quad_a += delta[axis] * delta[axis];
			half_b += delta[axis] * (start[axis] + half[axis]);
		} else if mid_pt[axis] > half[axis] {
			quad_a += delta[axis] * delta[axis];
			half_b += delta[axis] * (start[axis] - half[axis]);
		}
	}

	if quad_a <= DENOM_EPS {
		low_u
	} else {
		(-half_b / quad_a).clamp(low_u, high_u)
	}
}

pub(crate) const fn triangle_edges([v0, v1, v2]: [Vec3; 3]) -> [[Vec3; 2]; 3] {
	[[v0, v1], [v1, v2], [v2, v0]]
}
