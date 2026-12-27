//! The edges of one graph node: who reads a source, or what a subscriber
//! read.
//!
//! Most nodes have none or one, and few have many, but nothing stops an app
//! from having a thousand lists that follow one signal. Each of them
//! unsubscribes and subscribes again when it runs, so finding an edge by
//! looking at every other one makes a write cost the square of its readers.
//! A crowded list finds its edges by address instead.

use crate::graph::AnySource;
use crate::graph::AnySubscriber;
use crate::graph::SmallList;

/// The most edges that are looked through one by one.
const SCANNED: usize = 32;

/// Marks a free place in [`Places::table`].
const FREE: u32 = u32::MAX;

/// Stands for a removed edge in [`Places::addresses`]. No allocation is at
/// address zero.
const GAP: usize = 0;

/// A weak handle to one end of an edge, told apart by its address. A handle
/// keeps the address from being used again for as long as it is held.
pub(crate) trait Edge: Clone {
	fn address(&self) -> usize;
}

impl Edge for AnySource {
	fn address(&self) -> usize {
		self.0
	}
}

impl Edge for AnySubscriber {
	fn address(&self) -> usize {
		self.0
	}
}

/// Edges in the order they were added, each once.
pub(crate) enum EdgeList<T> {
	Few(SmallList<T>),
	Many(Box<Index<T>>),
}

impl<T> Default for EdgeList<T> {
	fn default() -> Self {
		Self::Few(SmallList::new())
	}
}

impl<T: Edge> EdgeList<T> {
	#[inline]
	pub(crate) fn is_empty(&self) -> bool {
		match self {
			Self::Few(edges) => edges.is_empty(),
			Self::Many(index) => index.places.live == 0,
		}
	}

	#[inline]
	pub(crate) fn len(&self) -> usize {
		match self {
			Self::Few(edges) => edges.len(),
			Self::Many(index) => index.places.live,
		}
	}

	#[inline]
	pub(crate) fn contains(&self, edge: &T) -> bool {
		match self {
			Self::Few(edges) => edges.any(|existing| existing.address() == edge.address()),
			Self::Many(index) => index.places.find(edge.address()).is_some(),
		}
	}

	/// Adds `edge` unless it is there already. Returns whether it was added.
	pub(crate) fn insert(&mut self, edge: T) -> bool {
		if self.contains(&edge) {
			return false;
		}

		match self {
			Self::Few(edges) if edges.len() < SCANNED => edges.push(edge),
			Self::Few(edges) => {
				*self = Self::Many(Box::new(Index::new(std::mem::take(edges), edge)));
			}
			Self::Many(index) => index.push(edge),
		}

		true
	}

	/// Removes `edge`. Returns whether it was there.
	pub(crate) fn remove(&mut self, edge: &T) -> bool {
		match self {
			Self::Few(edges) => {
				let before = edges.len();
				edges.retain(|existing| existing.address() != edge.address());
				edges.len() < before
			}
			Self::Many(index) => index.remove(edge.address()),
		}
	}

	pub(crate) fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
		match self {
			Self::Few(edges) => edges.retain(keep),
			Self::Many(index) => index.retain(&mut keep),
		}
	}

	/// Removes every edge, keeping the room a short list had.
	pub(crate) fn clear(&mut self) {
		match self {
			Self::Few(edges) => edges.clear(),
			Self::Many(_) => *self = Self::default(),
		}
	}

	pub(crate) fn for_each(&self, visit: impl FnMut(&T)) {
		match self {
			Self::Few(edges) => edges.as_slice().iter().for_each(visit),
			Self::Many(index) => index.slots.iter().flatten().for_each(visit),
		}
	}

	/// The edges now, for a caller that runs code which may change them.
	pub(crate) fn snapshot(&self) -> SmallList<T> {
		match self {
			Self::Few(edges) => edges.clone(),
			Self::Many(index) => SmallList::Many(index.slots.iter().flatten().cloned().collect()),
		}
	}

	/// Takes every edge out.
	pub(crate) fn take(&mut self) -> SmallList<T> {
		match std::mem::take(self) {
			Self::Few(edges) => edges,
			Self::Many(index) => SmallList::Many(index.slots.into_iter().flatten().collect()),
		}
	}
}

/// More edges than are quick to look through, found by their address.
pub(crate) struct Index<T> {
	/// The edges in the order they were added, with a gap where one was
	/// removed.
	slots: Vec<Option<T>>,
	places: Places,
}

impl<T: Edge> Index<T> {
	#[cold]
	#[inline(never)]
	fn new(edges: SmallList<T>, edge: T) -> Self {
		let mut index = Self {
			slots: edges.into_iter().map(Some).collect(),
			places: Places::default(),
		};
		index.push(edge);
		index
	}

	/// Closes the gaps, which moves the edges after them.
	fn close_gaps(&mut self) {
		self.slots.retain(Option::is_some);
		self.places.fill(
			&mut self
				.slots
				.iter()
				.map(|slot| slot.as_ref().map_or(GAP, Edge::address)),
		);
	}

	/// Adds an edge that is not there yet.
	#[inline(never)]
	fn push(&mut self, edge: T) {
		if self.places.is_full() {
			self.close_gaps();
		}

		self.places.push(edge.address());
		self.slots.push(Some(edge));
	}

	#[inline(never)]
	fn remove(&mut self, address: usize) -> bool {
		let Some(position) = self.places.remove(address) else {
			return false;
		};
		self.slots[position] = None;
		true
	}

	#[inline(never)]
	fn retain(&mut self, keep: &mut dyn FnMut(&T) -> bool) {
		let before = self.slots.len();
		self.slots
			.retain(|slot| slot.as_ref().is_some_and(&mut *keep));

		if self.slots.len() < before {
			self.close_gaps();
		}
	}
}

