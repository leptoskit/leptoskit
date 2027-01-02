//! Numerical port of the RPG's props/shape.py, props/skin.py and kit.py
//! at fbc14bb336dad3167c56b767571f98252244c072 (Apache-2.0).
use glam::{DVec3, Vec3};
use libm::{cos, pow, sin};
use std::f64::consts::{PI, TAU};

pub const WIDTH: usize = 512;
pub const HEIGHT: usize = 256;
pub const DEFAULT_SEED: u32 = 13;
pub const LEVELS: [(&str, usize, usize, usize); 2] = [
	("beach_stone.glb", 34, 23, 1550),
	("beach_stone_lod1.glb", 14, 8, 220),
];

const WEAR: f64 = 0.81;
const SHOULDER: f64 = 0.91;
const FLATTENING: f64 = 0.78;
const HALF_WIDTH: f64 = 0.040;
const HALF_DEPTH: f64 = 0.030;
const HALF_HEIGHT: f64 = 0.015;

const TAPER: f64 = 0.12;
const TILT: f64 = 0.17;
const TWIST_METRES: f64 = 0.0018;

const LACUNARITY: f64 = 2.03;
const OCTAVE_STEP: u32 = 17;
const GRAIN_OFFSET: u32 = 26;
const GRAIN_SCALE: f64 = 96.;
const OCTAVE_GAIN: f64 = 0.5;
const SECOND_GAIN: f64 = OCTAVE_GAIN * OCTAVE_GAIN;
const AMPLITUDE_SUM: f64 = 1. + OCTAVE_GAIN + SECOND_GAIN;

const BASE: DVec3 = DVec3::new(72., 69., 64.);
const SAND: DVec3 = DVec3::new(135., 118., 99.);
const QUARTZ: DVec3 = DVec3::new(202., 190., 163.);
const FLECK: DVec3 = DVec3::new(59., 55., 47.);

pub fn point(angle: f64, latitude: f64) -> Vec3 {
	let worn = |x: f64, power| pow(x.abs(), power).copysign(x);
	let z = -cos(PI * latitude);
	let radius = worn(sin(PI * latitude), WEAR);
	let radius = radius
		* (1.
			+ radius
				* (0.066 * cos(3. * angle + z) - 0.039 * sin(5. * angle)
					+ 0.023 * cos(7. * angle + 2. * z)));
	let x = radius * worn(cos(angle), SHOULDER);
	let y = radius * worn(sin(angle), SHOULDER) * (1. + TAPER * x);
	let height = HALF_HEIGHT * worn(z, FLATTENING) * (1. + TILT * y) + TWIST_METRES * x * y;
	// One conversion to Y-up metres.
	DVec3::new(HALF_WIDTH * x, height, -HALF_DEPTH * y).as_vec3()
}

// The reference casts signed cell coordinates to unsigned 32-bit values.
// Wrap every operation so negative cells agree in debug and release builds.
fn hash(cell: [i32; 3], seed: u32) -> f64 {
	let [x, y, z] = cell.map(|c| c as u32);
	const X_FACTOR: u32 = 374_761_393;
	const Y_FACTOR: u32 = 668_265_263;
	const Z_FACTOR: u32 = 2_147_483_647;
	const SEED_FACTOR: u32 = 974_711;

	let h = x
		.wrapping_mul(X_FACTOR)
		.wrapping_add(y.wrapping_mul(Y_FACTOR))
		.wrapping_add(z.wrapping_mul(Z_FACTOR))
		.wrapping_add(seed.wrapping_mul(SEED_FACTOR));
	let h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
	let h = (h ^ (h >> 16)).wrapping_mul(2_246_822_519);
	f64::from(h ^ (h >> 13)) / 4_294_967_296.
}

fn noise(point: DVec3, scale: f64, seed: u32) -> f64 {
	let scaled = point * scale;
	let cell = scaled.floor();
	let [x, y, z] = cell.to_array().map(|axis| axis as i32);
	let [fade_x, fade_y, fade_z] = (scaled - cell)
		.to_array()
		.map(|t| t * t * t * (t * (t * 6. - 15.) + 10.));
	let mut sum = 0.;

	for (i, wx) in [(x, 1. - fade_x), (x + 1, fade_x)] {
		for (j, wy) in [(y, 1. - fade_y), (y + 1, fade_y)] {
			sum += wx * wy * (1. - fade_z) * hash([i, j, z], seed);

			sum += wx * wy * fade_z * hash([i, j, z + 1], seed);
		}
	}

	sum * 2. - 1.
}

