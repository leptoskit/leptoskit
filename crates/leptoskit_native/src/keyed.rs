//! Which previous child each new child of a rebuilt element reuses.
//!
//! The guest's retained tree and the surface's committed tree both match a
//! rebuilt element's children against the children it had. Unkeyed children
//! match by position, as they always have. A child with a
//! [`key`](crate::Element::key) keeps the previous child with the same key
//! wherever it moved, so a list that scrolls or gains a row at the top moves
//! its rows instead of rewriting each one with its neighbour's content. An
//! element that [recycles its children](crate::Element::recycle_children)
//! also hands the rows that left to the rows that arrived, as a recycling
//! list does, so scrolling creates and deletes nothing.

use std::collections::HashMap;

use crate::hash::FastHash;
use crate::props::NativeKind;

/// One child as matching sees it: its key and its widget kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slot {
	pub key: Option<u64>,
	pub kind: NativeKind,
}

/// For each of `next`, the index in `previous` of the child it reuses, if
/// any. A previous child is reused at most once, and only by a child of its
/// own kind.
pub(crate) fn plan(previous: &[Slot], next: &[Slot], recycle: bool) -> Vec<Option<usize>> {
	// Most rebuilds keep every child where it was.
	if previous == next {
		return (0..next.len()).map(Some).collect();
	}

	let mut by_key: HashMap<u64, usize, FastHash> =
		HashMap::with_capacity_and_hasher(previous.len(), FastHash::default());

	for (index, slot) in previous.iter().enumerate() {
		if let Some(key) = slot.key {
			by_key.entry(key).or_insert(index);
		}
	}

	let mut claimed = vec![false; previous.len()];
	let mut reused: Vec<Option<usize>> = next
		.iter()
		.enumerate()
		.map(|(index, slot)| {
			let candidate = match slot.key {
				Some(key) => by_key.remove(&key),
				None => {
					previous
						.get(index)
						.filter(|old| old.key.is_none())
						.map(|_| index)
				}
			};
			let found = candidate.filter(|&old| !claimed[old] && previous[old].kind == slot.kind);

			if let Some(old) = found {
				claimed[old] = true;
			}

			found
		})
		.collect();

	if recycle {
		let mut spare = (0..previous.len()).filter(|&old| !claimed[old]).peekable();

		if spare.peek().is_some() {
			let mut spare: Vec<usize> = spare.collect();

			for (slot, reuse) in next.iter().zip(reused.iter_mut()) {
				if reuse.is_some() {
					continue;
				}

				if let Some(position) = spare
					.iter()
					.position(|&old| previous[old].kind == slot.kind)
				{
					*reuse = Some(spare.remove(position));
				}
			}
		}
	}

	reused
}

/// Which of `order`, the previous positions of the reused children in their
/// new order, can stay where they are: the longest run that is already
/// increasing. Every other child moves, so a reorder moves as few as it can.
pub(crate) fn stable(order: &[usize]) -> Vec<bool> {
	// Patience sorting: `tails[k]` is the index in `order` ending the best
	// increasing run of length `k + 1` found so far.
	let mut tails: Vec<usize> = Vec::new();
	let mut before = vec![usize::MAX; order.len()];

	for (index, &value) in order.iter().enumerate() {
		let length = tails.partition_point(|&tail| order[tail] < value);

		if length > 0 {
			before[index] = tails[length - 1];
		}

		if length == tails.len() {
			tails.push(index);
		} else {
			tails[length] = index;
		}
	}

	let mut keep = vec![false; order.len()];
	let mut cursor = tails.last().copied();

	while let Some(index) = cursor {
		keep[index] = true;
		cursor = (before[index] != usize::MAX).then(|| before[index]);
	}

	keep
}

#[cfg(test)]
mod tests {
	use super::Slot;
	use super::plan;
	use super::stable;
	use crate::props::NativeKind;

	fn keyed(keys: &[u64]) -> Vec<Slot> {
		keys.iter()
			.map(|&key| {
				Slot {
					key: Some(key),
					kind: NativeKind::View,
				}
			})
			.collect()
	}

	fn unkeyed(kinds: &[NativeKind]) -> Vec<Slot> {
		kinds.iter().map(|&kind| Slot { key: None, kind }).collect()
	}

	#[test]
	fn unchanged_children_keep_their_positions() {
		let children = keyed(&[1, 2, 3]);
		assert_eq!(
			plan(&children, &children, false),
			[Some(0), Some(1), Some(2)]
		);
	}

	#[test]
	fn keyed_children_follow_their_keys() {
		// A window that scrolled by one: two rows stay, one leaves, one
		// arrives.
		assert_eq!(
			plan(&keyed(&[1, 2, 3]), &keyed(&[2, 3, 4]), false),
			[Some(1), Some(2), None]
		);
		// Reversed rows each keep their node.
		assert_eq!(
			plan(&keyed(&[1, 2, 3]), &keyed(&[3, 2, 1]), false),
			[Some(2), Some(1), Some(0)]
		);
	}

	#[test]
	fn a_recycling_parent_hands_rows_that_left_to_rows_that_arrived() {
		assert_eq!(
			plan(&keyed(&[1, 2, 3]), &keyed(&[2, 3, 4]), true),
			[Some(1), Some(2), Some(0)]
		);
		// A jump replaces every row and reuses every node.
		assert_eq!(
			plan(&keyed(&[1, 2, 3]), &keyed(&[7, 8, 9]), true),
			[Some(0), Some(1), Some(2)]
		);
	}

	#[test]
	fn reuse_needs_the_same_kind() {
		let previous = vec![
			Slot {
				key: Some(1),
				kind: NativeKind::View,
			},
			Slot {
				key: Some(2),
				kind: NativeKind::Text,
			},
		];
		let next = vec![
			Slot {
				key: Some(1),
				kind: NativeKind::Text,
			},
			Slot {
				key: Some(3),
				kind: NativeKind::View,
			},
		];
		// Key 1 changed kind, so nothing matches by key; recycling then gives
		// key 1 the spare `Text` and key 3 the spare `View`.
		assert_eq!(plan(&previous, &next, false), [None, None]);
		assert_eq!(plan(&previous, &next, true), [Some(1), Some(0)]);
	}

	#[test]
	fn unkeyed_children_match_by_position() {
		let previous = unkeyed(&[NativeKind::View, NativeKind::Text]);
		let next = unkeyed(&[NativeKind::View, NativeKind::View, NativeKind::Text]);
		assert_eq!(plan(&previous, &next, false), [Some(0), None, None]);
	}

	#[test]
	fn a_repeated_key_builds_its_second_child_afresh() {
		assert_eq!(
			plan(&keyed(&[1, 2]), &keyed(&[1, 1, 2]), false),
			[Some(0), None, Some(1)]
		);
	}

	#[test]
	fn the_longest_increasing_run_stays() {
		// The row that recycled from the top to the bottom is the only move.
		assert_eq!(stable(&[1, 2, 0]), [true, true, false]);
		assert_eq!(stable(&[0, 1, 2]), [true, true, true]);
		assert_eq!(stable(&[2, 1, 0]).iter().filter(|&&keep| keep).count(), 1);
		assert_eq!(stable(&[3, 0, 1, 2]), [false, true, true, true]);
		assert_eq!(stable(&[]), Vec::<bool>::new());
	}
}
