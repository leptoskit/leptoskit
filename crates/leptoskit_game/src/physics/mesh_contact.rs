//! Narrowphase contact generation between dynamic primitive shapes (spheres,
//! boxes, capsules, and compound sub-shapes) and BVH-accelerated [`TriangleMesh`]
//! colliders.

use glam::Quat;
use glam::Vec3;

use super::geometry::Posed;
use super::geometry::box_axes;
use super::geometry::capsule_segment;
use super::geometry::closest_point_on_segment;
use super::geometry::closest_point_on_triangle;
use super::geometry::closest_points_segments;
use super::manifold::ContactManifold;
use super::manifold::ContactPoint;
use super::manifold::MAX_CLIP_VERTS;
use super::manifold::clip_polygon_halfspace;
use super::manifold::incident_box_face;
use super::types::ColliderShape;
use super::types::collider_aabb;
use crate::triangle_mesh::TriangleMesh;

/// Normal cosine threshold for merging coplanar / near-coplanar triangle contacts
/// into a single contact manifold cluster.
const NORMAL_CLUSTER_COS: f32 = 0.985;
/// Maximum distinct normal clusters retained per primitive vs mesh query.
const MAX_CLUSTERS: usize = 4;
/// Maximum raw candidate points buffered per normal cluster before reduction.
const MAX_CLUSTER_CANDIDATES: usize = 32;
/// Minimum squared distance below which two local triangle contacts merge.
const LOCAL_MERGE_DIST_SQ: f32 = 1.0e-5;
/// Small coplanar slop used when clipping box faces against triangles.
const TRI_FACE_SLOP: f32 = 2.0e-3;
/// Minimum triangle normal squared length to treat a triangle as non-degenerate.
const TRI_AREA_EPS_SQ: f32 = 1.0e-12;
/// Maximum shallow-penetration ratio relative to box projection along `tri_normal`
/// for which the triangle face normal is kept over internal edge axes.
const SHALLOW_FACE_RATIO: f32 = 0.35;
/// Absolute shallow-penetration floor (meters) for keeping the triangle face normal.
const SHALLOW_FACE_DEPTH: f32 = 0.06;
/// Minimum squared length for a valid SAT cross axis.
const SAT_CROSS_EPS_SQ: f32 = 1.0e-6;
/// Minimum alignment with face normal for suppressing grazing seam contacts.
const GRAZING_EDGE_COS: f32 = 0.5;
/// Depth ratio below which a grazing edge contact next to a face contact is dropped.
const GRAZING_DEPTH_RATIO: f32 = 0.5;

/// One triangle contact in mesh-local space before clustering into manifolds.
#[derive(Clone, Copy)]
struct LocalTriHit {
	point: Vec3,
	normal: Vec3,
	depth: f32,
	is_face: bool,
}

#[derive(Clone, Copy)]
struct NormalCluster {
	normal: Vec3,
	has_face: bool,
	max_depth: f32,
	points: [ContactPoint; MAX_CLUSTER_CANDIDATES],
	count: usize,
}

impl NormalCluster {
	const fn empty() -> Self {
		let zero = ContactPoint {
			point: Vec3::ZERO,
			depth: 0.0,
		};
		Self {
			normal: Vec3::Y,
			has_face: false,
			max_depth: 0.0,
			points: [zero; MAX_CLUSTER_CANDIDATES],
			count: 0,
		}
	}

	fn push(&mut self, hit: LocalTriHit) {
		self.has_face |= hit.is_face;

		if hit.depth > self.max_depth {
			self.max_depth = hit.depth;
		}

		let contact = ContactPoint {
			point: hit.point,
			depth: hit.depth,
		};

		if let Some(existing) = self.points[..self.count]
			.iter_mut()
			.find(|kept| kept.point.distance_squared(contact.point) < LOCAL_MERGE_DIST_SQ)
		{
			if contact.depth > existing.depth {
				*existing = contact;
			}

			return;
		}

		if self.count < MAX_CLUSTER_CANDIDATES {
			self.points[self.count] = contact;
			self.count += 1;
			return;
		}

		let mut shallow = 0;

		for idx in 1..self.count {
			if self.points[idx].depth < self.points[shallow].depth {
				shallow = idx;
			}
		}

		if contact.depth > self.points[shallow].depth {
			self.points[shallow] = contact;
		}
	}
}

