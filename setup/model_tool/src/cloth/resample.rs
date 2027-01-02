//! Fold-arc-length 4-level LOD cloth resampling (`[[64, 40], [36, 21], [24, 13], [14, 8]]`)
//! with `8 mm` body clearance projection and chord-interior intersection prevention.
use super::{
	collider::{ColliderScene, ColliderTree, triangles_intersect},
	panel::{ClothPanel, grid_faces},
};
use crate::kernel::{self, Corner, Mesh};
use anyhow::{Result, ensure};
use glam::Vec3;
#[cfg(feature = "host")]
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Worked Recipe 2 default LOD cell counts (`[warp_cells, weft_cells]` -> `5120, 1512, 624, 224` tris).
pub const DEFAULT_LOD_CELLS: [[usize; 2]; 4] = [[64, 40], [36, 21], [24, 13], [14, 8]];
/// Worked Recipe 2 default body clearance on resampled LOD levels (`8 mm`).
pub const DEFAULT_CLEARANCE_MM: f32 = 8.0;
/// Chair clearance maintained on resampled LOD levels (`5 mm`).
pub const DEFAULT_CHAIR_CLEARANCE_MM: f32 = 5.0;
/// Default fold curvature weighting multiplier in fold-arc-length parameterization.
/// Higher weight concentrates coarse-LOD samples (`L2`/`L3`) onto curved shoulder arches
/// and pleat crests while spanning straight drape regions efficiently.
pub const DEFAULT_FOLD_WEIGHT: f64 = 3.2;

const CLEARANCE_PASSES: usize = 6;
const CLEARANCE_SLACK_M: f32 = 0.0001;
const CHORD_CLEARANCE_M: f32 = 0.0008;
const INTERSECT_NUDGE_M: f32 = 0.0018;
const MIN_ARC_WEIGHT: f64 = 1e-9;
const CDF_SPAN_EPS: f64 = 1e-12;
const MM_TO_M: f32 = 0.001;

/// Parameters controlling fold-arc-length LOD resampling and clearance projection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResampleConfig {
	pub method: String,
	/// `[warp_cells, weft_cells]` for each LOD level (`L0..Ln`).
	pub cells: Vec<[usize; 2]>,
	pub clearance_mm: f32,
	pub chair_clearance_mm: f32,
	pub fold_weight: f64,
}

impl Default for ResampleConfig {
	fn default() -> Self {
		Self {
			method: "foldArcLength".to_owned(),
			cells: DEFAULT_LOD_CELLS.to_vec(),
			clearance_mm: DEFAULT_CLEARANCE_MM,
			chair_clearance_mm: DEFAULT_CHAIR_CLEARANCE_MM,
			fold_weight: DEFAULT_FOLD_WEIGHT,
		}
	}
}

/// One resampled, clearance-projected, shaded cloth LOD mesh.
pub struct ResampledLod {
	pub level: usize,
	pub cells: [usize; 2],
	pub rows: usize,
	pub cols: usize,
	pub mesh: Mesh,
	pub clearance_lifts: usize,
}

/// Accumulates smooth area-weighted vertex normals across the regular cloth quad grid so
/// fold curvature angles can guide `foldArcLength` sampling.
fn compute_grid_normals(rows: usize, cols: usize, positions: &[Vec3]) -> Vec<Vec3> {
	let mut normals = vec![Vec3::ZERO; rows * cols];

	for row in 0..rows - 1 {
		for col in 0..cols - 1 {
			let top_left = row * cols + col;
			let top_right = top_left + 1;
			let bottom_right = top_left + cols + 1;
			let bottom_left = top_left + cols;

			let norm_first = (positions[top_right] - positions[top_left])
				.cross(positions[bottom_right] - positions[top_left]);
			let norm_second = (positions[bottom_right] - positions[top_left])
				.cross(positions[bottom_left] - positions[top_left]);

			for vid in [top_left, top_right, bottom_right] {
				normals[vid] += norm_first;
			}

			for vid in [top_left, bottom_right, bottom_left] {
				normals[vid] += norm_second;
			}
		}
	}

	for normal in &mut normals {
		*normal = normal.normalize_or_zero();
	}

	normals
}

fn normal_angle_rad(first: Vec3, second: Vec3) -> f64 {
	let dot = f64::from(first.dot(second)).clamp(-1., 1.);
	libm::acos(dot)
}

