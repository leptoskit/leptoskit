//! Multi-point contact manifold generation for all primitive pairs:
//! sphere, box (SAT + Sutherland-Hodgman face clipping), capsule, and plane.

use glam::Quat;
use glam::Vec3;

use super::geometry::Posed;
use super::geometry::box_axes;
use super::geometry::capsule_segment;
use super::geometry::closest_point_on_segment;
use super::geometry::closest_points_segments;
use super::types::ColliderShape;

/// Maximum contact points retained in a single contact manifold.
pub(crate) const MAX_MANIFOLD_POINTS: usize = 4;
/// Maximum intermediate polygon vertices during Sutherland-Hodgman clipping.
pub(crate) const MAX_CLIP_VERTS: usize = 12;
/// Maximum deduplicated candidates considered before 4-point manifold reduction.
const MAX_MANIFOLD_CANDIDATES: usize = 32;
/// Speculative contact margin (meters) used by the rigid-body solver so
/// resting stacks keep continuous contact constraints without micro-bouncing.
pub(crate) const SPECULATIVE_MARGIN: f32 = 2.0e-3;
/// Small coplanar tolerance so flat resting faces keep all supporting corners.
const FACE_CONTACT_SLOP: f32 = 2.0e-3;
/// Relative preference given to face axes over edge-edge axes in box-box SAT
/// so resting stacks never oscillate between face and edge normals.
const EDGE_AXIS_BIAS: f32 = 0.95;
/// Additive preference favoring face axes over near-tied edge axes (meters).
const EDGE_AXIS_SLOP: f32 = 1.0e-3;
/// Small hysteresis favoring box A's face over an identically aligned box B
/// face so vertical stacks maintain stable reference faces.
const FACE_B_SLOP: f32 = 1.0e-4;
/// Minimum squared length for a valid SAT cross-product axis.
const AXIS_EPSILON_SQ: f32 = 1.0e-6;
/// Minimum squared distance below which two candidate contacts are merged.
const MERGE_DIST_SQ: f32 = 1.0e-6;
/// Alignment threshold treating two capsules as parallel for 2-point contact.
const PARALLEL_CAPSULE_DOT: f32 = 0.985;
/// Alignment threshold treating a capsule axis as parallel to a box face.
const CAPSULE_FACE_DOT: f32 = 0.15;
/// Minimum segment direction component considered non-parallel to a box slab.
const SLAB_DIR_EPS: f32 = 1.0e-8;
/// Minimum sub-interval span evaluated in piecewise segment-AABB projection.
const SLAB_SPAN_EPS: f32 = 1.0e-7;
/// Minimum quadratic denominator in analytical segment-AABB minimization.
const QUAD_DEN_EPS: f32 = 1.0e-12;

/// A single contact point on a [`ContactManifold`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ContactPoint {
	/// World-space contact position on the touching interface.
	pub point: Vec3,
	/// Penetration depth in meters (`> 0.0` when overlapping).
	pub depth: f32,
}

/// Up to four contact points sharing a common contact normal pointing from
/// shape `A` toward shape `B`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ContactManifold {
	/// Unit normal pointing from body A toward body B.
	pub normal: Vec3,
	/// Active contact points (`0..count`).
	pub points: [ContactPoint; MAX_MANIFOLD_POINTS],
	/// Number of valid entries in `points`.
	pub count: usize,
}

impl ContactManifold {
	/// Constructs a single-point manifold.
	pub(crate) const fn single(normal: Vec3, point: Vec3, depth: f32) -> Self {
		let empty = ContactPoint {
			point: Vec3::ZERO,
			depth: 0.0,
		};
		Self {
			normal,
			points: [ContactPoint { point, depth }, empty, empty, empty],
			count: 1,
		}
	}

	/// Builds a manifold from up to [`MAX_CLIP_VERTS`] candidates, reducing to
	/// at most 4 well-spread points that maximize support area and depth.
	pub(crate) fn from_candidates(normal: Vec3, candidates: &[ContactPoint]) -> Option<Self> {
		if candidates.is_empty() {
			return None;
		}

		let mut unique = [ContactPoint::default(); MAX_MANIFOLD_CANDIDATES];
		let mut unique_count = 0;

		for &cand in candidates {
			if unique_count >= MAX_MANIFOLD_CANDIDATES {
				break;
			}

			if let Some(existing) = unique[..unique_count]
				.iter_mut()
				.find(|kept| kept.point.distance_squared(cand.point) < MERGE_DIST_SQ)
			{
				if cand.depth > existing.depth {
					*existing = cand;
				}
			} else {
				unique[unique_count] = cand;
				unique_count += 1;
			}
		}

		let slice = &unique[..unique_count];

		if slice.len() <= MAX_MANIFOLD_POINTS {
			let mut points = [ContactPoint::default(); MAX_MANIFOLD_POINTS];
			points[..slice.len()].copy_from_slice(slice);
			return Some(Self {
				normal,
				points,
				count: slice.len(),
			});
		}

		Some(reduce_manifold_points(normal, slice))
	}