/// Precomputed local box basis reused across every triangle visited in the BVH.
#[derive(Clone, Copy)]
struct LocalBoxCache {
	pos: Vec3,
	inv_rot: Quat,
	axes: [Vec3; 3],
	half: Vec3,
}

impl LocalBoxCache {
	fn new(pose: &Posed, half: Vec3) -> Self {
		Self {
			pos: pose.pos,
			inv_rot: pose.rot.conjugate(),
			axes: box_axes(pose.rot),
			half,
		}
	}
}

/// Generates clustered world-space contact manifolds between a static
/// [`TriangleMesh`] placed at `(mesh_pos, mesh_rot)` (body A) and a primitive
/// shape `shape_pose` (body B). Normals point from mesh A toward shape B.
pub(crate) fn collide_mesh_shape(
	mesh: &TriangleMesh,
	mesh_pos: Vec3,
	mesh_rot: Quat,
	shape_pose: &Posed,
	margin: f32,
	out: &mut Vec<ContactManifold>,
) {
	if matches!(shape_pose.shape, ColliderShape::Plane { .. }) {
		return;
	}

	let inv_rot = mesh_rot.conjugate();
	let local_pose = Posed {
		pos: inv_rot * (shape_pose.pos - mesh_pos),
		rot: (inv_rot * shape_pose.rot).normalize(),
		shape: shape_pose.shape,
	};
	let (local_min, local_max) = collider_aabb(local_pose.pos, local_pose.rot, local_pose.shape);
	let pad = Vec3::splat(TRI_FACE_SLOP + margin);
	let mut clusters = [NormalCluster::empty(); MAX_CLUSTERS];
	let mut cluster_count = 0;

	match local_pose.shape {
		ColliderShape::Box { half_extents } => {
			let cache = LocalBoxCache::new(&local_pose, half_extents);
			mesh.visit_triangles_in_aabb(local_min - pad, local_max + pad, |_, corners| {
				box_vs_triangle(&cache, margin, corners, &mut clusters, &mut cluster_count);
			});
		}
		ColliderShape::Sphere { radius } => {
			mesh.visit_triangles_in_aabb(local_min - pad, local_max + pad, |_, corners| {
				if let Some(hit) = sphere_vs_triangle(local_pose.pos, radius, margin, corners) {
					insert_cluster_hit(&mut clusters, &mut cluster_count, hit);
				}
			});
		}
		ColliderShape::Capsule {
			radius,
			half_height,
		} => {
			let (end_a, end_b) = capsule_segment(local_pose.pos, local_pose.rot, half_height);
			mesh.visit_triangles_in_aabb(local_min - pad, local_max + pad, |_, corners| {
				capsule_vs_triangle(
					local_pose.pos,
					end_a,
					end_b,
					radius,
					margin,
					corners,
					&mut clusters,
					&mut cluster_count,
				);
			});
		}
		ColliderShape::Plane { .. } => {}
	}

	emit_world_clusters(&clusters[..cluster_count], mesh_pos, mesh_rot, out);
}

fn emit_world_clusters(
	clusters: &[NormalCluster],
	mesh_pos: Vec3,
	mesh_rot: Quat,
	out: &mut Vec<ContactManifold>,
) {
	let strongest_face = clusters
		.iter()
		.filter(|cluster| cluster.has_face)
		.max_by(|first, second| first.max_depth.total_cmp(&second.max_depth));

	for cluster in clusters {
		if !cluster.has_face
			&& let Some(face) = strongest_face
			&& cluster.normal.dot(face.normal).abs() < GRAZING_EDGE_COS
			&& cluster.max_depth < face.max_depth * GRAZING_DEPTH_RATIO
		{
			continue;
		}

		let world_normal = (mesh_rot * cluster.normal).normalize_or(Vec3::Y);
		let mut world_pts = [ContactPoint::default(); MAX_CLUSTER_CANDIDATES];

		for (idx, pt) in cluster.points[..cluster.count].iter().enumerate() {
			world_pts[idx] = ContactPoint {
				point: mesh_pos + mesh_rot * pt.point,
				depth: pt.depth,
			};
		}

		if let Some(manifold) =
			ContactManifold::from_candidates(world_normal, &world_pts[..cluster.count])
		{
			out.push(manifold);
		}
	}
}

