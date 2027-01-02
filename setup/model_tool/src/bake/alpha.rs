//! Alpha-cutout card mipmap generation with binary-search coverage preservation and
//! per-mip coverage drift auditing.
//!
//! Naive 2×2 box filtering blurs thin strands into transparent gaps, causing cutout
//! coverage (`alpha >= cutoff`) to collapse across mips. Scaling each mip's linear alpha
//! by a per-mip scalar solved via binary search keeps coverage within 3 percentage points
//! of mip 0 down to `16 × 16`.
use crate::failure::{Code, Failure, Result};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Default alpha cutout threshold (`0.5`).
pub const DEFAULT_ALPHA_CUTOFF: f32 = 0.5;
/// Smallest mip side checked against the coverage drift gate (`16 × 16`).
pub const DEFAULT_MIN_MIP_SIDE: usize = 16;
/// Maximum allowed coverage drift in percentage points relative to mip 0.
pub const DEFAULT_MAX_DRIFT_PP: f64 = 3.0;

const SLOPE: f32 = 12.92;
const OFFSET: f32 = 0.055;
const GAMMA: f32 = 2.4;
const ENCODED_KNEE: f32 = 0.04045;
const LINEAR_KNEE: f32 = 0.003_130_8;
const BINARY_SEARCH_ITERS: usize = 32;
const MAX_ALPHA_SCALE: f32 = 512.0;
const MIN_ALPHA_WEIGHT: f32 = 1e-6;
const QUAD_AVERAGE: f32 = 0.25;

/// One RGBA8 mip level of an alpha-cutout card.
#[derive(Clone, Debug, PartialEq)]
pub struct AlphaMip {
	pub level: usize,
	pub size: [usize; 2],
	pub pixels: Vec<[u8; 4]>,
	pub alpha_scale: f32,
}

/// Measured coverage statistics for one mip level.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MipCoverage {
	pub level: usize,
	pub width: usize,
	pub height: usize,
	pub covered_texels: usize,
	pub total_texels: usize,
	pub coverage_pct: f64,
	pub drift_pp: f64,
	pub signed_drift_pp: f64,
	pub alpha_scale: f32,
	pub checked: bool,
	pub passed: bool,
}

/// Complete per-mip coverage audit report for an alpha-cutout card.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageReport {
	pub alpha_cutoff: f32,
	pub min_mip_side: usize,
	pub max_drift_pp_allowed: f64,
	pub mip0_coverage_pct: f64,
	pub max_drift_pp: f64,
	pub worst_level: usize,
	pub passed: bool,
	pub levels: Vec<MipCoverage>,
}

fn from_srgb(value: f32) -> f32 {
	if value <= ENCODED_KNEE {
		value / SLOPE
	} else {
		libm::powf((value + OFFSET) / (1. + OFFSET), GAMMA)
	}
}

fn to_srgb(value: f32) -> f32 {
	let clamped = value.clamp(0., 1.);

	if clamped <= LINEAR_KNEE {
		clamped * SLOPE
	} else {
		(1. + OFFSET) * libm::powf(clamped, 1. / GAMMA) - OFFSET
	}
}

fn quantize_u8(value: f32) -> u8 {
	(value.clamp(0., 1.) * 255.).round_ties_even() as u8
}

fn alpha_passes(byte: u8, cutoff: f32) -> bool {
	f32::from(byte) / 255. >= cutoff
}

fn fraction_passing(alphas: &[f32], scale: f32, cutoff: f32) -> f64 {
	if alphas.is_empty() {
		return 0.;
	}

	let passing = alphas
		.iter()
		.filter(|&&alpha| alpha_passes(quantize_u8(alpha * scale), cutoff))
		.count();
	passing as f64 / alphas.len() as f64
}

fn solve_alpha_scale(alphas: &[f32], target_coverage: f64, cutoff: f32) -> f32 {
	if alphas.is_empty() || target_coverage <= 0. {
		return 1.;
	}

	let min_pos = alphas
		.iter()
		.copied()
		.filter(|&alpha| alpha > 0.)
		.fold(f32::INFINITY, f32::min);

	if !min_pos.is_finite() {
		return 1.;
	}

	let mut low = 0.0_f32;
	let mut high = (1.0 / min_pos).clamp(2.0, MAX_ALPHA_SCALE);

	for _ in 0..BINARY_SEARCH_ITERS {
		let mid = f32::midpoint(low, high);

		if fraction_passing(alphas, mid, cutoff) < target_coverage {
			low = mid;
		} else {
			high = mid;
		}
	}

	let err_low = (fraction_passing(alphas, low, cutoff) - target_coverage).abs();
	let err_high = (fraction_passing(alphas, high, cutoff) - target_coverage).abs();

	if err_low < err_high { low } else { high }
}

