//! Indexed geometry stays welded until export. UVs and tangents belong to corners.
use anyhow::{Result, ensure};
use bevy_mikktspace::{Geometry, TangentSpace};
use glam::Vec3;
use std::sync::OnceLock;

pub const UV_BOTTOM: f64 = 0.025;
pub const UV_HEIGHT: f64 = 0.84;
pub const RAMP_WIDTH: usize = 256;

const RAYS: usize = 32;
const BIAS_METRES: f32 = 0.00045;
const GOLDEN_ANGLE: f64 = 2.399_963_23;
const LEAF_TRIS: usize = 4;
const BVH_STACK_CAP: usize = 32;
const PARALLEL_EPS: f32 = 1e-12;
const AABB_PAD: f32 = 1e-5;

pub struct Mesh {
	pub points: Vec<Vec3>,
	pub normals: Vec<Vec3>,
	pub faces: Vec<[Corner; 3]>,
}

#[derive(Clone, Copy)]
pub struct Corner {
	pub point: usize,
	pub uv: [f32; 2],
	pub tangent: [f32; 4],
}

pub fn bounds(points: impl IntoIterator<Item = Vec3>) -> [Vec3; 2] {
	points
		.into_iter()
		.fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |[min, max], p| {
			[min.min(p), max.max(p)]
		})
}

pub fn rings(n: usize, sections: usize, sample: impl Fn(f64, f64) -> Vec3) -> Result<Mesh> {
	let top = 1 + n * (sections - 1);
	let mut points = Vec::with_capacity(top + 1);

	for j in 0..=sections {
		let width = if j == 0 || j == sections { 1 } else { n };

		for i in 0..width {
			points.push(sample(
				std::f64::consts::TAU * i as f64 / n as f64,
				j as f64 / sections as f64,
			));
		}
	}

	shade(points, ring_faces(n, sections))
}

/// Smooth normals and corner tangents for triangles that share welded points.
pub fn shade(points: Vec<Vec3>, faces: Vec<[Corner; 3]>) -> Result<Mesh> {
	let normals = smooth_normals(&points, &faces)?;

	let mut mesh = Mesh {
		points,
		normals,
		faces,
	};
	bevy_mikktspace::generate_tangents(&mut mesh)?;
	ensure!(
		mesh.faces
			.iter()
			.flatten()
			.all(|c| c.tangent[3].abs() == 1. && c.tangent.iter().all(|v| v.is_finite())),
		"invalid corner tangent"
	);

	Ok(mesh)
}

// Emits pole wedges with distinct corner longitudes to avoid seam smearing.
fn ring_faces(n: usize, sections: usize) -> Vec<[Corner; 3]> {
	let top = 1 + n * (sections - 1);
	let mut faces = Vec::with_capacity(2 * n * (sections - 1));

	let corner = |i: usize, col: usize, row: usize| {
		let mid = i as f64 + 0.5;

		let (point, u) = match row {
			0 => (0, mid),
			r if r == sections => (top, mid),
			_ => (1 + (row - 1) * n + col % n, col as f64),
		};

		let image_v = 1. - (UV_BOTTOM + UV_HEIGHT * row as f64 / sections as f64);

		Corner {
			point,
			uv: [(u / n as f64) as f32, image_v as f32],
			tangent: [0.; 4],
		}
	};

	for j in 0..sections {
		for i in 0..n {
			let a = corner(i, i, j);
			let opposite = corner(i, i + 1, j + 1);

			if j != 0 {
				faces.push([a, corner(i, i + 1, j), opposite]);
			}

			if j + 1 != sections {
				faces.push([a, opposite, corner(i, i, j + 1)]);
			}
		}
	}

	faces
}

// Accumulates angle-weighted face normals at each welded vertex.
fn smooth_normals(points: &[Vec3], faces: &[[Corner; 3]]) -> Result<Vec<Vec3>> {
	let mut normals = vec![Vec3::ZERO; points.len()];

	for face in faces {
		let points_on_face = face.map(|corner| points[corner.point]);
		let normal = (points_on_face[1] - points_on_face[0])
			.cross(points_on_face[2] - points_on_face[0])
			.normalize();

		for (i, corner) in face.iter().enumerate() {
			let first = points_on_face[(i + 1) % 3] - points_on_face[i];
			let second = points_on_face[(i + 2) % 3] - points_on_face[i];
			normals[corner.point] +=
				normal * libm::atan2f(first.cross(second).length(), first.dot(second));
		}
	}

	for normal in &mut normals {
		*normal = normal.normalize();
		ensure!(normal.is_finite(), "degenerate ring normal");
	}

	Ok(normals)
}

