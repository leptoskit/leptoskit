//! A compact byte form of [`Style`], for sending a style between processes
//! or a sandboxed guest and its host without a text format.
//!
//! [`Style::write_packed`] writes a field mask and then only the fields that
//! differ from [`Style::default`]; [`Style::read_packed`] fills the rest from
//! the default. A rect writes only the edges that differ from its field's
//! default. Grid properties have no packed form: a style with them is not
//! written.
//!
//! ```
//! use leptoskit_yoga::Dimension;
//! use leptoskit_yoga::PositionType;
//! use leptoskit_yoga::Style;
//!
//! let mut style = Style::default();
//! style.position = PositionType::Absolute;
//! style.inset.top = Dimension::Points(120.0);
//! style.height = Dimension::Points(72.0);
//!
//! let mut bytes = Vec::new();
//! assert!(style.write_packed(&mut bytes));
//! assert_eq!(bytes.len(), 16);
//! assert_eq!(Style::read_packed(&bytes), Ok((style, bytes.len())));
//! ```

use core::fmt;

use crate::style::Align;
use crate::style::BoxSizing;
use crate::style::Dimension;
use crate::style::Direction;
use crate::style::Display;
use crate::style::FlexDirection;
use crate::style::FlexWrap;
use crate::style::JustifyContent;
use crate::style::Overflow;
use crate::style::PositionType;
use crate::style::Rect;
use crate::style::Style;

/// Why bytes are not a packed [`Style`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackedStyleError {
	/// The bytes end inside the style.
	Truncated,
	/// The field mask names a field this version does not know: the first
	/// such field's position in the mask.
	UnknownField(u8),
	/// A field holds a code that names no value of its type.
	InvalidCode {
		/// The field's position in the mask.
		field: u8,
		/// The code read.
		code: u8,
	},
}

impl fmt::Display for PackedStyleError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Truncated => f.write_str("the packed style ends early"),
			Self::UnknownField(field) => {
				write!(f, "the packed style names unknown field {field}")
			}
			Self::InvalidCode { field, code } => {
				write!(f, "packed style field {field} holds invalid code {code}")
			}
		}
	}
}

impl std::error::Error for PackedStyleError {}

/// Each field's bit in the mask, in declaration order.
mod bit {
	pub const DISPLAY: u32 = 1 << 0;
	pub const POSITION: u32 = 1 << 1;
	pub const DIRECTION: u32 = 1 << 2;
	pub const FLEX_DIRECTION: u32 = 1 << 3;
	pub const JUSTIFY_CONTENT: u32 = 1 << 4;
	pub const ALIGN_ITEMS: u32 = 1 << 5;
	pub const ALIGN_SELF: u32 = 1 << 6;
	pub const ALIGN_CONTENT: u32 = 1 << 7;
	pub const FLEX_WRAP: u32 = 1 << 8;
	pub const OVERFLOW: u32 = 1 << 9;
	pub const BOX_SIZING: u32 = 1 << 10;
	pub const FLEX_GROW: u32 = 1 << 11;
	pub const FLEX_SHRINK: u32 = 1 << 12;
	pub const FLEX_BASIS: u32 = 1 << 13;
	pub const GAP: u32 = 1 << 14;
	pub const WIDTH: u32 = 1 << 15;
	pub const HEIGHT: u32 = 1 << 16;
	pub const MIN_WIDTH: u32 = 1 << 17;
	pub const MAX_WIDTH: u32 = 1 << 18;
	pub const MIN_HEIGHT: u32 = 1 << 19;
	pub const MAX_HEIGHT: u32 = 1 << 20;
	pub const ASPECT_RATIO: u32 = 1 << 21;
	pub const INSET: u32 = 1 << 22;
	pub const MARGIN: u32 = 1 << 23;
	pub const PADDING: u32 = 1 << 24;
	pub const BORDER: u32 = 1 << 25;
	pub const OVERFLOW_X: u32 = 1 << 26;
	pub const OVERFLOW_Y: u32 = 1 << 27;
	pub const Z_INDEX: u32 = 1 << 28;
	pub const KNOWN: u32 = (1 << 29) - 1;
}