	/// Reverses the normal direction (when swapping shape A and shape B).
	pub(crate) fn flipped(mut self) -> Self {
		self.normal = -self.normal;
		self
	}

	/// Returns the active contact slice.
	#[inline]
	pub(crate) fn as_slice(&self) -> &[ContactPoint] {
		&self.points[..self.count]
	}

	/// Deepest contact point in the manifold.
	pub(crate) fn deepest(&self) -> ContactPoint {
		let mut best = self.points[0];

		for &point in &self.points[1..self.count] {
			if point.depth > best.depth {
				best = point;
			}
		}

		best
	}
}

/// Computes a strict overlapping contact manifold (`depth > 0.0`) between
/// posed primitive shapes `first` (A) and `second` (B), with normal pointing
/// from A toward B.
pub(crate) fn collide_shapes(first: &Posed, second: &Posed) -> Option<ContactManifold> {
	collide_shapes_with_margin(first, second, 0.0)
}

/// Computes a contact manifold between `first` (A) and `second` (B), allowing
/// speculative contacts up to `margin` meters apart (`depth > -margin`).
pub(crate) fn collide_shapes_with_margin(
	first: &Posed,
	second: &Posed,
	margin: f32,
) -> Option<ContactManifold> {
	use ColliderShape as Shape;

	match (first.shape, second.shape) {
		(Shape::Sphere { radius: rad_a }, Shape::Sphere { radius: rad_b }) => {
			sphere_sphere(first.pos, rad_a, second.pos, rad_b, margin)
		}
		(Shape::Sphere { radius }, Shape::Box { half_extents }) => sphere_box(
			first.pos,
			radius,
			second.pos,
			second.rot,
			half_extents,
			margin,
		),
		(Shape::Box { half_extents }, Shape::Sphere { radius }) => sphere_box(
			second.pos,
			radius,
			first.pos,
			first.rot,
			half_extents,
			margin,
		)
		.map(ContactManifold::flipped),
		(Shape::Sphere { radius }, Shape::Plane { normal, offset }) => {
			sphere_plane(first.pos, radius, normal, offset, margin).map(ContactManifold::flipped)
		}
		(Shape::Plane { normal, offset }, Shape::Sphere { radius }) => {
			sphere_plane(second.pos, radius, normal, offset, margin)
		}
		(Shape::Box { half_extents }, Shape::Plane { normal, offset }) => {
			box_plane(first.pos, first.rot, half_extents, normal, offset, margin)
				.map(ContactManifold::flipped)
		}
		(Shape::Plane { normal, offset }, Shape::Box { half_extents }) => {
			box_plane(second.pos, second.rot, half_extents, normal, offset, margin)
		}
		(
			Shape::Box {
				half_extents: ext_a,
			},
			Shape::Box {
				half_extents: ext_b,
			},
		) => box_box_manifold(first, ext_a, second, ext_b, margin),
		(Shape::Plane { .. }, Shape::Plane { .. }) => None,
		_ => collide_capsule_pairs(first, second, margin),
	}
}

fn collide_capsule_pairs(first: &Posed, second: &Posed, margin: f32) -> Option<ContactManifold> {
	use ColliderShape as Shape;

	match (first.shape, second.shape) {
		(
			Shape::Capsule {
				radius,
				half_height,
			},
			Shape::Plane { normal, offset },
		) => capsule_plane(
			first.pos,
			first.rot,
			radius,
			half_height,
			normal,
			offset,
			margin,
		)
		.map(ContactManifold::flipped),
		(
			Shape::Plane { normal, offset },
			Shape::Capsule {
				radius,
				half_height,
			},
		) => capsule_plane(
			second.pos,
			second.rot,
			radius,
			half_height,
			normal,
			offset,
			margin,
		),
		(
			Shape::Capsule {
				radius: cap_r,
				half_height,
			},
			Shape::Sphere { radius: sph_r },
		) => {
			let (seg_a, seg_b) = capsule_segment(first.pos, first.rot, half_height);
			let closest = closest_point_on_segment(seg_a, seg_b, second.pos);
			sphere_sphere(closest, cap_r, second.pos, sph_r, margin)
		}
		(
			Shape::Sphere { radius: sph_r },
			Shape::Capsule {
				radius: cap_r,
				half_height,
			},
		) => {
			let (seg_a, seg_b) = capsule_segment(second.pos, second.rot, half_height);
			let closest = closest_point_on_segment(seg_a, seg_b, first.pos);
			sphere_sphere(first.pos, sph_r, closest, cap_r, margin)
		}
		(
			Shape::Capsule {
				radius,
				half_height,
			},
			Shape::Box { half_extents },
		) => capsule_box_manifold(first, radius, half_height, second, half_extents, margin),
		(
			Shape::Box { half_extents },
			Shape::Capsule {
				radius,
				half_height,
			},
		) => capsule_box_manifold(second, radius, half_height, first, half_extents, margin)
			.map(ContactManifold::flipped),
		(
			Shape::Capsule {
				radius: rad_a,
				half_height: half_a,
			},
			Shape::Capsule {
				radius: rad_b,
				half_height: half_b,
			},
		) => capsule_capsule_manifold(first, rad_a, half_a, second, rad_b, half_b, margin),
		_ => None,
	}
}

