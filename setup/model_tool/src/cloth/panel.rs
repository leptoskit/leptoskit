//! Parametric cloth panel generator for Worked Recipe 2 (`53 × 49 = 2,597` vertices,
//! `0.465 × 1.21 m`, deterministic quad triangulation, flat-weave UVs, pleated drape over
//! planar shoulder guide curves onto a posed collision scene, and `tucks` pin mask).
use super::{
	collider::{ColliderScene, ColliderTree},
	fixtures::{
		HARD_PIN_WEIGHT, SASH_COLS, SASH_ROWS, SASH_SIZE_M, shoulder_drape_axes,
		shoulder_guide_center, tucks_pin_mask,
	},
};
use crate::kernel::{self, Corner, Mesh};
use anyhow::{Result, ensure};
use glam::{DVec3, Vec3};
#[cfg(feature = "host")]
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// Default initial surface clearance during drape placement (`9 mm`) so hard pins start
/// cleanly outside both `gapMm = 5` and `clearanceMm = 8` while interior folds settle onto
/// the body and chair colliders under gravity.
pub const DEFAULT_INITIAL_CLEARANCE_M: f32 = 0.009;

const GUIDE_SAMPLES: usize = 160;
const GUIDE_SMOOTH_PASSES: usize = 6;
const WIDTH_SEARCH_STEPS: usize = 16;
const PROFILE_SAMPLES: usize = 128;
const PLEAT_CYCLES: f64 = 3.0;
const PLEAT_SHOULDER_AMP_M: f64 = 0.0055;
const PLEAT_DRAPE_AMP_M: f64 = 0.0085;
const PLEAT_SHOULDER_SIGMA: f64 = 0.18;

const WRAP_CURVATURE_M: f64 = 0.005;
const CENTERLINE_MARGIN_M: f32 = 0.004;
const MIN_HALF_SPAN_M: f64 = 0.10;
const MAX_HALF_SPAN_M: f64 = 0.25;
const COLUMN_CLEARANCE_PASSES: usize = 3;
const GRID_SMOOTH_PASSES: usize = 2;
const GUIDE_TAN_STEP: f64 = 1e-3;
const ALIGN_THRESHOLD: f32 = 0.25;

const ALIGN_MAX_RATIO: f32 = 1.8;
const LAPLACIAN_QUARTER: f32 = 0.25;
const HARD_PIN_EPS: f32 = 1e-3;
const ARC_EPS: f64 = 1e-12;
const PERCENTILE_P95: usize = 95;
const MM_PER_M: f64 = 1000.0;
const PCT_SCALE: f64 = 100.0;

/// Parameters controlling cloth panel creation and initial placement.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelConfig {
	/// Flat cut size `[weft_width_m, warp_length_m]`, default `[0.465, 1.21]`.
	pub size_m: [f32; 2],
	/// Vertex rows along warp length (`53` for Worked Recipe 2).
	pub rows: usize,
	/// Vertex columns across weft width (`49` for Worked Recipe 2).
	pub cols: usize,
	/// Initial drape offset above body and chair colliders in metres.
	pub initial_clearance_m: f32,
}

impl Default for PanelConfig {
	fn default() -> Self {
		Self {
			size_m: SASH_SIZE_M,
			rows: SASH_ROWS,
			cols: SASH_COLS,
			initial_clearance_m: DEFAULT_INITIAL_CLEARANCE_M,
		}
	}
}

/// Generated cloth panel ready for XPBD settling.
#[derive(Clone, Debug)]
pub struct ClothPanel {
	pub rows: usize,
	pub cols: usize,
	pub size_m: [f32; 2],
	pub positions: Vec<Vec3>,
	pub rest_uv: Vec<[f32; 2]>,
	pub pin_weights: Vec<f32>,
	pub faces: Vec<[usize; 3]>,
	pub rest_warp_len: f32,
	pub rest_weft_len: f32,
	pub rest_diag_len: f32,
}

