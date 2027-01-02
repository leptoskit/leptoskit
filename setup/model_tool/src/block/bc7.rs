//! BC7 for pixels that hide nothing, in the two modes that suit a surface. Mode 6 puts the
//! whole block on one line of colours, sixteen steps long. Where that misses, because two
//! colours meet that share no line with a third, mode 1 cuts the block in two and gives
//! each part a line of eight steps.
//!
//! Alpha is always 255: mode 1 has none, and mode 6 stores it as the largest number that
//! each end can hold.
use super::{BYTES, Bits, Colours, Lanes, PIXELS, lanes, nearest};

/// Which pixels are in the second part of each of the 64 ways to cut a block, the lowest
/// bit for the first pixel. The first pixel is always in the first part.
#[rustfmt::skip]
pub(super) const SECOND: [u16; 64] = [
	0xcccc, 0x8888, 0xeeee, 0xecc8, 0xc880, 0xfeec, 0xfec8, 0xec80,
	0xc800, 0xffec, 0xfe80, 0xe800, 0xffe8, 0xff00, 0xfff0, 0xf000,
	0xf710, 0x008e, 0x7100, 0x08ce, 0x008c, 0x7310, 0x3100, 0x8cce,
	0x088c, 0x3110, 0x6666, 0x366c, 0x17e8, 0x0ff0, 0x718e, 0x399c,
	0xaaaa, 0xf0f0, 0x5a5a, 0x33cc, 0x3c3c, 0x55aa, 0x9696, 0xa55a,
	0x73ce, 0x13c8, 0x324c, 0x3bdc, 0x6996, 0xc33c, 0x9966, 0x0660,
	0x0272, 0x04e4, 0x4e40, 0x2720, 0xc936, 0x936c, 0x39c6, 0x639c,
	0x9336, 0x9cc6, 0x817e, 0xe718, 0xccf0, 0x0fcc, 0x7744, 0xee22,
];
/// The pixel of the second part whose index is stored without its highest bit.
#[rustfmt::skip]
const ANCHOR: [usize; 64] = [
	15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
	15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2,
	15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6,
	6, 2, 6, 8, 15, 15, 2, 2, 15, 15, 15, 15, 15, 2, 2, 15,
];
/// Interpolation runs from 0 to this.
const WEIGHT: f32 = 64.;
/// Rounds of moving the ends of a line to where the pixels on it want them.
const FITS: usize = 2;
/// Turns of the power iteration that finds the way a part's colours spread.
const TURNS: usize = 4;
/// A squared error below this is not worth a second mode. It is one step in every channel of
/// every pixel. On a painted map that halves the blocks tried twice and costs 0.01 dB.
const GOOD: f32 = 48.;

/// Enough to settle a tie, and too little to move anything else.
const LEAN: f32 = 1. / 64.;

type Colour = [f32; 3];

fn dot(a: Colour, b: Colour) -> f32 {
	a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The pixels of one part, as 1 for each that is in it.
struct Part<'a> {
	colours: &'a Colours,
	inside: Lanes,
}

/// A line as its mode stores it: a number for each channel of each end, and the lowest
/// bits that the numbers leave out.
#[derive(Clone, Copy)]
struct Line {
	stored: [[u32; 3]; 2],
	parity: u32,
	/// The same ends as a decoder reads them.
	ends: [Colour; 2],
}

#[derive(Clone, Copy)]
struct Fit {
	line: Line,
	steps: Lanes,
	error: f32,
}

/// How a mode rounds the ends of a line, and how many steps it takes between them.
struct Mode {
	steps: f32,
	store: fn([Colour; 2]) -> Line,
}

