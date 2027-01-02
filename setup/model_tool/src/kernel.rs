//! Indexed geometry stays welded until export. UVs and tangents belong to corners.
use anyhow::{Result, ensure};
use bevy_mikktspace::{Geometry, TangentSpace};
use glam::Vec3;
#[cfg(feature = "host")]
use rayon::prelude::*;

use crate::bvh::Tree;

pub const UV_BOTTOM: f64 = 0.025;
pub const UV_HEIGHT: f64 = 0.84;
const RAYS: usize = 32;
// A ray starts this share of the longest side above its point, so that it clears the
// faces around it. A length in metres would suit one size of object only: this share is
// the 0.45 mm that an 82 mm stone was tuned with.
const BIAS_OF_EXTENT: f32 = 0.0055;
const GOLDEN_ANGLE: f64 = 2.399_963_23;
const FACES_PER_BOX: usize = 8;
/// Points that one thread takes at a time. Fewer would cost more to hand out than to do.
#[cfg(feature = "host")]
const POINTS_AT_ONCE: usize = 64;
pub const RAMP_WIDTH: usize = 256;

pub struct Mesh {
	pub points: Vec<Vec3>,
	pub normals: Vec<Vec3>,
	pub faces: Vec<[Corner; 3]>,
}

#[derive(Clone, Copy, Debug)]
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

/// Ray and box tests that `visibility` would make for a mesh of this size if it tested
/// every box of eight faces, which is the most work that a level can be. It grows with the
/// square of the triangles and is what the limit of a recipe counts. `rays` is nearer to
/// the time a level takes.
pub fn visibility_tests(points: usize, faces: usize) -> u64 {
	rays(points) * faces.div_ceil(FACES_PER_BOX) as u64
}

/// Rays that `visibility` casts for a mesh with this many points.
pub fn rays(points: usize) -> u64 {
	(points * RAYS) as u64
}

/// Directions over a half sphere around Z, with more of them where more light comes from.
pub fn directions(count: usize) -> Vec<Vec3> {
	let direction = |i: usize| {
		let r = libm::sqrt((i as f64 + 0.5) / count as f64);
		let a = i as f64 * GOLDEN_ANGLE;
		Vec3::new(
			(r * libm::cos(a)) as f32,
			(r * libm::sin(a)) as f32,
			libm::sqrt(1. - r * r) as f32,
		)
	};
	(0..count).map(direction).collect()
}

/// How many of `directions`, turned to face along `normal`, reach the sky from `origin`.
pub fn open(tree: &Tree, origin: Vec3, normal: Vec3, directions: &[Vec3]) -> usize {
	let tangent = normal.any_orthonormal_vector();
	let bitangent = normal.cross(tangent);
	let blocked = |d: &&Vec3| {
		let ray = d.x * tangent + d.y * bitangent + d.z * normal;
		!tree.blocks(origin, ray)
	};
	directions.iter().filter(blocked).count()
}

/// How much of the sky each point sees, as the place on the ramp that says so. Each point is
/// its own work and the answers stay in the order of the points, so any number of threads
/// gives the same ones.
pub fn visibility(mesh: &Mesh) -> Vec<f32> {
	let [lower, upper] = bounds(mesh.points.iter().copied());
	let bias = BIAS_OF_EXTENT * (upper - lower).max_element();
	let corners = |face: &[Corner; 3]| face.map(|corner| mesh.points[corner.point]);
	let triangles: Vec<_> = mesh.faces.iter().map(corners).collect();
	let tree = Tree::new(&triangles);
	let directions = directions(RAYS);
	let sample = |(&point, &normal): (&Vec3, &Vec3)| {
		let open = open(&tree, point + bias * normal, normal, &directions);
		(0.5 + 255. * open as f32 / RAYS as f32) / RAMP_WIDTH as f32
	};

	#[cfg(feature = "host")]
	{
		mesh.points
			.par_iter()
			.zip(&mesh.normals)
			.with_min_len(POINTS_AT_ONCE)
			.map(sample)
			.collect()
	}

	#[cfg(not(feature = "host"))]
	{
		mesh.points.iter().zip(&mesh.normals).map(sample).collect()
	}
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