impl ClothPanel {
	/// Total vertex count (`rows * cols`).
	pub const fn vertex_count(&self) -> usize {
		self.rows * self.cols
	}

	/// Hard-pin vertex count (`weight >= 0.999`).
	pub fn hard_pin_count(&self) -> usize {
		self.pin_weights
			.iter()
			.filter(|&&weight| weight >= HARD_PIN_WEIGHT - HARD_PIN_EPS)
			.count()
	}

	/// Converts `(positions, rest_uv, faces)` into a shaded `kernel::Mesh` with `MikkTSpace` tangents.
	pub fn to_shaded_mesh(&self, positions: &[Vec3]) -> Result<Mesh> {
		let faces: Vec<[Corner; 3]> = self
			.faces
			.iter()
			.map(|tri| {
				tri.map(|idx| Corner {
					point: idx,
					uv: self.rest_uv[idx],
					tangent: [0.; 4],
				})
			})
			.collect();
		kernel::shade(positions.to_vec(), faces)
	}
}

/// Projects `point` outside a single collider along `outward` when aligned, falling back
/// to the shortest surface normal when nearly grazing.
fn push_outside_collider(
	point: Vec3,
	outward: Vec3,
	collider: &ColliderTree,
	clearance_m: f32,
) -> Vec3 {
	let hit = collider.signed_distance(point);

	if hit.signed_dist >= clearance_m {
		return point;
	}

	let deficit = clearance_m - hit.signed_dist;
	let align = hit.push_normal.dot(outward);

	if align > ALIGN_THRESHOLD {
		point + outward * (deficit / align).min(deficit * ALIGN_MAX_RATIO)
	} else {
		hit.closest_point + hit.push_normal * clearance_m
	}
}

fn push_in_plane_outside(
	point: Vec3,
	outward: Vec3,
	scene: &ColliderScene,
	clearance_m: f32,
) -> Vec3 {
	let mut pos = point;

	for _ in 0..COLUMN_CLEARANCE_PASSES {
		pos = push_outside_collider(pos, outward, &scene.body, clearance_m);
		pos = push_outside_collider(pos, outward, &scene.chair, clearance_m);
	}

	pos
}

fn cumulative_arc_lengths(points: &[Vec3]) -> Vec<f64> {
	let mut arc = Vec::with_capacity(points.len());
	arc.push(0.0);

	for pair in points.windows(2) {
		let prev = *arc.last().unwrap_or(&0.0);
		arc.push(prev + f64::from((pair[1] - pair[0]).length()));
	}

	arc
}

fn sample_polyline(points: &[Vec3], arcs: &[f64], target: f64) -> Vec3 {
	let total = *arcs.last().unwrap_or(&0.0);

	if total <= ARC_EPS || target <= 0. {
		return points[0];
	}

	if target >= total {
		return *points.last().unwrap_or(&points[0]);
	}

	let idx = arcs
		.partition_point(|&val| val < target)
		.clamp(1, points.len() - 1);
	let span = (arcs[idx] - arcs[idx - 1]).max(ARC_EPS);
	let frac = ((target - arcs[idx - 1]) / span) as f32;
	points[idx - 1].lerp(points[idx], frac)
}

fn smooth_guide_points(raw: &mut [Vec3], across: Vec3, scene: &ColliderScene, clearance_m: f32) {
	let mut smoothed = raw.to_vec();

	for _ in 0..GUIDE_SMOOTH_PASSES {
		for idx in 1..raw.len() - 1 {
			let avg = (raw[idx - 1] + raw[idx] * 2. + raw[idx + 1]) * LAPLACIAN_QUARTER;
			let tangent = (raw[idx + 1] - raw[idx - 1]).normalize_or_zero();
			let outward = across.cross(tangent).normalize_or_zero();
			smoothed[idx] = push_in_plane_outside(avg, outward, scene, clearance_m);
		}

		raw.copy_from_slice(&smoothed);
	}
}