fn insert_cluster_hit(
	clusters: &mut [NormalCluster; MAX_CLUSTERS],
	cluster_count: &mut usize,
	hit: LocalTriHit,
) {
	for cluster in &mut clusters[..*cluster_count] {
		if cluster.normal.dot(hit.normal) >= NORMAL_CLUSTER_COS {
			cluster.push(hit);
			return;
		}
	}

	if *cluster_count < MAX_CLUSTERS {
		let idx = *cluster_count;
		clusters[idx] = NormalCluster::empty();
		clusters[idx].normal = hit.normal;
		clusters[idx].push(hit);
		*cluster_count += 1;
		return;
	}

	let mut weakest = 0;

	for idx in 1..MAX_CLUSTERS {
		if clusters[idx].max_depth < clusters[weakest].max_depth {
			weakest = idx;
		}
	}

	if hit.depth > clusters[weakest].max_depth {
		clusters[weakest] = NormalCluster::empty();
		clusters[weakest].normal = hit.normal;
		clusters[weakest].push(hit);
	}
}

#[inline]
fn triangle_face_normal(corners: [Vec3; 3]) -> Option<Vec3> {
	let raw = (corners[1] - corners[0]).cross(corners[2] - corners[0]);
	let len_sq = raw.length_squared();
	(len_sq > TRI_AREA_EPS_SQ).then(|| raw * len_sq.sqrt().recip())
}

fn sphere_vs_triangle(
	center: Vec3,
	radius: f32,
	margin: f32,
	corners: [Vec3; 3],
) -> Option<LocalTriHit> {
	let face_normal = triangle_face_normal(corners)?;
	let (closest, is_face) = closest_point_on_triangle(corners, center);
	let diff = center - closest;
	let dist_sq = diff.length_squared();
	let reach = radius + margin;

	if dist_sq >= reach * reach {
		return None;
	}

	let side = (center - corners[0]).dot(face_normal);
	let oriented_face = if side < 0.0 {
		-face_normal
	} else {
		face_normal
	};
	let dist = dist_sq.sqrt();
	let normal = if is_face || dist <= 1.0e-6 {
		oriented_face
	} else {
		diff / dist
	};

	Some(LocalTriHit {
		point: closest,
		normal,
		depth: radius - dist,
		is_face,
	})
}

#[allow(clippy::too_many_arguments)]
fn capsule_vs_triangle(
	center: Vec3,
	end_a: Vec3,
	end_b: Vec3,
	radius: f32,
	margin: f32,
	corners: [Vec3; 3],
	clusters: &mut [NormalCluster; MAX_CLUSTERS],
	cluster_count: &mut usize,
) {
	let Some(face_normal) = triangle_face_normal(corners) else {
		return;
	};
	let oriented_face = if (center - corners[0]).dot(face_normal) < 0.0 {
		-face_normal
	} else {
		face_normal
	};

	let mut added_any = false;

	for end in [end_a, end_b] {
		if let Some(mut hit) = sphere_vs_triangle(end, radius, margin, corners) {
			if hit.is_face && hit.normal.dot(oriented_face) < 0.0 {
				hit.normal = oriented_face;
				hit.depth = radius - (end - corners[0]).dot(oriented_face);
			}

			insert_cluster_hit(clusters, cluster_count, hit);
			added_any = true;
		}
	}

	if let Some(mid_hit) =
		capsule_mid_vs_triangle(end_a, end_b, radius, corners, oriented_face, added_any)
	{
		insert_cluster_hit(clusters, cluster_count, mid_hit);
	}
}

fn capsule_mid_vs_triangle(
	end_a: Vec3,
	end_b: Vec3,
	radius: f32,
	corners: [Vec3; 3],
	oriented_face: Vec3,
	had_endpoint_hit: bool,
) -> Option<LocalTriHit> {
	let height_a = (end_a - corners[0]).dot(oriented_face);
	let height_b = (end_b - corners[0]).dot(oriented_face);

	if height_a * height_b < 0.0 {
		let ratio = height_a / (height_a - height_b);
		let pierce = end_a.lerp(end_b, ratio);
		let (closest, is_face) = closest_point_on_triangle(corners, pierce);

		if is_face {
			let depth = radius - height_a.min(height_b);

			if depth > 0.0 {
				return Some(LocalTriHit {
					point: closest,
					normal: oriented_face,
					depth,
					is_face: true,
				});
			}
		}
	}

	if had_endpoint_hit {
		return None;
	}

	capsule_edges_vs_triangle(end_a, end_b, radius, corners, oriented_face)
}

