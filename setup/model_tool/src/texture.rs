//! Match `art/texture_mips.py`. Average in linear light or signed normal
//! space before quantising each mip. The blocks come from this tool's own encoder, or from
//! KTX-Software when a caller asks for that one.
use anyhow::Result;
#[cfg(feature = "host")]
use anyhow::{Context, ensure};
use glam::Vec3;
#[cfg(feature = "host")]
use leptoskit_3d::{Ktx2Format, Ktx2Image};
#[cfg(feature = "host")]
use rayon::prelude::*;
#[cfg(feature = "host")]
use std::{fs, path::Path, process::Command};

#[cfg(feature = "host")]
use crate::codec;
#[cfg(feature = "host")]
use crate::stone;
use crate::{
	block::{self, bc5, bc7},
	kernel::RAMP_WIDTH,
	ktx2,
};

// IEC sRGB transfer curve. Keep both directions together so each mip is
// averaged in linear light and only the stored bytes carry the transfer.
const SLOPE: f32 = 12.92;
const OFFSET: f32 = 0.055;
const GAMMA: f32 = 2.4;
/// The program of KTX-Software.
pub const ENCODER: &str = "ktx";
/// Pixels that one thread takes at a time when a level is rounded to bytes.
#[cfg(feature = "host")]
const SHARE: usize = 4096;
const ENCODED_KNEE: f32 = 0.04045;
const LINEAR_KNEE: f32 = 0.003_130_8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Map {
	Colour,
	Normal,
	Visibility,
}

/// One level of a texture, row by row from the top left.
pub struct Level {
	pub size: [usize; 2],
	pub pixels: Vec<[u8; 4]>,
}

pub const MAPS: [Map; 3] = [Map::Colour, Map::Normal, Map::Visibility];

fn from_srgb(value: f32) -> f32 {
	if value <= ENCODED_KNEE {
		value / SLOPE
	} else {
		libm::powf((value + OFFSET) / (1. + OFFSET), GAMMA)
	}
}

fn to_srgb(value: f32) -> f32 {
	if value <= LINEAR_KNEE {
		value * SLOPE
	} else {
		(1. + OFFSET) * libm::powf(value, 1. / GAMMA) - OFFSET
	}
}

