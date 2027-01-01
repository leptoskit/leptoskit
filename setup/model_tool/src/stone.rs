//! Numerical port of the RPG's props/shape.py, props/skin.py and kit.py
//! at fbc14bb336dad3167c56b767571f98252244c072 (Apache-2.0).
use glam::{DVec3, Vec3};
use libm::{cos, pow, sin};
use std::{
	f64::consts::{PI, TAU},
	sync::OnceLock,
	thread,
};

pub const WIDTH: usize = 512;
pub const HEIGHT: usize = 256;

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
const LACUNARITY_SQ: f64 = LACUNARITY * LACUNARITY;
const OCTAVE_STEP: u32 = 17;
const GRAIN_OFFSET: u32 = 26;
const GRAIN_SCALE: f64 = 96.;
const FLECK_SCALE: f64 = 49.;
const OCTAVE_GAIN: f64 = 0.5;
const SECOND_GAIN: f64 = OCTAVE_GAIN * OCTAVE_GAIN;
const AMPLITUDE_SUM: f64 = 1. + OCTAVE_GAIN + SECOND_GAIN;

const X_FACTOR: u32 = 374_761_393;
const Y_FACTOR: u32 = 668_265_263;
const Z_FACTOR: u32 = 2_147_483_647;
const SEED_FACTOR: u32 = 974_711;
const MIX_MUL_A: u32 = 1_274_126_177;
const MIX_MUL_B: u32 = 2_246_822_519;
const MIX_SHIFT_A: u32 = 13;
const MIX_SHIFT_B: u32 = 16;
const INV_2_32: f64 = 1.0 / 4_294_967_296.0;
const MAX_THREADS: usize = 16;

const BASE: DVec3 = DVec3::new(72., 69., 64.);
const SAND: DVec3 = DVec3::new(135., 118., 99.);
const QUARTZ: DVec3 = DVec3::new(202., 190., 163.);
const FLECK: DVec3 = DVec3::new(59., 55., 47.);

const FADE_C5: f64 = 6.;
const FADE_C4: f64 = 15.;
const FADE_C3: f64 = 10.;
const BEDDING_X: f64 = 0.45;
const BEDDING_Y: f64 = 0.21;
const BEDDING_F3: f64 = 0.17;
const BEDDING_F17: f64 = 0.033;
const QUARTZ_CENTER: f64 = 0.46;
const QUARTZ_GRAIN: f64 = 0.008;
const BAND_FREQ: f64 = 16.;
const BAND_LO: f64 = 0.1;
const BAND_HI: f64 = 0.9;
const FLECK_LO: f64 = 0.38;
const FLECK_HI: f64 = 0.84;
const FLECK_GRAIN: f64 = 0.35;
const SAND_GAIN: f64 = 0.75;
const BAND_GAIN: f64 = 0.14;
const QUARTZ_LO: f64 = 0.006;
const QUARTZ_HI: f64 = 0.034;
const DETAIL_F8: f64 = 27.;
const DETAIL_F34: f64 = 21.;
const DETAIL_GRAIN: f64 = 21.;
const RELIEF_GRAIN: f64 = 0.21;
const RELIEF_F22: f64 = 0.49;
const RELIEF_FLECK: f64 = 0.45;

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

	DVec3::new(HALF_WIDTH * x, height, -HALF_DEPTH * y).as_vec3()
}

struct SphereLut {
	lon_cs: [(f64, f64); WIDTH],
	lat_cs: [(f64, f64); HEIGHT],
	row_source: [usize; HEIGHT],
}

fn latitude_for_row(row: usize) -> f64 {
	let vertical = 1. - (row as f64 + 0.5) / HEIGHT as f64;

	PI * (((vertical - crate::kernel::UV_BOTTOM) / crate::kernel::UV_HEIGHT).clamp(0., 1.) - 0.5)
}

