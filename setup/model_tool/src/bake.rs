//! High-to-low cage normal and cosine-weighted ambient occlusion baker, edge dilatation,
//! and coverage-preserving alpha cutout mipmap generator and auditor.
//!
//! All core modules compile cleanly under `--lib --no-default-features` on
//! `wasm32-unknown-unknown` and produce bit-for-bit identical outputs across host thread
//! counts and Wasm32.
pub mod accel;
pub mod alpha;
pub mod ao;
pub mod dilate;
pub mod fixtures;
#[cfg(feature = "host")]
pub mod host;
pub mod raster;
#[cfg(feature = "host")]
pub mod task_k;

#[cfg(test)]
mod tests;

use crate::{
	digest,
	failure::{Code, Failure, Result},
	kernel::Mesh,
	texture::Map,
};
use accel::BakeTree;
use ao::AoSampler;
use glam::Vec3;
#[cfg(feature = "host")]
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Default normal map angular RMS gate in degrees from the modelling engine design.
pub const MAX_NORMAL_RMS_DEG: f64 = 5.0;
/// Default cage offset in metres (`8 mm`).
pub const DEFAULT_CAGE_M: f32 = 0.008;
/// Default ambient occlusion ray radius in metres (`0.2 m`).
pub const DEFAULT_AO_RADIUS_M: f32 = 0.2;
/// Default surface normal bias for AO ray origins in metres (`0.2 mm`).
pub const DEFAULT_AO_BIAS_M: f32 = 2e-4;
/// Default cosine-weighted AO rays per covered texel.
pub const DEFAULT_AO_RAYS: usize = 16;
/// Default UV island gutter padding in pixels (`6 px`).
pub const DEFAULT_PADDING_PX: usize = 6;
/// Maximum supported bake texture side length.
pub const MAX_BAKE_SIDE: usize = 4096;
/// Portable reproducibility patch resolution (`128 × 128`).
pub const REPRO_PATCH_SIDE: usize = 128;
/// Portable reproducibility alpha card resolution (`256 × 256`).
pub const REPRO_CARD_SIDE: usize = 256;

/// Parameters controlling high-to-low normal and AO cage baking.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BakeConfig {
	pub size: [usize; 2],
	pub cage_m: f32,
	pub max_ray_m: f32,
	pub ao_rays: usize,
	pub ao_radius_m: f32,
	pub ao_bias_m: f32,
	pub padding_px: usize,
}

impl Default for BakeConfig {
	fn default() -> Self {
		Self::task_k()
	}
}

fn check_finite_bound(valid: bool, field: &str, message: &str, next: &str) -> Result<()> {
	if valid {
		return Ok(());
	}

	Err(Failure::new(Code::LimitExceeded, message, next).field(field))
}

impl BakeConfig {
	/// Standard Task K parameters: `1024²`, `16` cosine AO rays, `0.2 m` radius, `8 mm` cage,
	/// `16 mm` inward ray span, `6 px` gutter padding.
	pub const fn task_k() -> Self {
		Self {
			size: [1024, 1024],
			cage_m: DEFAULT_CAGE_M,
			max_ray_m: 2. * DEFAULT_CAGE_M,
			ao_rays: DEFAULT_AO_RAYS,
			ao_radius_m: DEFAULT_AO_RADIUS_M,
			ao_bias_m: DEFAULT_AO_BIAS_M,
			padding_px: DEFAULT_PADDING_PX,
		}
	}

