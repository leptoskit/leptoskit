//! Style properties understood by the layout engine.
//!
//! The types mirror the CSS box model closely enough that a stylesheet or a
//! React-Native-style `StyleSheet.create` call maps onto them one-to-one, while
//! staying `Copy` where possible so a whole [`Style`] is cheap to move around.

use core::fmt;

/// A single edge rectangle: insets, margins, padding, or borders.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Rect<T> {
	/// The top edge.
	pub top: T,
	/// The right edge.
	pub right: T,
	/// The bottom edge.
	pub bottom: T,
	/// The left edge.
	pub left: T,
}

impl<T> Rect<T> {
	/// Builds a rect from a function of the edge name.
	pub fn new(f: impl Fn() -> T) -> Self
	where
		T: Clone,
	{
		let all = f();
		Self {
			top: all.clone(),
			right: all.clone(),
			bottom: all.clone(),
			left: all,
		}
	}

	/// Builds a rect with explicit values for each edge.
	pub const fn all_edges(top: T, right: T, bottom: T, left: T) -> Self {
		Self {
			top,
			right,
			bottom,
			left,
		}
	}
}

impl<T: Default> Default for Rect<T> {
	fn default() -> Self {
		Self {
			top: T::default(),
			right: T::default(),
			bottom: T::default(),
			left: T::default(),
		}
	}
}

impl<T: fmt::Display> fmt::Display for Rect<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			f,
			"(top: {}, right: {}, bottom: {}, left: {})",
			self.top, self.right, self.bottom, self.left
		)
	}
}

/// A width or height value.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Dimension {
	/// No constraint; the size comes from content or the layout algorithm.
	#[default]
	Auto,
	/// A fixed length in layout units (logical pixels).
	Points(f32),
	/// A fraction of the containing block's matching dimension: `0.5` is
	/// half of it and `1.0` all of it, as CSS's `50%` and `100%`.
	Percent(f32),
}

impl Dimension {
	/// Resolves the dimension against a definite containing block size.
	///
	/// Returns `None` when the dimension is `Auto` or the containing block is
	/// indefinite, which callers treat as "not specified".
	pub fn resolve(self, containing: Option<f32>) -> Option<f32> {
		match (self, containing) {
			(Self::Points(points), _) => Some(points),
			(Self::Percent(fraction), Some(total)) => {
				Some(crate::layout_unit::percent_of(total, fraction))
			}
			_ => None,
		}
	}

	/// Returns `true` when the dimension carries no information.
	pub fn is_auto(self) -> bool {
		matches!(self, Self::Auto)
	}
}

/// How a node's children flow inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Display {
	/// Standard flow, laid out with the flexbox algorithm.
	#[default]
	Flex,
	/// Standard flow, laid out with the CSS grid algorithm.
	Grid,
	/// The node generates no box; children participate in the parent's layout.
	Contents,
	/// The node and its subtree are skipped entirely.
	None,
}

/// The positioning scheme used for a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PositionType {
	/// In-flow, participating normally in flex or grid layout.
	#[default]
	Relative,
	/// Out-of-flow, positioned against the containing block's padding box.
	Absolute,
	/// Out-of-flow. Currently laid out exactly like [`PositionType::Absolute`],
	/// against the parent's padding box rather than the viewport.
	Fixed,
	/// In-flow during layout, then pinned inside its nearest scroll ancestor
	/// according to `inset` during scrolling and compositing.
	Sticky,
}

/// The writing direction of the layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Direction {
	/// The parent's direction, as an element without a `dir` attribute has on
	/// a web page.
	///
	/// The shared element tree replaces it with the parent's direction before
	/// layout, so a backend never sees it. The layout engine itself does not
	/// pass direction down: a node laid out with `Inherit` runs left to right.
	#[default]
	Inherit,
	/// Left to right.
	Ltr,
	/// Right to left.
	Rtl,
}

impl Direction {
	/// Whether text and rows run from the right edge.
	#[inline]
	#[must_use]
	pub const fn is_rtl(self) -> bool {
		matches!(self, Self::Rtl)
	}

