//! Finds what probes should say so that what lies between them comes out right.

use super::grid::Between;
use super::grid::CELLS;
use super::grid::Grid;
use super::grid::PROBES;
use super::grid::SIDE;
use super::grid::inside;
use super::modes::add;
use super::work::Threads;

/// What one sample asks of the probes around it: that a sum of what they say
/// comes to what it saw. A probe says `J` times `N` numbers. The `N` are found
/// by themselves.
pub(super) struct Line<const J: usize, const N: usize> {
	pub brick: usize,
	pub between: Between,
	/// What each of the `J` counts.
	pub ways: [f32; J],
	/// How much each of the `N` matters.
	pub weights: [f32; N],
	/// What the sum should be.
	pub wanted: [f32; N],
}

type Each<const J: usize, const N: usize> = [[f32; N]; J];

/// The lines of each brick that has some.
struct Lines<'a, const J: usize, const N: usize> {
	grid: &'a Grid,
	bricks: Vec<&'a [Line<J, N>]>,
	threads: Threads,
}

/// The least squares of `lines`, by conjugate gradients. Probes that are
/// `still` say nothing.
pub(super) fn fit<const J: usize, const N: usize>(
	grid: &Grid,
	still: &[bool],
	mut lines: Vec<Line<J, N>>,
	threads: Threads,
) -> Vec<Each<J, N>> {
	const TURNS: usize = 12;

	lines.sort_by_key(|line| line.brick);
	let lines = Lines {
		grid,
		bricks: lines.chunk_by(|a, b| a.brick == b.brick).collect(),
		threads,
	};
	let pairs = pairs(grid);

	let nothing = vec![[[0.0; N]; J]; grid.count];
	let mut rest = nothing.clone();
	lines.gather(|line| times(&line.wanted, &line.weights), &mut rest);
	quiet(&mut rest, still);

	let mut found = nothing;
	let mut toward = rest.clone();
	let mut length = dot(&rest, &rest);

	for _ in 0..TURNS {
		let mut moved = held(&toward, &pairs);
		lines.gather(
			|line| times(&line.take(&grid.probes[line.brick], &toward), &line.weights),
			&mut moved,
		);
		quiet(&mut moved, still);

		let far = ratio(&length, &dot(&toward, &moved));
		add_all(&mut found, &toward, &far);
		add_all(&mut rest, &moved, &far.map(|far| -far));

		let now = dot(&rest, &rest);
		turn(&mut toward, &rest, &ratio(&now, &length));
		length = now;
	}

	found
}

/// Makes the probes that are `still` say nothing.
fn quiet<const J: usize, const N: usize>(values: &mut [Each<J, N>], still: &[bool]) {
	let values = values.iter_mut().zip(still);
	values
		.filter(|(_, still)| **still)
		.for_each(|(value, _)| *value = [[0.0; N]; J]);
}

/// How probes that say `values` hold on to saying nothing, and to saying what
/// their neighbours do. One sample next to a probe holds on with 1.
fn held<const J: usize, const N: usize>(
	values: &[Each<J, N>],
	pairs: &[(usize, usize)],
) -> Vec<Each<J, N>> {
	const HOLD: f32 = 0.02;
	const SMOOTH: f32 = 0.15;

	let mut held = vec![[[0.0; N]; J]; values.len()];
	add_all(&mut held, values, &[HOLD; N]);

	for (one, other) in pairs {
		for way in 0..J {
			let apart = apart(&values[*one][way], &values[*other][way]);
			add(&mut held[*one][way], &apart, SMOOTH);
			add(&mut held[*other][way], &apart, -SMOOTH);
		}
	}

	held
}

/// Turns `toward` to where the `rest` lies, and keeps some of where it went.
fn turn<const J: usize, const N: usize>(
	toward: &mut [Each<J, N>],
	rest: &[Each<J, N>],
	keep: &[f32; N],
) {
	let toward = toward.iter_mut().flatten();

	for (toward, rest) in toward.zip(rest.iter().flatten()) {
		*toward = std::array::from_fn(|one| rest[one] + keep[one] * toward[one]);
	}
}

