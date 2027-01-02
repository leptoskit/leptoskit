//! The few numbers that say almost all of what many do.
//!
//! How much light goes on from a patch is hundreds of numbers, one for each
//! direction and colour of the light that it gets. But most patches are alike.
//! These are the principal components of all of them.

use super::patches::SOURCES;
use super::patches::Sent;
use super::work::Random;
use super::work::Threads;

/// How many numbers are left of a patch's.
pub(super) const MODES: usize = 32;

/// What the few numbers stand for.
#[derive(Clone, Debug)]
pub(super) struct Modes {
	/// The light that one of each is.
	pub sent: Vec<Sent>,
	/// What finds out how much of each there is.
	asks: Vec<Sent>,
}

impl Modes {
	/// The modes that lose the least of `sent`, where each of them counts as
	/// much as `counts` says, and each source as much as `matters` says. `kept` is
	/// kept whole.
	///
	/// A high sun lights a place much more than a low one. So that both come out
	/// equally right, each source is first scaled to light as much as the others.
	pub fn new(
		sent: &[Sent],
		counts: &[f32],
		matters: &[f32; SOURCES],
		kept: &Sent,
		threads: Threads,
	) -> Self {
		let times = scales(sent, counts, matters);
		let scaled =
			|sent: &Sent| std::array::from_fn(|index| sent[index] * times[index % SOURCES]);
		let mut sent: Vec<Sent> = sent.iter().map(scaled).collect();
		let first = unit(&scaled(kept));
		// The rest is found in what `kept` says nothing of.
		for sent in &mut sent {
			remove(sent, &first);
		}

		let found = principal::<{ SOURCES * 3 }>(&sent, counts, MODES - 1, threads);
		let found: Vec<Sent> = std::iter::once(first).chain(found).collect();
		let back = |mode: &Sent| {
			std::array::from_fn(|index| match times[index % SOURCES] {
				0.0 => 0.0,
				times => mode[index] / times,
			})
		};
		Self {
			sent: found.iter().map(back).collect(),
			asks: found.iter().map(scaled).collect(),
		}
	}

	/// `sent` in these numbers.
	pub fn of(&self, sent: &Sent) -> [f32; MODES] {
		std::array::from_fn(|mode| dot(&self.asks[mode], sent))
	}
}

/// What makes each source light as much as `matters` says, next to the mean of
/// all. It is nothing for one that lights nothing.
fn scales(sent: &[Sent], counts: &[f32], matters: &[f32; SOURCES]) -> [f32; SOURCES] {
	let mut squares = [0.0; SOURCES];

	for (sent, count) in sent.iter().zip(counts) {
		for channel in sent.as_chunks::<SOURCES>().0 {
			add(&mut squares, &channel.map(|light| light * light), *count);
		}
	}

	let lights = squares.map(f32::sqrt);
	let used = lights.iter().filter(|light| **light > 0.0).count();
	let mean = lights.iter().sum::<f32>() / used.max(1) as f32;
	std::array::from_fn(|source| match lights[source] {
		0.0 => 0.0,
		light => matters[source] * mean / light,
	})
}

/// The `most` directions in which `items` differ the most from zero, by
/// repeated squaring: each turn makes the largest ones stand out more.
pub(super) fn principal<const N: usize>(
	items: &[[f32; N]],
	counts: &[f32],
	most: usize,
	threads: Threads,
) -> Vec<[f32; N]> {
	const TURNS: usize = 24;
	/// More than are asked for, so that the last ones come out right too.
	const SPARE: usize = 8;

	let mut random = Random::new(1);
	let mut found: Vec<[f32; N]> = (0..(most + SPARE).min(N))
		.map(|_| std::array::from_fn(|_| random.next() - 0.5))
		.collect();
	straighten(&mut found);

	// How items differ along each pair of axes.
	let axes: Vec<usize> = (0..N).collect();
	let columns: Vec<Vec<f32>> = axes
		.iter()
		.map(|axis| {
			let items = items.iter().zip(counts);
			items
				.map(|(item, count)| item[*axis] * count.sqrt())
				.collect()
		})
		.collect();
	// Each pair once is enough.
	let pairs: Vec<Vec<f32>> = threads.map(&axes, |_, axis| {
		let others = columns[*axis..].iter();
		others.map(|other| dot(&columns[*axis], other)).collect()
	});
	let pair = |one: usize, other: usize| pairs[one.min(other)][one.abs_diff(other)];
	let together: Vec<[f32; N]> = (0..N)
		.map(|axis| std::array::from_fn(|other| pair(axis, other)))
		.collect();

	for _ in 0..TURNS {
		found = threads.map(&found, |_, one| {
			std::array::from_fn(|axis| dot(&together[axis], one))
		});
		straighten(&mut found);
	}

	found.truncate(most);
	found.resize(most, [0.0; N]);
	found
}

/// Makes `all` at right angles to each other, and 1 long.
fn straighten<const N: usize>(all: &mut [[f32; N]]) {
	for index in 0..all.len() {
		let (before, rest) = all.split_at_mut(index);

		// Twice, for what rounding leaves the first time.
		for one in before.iter().chain(before.iter()) {
			remove(&mut rest[0], one);
		}

		rest[0] = unit(&rest[0]);
	}
}

/// Takes out of `from` what it has along `one`.
fn remove<const N: usize>(from: &mut [f32; N], one: &[f32; N]) {
	let along = dot(from, one);
	from.iter_mut()
		.zip(one)
		.for_each(|(from, one)| *from -= one * along);
}

/// `one` with a length of 1, or nothing where there is nothing of it.
fn unit<const N: usize>(one: &[f32; N]) -> [f32; N] {
	let length = dot(one, one).sqrt();
	let times = if length > 1.0e-9 { length.recip() } else { 0.0 };
	one.map(|value| value * times)
}

/// Adds `values` to `sum`, `times` as much of each.
pub(super) fn add<const N: usize>(sum: &mut [f32; N], values: &[f32; N], times: f32) {
	for (sum, value) in sum.iter_mut().zip(values) {
		*sum += value * times;
	}
}

/// Adds up in eight lanes, which the compiler can do at once.
pub(super) fn dot(a: &[f32], b: &[f32]) -> f32 {
	let (a, a_rest) = a.as_chunks::<8>();
	let (b, b_rest) = b.as_chunks::<8>();
	let mut sums = [0.0_f32; 8];

	for (a, b) in a.iter().zip(b) {
		for lane in 0..8 {
			sums[lane] += a[lane] * b[lane];
		}
	}

	let rest: f32 = a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum();
	sums.iter().sum::<f32>() + rest
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn what_only_differs_in_two_ways_needs_two_numbers() {
		let threads = Threads::new(None);
		let ways = [[1.0, 2.0, 0.0, -1.0, 0.5], [0.0, 1.0, 3.0, 1.0, -2.0]];
		let mut random = Random::new(7);
		let items: Vec<[f32; 5]> = (0..200)
			.map(|_| {
				let parts = [random.next() - 0.3, random.next() * 0.4];
				std::array::from_fn(|axis| ways[0][axis] * parts[0] + ways[1][axis] * parts[1])
			})
			.collect();
		let found = principal(&items, &[1.0; 200], 2, threads);
		assert!(dot(&found[0], &found[1]).abs() < 1.0e-5);

		for item in &items {
			let mut left = *item;

			for one in &found {
				remove(&mut left, one);
			}

			assert!(
				dot(&left, &left).sqrt() < 1.0e-4,
				"{item:?} leaves {left:?}"
			);
		}
	}
}