fn extend_guide_if_short(
	points: &mut Vec<Vec3>,
	target_len_m: f64,
	across: Vec3,
	scene: &ColliderScene,
	clearance_m: f32,
) {
	let current_len = *cumulative_arc_lengths(points).last().unwrap_or(&1.0);

	if current_len >= target_len_m || points.len() < 2 {
		return;
	}

	let extra = 0.5 * (target_len_m - current_len) as f32;
	let start_dir = (points[0] - points[1]).normalize_or_zero();
	let last_idx = points.len() - 1;
	let end_dir = (points[last_idx] - points[last_idx - 1]).normalize_or_zero();

	let out_start = across.cross(-start_dir).normalize_or_zero();
	let out_end = across.cross(end_dir).normalize_or_zero();
	let first = push_in_plane_outside(points[0] + start_dir * extra, out_start, scene, clearance_m);
	let last = push_in_plane_outside(
		points[last_idx] + end_dir * extra,
		out_end,
		scene,
		clearance_m,
	);
	points.insert(0, first);
	points.push(last);
}

fn build_draped_centerline(
	rows: usize,
	target_len_m: f64,
	scene: &ColliderScene,
	clearance_m: f32,
) -> Vec<Vec3> {
	let (across_d, _, _) = shoulder_drape_axes();
	let across = across_d.as_vec3();
	let center_clear = clearance_m + CENTERLINE_MARGIN_M;
	let mut raw = Vec::with_capacity(GUIDE_SAMPLES + 1);

	for step in 0..=GUIDE_SAMPLES {
		let frac = step as f64 / GUIDE_SAMPLES as f64;
		let guide = shoulder_guide_center(frac).as_vec3();
		let prev = shoulder_guide_center((frac - GUIDE_TAN_STEP).max(0.)).as_vec3();
		let next = shoulder_guide_center((frac + GUIDE_TAN_STEP).min(1.)).as_vec3();
		let outward = across
			.cross((next - prev).normalize_or_zero())
			.normalize_or_zero();
		raw.push(push_in_plane_outside(guide, outward, scene, center_clear));
	}

	smooth_guide_points(&mut raw, across, scene, center_clear);
	extend_guide_if_short(&mut raw, target_len_m, across, scene, center_clear);

	let final_arcs = cumulative_arc_lengths(&raw);
	let total = *final_arcs.last().unwrap_or(&target_len_m);
	let trim = (total - target_len_m).max(0.) * 0.5;
	let usable = total - 2. * trim;

	(0..rows)
		.map(|row| {
			let frac = row as f64 / (rows - 1) as f64;
			sample_polyline(&raw, &final_arcs, trim + frac * usable)
		})
		.collect()
}

struct RowFrame {
	center: Vec3,
	outward: Vec3,
	across: Vec3,
}

fn build_row_frames(centerline: &[Vec3]) -> Vec<RowFrame> {
	let (across_d, _, _) = shoulder_drape_axes();
	let across = across_d.as_vec3();
	let rows = centerline.len();

	(0..rows)
		.map(|row| {
			let prev = centerline[row.saturating_sub(1)];
			let next = centerline[(row + 1).min(rows - 1)];
			let tangent = (next - prev).normalize_or_zero();
			let outward = across.cross(tangent).normalize_or_zero();
			RowFrame {
				center: centerline[row],
				outward,
				across,
			}
		})
		.collect()
}

fn row_pleat_amp(row_frac: f64) -> f64 {
	let dist = (row_frac - 0.5) / PLEAT_SHOULDER_SIGMA;
	let shoulder_press = libm::exp(-0.5 * dist * dist);
	PLEAT_DRAPE_AMP_M + (PLEAT_SHOULDER_AMP_M - PLEAT_DRAPE_AMP_M) * shoulder_press
}