impl Style {
	/// Appends this style's packed form to `out` and returns `true`, or
	/// returns `false` and appends nothing when the style sets grid
	/// properties, which have no packed form.
	#[allow(
		clippy::float_cmp,
		clippy::cognitive_complexity,
		reason = "one flat check per field: a field is written exactly when it differs from its \
		          default"
	)]
	#[inline(never)]
	pub fn write_packed(&self, out: &mut Vec<u8>) -> bool {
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

		if grid.is_some() {
			return false;
		}

		// A reference to the constant, not a copy of it: each comparison
		// below then folds into one against a known value.
		let default = &crate::style::DEFAULT;
		let mask_at = out.len();
		out.extend_from_slice(&[0; 4]);
		let mut mask = 0;

		macro_rules! code {
			($field:ident, $bit:ident, $code:expr) => {
				if *$field != default.$field {
					mask |= bit::$bit;
					out.push($code);
				}
			};
		}

		code!(display, DISPLAY, display_code(*display));
		code!(position, POSITION, position_code(*position));
		code!(direction, DIRECTION, direction_code(*direction));
		code!(
			flex_direction,
			FLEX_DIRECTION,
			flex_direction_code(*flex_direction)
		);
		code!(
			justify_content,
			JUSTIFY_CONTENT,
			justify_code(*justify_content)
		);
		code!(align_items, ALIGN_ITEMS, align_code(*align_items));
		code!(align_self, ALIGN_SELF, align_code(*align_self));
		code!(align_content, ALIGN_CONTENT, align_code(*align_content));

		code!(flex_wrap, FLEX_WRAP, wrap_code(*flex_wrap));
		code!(overflow, OVERFLOW, overflow_code(*overflow));
		code!(box_sizing, BOX_SIZING, box_sizing_code(*box_sizing));

		if *flex_grow != default.flex_grow {
			mask |= bit::FLEX_GROW;
			put_f32(out, *flex_grow);
		}

		if *flex_shrink != default.flex_shrink {
			mask |= bit::FLEX_SHRINK;
			put_f32(out, *flex_shrink);
		}

		macro_rules! dimension {
			($field:ident, $bit:ident) => {
				if *$field != default.$field {
					mask |= bit::$bit;
					put_dimension(out, *$field);
				}
			};
		}

		dimension!(flex_basis, FLEX_BASIS);

		if *gap != default.gap {
			mask |= bit::GAP;
			put_rect(out, gap, &default.gap, put_dimension);
		}

		dimension!(width, WIDTH);
		dimension!(height, HEIGHT);
		dimension!(min_width, MIN_WIDTH);
		dimension!(max_width, MAX_WIDTH);
		dimension!(min_height, MIN_HEIGHT);
		dimension!(max_height, MAX_HEIGHT);

		if let Some(ratio) = *aspect_ratio
			&& *aspect_ratio != default.aspect_ratio
		{
			mask |= bit::ASPECT_RATIO;
			put_f32(out, ratio);
		}

		macro_rules! rect {
			($field:ident, $bit:ident, $put:expr) => {
				if *$field != default.$field {
					mask |= bit::$bit;
					put_rect(out, $field, &default.$field, $put);
				}
			};
		}

		rect!(inset, INSET, put_dimension);
		rect!(margin, MARGIN, put_dimension);
		rect!(padding, PADDING, put_dimension);
		rect!(border, BORDER, put_f32);

		if let Some(value) = *overflow_x {
			mask |= bit::OVERFLOW_X;
			out.push(overflow_code(value));
		}

		if let Some(value) = *overflow_y {
			mask |= bit::OVERFLOW_Y;
			out.push(overflow_code(value));
		}

		if let Some(value) = *z_index {
			mask |= bit::Z_INDEX;

			put_i32(out, value);
		}

		out[mask_at..mask_at + 4].copy_from_slice(&u32::to_le_bytes(mask));
		true
	}

	/// Reads a style [`write_packed`](Self::write_packed) wrote at the start
	/// of `bytes`, returning it and how many bytes it took.
	///
	/// # Errors
	///
	/// Returns a [`PackedStyleError`] when the bytes end early, name a field
	/// this version does not know, or hold a code that names no value.
	#[allow(
		clippy::cognitive_complexity,
		reason = "one flat read per field the mask names"
	)]
	#[inline(never)]
	pub fn read_packed(bytes: &[u8]) -> Result<(Self, usize), PackedStyleError> {
		let mut reader = Reader { bytes, at: 0 };
		let mask = u32::from_le_bytes(reader.take::<4>()?);

		let unknown = mask & !bit::KNOWN;

		if unknown != 0 {
			return Err(PackedStyleError::UnknownField(
				unknown.trailing_zeros() as u8
			));
		}

		let mut style = Self::default();

		macro_rules! code {
			($field:ident, $bit:ident, $decode:expr) => {
				if mask & bit::$bit != 0 {
					let code = reader.u8()?;
					style.$field = $decode(code).ok_or(PackedStyleError::InvalidCode {
						field: bit::$bit.trailing_zeros() as u8,
						code,
					})?;
				}
			};
		}

		code!(display, DISPLAY, display_from);
		code!(position, POSITION, position_from);
		code!(direction, DIRECTION, direction_from);
		code!(flex_direction, FLEX_DIRECTION, flex_direction_from);
		code!(justify_content, JUSTIFY_CONTENT, justify_from);
		code!(align_items, ALIGN_ITEMS, align_from);
		code!(align_self, ALIGN_SELF, align_from);
		code!(align_content, ALIGN_CONTENT, align_from);

		code!(flex_wrap, FLEX_WRAP, wrap_from);
		code!(overflow, OVERFLOW, overflow_from);
		code!(box_sizing, BOX_SIZING, box_sizing_from);

		if mask & bit::FLEX_GROW != 0 {
			style.flex_grow = reader.f32()?;
		}

		if mask & bit::FLEX_SHRINK != 0 {
			style.flex_shrink = reader.f32()?;
		}

		macro_rules! dimension {
			($field:ident, $bit:ident) => {
				if mask & bit::$bit != 0 {
					style.$field = reader.dimension(bit::$bit)?;
				}
			};
		}

		dimension!(flex_basis, FLEX_BASIS);

		if mask & bit::GAP != 0 {
			reader.rect(&mut style.gap, |reader| reader.dimension(bit::GAP))?;
		}

		dimension!(width, WIDTH);
		dimension!(height, HEIGHT);
		dimension!(min_width, MIN_WIDTH);
		dimension!(max_width, MAX_WIDTH);
		dimension!(min_height, MIN_HEIGHT);
		dimension!(max_height, MAX_HEIGHT);

		if mask & bit::ASPECT_RATIO != 0 {
			style.aspect_ratio = Some(reader.f32()?);
		}

		if mask & bit::INSET != 0 {
			reader.rect(&mut style.inset, |reader| reader.dimension(bit::INSET))?;
		}

		if mask & bit::MARGIN != 0 {
			reader.rect(&mut style.margin, |reader| reader.dimension(bit::MARGIN))?;
		}

		if mask & bit::PADDING != 0 {
			reader.rect(&mut style.padding, |reader| reader.dimension(bit::PADDING))?;
		}

		if mask & bit::BORDER != 0 {
			reader.rect(&mut style.border, Reader::f32)?;
		}

		if mask & bit::OVERFLOW_X != 0 {
			let code = reader.u8()?;
			style.overflow_x = Some(overflow_from(code).ok_or(PackedStyleError::InvalidCode {
				field: bit::OVERFLOW_X.trailing_zeros() as u8,
				code,
			})?);
		}

		if mask & bit::OVERFLOW_Y != 0 {
			let code = reader.u8()?;
			style.overflow_y = Some(overflow_from(code).ok_or(PackedStyleError::InvalidCode {
				field: bit::OVERFLOW_Y.trailing_zeros() as u8,
				code,
			})?);
		}

		if mask & bit::Z_INDEX != 0 {
			style.z_index = Some(reader.i32()?);
		}

		Ok((style, reader.at))
	}
}