fn sphere_sphere(
	pos_a: Vec3,
	rad_a: f32,
	pos_b: Vec3,
	rad_b: f32,
	margin: f32,
) -> Option<ContactManifold> {
	let delta = pos_b - pos_a;
	let dist_sq = delta.length_squared();
	let rad_sum = rad_a + rad_b;
	let reach = rad_sum + margin;

	if dist_sq >= reach * reach {
		return None;
	}

	let dist = dist_sq.sqrt();
	let normal = if dist > 1.0e-6 { delta / dist } else { Vec3::Y };
	let depth = rad_sum - dist;
	let point = pos_a + normal * (rad_a - depth * 0.5);
	Some(ContactManifold::single(normal, point, depth))
}

fn sphere_box(
	sphere_pos: Vec3,
	radius: f32,
	box_pos: Vec3,
	box_rot: Quat,
	half: Vec3,
	margin: f32,
) -> Option<ContactManifold> {
	let local = box_rot.conjugate() * (sphere_pos - box_pos);
	let clamped = local.clamp(-half, half);
	let diff = local - clamped;
	let dist_sq = diff.length_squared();
	let reach = radius + margin;

	if dist_sq >= reach * reach {
		return None;
	}

	if dist_sq > 1.0e-10 {
		let dist = dist_sq.sqrt();
		let normal = (box_rot * (-diff / dist)).normalize();
		let point = box_pos + box_rot * clamped;
		return Some(ContactManifold::single(normal, point, radius - dist));
	}

	let (local_axis, min_dist) = deepest_box_face(local, half);
	let normal = (box_rot * local_axis).normalize();
	Some(ContactManifold::single(
		normal,
		sphere_pos,
		radius + min_dist,
	))
}

/// Finds the nearest box face when a sphere center lies strictly inside the box.
fn deepest_box_face(local: Vec3, half: Vec3) -> (Vec3, f32) {
	let dists = half - local.abs();

	if dists.x <= dists.y && dists.x <= dists.z {
		let sign = if local.x >= 0.0 { -1.0 } else { 1.0 };
		return (Vec3::X * sign, dists.x);
	}

	if dists.y <= dists.z {
		let sign = if local.y >= 0.0 { -1.0 } else { 1.0 };
		return (Vec3::Y * sign, dists.y);
	}

	let sign = if local.z >= 0.0 { -1.0 } else { 1.0 };
	(Vec3::Z * sign, dists.z)
}

/// Normal points from Plane (A) toward Sphere (B), i.e., `+plane_normal`.
fn sphere_plane(
	sphere_pos: Vec3,
	radius: f32,
	plane_normal: Vec3,
	plane_offset: f32,
	margin: f32,
) -> Option<ContactManifold> {
	let normal = plane_normal.normalize_or(Vec3::Y);
	let signed = sphere_pos.dot(normal) - plane_offset;

	if signed >= radius + margin {
		return None;
	}

	let depth = radius - signed;
	let point = sphere_pos - normal * signed;
	Some(ContactManifold::single(normal, point, depth))
}