fn build_sphere_lut() -> SphereLut {
	let lon_cs = std::array::from_fn(|i| {
		let lon = TAU * (i as f64 + 0.5) / WIDTH as f64;
		(cos(lon), sin(lon))
	});
	let mut lat_vals = [0.0_f64; HEIGHT];
	let mut lat_cs = [(0.0_f64, 0.0_f64); HEIGHT];
	let mut row_source = [0_usize; HEIGHT];

	for j in 0..HEIGHT {
		let lat = latitude_for_row(j);
		lat_vals[j] = lat;

		if j > 0 && lat.to_bits() == lat_vals[j - 1].to_bits() {
			lat_cs[j] = lat_cs[j - 1];
			row_source[j] = row_source[j - 1];

			continue;
		}

		lat_cs[j] = (cos(lat), sin(lat));
		row_source[j] = j;
	}

	SphereLut {
		lon_cs,
		lat_cs,
		row_source,
	}
}

fn sphere_lut() -> &'static SphereLut {
	static LUT: OnceLock<SphereLut> = OnceLock::new();
	LUT.get_or_init(build_sphere_lut)
}

#[inline]
fn fade(t: f64) -> f64 {
	t * t * t * (t * (t * FADE_C5 - FADE_C4) + FADE_C3)
}

#[inline]
fn smooth(low: f64, high: f64, x: f64) -> f64 {
	let t = ((x - low) / (high - low)).clamp(0., 1.);

	t * t * (3. - 2. * t)
}

#[derive(Clone, Copy)]
struct SeedTerms {
	oct0: u32,
	oct1: u32,
	oct2: u32,
	grain: u32,
}

impl SeedTerms {
	fn new(seed: u32) -> Self {
		Self {
			oct0: seed.wrapping_mul(SEED_FACTOR),
			oct1: seed.wrapping_add(OCTAVE_STEP).wrapping_mul(SEED_FACTOR),
			oct2: seed.wrapping_add(2 * OCTAVE_STEP).wrapping_mul(SEED_FACTOR),
			grain: seed.wrapping_add(GRAIN_OFFSET).wrapping_mul(SEED_FACTOR),
		}
	}
}

/// Per-row octave state for constant `z = sin(lat)`, caching the 8 hashed
/// lattice corners across consecutive pixels in the same cell.
struct RowOctave {
	scale: f64,
	fade_z: f64,
	inv_fade_z: f64,
	hz0: u32,
	hz1: u32,
	cell_x: i32,
	cell_y: i32,
	corners: [f64; 8],
}

impl RowOctave {
	fn new(sin_lat: f64, scale: f64, seed_term: u32) -> Self {
		let scaled_z = sin_lat * scale;
		let cell_z = scaled_z.floor();
		let cell_z_idx = cell_z as i32;
		let fade_z = fade(scaled_z - cell_z);

		Self {
			scale,
			fade_z,
			inv_fade_z: 1. - fade_z,
			hz0: (cell_z_idx as u32)
				.wrapping_mul(Z_FACTOR)
				.wrapping_add(seed_term),
			hz1: (cell_z_idx.wrapping_add(1) as u32)
				.wrapping_mul(Z_FACTOR)
				.wrapping_add(seed_term),
			cell_x: i32::MIN,
			cell_y: i32::MIN,
			corners: [0.0; 8],
		}
	}

	fn refill_corners(&mut self, cell_x: i32, cell_y: i32) {
		self.cell_x = cell_x;
		self.cell_y = cell_y;

		let hx0 = (cell_x as u32).wrapping_mul(X_FACTOR);
		let hx1 = (cell_x.wrapping_add(1) as u32).wrapping_mul(X_FACTOR);
		let hy0 = (cell_y as u32).wrapping_mul(Y_FACTOR);
		let hy1 = (cell_y.wrapping_add(1) as u32).wrapping_mul(Y_FACTOR);

		let xy00 = hx0.wrapping_add(hy0);
		let xy01 = hx0.wrapping_add(hy1);
		let xy10 = hx1.wrapping_add(hy0);
		let xy11 = hx1.wrapping_add(hy1);

		let raw = [
			xy00.wrapping_add(self.hz0),
			xy00.wrapping_add(self.hz1),
			xy01.wrapping_add(self.hz0),
			xy01.wrapping_add(self.hz1),
			xy10.wrapping_add(self.hz0),
			xy10.wrapping_add(self.hz1),
			xy11.wrapping_add(self.hz0),
			xy11.wrapping_add(self.hz1),
		];

		for (dst, mut mix) in self.corners.iter_mut().zip(raw) {
			mix = (mix ^ (mix >> MIX_SHIFT_A)).wrapping_mul(MIX_MUL_A);
			mix = (mix ^ (mix >> MIX_SHIFT_B)).wrapping_mul(MIX_MUL_B);
			let hashed = mix ^ (mix >> MIX_SHIFT_A);
			*dst = f64::from(hashed) * INV_2_32;
		}
	}

