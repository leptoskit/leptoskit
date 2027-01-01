//! Match `art/texture_mips.py`. Average in linear light or signed normal
//! space before quantising each mip. KTX-Software 4.4.2 handles the BC codecs
//! in-process through `libktx` when available, with CLI fallback.
use crate::{
	kernel::RAMP_WIDTH,
	slots::SlotPool,
	stone,
	util::{ContextExt, Result, StageDir, ensure, err},
};
use glam::Vec3;
use leptoskit_3d::{Ktx2Format, Ktx2Image};
use std::{
	fs,
	path::{Path, PathBuf},
	process::Command,
	sync::OnceLock,
	thread,
};

const SLOPE: f32 = 12.92;
const OFFSET: f32 = 0.055;
const GAMMA: f32 = 2.4;
const ENCODED_KNEE: f32 = 0.04045;
const LINEAR_KNEE: f32 = 0.003_130_8;
const SRGB_BUCKETS: usize = 4096;
const MAX_HELPER_SLOTS: usize = 7;
const NORMAL_WEIGHT_NUM: usize = 5;
const NORMAL_WEIGHT_DEN: usize = 8;

#[derive(Clone, Copy, PartialEq)]
pub enum Map {
	Colour,
	Normal,
	Visibility,
}

pub const MAPS: [Map; 3] = [Map::Colour, Map::Normal, Map::Visibility];

fn from_srgb_exact(value: f32) -> f32 {
	if value <= ENCODED_KNEE {
		value / SLOPE
	} else {
		libm::powf((value + OFFSET) / (1. + OFFSET), GAMMA)
	}
}

fn to_srgb_exact(value: f32) -> f32 {
	if value <= LINEAR_KNEE {
		value * SLOPE
	} else {
		(1. + OFFSET) * libm::powf(value, 1. / GAMMA) - OFFSET
	}
}

fn from_srgb_lut() -> &'static [f32; 256] {
	static LUT: OnceLock<[f32; 256]> = OnceLock::new();
	LUT.get_or_init(|| std::array::from_fn(|i| from_srgb_exact(i as f32 / 255.)))
}

fn bucket_srgb_entry(bucket: usize) -> u16 {
	let low = bucket as f32 / SRGB_BUCKETS as f32;
	let high = (bucket + 1) as f32 / SRGB_BUCKETS as f32;
	let quant_low = (to_srgb_exact(low) * 255.).round_ties_even() as u8;
	let quant_high = (to_srgb_exact(high) * 255.).round_ties_even() as u8;

	if quant_low == quant_high {
		u16::from(quant_low)
	} else {
		u16::MAX
	}
}

fn to_srgb_u8_lut() -> &'static [u16; SRGB_BUCKETS] {
	static LUT: OnceLock<[u16; SRGB_BUCKETS]> = OnceLock::new();
	LUT.get_or_init(|| std::array::from_fn(bucket_srgb_entry))
}

#[inline]
fn to_srgb_u8(linear: f32, lut: &[u16; SRGB_BUCKETS]) -> u8 {
	if (0.0..1.0).contains(&linear) {
		let idx = (linear * SRGB_BUCKETS as f32) as usize;
		let cached = lut[idx.min(SRGB_BUCKETS - 1)];

		if cached != u16::MAX {
			return cached as u8;
		}
	}

	(to_srgb_exact(linear) * 255.).round_ties_even() as u8
}

fn write_raw_mip_file(
	folder: &Path,
	lvl: usize,
	height: usize,
	bytes: &[u8],
	row_constant: bool,
) -> Result<PathBuf> {
	let file = folder.join(format!("{lvl}.raw"));

	if !row_constant {
		fs::write(&file, bytes)?;

		return Ok(file);
	}

	let mut full = Vec::with_capacity(bytes.len() * height);

	for _ in 0..height {
		full.extend_from_slice(bytes);
	}

	fs::write(&file, full)?;

	Ok(file)
}