/// Multi-point box vs plane manifold (up to 4 resting corners).
/// Normal points from Plane (A) toward Box (B).
fn box_plane(
	box_pos: Vec3,
	box_rot: Quat,
	half: Vec3,
	plane_normal: Vec3,
	plane_offset: f32,
	margin: f32,
) -> Option<ContactManifold> {
	let normal = plane_normal.normalize_or(Vec3::Y);
	let axes = box_axes(box_rot);
	let extent = half.x * axes[0].dot(normal).abs()
		+ half.y * axes[1].dot(normal).abs()
		+ half.z * axes[2].dot(normal).abs();
	let center_dist = box_pos.dot(normal) - plane_offset;

	if center_dist - extent >= margin {
		return None;
	}

	let keep_limit = FACE_CONTACT_SLOP.max(margin);
	let mut candidates = [ContactPoint::default(); 8];
	let mut count = 0;

	for idx in 0_u32..8 {
		let sign_x = if (idx & 1) == 0 { -1.0 } else { 1.0 };
		let sign_y = if (idx & 2) == 0 { -1.0 } else { 1.0 };
		let sign_z = if (idx & 4) == 0 { -1.0 } else { 1.0 };
		let corner = box_pos
			+ axes[0] * (half.x * sign_x)
			+ axes[1] * (half.y * sign_y)
			+ axes[2] * (half.z * sign_z);
		let signed = corner.dot(normal) - plane_offset;

		if signed <= keep_limit {
			candidates[count] = ContactPoint {
				point: corner - normal * signed.min(0.0) * 0.5,
				depth: -signed,
			};
			count += 1;
		}
	}

	ContactManifold::from_candidates(normal, &candidates[..count])
}

/// Multi-point capsule vs plane manifold (up to 2 endpoints when horizontal).
fn capsule_plane(
	cap_pos: Vec3,
	cap_rot: Quat,
	radius: f32,
	half_height: f32,
	plane_normal: Vec3,
	plane_offset: f32,
	margin: f32,
) -> Option<ContactManifold> {
	let normal = plane_normal.normalize_or(Vec3::Y);
	let (end_a, end_b) = capsule_segment(cap_pos, cap_rot, half_height);
	let dist_a = end_a.dot(normal) - plane_offset;
	let dist_b = end_b.dot(normal) - plane_offset;

	if dist_a.min(dist_b) >= radius + margin {
		return None;
	}

	let keep_limit = radius + FACE_CONTACT_SLOP.max(margin);
	let mut candidates = [ContactPoint::default(); 2];
	let mut count = 0;

	for (end, dist) in [(end_a, dist_a), (end_b, dist_b)] {
		if dist < keep_limit {
			candidates[count] = ContactPoint {
				point: end - normal * dist,
				depth: radius - dist,
			};
			count += 1;
		}
	}

	ContactManifold::from_candidates(normal, &candidates[..count])
}

fn capsule_capsule_manifold(
	first: &Posed,
	rad_a: f32,
	half_a: f32,
	second: &Posed,
	rad_b: f32,
	half_b: f32,
	margin: f32,
) -> Option<ContactManifold> {
	let (first_start, first_end) = capsule_segment(first.pos, first.rot, half_a);
	let (second_start, second_end) = capsule_segment(second.pos, second.rot, half_b);
	let (near_a, near_b) =
		closest_points_segments(first_start, first_end, second_start, second_end);
	let primary = sphere_sphere(near_a, rad_a, near_b, rad_b, margin)?;

	let axis_a = first.rot * Vec3::Y;
	let axis_b = second.rot * Vec3::Y;

	if axis_a.dot(axis_b).abs() < PARALLEL_CAPSULE_DOT || half_a <= 1.0e-4 || half_b <= 1.0e-4 {
		return Some(primary);
	}

	let mut candidates = [ContactPoint::default(); 4];
	let mut count = 0;

	for sample in [first_start, first_end] {
		let proj = closest_point_on_segment(second_start, second_end, sample);
		let delta = proj - sample;
		let dist = delta.length();
		let depth = rad_a + rad_b - dist;

		if depth > -FACE_CONTACT_SLOP.max(margin) && dist > 1.0e-6 {
			candidates[count] = ContactPoint {
				point: sample + (delta / dist) * (rad_a - depth.max(0.0) * 0.5),
				depth,
			};
			count += 1;
		}
	}

	ContactManifold::from_candidates(primary.normal, &candidates[..count]).or(Some(primary))
}

fn capsule_box_manifold(
	capsule: &Posed,
	radius: f32,
	half_height: f32,
	cuboid: &Posed,
	half: Vec3,
	margin: f32,
) -> Option<ContactManifold> {
	let (end_a, end_b) = capsule_segment(capsule.pos, capsule.rot, half_height);
	let inv_rot = cuboid.rot.conjugate();
	let local_a = inv_rot * (end_a - cuboid.pos);
	let local_b = inv_rot * (end_b - cuboid.pos);

	let best_local = closest_segment_point_to_aabb(local_a, local_b, half);
	let best_world = cuboid.pos + cuboid.rot * best_local;
	let primary = sphere_box(best_world, radius, cuboid.pos, cuboid.rot, half, margin)?;

	let cap_axis = capsule.rot * Vec3::Y;

	if cap_axis.dot(primary.normal).abs() > CAPSULE_FACE_DOT || half_height <= 1.0e-4 {
		return Some(primary);
	}

	let extra = FACE_CONTACT_SLOP.max(margin);
	let mut candidates = [ContactPoint::default(); 4];
	let mut count = 0;

	for sample in [end_a, end_b] {
		if let Some(hit) = sphere_box(sample, radius, cuboid.pos, cuboid.rot, half, extra)
			&& hit.normal.dot(primary.normal) > 0.9
		{
			candidates[count] = hit.points[0];
			count += 1;
		}
	}

	ContactManifold::from_candidates(primary.normal, &candidates[..count]).or(Some(primary))
}