	/// This direction, or `parent`'s where this one inherits it. The result
	/// is never [`Inherit`](Self::Inherit): with nothing to inherit, layout
	/// runs left to right.
	#[inline]
	#[must_use]
	pub const fn resolve(self, parent: Self) -> Self {
		match (self, parent) {
			(Self::Ltr, _) | (Self::Inherit, Self::Ltr | Self::Inherit) => Self::Ltr,
			(Self::Rtl, _) | (Self::Inherit, Self::Rtl) => Self::Rtl,
		}
	}
}

/// The main axis of a flex container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum FlexDirection {
	/// Main axis runs left to right (or right to left under `Rtl`).
	#[default]
	Row,
	/// Main axis runs right to left (or left to right under `Rtl`).
	RowReverse,
	/// Main axis runs top to bottom.
	Column,
	/// Main axis runs bottom to top.
	ColumnReverse,
}

impl FlexDirection {
	/// Returns `true` when the main axis is horizontal.
	pub fn is_row(self) -> bool {
		matches!(self, Self::Row | Self::RowReverse)
	}

	/// Returns `true` when the main axis runs against the writing direction.
	pub fn is_reverse(self) -> bool {
		matches!(self, Self::RowReverse | Self::ColumnReverse)
	}
}

/// Distribution of items along the main axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum JustifyContent {
	/// Items pack toward the start of the main axis.
	#[default]
	FlexStart,
	/// Items pack toward the end of the main axis.
	FlexEnd,
	/// Items pack toward the center of the main axis.
	Center,
	/// Free space is distributed between items.
	SpaceBetween,
	/// Free space is distributed around items.
	SpaceAround,
	/// Free space is distributed evenly, including before the first and after
	/// the last item.
	SpaceEvenly,
}

/// Alignment along the cross axis, for items and lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Align {
	/// Defers to the parent's `align_items`; only valid for `align_self`.
	#[default]
	Auto,
	/// Pack toward the start of the cross axis.
	FlexStart,
	/// Pack toward the end of the cross axis.
	FlexEnd,
	/// Pack toward the center of the cross axis.
	Center,
	/// Fill the available cross space.
	Stretch,
	/// Align the first baselines; falls back to `FlexStart` in this engine.
	Baseline,
	/// Free space between items; only meaningful for `align_content`.
	SpaceBetween,
	/// Free space around items; only meaningful for `align_content`.
	SpaceAround,
	/// Free space evenly; only meaningful for `align_content`.
	SpaceEvenly,
}

impl Align {
	/// Resolves an `align_self` value against the container's `align_items`.
	#[must_use]
	pub fn resolve_self(self, parent_items: Align) -> Self {
		if self == Self::Auto {
			parent_items
		} else {
			self
		}
	}
}

/// Whether flex items wrap onto multiple lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum FlexWrap {
	/// All items stay on one line.
	#[default]
	NoWrap,
	/// Items wrap onto new lines in the cross direction.
	Wrap,
	/// Items wrap onto new lines in the reverse cross direction.
	WrapReverse,
}

/// How content that overflows the content box is treated.
///
/// The engine always lays out overflow content; the value is carried through so
/// the platform backend can clip or add scroll affordances.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Overflow {
	/// Overflow is painted outside the box.
	#[default]
	Visible,
	/// Overflow is clipped to the box.
	Hidden,
	/// Overflow is clipped and scrollable.
	Scroll,
}

/// Which box the `width` and `height` properties size.
///
/// The selected box also applies to min/max constraints, flex basis, and the
/// preferred aspect ratio. Layout results always report border-box sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum BoxSizing {
	/// `width` sizes the border box; padding and border eat into the content.
	#[default]
	BorderBox,
	/// `width` sizes the content box; padding and border add onto it.
	ContentBox,
}

/// A two-dimensional size.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Size<T> {
	/// The inline size.
	pub width: T,
	/// The block size.
	pub height: T,
}

impl<T> Size<T> {
	/// Builds a size from a width and a height.
	pub const fn new(width: T, height: T) -> Self {
		Self { width, height }
	}

	/// Maps both dimensions through a function.
	#[must_use]
	pub fn map<U>(self, f: impl Fn(T) -> U) -> Size<U> {
		Size::new(f(self.width), f(self.height))
	}
}