impl Geometry for Mesh {
	fn num_faces(&self) -> usize {
		self.faces.len()
	}

	fn num_vertices_of_face(&self, _: usize) -> usize {
		3
	}

	fn position(&self, f: usize, v: usize) -> [f32; 3] {
		self.points[self.faces[f][v].point].to_array()
	}

	fn normal(&self, f: usize, v: usize) -> [f32; 3] {
		self.normals[self.faces[f][v].point].to_array()
	}

	fn tex_coord(&self, f: usize, v: usize) -> [f32; 2] {
		self.faces[f][v].uv
	}

	fn set_tangent(&mut self, t: Option<TangentSpace>, f: usize, v: usize) {
		if let Some(t) = t {
			self.faces[f][v].tangent = t.tangent_encoded();
		}
	}
}

/// Compact 36-byte triangle stored in BVH leaf order for traversal cache locality.
#[derive(Clone, Copy)]
struct HitTri {
	vertex: Vec3,
	ab: Vec3,
	ac: Vec3,
}

impl HitTri {
	fn new(a: Vec3, b: Vec3, c: Vec3) -> Self {
		Self {
			vertex: a,
			ab: b - a,
			ac: c - a,
		}
	}

	#[inline]
	fn hit(&self, origin: Vec3, ray: Vec3) -> bool {
		let cross_ray = ray.cross(self.ac);
		let det = self.ab.dot(cross_ray);

		if det.abs() < PARALLEL_EPS {
			return false;
		}

		let delta = origin - self.vertex;
		let weight_b = delta.dot(cross_ray) / det;

		if !(0.0..=1.0).contains(&weight_b) {
			return false;
		}

		let cross_delta = delta.cross(self.ab);
		let weight_c = ray.dot(cross_delta) / det;
		weight_c >= 0. && weight_b + weight_c <= 1. && self.ac.dot(cross_delta) / det > 0.
	}
}

#[derive(Clone, Copy)]
struct BuildTri {
	index: u32,
	centroid: Vec3,
	min: Vec3,
	max: Vec3,
}

struct BvhNode {
	min: Vec3,
	max: Vec3,
	first: u32,
	count: u32,
}

struct Bvh {
	nodes: Vec<BvhNode>,
	triangles: Vec<HitTri>,
}

fn longest_axis(extent: Vec3) -> usize {
	if extent.x >= extent.y && extent.x >= extent.z {
		0
	} else if extent.y >= extent.z {
		1
	} else {
		2
	}
}

#[inline]
fn slab_hit_near(node: &BvhNode, origin: Vec3, inv_ray: Vec3) -> Option<f32> {
	let t1 = (node.min - origin) * inv_ray;
	let t2 = (node.max - origin) * inv_ray;
	let t_near = t1.min(t2).max_element().max(0.0);
	let t_far = t1.max(t2).min_element();

	(t_near <= t_far).then_some(t_near)
}

impl Bvh {
	fn build(mesh: &Mesh) -> Self {
		let face_count = mesh.faces.len();
		let mut build_tris = Vec::with_capacity(face_count);

		for (idx, face) in mesh.faces.iter().enumerate() {
			let v0 = mesh.points[face[0].point];
			let v1 = mesh.points[face[1].point];
			let v2 = mesh.points[face[2].point];
			build_tris.push(BuildTri {
				index: idx as u32,
				centroid: (v0 + v1 + v2) * (1.0 / 3.0),
				min: v0.min(v1).min(v2),
				max: v0.max(v1).max(v2),
			});
		}

		let mut nodes = Vec::with_capacity(face_count);

		if !build_tris.is_empty() {
			nodes.push(BvhNode {
				min: Vec3::ZERO,
				max: Vec3::ZERO,
				first: 0,
				count: 0,
			});
			Self::split(&mut nodes, &mut build_tris, 0, 0, face_count);
		}

		let triangles = build_tris
			.iter()
			.map(|item| {
				let face = &mesh.faces[item.index as usize];
				HitTri::new(
					mesh.points[face[0].point],
					mesh.points[face[1].point],
					mesh.points[face[2].point],
				)
			})
			.collect();

		Self { nodes, triangles }
	}