// Seven bits a channel, and a lowest bit for each end that alpha needs as 1. So every
// number is odd. An even one goes to the odd one further out, which leaves it for the steps
// between to reach, and two equal ones go to either side.
fn one_line([from, to]: [Colour; 2]) -> Line {
	let code = |value: f32, lean: f32| nearest((value - 1.) / 2. + lean).clamp(0., 127.);
	let lean = |down: bool| if down { -LEAN } else { LEAN };
	let codes: [Colour; 2] = [
		std::array::from_fn(|at| code(from[at], lean(from[at] <= to[at]))),
		std::array::from_fn(|at| code(to[at], lean(to[at] < from[at]))),
	];
	Line {
		stored: codes.map(|end| end.map(|code| code as u32)),
		parity: 1,
		ends: codes.map(|end| end.map(|code| 2. * code + 1.)),
	}
}

// Six bits a channel, and one lowest bit for both ends. A decoder repeats the highest of
// the seven below them.
fn half_line(ends: [Colour; 2]) -> Line {
	let stored = |parity: u32| {
		let low = parity as f32;
		let codes = ends
			.map(|end| end.map(|value| nearest((value * 127. / 255. - low) / 2.).clamp(0., 63.)));
		let ends = codes.map(|end| {
			end.map(|code| {
				let seven = 2. * code + low;
				2. * seven + f32::from(seven >= 64.)
			})
		});
		Line {
			stored: codes.map(|end| end.map(|code| code as u32)),
			parity,
			ends,
		}
	};
	let miss = |line: &Line| -> f32 {
		let apart = line.ends.as_flattened().iter().zip(ends.as_flattened());
		apart.map(|(a, b)| (a - b) * (a - b)).sum()
	};
	let (even, odd) = (stored(0), stored(1));
	if miss(&odd) < miss(&even) { odd } else { even }
}

const WHOLE_BLOCK: Mode = Mode {
	steps: 15.,
	store: one_line,
};
const HALF_BLOCK: Mode = Mode {
	steps: 7.,
	store: half_line,
};

impl Mode {
	// How far along the line each step lies, as the format's tables have it.
	fn weight(&self, step: f32) -> f32 {
		nearest(step * (WEIGHT / self.steps))
	}

	// The nearest step to each pixel, and how far off it is.
	fn take(&self, part: &Part, line: Line) -> Fit {
		let [from, to] = line.ends;
		let way: Colour = std::array::from_fn(|channel| to[channel] - from[channel]);
		let length = dot(way, way);
		let scale = if length > 0. { self.steps / length } else { 0. };
		let [red, green, blue] = part.colours;
		let steps = lanes(|at| {
			let along = (red[at] - from[0]) * way[0]
				+ (green[at] - from[1]) * way[1]
				+ (blue[at] - from[2]) * way[2];
			nearest((along * scale).clamp(0., self.steps))
		});
		let mut squares = [0.; PIXELS];

		for (channel, values) in part.colours.iter().enumerate() {
			for at in 0..PIXELS {
				// A decoder adds 32 and drops six bits. Every number here is a whole
				// one over 64, so half a step less than that rounds the same way.
				let mixed = from[channel] * WEIGHT + way[channel] * self.weight(steps[at]);
				let miss = values[at] - nearest(mixed / WEIGHT + 1. / 128.);
				squares[at] += miss * miss;
			}
		}

		Fit {
			line,
			steps,
			error: (0..PIXELS).map(|at| squares[at] * part.inside[at]).sum(),
		}
	}

	// The ends that suit the steps of a fit best, by least squares.
	fn refit(&self, part: &Part, fit: &Fit) -> Option<[Colour; 2]> {
		let share = lanes(|at| self.weight(fit.steps[at]) / WEIGHT);
		let rest = lanes(|at| (1. - share[at]) * part.inside[at]);
		let taken = lanes(|at| share[at] * part.inside[at]);
		let sum = |a: &Lanes, b: &Lanes| -> f32 { lanes(|at| a[at] * b[at]).iter().sum() };
		let near = lanes(|at| rest[at] * (1. - share[at])).iter().sum::<f32>();
		let (far, both) = (sum(&taken, &share), sum(&rest, &share));
		let scale = near * far - both * both;

		if scale <= 0. {
			return None;
		}

		let wanted = part.colours.each_ref().map(|values| {
			let (low, high) = (sum(&rest, values), sum(&taken, values));
			[
				(low * far - high * both) / scale,
				(high * near - low * both) / scale,
			]
		});
		Some([0, 1].map(|end| wanted.map(|ends| ends[end])))
	}