	/// Validates bounds before allocating bake buffers.
	pub fn validate(&self) -> Result<()> {
		let valid_side = |side: usize| (1..=MAX_BAKE_SIDE).contains(&side);

		if !self.size.into_iter().all(valid_side) {
			return Err(Failure::new(
				Code::LimitExceeded,
				format!("bake size {:?} is outside 1..={MAX_BAKE_SIDE}", self.size),
				format!("choose a width and height between 1 and {MAX_BAKE_SIDE}"),
			)
			.field("size")
			.measured(json!(self.size))
			.allowed(json!([1, MAX_BAKE_SIDE])));
		}

		check_finite_bound(
			self.cage_m.is_finite() && self.cage_m > 0.,
			"cageM",
			"cage offset must be finite and positive",
			"set `--cage-m` above 0 (default 0.008)",
		)?;
		check_finite_bound(
			self.max_ray_m.is_finite() && self.max_ray_m >= self.cage_m,
			"maxRayM",
			"maximum cage ray length must be at least `cageM`",
			"set `maxRayM` to `2 * cageM` or larger",
		)?;
		check_finite_bound(
			self.ao_radius_m.is_finite() && self.ao_radius_m > 0.,
			"aoRadiusM",
			"AO radius must be finite and positive",
			"set `--ao-radius-m` above 0 (default 0.2)",
		)?;
		check_finite_bound(
			self.ao_bias_m.is_finite() && self.ao_bias_m >= 0.,
			"aoBiasM",
			"AO ray origin bias must be finite and non-negative",
			"set `aoBiasM` to 0 or a small positive offset (default 0.0002)",
		)
	}
}

/// Texel coverage, miss, padding, and geometry counts from one bake.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BakeCounts {
	pub high_triangles: usize,
	pub low_triangles: usize,
	pub total_texels: usize,
	pub covered_texels: usize,
	pub empty_texels: usize,
	pub padded_texels: usize,
	pub cage_missed_texels: usize,
	pub uncovered_required_texels: usize,
	pub unmapped_texels: usize,
	pub unmapped_faces: usize,
}

/// Summary statistics for baked ambient occlusion values (`[0, 1]`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AoStats {
	pub mean: f64,
	pub min: f64,
	pub max: f64,
}

/// Angular accuracy of a baked tangent-space normal map against analytic ground-truth normals.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalAccuracy {
	pub samples: usize,
	pub rms_deg: f64,
	pub mean_deg: f64,
	pub max_deg: f64,
	pub within_gate: bool,
}

/// Baked normal (`RGB8`), ambient occlusion (`L8`), coverage mask, diagnostics, and digests.
#[derive(Clone, Debug)]
pub struct BakeOutput {
	pub size: [usize; 2],
	pub normals: Vec<[u8; 3]>,
	pub ao: Vec<u8>,
	pub covered: Vec<bool>,
	pub counts: BakeCounts,
	pub ao_stats: AoStats,
	pub normal_sha256: String,
	pub ao_sha256: String,
}

/// Portable digest summary used to prove native vs `wasm32-unknown-unknown` bit-for-bit parity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BakeReproDigest {
	pub normal_sha256: String,
	pub ao_sha256: String,
	pub card_mips_sha256: String,
	pub unmapped_texels: usize,
	pub covered_texels: usize,
}

/// Evaluates the portable reference patch and alpha card entirely on CPU for cross-target parity.
pub fn evaluate_portable_repro() -> anyhow::Result<BakeReproDigest> {
	let (high, low) = fixtures::reference_patch_meshes()?;
	let cfg = BakeConfig {
		size: [REPRO_PATCH_SIDE, REPRO_PATCH_SIDE],
		..BakeConfig::task_k()
	};
	let baked = bake(&high, &low, cfg)?;
	let card = fixtures::reference_alpha_card(REPRO_CARD_SIDE);
	let mips = alpha::build_preserved_mips(
		&card,
		[REPRO_CARD_SIDE, REPRO_CARD_SIDE],
		alpha::DEFAULT_ALPHA_CUTOFF,
	);
	let mip_bytes: Vec<u8> = mips
		.iter()
		.flat_map(|level| level.pixels.as_flattened())
		.copied()
		.collect();

	Ok(BakeReproDigest {
		normal_sha256: baked.normal_sha256,
		ao_sha256: baked.ao_sha256,
		card_mips_sha256: digest::sha256(&mip_bytes),
		unmapped_texels: baked.counts.unmapped_texels,
		covered_texels: baked.counts.covered_texels,
	})
}

struct TileOutput {
	rect: [usize; 4],
	normals: Vec<[u8; 3]>,
	occlusion: Vec<u8>,
	covered: Vec<bool>,
	covered_count: usize,
	cage_misses: usize,
	ao_sum: u64,
	ao_min: u8,
	ao_max: u8,
}