fn put_f32(out: &mut Vec<u8>, value: f32) {
	out.extend_from_slice(&value.to_le_bytes());
}

fn put_i32(out: &mut Vec<u8>, value: i32) {
	out.extend_from_slice(&value.to_le_bytes());
}

fn put_dimension(out: &mut Vec<u8>, dimension: Dimension) {
	match dimension {
		Dimension::Auto => out.push(0),
		Dimension::Points(points) => {
			out.push(1);
			put_f32(out, points);
		}
		Dimension::Percent(fraction) => {
			out.push(2);
			put_f32(out, fraction);
		}
	}
}

/// Writes a mask of the edges that differ from `default`, then those edges.
///
/// `put` is generic rather than a function pointer, so each edge's write is a
/// direct call: the native guest's interpreter runs a call through a pointer
/// as an indirect call.
fn put_rect<T: PartialEq + Copy>(
	out: &mut Vec<u8>,
	rect: &Rect<T>,
	default: &Rect<T>,
	put: impl Fn(&mut Vec<u8>, T),
) {
	let edges = [
		(rect.top, default.top),
		(rect.right, default.right),
		(rect.bottom, default.bottom),
		(rect.left, default.left),
	];
	let mask = edges
		.iter()
		.enumerate()
		.fold(0_u8, |mask, (index, (value, default))| {
			if value == default {
				mask
			} else {
				mask | 1 << index
			}
		});
	out.push(mask);

	for (value, default) in edges {
		if value != default {
			put(out, value);
		}
	}
}

