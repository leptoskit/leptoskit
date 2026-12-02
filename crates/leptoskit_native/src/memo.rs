//! Which [`Element::memo`](crate::Element::memo) elements a render may skip.
//!
//! The native guest opens a render with the memoized elements its committed
//! tree holds. A `memo` call whose call site and dependencies hash to one of
//! them returns a stand-in instead of building, and the tree keeps the
//! committed subtree in its place. Everywhere else the set is empty and
//! every `memo` builds.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;

use crate::hash::FastHash;
use crate::props::NativeKind;

/// A committed memoized element a render may skip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Kept {
	/// The node that shows it.
	pub id: i64,
	/// Its kind and key, which the stand-in carries so it matches the node.
	pub kind: NativeKind,
	pub keying: crate::keyed::Keying,
	/// Whether a node beneath it binds a value, so keeping it re-enlists
	/// those nodes for refreshes.
	pub bound: bool,
}

/// The memoized elements a committed tree holds, by hash.
pub(crate) type Memos = HashMap<u64, Kept, FastHash>;

#[derive(Default)]
struct Render {
	/// The memoized elements the committed tree holds, lent for the render.
	kept: Memos,
	/// The hashes this render already handed a stand-in. A second element
	/// with the same hash is built, since only one can keep the node.
	claimed: HashSet<u64, FastHash>,
}

thread_local! {
	static RENDER: RefCell<Render> = RefCell::default();
}

/// The node to keep in place of building the element `hash` names, or
/// `None` to build it.
pub(crate) fn skip(hash: u64) -> Option<Kept> {
	RENDER.with_borrow_mut(|render| {
		let kept = *render.kept.get(&hash)?;
		render.claimed.insert(hash).then_some(kept)
	})
}

/// Opens a render that may skip the elements `kept` names.
///
/// The tree lends its map rather than copying it, so opening a render costs
/// the same however many memoized elements it holds.
#[cfg_attr(
	not(all(feature = "guest", any(target_arch = "wasm32", test))),
	allow(dead_code, reason = "only the wasm guest runtime skips elements")
)]
pub(crate) fn begin(kept: Memos) {
	RENDER.with_borrow_mut(|render| {
		render.kept = kept;
		render.claimed.clear();
	});
}

/// Stops handing out stand-ins, returning the map [`begin`] lent: the
/// elements built from here on, such as a region's children, are built in
/// full.
#[cfg_attr(
	not(all(feature = "guest", any(target_arch = "wasm32", test))),
	allow(dead_code, reason = "only the wasm guest runtime skips elements")
)]
pub(crate) fn close() -> Memos {
	RENDER.with_borrow_mut(|render| std::mem::take(&mut render.kept))
}

/// Whether this render handed `hash` a stand-in, so the subtree it names
/// must survive until the stand-in finds it.
#[cfg_attr(
	not(all(feature = "guest", any(target_arch = "wasm32", test))),
	allow(dead_code, reason = "only the wasm guest runtime skips elements")
)]
pub(crate) fn claimed(hash: u64) -> bool {
	RENDER.with_borrow(|render| render.claimed.contains(&hash))
}

/// Ends the render.
#[cfg_attr(
	not(all(feature = "guest", any(target_arch = "wasm32", test))),
	allow(dead_code, reason = "only the wasm guest runtime skips elements")
)]
pub(crate) fn end() {
	RENDER.with_borrow_mut(|render| render.claimed.clear());
}