fn project_and_trace(
	tree: &BakeTree,
	sampler: &AoSampler,
	config: BakeConfig,
	frame: &raster::TexelFrame,
	texel: [usize; 2],
) -> ([u8; 3], u8, bool) {
	let cage_origin = frame.pos + frame.normal * config.cage_m;
	let cage_dir = -frame.normal;

	let (encoded, ao_origin, ao_normal, missed) =
		if let Some(hit) = tree.closest_hit(cage_origin, cage_dir, config.max_ray_m) {
			(
				raster::encode_tangent_normal(hit.smooth_normal, frame),
				hit.pos + hit.geom_normal * config.ao_bias_m,
				hit.smooth_normal,
				false,
			)
		} else {
			(
				raster::FLAT_NORMAL,
				frame.pos + frame.normal * config.ao_bias_m,
				frame.normal,
				true,
			)
		};

	let openness = sampler.trace(tree, ao_origin, ao_normal, texel, config.ao_radius_m);
	let ao_byte = (openness.clamp(0., 1.) * 255.).round_ties_even() as u8;
	(encoded, ao_byte, missed)
}

fn bake_tile(
	tree: &BakeTree,
	low: &Mesh,
	grid: &raster::TileGrid,
	sampler: &AoSampler,
	config: BakeConfig,
	tile: usize,
) -> TileOutput {
	let rect = grid.tile_rect(tile);
	let [left, top, right, bottom] = rect;
	let tile_w = right - left;
	let tile_h = bottom - top;
	let len = tile_w * tile_h;

	let mut slots = vec![None; len];
	raster::rasterize_tile(low, grid, tile, &mut slots);

	let mut normals = vec![raster::FLAT_NORMAL; len];
	let mut occlusion = vec![0_u8; len];
	let mut covered = vec![false; len];
	let mut covered_count = 0_usize;
	let mut cage_misses = 0_usize;
	let mut ao_sum = 0_u64;
	let mut ao_min = u8::MAX;
	let mut ao_max = 0_u8;

	for local_y in 0..tile_h {
		for local_x in 0..tile_w {
			let local = local_y * tile_w + local_x;
			let Some(frame) = slots[local] else {
				continue;
			};

			let (normal_rgb, ao_byte, missed) = project_and_trace(
				tree,
				sampler,
				config,
				&frame,
				[left + local_x, top + local_y],
			);
			covered[local] = true;
			covered_count += 1;
			cage_misses += usize::from(missed);
			normals[local] = normal_rgb;
			occlusion[local] = ao_byte;
			ao_sum += u64::from(ao_byte);
			ao_min = ao_min.min(ao_byte);
			ao_max = ao_max.max(ao_byte);
		}
	}

	TileOutput {
		rect,
		normals,
		occlusion,
		covered,
		covered_count,
		cage_misses,
		ao_sum,
		ao_min,
		ao_max,
	}
}

struct AssembledStats {
	covered: usize,
	cage_misses: usize,
	ao_sum: u64,
	ao_min: u8,
	ao_max: u8,
}

fn assemble_tiles(
	tiles: Vec<TileOutput>,
	width: usize,
	normals: &mut [[u8; 3]],
	occlusion: &mut [u8],
	covered: &mut [bool],
) -> AssembledStats {
	let mut stats = AssembledStats {
		covered: 0,
		cage_misses: 0,
		ao_sum: 0,
		ao_min: u8::MAX,
		ao_max: 0,
	};

	for tile in tiles {
		let [left, top, right, bottom] = tile.rect;
		let tile_w = right - left;

		for local_y in 0..(bottom - top) {
			let dst = (top + local_y) * width + left;
			let src = local_y * tile_w;
			normals[dst..dst + tile_w].copy_from_slice(&tile.normals[src..src + tile_w]);
			occlusion[dst..dst + tile_w].copy_from_slice(&tile.occlusion[src..src + tile_w]);
			covered[dst..dst + tile_w].copy_from_slice(&tile.covered[src..src + tile_w]);
		}

		stats.covered += tile.covered_count;
		stats.cage_misses += tile.cage_misses;
		stats.ao_sum += tile.ao_sum;
		stats.ao_min = stats.ao_min.min(tile.ao_min);
		stats.ao_max = stats.ao_max.max(tile.ao_max);
	}

	stats
}

