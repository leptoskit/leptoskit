//! Which [`Element::memo`](crate::Element::memo) elements a render may skip.
//!
//! The native guest opens a render with the memoized elements its committed
//! tree holds. A `memo` call whose call site and dependencies hash to one of
//! them returns a stand-in instead of building, and the tree keeps the
//! committed subtree in its place. A renderer that keeps what it showed,
//! such as the web renderer, opens a render the same way with [`keep`].
//! Everywhere else the set is empty and every `memo` builds.

use std::cell::RefCell;
use std::collections::HashMap;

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
	/// The render that last handed it a stand-in, or 0. A second element
	/// with its hash in that render is built, since only one can keep the
	/// node. Kept here rather than in a set of its own, a stand-in costs one
	/// probe of the map.
	pub claimed: u32,
}

/// The memoized elements a committed tree holds, by hash.
pub(crate) type Memos = HashMap<u64, Kept, FastHash>;

#[derive(Default)]
struct Render {
	/// The memoized elements the committed tree holds, lent for the render.
	kept: Memos,
	/// The number of the render under way, which [`Kept::claimed`] holds
	/// once the render hands that element a stand-in. Never 0.
	number: u32,
}

impl Render {
	/// Moves on to a new number, so no entry counts as claimed.
	fn advance(&mut self) {
		self.number = self.number.wrapping_add(1).max(1);
	}
}

crate::local::local! {
	static RENDER: RefCell<Render> = RefCell::new(Render {
		kept: HashMap::with_hasher(FastHash::new()),
		number: 0,
	});
}

/// A memoized element a renderer showed, which its next render may keep:
/// see [`Element::shown_memo`](crate::Element::shown_memo).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
	pub(crate) hash: u64,
	pub(crate) kind: NativeKind,
	pub(crate) keying: crate::keyed::Keying,
}

impl Shown {
	/// The hash of the element's call site and dependencies, the same as
	/// [`Element::memo_hash`](crate::Element::memo_hash).
	#[must_use]
	pub const fn hash(&self) -> u64 {
		self.hash
	}
}

/// Opens a render in which an [`Element::memo`](crate::Element::memo) call
/// that names one of `shown` returns a stand-in for it instead of building.
/// The renderer puts what it showed in the stand-in's place. Close the render
/// with [`release`] once the screen is built.
pub fn keep(shown: impl IntoIterator<Item = Shown>) {
	let mut kept = Memos::with_hasher(FastHash::new());
	kept.extend(shown.into_iter().map(|shown| {
		(
			shown.hash,
			Kept {
				id: 0,
				kind: shown.kind,
				keying: shown.keying,
				bound: false,
				claimed: 0,
			},
		)
	}));
	begin(kept);
}

/// Closes a render [`keep`] opened, so every `memo` builds again.
pub fn release() {
	close();
	end();
}

/// The node to keep in place of building the element `hash` names, or
/// `None` to build it.
///
/// Inline, so an app's `memo` calls, which are generic and so compiled in the
/// app's crate, look up their element without a call into this one: in the
/// guest's interpreter, the call and its returned copy cost about as much as
/// the lookup.
#[inline]
pub(crate) fn skip(hash: u64) -> Option<Kept> {
	RENDER.with_borrow_mut(|render| {
		let number = render.number;
		let kept = render.kept.get_mut(&hash)?;

		if kept.claimed == number {
			return None;
		}

		kept.claimed = number;
		Some(*kept)
	})
}

/// Opens a render that may skip the elements `kept` names.
///
/// The tree lends its map rather than copying it, so opening a render costs
/// the same however many memoized elements it holds.
#[cfg_attr(
	not(any(
		not(target_arch = "wasm32"),
		feature = "surface",
		all(feature = "guest", target_arch = "wasm32")
	)),
	allow(
		dead_code,
		reason = "only native surface and guest runtimes skip elements"
	)
)]
pub(crate) fn begin(kept: Memos) {
	RENDER.with_borrow_mut(|render| {
		render.kept = kept;
		render.advance();
	});
}

/// Stops handing out stand-ins, returning the map [`begin`] lent: the
/// elements built from here on, such as a region's children, are built in
/// full.
#[cfg_attr(
	not(any(
		not(target_arch = "wasm32"),
		feature = "surface",
		all(feature = "guest", target_arch = "wasm32")
	)),
	allow(
		dead_code,
		reason = "only native surface and guest runtimes skip elements"
	)
)]
pub(crate) fn close() -> Memos {
	RENDER.with_borrow_mut(|render| std::mem::take(&mut render.kept))
}

/// Whether this render handed `kept` a stand-in, so the subtree it names
/// must survive until the stand-in finds it.
#[cfg_attr(
	not(all(feature = "guest", any(target_arch = "wasm32", test))),
	allow(dead_code, reason = "only the wasm guest runtime checks claimed memos")
)]
pub(crate) fn claimed(kept: &Kept) -> bool {
	RENDER.with_borrow(|render| kept.claimed == render.number)
}

/// Ends the render.
#[cfg_attr(
	not(any(
		not(target_arch = "wasm32"),
		feature = "surface",
		all(feature = "guest", target_arch = "wasm32")
	)),
	allow(
		dead_code,
		reason = "only native surface and guest runtimes skip elements"
	)
)]
pub(crate) fn end() {
	RENDER.with_borrow_mut(Render::advance);
}