impl Map {
	pub fn name(self) -> &'static str {
		match self {
			Self::Colour => "beach_stone_colour.ktx2",
			Self::Normal => "beach_stone_normal.ktx2",
			Self::Visibility => "prop_visibility.ktx2",
		}
	}

	fn width(self) -> usize {
		if self == Self::Visibility {
			RAMP_WIDTH
		} else {
			stone::WIDTH
		}
	}

	// Builds mip 0 directly from sRGB bytes and fuses mip 0 -> mip 1 downsampling.
	fn build_colour_mips(pixels: &[[u8; 3]]) -> Vec<(usize, usize, Vec<u8>)> {
		let from_lut = from_srgb_lut();
		let to_lut = to_srgb_u8_lut();
		let mut width = stone::WIDTH;
		let mut height = stone::HEIGHT;
		let mut mips = Vec::with_capacity(width.ilog2() as usize + 1);

		let mut base_rgba = Vec::with_capacity(pixels.len() * 4);

		for &[r, g, b] in pixels {
			base_rgba.extend_from_slice(&[r, g, b, 255]);
		}

		mips.push((width, height, base_rgba));

		let decode = |[r, g, b]: [u8; 3]| {
			Vec3::new(
				from_lut[usize::from(r)],
				from_lut[usize::from(g)],
				from_lut[usize::from(b)],
			)
		};

		let mut data = Vec::with_capacity(pixels.len() / 4);

		for rows in pixels.chunks_exact(width * 2) {
			let first = &rows[..width];
			let second = &rows[width..];

			for x in (0..width).step_by(2) {
				let sum = (decode(first[x]) + decode(second[x]))
					+ (decode(first[x + 1]) + decode(second[x + 1]));
				data.push(sum * 0.25);
			}
		}

		loop {
			width /= 2;
			height = (height / 2).max(1);
			let mut bytes = Vec::with_capacity(data.len() * 4);

			for pixel in &data {
				bytes.push(to_srgb_u8(pixel.x, to_lut));
				bytes.push(to_srgb_u8(pixel.y, to_lut));
				bytes.push(to_srgb_u8(pixel.z, to_lut));
				bytes.push(255);
			}

			mips.push((width, height, bytes));

			if width == 1 {
				break;
			}

			data = halve(&data, width);
		}

		mips
	}

	// Fuses mip 0 normalisation and mip 1 reduction to avoid a 1.57 MiB Vec<Vec3>.
	fn build_normal_mips(pixels: &[[u8; 3]]) -> Vec<(usize, usize, Vec<u8>)> {
		let mut width = stone::WIDTH;
		let mut height = stone::HEIGHT;
		let mut mips = Vec::with_capacity(width.ilog2() as usize + 1);

		let decode_norm = |[r, g, b]: [u8; 3]| {
			Vec3::new(
				2. * (f32::from(r) / 255.) - 1.,
				2. * (f32::from(g) / 255.) - 1.,
				2. * (f32::from(b) / 255.) - 1.,
			)
			.normalize()
		};
		let push_normal = |bytes: &mut Vec<u8>, normal: Vec3| {
			bytes.push(((normal.x * 0.5 + 0.5) * 255.).round_ties_even() as u8);
			bytes.push(((normal.y * 0.5 + 0.5) * 255.).round_ties_even() as u8);
			bytes.push(((normal.z * 0.5 + 0.5) * 255.).round_ties_even() as u8);
			bytes.push(255);
		};

		let mut base_rgba = Vec::with_capacity(pixels.len() * 4);
		let mut data = Vec::with_capacity(pixels.len() / 4);
		let mut row0_n = vec![Vec3::ZERO; width];

		for rows in pixels.chunks_exact(width * 2) {
			let first = &rows[..width];
			let second = &rows[width..];

			for (dst, &pixel) in row0_n.iter_mut().zip(first) {
				let normal = decode_norm(pixel);
				*dst = normal;
				push_normal(&mut base_rgba, normal);
			}

			for x in (0..width).step_by(2) {
				let n10 = decode_norm(second[x]);
				let n11 = decode_norm(second[x + 1]);
				push_normal(&mut base_rgba, n10);
				push_normal(&mut base_rgba, n11);
				data.push(((row0_n[x] + n10) + (row0_n[x + 1] + n11)) * 0.25);
			}
		}

		mips.push((width, height, base_rgba));

		loop {
			width /= 2;
			height = (height / 2).max(1);
			let mut bytes = Vec::with_capacity(data.len() * 4);

			for normal in &mut data {
				let unit = normal.normalize();
				*normal = unit;
				push_normal(&mut bytes, unit);
			}

			mips.push((width, height, bytes));

			if width == 1 {
				break;
			}

			data = halve(&data, width);
		}

		mips
	}

	// Visibility is a vertically constant linear ramp: reduce 1D rows only.
	fn build_visibility_row_mips() -> Vec<(usize, usize, Vec<u8>)> {
		let mut width = RAMP_WIDTH;
		let mut height = stone::HEIGHT;
		let mut row: Vec<f32> = (0..RAMP_WIDTH).map(|i| i as f32 / 255.).collect();
		let mut mips = Vec::with_capacity(width.ilog2() as usize + 1);

		loop {
			let mut row_bytes = Vec::with_capacity(width * 4);

			for &sample in &row {
				let channel = (sample * 255.).round_ties_even() as u8;
				row_bytes.extend_from_slice(&[channel, channel, channel, 255]);
			}

			mips.push((width, height, row_bytes));

			if width == 1 {
				break;
			}

			let mut next = Vec::with_capacity(width / 2);

			for pair in row.as_chunks::<2>().0 {
				next.push(((pair[0] + pair[0]) + (pair[1] + pair[1])) * 0.25);
			}

			row = next;
			width /= 2;
			height = (height / 2).max(1);
		}

		mips
	}

	#[cfg(all(unix, target_pointer_width = "64"))]
	fn write_libktx(
		self,
		api: &crate::libktx::LibKtx,
		dir: &Path,
		mips: &[(usize, usize, Vec<u8>)],
		row_constant: bool,
		threads: usize,
	) -> Result<()> {
		use crate::libktx::{
			EncodeSpec, KTX_TTF_BC5_RG, KTX_TTF_BC7_RGBA, MipPixels, VK_FORMAT_BC5_UNORM_BLOCK,
			VK_FORMAT_BC7_SRGB_BLOCK, VK_FORMAT_BC7_UNORM_BLOCK, VK_FORMAT_R8G8B8A8_SRGB,
			VK_FORMAT_R8G8B8A8_UNORM,
		};

		let (src_vk, dst_vk, target) = match self {
			Self::Colour => (
				VK_FORMAT_R8G8B8A8_SRGB,
				VK_FORMAT_BC7_SRGB_BLOCK,
				KTX_TTF_BC7_RGBA,
			),
			Self::Normal => (
				VK_FORMAT_R8G8B8A8_UNORM,
				VK_FORMAT_BC5_UNORM_BLOCK,
				KTX_TTF_BC5_RG,
			),
			Self::Visibility => (
				VK_FORMAT_R8G8B8A8_UNORM,
				VK_FORMAT_BC7_UNORM_BLOCK,
				KTX_TTF_BC7_RGBA,
			),
		};

		let spec = EncodeSpec {
			width: self.width() as u32,
			height: stone::HEIGHT as u32,
			levels: mips.len() as u32,
			src_vk_format: src_vk,
			dst_vk_format: dst_vk,
			transcode_target: target,
			normal_mode: self == Self::Normal,
			threads: threads.max(1) as u32,
		};
		let mip_refs: Vec<MipPixels<'_>> = mips
			.iter()
			.map(|&(width, height, ref bytes)| {
				if row_constant {
					return MipPixels::RowConstant {
						width,
						height,
						row_rgba: bytes,
					};
				}

				MipPixels::Full {
					width,
					height,
					rgba: bytes,
				}
			})
			.collect();
		let encoded = api.encode_mips(&spec, &mip_refs)?;
		self.check(&Ktx2Image::parse(&encoded)?)?;
		fs::write(dir.join(self.name()), &*encoded)?;

		Ok(())
	}

	// Fallback path using the external `ktx` CLI when `libktx` 4.4.2 cannot be loaded.
	fn write_cli(
		self,
		dir: &Path,
		mips: &[(usize, usize, Vec<u8>)],
		row_constant: bool,
		threads: usize,
	) -> Result<()> {
		let tmp = StageDir::new_in(dir)?;
		let folder = tmp.path();
		let mut files: Vec<PathBuf> = Vec::with_capacity(mips.len());

		for (lvl, &(_, height, ref bytes)) in mips.iter().enumerate() {
			files.push(write_raw_mip_file(
				folder,
				lvl,
				height,
				bytes,
				row_constant,
			)?);
		}

		let basis = folder.join("basis.ktx2");
		let target = dir.join(self.name());
		let mut create = Command::new("ktx");
		create.args([
			"create",
			"--raw",
			"--width",
			&self.width().to_string(),
			"--height",
			&stone::HEIGHT.to_string(),
			"--levels",
			&files.len().to_string(),
			"--format",
			if self == Self::Colour {
				"R8G8B8A8_SRGB"
			} else {
				"R8G8B8A8_UNORM"
			},
			"--encode",
			"uastc",
			"--threads",
			&threads.max(1).to_string(),
			"--uastc-quality",
			"1",
		]);

		if self == Self::Normal {
			create.arg("--normal-mode");
		}

		run(create.args(files).arg(&basis))?;
		let codec = if self == Self::Normal { "bc5" } else { "bc7" };
		run(Command::new("ktx")
			.args(["transcode", "--target", codec])
			.arg(basis)
			.arg(&target))?;
		run(Command::new("ktx").arg("validate").arg(&target))?;

		self.check(&Ktx2Image::parse(&fs::read(target)?)?)
	}

	fn write_mips(
		self,
		dir: &Path,
		mips: &[(usize, usize, Vec<u8>)],
		row_constant: bool,
		threads: usize,
	) -> Result<()> {
		#[cfg(all(unix, target_pointer_width = "64"))]
		if let Some(api) = crate::libktx::load() {
			return self.write_libktx(api, dir, mips, row_constant, threads);
		}

		self.write_cli(dir, mips, row_constant, threads)
	}

	fn check(self, map: &Ktx2Image) -> Result<()> {
		let format = match self {
			Self::Colour => Ktx2Format::Bc7RgbaUnormSrgb,
			Self::Normal => Ktx2Format::Bc5RgUnorm,
			Self::Visibility => Ktx2Format::Bc7RgbaUnorm,
		};

		ensure!(
			map.format == format
				&& map.width as usize == self.width()
				&& map.height as usize == stone::HEIGHT
				&& map.levels.len() == self.width().ilog2() as usize + 1,
			"invalid mip chain for {}",
			self.name()
		);

		Ok(())
	}
}

