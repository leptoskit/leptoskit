//! Deterministic per-texel stratified cosine-weighted hemisphere ambient occlusion sampler.
//!
//! Uses precomputed stratified low-discrepancy direction sets indexed by a pure integer
//! pixel hash so outputs match bit-for-bit across thread counts and `wasm32` without any
//! runtime trigonometric overhead inside the ray loop.
use super::accel::BakeTree;
use glam::Vec3;
use std::f64::consts::TAU;

/// Number of distinct stratified direction patterns distributed across pixels.
const PATTERNS: usize = 256;
/// Plastic-constant R2 increments for non-square sample counts beyond `grid * grid`.
const R2_G1: f64 = 0.754_877_666_246_692_7;
const R2_G2: f64 = 0.569_840_290_998_053_2;
/// Integer avalanche shifts and multipliers for deterministic low-discrepancy hashing.
const MIX_SHIFT_HIGH: u32 = 16;
const MIX_SHIFT_MID: u32 = 15;
const MIX_MUL_A: u32 = 0x7feb_352d;
const MIX_MUL_B: u32 = 0x846c_a68b;
const HASH_PRIME_X: u32 = 0x9e37_79b9;
const HASH_PRIME_Y: u32 = 0x85eb_ca6b;
const HASH_PRIME_CH: u32 = 0xc2b2_ae35;
const U32_SCALE: f64 = 4_294_967_296.;

/// Pure integer mixing function producing deterministic pseudo-random bits from coordinates.
fn mix32(mut state: u32) -> u32 {
	state ^= state >> MIX_SHIFT_HIGH;
	state = state.wrapping_mul(MIX_MUL_A);
	state ^= state >> MIX_SHIFT_MID;
	state = state.wrapping_mul(MIX_MUL_B);
	state ^ (state >> MIX_SHIFT_HIGH)
}

fn hash01(pattern: usize, sample: usize, channel: u32) -> f64 {
	let seed = (pattern as u32).wrapping_mul(HASH_PRIME_X)
		^ (sample as u32).wrapping_mul(HASH_PRIME_Y)
		^ channel.wrapping_mul(HASH_PRIME_CH);
	f64::from(mix32(seed)) / U32_SCALE
}

/// Maps `[0, 1)^2` onto the unit +Z hemisphere with cosine-weighted density `cos(theta) / pi`.
fn cosine_hemisphere(sample_u: f64, sample_v: f64) -> Vec3 {
	let radius = libm::sqrt(sample_u.clamp(0., 1.));
	let azimuth = TAU * sample_v;
	let height = libm::sqrt((1. - sample_u).max(0.));
	Vec3::new(
		(radius * libm::cos(azimuth)) as f32,
		(radius * libm::sin(azimuth)) as f32,
		height as f32,
	)
}

fn sample_unit_square(pattern: usize, sample: usize, grid: usize, jitter: [f64; 2]) -> (f64, f64) {
	let stratified = grid * grid;

	if sample < stratified && grid > 0 {
		let stratum_x = sample % grid;
		let stratum_y = sample / grid;
		let inv_grid = 1. / grid as f64;
		return (
			(stratum_x as f64 + hash01(pattern, sample, 0)) * inv_grid,
			(stratum_y as f64 + hash01(pattern, sample, 1)) * inv_grid,
		);
	}

	let step = (sample - stratified + 1) as f64;
	(
		(jitter[0] + step * R2_G1).fract(),
		(jitter[1] + step * R2_G2).fract(),
	)
}

/// Precomputed stratified cosine-weighted hemisphere patterns.
pub struct AoSampler {
	samples: usize,
	/// `PATTERNS * samples` unit local-hemisphere directions around `+Z`.
	table: Vec<Vec3>,
}

impl AoSampler {
	/// Builds deterministic stratified direction tables for `samples` rays per texel.
	pub fn new(samples: usize) -> Self {
		let grid = libm::floor(libm::sqrt(samples as f64)) as usize;
		let mut table = Vec::with_capacity(PATTERNS * samples);

		for pattern in 0..PATTERNS {
			let jitter = [hash01(pattern, samples, 2), hash01(pattern, samples, 3)];

			for sample in 0..samples {
				let (sample_u, sample_v) = sample_unit_square(pattern, sample, grid, jitter);
				table.push(cosine_hemisphere(sample_u, sample_v));
			}
		}

		Self { samples, table }
	}

	/// Number of cosine-weighted rays traced per covered texel.
	pub const fn sample_count(&self) -> usize {
		self.samples
	}

	/// Local hemisphere directions for texel `(texel_x, texel_y)`.
	pub fn directions_for(&self, texel_x: usize, texel_y: usize) -> &[Vec3] {
		if self.samples == 0 {
			return &[];
		}

		let seed = (texel_x as u32).wrapping_mul(HASH_PRIME_X)
			^ (texel_y as u32).wrapping_mul(HASH_PRIME_Y);
		let pattern = (mix32(seed) as usize) & (PATTERNS - 1);
		let start = pattern * self.samples;
		&self.table[start..start + self.samples]
	}

	/// Traces cosine-weighted AO rays from `origin` around `normal` up to `radius_m`,
	/// returning the unoccluded fraction in `[0, 1]`.
	pub fn trace(
		&self,
		tree: &BakeTree,
		origin: Vec3,
		normal: Vec3,
		texel: [usize; 2],
		radius_m: f32,
	) -> f32 {
		if self.samples == 0 {
			return 1.;
		}

		let tangent = normal.any_orthonormal_vector();
		let bitangent = normal.cross(tangent);
		let mut open = 0_usize;

		for &dir in self.directions_for(texel[0], texel[1]) {
			let world_dir = dir.x * tangent + dir.y * bitangent + dir.z * normal;

			if !tree.any_hit(origin, world_dir, radius_m) {
				open += 1;
			}
		}

		open as f32 / self.samples as f32
	}
}