/// What the layout algorithm knows about one axis of available space.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum AvailableSpace {
	/// A definite size, in layout units.
	Definite(f32),
	/// Only the min-content contribution is available.
	MinContent,
	/// The max-content contribution is available.
	#[default]
	MaxContent,
}

impl AvailableSpace {
	/// The definite size, if known.
	pub fn definite(self) -> Option<f32> {
		match self {
			Self::Definite(value) => Some(value),
			_ => None,
		}
	}
}

/// A track sizing function for grid rows and columns.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TrackSizing {
	/// Sized by the largest min-content contribution of items in the track.
	#[default]
	Auto,
	/// A fixed length.
	Points(f32),
	/// A percentage of the grid container's matching dimension.
	Percent(f32),
	/// A share of the leftover space; `1fr` divides the free space evenly.
	Fraction(f32),
	/// A floor and ceiling on an inner sizing function.
	MinMax(Box<MinMax>),
}

/// The bounds of a `minmax()` track sizing function.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MinMax {
	/// The smallest the track may be.
	pub min: TrackSizing,
	/// The largest the track may be.
	pub max: TrackSizing,
}

/// A minmax track between fixed bounds.
pub fn minmax(min: f32, max: f32) -> TrackSizing {
	TrackSizing::MinMax(Box::new(MinMax {
		min: TrackSizing::Points(min),
		max: TrackSizing::Points(max),
	}))
}

impl TrackSizing {
	/// A `Points` or `Percent` track resolves immediately against a definite
	/// container size.
	pub fn resolve_base(&self, container: Option<f32>) -> Option<f32> {
		match *self {
			Self::Points(points) => Some(points),
			Self::Percent(fraction) => {
				container.map(|total| crate::layout_unit::percent_of(total, fraction))
			}
			Self::MinMax(ref inner) => inner.max.resolve_base(container),
			_ => None,
		}
	}
}

/// A grid line reference: automatic, an explicit line number, or a span.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum GridLine {
	/// The placement algorithm chooses the line.
	#[default]
	Auto,
	/// A 1-based, grid-relative line number; negative numbers count back from
	/// the last explicit line (`-1`). Values beyond ±10 000 are clamped.
	Line(i32),
	/// The item spans this many tracks, at most 10 000.
	Span(u16),
}

/// Placement of an item along one grid axis.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GridPlacement {
	/// Where the item starts.
	pub start: GridLine,
	/// Where the item ends.
	pub end: GridLine,
}

impl GridPlacement {
	/// Fully automatic placement on this axis.
	pub const AUTO: Self = Self {
		start: GridLine::Auto,
		end: GridLine::Auto,
	};

	/// Placement spanning an explicit range of lines.
	pub const fn line(start: i32, end: i32) -> Self {
		Self {
			start: GridLine::Line(start),
			end: GridLine::Line(end),
		}
	}

	/// Placement spanning a number of tracks.
	pub const fn span(tracks: u16) -> Self {
		Self {
			start: GridLine::Auto,
			end: GridLine::Span(tracks),
		}
	}
}

/// How the auto-placement algorithm walks the implicit grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum GridAutoFlow {
	/// Fill rows first, moving the cursor forward only.
	#[default]
	Row,
	/// Fill columns first, moving the cursor forward only.
	Column,
	/// Fill rows first, backtracking to fill earlier holes.
	RowDense,
	/// Fill columns first, backtracking to fill earlier holes.
	ColumnDense,
}

impl GridAutoFlow {
	/// Returns `true` when the algorithm backtracks to fill holes.
	pub fn is_dense(self) -> bool {
		matches!(self, Self::RowDense | Self::ColumnDense)
	}

	/// Returns `true` when rows are filled first.
	pub fn is_row(self) -> bool {
		matches!(self, Self::Row | Self::RowDense)
	}
}

/// Grid-specific style properties.
///
/// Applied when [`Display::Grid`] is set; ignored otherwise.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GridStyle {
	/// The explicit column tracks.
	pub template_columns: Vec<TrackSizing>,
	/// The explicit row tracks.
	pub template_rows: Vec<TrackSizing>,
	/// The sizing function for implicit columns.
	pub auto_columns: TrackSizing,
	/// The sizing function for implicit rows.
	pub auto_rows: TrackSizing,
	/// The auto-placement direction and density.
	pub auto_flow: GridAutoFlow,
	/// Placement along the inline axis.
	pub column: GridPlacement,
	/// Placement along the block axis.
	pub row: GridPlacement,
	/// Default inline-axis alignment for items in their area.
	pub justify_items: Align,
	/// This item's inline-axis alignment, overriding the container default.
	pub justify_self: Align,
}

