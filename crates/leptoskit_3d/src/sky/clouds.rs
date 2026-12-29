//! The noise the clouds are made of, and the clouds sampled over the half of
//! the sky above the horizon.
//!
//! `perlin_noise`, `gradient`, `hash`, and `fractal_noise` are changed from
//! Cycles' `noise.h` (BSD-3-Clause), `hash.h`, and `fractal_noise.h`
//! (Apache-2.0). `LICENSE-cycles` has the notices. `cloud_map.wgsl` is the same
//! code for the GPU.

use std::sync::OnceLock;

use glam::Vec2;
use glam::Vec3;

/// Blender's noise texture at detail 6.
const OCTAVES: u32 = 7;
/// Clouds are wider than they are tall. In Blender's axes, where +z is up.
const FREQUENCY: Vec3 = Vec3::new(2.4, 2.4, 8.25);

/// The noise a cloud starts at, the noise where it is thickest, and how much
/// of the sky it covers there.
const CLOUD_FROM: f32 = 0.50;
const CLOUD_TO: f32 = 0.64;
const CLOUD_MOST: f32 = 0.85;

/// How many patches the sky is cut into, each way.
const PATCHES: usize = 64;
/// The sine of the height below which the sky counts as near the horizon.
const NEAR_HORIZON: f32 = 0.25;

/// One of the patches the sky above the horizon is cut into.
#[derive(Clone, Copy, Debug)]
pub(super) struct Patch {
	/// Where it is.
	pub direction: Vec3,
	/// How much of the sphere it covers, in steradians.
	pub solid_angle: f32,
	/// How much of it clouds cover, from 0 to 1.
	pub cover: f32,
}

/// The clouds, sampled once and kept: they do not move.
#[derive(Debug)]
pub(super) struct Clouds {
	/// The patches, row by row of the cloud map's square.
	pub patches: Vec<Patch>,
	/// How much of the sky near the horizon clouds cover.
	pub near_horizon: f32,
}

impl Clouds {
	pub fn get() -> &'static Self {
		static CLOUDS: OnceLock<Clouds> = OnceLock::new();
		CLOUDS.get_or_init(Self::sample)
	}

	fn sample() -> Self {
		let across = |index: usize| (index as f32 + 0.5) / PATCHES as f32;
		let patches: Vec<Patch> = (0..PATCHES * PATCHES)
			.map(|index| {
				let uv = Vec2::new(across(index % PATCHES), across(index / PATCHES));
				let folded = unfold(uv);
				let direction = folded.normalize();
				// Two units of the square, over the cube of the distance to the
				// octahedron it folds on to.
				let solid_angle = 2.0 / (PATCHES * PATCHES) as f32 / folded.length().powi(3);

				Patch {
					direction,
					solid_angle,
					cover: cover(direction),
				}
			})
			.collect();

		let (mut covered, mut whole) = (0.0, 0.0);

		for patch in patches
			.iter()
			.filter(|patch| patch.direction.y < NEAR_HORIZON)
		{
			covered += patch.cover * patch.solid_angle;
			whole += patch.solid_angle;
		}

		Self {
			patches,
			near_horizon: covered / whole,
		}
	}

	/// How much clouds cover in `direction`, between the nearest patches.
	pub fn cover(&self, direction: Vec3) -> f32 {
		let flat = Vec2::new(direction.x, direction.z) / direction.abs().element_sum();
		let uv = Vec2::new(flat.x + flat.y, flat.x - flat.y) * 0.5 + 0.5;
		let at = (uv * PATCHES as f32 - 0.5).clamp(Vec2::ZERO, Vec2::splat(PATCHES as f32 - 1.0));
		let low = at.floor();
		let part = at - low;
		let (x, y) = (low.x as usize, low.y as usize);
		let (right, below) = ((x + 1).min(PATCHES - 1), (y + 1).min(PATCHES - 1));
		let patch = |x: usize, y: usize| self.patches[y * PATCHES + x].cover;
		let row = |y| patch(x, y) + (patch(right, y) - patch(x, y)) * part.x;
		row(y) + (row(below) - row(y)) * part.y
	}
}

/// The point of an octahedron's upper half that `uv` of the cloud map's square
/// folds on to.
fn unfold(uv: Vec2) -> Vec3 {
	let square = uv * 2.0 - 1.0;
	let turned = Vec2::new(square.x + square.y, square.x - square.y) * 0.5;
	Vec3::new(turned.x, 1.0 - turned.abs().element_sum(), turned.y)
}

/// How much of the sky clouds cover in `direction`, a unit vector.
pub(super) fn cover(direction: Vec3) -> f32 {
	let noise = fractal_noise(Vec3::new(direction.x, -direction.z, direction.y) * FREQUENCY);
	((noise - CLOUD_FROM) / (CLOUD_TO - CLOUD_FROM)).clamp(0.0, 1.0) * CLOUD_MOST
}

/// Bob Jenkins' lookup3, for three words.
fn hash(cell: [i32; 3]) -> u32 {
	let start = 0xDEAD_BEEF_u32.wrapping_add(25);
	let [mut a, mut b, mut c] = cell.map(|value| start.wrapping_add(value.cast_unsigned()));
	c = (c ^ b).wrapping_sub(b.rotate_left(14));
	a = (a ^ c).wrapping_sub(c.rotate_left(11));
	b = (b ^ a).wrapping_sub(a.rotate_left(25));
	c = (c ^ b).wrapping_sub(b.rotate_left(16));
	a = (a ^ c).wrapping_sub(c.rotate_left(4));
	b = (b ^ a).wrapping_sub(a.rotate_left(14));
	(c ^ b).wrapping_sub(b.rotate_left(24))
}

fn gradient(cell: [i32; 3], p: Vec3) -> f32 {
	let h = hash(cell) & 15;
	let u = if h < 8 { p.x } else { p.y };
	let v = match h {
		0..4 => p.y,
		12 | 14 => p.x,
		_ => p.z,
	};
	(if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
}

fn perlin_noise(point: Vec3) -> f32 {
	let low = point.floor();
	let part = point - low;
	let ease = part * part * part * (part * (part * 6.0 - 15.0) + 10.0);
	let mix = |from: f32, to: f32, t: f32| from + (to - from) * t;
	let corner = |x, y, z| {
		let offset = Vec3::new(x, y, z);
		let cell = (low + offset).to_array().map(|value| value as i32);
		gradient(cell, part - offset)
	};
	let edge = |y, z| mix(corner(0.0, y, z), corner(1.0, y, z), ease.x);
	let face = |z| mix(edge(0.0, z), edge(1.0, z), ease.y);
	0.982 * mix(face(0.0), face(1.0), ease.z)
}

/// Octaves of noise, each twice as fine and half as strong, from 0 to 1.
fn fractal_noise(point: Vec3) -> f32 {
	let (mut scale, mut strength) = (1.0, 1.0);
	let (mut sum, mut most) = (0.0, 0.0);

	for _ in 0..OCTAVES {
		sum += perlin_noise(point * scale) * strength;
		most += strength;
		scale *= 2.0;
		strength *= 0.5;
	}

	0.5 * sum / most + 0.5
}