	fn fit(&self, part: &Part) -> Fit {
		let mut best = self.take(part, (self.store)(part.line()));

		for _ in 0..FITS {
			let Some(ends) = self.refit(part, &best) else {
				break;
			};
			let fit = self.take(part, (self.store)(ends));

			if fit.error >= best.error {
				break;
			}

			best = fit;
		}

		best
	}
}

/// Sums over the pixels of a part: each channel, the squares, and the products of two.
#[derive(Clone, Copy, Default)]
struct Spread {
	count: f32,
	sums: Colour,
	squares: Colour,
	/// Red by green, green by blue, blue by red.
	products: Colour,
}

impl Spread {
	fn plus(self, other: Self, times: f32) -> Self {
		let add = |a: Colour, b: Colour| std::array::from_fn(|at| a[at] + times * b[at]);
		Self {
			count: self.count + times * other.count,
			sums: add(self.sums, other.sums),
			squares: add(self.squares, other.squares),
			products: add(self.products, other.products),
		}
	}

	// The same about the middle of the part.
	fn centred(self) -> Self {
		let share = 1. / self.count.max(1.);
		let next = |at: usize| (at + 1) % 3;
		Self {
			squares: std::array::from_fn(|at| {
				self.squares[at] - self.sums[at] * self.sums[at] * share
			}),
			products: std::array::from_fn(|at| {
				self.products[at] - self.sums[at] * self.sums[next(at)] * share
			}),
			..self
		}
	}

	// About how much of the spread no single line holds. It is the whole less the largest
	// of three parts at right angles, which the length of the matrix stands for.
	fn off_line(self) -> f32 {
		let Self {
			squares, products, ..
		} = self.centred();
		let length = dot(squares, squares) + 2. * dot(products, products);
		squares.iter().sum::<f32>() - length.sqrt()
	}

	// The way the colours spread most.
	fn way(self) -> Colour {
		let Self {
			squares: [red, green, blue],
			products: [red_green, green_blue, blue_red],
			..
		} = self.centred();
		let rows = [
			[red, red_green, blue_red],
			[red_green, green, green_blue],
			[blue_red, green_blue, blue],
		];
		let mut way = rows
			.into_iter()
			.zip([red, green, blue])
			.reduce(|a, b| if b.1 > a.1 { b } else { a })
			.map_or([0.; 3], |(row, _)| row);

		for _ in 0..TURNS {
			let turned = rows.map(|row| dot(row, way));
			let largest = turned.iter().fold(0., |most: f32, x| most.max(x.abs()));

			if largest == 0. {
				break;
			}

			way = turned.map(|x| x / largest);
		}

		way
	}
}

impl Part<'_> {
	fn spread(&self) -> Spread {
		(0..PIXELS).fold(Spread::default(), |spread, at| {
			spread.plus(pixel(self.colours, at), self.inside[at])
		})
	}

	// The line through the middle of the colours, as long as they reach along it.
	fn line(&self) -> [Colour; 2] {
		let spread = self.spread();
		let way = spread.way();
		let middle = spread.sums.map(|sum| sum / spread.count.max(1.));
		let length = dot(way, way);
		let [red, green, blue] = self.colours;
		let along = lanes(|at| {
			let pixel = [red[at], green[at], blue[at]];
			let apart = std::array::from_fn(|channel| pixel[channel] - middle[channel]);
			self.inside[at] * dot(apart, way)
		});
		let reach = [
			along.iter().copied().fold(0., f32::min),
			along.iter().copied().fold(0., f32::max),
		];
		reach.map(|reach| {
			let reach = if length > 0. { reach / length } else { 0. };
			std::array::from_fn(|channel| middle[channel] + reach * way[channel])
		})
	}
}