fn smooth(lo: f64, hi: f64, x: f64) -> f64 {
	let t = ((x - lo) / (hi - lo)).clamp(0., 1.);
	t * t * (3. - 2. * t)
}

// Evaluate on a unit sphere because painting UV space directly leaves
// two unrelated noise fields on either side of the longitude seam.
fn pigment(i: usize, j: usize, seed: u32) -> (DVec3, f64) {
	let vertical = 1. - (j as f64 + 0.5) / HEIGHT as f64;
	let lat = PI
		* (((vertical - crate::kernel::UV_BOTTOM) / crate::kernel::UV_HEIGHT).clamp(0., 1.) - 0.5);
	let lon = TAU * (i as f64 + 0.5) / WIDTH as f64;
	let point = DVec3::new(cos(lon) * cos(lat), sin(lon) * cos(lat), sin(lat));

	let field = |s: f64| {
		(noise(point, s, seed)
			+ OCTAVE_GAIN * noise(point, s * LACUNARITY, seed.wrapping_add(OCTAVE_STEP))
			+ SECOND_GAIN
				* noise(
					point,
					s * (LACUNARITY * LACUNARITY),
					seed.wrapping_add(2 * OCTAVE_STEP),
				)) / AMPLITUDE_SUM
	};

	let grain = noise(point, GRAIN_SCALE, seed.wrapping_add(GRAIN_OFFSET));
	let bedding = point.z + 0.45 * point.x - 0.21 * point.y + field(3.) * 0.17 + field(17.) * 0.033;
	let quartz = (bedding - 0.46 + grain * 0.008).abs();

	let band = smooth(0.1, 0.9, cos(16. * bedding) + 0.5 * field(10.));
	let flecks = smooth(0.38, 0.84, noise(point, 49., seed) + grain * 0.35);
	let colour = BASE
		.lerp(SAND, 0.5 + field(2.) * 0.75 + band * 0.14)
		.lerp(QUARTZ, 1. - smooth(0.006, 0.034, quartz))
		.lerp(FLECK, flecks)
		+ (field(8.) * 27. + field(34.) * 21. + 21. * grain);
	(colour, grain * 0.21 + field(22.) * 0.49 - flecks * 0.45)
}

pub fn maps(seed: u32) -> [Vec<[u8; 3]>; 2] {
	let mut colour = Vec::with_capacity(WIDTH * HEIGHT);
	let mut height = Vec::with_capacity(WIDTH * HEIGHT);

	for j in 0..HEIGHT {
		for i in 0..WIDTH {
			let (rgb, h) = pigment(i, j, seed);
			colour.push(rgb.to_array().map(|c| c.round_ties_even() as u8));
			height.push(h);
		}
	}

	// Longitude wraps, but latitude ends at a pole so its edge difference is one-sided.
	let mut normal = Vec::with_capacity(height.len());

	for j in 0..HEIGHT {
		let row = &height[j * WIDTH..(j + 1) * WIDTH];
		let above = j.saturating_sub(1);
		let below = (j + 1).min(HEIGHT - 1);

		for i in 0..WIDTH {
			let slope_u = (row[(i + WIDTH - 1) % WIDTH] - row[(i + 1) % WIDTH]) / 2.;
			let slope_v =
				(height[below * WIDTH + i] - height[above * WIDTH + i]) / (below - above) as f64;
			let n = DVec3::new(slope_u, slope_v, 1.).normalize();
			normal.push(
				n.to_array()
					.map(|c| ((0.5 + 0.5 * c) * 255.).round_ties_even() as u8),
			);
		}
	}

	[colour, normal]
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn numpy_rock_samples() {
		// Independently evaluated with the original NumPy functions, before rounding.
		for (i, j, rgb, h) in [
			(
				0,
				0,
				[106.934_073_799, 97.957_480_192, 86.137_530_559],
				-0.021_464_617_4,
			),
			(
				326,
				105,
				[74.356_998_307, 69.113_803_915, 60.113_411_535],
				-0.478_961_645,
			),
			(
				339,
				105,
				[230.011_055_792, 218.011_055_792, 191.011_055_792],
				0.370_096_023,
			),
			(
				14,
				180,
				[65.894_857_865, 59.585_640_246, 49.827_043_201],
				-0.207_646_046,
			),
		] {
			let (colour, relief) = pigment(i, j, DEFAULT_SEED);
			assert!(colour.abs_diff_eq(rgb.into(), 1e-8));
			assert!((relief - h).abs() < 1e-8);
		}
	}
}