impl Map {
	pub fn name(self) -> &'static str {
		match self {
			Self::Colour => "beach_stone_colour.ktx2",
			Self::Normal => "beach_stone_normal.ktx2",
			Self::Visibility => "prop_visibility.ktx2",
		}
	}

	#[cfg(feature = "host")]
	fn width(self) -> usize {
		if self == Self::Visibility {
			RAMP_WIDTH
		} else {
			stone::WIDTH
		}
	}

	fn decode(self, byte: u8) -> f32 {
		let value = f32::from(byte) / 255.;

		match self {
			Self::Colour => from_srgb(value),
			Self::Normal => 2. * value - 1.,
			Self::Visibility => value,
		}
	}

	fn encode(self, rgb: Vec3) -> [u8; 4] {
		let [r, g, b] = rgb.to_array().map(|x| {
			let channel = match self {
				Self::Colour => to_srgb(x),
				Self::Normal => x * 0.5 + 0.5,
				Self::Visibility => x,
			};

			(channel * 255.).round_ties_even() as u8
		});
		[r, g, b, 255]
	}

	/// Every level from `pixels` down to one pixel. Normals are made one long before each
	/// reduction because the preceding average shortens them, and stay in signed float space
	/// for the next. Any other map has its first level as it came: a byte that is decoded
	/// and encoded again is the same byte.
	pub fn levels(self, pixels: &[[u8; 3]], size: [usize; 2]) -> Vec<Level> {
		let decoded: [f32; 256] = std::array::from_fn(|byte| self.decode(byte as u8));
		let decode = |pixel: &[u8; 3]| Vec3::from_array(pixel.map(|b| decoded[usize::from(b)]));
		let mut data: Vec<_> = pixels.iter().map(decode).collect();
		let mut levels = vec![if self == Self::Normal {
			self.rounded(&mut data, size)
		} else {
			let pixels = pixels.iter().map(|&[r, g, b]| [r, g, b, 255]).collect();
			Level { size, pixels }
		}];

		while let Some(&Level { size, .. }) = levels.last().filter(|level| level.size[0] > 1) {
			data = halve(&data, size[0]);
			let size = size.map(|side| (side / 2).max(1));
			levels.push(self.rounded(&mut data, size));
		}

		levels
	}

	fn rounded(self, data: &mut [Vec3], size: [usize; 2]) -> Level {
		let encode = |pixel: &mut Vec3| {
			if self == Self::Normal {
				*pixel = pixel.normalize();
			}

			self.encode(*pixel)
		};
		#[cfg(feature = "host")]
		let pixels = data
			.par_iter_mut()
			.with_min_len(SHARE)
			.map(encode)
			.collect();
		#[cfg(not(feature = "host"))]
		let pixels = data.iter_mut().map(encode).collect();
		Level { size, pixels }
	}

	#[cfg(feature = "host")]
	fn write(self, dir: &Path, pixels: &[[u8; 3]]) -> Result<()> {
		let bytes = self.direct(pixels, [self.width(), stone::HEIGHT])?;
		fs::write(dir.join(self.name()), bytes)?;
		Ok(())
	}

	/// What the portable direct encoder writes in the KTX2 header.
	pub fn ktx2_format(self) -> ktx2::Format {
		match self {
			Self::Colour => ktx2::Format::Bc7RgbaUnormSrgb,
			Self::Normal => ktx2::Format::Bc5RgUnorm,
			Self::Visibility => ktx2::Format::Bc7RgbaUnorm,
		}
	}

	/// What the file holds for the graphics card.
	#[cfg(feature = "host")]
	pub fn format(self) -> Ktx2Format {
		self.ktx2_format().into_3d()
	}

	/// Encode `pixels` of the given width and height with this map's codec, in this process.
	pub fn direct(self, pixels: &[[u8; 3]], size: [usize; 2]) -> Result<Vec<u8>> {
		let encode = if self == Self::Normal {
			bc5::encode
		} else {
			bc7::encode
		};
		let levels = self.levels(pixels, size);
		let blocks: Vec<_> = levels
			.iter()
			.map(|level| block::level(&level.pixels, level.size, encode))
			.collect();
		let format = self.ktx2_format();
		let bytes = ktx2::write(format, size, &blocks);
		ktx2::check(&bytes, format, size)?;
		#[cfg(feature = "host")]
		self.check(&bytes, size)?;
		Ok(bytes)
	}

	/// What `ktx create` is told besides the size, the levels and the files. A texture's
	/// cache key holds these words, so a changed option can never be served old bytes.
	pub fn create_options(self) -> Vec<&'static str> {
		let format = if self == Self::Colour {
			"R8G8B8A8_SRGB"
		} else {
			"R8G8B8A8_UNORM"
		};
		let mut options = vec![
			"--format",
			format,
			"--encode",
			"uastc",
			"--threads",
			"1",
			"--uastc-quality",
			"1",
		];

		if self == Self::Normal {
			options.push("--normal-mode");
		}

		options
	}

	/// The block format `ktx transcode` writes. Part of the cache key, as above.
	pub fn target(self) -> &'static str {
		if self == Self::Normal { "bc5" } else { "bc7" }
	}

	/// The same from the `ktx` at `program`, which reads and writes files in `dir`.
	#[cfg(feature = "host")]
	pub fn with_program(
		self,
		program: &Path,
		dir: &Path,
		pixels: &[[u8; 3]],
		size: [usize; 2],
	) -> Result<Vec<u8>> {
		let mut files = Vec::new();

		for (index, level) in self.levels(pixels, size).iter().enumerate() {
			let file = dir.join(format!("{index}.raw"));
			fs::write(&file, level.pixels.as_flattened())?;
			files.push(file);
		}

		let [basis, target] = ["basis.ktx2", "target.ktx2"].map(|name| dir.join(name));
		let start = |command: &str| {
			let mut started = codec::start(program);
			started.arg(command);
			started
		};
		run(start("create")
			.args(["--raw", "--width", &size[0].to_string()])
			.args(["--height", &size[1].to_string()])
			.args(["--levels", &files.len().to_string()])
			.args(self.create_options())
			.args(files)
			.arg(&basis))?;
		run(start("transcode")
			.args(["--target", self.target()])
			.args([&basis, &target]))?;
		run(start("validate").arg(&target))?;
		let bytes = fs::read(target)?;
		self.check(&bytes, size)?;
		Ok(bytes)
	}

	#[cfg(feature = "host")]
	fn check(self, file: &[u8], [width, height]: [usize; 2]) -> Result<()> {
		let map = Ktx2Image::parse(file)?;
		ensure!(
			map.format == self.format()
				&& map.width as usize == width
				&& map.height as usize == height
				&& map.levels.len() == width.ilog2() as usize + 1,
			"the encoder wrote another texture than it was asked for"
		);
		Ok(())
	}
}

// What the encoder prints is captured. A caller's standard output carries one reply, and
// the encoder's own words belong in the failure that quotes them.
#[cfg(feature = "host")]
fn run(cmd: &mut Command) -> Result<()> {
	let output = cmd.output().context("run ktx from KTX-Software 4.4.2")?;
	let said = [&output.stderr, &output.stdout].map(|text| String::from_utf8_lossy(text));
	ensure!(
		output.status.success(),
		"ktx failed with {}: {}",
		output.status,
		said.join(" ").trim()
	);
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

/// The 256 by 256 linear visibility ramp indexed by UV1.
pub fn visibility_ramp() -> Vec<[u8; 3]> {
	(0..RAMP_WIDTH * RAMP_WIDTH)
		.map(|i| [(i % RAMP_WIDTH) as u8; 3])
		.collect()
}

#[cfg(feature = "host")]
pub fn write(dir: &Path, seed: u32) -> Result<()> {
	let [colour, normal] = stone::maps(seed);
	let ramp = visibility_ramp();
	Map::Colour.write(dir, &colour)?;
	Map::Normal.write(dir, &normal)?;
	Map::Visibility.write(dir, &ramp)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn checker_averages_in_linear_light() {
		let grey = halve(&[Vec3::ZERO, Vec3::ONE, Vec3::ONE, Vec3::ZERO], 2);
		assert_eq!(Map::Colour.encode(grey[0]), [188, 188, 188, 255]);
	}

	// What lets the first level of a colour or a data map skip the way there and back.
	#[test]
	fn a_byte_survives_linear_light() {
		for byte in 0..=u8::MAX {
			for map in [Map::Colour, Map::Visibility] {
				let back = map.encode(Vec3::splat(map.decode(byte)));
				assert_eq!(back, [byte, byte, byte, 255]);
			}
		}
	}
}