type LinearPixel = (Vec3, f32);
type QuadBlender = fn([LinearPixel; 4]) -> LinearPixel;

fn quad_samples(
	data: &[LinearPixel],
	[width, height]: [usize; 2],
	col: usize,
	row: usize,
) -> [LinearPixel; 4] {
	let row_a = (row * 2).min(height - 1);
	let row_b = (row * 2 + 1).min(height - 1);
	let col_a = (col * 2).min(width - 1);
	let col_b = (col * 2 + 1).min(width - 1);
	[
		data[row_a * width + col_a],
		data[row_a * width + col_b],
		data[row_b * width + col_a],
		data[row_b * width + col_b],
	]
}

fn blend_naive_quad(samples: [LinearPixel; 4]) -> LinearPixel {
	let rgb = (samples[0].0 + samples[1].0 + samples[2].0 + samples[3].0) * QUAD_AVERAGE;
	let alpha = (samples[0].1 + samples[1].1 + samples[2].1 + samples[3].1) * QUAD_AVERAGE;
	(rgb, alpha)
}

fn blend_weighted_quad(samples: [LinearPixel; 4]) -> LinearPixel {
	let alpha_sum = samples[0].1 + samples[1].1 + samples[2].1 + samples[3].1;
	let rgb = if alpha_sum > MIN_ALPHA_WEIGHT {
		(samples[0].0 * samples[0].1
			+ samples[1].0 * samples[1].1
			+ samples[2].0 * samples[2].1
			+ samples[3].0 * samples[3].1)
			/ alpha_sum
	} else {
		(samples[0].0 + samples[1].0 + samples[2].0 + samples[3].0) * QUAD_AVERAGE
	};

	(rgb, alpha_sum * QUAD_AVERAGE)
}

fn downsample(data: &[LinearPixel], size: [usize; 2], blend: QuadBlender) -> Vec<LinearPixel> {
	let next_w = (size[0] / 2).max(1);
	let next_h = (size[1] / 2).max(1);
	let mut out = Vec::with_capacity(next_w * next_h);

	for row in 0..next_h {
		for col in 0..next_w {
			out.push(blend(quad_samples(data, size, col, row)));
		}
	}

	out
}

fn decode_rgba(rgba: &[[u8; 4]]) -> Vec<(Vec3, f32)> {
	let srgb: [f32; 256] = std::array::from_fn(|byte| from_srgb(f32::from(byte as u8) / 255.));
	rgba.iter()
		.map(|&[red, green, blue, alpha]| {
			(
				Vec3::new(
					srgb[usize::from(red)],
					srgb[usize::from(green)],
					srgb[usize::from(blue)],
				),
				f32::from(alpha) / 255.,
			)
		})
		.collect()
}

fn encode_rgba(data: &[(Vec3, f32)], alpha_scale: f32) -> Vec<[u8; 4]> {
	data.iter()
		.map(|&(rgb, alpha)| {
			[
				quantize_u8(to_srgb(rgb.x)),
				quantize_u8(to_srgb(rgb.y)),
				quantize_u8(to_srgb(rgb.z)),
				quantize_u8(alpha * alpha_scale),
			]
		})
		.collect()
}

/// Generates a naive 2×2 box-filtered mip chain without alpha coverage preservation.
pub fn build_naive_mips(rgba: &[[u8; 4]], size: [usize; 2]) -> Vec<AlphaMip> {
	assert_eq!(rgba.len(), size[0] * size[1]);
	let mut data = decode_rgba(rgba);
	let mut cur_size = size;
	let mut levels = vec![AlphaMip {
		level: 0,
		size: cur_size,
		pixels: rgba.to_vec(),
		alpha_scale: 1.,
	}];

	while cur_size[0] > 1 || cur_size[1] > 1 {
		data = downsample(&data, cur_size, blend_naive_quad);
		cur_size = cur_size.map(|side| (side / 2).max(1));
		levels.push(AlphaMip {
			level: levels.len(),
			size: cur_size,
			pixels: encode_rgba(&data, 1.),
			alpha_scale: 1.,
		});
	}

	levels
}