/// Finds the exact point on segment `[local_a, local_b]` minimizing signed
/// distance to the origin-centered box `[-half, half]` by solving the
/// piecewise-quadratic distance function across all box slab crossings.
fn closest_segment_point_to_aabb(local_a: Vec3, local_b: Vec3, half: Vec3) -> Vec3 {
	let delta = local_b - local_a;
	let (breaks, count) = collect_slab_breaks(local_a, delta, half);

	let mut best_pt = local_a;
	let mut best_metric = point_aabb_signed_metric(local_a, half);
	let mut consider = |param: f32| {
		let candidate = local_a + delta * param;
		let metric = point_aabb_signed_metric(candidate, half);

		if metric < best_metric {
			best_metric = metric;
			best_pt = candidate;
		}
	};

	consider(1.0);
	let len_sq = delta.length_squared();

	if len_sq > QUAD_DEN_EPS {
		consider((-local_a.dot(delta) / len_sq).clamp(0.0, 1.0));
	}

	for pair in breaks[..count].windows(2) {
		let start = pair[0];
		let end = pair[1];

		if end - start <= SLAB_SPAN_EPS {
			continue;
		}

		consider(start);
		let mid = f32::midpoint(start, end);
		consider(mid);

		if let Some(opt_t) = interval_quad_min(local_a, delta, half, start, end, mid) {
			consider(opt_t);
		}
	}

	best_pt
}

fn collect_slab_breaks(local_a: Vec3, delta: Vec3, half: Vec3) -> ([f32; 8], usize) {
	let mut breaks = [0.0_f32; 8];
	breaks[0] = 0.0;
	breaks[1] = 1.0;
	let mut count = 2;

	for axis in 0..3 {
		let dir = delta[axis];

		if dir.abs() <= SLAB_DIR_EPS {
			continue;
		}

		for bound in [-half[axis], half[axis]] {
			let param = (bound - local_a[axis]) / dir;

			if param > 0.0 && param < 1.0 {
				breaks[count] = param;
				count += 1;
			}
		}
	}

	breaks[..count].sort_unstable_by(f32::total_cmp);
	(breaks, count)
}

fn interval_quad_min(
	local_a: Vec3,
	delta: Vec3,
	half: Vec3,
	start: f32,
	end: f32,
	mid: f32,
) -> Option<f32> {
	let mid_pt = local_a + delta * mid;
	let clamped = mid_pt.clamp(-half, half);
	let mut numer = 0.0_f32;
	let mut denom = 0.0_f32;

	for axis in 0..3 {
		if (mid_pt[axis] - clamped[axis]).abs() > 0.0 {
			numer += delta[axis] * (local_a[axis] - clamped[axis]);
			denom += delta[axis] * delta[axis];
		}
	}

	(denom > QUAD_DEN_EPS).then(|| (-numer / denom).clamp(start, end))
}

#[inline]
fn point_aabb_signed_metric(point: Vec3, half: Vec3) -> f32 {
	let clamped = point.clamp(-half, half);
	let dist_sq = (point - clamped).length_squared();

	if dist_sq > 0.0 {
		dist_sq
	} else {
		-(half - point.abs()).min_element()
	}
}

/// Which SAT axis achieved minimum overlap between two boxes.
#[derive(Clone, Copy)]
enum BoxSatFeature {
	FaceA(usize),
	FaceB(usize),
	EdgeEdge(usize, usize),
}

#[derive(Clone, Copy)]
struct BoxSatResult {
	normal: Vec3,
	depth: f32,
	feature: BoxSatFeature,
}

/// Full 15-axis SAT + Sutherland-Hodgman face clipping for two oriented boxes.
fn box_box_manifold(
	first: &Posed,
	ext_a: Vec3,
	second: &Posed,
	ext_b: Vec3,
	margin: f32,
) -> Option<ContactManifold> {
	let axes_a = box_axes(first.rot);
	let axes_b = box_axes(second.rot);
	let delta = second.pos - first.pos;
	let sat = box_box_sat_axes(&axes_a, ext_a, &axes_b, ext_b, delta, margin)?;

	match sat.feature {
		BoxSatFeature::FaceA(axis_idx) => box_face_manifold(
			first.pos, &axes_a, ext_a, second.pos, &axes_b, ext_b, sat.normal, axis_idx, false,
			margin,
		),
		BoxSatFeature::FaceB(axis_idx) => box_face_manifold(
			second.pos,
			&axes_b,
			ext_b,
			first.pos,
			&axes_a,
			ext_a,
			-sat.normal,
			axis_idx,
			true,
			margin,
		),
		BoxSatFeature::EdgeEdge(edge_a, edge_b) => Some(box_edge_edge_contact(
			first.pos, &axes_a, ext_a, second.pos, &axes_b, ext_b, sat.normal, sat.depth, edge_a,
			edge_b,
		)),
	}
}

