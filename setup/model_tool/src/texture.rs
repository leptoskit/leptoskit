//! Match `art/texture_mips.py`. Average in linear light or signed normal
//! space before quantising each mip. KTX-Software 4.4.2 handles the BC codecs
//! in-process through `libktx` when available, with CLI fallback.
use crate::{kernel::RAMP_WIDTH, slots::SlotPool, stone};
use anyhow::{Context, Result, anyhow, ensure};
use glam::Vec3;
use leptoskit_3d::{Ktx2Format, Ktx2Image};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
	fmt::Write as _,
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
const CLI_ENCODER_PROCESSES: usize = 3;
const KTX_CLI_VERSION: &str = "4.4.2";
const MIP_KERNEL_TAG: &str = "srgb-linear-signed-normal-v1";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Map {
	Colour,
	Normal,
	Visibility,
}

pub const MAPS: [Map; 3] = [Map::Colour, Map::Normal, Map::Visibility];

/// Identifies the active texture encoder and its settings so a content-addressed
/// store never mixes outputs from different codecs, versions, or encoding paths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EncoderIdentity {
	pub name: &'static str,
	pub version: &'static str,
	pub settings_digest: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
	let digest = Sha256::digest(bytes);
	let mut hex = String::with_capacity(digest.len() * 2);

	for byte in digest {
		let _ = write!(hex, "{byte:02x}");
	}

	hex
}

fn in_process_available() -> bool {
	#[cfg(all(unix, target_pointer_width = "64"))]
	{
		crate::libktx::is_available()
	}
	#[cfg(not(all(unix, target_pointer_width = "64")))]
	{
		false
	}
}

/// Returns the active texture encoder's name, version, and settings digest.
/// Inspects encoder availability without eagerly loading shared libraries.
pub fn encoder_identity() -> &'static EncoderIdentity {
	static IDENTITY: OnceLock<EncoderIdentity> = OnceLock::new();
	IDENTITY.get_or_init(|| {
		if in_process_available() {
			#[cfg(all(unix, target_pointer_width = "64"))]
			let descriptor = format!(
				"mode=in-process-dedup;version={};uastc_flags={:#x};compression_level=1;rdo=0;\
				 colour=BC7_SRGB;normal=BC5_RG+normal_mode;data=BC7_UNORM;writer={};mip={MIP_KERNEL_TAG}",
				crate::libktx::VERSION,
				crate::libktx::UASTC_FLAGS,
				crate::libktx::WRITER_TAG,
			);
			#[cfg(all(unix, target_pointer_width = "64"))]
			return EncoderIdentity {
				name: "libktx",
				version: crate::libktx::VERSION,
				settings_digest: sha256_hex(descriptor.as_bytes()),
			};
		}

		let descriptor = format!(
			"mode=ktx-cli;version={KTX_CLI_VERSION};uastc_quality=1;rdo=0;\
			 colour=BC7_SRGB;normal=BC5_RG+normal_mode;data=BC7_UNORM;mip={MIP_KERNEL_TAG}"
		);

		EncoderIdentity {
			name: "ktx-cli",
			version: KTX_CLI_VERSION,
			settings_digest: sha256_hex(descriptor.as_bytes()),
		}
	})
}

/// Initializes shared in-process codec tables before concurrent texture encoding.
pub fn ensure_encoder_initialized() -> Result<()> {
	#[cfg(all(unix, target_pointer_width = "64"))]
	if let Some(api) = crate::libktx::load() {
		api.ensure_initialized()?;
	}

	Ok(())
}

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

#[inline]
fn decode_normal([r, g, b]: [u8; 3]) -> Vec3 {
	Vec3::new(
		2. * (f32::from(r) / 255.) - 1.,
		2. * (f32::from(g) / 255.) - 1.,
		2. * (f32::from(b) / 255.) - 1.,
	)
	.normalize()
}

#[inline]
fn push_normal_rgba(bytes: &mut Vec<u8>, normal: Vec3) {
	bytes.push(((normal.x * 0.5 + 0.5) * 255.).round_ties_even() as u8);
	bytes.push(((normal.y * 0.5 + 0.5) * 255.).round_ties_even() as u8);
	bytes.push(((normal.z * 0.5 + 0.5) * 255.).round_ties_even() as u8);
	bytes.push(255);
}