impl<const J: usize, const N: usize> Lines<'_, J, N> {
	/// Adds what `of` gives for each line to the probes around it.
	fn gather(&self, of: impl Fn(&Line<J, N>) -> [f32; N] + Sync, sum: &mut [Each<J, N>]) {
		/// Bricks whose sums are kept at once.
		const BATCH: usize = 256;

		for bricks in self.bricks.chunks(BATCH) {
			let parts = self.threads.map(bricks, |_, lines| {
				let mut part = vec![[[0.0; N]; J]; PROBES];
				lines
					.iter()
					.for_each(|line| line.give(&of(line), &mut part));
				part
			});
			let probes = bricks.iter().map(|lines| &self.grid.probes[lines[0].brick]);

			for (probe, part) in probes.flatten().zip(parts.iter().flatten()) {
				let sum = sum[*probe as usize].iter_mut();
				sum.zip(part).for_each(|(sum, part)| add(sum, part, 1.0));
			}
		}
	}
}

impl<const J: usize, const N: usize> Line<J, N> {
	/// Which of a brick's probes are around it, each in every way, and how much
	/// that counts.
	fn counts(&self) -> impl Iterator<Item = (usize, usize, f32)> {
		let corners = self.between.corners.into_iter().zip(self.between.parts);
		corners.flat_map(|(corner, part)| {
			let ways = self.ways.iter().enumerate();
			ways.map(move |(way, counts)| (usize::from(corner), way, part * counts))
		})
	}

	/// What `probes` say here.
	fn take(&self, probes: &[u32; PROBES], from: &[Each<J, N>]) -> [f32; N] {
		let mut sum = [0.0; N];

		for (corner, way, counts) in self.counts() {
			add(&mut sum, &from[probes[corner] as usize][way], counts);
		}

		sum
	}

	/// Gives `values` to the brick's probes, each as much as it counts.
	fn give(&self, values: &[f32; N], to: &mut [Each<J, N>]) {
		for (corner, way, counts) in self.counts() {
			add(&mut to[corner][way], values, counts);
		}
	}
}

/// The probes that lie next to each other in a brick.
fn pairs(grid: &Grid) -> Vec<(usize, usize)> {
	let steps = [1, SIDE, SIDE * SIDE];
	grid.probes
		.iter()
		.flat_map(|probes| {
			probes.iter().enumerate().flat_map(move |(index, probe)| {
				let ahead = (0..3).filter(move |axis| inside(index)[*axis] < CELLS);
				ahead.map(move |axis| (*probe as usize, probes[index + steps[axis]] as usize))
			})
		})
		.collect()
}

fn times<const N: usize>(a: &[f32; N], b: &[f32; N]) -> [f32; N] {
	std::array::from_fn(|one| a[one] * b[one])
}

fn apart<const N: usize>(a: &[f32; N], b: &[f32; N]) -> [f32; N] {
	std::array::from_fn(|one| a[one] - b[one])
}

fn add_all<const J: usize, const N: usize>(
	to: &mut [Each<J, N>],
	from: &[Each<J, N>],
	times: &[f32; N],
) {
	for (to, from) in to.iter_mut().flatten().zip(from.iter().flatten()) {
		for one in 0..N {
			to[one] += from[one] * times[one];
		}
	}
}

fn dot<const J: usize, const N: usize>(a: &[Each<J, N>], b: &[Each<J, N>]) -> [f32; N] {
	let mut sum = [0.0_f64; N];

	for (a, b) in a.iter().flatten().zip(b.iter().flatten()) {
		for one in 0..N {
			sum[one] += f64::from(a[one] * b[one]);
		}
	}

	sum.map(|sum| sum as f32)
}

/// `a / b`, and nothing where there is nothing left to do.
fn ratio<const N: usize>(a: &[f32; N], b: &[f32; N]) -> [f32; N] {
	std::array::from_fn(|one| {
		if b[one] > 1.0e-9 {
			a[one] / b[one]
		} else {
			0.0
		}
	})
}
