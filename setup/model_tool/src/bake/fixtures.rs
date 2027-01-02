//! Deterministic synthetic fixtures for normal/AO cage baking, Task K benchmarking, and
//! fine-strand alpha cutout mip coverage testing.
use crate::kernel::{self, Corner, Mesh};
use anyhow::Result;
use glam::{DVec3, Vec3};
use std::f64::consts::{PI, TAU};

/// UV inset margin of the reference patch so all four sides have an explicit gutter for padding.
pub const PATCH_UV_INSET: f64 = 0.0625;
/// Half-width of the square reference patch in metres (`160 mm` across).
pub const PATCH_HALF_M: f64 = 0.08;
/// Cavity centre `(x, z)` in metres on the reference patch.
pub const CAVITY_CENTER: [f64; 2] = [-0.025, 0.0];
/// Raised dome centre `(x, z)` in metres on the reference patch.
pub const DOME_CENTER: [f64; 2] = [0.025, 0.0];

/// Exact 200,000-triangle high-poly ring lattice for Task K (`2 * 400 * 250 = 200,000`).
pub const TASK_K_HIGH_LATTICE: [usize; 2] = [400, 251];
/// Exact 20,000-triangle low-poly ring lattice for Task K (`2 * 200 * 50 = 20,000`).
pub const TASK_K_LOW_LATTICE: [usize; 2] = [200, 51];
/// UV inset for Task K rings so every border exercises exact 6-pixel gutter dilatation.
const TASK_K_UV_INSET: f64 = 0.02;

const PATCH_HIGH_CELLS: usize = 128;
const PATCH_LOW_CELLS: usize = 16;
const CAVITY_SIGMA: f64 = 0.0045;
const CAVITY_DEPTH: f64 = -0.0068;
const DOME_SIGMA: f64 = 0.011;
const DOME_HEIGHT: f64 = 0.0048;
const RIPPLE_ENVELOPE: f64 = 0.036;
const RIPPLE_WAVELENGTH: f64 = 0.032;
const RIPPLE_AMPLITUDE: f64 = 0.0009;

const TASK_K_RADIUS_M: f64 = 0.35;
const TASK_K_RELIEF_M: f64 = 0.0062;
const TASK_K_FREQ_AROUND: f64 = 40.;
const TASK_K_FREQ_UP: f64 = 64.;

const HASH_SHIFT_HIGH: u32 = 16;
const HASH_SHIFT_MID: u32 = 15;
const HASH_MUL_A: u32 = 0x7feb_352d;
const HASH_MUL_B: u32 = 0x846c_a68b;
const HASH_PRIME_IDX: u32 = 0x9e37_79b9;
const HASH_PRIME_CH: u32 = 0x85eb_ca6b;
const U32_SCALE: f64 = 4_294_967_296.;

const MIN_STRANDS: usize = 48;
const STRAND_MARGIN: f64 = 0.04;
const STRAND_SPAN: f64 = 0.92;
const STRAND_AMP_BASE: f64 = 0.008;
const STRAND_AMP_SPAN: f64 = 0.018;
const STRAND_FREQ_BASE: f64 = 1.5;
const STRAND_FREQ_SPAN: f64 = 2.5;
const STRAND_HALF_W_BASE: f64 = 0.55;
const STRAND_HALF_W_SPAN: f64 = 0.65;
const STRAND_END_BASE: f64 = 0.62;
const STRAND_END_SPAN: f64 = 0.36;
const STRAND_SHADE_BASE: f64 = 0.72;
const STRAND_SHADE_SPAN: f64 = 0.28;
const CH_END: u32 = 5;
const CH_SHADE: u32 = 6;
const ROOT_FADE_START: f64 = 0.01;
const ROOT_FADE_END: f64 = 0.05;
const TIP_TAPER_SHARE: f64 = 0.55;
const STRAND_CULL_MARGIN: f64 = 1.2;
const TIP_FADE_SPAN: f64 = 0.06;
const EDGE_INNER_OFFSET: f64 = 0.35;
const EDGE_OUTER_OFFSET: f64 = 0.75;
const STRAND_BASE_RGB: [f64; 3] = [140., 102., 72.];

fn gaussian_bump(pos: [f64; 2], center: [f64; 2], sigma: f64, amplitude: f64) -> [f64; 3] {
	let delta_x = pos[0] - center[0];
	let delta_z = pos[1] - center[1];
	let inv_var = 1. / (2. * sigma * sigma);
	let height = amplitude * libm::exp(-(delta_x * delta_x + delta_z * delta_z) * inv_var);
	[
		height,
		height * (-2. * delta_x * inv_var),
		height * (-2. * delta_z * inv_var),
	]
}

