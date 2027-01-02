//! Exact deterministic triangle geometry primitives in `f32`/`f64` precision:
//! Möller triangle-triangle intersection, Ericson §5.1.5 closest-point-on-triangle with
//! Voronoi features, and Baerentzen & Aanaes angle-weighted pseudonormals.
use crate::kernel::Mesh;
use glam::{DVec3, Vec3};
use rustc_hash::FxHashMap;

const COPLANAR_EPS: f64 = 1e-10;
const INTERSECT_EPS: f64 = 1e-11;
const BARY_EDGE_EPS: f32 = 1e-6;

/// Voronoi feature of a triangle where a closest-point query landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriFeature {
	VertexA,
	VertexB,
	VertexC,
	EdgeAb,
	EdgeBc,
	EdgeCa,
	Face,
}

/// Closest-point result on a single triangle.
#[derive(Clone, Copy, Debug)]
pub struct ClosestTriPoint {
	pub point: Vec3,
	pub dist_sq: f32,
	pub feature: TriFeature,
}

/// Precomputed face, edge, and angle-weighted vertex pseudonormals for one triangle.
#[derive(Clone, Copy)]
pub(super) struct TriPseudoNormals {
	pub(super) face: Vec3,
	pub(super) edges: [Vec3; 3],
	pub(super) verts: [Vec3; 3],
}

fn make_closest(query: Vec3, closest: Vec3, feature: TriFeature) -> ClosestTriPoint {
	ClosestTriPoint {
		point: closest,
		dist_sq: (query - closest).length_squared(),
		feature,
	}
}

fn classify_interior_feature(bary_u: f32, bary_v: f32, bary_w: f32) -> TriFeature {
	let zero_u = bary_u <= BARY_EDGE_EPS;
	let zero_v = bary_v <= BARY_EDGE_EPS;
	let zero_w = bary_w <= BARY_EDGE_EPS;

	match (zero_u, zero_v, zero_w) {
		(true, true, _) => TriFeature::VertexC,
		(true, _, true) => TriFeature::VertexB,
		(true, false, false) => TriFeature::EdgeBc,
		(false, true, true) => TriFeature::VertexA,
		(false, true, false) => TriFeature::EdgeCa,
		(false, false, true) => TriFeature::EdgeAb,
		(false, false, false) => TriFeature::Face,
	}
}

struct VoronoiDots {
	edge_first: Vec3,
	edge_second: Vec3,
	first_a: f32,
	second_a: f32,
	first_b: f32,
	second_b: f32,
	first_c: f32,
	second_c: f32,
}

fn voronoi_vertex_region(
	point: Vec3,
	[vert_a, vert_b, vert_c]: [Vec3; 3],
	dots: &VoronoiDots,
) -> Option<ClosestTriPoint> {
	if dots.first_a <= 0. && dots.second_a <= 0. {
		return Some(make_closest(point, vert_a, TriFeature::VertexA));
	}

	if dots.first_b >= 0. && dots.second_b <= dots.first_b {
		return Some(make_closest(point, vert_b, TriFeature::VertexB));
	}

	if dots.second_c >= 0. && dots.first_c <= dots.second_c {
		return Some(make_closest(point, vert_c, TriFeature::VertexC));
	}

	None
}

fn voronoi_edge_region(
	point: Vec3,
	[vert_a, vert_b, vert_c]: [Vec3; 3],
	dots: &VoronoiDots,
	areas: [f32; 3],
) -> Option<ClosestTriPoint> {
	let [area_a, area_b, area_c] = areas;

	if area_c <= 0. && dots.first_a >= 0. && dots.first_b <= 0. {
		let ratio = dots.first_a / (dots.first_a - dots.first_b);

		return Some(make_closest(
			point,
			vert_a + dots.edge_first * ratio,
			TriFeature::EdgeAb,
		));
	}

	if area_b <= 0. && dots.second_a >= 0. && dots.second_c <= 0. {
		let ratio = dots.second_a / (dots.second_a - dots.second_c);

		return Some(make_closest(
			point,
			vert_a + dots.edge_second * ratio,
			TriFeature::EdgeCa,
		));
	}

	let bc_from_b = dots.second_b - dots.first_b;
	let bc_from_c = dots.first_c - dots.second_c;

	if area_a <= 0. && bc_from_b >= 0. && bc_from_c >= 0. {
		let ratio = bc_from_b / (bc_from_b + bc_from_c);

		return Some(make_closest(
			point,
			vert_b + (vert_c - vert_b) * ratio,
			TriFeature::EdgeBc,
		));
	}

	None
}