struct Reader<'a> {
	bytes: &'a [u8],
	at: usize,
}

impl Reader<'_> {
	fn take<const N: usize>(&mut self) -> Result<[u8; N], PackedStyleError> {
		let bytes = self
			.bytes
			.get(self.at..self.at + N)
			.ok_or(PackedStyleError::Truncated)?;
		self.at += N;
		Ok(bytes.try_into().expect("the slice holds N bytes"))
	}

	fn u8(&mut self) -> Result<u8, PackedStyleError> {
		Ok(self.take::<1>()?[0])
	}

	fn f32(&mut self) -> Result<f32, PackedStyleError> {
		Ok(f32::from_le_bytes(self.take::<4>()?))
	}

	fn i32(&mut self) -> Result<i32, PackedStyleError> {
		Ok(i32::from_le_bytes(self.take::<4>()?))
	}

	fn dimension(&mut self, field: u32) -> Result<Dimension, PackedStyleError> {
		match self.u8()? {
			0 => Ok(Dimension::Auto),
			1 => Ok(Dimension::Points(self.f32()?)),
			2 => Ok(Dimension::Percent(self.f32()?)),
			code => Err(PackedStyleError::InvalidCode {
				field: field.trailing_zeros() as u8,
				code,
			}),
		}
	}

	/// Reads the edges a rect's mask names over `rect`, which holds the
	/// field's default.
	fn rect<T>(
		&mut self,
		rect: &mut Rect<T>,
		mut read: impl FnMut(&mut Self) -> Result<T, PackedStyleError>,
	) -> Result<(), PackedStyleError> {
		let mask = self.u8()?;

		if mask & 1 != 0 {
			rect.top = read(self)?;
		}

		if mask & 2 != 0 {
			rect.right = read(self)?;
		}

		if mask & 4 != 0 {
			rect.bottom = read(self)?;
		}

		if mask & 8 != 0 {
			rect.left = read(self)?;
		}

		Ok(())
	}
}

/// Pairs each value of a fieldless enum with a byte code, both ways, so the
/// two directions cannot disagree.
macro_rules! codes {
	($to:ident, $from:ident, $ty:ident { $($variant:ident = $code:literal),* $(,)? }) => {
		const fn $to(value: $ty) -> u8 {
			match value {
				$($ty::$variant => $code,)*
			}
		}

		const fn $from(code: u8) -> Option<$ty> {
			match code {
				$($code => Some($ty::$variant),)*
				_ => None,
			}
		}
	};
}

codes!(display_code, display_from, Display {
	Flex = 0,
	Grid = 1,
	Contents = 2,
	None = 3,
});
codes!(position_code, position_from, PositionType {
	Relative = 0,
	Absolute = 1,
	Fixed = 2,
	Sticky = 3,
});
codes!(direction_code, direction_from, Direction { Ltr = 0, Rtl = 1, Inherit = 2 });
codes!(flex_direction_code, flex_direction_from, FlexDirection {
	Row = 0,
	RowReverse = 1,
	Column = 2,
	ColumnReverse = 3,
});
codes!(justify_code, justify_from, JustifyContent {
	FlexStart = 0,
	FlexEnd = 1,
	Center = 2,
	SpaceBetween = 3,
	SpaceAround = 4,
	SpaceEvenly = 5,
});
codes!(align_code, align_from, Align {
	Auto = 0,
	FlexStart = 1,
	FlexEnd = 2,
	Center = 3,
	Stretch = 4,
	Baseline = 5,
	SpaceBetween = 6,
	SpaceAround = 7,
	SpaceEvenly = 8,
});
codes!(wrap_code, wrap_from, FlexWrap {
	NoWrap = 0,
	Wrap = 1,
	WrapReverse = 2,
});
codes!(overflow_code, overflow_from, Overflow {
	Visible = 0,
	Hidden = 1,
	Scroll = 2,
});