	#[inline]
	fn eval(&mut self, px: f64, py: f64) -> f64 {
		let sx = px * self.scale;
		let sy = py * self.scale;
		let floor_x = sx.floor();
		let floor_y = sy.floor();
		let cell_x = floor_x as i32;
		let cell_y = floor_y as i32;

		if cell_x != self.cell_x || cell_y != self.cell_y {
			self.refill_corners(cell_x, cell_y);
		}

		let fade_x = fade(sx - floor_x);
		let fade_y = fade(sy - floor_y);
		let inv_fade_x = 1. - fade_x;
		let inv_fade_y = 1. - fade_y;

		let w00 = inv_fade_x * inv_fade_y;
		let w01 = inv_fade_x * fade_y;
		let w10 = fade_x * inv_fade_y;
		let w11 = fade_x * fade_y;

		let corners = &self.corners;
		let mut sum = 0.;
		sum += w00 * self.inv_fade_z * corners[0];
		sum += w00 * self.fade_z * corners[1];
		sum += w01 * self.inv_fade_z * corners[2];
		sum += w01 * self.fade_z * corners[3];
		sum += w10 * self.inv_fade_z * corners[4];
		sum += w10 * self.fade_z * corners[5];
		sum += w11 * self.inv_fade_z * corners[6];
		sum += w11 * self.fade_z * corners[7];

		sum * 2. - 1.
	}
}

struct RowField([RowOctave; 3]);

impl RowField {
	fn new(sin_lat: f64, scale: f64, seeds: SeedTerms) -> Self {
		Self([
			RowOctave::new(sin_lat, scale, seeds.oct0),
			RowOctave::new(sin_lat, scale * LACUNARITY, seeds.oct1),
			RowOctave::new(sin_lat, scale * LACUNARITY_SQ, seeds.oct2),
		])
	}

	#[inline]
	fn eval(&mut self, px: f64, py: f64) -> f64 {
		(self.0[0].eval(px, py)
			+ OCTAVE_GAIN * self.0[1].eval(px, py)
			+ SECOND_GAIN * self.0[2].eval(px, py))
			/ AMPLITUDE_SUM
	}
}

struct RowPigment {
	sin_lat: f64,
	grain: RowOctave,
	flecks: RowOctave,
	f2: RowField,
	f3: RowField,
	f8: RowField,
	f10: RowField,
	f17: RowField,
	f22: RowField,
	f34: RowField,
}

impl RowPigment {
	fn new(sin_lat: f64, seeds: SeedTerms) -> Self {
		Self {
			sin_lat,
			grain: RowOctave::new(sin_lat, GRAIN_SCALE, seeds.grain),
			flecks: RowOctave::new(sin_lat, FLECK_SCALE, seeds.oct0),
			f2: RowField::new(sin_lat, 2., seeds),
			f3: RowField::new(sin_lat, 3., seeds),
			f8: RowField::new(sin_lat, 8., seeds),
			f10: RowField::new(sin_lat, 10., seeds),
			f17: RowField::new(sin_lat, 17., seeds),
			f22: RowField::new(sin_lat, 22., seeds),
			f34: RowField::new(sin_lat, 34., seeds),
		}
	}

