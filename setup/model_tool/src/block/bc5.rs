//! BC5: red and green alone, each as two 8-bit ends with six steps between them. A normal
//! map keeps its first two numbers this way, and a shader works out the third.
use super::{BYTES, Colours, Lanes, PIXELS, lanes, nearest};

/// The steps from one end of a channel to the other.
const STEPS: f32 = 7.;
const INDEX_BITS: usize = 3;
/// Rounds of moving the ends to where the pixels that use them want them.
const FITS: usize = 2;
/// Rounds of trying the ends one number away. Few blocks gain from more.
const NUDGES: usize = 2;

/// Two ends of a channel, and how far the pixels are from the nearest step between them.
#[derive(Clone, Copy)]
struct Ends {
	low: f32,
	high: f32,
	error: f32,
}

// The step of each pixel, counted from the low end.
fn steps(values: &Lanes, low: f32, high: f32) -> Lanes {
	let scale = STEPS / (high - low);
	lanes(|at| nearest((values[at] - low) * scale).clamp(0., STEPS))
}

impl Ends {
	fn of(values: &Lanes, low: f32, high: f32) -> Self {
		let taken = steps(values, low, high);
		let step = (high - low) / STEPS;
		let squares = lanes(|at| {
			let miss = values[at] - (low + taken[at] * step);
			miss * miss
		});
		Self {
			low,
			high,
			error: squares.iter().sum(),
		}
	}

	// The ends that suit the steps taken from these best, by least squares.
	fn fitted(self, values: &Lanes) -> Option<Self> {
		let share = steps(values, self.low, self.high).map(|step| step / STEPS);
		let (mut near, mut far, mut both) = (0., 0., 0.);
		let (mut low, mut high) = (0., 0.);

		for (value, share) in values.iter().zip(share) {
			let rest = 1. - share;
			near += rest * rest;
			far += share * share;
			both += rest * share;
			low += rest * value;
			high += share * value;
		}

		let scale = near * far - both * both;
		let end = |number: f32| nearest(number / scale).clamp(0., 255.);
		let (low, high) = (end(low * far - high * both), end(high * near - low * both));
		(scale > 0. && low < high).then(|| Self::of(values, low, high))
	}

	// The best of these ends and those one number away on either side.
	fn nudged(self, values: &Lanes) -> Self {
		let mut best = self;

		for [low, high] in [
			[-1., 0.],
			[1., 0.],
			[0., -1.],
			[0., 1.],
			[1., -1.],
			[-1., 1.],
		] {
			let (low, high) = (self.low + low, self.high + high);

			if low >= 0. && high <= 255. && low < high {
				best = best.or(Self::of(values, low, high));
			}
		}

		best
	}

	fn or(self, other: Self) -> Self {
		if other.error < self.error {
			other
		} else {
			self
		}
	}
}

fn channel(values: &Lanes) -> u64 {
	let low = values.iter().copied().fold(f32::INFINITY, f32::min);
	let high = values.iter().copied().fold(0., f32::max);

	// One number everywhere is both ends, and every pixel takes the first.
	if low == high {
		return u64::from(u16::from_le_bytes([low as u8; 2]));
	}

	let mut best = Ends::of(values, low, high);

	for _ in 0..FITS {
		best = best.fitted(values).map_or(best, |fitted| best.or(fitted));
	}

	for _ in 0..NUDGES {
		best = best.nudged(values);
	}

	// The high end is stored first, which asks for six steps between the two. Index 0 is
	// the high end, 1 is the low one, and 2 to 7 lie between them from high to low.
	let mut bits = u64::from(u16::from_le_bytes([best.high as u8, best.low as u8]));

	for (at, step) in steps(values, best.low, best.high).into_iter().enumerate() {
		let index = match (STEPS - step) as u64 {
			0 => 0,
			7 => 1,
			between => between + 1,
		};
		bits |= index << (16 + at * INDEX_BITS);
	}

	bits
}

pub fn encode([red, green, _]: &Colours) -> [u8; BYTES] {
	let mut bytes = [0; BYTES];
	bytes[..BYTES / 2].copy_from_slice(&channel(red).to_le_bytes());
	bytes[BYTES / 2..].copy_from_slice(&channel(green).to_le_bytes());
	bytes
}

const _: () = assert!(16 + PIXELS * INDEX_BITS == 64);