/// The full style of a layout node.
///
/// Defaults follow the React Native convention: `flex_direction: Column`,
/// `align_items: Stretch`, and `flex_shrink: 0`, which is what a native app
/// expects out of the box.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize), serde(default))]
pub struct Style {
	/// Box generation mode.
	pub display: Display,
	/// Positioning scheme.
	pub position: PositionType,
	/// Writing direction.
	pub direction: Direction,
	/// Main axis of the flex container.
	pub flex_direction: FlexDirection,
	/// Main-axis distribution.
	pub justify_content: JustifyContent,
	/// Default cross-axis alignment for children.
	pub align_items: Align,
	/// This node's cross-axis alignment, overriding the parent default.
	pub align_self: Align,
	/// Cross-axis distribution of wrapped lines.
	pub align_content: Align,
	/// Whether items wrap.
	pub flex_wrap: FlexWrap,
	/// Overflow behavior, carried through for the backend.
	pub overflow: Overflow,
	/// Optional horizontal overflow override (`overflow-x-*`).
	pub overflow_x: Option<Overflow>,
	/// Optional vertical overflow override (`overflow-y-*`).
	pub overflow_y: Option<Overflow>,
	/// Optional stacking order (`z-*`).
	pub z_index: Option<i32>,
	/// Which box dimensions, min/max constraints, and flex basis size.
	pub box_sizing: BoxSizing,
	/// Grow factor in the flex algorithm.
	pub flex_grow: f32,
	/// Shrink factor in the flex algorithm.
	pub flex_shrink: f32,
	/// Initial main size in the flex algorithm.
	pub flex_basis: Dimension,
	/// Fixed gaps between lines and between items.
	pub gap: Rect<Dimension>,
	/// The width of the box selected by `box_sizing`.
	pub width: Dimension,
	/// The height of the box selected by `box_sizing`.
	pub height: Dimension,
	/// The smallest width.
	pub min_width: Dimension,
	/// The largest width.
	pub max_width: Dimension,
	/// The smallest height.
	pub min_height: Dimension,
	/// The largest height.
	pub max_height: Dimension,
	/// The preferred width/height ratio (`width / height`).
	pub aspect_ratio: Option<f32>,
	/// Insets from the containing block's edges.
	pub inset: Rect<Dimension>,
	/// Margins around the border box; `Auto` margins absorb free space.
	pub margin: Rect<Dimension>,
	/// Padding inside the border box.
	pub padding: Rect<Dimension>,
	/// Borders, which take space but do not collapse.
	pub border: Rect<f32>,
	/// Grid properties, used when `display` is `Grid`.
	pub grid: Option<Box<GridStyle>>,
}

/// Writes only the fields that differ from [`Style::default`]; reading fills
/// the rest from it. A native guest sends an element's style this way, so a
/// row that sets a position and an inset sends those two fields, not all
/// thirty, and the host parses as little.
#[cfg(feature = "serde")]
impl serde::Serialize for Style {
	#[inline(never)]
	#[allow(
		clippy::float_cmp,
		clippy::cognitive_complexity,
		reason = "one flat check per field: only a field equal to its default is left out"
	)]
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		use serde::ser::SerializeStruct;

		// Destructured in full, so a new field cannot be left out.
		let Self {
			display,
			position,
			direction,
			flex_direction,
			justify_content,
			align_items,
			align_self,
			align_content,
			flex_wrap,
			overflow,
			overflow_x,
			overflow_y,
			z_index,
			box_sizing,
			flex_grow,
			flex_shrink,
			flex_basis,
			gap,
			width,
			height,
			min_width,
			max_width,
			min_height,
			max_height,
			aspect_ratio,
			inset,
			margin,
			padding,
			border,
			grid,
		} = self;
		let default = Self::default();

		macro_rules! sparse {
			($($field:ident),* $(,)?) => {{
				$(let $field = (*$field != default.$field).then_some($field);)*
				let len = 0 $(+ usize::from($field.is_some()))*;
				let mut state = serializer.serialize_struct("Style", len)?;

				$(
					match $field {
						Some(value) => state.serialize_field(stringify!($field), value)?,
						None => state.skip_field(stringify!($field))?,
					}
				)*

				state.end()
			}};
		}

		sparse!(
			display,
			position,
			direction,
			flex_direction,
			justify_content,
			align_items,
			align_self,
			align_content,
			flex_wrap,
			overflow,
			overflow_x,
			overflow_y,
			z_index,
			box_sizing,
			flex_grow,
			flex_shrink,
			flex_basis,
			gap,
			width,
			height,
			min_width,
			max_width,
			min_height,
			max_height,
			aspect_ratio,
			inset,
			margin,
			padding,
			border,
			grid,
		)
	}
}

