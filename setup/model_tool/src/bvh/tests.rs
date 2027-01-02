//! The tree against testing every triangle one by one, which is what it stands for.
use super::*;
use crate::{
	kernel::{self, Mesh},
	stone,
};
use anyhow::Result;

/// How far above its point a ray starts, as a share of the longest side.
const BIAS: f32 = 0.0055;
/// Faces that shared a box before there was a tree, and the rays from each point.
const FACES: usize = 8;
const RAYS: usize = 32;
/// Cells along one side of the bumpy floor.
const FLOOR: i32 = 8;
/// Starting places along one side of it, two to a cell and one more.
const STARTS: i32 = 2 * FLOOR + 1;
/// Pairs of a number of triangles and how far each reaches, in a box two wide.
const CROWDS: [(usize, f32); 6] = [(0, 1.), (1, 1.), (4, 1.), (5, 0.5), (300, 0.1), (900, 0.02)];
/// Columns and rows of the stone as published, near and far, and of a finer one.
const NEAR: [usize; 2] = [34, 23];
const FAR: [usize; 2] = [14, 8];
const FINE: [usize; 2] = [60, 40];

struct Triangle(Vec3, Vec3, Vec3);

impl Triangle {
	fn of([a, b, c]: [Vec3; 3]) -> Self {
		Self(a, b - a, c - a)
	}

