//! The KTX2 file around the blocks of a texture, as version 2.0 of its specification has it
//! and as `ktx validate` checks it. Nothing in it is compressed a second time, so a loader
//! takes each level as it stands.
//!
//! <https://registry.khronos.org/KTX/specs/2.0/ktxspec.v2.html>
use crate::block;
use anyhow::{Result, ensure};

/// KTX2 12-byte file identifier magic.
pub const MAGIC: [u8; 12] = [
	0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A,
];

/// GPU block formats written by the portable direct encoder, keyed by Vulkan `VkFormat`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
	Bc5RgUnorm = 141,
	Bc7RgbaUnorm = 145,
	Bc7RgbaUnormSrgb = 146,
}

impl Format {
	pub const fn vk_format(self) -> u32 {
		self as u32
	}

	#[cfg(feature = "host")]
	pub const fn into_3d(self) -> leptoskit_3d::Ktx2Format {
		match self {
			Self::Bc5RgUnorm => leptoskit_3d::Ktx2Format::Bc5RgUnorm,
			Self::Bc7RgbaUnorm => leptoskit_3d::Ktx2Format::Bc7RgbaUnorm,
			Self::Bc7RgbaUnormSrgb => leptoskit_3d::Ktx2Format::Bc7RgbaUnormSrgb,
		}
	}
}

/// Named in every file, so it changes only with the bytes that the encoder writes.
const WRITER: &[u8] = b"KTXwriter\0leptoskit_model_tool direct 1\0";
const HEADER_BYTES: usize = 80;
const LEVEL_BYTES: usize = 24;
/// A descriptor opens with its own length, then a block with a header of this many bytes.
const DESCRIPTOR_BYTES: usize = 4 + 24;
const SAMPLE_BYTES: usize = 16;
// Names of the Khronos Data Format Specification, 1.3.
const DESCRIPTOR_VERSION: u16 = 2;
const MODEL_BC5: u8 = 132;
const MODEL_BC7: u8 = 134;
const PRIMARIES_BT709: u8 = 1;
const TRANSFER_LINEAR: u8 = 1;
const TRANSFER_SRGB: u8 = 2;

/// How the blocks of a format are described: the colour model, the transfer curve and the
/// number of channels that a block holds one after another.
struct Description {
	model: u8,
	transfer: u8,
	samples: u8,
}

impl Description {
	fn of(format: Format) -> Self {
		let (model, samples) = match format {
			Format::Bc5RgUnorm => (MODEL_BC5, 2),
			Format::Bc7RgbaUnorm | Format::Bc7RgbaUnormSrgb => (MODEL_BC7, 1),
		};
		let transfer = if format == Format::Bc7RgbaUnormSrgb {
			TRANSFER_SRGB
		} else {
			TRANSFER_LINEAR
		};
		Self {
			model,
			transfer,
			samples,
		}
	}

	fn bytes(&self) -> Vec<u8> {
		let length = DESCRIPTOR_BYTES + usize::from(self.samples) * SAMPLE_BYTES;
		let side = block::SIDE as u8 - 1;
		let mut bytes = (length as u32).to_le_bytes().to_vec();
		// The vendor and the kind of this block, which are both Khronos's own 0.
		bytes.extend([0; 4]);
		bytes.extend(DESCRIPTOR_VERSION.to_le_bytes());
		bytes.extend((length as u16 - 4).to_le_bytes());
		bytes.extend([self.model, PRIMARIES_BT709, self.transfer, 0]);
		bytes.extend([side, side, 0, 0]);
		bytes.extend([block::BYTES as u8, 0, 0, 0, 0, 0, 0, 0]);
		let bits = (block::BYTES * 8) as u8 / self.samples;

		for channel in 0..self.samples {
			bytes.extend(u16::from(channel * bits).to_le_bytes());
			// Its length in bits less one, its channel, and its place in the block.
			bytes.extend([bits - 1, channel, 0, 0, 0, 0]);
			bytes.extend(0_u32.to_le_bytes());
			bytes.extend(u32::MAX.to_le_bytes());
		}

		bytes
	}
}