/// Evaluates the symmetric 2D pleated cross-section `(lateral_m, normal_offset_m)` in the
/// plane perpendicular to the warp tangent (`u_signed in [-1, 1]`).
fn pleat_cross_section_2d(half_span_m: f64, amp_m: f64, u_signed: f64) -> [f64; 2] {
	let lateral = half_span_m * u_signed;
	let pleat = amp_m * libm::cos(PLEAT_CYCLES * PI * u_signed);
	let wrap_dip = -WRAP_CURVATURE_M * (u_signed * u_signed - 1.0 / 3.0);
	[lateral, pleat + wrap_dip]
}

fn pleat_profile_arc_length(half_span_m: f64, amp_m: f64) -> f64 {
	let mut total = 0.0_f64;
	let mut prev = pleat_cross_section_2d(half_span_m, amp_m, -1.0);

	for step in 1..=PROFILE_SAMPLES {
		let u_signed = -1.0 + 2.0 * (step as f64 / PROFILE_SAMPLES as f64);
		let curr = pleat_cross_section_2d(half_span_m, amp_m, u_signed);
		total += libm::hypot(curr[0] - prev[0], curr[1] - prev[1]);
		prev = curr;
	}

	total
}

fn solve_pleat_half_span(target_width_m: f64, amp_m: f64) -> f64 {
	let mut low = MIN_HALF_SPAN_M;
	let mut high = MAX_HALF_SPAN_M;

	for _ in 0..WIDTH_SEARCH_STEPS {
		let mid = f64::midpoint(low, high);

		if pleat_profile_arc_length(mid, amp_m) < target_width_m {
			low = mid;
		} else {
			high = mid;
		}
	}

	f64::midpoint(low, high)
}

/// Solves for equal-arc-length `(lateral, normal)` samples whose transverse arc length
/// matches `target_width_m` (`0.465 m`).
fn solve_pleat_profile(cols: usize, target_width_m: f64, amp_m: f64) -> Vec<[f32; 2]> {
	let half_span = solve_pleat_half_span(target_width_m, amp_m);
	let mut dense = Vec::with_capacity(PROFILE_SAMPLES + 1);
	let mut arcs = Vec::with_capacity(PROFILE_SAMPLES + 1);
	dense.push(pleat_cross_section_2d(half_span, amp_m, -1.0));
	arcs.push(0.0);

	for step in 1..=PROFILE_SAMPLES {
		let u_signed = -1.0 + 2.0 * (step as f64 / PROFILE_SAMPLES as f64);
		let curr = pleat_cross_section_2d(half_span, amp_m, u_signed);
		let prev = dense[step - 1];
		let prev_arc = arcs[step - 1];
		dense.push(curr);
		arcs.push(prev_arc + libm::hypot(curr[0] - prev[0], curr[1] - prev[1]));
	}

	let total = *arcs.last().unwrap_or(&target_width_m);

	(0..cols)
		.map(|col| {
			let target = total * (col as f64 / (cols - 1) as f64);
			let idx = arcs
				.partition_point(|&val| val < target)
				.clamp(1, dense.len() - 1);
			let span = (arcs[idx] - arcs[idx - 1]).max(ARC_EPS);
			let frac = ((target - arcs[idx - 1]) / span).clamp(0., 1.);
			let lat = dense[idx - 1][0] + (dense[idx][0] - dense[idx - 1][0]) * frac;
			let norm = dense[idx - 1][1] + (dense[idx][1] - dense[idx - 1][1]) * frac;
			[lat as f32, norm as f32]
		})
		.collect()
}

fn relax_single_row(
	row: usize,
	cols: usize,
	outward: Vec3,
	positions: &[Vec3],
	scene: &ColliderScene,
	clearance_m: f32,
	dest_row: &mut [Vec3],
) {
	for (col, slot) in dest_row.iter_mut().enumerate() {
		let prev = positions[(row - 1) * cols + col];
		let curr = positions[row * cols + col];
		let after = positions[(row + 1) * cols + col];
		let avg = (prev + curr * 2. + after) * LAPLACIAN_QUARTER;
		*slot = push_in_plane_outside(avg, outward, scene, clearance_m);
	}
}