fn damped_ripple(pos_x: f64, pos_z: f64) -> [f64; 3] {
	let radius_sq = pos_x * pos_x + pos_z * pos_z;
	let inv_env = 1. / (2. * RIPPLE_ENVELOPE * RIPPLE_ENVELOPE);
	let envelope = libm::exp(-radius_sq * inv_env);
	let freq = TAU / RIPPLE_WAVELENGTH;

	let sin_x = libm::sin(freq * pos_x);
	let cos_x = libm::cos(freq * pos_x);
	let cos_z = libm::cos(freq * pos_z);
	let sin_z = libm::sin(freq * pos_z);
	let wave = RIPPLE_AMPLITUDE * sin_x * cos_z;

	let height = envelope * wave;
	let slope_x =
		envelope * (RIPPLE_AMPLITUDE * freq * cos_x * cos_z - 2. * pos_x * inv_env * wave);
	let slope_z =
		envelope * (-RIPPLE_AMPLITUDE * freq * sin_x * sin_z - 2. * pos_z * inv_env * wave);
	[height, slope_x, slope_z]
}

/// Analytic height `y(x, z)` and exact outward unit normal for the reference displaced patch.
///
/// Displacement stays within `±7.2 mm` so an `8 mm` cage captures every covered texel while
/// the steep cavity creates strong ambient occlusion contrast against the flat rim.
pub fn patch_height_and_normal(pos_x: f64, pos_z: f64) -> (f64, Vec3) {
	let cavity = gaussian_bump([pos_x, pos_z], CAVITY_CENTER, CAVITY_SIGMA, CAVITY_DEPTH);
	let dome = gaussian_bump([pos_x, pos_z], DOME_CENTER, DOME_SIGMA, DOME_HEIGHT);
	let ripple = damped_ripple(pos_x, pos_z);

	let height = cavity[0] + dome[0] + ripple[0];
	let slope_x = cavity[1] + dome[1] + ripple[1];
	let slope_z = cavity[2] + dome[2] + ripple[2];
	let normal = DVec3::new(-slope_x, 1., -slope_z).normalize().as_vec3();
	(height, normal)
}

/// Maps a texel `(col, row)` in a `size` map back to patch `(x, z)` metres if inside the UV island.
pub fn patch_xz_from_texel(
	col: usize,
	row: usize,
	[width, height]: [usize; 2],
) -> Option<[f64; 2]> {
	let tex_u = (col as f64 + 0.5) / width as f64;
	let tex_v = (row as f64 + 0.5) / height as f64;
	let span = 1. - 2. * PATCH_UV_INSET;
	let frac_u = (tex_u - PATCH_UV_INSET) / span;
	let frac_v = (tex_v - PATCH_UV_INSET) / span;

	if !(0.0..=1.0).contains(&frac_u) || !(0.0..=1.0).contains(&frac_v) {
		return None;
	}

	let pos_x = (2. * frac_u - 1.) * PATCH_HALF_M;
	let pos_z = (2. * frac_v - 1.) * PATCH_HALF_M;
	Some([pos_x, pos_z])
}

/// Generates a flat or analytically displaced square UV patch with outward +Y winding.
fn build_patch_mesh(cells: usize, displaced: bool) -> Result<Mesh> {
	let stride = cells + 1;
	let mut points = Vec::with_capacity(stride * stride);
	let mut uvs = Vec::with_capacity(stride * stride);
	let uv_span = 1. - 2. * PATCH_UV_INSET;

	for row in 0..=cells {
		let frac_v = row as f64 / cells as f64;
		let pos_z = (2. * frac_v - 1.) * PATCH_HALF_M;
		let tex_v = (PATCH_UV_INSET + uv_span * frac_v) as f32;

		for col in 0..=cells {
			let frac_u = col as f64 / cells as f64;
			let pos_x = (2. * frac_u - 1.) * PATCH_HALF_M;
			let tex_u = (PATCH_UV_INSET + uv_span * frac_u) as f32;
			let height = if displaced {
				patch_height_and_normal(pos_x, pos_z).0
			} else {
				0.
			};

			points.push(Vec3::new(pos_x as f32, height as f32, pos_z as f32));
			uvs.push([tex_u, tex_v]);
		}
	}

	let faces = patch_faces(cells, stride, &uvs);
	kernel::shade(points, faces)
}