	// Two-sided Möller–Trumbore.
	fn hit(&self, origin: Vec3, ray: Vec3) -> bool {
		let Self(vertex, ab, ac) = *self;
		let cross_ray = ray.cross(ac);
		let det = ab.dot(cross_ray);

		if det.abs() < ALONG {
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

// Numbers from -1 to 1 that look random and are the same in every run.
fn noise(seed: &mut u32) -> f32 {
	*seed ^= *seed << 13;
	*seed ^= *seed >> 17;
	*seed ^= *seed << 5;
	(f64::from(*seed) / f64::from(u32::MAX) * 2. - 1.) as f32
}

fn vector(seed: &mut u32) -> Vec3 {
	Vec3::new(noise(seed), noise(seed), noise(seed))
}

fn agrees(triangles: &[[Vec3; 3]], rays: impl Iterator<Item = (Vec3, Vec3)>) -> [usize; 2] {
	let tree = Tree::new(triangles);
	let each: Vec<_> = triangles.iter().copied().map(Triangle::of).collect();
	let mut met = [0; 2];

	for (origin, ray) in rays {
		let hit = each.iter().any(|triangle| triangle.hit(origin, ray));
		assert_eq!(tree.blocks(origin, ray), hit, "{origin} {ray}");
		met[usize::from(hit)] += 1;
	}

	met
}

// Small ones apart, large ones through each other, needles, and ones in one plane.
#[test]
fn a_tree_answers_as_every_triangle_does() {
	let mut seed = 5;

	for (count, size) in CROWDS {
		for flat in [1., 0.] {
			let triangles: Vec<_> = (0..count)
				.map(|_| {
					let middle = vector(&mut seed);
					[0; 3].map(|_| (middle + size * vector(&mut seed)) * Vec3::new(1., flat, 1.))
				})
				.collect();
			let rays: Vec<_> = (0..4000)
				.map(|_| (2. * vector(&mut seed), vector(&mut seed).normalize()))
				.collect();
			let [missed, hit] = agrees(&triangles, rays.into_iter());
			assert!(missed > 0 && (hit > 0 || count == 0), "{count} of {size}");
		}
	}
}

// A ray along an axis has no way at all along the other two, and may start on the very
// plane that a box or a triangle ends at.
#[test]
fn a_ray_along_an_axis_is_answered_too() {
	let at = |x: i32, z: i32| Vec3::new(x as f32, ((x * 7 + z * 3) % 4) as f32, z as f32);
	let triangles: Vec<_> = (0..FLOOR * FLOOR)
		.map(|i| (i % FLOOR, i / FLOOR))
		.flat_map(|(x, z)| {
			let [a, b, c, d] = [at(x, z), at(x + 1, z), at(x, z + 1), at(x + 1, z + 1)];
			[[a, b, c], [b, d, c]]
		})
		.collect();
	let ways = [Vec3::X, Vec3::Y, Vec3::Z]
		.into_iter()
		.flat_map(|way| [way, -way]);
	let rays = ways.flat_map(|way| {
		(0..STARTS * STARTS).map(move |i| {
			let start = Vec3::new((i % STARTS) as f32 / 2., 1.5, (i / STARTS) as f32 / 2.);
			(start, way)
		})
	});
	let [missed, hit] = agrees(&triangles, rays);
	assert!(missed > 0 && hit > 0);
}

// Triangles whose middles are one point, and ones each half as far away as the one before.
#[test]
fn a_tree_is_never_deeper_than_its_stack() {
	let around = |size: f32| [Vec3::X, Vec3::Y, -Vec3::ONE].map(|corner| corner * size);
	let nested: Vec<_> = (0..2000).map(|_| around(1.)).collect();
	let halving: Vec<_> = (0..2000)
		.map(|i| around(0.1).map(|corner| (corner + 1.) * 0.98_f32.powi(i)))
		.collect();

	for triangles in [nested, halving] {
		let mut seed = 9;
		let rays: Vec<_> = (0..200)
			.map(|_| (2. * vector(&mut seed), vector(&mut seed)))
			.collect();
		agrees(&triangles, rays.into_iter());
	}
}

// What the kernel asked before there was a tree: every run of eight faces by its box.
fn in_order(mesh: &Mesh) -> Vec<usize> {
	let [lower, upper] = kernel::bounds(mesh.points.iter().copied());
	let bias = BIAS * (upper - lower).max_element();
	let batches: Vec<_> = mesh
		.faces
		.chunks(FACES)
		.map(|faces| {
			let corners = faces.iter().map(|face| face.map(|c| mesh.points[c.point]));
			let triangles: Vec<_> = corners.clone().map(Triangle::of).collect();
			(kernel::bounds(corners.flatten()), triangles)
		})
		.collect();
	let directions = kernel::directions(RAYS);
	let open = |(&point, &normal): (&Vec3, &Vec3)| {
		let origin = point + bias * normal;
		let tangent = normal.any_orthonormal_vector();
		let bitangent = normal.cross(tangent);
		let clear = |d: &&Vec3| {
			let ray = d.x * tangent + d.y * bitangent + d.z * normal;
			let inv = ray.recip();
			!batches.iter().any(|([min, max], triangles)| {
				let a = (*min - origin) * inv;
				let b = (*max - origin) * inv;
				a.min(b).max_element().max(0.) <= a.max(b).min_element()
					&& triangles.iter().any(|triangle| triangle.hit(origin, ray))
			})
		};
		directions.iter().filter(clear).count()
	};
	mesh.points.iter().zip(&mesh.normals).map(open).collect()
}

// The stone as it is published, and finer ones with a wrinkled surface that shades itself.
#[test]
fn the_sky_over_a_stone_is_what_it_was() -> Result<()> {
	let wrinkled = |u: f64, v: f64| {
		let depth = 1. + 0.08 * libm::sin(13. * u) * libm::sin(41. * v);
		stone::point(u, v) * depth as f32
	};
	let mut shaded = 0;

	for mesh in [
		kernel::rings(NEAR[0], NEAR[1], stone::point)?,
		kernel::rings(FAR[0], FAR[1], stone::point)?,
		kernel::rings(FINE[0], FINE[1], wrinkled)?,
	] {
		let before = in_order(&mesh);
		let ramp =
			|open: &usize| (0.5 + 255. * *open as f32 / RAYS as f32) / kernel::RAMP_WIDTH as f32;
		let expected: Vec<f32> = before.iter().map(ramp).collect();
		shaded += before.iter().filter(|&&open| open < RAYS).count();

		for threads in [1, 2, 5] {
			let pool = rayon::ThreadPoolBuilder::new()
				.num_threads(threads)
				.build()?;
			let found = pool.install(|| kernel::visibility(&mesh));
			assert!(found == expected, "{threads} threads");
		}
	}

	assert!(shaded > 500, "{shaded} points in shade");
	Ok(())
}