/// Gently relaxes any local body-projection step along each warp column without sliding
/// columns out of row alignment, preserving orthogonal quads and low initial warp strain.
fn relax_draped_columns(
	positions: &mut [Vec3],
	frames: &[RowFrame],
	rows: usize,
	cols: usize,
	scene: &ColliderScene,
	clearance_m: f32,
) {
	let mut next = positions.to_vec();

	for _ in 0..GRID_SMOOTH_PASSES {
		next.copy_from_slice(positions);
		let interior = &mut next[cols..(rows - 1) * cols];

		#[cfg(feature = "host")]
		interior
			.par_chunks_mut(cols)
			.enumerate()
			.for_each(|(offset, dest_row)| {
				let row = offset + 1;
				relax_single_row(
					row,
					cols,
					frames[row].outward,
					positions,
					scene,
					clearance_m,
					dest_row,
				);
			});

		#[cfg(not(feature = "host"))]
		interior
			.chunks_mut(cols)
			.enumerate()
			.for_each(|(offset, dest_row)| {
				let row = offset + 1;
				relax_single_row(
					row,
					cols,
					frames[row].outward,
					positions,
					scene,
					clearance_m,
					dest_row,
				);
			});

		positions.copy_from_slice(&next);
	}
}

/// Deterministic quad-grid triangulation matching outward +normal winding.
pub fn grid_faces(rows: usize, cols: usize) -> Vec<[usize; 3]> {
	let mut faces = Vec::with_capacity(2 * (rows - 1) * (cols - 1));

	for row in 0..rows - 1 {
		for col in 0..cols - 1 {
			let top_left = row * cols + col;
			let top_right = top_left + 1;
			let bottom_right = top_left + cols + 1;
			let bottom_left = top_left + cols;
			faces.push([top_left, top_right, bottom_right]);
			faces.push([top_left, bottom_right, bottom_left]);
		}
	}

	faces
}

/// Flat-weave UVs with glTF top-left origin (`u = col / (cols - 1)`, `image_v = 1 - row / (rows - 1)`).
pub fn grid_uvs(rows: usize, cols: usize) -> Vec<[f32; 2]> {
	let mut uvs = Vec::with_capacity(rows * cols);

	for row in 0..rows {
		let image_v = 1. - row as f64 / (rows - 1) as f64;

		for col in 0..cols {
			let tex_u = col as f64 / (cols - 1) as f64;
			uvs.push([tex_u as f32, image_v as f32]);
		}
	}

	uvs
}

/// Generates the draped shoulder sash panel onto `scene` with exact flat-cut rest dimensions.
pub fn generate_panel(config: PanelConfig, scene: &ColliderScene) -> Result<ClothPanel> {
	ensure!(
		config.rows >= 3 && config.cols >= 3,
		"cloth panel needs at least 3 rows and 3 cols"
	);
	ensure!(
		config.size_m[0].is_finite()
			&& config.size_m[0] > 0.
			&& config.size_m[1].is_finite()
			&& config.size_m[1] > 0.,
		"panel sizeM must be finite and positive"
	);

	let centerline = build_draped_centerline(
		config.rows,
		f64::from(config.size_m[1]),
		scene,
		config.initial_clearance_m,
	);
	let frames = build_row_frames(&centerline);
	let build_row = |(row, frame): (usize, &RowFrame)| -> Vec<Vec3> {
		let row_frac = row as f64 / (config.rows - 1) as f64;
		let profile = solve_pleat_profile(
			config.cols,
			f64::from(config.size_m[0]),
			row_pleat_amp(row_frac),
		);

		profile
			.iter()
			.map(|&[lat_m, norm_m]| {
				let raw = frame.center + frame.across * lat_m + frame.outward * norm_m;
				push_in_plane_outside(raw, frame.outward, scene, config.initial_clearance_m)
			})
			.collect()
	};

	#[cfg(feature = "host")]
	let row_vecs: Vec<Vec<Vec3>> = frames.par_iter().enumerate().map(build_row).collect();
	#[cfg(not(feature = "host"))]
	let row_vecs: Vec<Vec<Vec3>> = frames.iter().enumerate().map(build_row).collect();

	let mut positions = Vec::with_capacity(config.rows * config.cols);

	for row_pts in row_vecs {
		positions.extend(row_pts);
	}

	relax_draped_columns(
		&mut positions,
		&frames,
		config.rows,
		config.cols,
		scene,
		config.initial_clearance_m,
	);

	let rest_warp_len = config.size_m[1] / (config.rows - 1) as f32;
	let rest_weft_len = config.size_m[0] / (config.cols - 1) as f32;
	let rest_diag_len = libm::hypotf(rest_warp_len, rest_weft_len);

	Ok(ClothPanel {
		rows: config.rows,
		cols: config.cols,
		size_m: config.size_m,
		positions,
		rest_uv: grid_uvs(config.rows, config.cols),
		pin_weights: tucks_pin_mask(config.rows, config.cols),
		faces: grid_faces(config.rows, config.cols),
		rest_warp_len,
		rest_weft_len,
		rest_diag_len,
	})
}