codes!(box_sizing_code, box_sizing_from, BoxSizing {
	BorderBox = 0,
	ContentBox = 1,
});

#[cfg(test)]
mod tests {
	use super::*;
	use crate::GridStyle;

	fn round_trip(style: &Style) -> Vec<u8> {
		let mut bytes = Vec::new();
		assert!(style.write_packed(&mut bytes));
		assert_eq!(Style::read_packed(&bytes), Ok((style.clone(), bytes.len())));
		bytes
	}

	#[test]
	fn a_default_style_is_its_mask_alone() {
		assert_eq!(round_trip(&Style::default()), [0, 0, 0, 0]);
	}

	#[test]
	fn every_field_round_trips() {
		let style = Style {
			display: Display::Contents,
			position: PositionType::Sticky,
			direction: Direction::Rtl,
			flex_direction: FlexDirection::RowReverse,
			justify_content: JustifyContent::SpaceEvenly,
			align_items: Align::Baseline,
			align_self: Align::SpaceAround,
			align_content: Align::FlexEnd,
			flex_wrap: FlexWrap::WrapReverse,
			overflow: Overflow::Scroll,
			overflow_x: Some(Overflow::Hidden),
			overflow_y: Some(Overflow::Scroll),
			z_index: Some(-20),
			box_sizing: BoxSizing::ContentBox,
			flex_grow: 2.0,
			flex_shrink: 1.5,
			flex_basis: Dimension::Percent(0.25),
			gap: Rect::all_edges(
				Dimension::Points(4.0),
				Dimension::Auto,
				Dimension::Percent(0.1),
				Dimension::Points(8.0),
			),
			width: Dimension::Points(320.0),
			height: Dimension::Percent(1.0),
			min_width: Dimension::Points(10.0),
			max_width: Dimension::Points(640.0),
			min_height: Dimension::Points(0.0),
			max_height: Dimension::Percent(0.5),
			aspect_ratio: Some(1.5),
			inset: Rect::all_edges(
				Dimension::Points(1.0),
				Dimension::Points(2.0),
				Dimension::Points(3.0),
				Dimension::Percent(0.4),
			),
			margin: Rect::all_edges(
				Dimension::Auto,
				Dimension::Points(0.0),
				Dimension::Points(-6.0),
				Dimension::Auto,
			),
			padding: Rect::new(|| Dimension::Points(12.0)),
			border: Rect::all_edges(1.0, 0.0, 2.0, 0.5),
			grid: None,
		};

		round_trip(&style);
	}

	#[test]
	fn a_rect_sends_only_the_edges_that_changed() {
		let mut style = Style::default();
		style.margin.left = Dimension::Auto;

		// Mask, margin's edge mask, then one tag.
		assert_eq!(round_trip(&style), [0, 0, 0x80, 0, 0b1000, 0]);
	}

	#[test]
	fn grid_properties_have_no_packed_form() {
		let style = Style {
			display: Display::Grid,
			grid: Some(Box::new(GridStyle::default())),
			..Style::default()
		};
		let mut bytes = vec![7];

		assert!(!style.write_packed(&mut bytes));
		assert_eq!(bytes, [7]);
	}

	#[test]
	fn malformed_bytes_are_refused() {
		assert_eq!(
			Style::read_packed(&[0, 0]),
			Err(PackedStyleError::Truncated)
		);
		assert_eq!(
			Style::read_packed(&[0, 0, 0, 0x80]),
			Err(PackedStyleError::UnknownField(31))
		);
		assert_eq!(
			Style::read_packed(&[1, 0, 0, 0, 9]),
			Err(PackedStyleError::InvalidCode { field: 0, code: 9 })
		);
		assert_eq!(
			Style::read_packed(&[0, 0x80, 0, 0, 3]),
			Err(PackedStyleError::InvalidCode { field: 15, code: 3 })
		);
		assert_eq!(
			Style::read_packed(&[0, 0, 0x40, 0, 0b0001, 1, 0]),
			Err(PackedStyleError::Truncated)
		);
	}
}
