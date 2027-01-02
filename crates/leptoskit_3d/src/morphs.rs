//! Morph targets without the vertices that they leave alone.
//!
//! A target of a face moves a brow or a lip, and a file says of each other vertex that
//! it stays where it is. Here a target is the spans of vertices that it moves, and
//! nothing is kept for the rest. Its numbers are halves where that loses nothing, as in
//! a model that was made to be small, and floats as they came otherwise. So whoever
//! adds targets up, casts a ray at them, or sends them to the GPU gets the same as
//! from all of the numbers.

use std::ops::Range;

use half::f16;
use half::slice::HalfFloatSliceExt as _;

/// How many vertices are read at a time where their numbers are not kept as they are
/// needed.
const BLOCK: usize = 64;

/// What the targets of a model do to each vertex, in `N` numbers: how far they move it,
/// and then what else they do.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Targets<const N: usize> {
	all: Vec<Target>,
	spans: Vec<Span>,
	floats: Vec<f32>,
	halves: Vec<f16>,
	vertices: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Target {
	/// The first of its spans, and the one after its last.
	spans: [u32; 2],
	/// How many numbers it has for a vertex: all of them, or only the three that say
	/// how far it moves, where the others are zero.
	lanes: u8,
	is_halves: bool,
}

/// Vertices in a row that a target moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
	first: u32,
	count: u32,
	/// Where their numbers start, among the floats or the halves.
	at: u32,
}

impl Span {
	fn end(&self) -> usize {
		(self.first + self.count) as usize
	}
}

impl<const N: usize> Targets<N> {
	/// Adds a target that does `deltas` to the vertices of its part.
	pub fn push(&mut self, deltas: &[[f32; N]]) {
		let first_span = self.spans.len() as u32;
		let moved = || deltas.iter().filter(|delta| is_moved(*delta));
		let has_more = moved().any(|delta| delta[3..].iter().any(|value| *value != 0.0));
		let lanes = if has_more { N } else { 3 };
		let is_halves = moved().flatten().all(|value| is_half(*value));
		let mut last_moved = false;
		self.vertices += deltas.len();

		for (vertex, delta) in (0..).zip(deltas) {
			if !is_moved(delta) {
				last_moved = false;
				continue;
			}

			let end = self.append_values(&delta[..lanes], is_halves);

			match self.spans.last_mut().filter(|_| last_moved) {
				Some(last) => last.count += 1,
				None => self.spans.push(Span {
					first: vertex,
					count: 1,
					at: (end - lanes) as u32,
				}),
			}

			last_moved = true;
		}

		self.all.push(Target {
			spans: [first_span, self.spans.len() as u32],
			lanes: lanes as u8,
			is_halves,
		});
	}

	/// Appends `values` into either the half-float or full-float pool and returns the new length.
	fn append_values(&mut self, values: &[f32], is_halves: bool) -> usize {
		if is_halves {
			self.halves
				.extend(values.iter().map(|value| f16::from_f32(*value)));

			return self.halves.len();
		}

		self.floats.extend_from_slice(values);
		self.floats.len()
	}

	/// How many targets there are.
	pub fn len(&self) -> usize {
		self.all.len()
	}

	/// How many vertices they have all together, with those that they leave alone. This
	/// is how many texels they take up on the GPU.
	pub fn vertices(&self) -> usize {
		self.vertices
	}

	/// Calls `each` with what the target at `index` does to those of the vertices
	/// `among` that it moves: the first of some in a row, and the numbers of each. They
	/// come in order.
	pub fn visit(
		&self,
		index: usize,
		among: Range<usize>,
		mut each: impl FnMut(usize, &[[f32; N]]),
	) {
		let target = self.all[index];
		let [first, end] = target.spans.map(|span| span as usize);
		let spans = &self.spans[first..end];
		let reached = spans.partition_point(|span| span.end() <= among.start);
		let lanes = usize::from(target.lanes);

		for span in &spans[reached..] {
			let first = span.first as usize;
			let (start, end) = (first.max(among.start), span.end().min(among.end));

			if start >= end {
				return;
			}

			let offset = span.at as usize;
			let numbers = offset + (start - first) * lanes..offset + (end - first) * lanes;

			if !target.is_halves && lanes == N {
				each(start, self.floats[numbers].as_chunks().0);
				continue;
			}

			let blocks = numbers
				.step_by(BLOCK * lanes)
				.zip((start..end).step_by(BLOCK));

			for (chunk_offset, vertex) in blocks {
				let count = BLOCK.min(end - vertex);
				let mut block = [[0.0; N]; BLOCK];
				self.read(target, chunk_offset, &mut block[..count]);
				each(vertex, &block[..count]);
			}
		}
	}

