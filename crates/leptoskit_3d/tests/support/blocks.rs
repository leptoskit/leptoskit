//! Encodes small textures into the GPU's compressed blocks, so that tests
//! need no texture files.

#![allow(dead_code)]

use leptoskit_3d::Ktx2Format;
use leptoskit_3d::Ktx2Image;

/// A picture of `width × height` texels, given by its colour at each.
#[derive(Clone)]
pub struct Picture {
	pub width: u32,
	pub height: u32,
	pub texels: Vec<[u8; 4]>,
}

impl Picture {
	pub fn new(width: u32, height: u32, color: impl Fn(u32, u32) -> [u8; 4]) -> Self {
		let places = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
		Self {
			width,
			height,
			texels: places.map(|(x, y)| color(x, y)).collect(),
		}
	}

	pub fn png(&self) -> Vec<u8> {
		super::fixture::png_rgba(self.width, self.height, self.texels.as_flattened())
	}

	/// The furthest red or green is from the same in `other`.
	pub fn furthest(&self, other: &Self) -> u8 {
		let pairs = self.texels.iter().zip(&other.texels);
		pairs
			.map(|(a, b)| a[0].abs_diff(b[0]).max(a[1].abs_diff(b[1])))
			.max()
			.unwrap()
	}

	/// The sixteen texels of each block, row by row.
	fn blocks(&self) -> impl Iterator<Item = [[u8; 4]; 16]> {
		let (across, down) = (self.width.div_ceil(4), self.height.div_ceil(4));
		(0..across * down).map(move |block| {
			std::array::from_fn(|place| {
				let x = (block % across * 4 + place as u32 % 4).min(self.width - 1);
				let y = (block / across * 4 + place as u32 / 4).min(self.height - 1);
				self.texels[(y * self.width + x) as usize]
			})
		})
	}
}

/// A KTX2 file of `levels`, the largest first, in `format`: 8-bit RGBA, BC7,
/// or BC5.
///
/// A BC7 block may hold two colours, exact when all their channels are odd.
pub fn ktx2(levels: &[Picture], format: Ktx2Format) -> Vec<u8> {
	let payloads: Vec<Vec<u8>> = levels
		.iter()
		.map(|level| match format {
			Ktx2Format::Bc7RgbaUnorm | Ktx2Format::Bc7RgbaUnormSrgb => {
				level.blocks().flat_map(|block| bc7(&block)).collect()
			}
			Ktx2Format::Bc5RgUnorm => level.blocks().flat_map(|block| bc5(&block)).collect(),
			_ => level.texels.as_flattened().to_vec(),
		})
		.collect();
	let payloads: Vec<&[u8]> = payloads.iter().map(Vec::as_slice).collect();
	Ktx2Image::encode(levels[0].width, levels[0].height, format, &payloads)
}

/// One BC7 block in mode 6: two colours of 7 bits a channel and a lowest bit
/// they share, and 4 bits a texel to choose between them.
fn bc7(block: &[[u8; 4]; 16]) -> [u8; 16] {
	const MODE: u32 = 6;
	const COLOR_BITS: u32 = 7;
	const LAST_INDEX: u32 = 15;

	let first = block[0];
	let second = *block
		.iter()
		.find(|texel| **texel != first)
		.unwrap_or(&first);
	let mut bits = 1_u128 << MODE;
	let mut filled = MODE + 1;
	let mut push = |value: u32, count: u32| {
		bits |= u128::from(value) << filled;
		filled += count;
	};

	for channel in 0..4 {
		push(u32::from(first[channel] >> 1), COLOR_BITS);
		push(u32::from(second[channel] >> 1), COLOR_BITS);
	}

	push(1, 1);
	push(1, 1);

	for (place, texel) in block.iter().enumerate() {
		assert!(
			*texel == first || *texel == second,
			"a block has a third colour"
		);
		// The first index is short of its highest bit, which must be 0.
		push(
			if *texel == first { 0 } else { LAST_INDEX },
			if place == 0 { 3 } else { 4 },
		);
	}

	bits.to_le_bytes()
}

/// One BC5 block: red, then green, as two blocks of [`bc4`].
fn bc5(block: &[[u8; 4]; 16]) -> [u8; 16] {
	let halves = [0, 1].map(|channel| bc4(&block.map(|texel| texel[channel])));
	std::array::from_fn(|byte| halves.as_flattened()[byte])
}

/// How many bits of a BC4 block its two ends take, before the texels' steps.
const END_BITS: usize = 16;

/// How many steps lie between the ends.
const STEPS: u8 = 7;

/// What a GPU reads back from `picture` as BC5: the encoder's rounding, which
/// no renderer can undo. Blue is 255.
pub fn through_bc5(picture: &Picture) -> Picture {
	let across = picture.width.div_ceil(4);
	let blocks: Vec<[[u8; 16]; 2]> = picture
		.blocks()
		.map(|block| [0, 1].map(|channel| read_bc4(bc4(&block.map(|texel| texel[channel])))))
		.collect();
	Picture::new(picture.width, picture.height, |x, y| {
		let [red, green] = &blocks[(y / 4 * across + x / 4) as usize];
		let place = (y % 4 * 4 + x % 4) as usize;
		[red[place], green[place], 255, 255]
	})
}

fn read_bc4(block: [u8; 8]) -> [u8; 16] {
	let bits = u64::from_le_bytes(block);
	let (high, low) = (f32::from(block[0]), f32::from(block[1]));

	std::array::from_fn(|place| {
		let step = match (bits >> (END_BITS + 3 * place)) as u8 & STEPS {
			0 => 0,
			1 => STEPS,
			between => between - 1,
		};
		let share = f32::from(step) / f32::from(STEPS);

		(high + (low - high) * share).round() as u8
	})
}

/// One channel's two ends, and 3 bits a texel for a step between them.
fn bc4(block: &[u8; 16]) -> [u8; 8] {
	let high = *block.iter().max().unwrap();
	let low = *block.iter().min().unwrap();
	let mut bits = u64::from(high) | u64::from(low) << 8;

	if high > low {
		for (place, value) in block.iter().enumerate() {
			// Steps down from the high end: 0 is high, 1 is low, and 2 to 7
			// lie between.
			let range = u32::from(high - low);
			let step = (u32::from(high - value) * u32::from(STEPS) + range / 2) / range;
			let index = match step as u8 {
				0 => 0,
				STEPS => 1,
				between => between + 1,
			};

			bits |= u64::from(index) << (END_BITS + 3 * place);
		}
	}

	bits.to_le_bytes()
}
