//! Colours, and the arithmetic that keeps text readable on them.

use std::fmt;
use std::str::FromStr;

/// The contrast WCAG 2.2 asks of text at the sizes an email uses.
pub(crate) const TEXT_CONTRAST: f64 = 4.5;
/// The contrast WCAG 2.2 asks of a shape that has to be seen, such as a
/// button against its card.
const SHAPE_CONTRAST: f64 = 3.0;

/// An opaque sRGB colour.
///
/// ```
/// use leptoskit_email::Color;
///
/// let blue = Color::hex(0x3b5bdb);
/// assert_eq!(blue.to_string(), "#3b5bdb");
/// assert_eq!("#3b5bdb".parse(), Ok(blue));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
	red: u8,
	green: u8,
	blue: u8,
}

impl Color {
	/// Black.
	pub const BLACK: Self = Self::hex(0x00_0000);
	/// White.
	pub const WHITE: Self = Self::hex(0xff_ffff);

	/// The colour written `0xRRGGBB`, as CSS writes `#RRGGBB`. Anything
	/// above the low 24 bits is ignored.
	#[must_use]
	pub const fn hex(rgb: u32) -> Self {
		let [_, red, green, blue] = rgb.to_be_bytes();
		Self { red, green, blue }
	}

	/// This colour with `amount` of `other` mixed in, from 0 (none) to 1
	/// (all of it).
	#[must_use]
	pub fn mix(self, other: Self, amount: f64) -> Self {
		let amount = amount.clamp(0.0, 1.0);
		let channel = |from: u8, to: u8| {
			(f64::from(from) + (f64::from(to) - f64::from(from)) * amount).round() as u8
		};
		Self {
			red: channel(self.red, other.red),
			green: channel(self.green, other.green),
			blue: channel(self.blue, other.blue),
		}
	}

	/// The WCAG contrast ratio between two colours: from 1, the same
	/// lightness, to 21, black on white.
	#[must_use]
	pub fn contrast(self, other: Self) -> f64 {
		let (one, two) = (self.luminance(), other.luminance());
		(one.max(two) + 0.05) / (one.min(two) + 0.05)
	}

	fn luminance(self) -> f64 {
		let linear = |channel: u8| {
			let value = f64::from(channel) / 255.0;

			if value <= 0.040_45 {
				value / 12.92
			} else {
				((value + 0.055) / 1.055).powf(2.4)
			}
		};
		0.2126 * linear(self.red) + 0.7152 * linear(self.green) + 0.0722 * linear(self.blue)
	}

	/// This colour moved towards `end` only as far as it takes to be
	/// readable on `background`.
	pub(crate) fn readable_on(self, background: Self, end: Self) -> Self {
		self.moved(background, end, TEXT_CONTRAST)
	}

	/// This colour moved towards `end` only as far as it takes to be seen,
	/// as a line or a shape, on `background`.
	pub(crate) fn visible_on(self, background: Self, end: Self) -> Self {
		self.moved(background, end, SHAPE_CONTRAST)
	}

	fn moved(self, background: Self, end: Self, contrast: f64) -> Self {
		(0..=20)
			.map(|step| self.mix(end, f64::from(step) / 20.0))
			.find(|color| color.contrast(background) >= contrast)
			.unwrap_or(end)
	}

	/// This colour, brightened only as far as it takes to stand out on the
	/// dark `background`. It keeps its hue: navy becomes a brighter blue,
	/// not a grey. Black has no hue to keep, so it becomes `ink`.
	pub(crate) fn bright_on(self, background: Self, ink: Self) -> Self {
		let stands_out = |color: &Self| color.contrast(background) >= SHAPE_CONTRAST;

		if stands_out(&self) {
			return self;
		}

		let brightest = self.red.max(self.green).max(self.blue);
		let dullest = self.red.min(self.green).min(self.blue);

		if brightest - dullest < 24 {
			return ink;
		}

		let scale = 255.0 / f64::from(brightest);
		let full = |channel: u8| (f64::from(channel) * scale).round() as u8;
		let vivid = Self {
			red: full(self.red),
			green: full(self.green),
			blue: full(self.blue),
		};
		let steps =
			|from: Self, to: Self| (1..=20).map(move |step| from.mix(to, f64::from(step) / 20.0));
		steps(self, vivid)
			.chain(steps(vivid, Self::WHITE))
			.find(stands_out)
			.unwrap_or(ink)
	}
}

impl fmt::Display for Color {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			formatter,
			"#{:02x}{:02x}{:02x}",
			self.red, self.green, self.blue
		)
	}
}

/// Why some text isn't a [`Color`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAColor;

impl fmt::Display for NotAColor {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("a colour is a # and six hexadecimal digits, such as #3b5bdb")
	}
}

impl std::error::Error for NotAColor {}

impl FromStr for Color {
	type Err = NotAColor;

	fn from_str(text: &str) -> Result<Self, Self::Err> {
		let digits = text.trim().strip_prefix('#').ok_or(NotAColor)?;

		if digits.len() != 6 || !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
			return Err(NotAColor);
		}

		u32::from_str_radix(digits, 16)
			.map(Self::hex)
			.map_err(|_| NotAColor)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn contrast_is_the_wcag_ratio() {
		assert!((Color::BLACK.contrast(Color::WHITE) - 21.0).abs() < 0.001);
		assert!((Color::WHITE.contrast(Color::WHITE) - 1.0).abs() < 0.001);
		// The published ratio of the lightest grey that passes on white.
		let grey = Color::hex(0x76_7676);
		assert!((grey.contrast(Color::WHITE) - 4.54).abs() < 0.01);
	}

	#[test]
	fn a_colour_reads_and_writes_as_css_does() {
		assert_eq!(" #FB6A50 ".parse::<Color>(), Ok(Color::hex(0xfb_6a50)));
		assert_eq!(Color::hex(0x00_0a0b).to_string(), "#000a0b");

		for wrong in ["", "fb6a50", "#fb6a5", "#fb6a500", "#+b6a50", "red", "#ééé"] {
			assert_eq!(wrong.parse::<Color>(), Err(NotAColor), "{wrong}");
		}
	}

	#[test]
	fn mixing_stops_at_either_end() {
		let (from, to) = (Color::hex(0x10_2030), Color::hex(0x30_4050));
		assert_eq!(from.mix(to, 0.5), Color::hex(0x20_3040));
		assert_eq!(from.mix(to, -1.0), from);
		assert_eq!(from.mix(to, 2.0), to);
	}

	#[test]
	fn a_dark_brand_brightens_in_its_own_hue() {
		let card = Color::hex(0x17_171c);
		let ink = Color::hex(0xf7_f7f8);
		let navy = Color::hex(0x16_213e).bright_on(card, ink);
		assert!(navy.contrast(card) >= SHAPE_CONTRAST);
		assert!(
			navy.blue > navy.green && navy.green > navy.red && navy.blue - navy.red > 80,
			"{navy} is still a blue"
		);
		assert_eq!(Color::hex(0x18_181b).bright_on(card, ink), ink);
		let coral = Color::hex(0xfb_6a50);
		assert_eq!(coral.bright_on(card, ink), coral, "it already stands out");
	}
}