fn summarize_ao(stats: &AssembledStats) -> AoStats {
	if stats.covered == 0 {
		return AoStats {
			mean: 0.,
			min: 0.,
			max: 0.,
		};
	}

	AoStats {
		mean: stats.ao_sum as f64 / (stats.covered as f64 * 255.),
		min: f64::from(stats.ao_min) / 255.,
		max: f64::from(stats.ao_max) / 255.,
	}
}

/// Runs tiled UV rasterization, cage normal projection, and AO tracing without edge padding.
pub fn raster_and_bake(
	tree: &BakeTree,
	low: &Mesh,
	config: BakeConfig,
	required_mask: Option<&[bool]>,
) -> Result<BakeOutput> {
	config.validate()?;
	let total = config.size[0] * config.size[1];

	if let Some(mask) = required_mask
		&& mask.len() != total
	{
		return Err(Failure::new(
			Code::InvalidInput,
			format!(
				"required mask length {} does not match {total} texels",
				mask.len()
			),
			"pass a required mask with `width * height` entries",
		));
	}

	let grid = raster::TileGrid::build(low, config.size);
	let sampler = AoSampler::new(config.ao_rays);
	let tile_count = grid.tile_count();

	#[cfg(feature = "host")]
	let tiles: Vec<TileOutput> = (0..tile_count)
		.into_par_iter()
		.map(|tile| bake_tile(tree, low, &grid, &sampler, config, tile))
		.collect();

	#[cfg(not(feature = "host"))]
	let tiles: Vec<TileOutput> = (0..tile_count)
		.map(|tile| bake_tile(tree, low, &grid, &sampler, config, tile))
		.collect();

	let mut normals = vec![raster::FLAT_NORMAL; total];
	let mut occlusion = vec![0_u8; total];
	let mut covered = vec![false; total];
	let stats = assemble_tiles(
		tiles,
		config.size[0],
		&mut normals,
		&mut occlusion,
		&mut covered,
	);

	let uncovered_required = required_mask.map_or(0, |mask| {
		mask.iter()
			.zip(&covered)
			.filter(|&(&req, &cov)| req && !cov)
			.count()
	});
	let counts = BakeCounts {
		high_triangles: tree.triangle_count(),
		low_triangles: low.faces.len(),
		total_texels: total,
		covered_texels: stats.covered,
		empty_texels: total - stats.covered,
		padded_texels: 0,
		cage_missed_texels: stats.cage_misses,
		uncovered_required_texels: uncovered_required,
		unmapped_texels: uncovered_required + stats.cage_misses,
		unmapped_faces: grid.degenerate_uv_faces + grid.out_of_bounds_uv_faces,
	};
	let normal_sha256 = digest::sha256(normals.as_flattened());
	let ao_sha256 = digest::sha256(&occlusion);

	Ok(BakeOutput {
		size: config.size,
		normals,
		ao: occlusion,
		covered,
		counts,
		ao_stats: summarize_ao(&stats),
		normal_sha256,
		ao_sha256,
	})
}

/// Applies exact `padding_px` UV island gutter dilatation to `output` and updates its digests.
pub fn apply_padding(output: &mut BakeOutput, padding_px: usize) {
	let padded = dilate::dilate(
		&mut output.normals,
		&mut output.ao,
		&output.covered,
		output.size,
		padding_px,
	);
	output.counts.padded_texels = padded;
	output.normal_sha256 = digest::sha256(output.normals.as_flattened());
	output.ao_sha256 = digest::sha256(&output.ao);
}

/// End-to-end high-to-low cage normal and cosine-weighted AO bake with gutter dilatation.
pub fn bake(high: &Mesh, low: &Mesh, config: BakeConfig) -> Result<BakeOutput> {
	bake_with_required(high, low, config, None)
}

/// End-to-end bake with an optional required-texel coverage mask.
pub fn bake_with_required(
	high: &Mesh,
	low: &Mesh,
	config: BakeConfig,
	required_mask: Option<&[bool]>,
) -> Result<BakeOutput> {
	config.validate()?;
	let tree = BakeTree::from_mesh(high);
	let mut output = raster_and_bake(&tree, low, config, required_mask)?;
	apply_padding(&mut output, config.padding_px);
	Ok(output)
}