impl Style {
	/// The default layout style, matching [`Style::default`].
	pub const DEFAULT: Self = DEFAULT;
}

impl Default for Style {
	/// A copy of one constant: in a wasm interpreter, such as the native
	/// guest's, one bulk copy costs less than a store for each field.
	fn default() -> Self {
		DEFAULT
	}
}

/// [`Style::default`].
pub(crate) const DEFAULT: Style = {
	const AUTO: Rect<Dimension> = Rect {
		top: Dimension::Auto,
		right: Dimension::Auto,
		bottom: Dimension::Auto,
		left: Dimension::Auto,
	};

	Style {
		display: Display::Flex,
		position: PositionType::Relative,
		direction: Direction::Inherit,
		flex_direction: FlexDirection::Column,
		justify_content: JustifyContent::FlexStart,
		align_items: Align::Stretch,
		align_self: Align::Auto,
		align_content: Align::Auto,
		flex_wrap: FlexWrap::NoWrap,
		overflow: Overflow::Visible,
		overflow_x: None,
		overflow_y: None,
		z_index: None,
		box_sizing: BoxSizing::BorderBox,
		flex_grow: 0.0,
		flex_shrink: 0.0,
		flex_basis: Dimension::Auto,
		gap: AUTO,
		width: Dimension::Auto,
		height: Dimension::Auto,
		min_width: Dimension::Auto,
		max_width: Dimension::Auto,
		min_height: Dimension::Auto,
		max_height: Dimension::Auto,
		aspect_ratio: None,
		inset: AUTO,
		// CSS margins default to zero, not `auto`, so unset margins never
		// absorb free space.
		margin: Rect {
			top: Dimension::Points(0.0),
			right: Dimension::Points(0.0),
			bottom: Dimension::Points(0.0),
			left: Dimension::Points(0.0),
		},
		padding: AUTO,
		border: Rect {
			top: 0.0,
			right: 0.0,
			bottom: 0.0,
			left: 0.0,
		},
		grid: None,
	}
};

impl PartialEq for Style {
	/// Compares field by field, as a derived comparison would, with each
	/// rectangle's edges compared in place: a renderer compares the styles
	/// of each element it keeps, and a call for every rectangle cost more
	/// than its four comparisons inside the native guest's interpreter.
	fn eq(&self, other: &Self) -> bool {
		// Destructured in full, so a new field cannot be left out.
		let Self {
			display,
			position,
			direction,
			flex_direction,
			justify_content,
			align_items,
			align_self,
			align_content,
			flex_wrap,
			overflow,
			overflow_x,
			overflow_y,
			z_index,
			box_sizing,
			flex_grow,
			flex_shrink,
			flex_basis,
			gap,
			width,
			height,
			min_width,
			max_width,
			min_height,
			max_height,
			aspect_ratio,
			inset,
			margin,
			padding,
			border,
			grid,
		} = self;

		*display == other.display
			&& *position == other.position
			&& *direction == other.direction
			&& *flex_direction == other.flex_direction
			&& *justify_content == other.justify_content
			&& *align_items == other.align_items
			&& *align_self == other.align_self
			&& *align_content == other.align_content
			&& *flex_wrap == other.flex_wrap
			&& *overflow == other.overflow
			&& *overflow_x == other.overflow_x
			&& *overflow_y == other.overflow_y
			&& *z_index == other.z_index
			&& *box_sizing == other.box_sizing
			&& *flex_grow == other.flex_grow
			&& *flex_shrink == other.flex_shrink
			&& *flex_basis == other.flex_basis
			&& same_edges(gap, &other.gap)
			&& *width == other.width
			&& *height == other.height
			&& *min_width == other.min_width
			&& *max_width == other.max_width
			&& *min_height == other.min_height
			&& *max_height == other.max_height
			&& *aspect_ratio == other.aspect_ratio
			&& same_edges(inset, &other.inset)
			&& same_edges(margin, &other.margin)
			&& same_edges(padding, &other.padding)
			&& same_edges(border, &other.border)
			&& *grid == other.grid
	}
}