/// Exact closest point on triangle `(vert_a, vert_b, vert_c)` and its Voronoi feature (Ericson §5.1.5).
pub fn closest_point_triangle(point: Vec3, tri: [Vec3; 3]) -> ClosestTriPoint {
	let [vert_a, vert_b, vert_c] = tri;
	let edge_first = vert_b - vert_a;
	let edge_second = vert_c - vert_a;
	let delta_a = point - vert_a;
	let delta_b = point - vert_b;
	let delta_c = point - vert_c;

	let dots = VoronoiDots {
		edge_first,
		edge_second,
		first_a: edge_first.dot(delta_a),
		second_a: edge_second.dot(delta_a),
		first_b: edge_first.dot(delta_b),
		second_b: edge_second.dot(delta_b),
		first_c: edge_first.dot(delta_c),
		second_c: edge_second.dot(delta_c),
	};

	if let Some(hit) = voronoi_vertex_region(point, tri, &dots) {
		return hit;
	}

	let area_a = dots.first_b * dots.second_c - dots.first_c * dots.second_b;
	let area_b = dots.first_c * dots.second_a - dots.first_a * dots.second_c;
	let area_c = dots.first_a * dots.second_b - dots.first_b * dots.second_a;

	if let Some(hit) = voronoi_edge_region(point, tri, &dots, [area_a, area_b, area_c]) {
		return hit;
	}

	let denom = 1. / (area_a + area_b + area_c);
	let bary_v = area_b * denom;
	let bary_w = area_c * denom;
	let bary_u = 1. - bary_v - bary_w;
	let closest = vert_a + edge_first * bary_v + edge_second * bary_w;
	make_closest(
		point,
		closest,
		classify_interior_feature(bary_u, bary_v, bary_w),
	)
}

fn edge_key(first: usize, second: usize) -> (usize, usize) {
	if first < second {
		(first, second)
	} else {
		(second, first)
	}
}

/// Computes Baerentzen & Aanaes angle-weighted face, edge, and vertex pseudonormals for
/// every face of a closed oriented collider mesh.
pub(super) fn compute_pseudonormals(mesh: &Mesh) -> Vec<TriPseudoNormals> {
	let mut vert_acc = vec![Vec3::ZERO; mesh.points.len()];
	let mut edge_acc: FxHashMap<(usize, usize), Vec3> = FxHashMap::default();
	edge_acc.reserve(mesh.faces.len() * 2);
	let mut face_normals = Vec::with_capacity(mesh.faces.len());

	for face in &mesh.faces {
		let ids = face.map(|corner| corner.point);
		let pts = ids.map(|id| mesh.points[id]);
		let normal = (pts[1] - pts[0]).cross(pts[2] - pts[0]).normalize_or_zero();
		face_normals.push(normal);

		for side in 0..3 {
			let first = pts[(side + 1) % 3] - pts[side];
			let second = pts[(side + 2) % 3] - pts[side];
			let angle = libm::atan2f(first.cross(second).length(), first.dot(second));
			vert_acc[ids[side]] += normal * angle;
			let key = edge_key(ids[side], ids[(side + 1) % 3]);
			*edge_acc.entry(key).or_insert(Vec3::ZERO) += normal;
		}
	}

	for v_norm in &mut vert_acc {
		*v_norm = v_norm.normalize_or_zero();
	}

	mesh.faces
		.iter()
		.enumerate()
		.map(|(idx, face)| {
			let ids = face.map(|corner| corner.point);
			let edge_norm = |first: usize, second: usize| {
				edge_acc
					.get(&edge_key(first, second))
					.copied()
					.unwrap_or(face_normals[idx])
					.normalize_or_zero()
			};
			TriPseudoNormals {
				face: face_normals[idx],
				edges: [
					edge_norm(ids[0], ids[1]),
					edge_norm(ids[1], ids[2]),
					edge_norm(ids[2], ids[0]),
				],
				verts: [vert_acc[ids[0]], vert_acc[ids[1]], vert_acc[ids[2]]],
			}
		})
		.collect()
}

fn tri_aabb_overlap(first: [Vec3; 3], second: [Vec3; 3]) -> bool {
	let min1 = first[0].min(first[1]).min(first[2]);
	let max1 = first[0].max(first[1]).max(first[2]);
	let min2 = second[0].min(second[1]).min(second[2]);
	let max2 = second[0].max(second[1]).max(second[2]);
	max1.cmpge(min2).all() && min1.cmple(max2).all()
}

fn plane_distances(normal: DVec3, origin: DVec3, tri: [DVec3; 3]) -> [f64; 3] {
	tri.map(|vertex| normal.dot(vertex - origin))
}

fn same_side(dists: [f64; 3]) -> bool {
	let min_dist = dists[0].min(dists[1]).min(dists[2]);
	let max_dist = dists[0].max(dists[1]).max(dists[2]);
	min_dist > INTERSECT_EPS || max_dist < -INTERSECT_EPS
}

fn straddles_zero(first: f64, second: f64) -> bool {
	first.min(second) < -INTERSECT_EPS && first.max(second) > INTERSECT_EPS
}

