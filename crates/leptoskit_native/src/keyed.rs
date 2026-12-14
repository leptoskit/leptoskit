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

#[cfg(any(not(target_arch = "wasm32"), feature = "surface", feature = "guest"))]
use std::collections::HashMap;
use std::num::NonZeroU64;

#[cfg(any(not(target_arch = "wasm32"), feature = "surface", feature = "guest"))]
use crate::hash::FastHash;
#[cfg(any(not(target_arch = "wasm32"), feature = "surface", feature = "guest"))]
use crate::props::NativeKind;

/// A sibling key: the hash of what [`Element::key`](crate::Element::key) was
/// given. It is never zero, so an absent key takes no space.
pub(crate) type Key = NonZeroU64;

/// An element's key and whether its children recycle, in one word.
///
/// Elements are built, moved, and allocated by the thousand, and this keeps
/// them the size they were before keys. A key and a flag of their own added
/// 24 bytes, enough to move every list of one child into a slower size class
/// of the system allocator. The lowest bit says the children recycle and the
/// rest is the key, whose second bit is always set so that no key is zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Keying(u64);

impl Keying {
	/// The bit every key has.
	const KEYED: u64 = 0b10;
	/// The bit that says the children recycle.
	const RECYCLES: u64 = 0b01;

	/// The same, keyed by `hash`. Hashes that differ only in their two
	/// lowest bits make the same key, which for hashes is as rare as any
	/// other collision.
	#[must_use]
	pub(crate) const fn with_key(self, hash: u64) -> Self {
		Self((hash & !Self::RECYCLES) | Self::KEYED | (self.0 & Self::RECYCLES))
	}

	/// The same, with children that recycle.
	#[must_use]
	pub(crate) const fn with_recycling(self) -> Self {
		Self(self.0 | Self::RECYCLES)
	}

	/// The key, if the element has one.
	#[inline]
	pub(crate) const fn key(self) -> Option<Key> {
		Key::new(self.0 & !Self::RECYCLES)
	}

	/// Whether the element's children recycle.
	#[inline]
	pub(crate) const fn recycles(self) -> bool {
		self.0 & Self::RECYCLES != 0
	}
}

/// One child as matching sees it: its key and its widget kind.
#[cfg(any(not(target_arch = "wasm32"), feature = "surface", feature = "guest"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slot {
	pub key: Option<Key>,
	pub kind: NativeKind,
}