/// Evaluates median, p95, and maximum warp edge stretch (%) against flat-cut rest warp length.
pub fn warp_stretch_stats(panel: &ClothPanel, positions: &[Vec3]) -> (f64, f64, f64) {
	let rest = f64::from(panel.rest_warp_len);
	let mut stretches = Vec::with_capacity((panel.rows - 1) * panel.cols);

	for row in 0..panel.rows - 1 {
		for col in 0..panel.cols {
			let first = positions[row * panel.cols + col];
			let second = positions[(row + 1) * panel.cols + col];
			let len = f64::from((second - first).length());
			stretches.push(((len - rest).abs() / rest) * PCT_SCALE);
		}
	}

	stretches.sort_by(f64::total_cmp);
	let median = stretches[stretches.len() / 2];
	let p95_idx = (stretches.len() * PERCENTILE_P95).div_ceil(100).max(1) - 1;
	let p95 = stretches[p95_idx];
	let max = *stretches.last().unwrap_or(&0.0);
	(median, p95, max)
}

/// Computes maximum hard-pin drift (mm) and mean/max free-vertex displacement (mm).
pub fn pin_and_motion_stats(panel: &ClothPanel, settled: &[Vec3]) -> (f64, f64, f64) {
	let mut max_hard_pin_mm = 0.0_f64;
	let mut free_sum_mm = 0.0_f64;
	let mut max_free_mm = 0.0_f64;
	let mut free_count = 0_usize;

	for (idx, &settled_pos) in settled.iter().enumerate().take(panel.vertex_count()) {
		let disp_mm = f64::from((settled_pos - panel.positions[idx]).length()) * MM_PER_M;

		if panel.pin_weights[idx] >= HARD_PIN_WEIGHT - HARD_PIN_EPS {
			max_hard_pin_mm = max_hard_pin_mm.max(disp_mm);
		} else {
			free_sum_mm += disp_mm;
			max_free_mm = max_free_mm.max(disp_mm);
			free_count += 1;
		}
	}

	let mean_free_mm = if free_count > 0 {
		free_sum_mm / free_count as f64
	} else {
		0.0
	};

	(max_hard_pin_mm, mean_free_mm, max_free_mm)
}

/// Utility used by tests to inspect the flat cut reference point at `(row, col)`.
pub fn flat_panel_point(config: PanelConfig, row: usize, col: usize) -> DVec3 {
	let pos_x = (col as f64 / (config.cols - 1) as f64) * f64::from(config.size_m[0]);
	let pos_y = (row as f64 / (config.rows - 1) as f64) * f64::from(config.size_m[1]);
	DVec3::new(pos_x, pos_y, 0.)
}