	fn split(
		nodes: &mut Vec<BvhNode>,
		triangles: &mut [BuildTri],
		node_idx: usize,
		start: usize,
		end: usize,
	) {
		let mut bmin = Vec3::INFINITY;
		let mut bmax = Vec3::NEG_INFINITY;
		let mut cmin = Vec3::INFINITY;
		let mut cmax = Vec3::NEG_INFINITY;

		for tri in &triangles[start..end] {
			bmin = bmin.min(tri.min);
			bmax = bmax.max(tri.max);
			cmin = cmin.min(tri.centroid);
			cmax = cmax.max(tri.centroid);
		}

		let pad = Vec3::splat(AABB_PAD);
		let count = end - start;

		if count <= LEAF_TRIS {
			nodes[node_idx] = BvhNode {
				min: bmin - pad,
				max: bmax + pad,
				first: start as u32,
				count: count as u32,
			};

			return;
		}

		let axis = longest_axis(cmax - cmin);
		let mid = start + count / 2;
		triangles[start..end].select_nth_unstable_by(mid - start, |left, right| {
			left.centroid[axis].total_cmp(&right.centroid[axis])
		});

		let left_idx = nodes.len();
		nodes.push(BvhNode {
			min: Vec3::ZERO,
			max: Vec3::ZERO,
			first: 0,
			count: 0,
		});
		nodes.push(BvhNode {
			min: Vec3::ZERO,
			max: Vec3::ZERO,
			first: 0,
			count: 0,
		});
		nodes[node_idx] = BvhNode {
			min: bmin - pad,
			max: bmax + pad,
			first: left_idx as u32,
			count: 0,
		};

		Self::split(nodes, triangles, left_idx, start, mid);
		Self::split(nodes, triangles, left_idx + 1, mid, end);
	}

	#[inline]
	fn leaf_hit(&self, first: u32, count: u32, origin: Vec3, ray: Vec3) -> bool {
		let start = first as usize;
		let end = start + count as usize;

		self.triangles[start..end]
			.iter()
			.any(|tri| tri.hit(origin, ray))
	}

	#[inline]
	fn step_children(
		&self,
		left: usize,
		origin: Vec3,
		inv_ray: Vec3,
		stack: &mut [usize; BVH_STACK_CAP],
		depth: &mut usize,
	) -> Option<usize> {
		let right = left + 1;
		let hit_left = slab_hit_near(&self.nodes[left], origin, inv_ray);
		let hit_right = slab_hit_near(&self.nodes[right], origin, inv_ray);

		match (hit_left, hit_right) {
			(Some(t_left), Some(t_right)) => {
				let (near, far) = if t_left <= t_right {
					(left, right)
				} else {
					(right, left)
				};

				stack[*depth] = far;
				*depth += 1;

				Some(near)
			}
			(Some(_), None) => Some(left),
			(None, Some(_)) => Some(right),
			(None, None) => None,
		}
	}

	#[inline]
	fn visit_node(
		&self,
		current: usize,
		origin: Vec3,
		ray: Vec3,
		inv_ray: Vec3,
		stack: &mut [usize; BVH_STACK_CAP],
		depth: &mut usize,
	) -> VisitOutcome {
		let node = &self.nodes[current];

		if node.count > 0 {
			if self.leaf_hit(node.first, node.count, origin, ray) {
				return VisitOutcome::Hit;
			}

			return VisitOutcome::Pop;
		}

		match self.step_children(node.first as usize, origin, inv_ray, stack, depth) {
			Some(next) => VisitOutcome::Descend(next),
			None => VisitOutcome::Pop,
		}
	}

	/// Near-first slab traversal returning on the first triangle intersection.
	/// Falls back to a linear scan for axis-aligned rays with a zero component
	/// so floating-point reciprocals never produce NaN slab bounds.
	#[inline]
	fn any_hit(&self, origin: Vec3, ray: Vec3) -> bool {
		if self.nodes.is_empty() {
			return false;
		}

		let inv_ray = ray.recip();

		if !inv_ray.is_finite() {
			return self.triangles.iter().any(|tri| tri.hit(origin, ray));
		}

		if slab_hit_near(&self.nodes[0], origin, inv_ray).is_none() {
			return false;
		}

		let mut stack = [0_usize; BVH_STACK_CAP];
		let mut depth = 0_usize;
		let mut current = 0_usize;

		loop {
			match self.visit_node(current, origin, ray, inv_ray, &mut stack, &mut depth) {
				VisitOutcome::Hit => return true,
				VisitOutcome::Descend(next) => current = next,
				VisitOutcome::Pop => {
					if depth == 0 {
						return false;
					}

					depth -= 1;
					current = stack[depth];
				}
			}
		}
	}
}