/// Generates a coverage-preserving alpha-cutout mip chain using alpha-weighted linear RGB
/// downsampling and per-mip binary-search alpha scaling against `alpha_cutoff`.
pub fn build_preserved_mips(
	rgba: &[[u8; 4]],
	size: [usize; 2],
	alpha_cutoff: f32,
) -> Vec<AlphaMip> {
	assert_eq!(rgba.len(), size[0] * size[1]);
	let target_coverage = if rgba.is_empty() {
		0.
	} else {
		rgba.iter()
			.filter(|pixel| alpha_passes(pixel[3], alpha_cutoff))
			.count() as f64
			/ rgba.len() as f64
	};

	let mut data = decode_rgba(rgba);
	let mut cur_size = size;
	let mut levels = vec![AlphaMip {
		level: 0,
		size: cur_size,
		pixels: rgba.to_vec(),
		alpha_scale: 1.,
	}];

	while cur_size[0] > 1 || cur_size[1] > 1 {
		data = downsample(&data, cur_size, blend_weighted_quad);
		cur_size = cur_size.map(|side| (side / 2).max(1));
		let alphas: Vec<f32> = data.iter().map(|&(_, alpha)| alpha).collect();
		let scale = solve_alpha_scale(&alphas, target_coverage, alpha_cutoff);
		levels.push(AlphaMip {
			level: levels.len(),
			size: cur_size,
			pixels: encode_rgba(&data, scale),
			alpha_scale: scale,
		});
	}

	levels
}

fn mip_coverage_row(
	mip: &AlphaMip,
	mip0_pct: f64,
	alpha_cutoff: f32,
	min_mip_side: usize,
	max_drift_pp: f64,
) -> MipCoverage {
	let total = mip.pixels.len();
	let covered = mip
		.pixels
		.iter()
		.filter(|pixel| alpha_passes(pixel[3], alpha_cutoff))
		.count();
	let coverage_pct = if total > 0 {
		covered as f64 * 100. / total as f64
	} else {
		0.
	};

	let signed_drift_pp = coverage_pct - mip0_pct;
	let drift_pp = signed_drift_pp.abs();
	let checked = mip.size[0].min(mip.size[1]) >= min_mip_side;
	let passed = !checked || drift_pp <= max_drift_pp;

	MipCoverage {
		level: mip.level,
		width: mip.size[0],
		height: mip.size[1],
		covered_texels: covered,
		total_texels: total,
		coverage_pct,
		drift_pp,
		signed_drift_pp,
		alpha_scale: mip.alpha_scale,
		checked,
		passed,
	}
}

/// Computes per-mip coverage percentages and drift relative to mip 0.
pub fn inspect_mips(
	levels: &[AlphaMip],
	alpha_cutoff: f32,
	min_mip_side: usize,
	max_drift_pp: f64,
) -> CoverageReport {
	let mip0_pct = levels.first().map_or(0., |mip| {
		if mip.pixels.is_empty() {
			0.
		} else {
			let covered = mip
				.pixels
				.iter()
				.filter(|pixel| alpha_passes(pixel[3], alpha_cutoff))
				.count();
			covered as f64 * 100. / mip.pixels.len() as f64
		}
	});
	let rows: Vec<MipCoverage> = levels
		.iter()
		.map(|mip| mip_coverage_row(mip, mip0_pct, alpha_cutoff, min_mip_side, max_drift_pp))
		.collect();

	let (mut max_drift, mut worst_level, mut all_passed) = (0.0_f64, 0_usize, true);

	for row in &rows {
		if row.checked && row.drift_pp > max_drift {
			max_drift = row.drift_pp;
			worst_level = row.level;
		}

		all_passed &= row.passed;
	}

	CoverageReport {
		alpha_cutoff,
		min_mip_side,
		max_drift_pp_allowed: max_drift_pp,
		mip0_coverage_pct: mip0_pct,
		max_drift_pp: max_drift,
		worst_level,
		passed: all_passed,
		levels: rows,
	}
}

/// Audits a mip chain against the coverage drift gate, explicitly rejecting chains whose
/// coverage collapses by more than `max_drift_pp` at any mip down to `min_mip_side`.
pub fn audit_mips(
	levels: &[AlphaMip],
	alpha_cutoff: f32,
	min_mip_side: usize,
	max_drift_pp: f64,
) -> Result<CoverageReport> {
	let report = inspect_mips(levels, alpha_cutoff, min_mip_side, max_drift_pp);

	if report.passed {
		return Ok(report);
	}

	Err(Failure::new(
		Code::CheckFailed,
		format!(
			"alpha cutout coverage drifted by {:.2} percentage points at mip {} (allowed <= {:.2} pp down to {min_mip_side}x{min_mip_side})",
			report.max_drift_pp, report.worst_level, max_drift_pp
		),
		"regenerate the mip chain with coverage-preserving alpha scaling instead of naive box filtering",
	)
	.field("alphaCoverage")
	.measured(json!(report))
	.allowed(json!({"maxDriftPp": max_drift_pp, "minMipSide": min_mip_side})))
}
