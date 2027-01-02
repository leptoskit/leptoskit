//! Pixels turned into the blocks that a graphics card samples, without a program to start
//! or a file between the two. A block holds 4 by 4 pixels in 16 bytes.
//!
//! Every number here is an `f32` that holds a small integer or comes from sums and products
//! in a written order, and nothing asks which processor runs it. So the same pixels give the
//! same bytes everywhere, on one thread or on many. The loops run over sixteen numbers at a
//! time, which a compiler turns into vector instructions without being told.
pub mod bc5;
pub mod bc7;
#[cfg(all(test, feature = "host"))]
mod tests;

#[cfg(feature = "host")]
use rayon::prelude::*;

/// Pixels along one side of a block.
pub const SIDE: usize = 4;
pub const BYTES: usize = 16;
const PIXELS: usize = SIDE * SIDE;

/// One number for each pixel of a block, row by row.
type Lanes = [f32; PIXELS];

/// What a block is made of: red, green and blue, from 0 to 255.
type Colours = [Lanes; 3];

/// Adding this to a small `f32` leaves no room for a fraction, so taking it away again
/// leaves the nearest whole number, ties to even. It is one addition where `round` is a call.
const WHOLE: f32 = 12_582_912.;

fn nearest(value: f32) -> f32 {
	(value + WHOLE) - WHOLE
}

fn lanes(number: impl Fn(usize) -> f32) -> Lanes {
	std::array::from_fn(number)
}

/// Fields of a block, packed from its lowest bit up.
#[derive(Default)]
struct Bits {
	packed: u128,
	used: u32,
}

impl Bits {
	fn push(&mut self, value: u32, width: u32) {
		self.packed |= u128::from(value) << self.used;
		self.used += width;
	}
}

// The block whose corner is at `left`, `top`. A level smaller than a block repeats its last
// column and row, which no sampler ever reads.
fn block(pixels: &[[u8; 4]], [width, height]: [usize; 2], [left, top]: [usize; 2]) -> Colours {
	let mut colours = [[0.; PIXELS]; 3];

	for at in 0..PIXELS {
		let x = (left + at % SIDE).min(width - 1);
		let y = (top + at / SIDE).min(height - 1);
		let pixel = pixels[y * width + x];

		for (channel, lanes) in colours.iter_mut().enumerate() {
			lanes[at] = f32::from(pixel[channel]);
		}
	}

	colours
}

/// Encodes one level with `encode`, a row of blocks at a time on as many threads as there
/// are. Each row writes its own bytes, so their order is that of the picture.
pub fn level(
	pixels: &[[u8; 4]],
	size: [usize; 2],
	encode: impl Fn(&Colours) -> [u8; BYTES] + Sync,
) -> Vec<u8> {
	let [columns, rows] = size.map(|side| side.div_ceil(SIDE));
	let mut bytes = vec![0; columns * rows * BYTES];
	let write_row = |(row, line): (usize, &mut [u8])| {
		for (column, out) in line.as_chunks_mut::<BYTES>().0.iter_mut().enumerate() {
			*out = encode(&block(pixels, size, [column * SIDE, row * SIDE]));
		}
	};

	#[cfg(feature = "host")]
	bytes
		.par_chunks_exact_mut(columns * BYTES)
		.enumerate()
		.for_each(write_row);

	#[cfg(not(feature = "host"))]
	bytes
		.chunks_exact_mut(columns * BYTES)
		.enumerate()
		.for_each(write_row);

	bytes
}