	/// Reads the numbers of some vertices in a row, which start at `offset`.
	fn read(&self, target: Target, offset: usize, block: &mut [[f32; N]]) {
		let lanes = usize::from(target.lanes);
		let numbers = offset..offset + block.len() * lanes;

		if lanes == N {
			self.halves[numbers].convert_to_f32_slice(block.as_flattened_mut());

			return;
		}

		let mut narrow = [[0.0; 3]; BLOCK];
		let narrow = &mut narrow[..block.len()];

		if target.is_halves {
			self.halves[numbers].convert_to_f32_slice(narrow.as_flattened_mut());
		} else {
			narrow
				.as_flattened_mut()
				.copy_from_slice(&self.floats[numbers]);
		}

		for (wide, narrow) in block.iter_mut().zip(narrow) {
			wide[..3].copy_from_slice(narrow);
		}
	}

	/// What the target at `index` does to each of the first `count` vertices.
	pub fn whole(&self, index: usize, count: usize) -> Vec<[f32; N]> {
		let mut whole = vec![[0.0; N]; count];
		self.visit(index, 0..count, |first, deltas| {
			whole[first..][..deltas.len()].copy_from_slice(deltas);
		});
		whole
	}

	/// Gives back the memory that it has to grow into.
	pub fn shrink(&mut self) {
		self.all.shrink_to_fit();
		self.spans.shrink_to_fit();
		self.floats.shrink_to_fit();
		self.halves.shrink_to_fit();
	}

	/// How many bytes it takes up.
	#[cfg(test)]
	pub fn bytes(&self) -> usize {
		size_of_val(&self.all[..])
			+ size_of_val(&self.spans[..])
			+ size_of_val(&self.floats[..])
			+ size_of_val(&self.halves[..])
	}
}

fn is_moved(delta: &[f32]) -> bool {
	// A minus before a zero moves nothing either.
	delta.iter().any(|value| *value != 0.0)
}