	#[inline]
	fn eval(&mut self, px: f64, py: f64) -> (DVec3, f64) {
		let grain = self.grain.eval(px, py);
		let bedding = self.sin_lat + BEDDING_X * px - BEDDING_Y * py
			+ self.f3.eval(px, py) * BEDDING_F3
			+ self.f17.eval(px, py) * BEDDING_F17;
		let quartz = (bedding - QUARTZ_CENTER + grain * QUARTZ_GRAIN).abs();

		let band = smooth(
			BAND_LO,
			BAND_HI,
			cos(BAND_FREQ * bedding) + 0.5 * self.f10.eval(px, py),
		);
		let flecks = smooth(
			FLECK_LO,
			FLECK_HI,
			self.flecks.eval(px, py) + grain * FLECK_GRAIN,
		);
		let colour = BASE
			.lerp(
				SAND,
				0.5 + self.f2.eval(px, py) * SAND_GAIN + band * BAND_GAIN,
			)
			.lerp(QUARTZ, 1. - smooth(QUARTZ_LO, QUARTZ_HI, quartz))
			.lerp(FLECK, flecks)
			+ (self.f8.eval(px, py) * DETAIL_F8
				+ self.f34.eval(px, py) * DETAIL_F34
				+ DETAIL_GRAIN * grain);

		(
			colour,
			grain * RELIEF_GRAIN + self.f22.eval(px, py) * RELIEF_F22 - flecks * RELIEF_FLECK,
		)
	}
}

#[cfg(test)]
fn pigment(i: usize, j: usize, seed: u32) -> (DVec3, f64) {
	let lut = sphere_lut();
	let (cos_lon, sin_lon) = lut.lon_cs[i];
	let (cos_lat, sin_lat) = lut.lat_cs[j];
	let mut row = RowPigment::new(sin_lat, SeedTerms::new(seed));

	row.eval(cos_lon * cos_lat, sin_lon * cos_lat)
}

fn eval_pigment_row(
	j: usize,
	lut: &SphereLut,
	seeds: SeedTerms,
	colour_row: &mut [[u8; 3]],
	height_row: &mut [f64],
) {
	let (cos_lat, sin_lat) = lut.lat_cs[j];
	let mut row = RowPigment::new(sin_lat, seeds);

	for i in 0..WIDTH {
		let (cos_lon, sin_lon) = lut.lon_cs[i];
		let (rgb, relief) = row.eval(cos_lon * cos_lat, sin_lon * cos_lat);
		colour_row[i] = [
			rgb.x.round_ties_even() as u8,
			rgb.y.round_ties_even() as u8,
			rgb.z.round_ties_even() as u8,
		];
		height_row[i] = relief;
	}
}

fn eval_normal_row(j: usize, height: &[f64], normal_row: &mut [[u8; 3]]) {
	let row = &height[j * WIDTH..(j + 1) * WIDTH];
	let above_row = &height[j.saturating_sub(1) * WIDTH..(j.saturating_sub(1) + 1) * WIDTH];
	let below_idx = (j + 1).min(HEIGHT - 1);
	let below_row = &height[below_idx * WIDTH..(below_idx + 1) * WIDTH];
	let inv_dv = if j == 0 || j == HEIGHT - 1 { 1.0 } else { 0.5 };

	let encode = |slope_u: f64, slope_v: f64| -> [u8; 3] {
		let normal = DVec3::new(slope_u, slope_v, 1.).normalize();
		[
			((0.5 + 0.5 * normal.x) * 255.).round_ties_even() as u8,
			((0.5 + 0.5 * normal.y) * 255.).round_ties_even() as u8,
			((0.5 + 0.5 * normal.z) * 255.).round_ties_even() as u8,
		]
	};

	normal_row[0] = encode(
		(row[WIDTH - 1] - row[1]) * 0.5,
		(below_row[0] - above_row[0]) * inv_dv,
	);

	for i in 1..WIDTH - 1 {
		normal_row[i] = encode(
			(row[i - 1] - row[i + 1]) * 0.5,
			(below_row[i] - above_row[i]) * inv_dv,
		);
	}

	normal_row[WIDTH - 1] = encode(
		(row[WIDTH - 2] - row[0]) * 0.5,
		(below_row[WIDTH - 1] - above_row[WIDTH - 1]) * inv_dv,
	);
}

fn eval_pigment_chunk(
	base: usize,
	rows: usize,
	lut: &SphereLut,
	seeds: SeedTerms,
	c_chunk: &mut [[u8; 3]],
	h_chunk: &mut [f64],
) {
	for local in 0..rows {
		let j = base + local;

		if lut.row_source[j] == j {
			let off = local * WIDTH;
			eval_pigment_row(
				j,
				lut,
				seeds,
				&mut c_chunk[off..off + WIDTH],
				&mut h_chunk[off..off + WIDTH],
			);
		}
	}
}

