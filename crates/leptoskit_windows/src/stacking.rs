//! Which of several sibling windows goes in front.
//!
//! Windows has one order for three things: what covers what, where Tab goes
//! next, and what a screen reader reads next. Reading wants the first element
//! in front, and painting wants a later element to cover an earlier one. Both
//! are possible, because siblings rarely overlap: only those that do keep the
//! painter's order.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Left, top, right, and bottom, in layout units.
pub(crate) type Bounds = [f32; 4];

/// Neighbours that share an edge can meet a rounding error past it.
const SLACK: f32 = 0.5;

fn overlap(a: &Bounds, b: &Bounds) -> bool {
	a[2].min(b[2]) - a[0].max(b[0]) > SLACK && a[3].min(b[3]) - a[1].max(b[1]) > SLACK
}

/// The order of siblings from the front window to the back one: the order of
/// the elements, except that an element goes behind the later ones that cover
/// a part of it.
pub(crate) fn front_to_back(siblings: &[Bounds]) -> Vec<usize> {
	// How many windows each one still has to wait for, and who waits for it.
	let mut waits = vec![0_usize; siblings.len()];
	let mut waiting = vec![Vec::new(); siblings.len()];
	let mut around = [
		f32::INFINITY,
		f32::INFINITY,
		f32::NEG_INFINITY,
		f32::NEG_INFINITY,
	];

	for (over, bounds) in siblings.iter().enumerate() {
		// A row or a column never gets past this test, so it costs one look
		// at each element.
		if overlap(&around, bounds) {
			for (under, earlier) in siblings[..over].iter().enumerate() {
				if overlap(earlier, bounds) {
					waits[under] += 1;
					waiting[over].push(under);
				}
			}
		}

		around = [
			around[0].min(bounds[0]),
			around[1].min(bounds[1]),
			around[2].max(bounds[2]),
			around[3].max(bounds[3]),
		];
	}

	let mut ready = (0..siblings.len())
		.filter(|index| waits[*index] == 0)
		.map(Reverse)
		.collect::<BinaryHeap<_>>();
	let mut order = Vec::with_capacity(siblings.len());

	while let Some(Reverse(index)) = ready.pop() {
		order.push(index);

		for under in &waiting[index] {
			waits[*under] -= 1;

			if waits[*under] == 0 {
				ready.push(Reverse(*under));
			}
		}
	}

	order
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn siblings_side_by_side_are_read_in_their_order() {
		assert_eq!(front_to_back(&[]), [0_usize; 0]);
		let column = [
			[0.0, 0.0, 100.0, 20.0],
			[0.0, 20.0, 100.0, 40.0],
			// Rounding can put an edge a little past the one before it.
			[0.0, 39.9, 100.0, 60.0],
		];
		assert_eq!(front_to_back(&column), [0, 1, 2]);
		let grid = [
			[0.0, 0.0, 50.0, 20.0],
			[50.0, 0.0, 100.0, 20.0],
			[0.0, 20.0, 50.0, 40.0],
			[50.0, 20.0, 100.0, 40.0],
		];
		assert_eq!(front_to_back(&grid), [0, 1, 2, 3]);
	}

	#[test]
	fn an_element_goes_behind_the_later_ones_that_cover_it() {
		// A background, two lines of text over it, and a badge on the second.
		let card = [
			[0.0, 0.0, 100.0, 100.0],
			[10.0, 10.0, 90.0, 30.0],
			[10.0, 30.0, 90.0, 50.0],
			[80.0, 25.0, 95.0, 40.0],
		];
		assert_eq!(front_to_back(&card), [3, 1, 2, 0]);
	}

	#[test]
	fn an_element_without_a_size_covers_nothing() {
		let hidden = [
			[0.0, 0.0, 100.0, 20.0],
			[10.0, 10.0, 10.0, 10.0],
			[0.0, 20.0, 100.0, 40.0],
		];
		assert_eq!(front_to_back(&hidden), [0, 1, 2]);
	}
}