fn box_box_sat_axes(
	axes_a: &[Vec3; 3],
	ext_a: Vec3,
	axes_b: &[Vec3; 3],
	ext_b: Vec3,
	delta: Vec3,
	margin: f32,
) -> Option<BoxSatResult> {
	let mut best = BoxSatResult {
		normal: Vec3::Y,
		depth: f32::INFINITY,
		feature: BoxSatFeature::FaceA(0),
	};

	for (idx, &axis) in axes_a.iter().enumerate() {
		let pen = sat_penetration(axis, axes_a, ext_a, axes_b, ext_b, delta, margin)?;

		if pen < best.depth {
			best = sat_oriented(axis, delta, pen, BoxSatFeature::FaceA(idx));
		}
	}

	for (idx, &axis) in axes_b.iter().enumerate() {
		let pen = sat_penetration(axis, axes_a, ext_a, axes_b, ext_b, delta, margin)?;

		if pen + FACE_B_SLOP < best.depth {
			best = sat_oriented(axis, delta, pen, BoxSatFeature::FaceB(idx));
		}
	}

	let face_best = best.depth;

	for (idx_a, &axis_a) in axes_a.iter().enumerate() {
		for (idx_b, &axis_b) in axes_b.iter().enumerate() {
			let cross = axis_a.cross(axis_b);
			let len_sq = cross.length_squared();

			if len_sq < AXIS_EPSILON_SQ {
				continue;
			}

			let axis = cross * len_sq.sqrt().recip();
			let pen = sat_penetration(axis, axes_a, ext_a, axes_b, ext_b, delta, margin)?;

			if pen < best.depth && pen + EDGE_AXIS_SLOP < face_best * EDGE_AXIS_BIAS {
				best = sat_oriented(axis, delta, pen, BoxSatFeature::EdgeEdge(idx_a, idx_b));
			}
		}
	}

	best.depth.is_finite().then_some(best)
}

#[inline]
fn sat_penetration(
	axis: Vec3,
	axes_a: &[Vec3; 3],
	ext_a: Vec3,
	axes_b: &[Vec3; 3],
	ext_b: Vec3,
	delta: Vec3,
	margin: f32,
) -> Option<f32> {
	let proj_a = ext_a.x * axes_a[0].dot(axis).abs()
		+ ext_a.y * axes_a[1].dot(axis).abs()
		+ ext_a.z * axes_a[2].dot(axis).abs();
	let proj_b = ext_b.x * axes_b[0].dot(axis).abs()
		+ ext_b.y * axes_b[1].dot(axis).abs()
		+ ext_b.z * axes_b[2].dot(axis).abs();
	let pen = proj_a + proj_b - delta.dot(axis).abs();
	(pen > -margin).then_some(pen)
}

#[inline]
fn sat_oriented(axis: Vec3, delta: Vec3, depth: f32, feature: BoxSatFeature) -> BoxSatResult {
	let normal = if delta.dot(axis) < 0.0 { -axis } else { axis };
	BoxSatResult {
		normal,
		depth,
		feature,
	}
}