fn copy_duplicate_rows(lut: &SphereLut, colour: &mut [[u8; 3]], height: &mut [f64]) {
	for j in 0..HEIGHT {
		let src = lut.row_source[j];

		if src != j {
			colour.copy_within(src * WIDTH..(src + 1) * WIDTH, j * WIDTH);
			height.copy_within(src * WIDTH..(src + 1) * WIDTH, j * WIDTH);
		}
	}
}

fn eval_pigment_and_height(
	lut: &SphereLut,
	seeds: SeedTerms,
	workers: usize,
) -> (Vec<[u8; 3]>, Vec<f64>) {
	let mut colour = vec![[0_u8; 3]; WIDTH * HEIGHT];
	let mut height = vec![0.0_f64; WIDTH * HEIGHT];

	if workers <= 1 {
		eval_pigment_chunk(0, HEIGHT, lut, seeds, &mut colour, &mut height);
		copy_duplicate_rows(lut, &mut colour, &mut height);

		return (colour, height);
	}

	let rows_per = HEIGHT.div_ceil(workers);
	thread::scope(|scope| {
		let mut c_rest = colour.as_mut_slice();
		let mut h_rest = height.as_mut_slice();
		let mut start_row = 0;

		while start_row < HEIGHT {
			let take = rows_per.min(HEIGHT - start_row);
			let (c_chunk, c_tail) = c_rest.split_at_mut(take * WIDTH);
			let (h_chunk, h_tail) = h_rest.split_at_mut(take * WIDTH);
			c_rest = c_tail;
			h_rest = h_tail;
			let base = start_row;
			start_row += take;
			scope.spawn(move || eval_pigment_chunk(base, take, lut, seeds, c_chunk, h_chunk));
		}
	});
	copy_duplicate_rows(lut, &mut colour, &mut height);

	(colour, height)
}

fn is_duplicate_normal_row(lut: &SphereLut, row: usize) -> bool {
	if row <= 1 {
		return false;
	}

	let src = lut.row_source[row];
	let above = row - 1;
	let below = (row + 1).min(HEIGHT - 1);

	src != row
		&& lut.row_source[above] == src
		&& lut.row_source[below] == src
		&& lut.row_source[above.saturating_sub(1)] == src
}

fn build_normal_map(lut: &SphereLut, height: &[f64]) -> Vec<[u8; 3]> {
	let mut normal = vec![[0_u8; 3]; WIDTH * HEIGHT];

	for j in 0..HEIGHT {
		if is_duplicate_normal_row(lut, j) {
			normal.copy_within((j - 1) * WIDTH..j * WIDTH, j * WIDTH);

			continue;
		}

		eval_normal_row(j, height, &mut normal[j * WIDTH..(j + 1) * WIDTH]);
	}

	normal
}

pub fn maps(seed: u32) -> [Vec<[u8; 3]>; 2] {
	maps_with_threads(seed, 1)
}

pub fn maps_with_threads(seed: u32, threads: usize) -> [Vec<[u8; 3]>; 2] {
	let lut = sphere_lut();
	let seeds = SeedTerms::new(seed);
	let workers = threads.clamp(1, MAX_THREADS);
	let (colour, height) = eval_pigment_and_height(lut, seeds, workers);
	let normal = build_normal_map(lut, &height);

	[colour, normal]
}

#[cfg(test)]
mod tests {
	use super::*;

	const SAMPLE_TOLERANCE: f64 = 1e-8;

	#[test]
	fn numpy_rock_samples() {
		let cases = [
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
		];

		for (i, j, rgb, expected_relief) in cases {
			let (colour, relief) = pigment(i, j, crate::DEFAULT_SEED);
			assert!(colour.abs_diff_eq(rgb.into(), SAMPLE_TOLERANCE));
			assert!((relief - expected_relief).abs() < SAMPLE_TOLERANCE);
		}
	}

	#[test]
	fn threaded_maps_match_single_threaded_exactly() {
		let single = maps_with_threads(crate::DEFAULT_SEED, 1);
		let multi = maps_with_threads(crate::DEFAULT_SEED, 4);
		assert_eq!(single[0], multi[0]);
		assert_eq!(single[1], multi[1]);
	}
}