fn patch_faces(cells: usize, stride: usize, uvs: &[[f32; 2]]) -> Vec<[Corner; 3]> {
	let mut faces = Vec::with_capacity(cells * cells * 2);
	let corner = |col: usize, row: usize| {
		let point = row * stride + col;
		Corner {
			point,
			uv: uvs[point],
			tangent: [0.; 4],
		}
	};

	for row in 0..cells {
		for col in 0..cells {
			let top_left = corner(col, row);
			let top_right = corner(col + 1, row);
			let bottom_left = corner(col, row + 1);
			let bottom_right = corner(col + 1, row + 1);

			faces.push([top_left, bottom_left, top_right]);
			faces.push([top_right, bottom_left, bottom_right]);
		}
	}

	faces
}

/// Builds the reference displaced patch pair: `(high_poly, low_poly)`.
///
/// Low-poly has `16 × 16 × 2 = 512` triangles; high-poly has `128 × 128 × 2 = 32,768`
/// triangles matching [`patch_height_and_normal`].
pub fn reference_patch_meshes() -> Result<(Mesh, Mesh)> {
	let high = build_patch_mesh(PATCH_HIGH_CELLS, true)?;
	let low = build_patch_mesh(PATCH_LOW_CELLS, false)?;
	Ok((high, low))
}

struct RingLayout {
	columns: usize,
	rows: usize,
	top_pole: usize,
	uv_inset: f64,
}

impl RingLayout {
	fn corner(&self, wedge: usize, col: usize, row: usize) -> Corner {
		let mid = wedge as f64 + 0.5;
		let uv_span = 1. - 2. * self.uv_inset;

		let (point, u_step) = match row {
			0 => (0, mid),
			end if end == self.rows => (self.top_pole, mid),
			_ => (
				1 + (row - 1) * self.columns + col % self.columns,
				col as f64,
			),
		};

		let tex_u = self.uv_inset + uv_span * (u_step / self.columns as f64);
		let image_v = 1. - (self.uv_inset + uv_span * (row as f64 / self.rows as f64));
		Corner {
			point,
			uv: [tex_u as f32, image_v as f32],
			tangent: [0.; 4],
		}
	}
}

/// Builds a closed welded surface of rings with inset UVs so all four texture margins have
/// uncovered gutter texels for testing 6-pixel dilatation.
fn inset_rings(
	columns: usize,
	rows: usize,
	uv_inset: f64,
	sample: impl Fn(f64, f64) -> Vec3,
) -> Result<Mesh> {
	let top_pole = 1 + columns * (rows - 1);
	let mut points = Vec::with_capacity(top_pole + 1);

	for row in 0..=rows {
		let width = if row == 0 || row == rows { 1 } else { columns };

		for col in 0..width {
			points.push(sample(
				TAU * col as f64 / columns as f64,
				row as f64 / rows as f64,
			));
		}
	}

	let layout = RingLayout {
		columns,
		rows,
		top_pole,
		uv_inset,
	};
	let mut faces = Vec::with_capacity(2 * columns * (rows - 1));

	for row in 0..rows {
		for col in 0..columns {
			let base = layout.corner(col, col, row);
			let opposite = layout.corner(col, col + 1, row + 1);

			if row != 0 {
				faces.push([base, layout.corner(col, col + 1, row), opposite]);
			}

			if row + 1 != rows {
				faces.push([base, opposite, layout.corner(col, col, row + 1)]);
			}
		}
	}

	kernel::shade(points, faces)
}

/// Builds the Task K benchmark pair: `200,000`-triangle ridged high-poly mesh and
/// `20,000`-triangle base low-poly mesh, both closed and UV-mapped with a clean gutter.
///
/// The `6.2 mm` high-poly ridges sit cleanly inside the `8 mm` cage while producing
/// realistic local occlusion inside the `0.2 m` AO radius.
pub fn task_k_meshes() -> Result<(Mesh, Mesh)> {
	let sample_sphere = |around: f64, up: f64, relief: f64| {
		let (height, width) = (libm::cos(PI * up), libm::sin(PI * up));
		let radius = TASK_K_RADIUS_M + relief;
		DVec3::new(
			radius * width * libm::cos(around),
			-radius * height,
			-radius * width * libm::sin(around),
		)
		.as_vec3()
	};

	let high = inset_rings(
		TASK_K_HIGH_LATTICE[0],
		TASK_K_HIGH_LATTICE[1],
		TASK_K_UV_INSET,
		|around, up| {
			let sin_lat = libm::sin(PI * up);
			let relief = TASK_K_RELIEF_M
				* sin_lat * libm::sin(TASK_K_FREQ_AROUND * around)
				* libm::sin(TASK_K_FREQ_UP * up);
			sample_sphere(around, up, relief)
		},
	)?;
	let low = inset_rings(
		TASK_K_LOW_LATTICE[0],
		TASK_K_LOW_LATTICE[1],
		TASK_K_UV_INSET,
		|around, up| sample_sphere(around, up, 0.),
	)?;
	Ok((high, low))
}