/// Clips the incident box face against the reference box's 4 side planes.
#[allow(clippy::too_many_arguments)]
fn box_face_manifold(
	ref_pos: Vec3,
	ref_axes: &[Vec3; 3],
	ref_ext: Vec3,
	inc_pos: Vec3,
	inc_axes: &[Vec3; 3],
	inc_ext: Vec3,
	ref_normal: Vec3,
	ref_axis_idx: usize,
	flip_normal: bool,
	margin: f32,
) -> Option<ContactManifold> {
	let axis_u = (ref_axis_idx + 1) % 3;
	let axis_v = (ref_axis_idx + 2) % 3;
	let side_u = ref_axes[axis_u];
	let side_v = ref_axes[axis_v];
	let ext_u = ref_ext[axis_u];
	let ext_v = ref_ext[axis_v];
	let ref_face_center = ref_pos + ref_normal * ref_ext[ref_axis_idx];
	let ref_plane_offset = ref_face_center.dot(ref_normal);

	let (inc_verts, _) = incident_box_face(inc_pos, inc_axes, inc_ext, ref_normal);
	let mut poly = [Vec3::ZERO; MAX_CLIP_VERTS];
	poly[..4].copy_from_slice(&inc_verts);
	let mut vert_count = 4;

	let side_planes = [
		(side_u, ref_pos.dot(side_u) + ext_u),
		(-side_u, -ref_pos.dot(side_u) + ext_u),
		(side_v, ref_pos.dot(side_v) + ext_v),
		(-side_v, -ref_pos.dot(side_v) + ext_v),
	];

	for (plane_normal, plane_limit) in side_planes {
		vert_count = clip_polygon_halfspace(&mut poly, vert_count, plane_normal, plane_limit);

		if vert_count == 0 {
			return None;
		}
	}

	let keep_limit = FACE_CONTACT_SLOP.max(margin);
	let mut candidates = [ContactPoint::default(); MAX_CLIP_VERTS];
	let mut cand_count = 0;

	for &vert in &poly[..vert_count] {
		let signed = vert.dot(ref_normal) - ref_plane_offset;

		if signed <= keep_limit {
			let depth = -signed;
			let contact_pt = vert + ref_normal * (depth.max(0.0) * 0.5);
			candidates[cand_count] = ContactPoint {
				point: contact_pt,
				depth,
			};
			cand_count += 1;
		}
	}

	let out_normal = if flip_normal { -ref_normal } else { ref_normal };
	ContactManifold::from_candidates(out_normal, &candidates[..cand_count])
}

/// Returns the 4 vertices of the box face most anti-aligned with `ref_normal`
/// along with a stable face id (`0..6`).
pub(crate) fn incident_box_face(
	box_pos: Vec3,
	axes: &[Vec3; 3],
	ext: Vec3,
	ref_normal: Vec3,
) -> ([Vec3; 4], u32) {
	let mut best_axis = 0;
	let mut best_dot = axes[0].dot(ref_normal).abs();

	for (idx, &axis) in axes.iter().enumerate().skip(1) {
		let dot = axis.dot(ref_normal).abs();

		if dot > best_dot {
			best_dot = dot;
			best_axis = idx;
		}
	}

	let sign = if axes[best_axis].dot(ref_normal) > 0.0 {
		-1.0
	} else {
		1.0
	};
	let face_id = (best_axis as u32) * 2 + u32::from(sign < 0.0);
	let u_idx = (best_axis + 1) % 3;
	let v_idx = (best_axis + 2) % 3;
	let center = box_pos + axes[best_axis] * (ext[best_axis] * sign);
	let vec_u = axes[u_idx] * ext[u_idx];
	let vec_v = axes[v_idx] * ext[v_idx];

	let verts = [
		center - vec_u - vec_v,
		center + vec_u - vec_v,
		center + vec_u + vec_v,
		center - vec_u + vec_v,
	];
	(verts, face_id)
}

/// Sutherland-Hodgman clips `poly[..count]` to the half-space
/// `dot(p, plane_normal) <= plane_limit`.
pub(crate) fn clip_polygon_halfspace(
	poly: &mut [Vec3; MAX_CLIP_VERTS],
	count: usize,
	plane_normal: Vec3,
	plane_limit: f32,
) -> usize {
	if count == 0 {
		return 0;
	}

	let mut output = [Vec3::ZERO; MAX_CLIP_VERTS];
	let mut out_count = 0;
	let mut prev = poly[count - 1];
	let mut prev_dist = prev.dot(plane_normal) - plane_limit;

	for &curr in &poly[..count] {
		let curr_dist = curr.dot(plane_normal) - plane_limit;
		let prev_in = prev_dist <= 0.0;
		let curr_in = curr_dist <= 0.0;

		if prev_in != curr_in && out_count < MAX_CLIP_VERTS {
			let denom = prev_dist - curr_dist;
			let alpha = if denom.abs() > 1.0e-12 {
				(prev_dist / denom).clamp(0.0, 1.0)
			} else {
				0.5
			};
			output[out_count] = prev.lerp(curr, alpha);
			out_count += 1;
		}

		if curr_in && out_count < MAX_CLIP_VERTS {
			output[out_count] = curr;
			out_count += 1;
		}

		prev = curr;
		prev_dist = curr_dist;
	}

	poly[..out_count].copy_from_slice(&output[..out_count]);
	out_count
}