fn run(cmd: &mut Command) -> Result<()> {
	let status = cmd.status().context("run ktx from KTX-Software 4.4.2")?;
	ensure!(status.success(), "ktx failed with {status}");

	Ok(())
}

// The final 2 by 1 level has no second row, so reuse the first.
fn halve(data: &[Vec3], width: usize) -> Vec<Vec3> {
	let mut out = Vec::with_capacity(data.len() / 2);

	for rows in data.chunks(width * 2) {
		let first = &rows[..width];
		let second = rows
			.get(width..)
			.filter(|row| !row.is_empty())
			.unwrap_or(first);

		for x in (0..width).step_by(2) {
			out.push(((first[x] + second[x]) + (first[x + 1] + second[x + 1])) * 0.25);
		}
	}

	out
}

pub fn write_visibility(dir: &Path) -> Result<()> {
	let mips = Map::build_visibility_row_mips();

	Map::Visibility.write_mips(dir, &mips, true, 1)
}

pub struct PreparedStoneMaps {
	colour_mips: Vec<(usize, usize, Vec<u8>)>,
	normal_mips: Vec<(usize, usize, Vec<u8>)>,
}

pub fn prepare_stone_maps(colour: Vec<[u8; 3]>, normal: Vec<[u8; 3]>) -> PreparedStoneMaps {
	let colour_mips = Map::build_colour_mips(&colour);
	drop(colour);
	let normal_mips = Map::build_normal_mips(&normal);
	drop(normal);

	PreparedStoneMaps {
		colour_mips,
		normal_mips,
	}
}

