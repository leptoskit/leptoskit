//! Match `art/texture_mips.py`. Average in linear light or signed normal
//! space before quantising each mip. KTX-Software handles the BC codecs.
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use leptoskit_3d::{Ktx2Format, Ktx2Image};
use std::{
	fs,
	path::{Path, PathBuf},
	process::Command,
};

use crate::{kernel::RAMP_WIDTH, stone};

// IEC sRGB transfer curve. Keep both directions together so each mip is
// averaged in linear light and only the stored bytes carry the transfer.
const SLOPE: f32 = 12.92;
const OFFSET: f32 = 0.055;
const GAMMA: f32 = 2.4;
/// The program the fixed commands start. Recipes start the one they pinned by digest.
pub const ENCODER: &str = "ktx";
const ENCODED_KNEE: f32 = 0.04045;
const LINEAR_KNEE: f32 = 0.003_130_8;

#[derive(Clone, Copy, PartialEq)]
pub enum Map {
	Colour,
	Normal,
	Visibility,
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

	fn width(self) -> usize {
		if self == Self::Visibility {
			RAMP_WIDTH
		} else {
			stone::WIDTH
		}
	}

	fn decode(self, rgb: [u8; 3]) -> Vec3 {
		Vec3::from_array(rgb.map(|c| {
			let x = f32::from(c) / 255.;
			match self {
				Self::Colour => from_srgb(x),
				Self::Normal => 2. * x - 1.,
				Self::Visibility => x,
			}
		}))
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

	// Normalise before each reduction because the preceding average shortens
	// the vector. Keep it in signed float space for the next reduction.
	pub fn mips(self, folder: &Path, pixels: &[[u8; 3]], mut width: usize) -> Result<Vec<PathBuf>> {
		let mut data: Vec<_> = pixels.iter().map(|&pixel| self.decode(pixel)).collect();
		let mut files = Vec::new();

		loop {
			if self == Self::Normal {
				for normal in &mut data {
					*normal = normal.normalize();
				}
			}

			let bytes: Vec<_> = data.iter().flat_map(|&p| self.encode(p)).collect();
			let file = folder.join(format!("{}.raw", files.len()));
			fs::write(&file, bytes)?;
			files.push(file);

			if width == 1 {
				break;
			}

			data = halve(&data, width);
			width /= 2;
		}

		Ok(files)
	}

	fn write(self, dir: &Path, pixels: &[[u8; 3]]) -> Result<()> {
		self.write_as(
			Path::new(ENCODER),
			dir,
			self.name(),
			[self.width(), stone::HEIGHT],
			pixels,
		)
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

	/// Encode `pixels` of the given width and height as `dir/name` with this map's codec,
	/// run by the program at `encoder`.
	pub fn write_as(
		self,
		encoder: &Path,
		dir: &Path,
		name: &str,
		[width, height]: [usize; 2],
		pixels: &[[u8; 3]],
	) -> Result<()> {
		let tmp = tempfile::tempdir_in(dir)?;
		let folder = tmp.path();
		let files = self.mips(folder, pixels, width)?;
		let basis = folder.join("basis.ktx2");
		let target = dir.join(name);
		let mut create = Command::new(encoder);
		create.args([
			"create",
			"--raw",
			"--width",
			&width.to_string(),
			"--height",
			&height.to_string(),
			"--levels",
			&files.len().to_string(),
		]);
		create.args(self.create_options());
		run(create.args(files).arg(&basis))?;
		run(Command::new(encoder)
			.args(["transcode", "--target", self.target()])
			.arg(basis)
			.arg(&target))?;
		run(Command::new(encoder).arg("validate").arg(&target))?;
		self.check(
			&Ktx2Image::parse(&fs::read(target)?)?,
			name,
			[width, height],
		)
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

// What the encoder prints is captured. A caller's standard output carries one reply, and
// the encoder's own words belong in the failure that quotes them.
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

pub fn write(dir: &Path, seed: u32) -> Result<()> {
	let [colour, normal] = stone::maps(seed);
	let ramp: Vec<_> = (0..stone::HEIGHT * RAMP_WIDTH)
		.map(|i| [i as u8; 3])
		.collect();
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
}