/// Exact closest-points contact between two box support edges on an edge-edge
/// separating axis.
#[allow(clippy::too_many_arguments)]
fn box_edge_edge_contact(
	pos_a: Vec3,
	axes_a: &[Vec3; 3],
	ext_a: Vec3,
	pos_b: Vec3,
	axes_b: &[Vec3; 3],
	ext_b: Vec3,
	normal: Vec3,
	depth: f32,
	edge_a: usize,
	edge_b: usize,
) -> ContactManifold {
	let (first_start, first_end) = support_edge(pos_a, axes_a, ext_a, edge_a, normal);
	let (second_start, second_end) = support_edge(pos_b, axes_b, ext_b, edge_b, -normal);
	let (on_a, on_b) = closest_points_segments(first_start, first_end, second_start, second_end);
	let point = (on_a + on_b) * 0.5;
	ContactManifold::single(normal, point, depth)
}

fn support_edge(
	pos: Vec3,
	axes: &[Vec3; 3],
	ext: Vec3,
	edge_axis: usize,
	direction: Vec3,
) -> (Vec3, Vec3) {
	let mut mid = pos;

	for idx in 0..3 {
		if idx != edge_axis {
			let sign = if axes[idx].dot(direction) >= 0.0 {
				1.0
			} else {
				-1.0
			};
			mid += axes[idx] * (ext[idx] * sign);
		}
	}

	let half_edge = axes[edge_axis] * ext[edge_axis];
	(mid - half_edge, mid + half_edge)
}

/// Reduces a slice of `> 4` contact candidates to 4 well-spread points that
/// keep the deepest point and maximize the quad support area along `normal`.
fn reduce_manifold_points(normal: Vec3, candidates: &[ContactPoint]) -> ContactManifold {
	let idx_0 = deepest_candidate_index(candidates);
	let pt_0 = candidates[idx_0].point;

	let idx_1 = farthest_from(candidates, pt_0, idx_0);
	let pt_1 = candidates[idx_1].point;

	let idx_2 = max_triangle_vertex(candidates, pt_0, pt_1, normal, idx_0, idx_1);
	let pt_2 = candidates[idx_2].point;

	let idx_3 = max_quad_vertex(
		candidates,
		[pt_0, pt_1, pt_2],
		normal,
		[idx_0, idx_1, idx_2],
	);

	ContactManifold {
		normal,
		points: [
			candidates[idx_0],
			candidates[idx_1],
			candidates[idx_2],
			candidates[idx_3],
		],
		count: MAX_MANIFOLD_POINTS,
	}
}

fn deepest_candidate_index(candidates: &[ContactPoint]) -> usize {
	let mut best = 0;

	for idx in 1..candidates.len() {
		if candidates[idx].depth > candidates[best].depth {
			best = idx;
		}
	}

	best
}

fn farthest_from(candidates: &[ContactPoint], anchor: Vec3, skip: usize) -> usize {
	let mut best = usize::from(skip == 0);
	let mut best_dist = -1.0_f32;

	for (idx, cand) in candidates.iter().enumerate() {
		if idx == skip {
			continue;
		}

		let dist_sq = cand.point.distance_squared(anchor);

		if dist_sq > best_dist {
			best_dist = dist_sq;
			best = idx;
		}
	}

	best
}

fn max_triangle_vertex(
	candidates: &[ContactPoint],
	pt_0: Vec3,
	pt_1: Vec3,
	normal: Vec3,
	skip_0: usize,
	skip_1: usize,
) -> usize {
	let edge = pt_1 - pt_0;
	let mut best = 0;
	let mut best_area = -1.0_f32;

	for (idx, cand) in candidates.iter().enumerate() {
		if idx == skip_0 || idx == skip_1 {
			continue;
		}

		let area = edge.cross(cand.point - pt_0).dot(normal).abs();

		if area > best_area {
			best_area = area;
			best = idx;
		}
	}

	best
}

fn max_quad_vertex(
	candidates: &[ContactPoint],
	tri: [Vec3; 3],
	normal: Vec3,
	skip: [usize; 3],
) -> usize {
	let [pt_0, pt_1, pt_2] = tri;
	let base_sign = (pt_1 - pt_0).cross(pt_2 - pt_0).dot(normal);
	let mut best = 0;
	let mut best_score = -1.0_f32;

	for (idx, cand) in candidates.iter().enumerate() {
		if skip.contains(&idx) {
			continue;
		}

		let pt = cand.point;
		let area_a = (pt_1 - pt_0).cross(pt - pt_0).dot(normal);
		let area_b = (pt_2 - pt_1).cross(pt - pt_1).dot(normal);
		let area_c = (pt_0 - pt_2).cross(pt - pt_2).dot(normal);
		// Prefer points extending the convex hull outward from the triangle.
		let score = if base_sign >= 0.0 {
			(-area_a).max(-area_b).max(-area_c)
		} else {
			area_a.max(area_b).max(area_c)
		};
		let fallback = score.max(area_a.abs().max(area_b.abs()).max(area_c.abs()) * 0.25);

		if fallback > best_score {
			best_score = fallback;
			best = idx;
		}
	}

	best
}