pub fn write_stone_maps(
	dir: &Path,
	colour: Vec<[u8; 3]>,
	normal: Vec<[u8; 3]>,
	pool: &SlotPool,
) -> Result<()> {
	let helpers = pool.acquire_helpers(MAX_HELPER_SLOTS);
	let budget = helpers.total_threads();

	if budget <= 1 {
		drop(helpers);
		let cmips = Map::build_colour_mips(&colour);
		drop(colour);
		Map::Colour.write_mips(dir, &cmips, false, 1)?;
		drop(cmips);

		let normal_helpers = pool.acquire_helpers(MAX_HELPER_SLOTS);
		let nmips = Map::build_normal_mips(&normal);
		drop(normal);
		Map::Normal.write_mips(dir, &nmips, false, normal_helpers.total_threads())?;

		return Ok(());
	}

	let prepared = prepare_stone_maps(colour, normal);

	write_prepared_stone_maps(dir, prepared, budget)
}

pub fn write_prepared_stone_maps(
	dir: &Path,
	prepared: PreparedStoneMaps,
	budget: usize,
) -> Result<()> {
	let PreparedStoneMaps {
		colour_mips,
		normal_mips,
	} = prepared;

	if budget <= 1 {
		Map::Colour.write_mips(dir, &colour_mips, false, 1)?;
		drop(colour_mips);
		Map::Normal.write_mips(dir, &normal_mips, false, 1)?;

		return Ok(());
	}

	let normal_threads = (budget * NORMAL_WEIGHT_NUM)
		.div_ceil(NORMAL_WEIGHT_DEN)
		.clamp(1, budget - 1);
	let colour_threads = (budget - normal_threads).max(1);

	#[cfg(all(unix, target_pointer_width = "64"))]
	if let Some(api) = crate::libktx::load() {
		api.ensure_initialized()?;
	}

	thread::scope(|scope| {
		let normal_job =
			scope.spawn(move || Map::Normal.write_mips(dir, &normal_mips, false, normal_threads));
		let colour_res = Map::Colour.write_mips(dir, &colour_mips, false, colour_threads);
		drop(colour_mips);
		let normal_res = normal_job
			.join()
			.map_err(|_| err("normal texture thread panicked"))?;
		colour_res?;

		normal_res
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	const SRGB_CHECKER_BYTE: u8 = 188;
	const LUT_TEST_STEPS: u32 = 100_000;

	#[test]
	fn checker_averages_in_linear_light() {
		let grey = halve(&[Vec3::ZERO, Vec3::ONE, Vec3::ONE, Vec3::ZERO], 2);
		let lut = to_srgb_u8_lut();
		assert_eq!(to_srgb_u8(grey[0].x, lut), SRGB_CHECKER_BYTE);
	}

	#[test]
	fn srgb_mip0_round_trip_is_exact_for_all_bytes() {
		let from_lut = from_srgb_lut();

		for channel in 0..=255_u8 {
			let linear = from_lut[usize::from(channel)];
			let back = (to_srgb_exact(linear) * 255.).round_ties_even() as u8;
			assert_eq!(back, channel, "round-trip mismatch at {channel}");
		}
	}

	#[test]
	fn to_srgb_lut_matches_exact_across_domain() {
		let lut = to_srgb_u8_lut();

		for step in 0..=LUT_TEST_STEPS {
			let sample = step as f32 / LUT_TEST_STEPS as f32;
			let expected = (to_srgb_exact(sample) * 255.).round_ties_even() as u8;
			assert_eq!(to_srgb_u8(sample, lut), expected, "mismatch at {sample}");
		}
	}
}
