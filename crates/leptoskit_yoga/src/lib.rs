//! <!-- {=yogaSummary|trim|linePrefix:"//! ":true} -->
//!
//! `leptoskit_native` calls it for every commit; backends only apply the frames it returns.
//! It is also usable on its own when a Rust tool needs React Native-style layout or a CSS
//! grid implementation without a browser.
//!
//! <!-- {/yogaSummary} -->
//!
//! The engine implements the CSS box model that native apps actually use:
//! flexbox (the React Native layout system) and CSS grid, sharing one style
//! struct and one measurement pipeline. It is written against an arena rather
//! than a tree of pointers, so a whole interface lives in a single `Vec`.
//! Every node caches its results by input constraints: a relayout re-runs only
//! the dirty path (a changed node and its ancestors) and clean nodes whose
//! constraints changed, while clean subtrees laid out under the same
//! constraints are reused as they are.
//!
//! The entry point is [`Yoga::calculate_layout`]; results are read back with
//! [`Yoga::layout`].
//!
//! ```no_run
//! use leptoskit_yoga::AvailableSpace;
//! use leptoskit_yoga::Size;
//! use leptoskit_yoga::Style;
//! use leptoskit_yoga::Yoga;
//!
//! let mut tree = Yoga::new();
//! let root = tree.create_node();
//! tree.set_style(
//! 	root,
//! 	Style {
//! 		width: leptoskit_yoga::Dimension::Points(320.0),
//! 		height: leptoskit_yoga::Dimension::Points(240.0),
//! 		..Style::default()
//! 	},
//! );
//! let child = tree.create_node();
//! tree.set_style(
//! 	child,
//! 	Style {
//! 		flex_grow: 1.0,
//! 		..Style::default()
//! 	},
//! );
//! tree.insert_child(root, child, 0);
//! tree.calculate_layout(
//! 	root,
//! 	Size {
//! 		width: AvailableSpace::Definite(320.0),
//! 		height: AvailableSpace::Definite(240.0),
//! 	},
//! );
//! assert_eq!(tree.layout(child).height, 240.0);
//! ```
#![doc(
	html_logo_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/icon.svg"
)]
#![doc(
	html_favicon_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/mark.svg"
)]

#[cfg(any(not(target_arch = "wasm32"), feature = "solver"))]
mod flexbox;
#[cfg(any(not(target_arch = "wasm32"), feature = "solver"))]
mod grid;
mod layout_unit;
mod packed;
#[cfg(any(not(target_arch = "wasm32"), feature = "solver"))]
mod solver;
mod style;

#[cfg(any(not(target_arch = "wasm32"), feature = "solver"))]
pub use solver::Yoga;
#[cfg(any(not(target_arch = "wasm32"), feature = "solver"))]
use solver::*;

use std::sync::Arc;

pub use packed::PackedStyleError;
pub use style::Align;
pub use style::AvailableSpace;
pub use style::BoxSizing;
pub use style::Dimension;
pub use style::Direction;
pub use style::Display;
pub use style::FlexDirection;
pub use style::FlexWrap;
pub use style::GridAutoFlow;
pub use style::GridLine;
pub use style::GridPlacement;
pub use style::GridStyle;
pub use style::JustifyContent;
pub use style::MinMax;
pub use style::Overflow;
pub use style::PositionType;
pub use style::Rect;
pub use style::Size;
pub use style::Style;
pub use style::TrackSizing;
pub use style::minmax;

/// A generational handle to a node inside a [`Yoga`] arena.
///
/// The low 32-bit `index` addresses dense per-node arrays in O(1), while the
/// 32-bit `generation` distinguishes recycled slots from stale handles across
/// up to four billion reuses per slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId {
	index: u32,
	generation: u32,
}

impl NodeId {
	/// The node's dense slot index in the arena.
	#[inline]
	#[must_use]
	pub const fn index(self) -> usize {
		self.index as usize
	}

	/// The slot's reuse generation, incremented each time the slot is freed.
	#[inline]
	#[must_use]
	pub const fn generation(self) -> u32 {
		self.generation
	}
}

#[cfg(feature = "serde")]
impl serde::Serialize for NodeId {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.serialize_u64(u64::from(self.index))
	}
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for NodeId {
	fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		let index = u32::deserialize(deserializer)?;
		Ok(Self {
			index,
			generation: 0,
		})
	}
}

/// The result of layout for one node.
///
/// Coordinates are relative to the parent's border-box origin, matching the
/// React Native layout metrics that platform backends consume.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Layout {
	/// The node's index among its parent's in-flow flex or grid items, in
	/// document order after `display: contents` boxes are flattened. Zero for
	/// out-of-flow (absolute or fixed) nodes and for the layout root.
	pub order: u32,
	/// Offset from the parent's left border edge.
	pub x: f32,
	/// Offset from the parent's top border edge.
	pub y: f32,
	/// The final border-box width.
	pub width: f32,
	/// The final border-box height.
	pub height: f32,
	/// The union of the children's border boxes, for scroll views.
	pub content_width: f32,
	/// The union of the children's border boxes along the block axis.
	pub content_height: f32,
}

/// A text (or other intrinsic-content) measurement callback.
///
/// Measurement functions must be pure: the engine caches results and assumes
/// the same inputs always produce the same output.
pub type MeasureFunc = Arc<dyn Fn(Size<AvailableSpace>) -> Size<f32> + Send + Sync>;

pub(crate) fn finite(value: f32) -> f32 {
	if value.is_finite() { value } else { 0.0 }
}