/// For each of `next`, the index in `previous` of the child it reuses, if
/// any. A previous child is reused at most once, and only by a child of its
/// own kind.
///
/// A keyed child reuses the previous child just past the last one reused
/// when it has the child's key, and otherwise the first previous child with
/// that key. A scrolled list keeps its rows in order, so nearly every row is
/// found at that first look; out-of-order keys are found by scanning, and
/// once the scans have read a few times as many children as there are, by a
/// map built then. In the native guest's interpreter, building that map for
/// every scrolled frame cost a twentieth of the frame.
#[cfg(any(not(target_arch = "wasm32"), feature = "surface", feature = "guest"))]
pub(crate) fn plan(previous: &[Slot], next: &[Slot], recycle: bool) -> Vec<Option<usize>> {
	// Most rebuilds keep every child where it was.
	if previous == next {
		return (0..next.len()).map(Some).collect();
	}

	let mut finder = Finder::new(previous);
	let mut claimed = vec![false; previous.len()];
	let mut reused: Vec<Option<usize>> = next
		.iter()
		.enumerate()
		.map(|(index, slot)| {
			let candidate = match slot.key {
				Some(key) => finder.find(key),
				None => previous
					.get(index)
					.filter(|old| old.key.is_none())
					.map(|_| index),
			};
			let found = candidate.filter(|&old| !claimed[old] && previous[old].kind == slot.kind);

			if let Some(old) = found {
				claimed[old] = true;
				finder.cursor = old + 1;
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

/// Finds previous children by key for [`plan`].
#[cfg(any(not(target_arch = "wasm32"), feature = "surface", feature = "guest"))]
struct Finder<'a> {
	previous: &'a [Slot],
	/// Where the next child is looked for first: just past the last child
	/// reused.
	cursor: usize,
	/// How many more previous children scans may read before a map is
	/// built instead.
	budget: usize,
	/// The first previous child with each key, once scans ran out.
	by_key: Option<HashMap<Key, usize, FastHash>>,
}

#[cfg(any(not(target_arch = "wasm32"), feature = "surface", feature = "guest"))]
impl<'a> Finder<'a> {
	fn new(previous: &'a [Slot]) -> Self {
		Self {
			previous,
			cursor: 0,
			budget: 4 * previous.len() + 16,
			by_key: None,
		}
	}

	fn find(&mut self, key: Key) -> Option<usize> {
		if self
			.previous
			.get(self.cursor)
			.is_some_and(|old| old.key == Some(key))
		{
			return Some(self.cursor);
		}

		if let Some(by_key) = &self.by_key {
			return by_key.get(&key).copied();
		}

		if let Some(budget) = self.budget.checked_sub(self.previous.len()) {
			self.budget = budget;
			return self.previous.iter().position(|old| old.key == Some(key));
		}

		let mut by_key =
			HashMap::with_capacity_and_hasher(self.previous.len(), FastHash::default());

		for (index, slot) in self.previous.iter().enumerate() {
			if let Some(key) = slot.key {
				by_key.entry(key).or_insert(index);
			}
		}

		let found = by_key.get(&key).copied();
		self.by_key = Some(by_key);
		found
	}
}

/// Which of `order`, the previous positions of the reused children in their
/// new order, can stay where they are: the longest run that is already
/// increasing. Every other child moves, so a reorder moves as few as it can.
#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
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
	use super::Key;
	use super::Keying;
	use super::Slot;
	use super::plan;
	use super::stable;
	use crate::props::NativeKind;

	fn key(key: u64) -> Option<Key> {
		Key::new(key)
	}

	fn keyed(keys: &[u64]) -> Vec<Slot> {
		keys.iter()
			.map(|&key| Slot {
				key: Key::new(key),
				kind: NativeKind::View,
			})
			.collect()
	}

	#[test]
	fn a_keying_holds_a_key_and_the_recycling_flag_apart() {
		let none = Keying::default();
		assert_eq!(none.key(), None);
		assert!(!none.recycles());

		// A zero hash still makes a key, and the flag survives either order.
		let zero = none.with_key(0);
		assert!(zero.key().is_some());
		assert!(!zero.recycles());
		assert_eq!(zero.with_recycling().key(), zero.key());
		assert!(zero.with_recycling().recycles());
		assert!(none.with_recycling().with_key(7).recycles());
		assert_eq!(
			none.with_recycling().with_key(7).key(),
			none.with_key(7).key()
		);
		assert_eq!(none.with_recycling().key(), None);

		// Hashes far apart stay apart.
		assert_ne!(none.with_key(4).key(), none.with_key(8).key());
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
				key: key(1),
				kind: NativeKind::View,
			},
			Slot {
				key: key(2),
				kind: NativeKind::Text,
			},
		];
		let next = vec![
			Slot {
				key: key(1),
				kind: NativeKind::Text,
			},
			Slot {
				key: key(3),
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
	fn rows_found_out_of_order_match_by_scan_and_by_map() {
		// Far more out-of-order keys than the scans may read: the map
		// takes over and finds the same rows.
		let previous: Vec<u64> = (1..=40).collect();
		let next: Vec<u64> = previous.iter().rev().copied().collect();
		let expected: Vec<Option<usize>> = (0..40).rev().map(Some).collect();
		assert_eq!(plan(&keyed(&previous), &keyed(&next), false), expected);

		// A key that is gone stays unmatched however it is looked for.
		let mut next = next;
		next[20] = 99;
		let mut expected = expected;
		expected[20] = None;
		assert_eq!(plan(&keyed(&previous), &keyed(&next), false), expected);
	}

	#[test]
	fn a_repeated_previous_key_hands_its_rows_out_in_order() {
		assert_eq!(
			plan(&keyed(&[1, 1, 2]), &keyed(&[1, 1]), false),
			[Some(0), Some(1)]
		);
		assert_eq!(
			plan(&keyed(&[2, 1, 1]), &keyed(&[1, 1, 2]), false),
			[Some(1), Some(2), Some(0)]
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
