//! Indexed geometry stays welded until export. UVs and tangents belong to corners.
use anyhow::{Result, ensure};
use bevy_mikktspace::{Geometry, TangentSpace};
use glam::Vec3;

pub const UV_BOTTOM: f64 = 0.025;
pub const UV_HEIGHT: f64 = 0.84;
const RAYS: usize = 32;
// A ray starts this share of the longest side above its point, so that it clears the
// faces around it. A length in metres would suit one size of object only: this share is
// the 0.45 mm that an 82 mm stone was tuned with.
const BIAS_OF_EXTENT: f32 = 0.0055;
const GOLDEN_ANGLE: f64 = 2.399_963_23;
const FACES_PER_BOX: usize = 8;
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

// The pole uses one position but a separate longitude for each wedge
// because interpolating across the wrap would smear the pigment.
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

		// Top-left image origin in glTF.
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

// Weight by corner angle so the diagonal does not bias the highlight.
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
		let [u, image_v] = self.faces[f][v].uv;
		// MikkTSpace follows increasing V. The normal map's +Y points up
		// the image, opposite glTF's stored V. Only UV differences matter.
		[u, -image_v]
	}
	fn set_tangent(&mut self, t: Option<TangentSpace>, f: usize, v: usize) {
		if let Some(t) = t {
			self.faces[f][v].tangent = t.tangent_encoded();
		}
	}
}

// Two-sided Möller–Trumbore. Faces are in ring order, so a short contiguous
// run fits in a small box and most rays can skip it with a single slab test.
struct Triangle(Vec3, Vec3, Vec3);

impl Triangle {
	fn hit(&self, origin: Vec3, ray: Vec3) -> bool {
		let Self(vertex, ab, ac) = *self;
		let cross_ray = ray.cross(ac);
		let det = ab.dot(cross_ray);

		if det.abs() < 1e-12 {
			return false;
		}

		let delta = origin - vertex;
		let weight_b = delta.dot(cross_ray) / det;

		if !(0.0..=1.0).contains(&weight_b) {
			return false;
		}

		let cross_delta = delta.cross(ab);
		let weight_c = ray.dot(cross_delta) / det;
		weight_c >= 0. && weight_b + weight_c <= 1. && ac.dot(cross_delta) / det > 0.
	}
}

/// Ray and box tests that `visibility` makes for a mesh of this size, before any hit
/// ends a ray early. The work of a level grows with the square of its triangles.
pub fn visibility_tests(points: usize, faces: usize) -> u64 {
	(points * RAYS * faces.div_ceil(FACES_PER_BOX)) as u64
}

pub fn visibility(mesh: &Mesh) -> Vec<f32> {
	let [lower, upper] = bounds(mesh.points.iter().copied());
	let bias = BIAS_OF_EXTENT * (upper - lower).max_element();
	let batches: Vec<_> = mesh
		.faces
		.chunks(FACES_PER_BOX)
		.map(|faces| {
			let triangles: Vec<_> = faces
				.iter()
				.map(|face| {
					let [a, b, c] = face.map(|c| mesh.points[c.point]);
					Triangle(a, b - a, c - a)
				})
				.collect();
			(
				bounds(faces.iter().flatten().map(|c| mesh.points[c.point])),
				triangles,
			)
		})
		.collect();
	let directions: [Vec3; RAYS] = std::array::from_fn(|i| {
		let r = libm::sqrt((i as f64 + 0.5) / RAYS as f64);
		let a = i as f64 * GOLDEN_ANGLE;
		Vec3::new(
			(r * libm::cos(a)) as f32,
			(r * libm::sin(a)) as f32,
			libm::sqrt(1. - r * r) as f32,
		)
	});
	mesh.points
		.iter()
		.zip(&mesh.normals)
		.map(|(&point, &normal)| {
			let origin = point + bias * normal;
			let tangent = normal.any_orthonormal_vector();
			let bitangent = normal.cross(tangent);
			let visible = directions
				.iter()
				.filter(|d| {
					let ray = d.x * tangent + d.y * bitangent + d.z * normal;
					let inv = ray.recip();
					!batches.iter().any(|([min, max], triangles)| {
						let a = (*min - origin) * inv;
						let b = (*max - origin) * inv;
						a.min(b).max_element().max(0.) <= a.max(b).min_element()
							&& triangles.iter().any(|tri| tri.hit(origin, ray))
					})
				})
				.count();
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
}