fn fold_weighted_cdf(points: &[Vec3], normals: &[Vec3], fold_weight: f64) -> Vec<f64> {
	let mut cdf = Vec::with_capacity(points.len());
	cdf.push(0.0);

	for idx in 0..points.len() - 1 {
		let seg = f64::from((points[idx + 1] - points[idx]).length());
		let bend = normal_angle_rad(normals[idx], normals[idx + 1]);
		let weight = seg * (1. + fold_weight * bend);
		let prev = *cdf.last().unwrap_or(&0.0);
		cdf.push(prev + weight.max(MIN_ARC_WEIGHT));
	}

	let total = *cdf.last().unwrap_or(&1.0);

	if total > 0. {
		for entry in &mut cdf {
			*entry /= total;
		}
	}

	if let Some(last) = cdf.last_mut() {
		*last = 1.0;
	}

	cdf
}

fn invert_cdf(cdf: &[f64], target: f64) -> f64 {
	let count = cdf.len();

	if target <= 0. || count <= 1 {
		return 0.0;
	}

	if target >= 1. {
		return (count - 1) as f64;
	}

	let upper = cdf.partition_point(|&val| val < target).clamp(1, count - 1);
	let lower = upper - 1;
	let span = (cdf[upper] - cdf[lower]).max(CDF_SPAN_EPS);
	let frac = ((target - cdf[lower]) / span).clamp(0., 1.);
	lower as f64 + frac
}

fn average_warp_cdf(
	rows: usize,
	cols: usize,
	positions: &[Vec3],
	normals: &[Vec3],
	fold_weight: f64,
) -> Vec<f64> {
	let mut mean_cdf = vec![0.0_f64; rows];
	let mut col_pts = vec![Vec3::ZERO; rows];
	let mut col_norms = vec![Vec3::ZERO; rows];

	for col in 0..cols {
		for row in 0..rows {
			col_pts[row] = positions[row * cols + col];
			col_norms[row] = normals[row * cols + col];
		}

		let col_cdf = fold_weighted_cdf(&col_pts, &col_norms, fold_weight);

		for row in 0..rows {
			mean_cdf[row] += col_cdf[row];
		}
	}

	let inv_cols = 1. / cols as f64;

	for entry in &mut mean_cdf {
		*entry *= inv_cols;
	}

	mean_cdf[0] = 0.0;
	mean_cdf[rows - 1] = 1.0;
	mean_cdf
}

fn interpolate_source_row(
	src_rows: usize,
	src_cols: usize,
	positions: &[Vec3],
	normals: &[Vec3],
	src_row: f64,
) -> (Vec<Vec3>, Vec<Vec3>) {
	let row_lo = (libm::floor(src_row) as usize).min(src_rows - 2);
	let row_hi = row_lo + 1;
	let frac = (src_row - row_lo as f64).clamp(0., 1.) as f32;

	let mut row_pts = Vec::with_capacity(src_cols);
	let mut row_norms = Vec::with_capacity(src_cols);

	for col in 0..src_cols {
		let pos_lo = positions[row_lo * src_cols + col];
		let pos_hi = positions[row_hi * src_cols + col];
		let norm_lo = normals[row_lo * src_cols + col];
		let norm_hi = normals[row_hi * src_cols + col];
		row_pts.push(pos_lo.lerp(pos_hi, frac));
		row_norms.push(norm_lo.lerp(norm_hi, frac).normalize_or_zero());
	}

	(row_pts, row_norms)
}

fn sample_row_point(row_pts: &[Vec3], src_col: f64) -> Vec3 {
	let col_lo = (libm::floor(src_col) as usize).min(row_pts.len() - 2);
	let frac = (src_col - col_lo as f64).clamp(0., 1.) as f32;
	row_pts[col_lo].lerp(row_pts[col_lo + 1], frac)
}

fn lift_single_vertex(
	pos: &mut Vec3,
	scene: &ColliderScene,
	body_clear_m: f32,
	chair_clear_m: f32,
) -> usize {
	let mut lifts = 0_usize;
	let body_hit = scene.body.signed_distance(*pos);

	if body_hit.signed_dist < body_clear_m {
		*pos = body_hit.closest_point + body_hit.push_normal * (body_clear_m + CLEARANCE_SLACK_M);
		lifts += 1;
	}

	let chair_hit = scene.chair.signed_distance(*pos);

	if chair_hit.signed_dist < chair_clear_m {
		*pos =
			chair_hit.closest_point + chair_hit.push_normal * (chair_clear_m + CLEARANCE_SLACK_M);
		lifts += 1;
	}

	lifts
}