fn capsule_edges_vs_triangle(
	end_a: Vec3,
	end_b: Vec3,
	radius: f32,
	corners: [Vec3; 3],
	oriented_face: Vec3,
) -> Option<LocalTriHit> {
	let edges = [
		(corners[0], corners[1]),
		(corners[1], corners[2]),
		(corners[2], corners[0]),
	];
	let mut best_dist_sq = radius * radius;
	let mut best_pair = None;

	for (edge_start, edge_end) in edges {
		let (on_seg, on_edge) = closest_points_segments(end_a, end_b, edge_start, edge_end);
		let dist_sq = on_seg.distance_squared(on_edge);

		if dist_sq < best_dist_sq {
			best_dist_sq = dist_sq;
			best_pair = Some((on_seg, on_edge));
		}
	}

	let (on_seg, on_edge) = best_pair?;
	let dist = best_dist_sq.sqrt();
	let raw_normal = if dist > 1.0e-6 {
		(on_seg - on_edge) / dist
	} else {
		oriented_face
	};
	let normal = if raw_normal.dot(oriented_face) < -0.5 {
		oriented_face
	} else {
		raw_normal
	};

	Some(LocalTriHit {
		point: on_edge,
		normal,
		depth: radius - dist,
		is_face: false,
	})
}

/// Fast Akenine-Möller box-local 13-axis SAT + incident-face polygon clipping.
/// Rejects non-overlapping triangles in box-local space with zero `sqrt` calls
/// on the 99% shallow surface-contact path.
fn box_vs_triangle(
	cache: &LocalBoxCache,
	margin: f32,
	corners: [Vec3; 3],
	clusters: &mut [NormalCluster; MAX_CLUSTERS],
	cluster_count: &mut usize,
) {
	let vert_0 = cache.inv_rot * (corners[0] - cache.pos);
	let vert_1 = cache.inv_rot * (corners[1] - cache.pos);
	let vert_2 = cache.inv_rot * (corners[2] - cache.pos);
	let tri_min = vert_0.min(vert_1).min(vert_2);
	let tri_max = vert_0.max(vert_1).max(vert_2);
	let bound = cache.half + Vec3::splat(margin);

	if tri_min.cmpgt(bound).any() || tri_max.cmplt(-bound).any() {
		return;
	}

	let Some(face_normal) = triangle_face_normal(corners) else {
		return;
	};
	let centroid = (corners[0] + corners[1] + corners[2]) * (1.0 / 3.0);
	let oriented_face = if (cache.pos - centroid).dot(face_normal) < 0.0 {
		-face_normal
	} else {
		face_normal
	};

	let box_radius = cache.half.x * cache.axes[0].dot(oriented_face).abs()
		+ cache.half.y * cache.axes[1].dot(oriented_face).abs()
		+ cache.half.z * cache.axes[2].dot(oriented_face).abs();
	let center_dist = (cache.pos - corners[0]).dot(oriented_face);
	let tri_pen = box_radius - center_dist;

	if tri_pen <= -margin || center_dist + box_radius <= -margin {
		return;
	}

	if !local_edge_axes_overlap([vert_0, vert_1, vert_2], cache.half, margin) {
		return;
	}

	let shallow_limit = (box_radius * SHALLOW_FACE_RATIO).max(SHALLOW_FACE_DEPTH);

	if center_dist > 0.0 && tri_pen <= shallow_limit {
		emit_box_tri_face_contacts(
			cache,
			corners,
			oriented_face,
			tri_pen,
			margin,
			clusters,
			cluster_count,
		);
		return;
	}

	let (min_pen, min_axis) =
		deep_box_tri_axis(cache, corners, centroid, tri_pen, oriented_face, margin);

	if min_axis.dot(oriented_face) > 0.99 {
		emit_box_tri_face_contacts(
			cache,
			corners,
			oriented_face,
			tri_pen,
			margin,
			clusters,
			cluster_count,
		);
		return;
	}

	let contact_pt = closest_box_tri_edge_point(cache, corners, min_axis);
	insert_cluster_hit(
		clusters,
		cluster_count,
		LocalTriHit {
			point: contact_pt,
			normal: min_axis,
			depth: min_pen,
			is_face: false,
		},
	);
}