#[derive(Default)]
struct ErrorAccumulator {
	sum_sq: f64,
	sum: f64,
	max_deg: f64,
	samples: usize,
}

impl ErrorAccumulator {
	fn push(&mut self, err_deg: f64) {
		self.sum_sq += err_deg * err_deg;
		self.sum += err_deg;
		self.max_deg = self.max_deg.max(err_deg);
		self.samples += 1;
	}
}

fn accumulate_tile_error(
	output: &BakeOutput,
	rect: [usize; 4],
	slots: &[Option<raster::TexelFrame>],
	reference: &impl Fn(usize, usize, Vec3) -> Option<Vec3>,
	acc: &mut ErrorAccumulator,
) {
	let [left, top, right, bottom] = rect;
	let tile_w = right - left;
	let width = output.size[0];

	for local_y in 0..(bottom - top) {
		let row = top + local_y;

		for local_x in 0..tile_w {
			let Some(frame) = slots[local_y * tile_w + local_x] else {
				continue;
			};
			let col = left + local_x;

			if let Some(expected) = reference(col, row, frame.pos) {
				let reconstructed =
					raster::reconstruct_world_normal(output.normals[row * width + col], &frame);
				acc.push(raster::angle_deg(reconstructed, expected));
			}
		}
	}
}

/// Evaluates world-space normal angular RMS, mean, and max error in degrees against a
/// reference analytic normal callback `(col, row, low_pos) -> Option<Vec3>`.
pub fn evaluate_normal_accuracy(
	output: &BakeOutput,
	low: &Mesh,
	reference: impl Fn(usize, usize, Vec3) -> Option<Vec3>,
) -> NormalAccuracy {
	let grid = raster::TileGrid::build(low, output.size);
	let mut acc = ErrorAccumulator::default();

	for tile in 0..grid.tile_count() {
		let rect = grid.tile_rect(tile);
		let mut slots = vec![None; (rect[2] - rect[0]) * (rect[3] - rect[1])];
		raster::rasterize_tile(low, &grid, tile, &mut slots);
		accumulate_tile_error(output, rect, &slots, &reference, &mut acc);
	}

	let rms_deg = if acc.samples > 0 {
		libm::sqrt(acc.sum_sq / acc.samples as f64)
	} else {
		0.
	};
	let mean_deg = if acc.samples > 0 {
		acc.sum / acc.samples as f64
	} else {
		0.
	};

	NormalAccuracy {
		samples: acc.samples,
		rms_deg,
		mean_deg,
		max_deg: acc.max_deg,
		within_gate: acc.samples > 0 && rms_deg <= MAX_NORMAL_RMS_DEG,
	}
}

/// Encodes baked normal (`BC5`) and AO (`BC7`) maps into GPU-ready KTX2 binaries using the
/// portable block encoder in [`crate::block`].
pub fn encode_ktx2(output: &BakeOutput) -> Result<(Vec<u8>, Vec<u8>)> {
	let [width, height] = output.size;

	if !width.is_power_of_two() || !height.is_power_of_two() || width < height {
		return Err(Failure::new(
			Code::LimitExceeded,
			format!(
				"KTX2 output requires power-of-two dimensions with width >= height, got {width}x{height}"
			),
			"use a square power-of-two `--size` such as 256, 512, or 1024",
		)
		.field("size"));
	}

	let ao_rgb: Vec<[u8; 3]> = output.ao.iter().map(|&val| [val, val, val]).collect();
	let map_err = |label: &str, err: anyhow::Error| {
		Failure::new(
			Code::CodecFailed,
			format!("failed to encode {label} KTX2: {err:#}"),
			"check that the bake dimensions are a power of two",
		)
	};
	let normal_ktx2 = Map::Normal
		.direct(&output.normals, output.size)
		.map_err(|err| map_err("normal BC5", err))?;
	let ao_ktx2 = Map::Visibility
		.direct(&ao_rgb, output.size)
		.map_err(|err| map_err("AO BC7", err))?;
	Ok((normal_ktx2, ao_ktx2))
}