fn hash_strand(index: u32, channel: u32) -> f64 {
	let mut state = index
		.wrapping_mul(HASH_PRIME_IDX)
		.wrapping_add(channel.wrapping_mul(HASH_PRIME_CH));
	state ^= state >> HASH_SHIFT_HIGH;
	state = state.wrapping_mul(HASH_MUL_A);
	state ^= state >> HASH_SHIFT_MID;
	state = state.wrapping_mul(HASH_MUL_B);
	f64::from(state ^ (state >> HASH_SHIFT_HIGH)) / U32_SCALE
}

fn smoothstep(edge0: f64, edge1: f64, value: f64) -> f64 {
	let frac = ((value - edge0) / (edge1 - edge0)).clamp(0., 1.);
	frac * frac * (3. - 2. * frac)
}

struct Strand {
	u_base: f64,
	amp: f64,
	freq: f64,
	phase: f64,
	half_width_px: f64,
	v_end: f64,
	shade: f64,
}

fn generate_strands(count: usize) -> Vec<Strand> {
	(0..count)
		.map(|idx| {
			let seed = idx as u32;
			let cluster = hash_strand(seed, 0);
			let u_base = STRAND_MARGIN + STRAND_SPAN * (0.5 * cluster + 0.5 * cluster * cluster);
			Strand {
				u_base,
				amp: STRAND_AMP_BASE + STRAND_AMP_SPAN * hash_strand(seed, 1),
				freq: STRAND_FREQ_BASE + STRAND_FREQ_SPAN * hash_strand(seed, 2),
				phase: TAU * hash_strand(seed, 3),
				half_width_px: STRAND_HALF_W_BASE + STRAND_HALF_W_SPAN * hash_strand(seed, 4),
				v_end: STRAND_END_BASE + STRAND_END_SPAN * hash_strand(seed, CH_END),
				shade: STRAND_SHADE_BASE + STRAND_SHADE_SPAN * hash_strand(seed, CH_SHADE),
			}
		})
		.collect()
}

fn evaluate_strand_pixel(
	strands: &[Strand],
	tex_u: f64,
	tex_v: f64,
	root_fade: f64,
	px_scale: f64,
) -> [u8; 4] {
	let mut max_alpha = 0.0_f64;
	let mut best_shade = STRAND_SHADE_BASE;

	for strand in strands {
		if tex_v > strand.v_end {
			continue;
		}

		let center_u =
			strand.u_base + strand.amp * libm::sin(TAU * strand.freq * tex_v + strand.phase);
		let dist_px = (tex_u - center_u).abs() * px_scale;
		let half_width = strand.half_width_px * (1. - TIP_TAPER_SHARE * (tex_v / strand.v_end));

		if dist_px > half_width + STRAND_CULL_MARGIN {
			continue;
		}

		let tip_fade = 1. - smoothstep(strand.v_end - TIP_FADE_SPAN, strand.v_end, tex_v);
		let alpha = (1.
			- smoothstep(
				half_width - EDGE_INNER_OFFSET,
				half_width + EDGE_OUTER_OFFSET,
				dist_px,
			)) * root_fade
			* tip_fade;

		if alpha > max_alpha {
			max_alpha = alpha;
			best_shade = strand.shade;
		}
	}

	let alpha_u8 = (max_alpha.clamp(0., 1.) * 255.).round_ties_even() as u8;
	[
		(best_shade * STRAND_BASE_RGB[0]).round_ties_even() as u8,
		(best_shade * STRAND_BASE_RGB[1]).round_ties_even() as u8,
		(best_shade * STRAND_BASE_RGB[2]).round_ties_even() as u8,
		alpha_u8,
	]
}

/// Generates a deterministic `size × size` RGBA8 fine-strand alpha-cutout card.
///
/// Fine 1–2 px strands with transparent gaps collapse drastically under naive 2×2 box
/// filtering while preserving clean coverage under coverage-preserving mip scaling.
pub fn reference_alpha_card(size: usize) -> Vec<[u8; 4]> {
	let strand_count = (size / 3).max(MIN_STRANDS);
	let strands = generate_strands(strand_count);
	let mut pixels = vec![[0_u8; 4]; size * size];
	let inv = 1. / size as f64;
	let px_scale = size as f64;

	for row in 0..size {
		let tex_v = (row as f64 + 0.5) * inv;
		let root_fade = smoothstep(ROOT_FADE_START, ROOT_FADE_END, tex_v);

		for col in 0..size {
			let tex_u = (col as f64 + 0.5) * inv;
			pixels[row * size + col] =
				evaluate_strand_pixel(&strands, tex_u, tex_v, root_fade, px_scale);
		}
	}

	pixels
}