fn pixel(colours: &Colours, at: usize) -> Spread {
	let [red, green, blue] = [0, 1, 2].map(|channel| colours[channel][at]);
	Spread {
		count: 1.,
		sums: [red, green, blue],
		squares: [red * red, green * green, blue * blue],
		products: [red * green, green * blue, blue * red],
	}
}

// The way to cut the block that leaves the least of its colours off two lines.
fn cut(colours: &Colours) -> usize {
	// What every choice of pixels in one row adds, so that a cut is four additions.
	let mut choices = [[Spread::default(); 16]; 4];

	for (row, choices) in choices.iter_mut().enumerate() {
		for choice in 1..16_usize {
			let last = choice.trailing_zeros() as usize;
			choices[choice] =
				choices[choice & (choice - 1)].plus(pixel(colours, row * 4 + last), 1.);
		}
	}

	let chosen = |mask: u16| {
		choices
			.iter()
			.enumerate()
			.fold(Spread::default(), |sum, (row, choices)| {
				sum.plus(choices[usize::from(mask >> (4 * row)) & 15], 1.)
			})
	};
	let all = chosen(u16::MAX);
	let mut best = (0, f32::INFINITY);

	for (index, &mask) in SECOND.iter().enumerate() {
		let second = chosen(mask);
		let left = all.plus(second, -1.).off_line() + second.off_line();

		if left < best.1 {
			best = (index, left);
		}
	}

	best.0
}

impl Fit {
	// The index of an anchor is stored without its highest bit, which must then be 0. A
	// line that runs the other way has every index counted from its other end.
	fn anchored(mut self, anchor: usize, last: f32) -> Self {
		if self.steps[anchor] * 2. > last {
			self.line.stored.reverse();
			self.steps = self.steps.map(|step| last - step);
		}

		self
	}
}

fn write_whole(fit: &Fit) -> [u8; BYTES] {
	let fit = fit.anchored(0, WHOLE_BLOCK.steps);
	let [from, to] = fit.line.stored;
	let mut bits = Bits::default();
	bits.push(1 << 6, 7);

	for channel in 0..3 {
		bits.push(from[channel], 7);
		bits.push(to[channel], 7);
	}

	// Alpha at both ends, then the lowest bit of each: 255 and 255.
	bits.push((1 << 14) - 1, 14);
	bits.push(fit.line.parity * 3, 2);

	for (at, step) in fit.steps.iter().enumerate() {
		bits.push(*step as u32, if at == 0 { 3 } else { 4 });
	}

	bits.packed.to_le_bytes()
}

fn write_halves(cut: usize, fits: [&Fit; 2]) -> [u8; BYTES] {
	let anchors = [0, ANCHOR[cut]];
	let fits = [0, 1].map(|half| fits[half].anchored(anchors[half], HALF_BLOCK.steps));
	let mut bits = Bits::default();
	bits.push(1 << 1, 2);
	bits.push(cut as u32, 6);

	for channel in 0..3 {
		for end in fits.iter().flat_map(|fit| fit.line.stored) {
			bits.push(end[channel], 6);
		}
	}

	for fit in &fits {
		bits.push(fit.line.parity, 1);
	}

	for at in 0..PIXELS {
		let half = usize::from(SECOND[cut] >> at & 1);
		let width = if anchors.contains(&at) { 2 } else { 3 };
		bits.push(fits[half].steps[at] as u32, width);
	}

	bits.packed.to_le_bytes()
}

pub fn encode(colours: &Colours) -> [u8; BYTES] {
	let whole = WHOLE_BLOCK.fit(&Part {
		colours,
		inside: [1.; PIXELS],
	});

	if whole.error < GOOD {
		return write_whole(&whole);
	}

	let cut = cut(colours);
	let second = lanes(|at| f32::from(SECOND[cut] >> at & 1));
	let first = second.map(|inside| 1. - inside);
	let halves = [first, second].map(|inside| HALF_BLOCK.fit(&Part { colours, inside }));
	let [first, second] = &halves;

	if first.error + second.error < whole.error {
		write_halves(cut, [first, second])
	} else {
		write_whole(&whole)
	}
}
