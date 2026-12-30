//! Work on many threads, whose results don't depend on how many there are.

use std::num::NonZero;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

/// How many threads to work on.
#[derive(Clone, Copy, Debug)]
pub(super) struct Threads(NonZero<usize>);

impl Threads {
	/// `most` threads, or one for each core.
	pub fn new(most: Option<NonZero<usize>>) -> Self {
		let cores = std::thread::available_parallelism().unwrap_or(NonZero::<usize>::MIN);
		Self(most.map_or(cores, |most| most.min(cores)))
	}

	/// Runs `work` on each of `items`, and keeps their order.
	pub fn map<T: Sync, R: Send>(
		self,
		items: &[T],
		work: impl Fn(usize, &T) -> R + Sync,
	) -> Vec<R> {
		let threads = self.0.get();
		let batch = (items.len() / (threads * 16)).clamp(1, 1024);
		let next = AtomicUsize::new(0);
		// What one thread does: takes the next few items for as long as there are
		// any.
		let run = || {
			let starts = std::iter::repeat_with(|| next.fetch_add(batch, Ordering::Relaxed));
			let starts = starts.take_while(|start| *start < items.len());
			let batches = starts.map(|start| {
				let mine = (start..).zip(items[start..].iter().take(batch));
				let results = mine.map(|(index, item)| work(index, item));
				(start, results.collect::<Vec<R>>())
			});
			batches.collect::<Vec<_>>()
		};
		let mut parts = if threads == 1 || items.len() < 2 {
			run()
		} else {
			std::thread::scope(|scope| {
				let workers: Vec<_> = (0..threads).map(|_| scope.spawn(run)).collect();
				workers
					.into_iter()
					.flat_map(|worker| {
						worker
							.join()
							.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
					})
					.collect()
			})
		};

		parts.sort_by_key(|(start, _)| *start);
		parts.into_iter().flat_map(|(_, part)| part).collect()
	}
}

/// A small source of numbers that always gives the same ones.
#[derive(Clone, Copy, Debug)]
pub(super) struct Random(u32);

impl Random {
	pub fn new(seed: u32) -> Self {
		Self(seed.wrapping_mul(0x9E37_79B9) ^ 0x5DEE_CE66)
	}

	/// From 0 to 1.
	pub fn next(&mut self) -> f32 {
		// PCG's output step on a linear generator.
		self.0 = self.0.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
		let word = ((self.0 >> ((self.0 >> 28) + 4)) ^ self.0).wrapping_mul(277_803_737);
		// Its upper bits, which a float holds without rounding up to 1.
		(((word >> 22) ^ word) >> 8) as f32 / 16_777_216.0
	}

	/// A direction, all of them as often.
	pub fn anywhere(&mut self) -> glam::Vec3 {
		let bin = (self.next() * super::directions::LOOKS as f32) as usize;
		super::directions::look(bin, self.next(), self.next())
	}

	/// A direction in front of `normal`, the more often the nearer to it: as
	/// often as its light counts on a surface.
	pub fn in_front(&mut self, normal: glam::Vec3) -> glam::Vec3 {
		(normal * 1.0001 + self.anywhere()).normalize()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn results_are_in_order_on_any_number_of_threads() {
		let items: Vec<usize> = (0..5000).collect();
		let twice: Vec<usize> = items.iter().map(|item| item * 2).collect();

		for threads in [1, 2, 7] {
			let threads = Threads::new(NonZero::new(threads));
			assert_eq!(threads.map(&items, |_, item| item * 2), twice);
			assert_eq!(threads.map(&items, |index, _| index), items);
		}
	}
}