fn line_interval(proj: [f64; 3], dists: [f64; 3]) -> Option<[f64; 2]> {
	let mut min_t = f64::INFINITY;
	let mut max_t = f64::NEG_INFINITY;

	for idx in 0..3 {
		let dist_curr = dists[idx];
		let next = (idx + 1) % 3;
		let dist_next = dists[next];

		if dist_curr.abs() <= INTERSECT_EPS {
			min_t = min_t.min(proj[idx]);
			max_t = max_t.max(proj[idx]);
		}

		if straddles_zero(dist_curr, dist_next) {
			let crossing =
				proj[idx] + (proj[next] - proj[idx]) * (dist_curr / (dist_curr - dist_next));
			min_t = min_t.min(crossing);
			max_t = max_t.max(crossing);
		}
	}

	(min_t <= max_t).then_some([min_t, max_t])
}

fn orient_2d(first: [f64; 2], second: [f64; 2], point: [f64; 2]) -> f64 {
	(second[0] - first[0]) * (point[1] - first[1]) - (second[1] - first[1]) * (point[0] - first[0])
}

fn point_in_tri_2d(point: [f64; 2], tri: [[f64; 2]; 3]) -> bool {
	let side0 = orient_2d(tri[0], tri[1], point);
	let side1 = orient_2d(tri[1], tri[2], point);
	let side2 = orient_2d(tri[2], tri[0], point);
	let min_side = side0.min(side1).min(side2);
	let max_side = side0.max(side1).max(side2);
	!(min_side < -INTERSECT_EPS && max_side > INTERSECT_EPS)
}

fn segments_intersect_2d(
	start_a: [f64; 2],
	end_a: [f64; 2],
	start_b: [f64; 2],
	end_b: [f64; 2],
) -> bool {
	let first_start = orient_2d(start_a, end_a, start_b);
	let first_end = orient_2d(start_a, end_a, end_b);
	let second_start = orient_2d(start_b, end_b, start_a);
	let second_end = orient_2d(start_b, end_b, end_a);
	straddles_zero(first_start, first_end) && straddles_zero(second_start, second_end)
}

fn dominant_axis(vector: DVec3) -> usize {
	let abs_vec = vector.abs();

	if abs_vec.x >= abs_vec.y && abs_vec.x >= abs_vec.z {
		0
	} else if abs_vec.y >= abs_vec.z {
		1
	} else {
		2
	}
}

fn project_drop_axis(point: DVec3, drop: usize) -> [f64; 2] {
	match drop {
		0 => [point.y, point.z],
		1 => [point.x, point.z],
		_ => [point.x, point.y],
	}
}

/// Projects two coplanar 3D triangles onto the dominant coordinate plane and checks edge
/// crossings or vertex containment.
fn coplanar_triangles_overlap(normal: DVec3, first: [DVec3; 3], second: [DVec3; 3]) -> bool {
	let drop = dominant_axis(normal);
	let poly_a = first.map(|point| project_drop_axis(point, drop));
	let poly_b = second.map(|point| project_drop_axis(point, drop));

	for edge_a in 0..3 {
		for edge_b in 0..3 {
			let crossed = segments_intersect_2d(
				poly_a[edge_a],
				poly_a[(edge_a + 1) % 3],
				poly_b[edge_b],
				poly_b[(edge_b + 1) % 3],
			);

			if crossed {
				return true;
			}
		}
	}

	poly_a.iter().any(|&point| point_in_tri_2d(point, poly_b))
		|| poly_b.iter().any(|&point| point_in_tri_2d(point, poly_a))
}

/// Exact deterministic Möller triangle-triangle intersection test in `f64` precision.
///
/// Returns `true` when the two closed triangles intersect (crossing or coplanar overlap),
/// rejecting disjoint pairs quickly via AABB and plane separation tests.
pub fn triangles_intersect(first: [Vec3; 3], second: [Vec3; 3]) -> bool {
	if !tri_aabb_overlap(first, second) {
		return false;
	}

	let tri_a = first.map(Vec3::as_dvec3);
	let tri_b = second.map(Vec3::as_dvec3);
	let norm_a = (tri_a[1] - tri_a[0]).cross(tri_a[2] - tri_a[0]);
	let norm_b = (tri_b[1] - tri_b[0]).cross(tri_b[2] - tri_b[0]);
	let eps_sq = COPLANAR_EPS * COPLANAR_EPS;

	if norm_a.length_squared() <= eps_sq || norm_b.length_squared() <= eps_sq {
		return false;
	}

	let dists_b = plane_distances(norm_a, tri_a[0], tri_b);

	if same_side(dists_b) {
		return false;
	}

	let dists_a = plane_distances(norm_b, tri_b[0], tri_a);

	if same_side(dists_a) {
		return false;
	}

	let line_dir = norm_a.cross(norm_b);

	if line_dir.length_squared() <= eps_sq {
		return coplanar_triangles_overlap(norm_a, tri_a, tri_b);
	}

	let axis = dominant_axis(line_dir);
	let proj_a = tri_a.map(|point| point[axis]);
	let proj_b = tri_b.map(|point| point[axis]);
	let (Some(span_a), Some(span_b)) = (
		line_interval(proj_a, dists_a),
		line_interval(proj_b, dists_b),
	) else {
		return false;
	};

	span_a[1] >= span_b[0] - INTERSECT_EPS && span_b[1] >= span_a[0] - INTERSECT_EPS
}
