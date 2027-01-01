//! Indexed geometry stays welded until export. UVs and tangents belong to corners.
use crate::util::{Result, ensure};
use bevy_mikktspace::{Geometry, TangentSpace};
use glam::Vec3;
use std::sync::OnceLock;

pub const UV_BOTTOM: f64 = 0.025;
pub const UV_HEIGHT: f64 = 0.84;
const RAYS: usize = 32;
const BIAS_METRES: f32 = 0.00045;
const GOLDEN_ANGLE: f64 = 2.399_963_23;
const LEAF_TRIS: usize = 4;
const BVH_STACK_CAP: usize = 32;
const PARALLEL_EPS: f32 = 1e-12;
pub const RAMP_WIDTH: usize = 256;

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

	let faces = ring_faces(n, sections);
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

#[derive(Clone, Copy)]
struct Triangle {
	vertex: Vec3,
	ab: Vec3,
	ac: Vec3,
	centroid: Vec3,
	min: Vec3,
	max: Vec3,
}

impl Triangle {
	fn new(a: Vec3, b: Vec3, c: Vec3) -> Self {
		Self {
			vertex: a,
			ab: b - a,
			ac: c - a,
			centroid: (a + b + c) * (1.0 / 3.0),
			min: a.min(b).min(c),
			max: a.max(b).max(c),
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

struct BvhNode {
	min: Vec3,
	max: Vec3,
	first: u32,
	count: u32,
}

struct Bvh {
	nodes: Vec<BvhNode>,
	triangles: Vec<Triangle>,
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

impl Bvh {
	fn build(mesh: &Mesh) -> Self {
		let mut triangles: Vec<Triangle> = mesh
			.faces
			.iter()
			.map(|face| {
				Triangle::new(
					mesh.points[face[0].point],
					mesh.points[face[1].point],
					mesh.points[face[2].point],
				)
			})
			.collect();
		let mut nodes = Vec::with_capacity(triangles.len());

		if !triangles.is_empty() {
			nodes.push(BvhNode {
				min: Vec3::ZERO,
				max: Vec3::ZERO,
				first: 0,
				count: 0,
			});
			let end = triangles.len();
			Self::split(&mut nodes, &mut triangles, 0, 0, end);
		}

		Self { nodes, triangles }
	}

	fn split(
		nodes: &mut Vec<BvhNode>,
		triangles: &mut [Triangle],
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

		let count = end - start;

		if count <= LEAF_TRIS {
			nodes[node_idx] = BvhNode {
				min: bmin,
				max: bmax,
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
			min: bmin,
			max: bmax,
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

	// Stack-only slab traversal returning on the first triangle intersection.
	#[inline]
	fn any_hit(&self, origin: Vec3, ray: Vec3, inv_ray: Vec3) -> bool {
		if self.nodes.is_empty() {
			return false;
		}

		let mut stack = [0_usize; BVH_STACK_CAP];
		let mut depth = 1_usize;

		while depth > 0 {
			depth -= 1;
			let node = &self.nodes[stack[depth]];
			let near = (node.min - origin) * inv_ray;
			let far = (node.max - origin) * inv_ray;

			if near.min(far).max_element().max(0.) > near.max(far).min_element() {
				continue;
			}

			if node.count > 0 {
				if self.leaf_hit(node.first, node.count, origin, ray) {
					return true;
				}

				continue;
			}

			let left = node.first as usize;
			stack[depth] = left;
			stack[depth + 1] = left + 1;
			depth += 2;
		}

		false
	}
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

				if !bvh.any_hit(origin, ray, ray.recip()) {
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
		let (_, segments, sections, _) = crate::LEVELS[1];
		let mesh = rings(segments, sections, crate::stone::point)?;
		let fast = visibility(&mesh);
		let dirs = ray_directions();
		let tris: Vec<_> = mesh
			.faces
			.iter()
			.map(|face| {
				Triangle::new(
					mesh.points[face[0].point],
					mesh.points[face[1].point],
					mesh.points[face[2].point],
				)
			})
			.collect();
		let brute: Vec<f32> = mesh
			.points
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
			.collect();
		assert_eq!(fast, brute);

		Ok(())
	}
}