/// Whether a half holds all of `value`.
fn is_half(value: f32) -> bool {
	// Not so for what is no number, which no number equals.
	f16::from_f32(value).to_f32() == value
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dice::Dice;

	/// Every number of `deltas`, with the zeros alike.
	fn bits<const N: usize>(deltas: &[[f32; N]]) -> Vec<u32> {
		let values = deltas.as_flattened().iter();
		values.map(|value| (value + 0.0).to_bits()).collect()
	}

	/// Checks that visiting `target` in chunks of `chunk_size` matches `deltas` bit for bit.
	fn assert_chunks_match<const N: usize>(
		targets: &Targets<N>,
		index: usize,
		deltas: &[[f32; N]],
		chunk_size: usize,
	) {
		let mut parts = vec![[0.0; N]; deltas.len()];

		for start in (0..deltas.len()).step_by(chunk_size) {
			let among = start..(start + chunk_size).min(deltas.len());
			let mut next = among.start;
			targets.visit(index, among.clone(), |first, moved| {
				assert!(first >= next && first + moved.len() <= among.end);
				next = first + moved.len();
				parts[first..next].copy_from_slice(moved);
			});
		}

		assert_eq!(bits(&parts), bits(deltas), "target {index} by {chunk_size}");
	}

	/// What a target with these numbers, in spans of all lengths, comes back as.
	fn assert_comes_back<const N: usize>(deltas: &[Vec<[f32; N]>]) -> Targets<N> {
		let mut targets = Targets::<N>::default();

		for deltas in deltas {
			targets.push(deltas);
		}

		assert_eq!(targets.len(), deltas.len());

		for (index, deltas) in deltas.iter().enumerate() {
			let whole = targets.whole(index, deltas.len());
			assert_eq!(bits(&whole), bits(deltas), "target {index}");

			// The same in parts, which start and end within spans.
			for size in [1, 7, 100] {
				assert_chunks_match(&targets, index, deltas, size);
			}
		}

		targets
	}

	/// Returns one lane's delta for `sample_target`, using `-0.0` when inactive.
	fn sample_lane(dice: &mut Dice, moves: bool, kind: usize, lane: usize, scale: f32) -> f32 {
		const VALUE_RANGE: u32 = 2001;
		let value = dice.roll(VALUE_RANGE) as f32 - 1000.0;
		let is_there = moves && (kind.is_multiple_of(2) || lane < 3);

		if is_there { value * scale } else { -0.0 }
	}

	/// Builds one synthetic morph target mixing half/float precision and 3/6 active lanes.
	fn sample_target(dice: &mut Dice, kind: usize) -> Vec<[f32; 6]> {
		const HALF_KINDS: usize = 6;
		const FLOAT_SCALE: f32 = 0.001;
		let toggle_period = [2, 9, 90][kind % 3];
		let scale = if kind < HALF_KINDS {
			1.0 / 1024.0
		} else {
			FLOAT_SCALE
		};

		let mut moves = false;

		(0..500)
			.map(|_| {
				// Spans from one vertex to hundreds.
				if dice.roll(toggle_period) == 0 {
					moves = !moves;
				}

				std::array::from_fn(|lane| sample_lane(dice, moves, kind, lane, scale))
			})
			.collect()
	}

	/// Verifies round-trip fidelity across half/float, 3/6-lane, empty, and full targets.
	#[test]
	fn a_target_comes_back_as_it_was() {
		const KIND_COUNT: usize = 12;
		let mut dice = Dice::new(3);
		let mut targets: Vec<_> = (0..KIND_COUNT)
			.map(|kind| sample_target(&mut dice, kind))
			.collect();

		// One that moves nothing, and one that moves it all.
		targets.push(vec![[0.0; 6]; 500]);
		targets.push(vec![[0.1; 6]; 500]);
		let kept = assert_comes_back(&targets);

		for (index, target) in kept.all.iter().enumerate().take(KIND_COUNT) {
			assert_eq!(target.is_halves, index < 6, "target {index}");
			assert_eq!(target.lanes, [6, 3][index % 2], "target {index}");
		}

		assert_eq!(kept.all[12].spans, [kept.all[11].spans[1]; 2]);
	}

	#[test]
	fn what_no_half_holds_stays_a_float() {
		for value in [0.1, 65_536.0, 1.0e-9, f32::MAX, 1.0 + 1.0 / 2048.0] {
			let kept = assert_comes_back(&[vec![[1.0; 9], [value; 9]]]);
			assert!(!kept.all[0].is_halves, "{value}");
		}

		for value in [-2.5, 65_504.0, 1.0 + 1.0 / 1024.0, f32::INFINITY] {
			let kept = assert_comes_back(&[vec![[1.0; 9], [value; 9]]]);
			assert!(kept.all[0].is_halves, "{value}");
		}

		let mut targets = Targets::<6>::default();
		targets.push(&[[f32::NAN; 6]]);
		assert!(targets.whole(0, 1)[0][0].is_nan());
	}

	#[test]
	fn only_what_moves_takes_up_memory() {
		let mut deltas = vec![[0.0; 6]; 10_000];
		deltas[2_000..3_000].fill([0.1; 6]);
		let mut targets = Targets::default();
		targets.push(&deltas);
		let header = size_of::<Target>() + size_of::<Span>();
		assert_eq!(targets.bytes(), header + 1_000 * 24);

		// Halves take half of it, and a target that turns nothing half of that.
		deltas[2_000..3_000].fill([0.5, 0.25, 0.0, 0.0, 0.0, 0.0]);
		let mut targets = Targets::default();
		targets.push(&deltas);
		assert_eq!(targets.bytes(), header + 1_000 * 6);
	}
}