#[inline]
fn push_linear_rgba(bytes: &mut Vec<u8>, rgb: Vec3) {
	bytes.push((rgb.x * 255.).round_ties_even() as u8);
	bytes.push((rgb.y * 255.).round_ties_even() as u8);
	bytes.push((rgb.z * 255.).round_ties_even() as u8);
	bytes.push(255);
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

fn rgba_base_from_rgb(pixels: &[[u8; 3]]) -> Vec<u8> {
	let mut rgba = Vec::with_capacity(pixels.len() * 4);

	for &[r, g, b] in pixels {
		rgba.extend_from_slice(&[r, g, b, 255]);
	}

	rgba
}

// Fuses mip 0 decoding and mip 1 downsampling for any power-of-two size (width >= height).
fn fuse_mip1(pixels: &[[u8; 3]], width: usize, decode: impl Fn([u8; 3]) -> Vec3) -> Vec<Vec3> {
	let mut data = Vec::with_capacity(pixels.len().div_ceil(4));

	for rows in pixels.chunks(width * 2) {
		let first = &rows[..width];
		let second = rows
			.get(width..)
			.filter(|row| !row.is_empty())
			.unwrap_or(first);

		for x in (0..width).step_by(2) {
			let sum = (decode(first[x]) + decode(second[x]))
				+ (decode(first[x + 1]) + decode(second[x + 1]));
			data.push(sum * 0.25);
		}
	}

	data
}

impl Map {
	pub fn name(self) -> &'static str {
		match self {
			Self::Colour => "beach_stone_colour.ktx2",
			Self::Normal => "beach_stone_normal.ktx2",
			Self::Visibility => "prop_visibility.ktx2",
		}
	}

	// Builds mip 0 directly from sRGB bytes and fuses mip 0 -> mip 1 downsampling.
	fn build_colour_mips(
		pixels: &[[u8; 3]],
		[mut width, mut height]: [usize; 2],
	) -> Vec<(usize, usize, Vec<u8>)> {
		let from_lut = from_srgb_lut();
		let to_lut = to_srgb_u8_lut();
		let mut mips = Vec::with_capacity(width.ilog2() as usize + 1);
		mips.push((width, height, rgba_base_from_rgb(pixels)));

		if width == 1 {
			return mips;
		}

		let mut data = fuse_mip1(pixels, width, |[r, g, b]| {
			Vec3::new(
				from_lut[usize::from(r)],
				from_lut[usize::from(g)],
				from_lut[usize::from(b)],
			)
		});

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

	// Fuses mip 0 normalisation and mip 1 reduction without allocating a full-size Vec<Vec3>.
	fn build_normal_mips(
		pixels: &[[u8; 3]],
		[mut width, mut height]: [usize; 2],
	) -> Vec<(usize, usize, Vec<u8>)> {
		let mut mips = Vec::with_capacity(width.ilog2() as usize + 1);
		let mut base_rgba = Vec::with_capacity(pixels.len() * 4);

		if width == 1 {
			for &pixel in pixels {
				push_normal_rgba(&mut base_rgba, decode_normal(pixel));
			}

			mips.push((width, height, base_rgba));

			return mips;
		}

		let mut data = Vec::with_capacity(pixels.len().div_ceil(4));
		let mut row0_n = vec![Vec3::ZERO; width];

		for rows in pixels.chunks(width * 2) {
			let first = &rows[..width];

			for (dst, &pixel) in row0_n.iter_mut().zip(first) {
				let normal = decode_normal(pixel);
				*dst = normal;
				push_normal_rgba(&mut base_rgba, normal);
			}

			if let Some(second) = rows.get(width..).filter(|row| !row.is_empty()) {
				for x in (0..width).step_by(2) {
					let n10 = decode_normal(second[x]);
					let n11 = decode_normal(second[x + 1]);
					push_normal_rgba(&mut base_rgba, n10);
					push_normal_rgba(&mut base_rgba, n11);
					data.push(((row0_n[x] + n10) + (row0_n[x + 1] + n11)) * 0.25);
				}
			} else {
				for x in (0..width).step_by(2) {
					let n00 = row0_n[x];
					let n01 = row0_n[x + 1];
					data.push(((n00 + n00) + (n01 + n01)) * 0.25);
				}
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
				push_normal_rgba(&mut bytes, unit);
			}

			mips.push((width, height, bytes));

			if width == 1 {
				break;
			}

			data = halve(&data, width);
		}

		mips
	}

	// Builds linear RGBA mips for arbitrary power-of-two data textures.
	fn build_linear_mips(
		pixels: &[[u8; 3]],
		[mut width, mut height]: [usize; 2],
	) -> Vec<(usize, usize, Vec<u8>)> {
		let mut mips = Vec::with_capacity(width.ilog2() as usize + 1);
		mips.push((width, height, rgba_base_from_rgb(pixels)));

		if width == 1 {
			return mips;
		}

		let mut data = fuse_mip1(pixels, width, |[r, g, b]| {
			Vec3::new(
				f32::from(r) / 255.,
				f32::from(g) / 255.,
				f32::from(b) / 255.,
			)
		});

		loop {
			width /= 2;
			height = (height / 2).max(1);
			let mut bytes = Vec::with_capacity(data.len() * 4);

			for &pixel in &data {
				push_linear_rgba(&mut bytes, pixel);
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
	fn build_visibility_row_mips(
		[mut width, mut height]: [usize; 2],
	) -> Vec<(usize, usize, Vec<u8>)> {
		let mut row: Vec<f32> = (0..width).map(|i| f32::from(i as u8) / 255.).collect();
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

	fn build_mips(self, size: [usize; 2], pixels: &[[u8; 3]]) -> Vec<(usize, usize, Vec<u8>)> {
		match self {
			Self::Colour => Self::build_colour_mips(pixels, size),
			Self::Normal => Self::build_normal_mips(pixels, size),
			Self::Visibility => Self::build_linear_mips(pixels, size),
		}
	}

	#[cfg(all(unix, target_pointer_width = "64"))]
	fn encode_libktx(
		self,
		api: &crate::libktx::LibKtx,
		chain: &MipChain<'_>,
	) -> Result<crate::libktx::OwnedCBytes> {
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

		let [width, height] = chain.size;
		let spec = EncodeSpec {
			width: width as u32,
			height: height as u32,
			levels: chain.mips.len() as u32,
			src_vk_format: src_vk,
			dst_vk_format: dst_vk,
			transcode_target: target,
			normal_mode: self == Self::Normal,
			threads: chain.threads.max(1) as u32,
		};
		let mip_refs: Vec<MipPixels<'_>> = chain
			.mips
			.iter()
			.map(|&(mip_w, mip_h, ref bytes)| {
				if chain.row_constant {
					return MipPixels::RowConstant {
						width: mip_w,
						height: mip_h,
						row_rgba: bytes,
					};
				}

				MipPixels::Full {
					width: mip_w,
					height: mip_h,
					rgba: bytes,
				}
			})
			.collect();
		let encoded = api.encode_mips(&spec, &mip_refs)?;
		self.check(&Ktx2Image::parse(&encoded)?, chain.name, chain.size)?;

		Ok(encoded)
	}

	// Fallback path using the external `ktx` CLI when `libktx` 4.4.2 cannot be loaded.
	fn encode_cli_to(
		self,
		scratch_parent: &Path,
		target: &Path,
		chain: &MipChain<'_>,
	) -> Result<Vec<u8>> {
		let [width, height] = chain.size;
		let tmp = tempfile::tempdir_in(scratch_parent)?;
		let folder = tmp.path();
		let mut files: Vec<PathBuf> = Vec::with_capacity(chain.mips.len());

		for (lvl, &(_, mip_h, ref bytes)) in chain.mips.iter().enumerate() {
			files.push(write_raw_mip_file(
				folder,
				lvl,
				mip_h,
				bytes,
				chain.row_constant,
			)?);
		}

		let basis = folder.join("basis.ktx2");
		let mut create = Command::new("ktx");
		create.args([
			"create",
			"--raw",
			"--width",
			&width.to_string(),
			"--height",
			&height.to_string(),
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
			&chain.threads.max(1).to_string(),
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
			.arg(target))?;
		run(Command::new("ktx").arg("validate").arg(target))?;

		let bytes = fs::read(target)?;
		self.check(&Ktx2Image::parse(&bytes)?, chain.name, chain.size)?;

		Ok(bytes)
	}

	fn encode_mips_bytes(
		self,
		scratch_parent: &Path,
		chain: &MipChain<'_>,
	) -> Result<(Vec<u8>, usize)> {
		#[cfg(all(unix, target_pointer_width = "64"))]
		if let Some(api) = crate::libktx::load() {
			let encoded = self.encode_libktx(api, chain)?;

			return Ok((encoded.to_vec(), 0));
		}

		let tmp = tempfile::tempdir_in(scratch_parent)?;
		let target = tmp.path().join(chain.name);
		let bytes = self.encode_cli_to(tmp.path(), &target, chain)?;

		Ok((bytes, CLI_ENCODER_PROCESSES))
	}

	fn write_mips_as(self, dir: &Path, chain: &MipChain<'_>) -> Result<usize> {
		#[cfg(all(unix, target_pointer_width = "64"))]
		if let Some(api) = crate::libktx::load() {
			let encoded = self.encode_libktx(api, chain)?;
			fs::write(dir.join(chain.name), &*encoded)?;

			return Ok(0);
		}

		let target = dir.join(chain.name);
		let _ = self.encode_cli_to(dir, &target, chain)?;

		Ok(CLI_ENCODER_PROCESSES)
	}

	/// Encodes `pixels` of any power-of-two `size` (`width >= height`) into validated
	/// KTX2 bytes, returning `(bytes, spawned_encoder_processes)`.
	pub fn encode_bytes(
		self,
		name: &str,
		size: [usize; 2],
		pixels: &[[u8; 3]],
		scratch_parent: &Path,
		threads: usize,
	) -> Result<(Vec<u8>, usize)> {
		let mips = self.build_mips(size, pixels);
		let chain = MipChain {
			name,
			size,
			mips: &mips,
			row_constant: false,
			threads,
		};

		self.encode_mips_bytes(scratch_parent, &chain)
	}

	fn check(self, map: &Ktx2Image, name: &str, [width, height]: [usize; 2]) -> Result<()> {
		let format = match self {
			Self::Colour => Ktx2Format::Bc7RgbaUnormSrgb,
			Self::Normal => Ktx2Format::Bc5RgUnorm,
			Self::Visibility => Ktx2Format::Bc7RgbaUnorm,
		};

		ensure!(
			map.format == format
				&& map.width as usize == width
				&& map.height as usize == height
				&& map.levels.len() == width.ilog2() as usize + 1,
			"invalid mip chain for {name}"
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

struct MipChain<'a> {
	name: &'a str,
	size: [usize; 2],
	mips: &'a [(usize, usize, Vec<u8>)],
	row_constant: bool,
	threads: usize,
}

/// Encodes the built-in 1D visibility ramp into validated KTX2 bytes, returning
/// `(bytes, spawned_encoder_processes)`.
pub fn encode_visibility_ramp_bytes(
	name: &str,
	size: [usize; 2],
	scratch_parent: &Path,
	threads: usize,
) -> Result<(Vec<u8>, usize)> {
	let mips = Map::build_visibility_row_mips(size);
	let chain = MipChain {
		name,
		size,
		mips: &mips,
		row_constant: true,
		threads,
	};

	Map::Visibility.encode_mips_bytes(scratch_parent, &chain)
}

pub fn write_visibility(dir: &Path) -> Result<()> {
	let size = [RAMP_WIDTH, stone::HEIGHT];
	let mips = Map::build_visibility_row_mips(size);
	let chain = MipChain {
		name: Map::Visibility.name(),
		size,
		mips: &mips,
		row_constant: true,
		threads: 1,
	};
	let _ = Map::Visibility.write_mips_as(dir, &chain)?;

	Ok(())
}

pub struct PreparedStoneMaps {
	colour_mips: Vec<(usize, usize, Vec<u8>)>,
	normal_mips: Vec<(usize, usize, Vec<u8>)>,
}

pub fn prepare_stone_maps(colour: Vec<[u8; 3]>, normal: Vec<[u8; 3]>) -> PreparedStoneMaps {
	let size = [stone::WIDTH, stone::HEIGHT];
	let colour_mips = Map::build_colour_mips(&colour, size);
	drop(colour);
	let normal_mips = Map::build_normal_mips(&normal, size);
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
	let size = [stone::WIDTH, stone::HEIGHT];

	if budget <= 1 {
		drop(helpers);
		let cmips = Map::build_colour_mips(&colour, size);
		drop(colour);
		let colour_chain = MipChain {
			name: Map::Colour.name(),
			size,
			mips: &cmips,
			row_constant: false,
			threads: 1,
		};
		let _ = Map::Colour.write_mips_as(dir, &colour_chain)?;
		drop(cmips);

		let normal_helpers = pool.acquire_helpers(MAX_HELPER_SLOTS);
		let nmips = Map::build_normal_mips(&normal, size);
		drop(normal);
		let normal_chain = MipChain {
			name: Map::Normal.name(),
			size,
			mips: &nmips,
			row_constant: false,
			threads: normal_helpers.total_threads(),
		};
		let _ = Map::Normal.write_mips_as(dir, &normal_chain)?;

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
	let size = [stone::WIDTH, stone::HEIGHT];
	let PreparedStoneMaps {
		colour_mips,
		normal_mips,
	} = prepared;

	if budget <= 1 {
		let colour_chain = MipChain {
			name: Map::Colour.name(),
			size,
			mips: &colour_mips,
			row_constant: false,
			threads: 1,
		};
		let _ = Map::Colour.write_mips_as(dir, &colour_chain)?;
		drop(colour_mips);

		let normal_chain = MipChain {
			name: Map::Normal.name(),
			size,
			mips: &normal_mips,
			row_constant: false,
			threads: 1,
		};
		let _ = Map::Normal.write_mips_as(dir, &normal_chain)?;

		return Ok(());
	}

	let normal_threads = (budget * NORMAL_WEIGHT_NUM)
		.div_ceil(NORMAL_WEIGHT_DEN)
		.clamp(1, budget - 1);
	let colour_threads = (budget - normal_threads).max(1);

	ensure_encoder_initialized()?;

	thread::scope(|scope| {
		let normal_job = scope.spawn(move || {
			let chain = MipChain {
				name: Map::Normal.name(),
				size,
				mips: &normal_mips,
				row_constant: false,
				threads: normal_threads,
			};

			Map::Normal.write_mips_as(dir, &chain)
		});
		let colour_chain = MipChain {
			name: Map::Colour.name(),
			size,
			mips: &colour_mips,
			row_constant: false,
			threads: colour_threads,
		};
		let colour_res = Map::Colour.write_mips_as(dir, &colour_chain);
		drop(colour_mips);

		let normal_res = normal_job
			.join()
			.map_err(|_| anyhow!("normal texture thread panicked"))?;
		let _ = colour_res?;
		let _ = normal_res?;

		Ok(())
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	const SRGB_CHECKER_BYTE: u8 = 188;
	const LUT_TEST_STEPS: u32 = 100_000;
	const SHA256_HEX_LEN: usize = 64;
	const TEST_MOD: usize = 256;
	const TEST_SIZES: [[usize; 2]; 6] = [[1, 1], [2, 1], [4, 1], [4, 2], [8, 8], [16, 4]];

	fn decode_reference(map: Map, rgb: [u8; 3]) -> Vec3 {
		Vec3::from_array(rgb.map(|byte| {
			let unit = f32::from(byte) / 255.;

			match map {
				Map::Colour => from_srgb_exact(unit),
				Map::Normal => 2. * unit - 1.,
				Map::Visibility => unit,
			}
		}))
	}

	fn encode_reference(map: Map, rgb: Vec3) -> [u8; 4] {
		let [red, green, blue] = rgb.to_array().map(|value| {
			let channel = match map {
				Map::Colour => to_srgb_exact(value),
				Map::Normal => value * 0.5 + 0.5,
				Map::Visibility => value,
			};

			(channel * 255.).round_ties_even() as u8
		});

		[red, green, blue, 255]
	}

	/// Scalar reference mip builder mirroring the original `Map::mips` loop.
	fn reference_mips(
		map: Map,
		[mut width, mut height]: [usize; 2],
		pixels: &[[u8; 3]],
	) -> Vec<(usize, usize, Vec<u8>)> {
		let mut data: Vec<Vec3> = pixels
			.iter()
			.map(|&rgb| decode_reference(map, rgb))
			.collect();
		let mut out = Vec::new();

		loop {
			if map == Map::Normal {
				for normal in &mut data {
					*normal = normal.normalize();
				}
			}

			let bytes: Vec<u8> = data
				.iter()
				.flat_map(|&pixel| encode_reference(map, pixel))
				.collect();
			out.push((width, height, bytes));

			if width == 1 {
				break;
			}

			data = halve(&data, width);
			width /= 2;
			height = (height / 2).max(1);
		}

		out
	}

	fn synthetic_pixels(width: usize, height: usize) -> Vec<[u8; 3]> {
		(0..width * height)
			.map(|idx| {
				[
					((idx.wrapping_mul(37).wrapping_add(11)) % TEST_MOD) as u8,
					((idx.wrapping_mul(73).wrapping_add(53)) % TEST_MOD) as u8,
					((idx.wrapping_mul(19).wrapping_add(201)) % TEST_MOD) as u8,
				]
			})
			.collect()
	}

	#[test]
	fn checker_averages_in_linear_light() {
		let grey = halve(&[Vec3::ZERO, Vec3::ONE, Vec3::ONE, Vec3::ZERO], 2);
		let lut = to_srgb_u8_lut();
		assert_eq!(to_srgb_u8(grey[0].x, lut), SRGB_CHECKER_BYTE);
	}

	#[test]
	fn srgb_and_linear_mip0_round_trips_are_exact() {
		let from_lut = from_srgb_lut();

		for channel in 0..=255_u8 {
			let linear = from_lut[usize::from(channel)];
			let back_srgb = (to_srgb_exact(linear) * 255.).round_ties_even() as u8;
			let back_lin = ((f32::from(channel) / 255.) * 255.).round_ties_even() as u8;
			assert_eq!(back_srgb, channel, "srgb mismatch at {channel}");
			assert_eq!(back_lin, channel, "linear mismatch at {channel}");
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

	#[test]
	fn general_size_mips_match_reference() {
		for size @ [width, height] in TEST_SIZES {
			let pixels = synthetic_pixels(width, height);

			for map in MAPS {
				assert_eq!(
					map.build_mips(size, &pixels),
					reference_mips(map, size, &pixels),
					"mismatch on size {size:?}"
				);
			}
		}
	}

	#[test]
	fn encoder_identity_is_populated_and_stable() {
		let first = encoder_identity();
		let second = encoder_identity();
		assert_eq!(first, second);
		assert!(!first.name.is_empty());
		assert!(!first.version.is_empty());
		assert_eq!(first.settings_digest.len(), SHA256_HEX_LEN);
	}

	#[cfg(all(unix, target_pointer_width = "64"))]
	#[test]
	#[ignore = "requires KTX-Software 4.4.2 on PATH"]
	fn libktx_matches_cli_on_general_sizes() -> Result<()> {
		let api = crate::libktx::load().context("libktx 4.4.2 not found beside ktx")?;
		let tmp = tempfile::tempdir()?;

		for size @ [width, height] in [[4, 2], [16, 8]] {
			let pixels = synthetic_pixels(width, height);

			for map in MAPS {
				let name = format!("test_{width}x{height}.ktx2");
				let mips = map.build_mips(size, &pixels);
				let chain = MipChain {
					name: &name,
					size,
					mips: &mips,
					row_constant: false,
					threads: 1,
				};
				let fast = map.encode_libktx(api, &chain)?;
				let target = tmp.path().join(format!("cli_{name}"));
				let cli = map.encode_cli_to(tmp.path(), &target, &chain)?;
				assert_eq!(&*fast, cli.as_slice(), "mismatch on {size:?}");
			}
		}

		Ok(())
	}
}