fn lift_vertex_clearance(
	positions: &mut [Vec3],
	scene: &ColliderScene,
	body_clear_m: f32,
	chair_clear_m: f32,
) -> usize {
	#[cfg(feature = "host")]
	{
		positions
			.par_iter_mut()
			.map(|pos| lift_single_vertex(pos, scene, body_clear_m, chair_clear_m))
			.sum()
	}

	#[cfg(not(feature = "host"))]
	{
		positions
			.iter_mut()
			.map(|pos| lift_single_vertex(pos, scene, body_clear_m, chair_clear_m))
			.sum()
	}
}

fn record_max_tri_lift(tri_ids: [usize; 3], push: Vec3, lifts: &mut [Vec3]) {
	let push_sq = push.length_squared();

	for vid in tri_ids {
		if push_sq > lifts[vid].length_squared() {
			lifts[vid] = push;
		}
	}
}

fn triangle_chord_samples(pts: [Vec3; 3]) -> [Vec3; 10] {
	[
		pts[0].lerp(pts[1], 0.5),
		pts[1].lerp(pts[2], 0.5),
		pts[2].lerp(pts[0], 0.5),
		pts[0].lerp(pts[1], 1. / 3.),
		pts[0].lerp(pts[1], 2. / 3.),
		pts[1].lerp(pts[2], 1. / 3.),
		pts[1].lerp(pts[2], 2. / 3.),
		pts[2].lerp(pts[0], 1. / 3.),
		pts[2].lerp(pts[0], 2. / 3.),
		(pts[0] + pts[1] + pts[2]) / 3.0,
	]
}

/// Computes the largest clearance push vector required for one triangle against one
/// collider across chord samples and exact triangle-triangle intersections.
fn collider_chord_push(pts: [Vec3; 3], collider: &ColliderTree) -> Vec3 {
	let mut best = Vec3::ZERO;

	for sample in triangle_chord_samples(pts) {
		let hit = collider.signed_distance(sample);

		if hit.signed_dist < CHORD_CLEARANCE_M {
			let push = hit.push_normal * (CHORD_CLEARANCE_M - hit.signed_dist + CLEARANCE_SLACK_M);

			if push.length_squared() > best.length_squared() {
				best = push;
			}
		}
	}

	let bmin = pts[0].min(pts[1]).min(pts[2]);
	let bmax = pts[0].max(pts[1]).max(pts[2]);
	let mut hits_tri = false;

	collider.aabb_query(bmin, bmax, |_, other| {
		if !hits_tri && triangles_intersect(pts, other) {
			hits_tri = true;
		}
	});

	if hits_tri {
		let center = (pts[0] + pts[1] + pts[2]) / 3.0;
		let hit = collider.signed_distance(center);
		let push = hit.push_normal * (hit.signed_dist.min(0.).abs() + INTERSECT_NUDGE_M);

		if push.length_squared() > best.length_squared() {
			best = push;
		}
	}

	best
}

fn face_chord_push(pts: [Vec3; 3], scene: &ColliderScene) -> [Vec3; 2] {
	[
		collider_chord_push(pts, &scene.body),
		collider_chord_push(pts, &scene.chair),
	]
}

fn collect_face_chord_lifts(
	faces: &[[usize; 3]],
	face_pushes: &[[Vec3; 2]],
	lifts: &mut [Vec3],
) -> bool {
	let mut any_chord = false;

	for (&tri_ids, pushes) in faces.iter().zip(face_pushes) {
		for &push in pushes {
			if push.length_squared() > 0. {
				record_max_tri_lift(tri_ids, push, lifts);
				any_chord = true;
			}
		}
	}

	any_chord
}