/// Whether two rectangles have the same edges.
#[inline(always)]
#[expect(
	clippy::inline_always,
	reason = "a style comparison checks five rectangles, and a call for each cost more than its \
	          four comparisons"
)]
fn same_edges<T: PartialEq>(a: &Rect<T>, b: &Rect<T>) -> bool {
	a.top == b.top && a.right == b.right && a.bottom == b.bottom && a.left == b.left
}

impl Style {
	/// A style with `flex_direction: Row`, matching the CSS default.
	pub fn row() -> Self {
		Self {
			flex_direction: FlexDirection::Row,
			..Self::default()
		}
	}

	/// Effective horizontal overflow (`overflow_x` when set, else `overflow`).
	#[must_use]
	pub const fn effective_overflow_x(&self) -> Overflow {
		match self.overflow_x {
			Some(overflow) => overflow,
			None => self.overflow,
		}
	}

	/// Effective vertical overflow (`overflow_y` when set, else `overflow`).
	#[must_use]
	pub const fn effective_overflow_y(&self) -> Overflow {
		match self.overflow_y {
			Some(overflow) => overflow,
			None => self.overflow,
		}
	}

	/// Whether this is [`Style::default`], bit for bit.
	///
	/// Faster than `*self == Style::default()`: it compares each field with
	/// a constant, without building a default, and stops at the first field
	/// that differs. A renderer asks it of each element it sends. A length of
	/// `-0.0` where the default has `0.0` is not the default here, so a
	/// caller that skips default styles sends that one, which lays out the
	/// same.
	#[must_use]
	pub fn is_default(&self) -> bool {
		// Destructured in full, so a new field cannot be left out. The
		// values match `Default`, which a test holds them to. Inside the
		// native guest's interpreter, a branch on each field costs less than
		// combining every comparison before one branch, even when every
		// field is the default.
		let Self {
			display,
			position,
			direction,
			flex_direction,
			justify_content,
			align_items,
			align_self,
			align_content,
			flex_wrap,
			overflow,
			overflow_x,
			overflow_y,
			z_index,
			box_sizing,
			flex_grow,
			flex_shrink,
			flex_basis,
			gap,
			width,
			height,
			min_width,
			max_width,
			min_height,
			max_height,
			aspect_ratio,
			inset,
			margin,
			padding,
			border,
			grid,
		} = self;
		let auto = |dimension: &Dimension| matches!(dimension, Dimension::Auto);
		let all_auto = |rect: &Rect<Dimension>| {
			auto(&rect.top) && auto(&rect.right) && auto(&rect.bottom) && auto(&rect.left)
		};
		let zero_points = |dimension: &Dimension| matches!(dimension, Dimension::Points(points) if points.to_bits() == 0);

		(*display == Display::Flex)
			&& (*position == PositionType::Relative)
			&& (*direction == Direction::Inherit)
			&& (*flex_direction == FlexDirection::Column)
			&& (*justify_content == JustifyContent::FlexStart)
			&& (*align_items == Align::Stretch)
			&& (*align_self == Align::Auto)
			&& (*align_content == Align::Auto)
			&& (*flex_wrap == FlexWrap::NoWrap)
			&& (*overflow == Overflow::Visible)
			&& overflow_x.is_none()
			&& overflow_y.is_none()
			&& z_index.is_none()
			&& (*box_sizing == BoxSizing::BorderBox)
			&& ((flex_grow.to_bits() | flex_shrink.to_bits()) == 0)
			&& auto(flex_basis)
			&& all_auto(gap)
			&& auto(width)
			&& auto(height)
			&& auto(min_width)
			&& auto(max_width)
			&& auto(min_height)
			&& auto(max_height)
			&& aspect_ratio.is_none()
			&& all_auto(inset)
			&& zero_points(&margin.top)
			&& zero_points(&margin.right)
			&& zero_points(&margin.bottom)
			&& zero_points(&margin.left)
			&& all_auto(padding)
			&& ((border.top.to_bits()
				| border.right.to_bits()
				| border.bottom.to_bits()
				| border.left.to_bits())
				== 0) && grid.is_none()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_default_style_is_default() {
		assert!(Style::default().is_default());
		assert!(!Style::row().is_default());
	}

	/// One change to each field.
	const CHANGES: [fn(&mut Style); 30] = [
		|style| style.display = Display::None,
		|style| style.position = PositionType::Absolute,
		|style| style.direction = Direction::Rtl,
		|style| style.flex_direction = FlexDirection::Row,
		|style| style.justify_content = JustifyContent::Center,
		|style| style.align_items = Align::Center,
		|style| style.align_self = Align::Center,
		|style| style.align_content = Align::Center,
		|style| style.flex_wrap = FlexWrap::Wrap,
		|style| style.overflow = Overflow::Hidden,
		|style| style.overflow_x = Some(Overflow::Scroll),
		|style| style.overflow_y = Some(Overflow::Hidden),
		|style| style.z_index = Some(10),
		|style| style.box_sizing = BoxSizing::ContentBox,
		|style| style.flex_grow = 1.0,
		|style| style.flex_shrink = 1.0,
		|style| style.flex_basis = Dimension::Points(0.0),
		|style| style.gap.left = Dimension::Points(0.0),
		|style| style.width = Dimension::Percent(1.0),
		|style| style.height = Dimension::Points(0.0),
		|style| style.min_width = Dimension::Points(0.0),
		|style| style.max_width = Dimension::Points(0.0),
		|style| style.min_height = Dimension::Points(0.0),
		|style| style.max_height = Dimension::Points(0.0),
		|style| style.aspect_ratio = Some(1.0),
		|style| style.inset.bottom = Dimension::Points(0.0),
		|style| style.margin.right = Dimension::Auto,
		|style| style.padding.top = Dimension::Points(0.0),
		|style| style.border.left = 1.0,
		|style| style.grid = Some(Box::default()),
	];

	#[test]
	fn a_change_to_any_field_is_not_default() {
		for (field, change) in CHANGES.iter().enumerate() {
			let mut style = Style::default();
			change(&mut style);
			assert_ne!(style, Style::default(), "change {field} changes nothing");
			assert!(
				!style.is_default(),
				"change {field} still reads as the default"
			);
		}
	}

	#[test]
	fn a_change_to_any_edge_makes_styles_differ() {
		let edges: [fn(&mut Rect<Dimension>); 4] = [
			|rect| rect.top = Dimension::Points(1.0),
			|rect| rect.right = Dimension::Points(1.0),
			|rect| rect.bottom = Dimension::Points(1.0),
			|rect| rect.left = Dimension::Points(1.0),
		];
		let rects: [fn(&mut Style) -> &mut Rect<Dimension>; 4] = [
			|style| &mut style.gap,
			|style| &mut style.inset,
			|style| &mut style.margin,
			|style| &mut style.padding,
		];

		for (rect, field) in rects.iter().enumerate() {
			for (edge, change) in edges.iter().enumerate() {
				let mut style = Style::default();
				change(field(&mut style));
				assert_ne!(style, Style::default(), "rect {rect}, edge {edge}");
				assert_eq!(style, style.clone(), "rect {rect}, edge {edge}");
			}
		}

		for edge in 0..4 {
			let mut style = Style::default();
			let border = [
				&mut style.border.top,
				&mut style.border.right,
				&mut style.border.bottom,
				&mut style.border.left,
			];
			*border.into_iter().nth(edge).expect("four edges") = 1.0;
			assert_ne!(style, Style::default(), "border edge {edge}");
		}
	}

	#[test]
	fn negative_zero_lengths_are_not_the_default() {
		let mut style = Style::default();
		style.margin.top = Dimension::Points(-0.0);
		assert_eq!(style, Style::default());
		assert!(!style.is_default());
	}
}