/// A file of `format` from the blocks of each level, the largest level first.
pub fn write(format: Format, [width, height]: [usize; 2], levels: &[Vec<u8>]) -> Vec<u8> {
	let description = Description::of(format).bytes();
	let described_at = HEADER_BYTES + levels.len() * LEVEL_BYTES;
	let named_at = described_at + description.len();
	let mut names = (WRITER.len() as u32).to_le_bytes().to_vec();
	names.extend(WRITER);
	names.resize(names.len().next_multiple_of(4), 0);
	let mut at = (named_at + names.len()).next_multiple_of(block::BYTES);
	// The smallest level comes first in the file, so that a reader can show something
	// early. The index still lists the largest first.
	let mut places = vec![0; levels.len()];

	for (place, level) in places.iter_mut().zip(levels).rev() {
		*place = at;
		at += level.len();
	}

	let mut bytes = Vec::with_capacity(at);
	bytes.extend(MAGIC);

	for number in [
		format.vk_format(),
		1, // the size of a number in the data, which is a byte
		width as u32,
		height as u32,
		0, // not a volume
		0, // not an array
		1, // one face, so not a cube
		levels.len() as u32,
		0, // not compressed again
		described_at as u32,
		description.len() as u32,
		named_at as u32,
		names.len() as u32,
	] {
		bytes.extend(number.to_le_bytes());
	}

	// Data that only a second compression would need.
	bytes.extend([0; 16]);

	for (&place, level) in places.iter().zip(levels) {
		for number in [place, level.len(), level.len()] {
			bytes.extend((number as u64).to_le_bytes());
		}
	}

	bytes.extend(description);
	bytes.extend(names);
	bytes.resize(bytes.len().next_multiple_of(block::BYTES), 0);

	for level in levels.iter().rev() {
		bytes.extend(level);
	}

	bytes
}

/// Validates a KTX2 header and mip level table without host dependencies.
pub fn check(file: &[u8], format: Format, [width, height]: [usize; 2]) -> Result<()> {
	let expected_levels = width.ilog2() as usize + 1;
	ensure!(
		file.len() >= HEADER_BYTES + expected_levels * LEVEL_BYTES && file.starts_with(&MAGIC),
		"invalid KTX2 header"
	);
	let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap_or([0; 4]));
	let long = |at: usize| u64::from_le_bytes(file[at..at + 8].try_into().unwrap_or([0; 8]));
	ensure!(
		word(12) == format.vk_format()
			&& word(20) as usize == width
			&& word(24) as usize == height
			&& word(40) as usize == expected_levels
			&& word(44) == 0,
		"the encoder wrote another texture than it was asked for"
	);

	for mip in 0..expected_levels {
		let entry = HEADER_BYTES + mip * LEVEL_BYTES;
		let offset = long(entry) as usize;
		let length = long(entry + 8) as usize;
		let mip_w = (width >> mip).max(1);
		let mip_h = (height >> mip).max(1);
		let expected = mip_w.div_ceil(block::SIDE) * mip_h.div_ceil(block::SIDE) * block::BYTES;
		ensure!(
			length == expected
				&& offset
					.checked_add(length)
					.is_some_and(|end| end <= file.len()),
			"invalid KTX2 mip level {mip}"
		);
	}

	Ok(())
}

#[cfg(all(test, feature = "host"))]
mod tests {
	use super::*;

	#[test]
	fn portable_format_codes_match_game_loader() {
		assert_eq!(MAGIC, leptoskit_3d::ktx2::KTX2_MAGIC);

		for format in [
			Format::Bc5RgUnorm,
			Format::Bc7RgbaUnorm,
			Format::Bc7RgbaUnormSrgb,
		] {
			assert_eq!(format.vk_format(), format.into_3d().vk_format());
		}
	}
}