enum VisitOutcome {
	Hit,
	Descend(usize),
	Pop,
}

fn ray_directions() -> &'static [Vec3; RAYS] {
	static DIRS: OnceLock<[Vec3; RAYS]> = OnceLock::new();
	DIRS.get_or_init(|| {
		std::array::from_fn(|i| {
			let radius = libm::sqrt((i as f64 + 0.5) / RAYS as f64);
			let angle = i as f64 * GOLDEN_ANGLE;

			Vec3::new(
				(radius * libm::cos(angle)) as f32,
				(radius * libm::sin(angle)) as f32,
				libm::sqrt(1. - radius * radius) as f32,
			)
		})
	})
}

pub fn visibility(mesh: &Mesh) -> Vec<f32> {
	let bvh = Bvh::build(mesh);
	let directions = ray_directions();

	mesh.points
		.iter()
		.zip(&mesh.normals)
		.map(|(&point, &normal)| {
			let origin = point + BIAS_METRES * normal;
			let tangent = normal.any_orthonormal_vector();
			let bitangent = normal.cross(tangent);
			let mut visible = 0_usize;

			for dir in directions {
				let ray = dir.x * tangent + dir.y * bitangent + dir.z * normal;

				if !bvh.any_hit(origin, ray) {
					visible += 1;
				}
			}

			(0.5 + 255. * visible as f32 / RAYS as f32) / RAMP_WIDTH as f32
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn brute_visibility(mesh: &Mesh) -> Vec<f32> {
		let dirs = ray_directions();
		let tris: Vec<_> = mesh
			.faces
			.iter()
			.map(|face| {
				HitTri::new(
					mesh.points[face[0].point],
					mesh.points[face[1].point],
					mesh.points[face[2].point],
				)
			})
			.collect();

		mesh.points
			.iter()
			.zip(&mesh.normals)
			.map(|(&point, &normal)| {
				let origin = point + BIAS_METRES * normal;
				let tangent = normal.any_orthonormal_vector();
				let bitangent = normal.cross(tangent);
				let visible = dirs
					.iter()
					.filter(|dir| {
						let ray = dir.x * tangent + dir.y * bitangent + dir.z * normal;
						!tris.iter().any(|tri| tri.hit(origin, ray))
					})
					.count();

				(0.5 + 255. * visible as f32 / RAYS as f32) / RAMP_WIDTH as f32
			})
			.collect()
	}

	#[test]
	fn ramp_samples_texel_centres_and_counts_occlusion() -> Result<()> {
		let (_, segments, sections, _) = crate::LEVELS[0];
		let mesh = rings(segments, sections, crate::stone::point)?;
		let samples = visibility(&mesh);
		let clear = 1. - 0.5 / RAMP_WIDTH as f32;
		let blocked = clear - 255. / (RAYS * RAMP_WIDTH) as f32;

		assert!(samples.contains(&clear));
		assert!(samples.contains(&blocked));
		assert!(
			samples
				.iter()
				.all(|x| (0.5 / RAMP_WIDTH as f32..=clear).contains(x))
		);

		Ok(())
	}

	#[test]
	fn bvh_visibility_matches_brute_force() -> Result<()> {
		for (_, segments, sections, _) in crate::LEVELS {
			let mesh = rings(segments, sections, crate::stone::point)?;
			assert_eq!(visibility(&mesh), brute_visibility(&mesh));
		}

		// Also verify open axis-aligned rings (house_wall fixture).
		let wall = crate::recipe::Recipe::parse(include_str!("../recipes/house_wall/recipe.json"))?;

		for step in &wall.steps {
			let crate::recipe::Op::Revolve(shape) = &step.op else {
				continue;
			};

			for level in 0..shape.levels() {
				let mesh = shape.build(level)?;
				assert_eq!(visibility(&mesh), brute_visibility(&mesh));
			}
		}

		Ok(())
	}
}