/// Iteratively projects vertices to `clearanceMm` and lifts any sagging coarse triangle
/// chords until every LOD level clears both body and chair colliders with zero crossings.
fn project_lod_clearance(
	positions: &mut [Vec3],
	faces: &[[usize; 3]],
	scene: &ColliderScene,
	body_clear_m: f32,
	chair_clear_m: f32,
) -> usize {
	let mut total_lifts = lift_vertex_clearance(positions, scene, body_clear_m, chair_clear_m);
	let mut lifts = vec![Vec3::ZERO; positions.len()];

	for _ in 0..CLEARANCE_PASSES {
		lifts.fill(Vec3::ZERO);

		let eval_face = |tri_ids: &[usize; 3]| {
			let pts = tri_ids.map(|id| positions[id]);
			face_chord_push(pts, scene)
		};

		#[cfg(feature = "host")]
		let face_pushes: Vec<[Vec3; 2]> = faces.par_iter().map(eval_face).collect();
		#[cfg(not(feature = "host"))]
		let face_pushes: Vec<[Vec3; 2]> = faces.iter().map(eval_face).collect();

		if !collect_face_chord_lifts(faces, &face_pushes, &mut lifts) {
			break;
		}

		for (pos, &delta) in positions.iter_mut().zip(&lifts) {
			if delta.length_squared() > 0. {
				*pos += delta;
				total_lifts += 1;
			}
		}

		total_lifts += lift_vertex_clearance(positions, scene, body_clear_m, chair_clear_m);
	}

	total_lifts
}

struct SourceCloth<'a> {
	panel: &'a ClothPanel,
	settled: &'a [Vec3],
	normals: &'a [Vec3],
	warp_cdf: &'a [f64],
}

fn resample_single_lod(
	level: usize,
	[warp_cells, weft_cells]: [usize; 2],
	src: &SourceCloth<'_>,
	scene: &ColliderScene,
	config: &ResampleConfig,
) -> Result<ResampledLod> {
	ensure!(
		warp_cells >= 2 && weft_cells >= 2,
		"LOD cells must be at least 2x2"
	);
	let rows = warp_cells + 1;
	let cols = weft_cells + 1;
	let mut positions = Vec::with_capacity(rows * cols);
	let mut uvs = Vec::with_capacity(rows * cols);

	let src_max_r = (src.panel.rows - 1) as f64;
	let src_max_c = (src.panel.cols - 1) as f64;

	for row_idx in 0..rows {
		let target_v = row_idx as f64 / warp_cells as f64;
		let src_row = invert_cdf(src.warp_cdf, target_v);
		let (row_pts, row_norms) = interpolate_source_row(
			src.panel.rows,
			src.panel.cols,
			src.settled,
			src.normals,
			src_row,
		);
		let weft_cdf = fold_weighted_cdf(&row_pts, &row_norms, config.fold_weight);
		let image_v = (1.0 - src_row / src_max_r) as f32;

		for col_idx in 0..cols {
			let target_u = col_idx as f64 / weft_cells as f64;
			let src_col = invert_cdf(&weft_cdf, target_u);
			positions.push(sample_row_point(&row_pts, src_col));
			uvs.push([(src_col / src_max_c) as f32, image_v]);
		}
	}

	let faces = grid_faces(rows, cols);
	let clearance_lifts = project_lod_clearance(
		&mut positions,
		&faces,
		scene,
		config.clearance_mm * MM_TO_M,
		config.chair_clearance_mm * MM_TO_M,
	);

	let corners: Vec<[Corner; 3]> = faces
		.iter()
		.map(|tri| {
			tri.map(|idx| Corner {
				point: idx,
				uv: uvs[idx],
				tangent: [0.; 4],
			})
		})
		.collect();
	let mesh = kernel::shade(positions, corners)?;

	Ok(ResampledLod {
		level,
		cells: [warp_cells, weft_cells],
		rows,
		cols,
		mesh,
		clearance_lifts,
	})
}

/// Resamples the settled high-resolution cloth into all configured fold-arc-length LOD levels
/// with body and chair clearance projection and `MikkTSpace` tangent shading.
pub fn resample_lods(
	panel: &ClothPanel,
	settled: &[Vec3],
	scene: &ColliderScene,
	config: &ResampleConfig,
) -> Result<Vec<ResampledLod>> {
	ensure!(
		config.method == "foldArcLength",
		"unsupported resample method `{}` (expected `foldArcLength`)",
		config.method
	);
	let src_normals = compute_grid_normals(panel.rows, panel.cols, settled);
	let warp_cdf = average_warp_cdf(
		panel.rows,
		panel.cols,
		settled,
		&src_normals,
		config.fold_weight,
	);
	let src = SourceCloth {
		panel,
		settled,
		normals: &src_normals,
		warp_cdf: &warp_cdf,
	};

	config
		.cells
		.iter()
		.enumerate()
		.map(|(level, &cells)| resample_single_lod(level, cells, &src, scene, config))
		.collect()
}
