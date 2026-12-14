//! Compact, lazily allocated layout [`Style`] storage for [`Element`](crate::Element)
//! and wire nodes.
//!
//! Most declarative elements carry their layout in Tailwind classes and leave
//! their inline [`Style`] at [`Style::DEFAULT`]. Storing `Option<Box<Style>>`
//! shrinks [`Element`](crate::Element) by ~256 bytes on both host and `wasm32`,
//! avoids copying 30 default fields on every builder call, and turns default
//! style checks and equality comparisons into a single pointer test.

use std::fmt;
use std::ops::Deref;
use std::ops::DerefMut;

use leptoskit_yoga::Style;

/// The shared default layout style so unset [`LayoutStyle`] values can be read
/// through [`Deref`] with zero heap allocation.
static DEFAULT_STYLE: Style = Style::DEFAULT;

/// Where [`Element`](crate::Element) and wire nodes keep their inline layout
/// [`Style`]: unset (allocating nothing) until mutated or constructed from a
/// non-default [`Style`].
///
/// An unset slot and a boxed [`Style::DEFAULT`] compare equal and serialize
/// identically.
#[derive(Clone, Default)]
pub struct LayoutStyle(Option<Box<Style>>);

impl LayoutStyle {
	/// An unset layout style equal to [`Style::DEFAULT`], with no allocation.
	pub const DEFAULT: Self = Self(None);

	/// Returns the layout style, borrowing [`Style::DEFAULT`] when unset.
	#[inline]
	#[must_use]
	pub fn get(&self) -> &Style {
		self.0.as_deref().unwrap_or(&DEFAULT_STYLE)
	}

	/// Returns a mutable reference to the layout style, boxing [`Style::DEFAULT`]
	/// on first mutation.
	#[inline]
	pub fn get_mut(&mut self) -> &mut Style {
		self.0.get_or_insert_with(|| Box::new(Style::DEFAULT))
	}

	/// Returns the inner style only when a heap allocation exists.
	#[inline]
	#[must_use]
	pub fn get_if_set(&self) -> Option<&Style> {
		self.0.as_deref()
	}

	/// Returns a mutable reference to the inner style only when already boxed.
	#[inline]
	pub fn get_mut_if_set(&mut self) -> Option<&mut Style> {
		self.0.as_deref_mut()
	}

	/// Whether no inline style was ever allocated.
	#[inline]
	#[must_use]
	pub const fn is_unset(&self) -> bool {
		self.0.is_none()
	}

	/// Whether this layout style equals [`Style::DEFAULT`].
	///
	/// Unset styles return `true` in O(1) without inspecting individual fields.
	#[inline]
	#[must_use]
	pub fn is_default(&self) -> bool {
		self.0.as_deref().is_none_or(Style::is_default)
	}

	/// Clones out a full [`Style`] value (copying [`Style::DEFAULT`] when unset).
	#[inline]
	#[must_use]
	pub fn to_style(&self) -> Style {
		self.0.as_deref().cloned().unwrap_or(Style::DEFAULT)
	}

	/// Consumes this wrapper and returns the inner [`Style`] (or [`Style::DEFAULT`]).
	#[inline]
	#[must_use]
	pub fn into_style(self) -> Style {
		self.0.map_or(Style::DEFAULT, |style| *style)
	}
}

impl From<Style> for LayoutStyle {
	/// Keeps `style`, or stores nothing when every field equals [`Style::DEFAULT`].
	#[inline]
	fn from(style: Style) -> Self {
		if style.is_default() {
			Self(None)
		} else {
			Self(Some(Box::new(style)))
		}
	}
}

impl Deref for LayoutStyle {
	type Target = Style;

	#[inline]
	fn deref(&self) -> &Style {
		self.get()
	}
}

impl DerefMut for LayoutStyle {
	#[inline]
	fn deref_mut(&mut self) -> &mut Style {
		self.get_mut()
	}
}

impl PartialEq for LayoutStyle {
	#[inline]
	fn eq(&self, other: &Self) -> bool {
		match (&self.0, &other.0) {
			(None, None) => true,
			(None, Some(rhs)) => rhs.is_default(),
			(Some(lhs), None) => lhs.is_default(),
			(Some(lhs), Some(rhs)) => lhs == rhs,
		}
	}
}

impl PartialEq<Style> for LayoutStyle {
	#[inline]
	fn eq(&self, other: &Style) -> bool {
		match &self.0 {
			None => other.is_default(),
			Some(lhs) => **lhs == *other,
		}
	}
}

impl PartialEq<LayoutStyle> for Style {
	#[inline]
	fn eq(&self, other: &LayoutStyle) -> bool {
		other == self
	}
}

impl fmt::Debug for LayoutStyle {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		self.get().fmt(f)
	}
}

#[cfg(feature = "serde")]
impl serde::Serialize for LayoutStyle {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		use serde::ser::SerializeStruct;

		match &self.0 {
			None => serializer.serialize_struct("Style", 0)?.end(),
			Some(style) => style.serialize(serializer),
		}
	}
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for LayoutStyle {
	fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		Style::deserialize(deserializer).map(Self::from)
	}
}