/// Where each address is in a list. It knows nothing of what the list holds,
/// so every kind of edge shares its code.
#[derive(Default)]
struct Places {
	/// The addresses in the list's order, [`GAP`] where one was removed.
	addresses: Vec<usize>,
	/// Positions in `addresses`, each at the first free place from the one
	/// its address hashes to. The length is a power of two, and at least half
	/// of the places are free. A place that leads to a gap stays taken until
	/// the gaps are closed, so it hides no address placed after it.
	table: Vec<u32>,
	live: usize,
}

impl Places {
	/// Whether the table has no room for another address until the gaps are
	/// closed.
	fn is_full(&self) -> bool {
		self.addresses.len() * 2 >= self.table.len()
	}

	/// Starts over with `addresses`, and room for as many more.
	fn fill(&mut self, addresses: &mut dyn ExactSizeIterator<Item = usize>) {
		let room = (addresses.len().max(SCANNED) * 4).next_power_of_two();
		self.addresses.clear();
		self.live = 0;
		self.table.clear();
		self.table.resize(room, FREE);

		for address in addresses {
			self.push(address);
		}
	}

	/// The place in the table that leads to `address`, or else the free one
	/// where it would go.
	fn place(&self, address: usize) -> usize {
		// The high bits of a multiplicative hash: allocations share their low
		// ones.
		const SEED: u32 = 0x9e37_79b9;
		let mixed = ((address >> 3) as u32).wrapping_mul(SEED);
		let mut place = (mixed >> (u32::BITS - self.table.len().trailing_zeros())) as usize;

		while self.table[place] != FREE && self.addresses[self.table[place] as usize] != address {
			place = (place + 1) & (self.table.len() - 1);
		}

		place
	}

	#[inline(never)]
	fn find(&self, address: usize) -> Option<usize> {
		let position = self.table[self.place(address)];
		(position != FREE).then_some(position as usize)
	}

	/// Lists an address that is not there yet.
	fn push(&mut self, address: usize) {
		let place = self.place(address);
		self.table[place] = self.addresses.len() as u32;
		self.addresses.push(address);
		self.live += 1;
	}

	fn remove(&mut self, address: usize) -> Option<usize> {
		let position = self.find(address)?;
		self.addresses[position] = GAP;
		self.live -= 1;
		Some(position)
	}
}

#[cfg(test)]
mod tests {
	use super::Edge;
	use super::EdgeList;
	use super::SCANNED;

	#[derive(Clone, Debug, PartialEq)]
	struct At(usize);

	impl Edge for At {
		fn address(&self) -> usize {
			self.0
		}
	}

	fn listed(edges: &EdgeList<At>) -> Vec<usize> {
		let mut listed = Vec::new();
		edges.for_each(|edge| listed.push(edge.0));
		assert_eq!(listed.len(), edges.len());
		assert_eq!(listed.is_empty(), edges.is_empty());
		assert_eq!(
			edges.snapshot().into_iter().collect::<Vec<_>>(),
			listed.iter().copied().map(At).collect::<Vec<_>>()
		);
		listed
	}

	/// The same edits to a list and to a plain vector leave the same edges in
	/// the same order, on both sides of the point where the list is indexed.
	#[test]
	fn a_list_keeps_its_edges_in_order_however_many_there_are() {
		let mut edges = EdgeList::default();
		let mut expected: Vec<usize> = Vec::new();
		// A fixed sequence that adds more than it removes, then the reverse.
		let mut random = 7_u32;

		for step in 0..4_000 {
			random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
			let address = 0x1000 + (random >> 16) as usize % 600 * 16;
			let removing = (random >> 8) & 3 < if step < 2_000 { 1 } else { 3 };
			let present = expected.contains(&address);
			assert_eq!(edges.contains(&At(address)), present);

			if removing {
				assert_eq!(edges.remove(&At(address)), present);
				expected.retain(|&other| other != address);
			} else {
				assert_eq!(edges.insert(At(address)), !present);

				if !present {
					expected.push(address);
				}
			}

			if step % 97 == 0 {
				assert_eq!(listed(&edges), expected);
			}
		}

		assert_eq!(listed(&edges), expected);
		edges.retain(|edge| edge.0 % 32 == 0);
		expected.retain(|address| address % 32 == 0);
		assert_eq!(listed(&edges), expected);
		assert_eq!(
			edges
				.take()
				.into_iter()
				.map(|edge| edge.0)
				.collect::<Vec<_>>(),
			expected
		);
		assert_eq!(listed(&edges), []);
	}

	/// Readers that subscribe again in turn, as lists following one signal do
	/// when it changes, leave no gaps behind to look through.
	#[test]
	fn edges_replaced_in_turn_take_no_more_room() {
		let mut edges = EdgeList::default();
		let count = SCANNED * 40;

		for address in 0..count {
			edges.insert(At(0x1000 + address * 8));
		}

		for _ in 0..50 {
			for address in 0..count {
				assert!(edges.remove(&At(0x1000 + address * 8)));
				assert!(edges.insert(At(0x1000 + address * 8)));
			}
		}

		assert_eq!(
			listed(&edges),
			(0..count).map(|at| 0x1000 + at * 8).collect::<Vec<_>>()
		);
		let EdgeList::Many(index) = &edges else {
			panic!("{count} edges are indexed");
		};
		assert!(index.slots.len() <= count * 2, "{}", index.slots.len());
		let places = index.places.table.len();
		assert!(places <= count * 8, "{places}");
		edges.clear();
		assert!(edges.is_empty());
	}
}