/// Tests all 9 box-axis × triangle-edge separating axes directly in box-local
/// space using un-normalized cross products.
fn local_edge_axes_overlap(verts: [Vec3; 3], half: Vec3, margin: f32) -> bool {
	let [v0, v1, v2] = verts;
	let edges = [v1 - v0, v2 - v1, v0 - v2];

	for edge in edges {
		// Axis X × edge = (0, -edge.z, edge.y)
		if separated_on_2d(
			-edge.z,
			edge.y,
			(v0.y, v0.z),
			(v1.y, v1.z),
			(v2.y, v2.z),
			(half.y, half.z),
			margin,
		) {
			return false;
		}

		// Axis Y × edge = (edge.z, 0, -edge.x)
		if separated_on_2d(
			edge.z,
			-edge.x,
			(v0.x, v0.z),
			(v1.x, v1.z),
			(v2.x, v2.z),
			(half.x, half.z),
			margin,
		) {
			return false;
		}

		// Axis Z × edge = (-edge.y, edge.x, 0)
		if separated_on_2d(
			-edge.y,
			edge.x,
			(v0.x, v0.y),
			(v1.x, v1.y),
			(v2.x, v2.y),
			(half.x, half.y),
			margin,
		) {
			return false;
		}
	}

	true
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn separated_on_2d(
	ax_first: f32,
	ax_second: f32,
	pt_0: (f32, f32),
	pt_1: (f32, f32),
	pt_2: (f32, f32),
	half: (f32, f32),
	margin: f32,
) -> bool {
	let len_sq = ax_first * ax_first + ax_second * ax_second;

	if len_sq < SAT_CROSS_EPS_SQ {
		return false;
	}

	let proj_0 = ax_first * pt_0.0 + ax_second * pt_0.1;
	let proj_1 = ax_first * pt_1.0 + ax_second * pt_1.1;
	let proj_2 = ax_first * pt_2.0 + ax_second * pt_2.1;
	let tri_min = proj_0.min(proj_1).min(proj_2);
	let tri_max = proj_0.max(proj_1).max(proj_2);
	let box_r = half.0 * ax_first.abs() + half.1 * ax_second.abs();
	let pen = (box_r - tri_min).min(tri_max + box_r);

	if pen > 0.0 {
		return false;
	}

	if margin <= 0.0 {
		return true;
	}

	pen * pen >= margin * margin * len_sq
}

/// Evaluates normalized penetration across box face and edge-cross axes for
/// deep or edge-on box-triangle contacts.
fn deep_box_tri_axis(
	cache: &LocalBoxCache,
	corners: [Vec3; 3],
	centroid: Vec3,
	initial_pen: f32,
	initial_axis: Vec3,
	margin: f32,
) -> (f32, Vec3) {
	let mut min_pen = initial_pen;
	let mut best_axis = initial_axis;

	for (axis_idx, &axis) in cache.axes.iter().enumerate() {
		if let Some(pen) = tri_box_axis_pen(axis, cache, corners, Some(axis_idx), margin)
			&& pen < min_pen
		{
			min_pen = pen;
			best_axis = orient_toward(axis, cache.pos - centroid);
		}
	}

	let tri_edges = [
		corners[1] - corners[0],
		corners[2] - corners[1],
		corners[0] - corners[2],
	];

	for &box_axis in &cache.axes {
		for &tri_edge in &tri_edges {
			let cross = box_axis.cross(tri_edge);
			let len_sq = cross.length_squared();

			if len_sq < SAT_CROSS_EPS_SQ {
				continue;
			}

			let axis = cross * len_sq.sqrt().recip();

			if let Some(pen) = tri_box_axis_pen(axis, cache, corners, None, margin)
				&& pen < min_pen
			{
				min_pen = pen;
				best_axis = orient_toward(axis, cache.pos - centroid);
			}
		}
	}

	(min_pen, best_axis)
}

#[inline]
fn orient_toward(axis: Vec3, delta: Vec3) -> Vec3 {
	if delta.dot(axis) < 0.0 { -axis } else { axis }
}

fn tri_box_axis_pen(
	axis: Vec3,
	cache: &LocalBoxCache,
	corners: [Vec3; 3],
	known_box_axis: Option<usize>,
	margin: f32,
) -> Option<f32> {
	let box_center = cache.pos.dot(axis);
	let box_r = match known_box_axis {
		Some(idx) => cache.half[idx],
		None => {
			cache.half.x * cache.axes[0].dot(axis).abs()
				+ cache.half.y * cache.axes[1].dot(axis).abs()
				+ cache.half.z * cache.axes[2].dot(axis).abs()
		}
	};
	let proj_0 = corners[0].dot(axis);
	let proj_1 = corners[1].dot(axis);
	let proj_2 = corners[2].dot(axis);
	let tri_min = proj_0.min(proj_1).min(proj_2);
	let tri_max = proj_0.max(proj_1).max(proj_2);
	let pen = ((box_center + box_r) - tri_min).min(tri_max - (box_center - box_r));
	(pen > -margin).then_some(pen)
}

/// Clips the box's incident face against the triangle's 3 edge prisms to
/// produce accurate multi-point face contacts along `oriented_face`.
#[allow(clippy::too_many_arguments)]
fn emit_box_tri_face_contacts(
	cache: &LocalBoxCache,
	corners: [Vec3; 3],
	oriented_face: Vec3,
	tri_pen: f32,
	margin: f32,
	clusters: &mut [NormalCluster; MAX_CLUSTERS],
	cluster_count: &mut usize,
) {
	let (inc_verts, _) = incident_box_face(cache.pos, &cache.axes, cache.half, oriented_face);
	let mut poly = [Vec3::ZERO; MAX_CLIP_VERTS];
	poly[..4].copy_from_slice(&inc_verts);
	let mut vert_count = 4;

	let winding_positive = (corners[1] - corners[0])
		.cross(corners[2] - corners[0])
		.dot(oriented_face)
		>= 0.0;
	let ordered = if winding_positive {
		corners
	} else {
		[corners[0], corners[2], corners[1]]
	};
	let edges = [
		(ordered[0], ordered[1]),
		(ordered[1], ordered[2]),
		(ordered[2], ordered[0]),
	];

	for (edge_start, edge_end) in edges {
		let outward = (edge_end - edge_start)
			.cross(oriented_face)
			.normalize_or_zero();

		if outward.length_squared() < SAT_CROSS_EPS_SQ {
			continue;
		}

		vert_count = clip_polygon_halfspace(
			&mut poly,
			vert_count,
			outward,
			edge_start.dot(outward) + TRI_FACE_SLOP,
		);

		if vert_count == 0 {
			break;
		}
	}

	let plane_offset = ordered[0].dot(oriented_face);
	let keep_limit = TRI_FACE_SLOP.max(margin);
	let mut emitted = false;

	for &vert in &poly[..vert_count] {
		let signed = vert.dot(oriented_face) - plane_offset;

		if signed <= keep_limit {
			let depth = -signed;
			let contact_pt = vert + oriented_face * (depth.max(0.0) * 0.5);
			insert_cluster_hit(
				clusters,
				cluster_count,
				LocalTriHit {
					point: contact_pt,
					normal: oriented_face,
					depth,
					is_face: true,
				},
			);
			emitted = true;
		}
	}

	if !emitted {
		let fallback = box_support_point(cache, -oriented_face);
		let (closest, _) = closest_point_on_triangle(corners, fallback);
		insert_cluster_hit(
			clusters,
			cluster_count,
			LocalTriHit {
				point: closest,
				normal: oriented_face,
				depth: tri_pen,
				is_face: true,
			},
		);
	}
}

fn closest_box_tri_edge_point(cache: &LocalBoxCache, corners: [Vec3; 3], normal: Vec3) -> Vec3 {
	let support = box_support_point(cache, -normal);
	let (on_tri, _) = closest_point_on_triangle(corners, support);
	let edges = [
		(corners[0], corners[1]),
		(corners[1], corners[2]),
		(corners[2], corners[0]),
	];
	let mut best = on_tri;
	let mut best_dist = support.distance_squared(on_tri);

	for (start, end) in edges {
		let cand = closest_point_on_segment(start, end, support);
		let dist = support.distance_squared(cand);

		if dist < best_dist {
			best_dist = dist;
			best = cand;
		}
	}

	best
}

#[inline]
fn box_support_point(cache: &LocalBoxCache, direction: Vec3) -> Vec3 {
	let sign_x = if cache.axes[0].dot(direction) >= 0.0 {
		1.0
	} else {
		-1.0
	};
	let sign_y = if cache.axes[1].dot(direction) >= 0.0 {
		1.0
	} else {
		-1.0
	};
	let sign_z = if cache.axes[2].dot(direction) >= 0.0 {
		1.0
	} else {
		-1.0
	};
	cache.pos
		+ cache.axes[0] * (cache.half.x * sign_x)
		+ cache.axes[1] * (cache.half.y * sign_y)
		+ cache.axes[2] * (cache.half.z * sign_z)
}
