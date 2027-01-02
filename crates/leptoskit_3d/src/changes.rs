//! What changed in a scene since it was last drawn, so that drawing it costs
//! what moved and not what is there.

use std::collections::HashMap;
use std::hash::BuildHasher;
use std::hash::Hasher;
use std::hash::RandomState;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use crate::protocol::NodeId;

/// Nodes by id.
pub(crate) type NodeMap<T> = HashMap<NodeId, T, IdHash>;

/// Hashes a [`NodeId`] in a few instructions, which following a scene's changes
/// does several times for each. A guest chooses its ids, so each map mixes them
/// with a number the guest cannot know.
#[derive(Clone, Debug)]
pub(crate) struct IdHash(u64);

impl Default for IdHash {
	fn default() -> Self {
		Self(RandomState::new().hash_one(0))
	}
}

impl BuildHasher for IdHash {
	type Hasher = IdHasher;

	fn build_hasher(&self) -> IdHasher {
		IdHasher(self.0)
	}
}

pub(crate) struct IdHasher(u64);

impl Hasher for IdHasher {
	fn finish(&self) -> u64 {
		self.0
	}

	fn write(&mut self, bytes: &[u8]) {
		for byte in bytes {
			self.write_u32(u32::from(*byte));
		}
	}

	fn write_u32(&mut self, id: u32) {
		// The halves of the product between them mix every bit of the id.
		let product = u128::from(self.0 ^ u64::from(id)) * 0x9e37_79b9_7f4a_7c15;
		self.0 = (product as u64) ^ ((product >> 64) as u64);
	}
}

/// Whoever draws a scene and keeps something for each of its nodes.
///
/// A scene knows one viewer at a time. When another asks what changed, the
/// scene is that one's from then on, and the first has to look at every node
/// when it asks again. Two that ask in each frame would both start over in each
/// frame. So whatever else needs to know what moved should read it from the one
/// that asks: a renderer lists it in `Kept::changed`.
#[derive(Debug, Default)]
pub(crate) struct Viewer(u64);

impl Viewer {
	/// Whether it has asked a scene what changed.
	pub(crate) const fn has_looked(&self) -> bool {
		self.0 != 0
	}
}

/// The nodes that may look different since the scene's viewer last asked.
#[derive(Debug, Default)]
pub(crate) struct Redraws {
	/// The [`Viewer`] that knows all but `nodes`, 0 for none.
	viewer: u64,
	nodes: Vec<NodeId>,
}

impl Redraws {
	/// Whether anyone would ask about a node that changes.
	pub(crate) const fn is_watched(&self) -> bool {
		self.viewer != 0
	}

	/// Adds a node, removed ones included. `most` is how many are worth listing:
	/// past that, a viewer that has not asked for so long may start over.
	pub(crate) fn push(&mut self, node: NodeId, most: usize) {
		if self.nodes.len() < most {
			self.nodes.push(node);
		} else {
			*self = Self::default();
		}
	}

	/// Puts the nodes that changed since `viewer` last asked in `changed`.
	///
	/// Returns `false` when it has to look at every node instead: it is not the
	/// viewer that asked last, or has looked at another scene since.
	pub(crate) fn take(&mut self, viewer: &mut Viewer, changed: &mut Vec<NodeId>) -> bool {
		static NEXT: AtomicU64 = AtomicU64::new(1);

		changed.clear();
		std::mem::swap(&mut self.nodes, changed);

		if self.is_watched() && self.viewer == viewer.0 {
			return true;
		}

		// Unlike either had, so neither a scene seen before nor a viewer that has
		// moved on matches by mistake.
		viewer.0 = NEXT.fetch_add(1, Ordering::Relaxed);
		self.viewer = viewer.0;
		changed.clear();
		false
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn asked(redraws: &mut Redraws, viewer: &mut Viewer) -> Option<Vec<NodeId>> {
		let mut nodes = vec![NodeId(99)];
		redraws.take(viewer, &mut nodes).then_some(nodes)
	}

	#[test]
	fn a_viewer_hears_what_changed_since_it_asked() {
		let (mut scene, mut viewer) = (Redraws::default(), Viewer::default());
		assert!(!scene.is_watched());
		assert_eq!(asked(&mut scene, &mut viewer), None);
		assert!(scene.is_watched());
		assert_eq!(asked(&mut scene, &mut viewer), Some(vec![]));

		scene.push(NodeId(3), 8);
		scene.push(NodeId(1), 8);
		assert_eq!(
			asked(&mut scene, &mut viewer),
			Some(vec![NodeId(3), NodeId(1)])
		);
		assert_eq!(asked(&mut scene, &mut viewer), Some(vec![]));
	}

	#[test]
	fn a_viewer_starts_over_on_another_scene_and_when_it_comes_back() {
		let (mut first, mut second) = (Redraws::default(), Redraws::default());
		let (mut viewer, mut other) = (Viewer::default(), Viewer::default());
		assert_eq!(asked(&mut first, &mut viewer), None);
		assert_eq!(asked(&mut second, &mut viewer), None);
		assert_eq!(asked(&mut first, &mut viewer), None);
		assert_eq!(asked(&mut first, &mut other), None);
		assert_eq!(asked(&mut first, &mut viewer), None);
		assert_eq!(asked(&mut first, &mut viewer), Some(vec![]));
	}

	#[test]
	fn a_list_nobody_takes_is_dropped() {
		let (mut scene, mut viewer) = (Redraws::default(), Viewer::default());
		asked(&mut scene, &mut viewer);

		for id in 0..4 {
			scene.push(NodeId(id), 4);
			assert!(scene.is_watched());
		}

		scene.push(NodeId(4), 4);
		assert!(!scene.is_watched());
		assert_eq!(asked(&mut scene, &mut viewer), None);
	}

	#[test]
	fn ids_in_a_row_land_apart() {
		let hash = IdHash::default();
		let mut low: Vec<u64> = (0..1024_u32)
			.map(|id| hash.hash_one(NodeId(id)) % 1024)
			.collect();
		low.sort_unstable();
		low.dedup();
		// Chance fills 1 - 1/e of them, 647.
		assert!(low.len() > 550, "{} of 1024", low.len());
	}
}
