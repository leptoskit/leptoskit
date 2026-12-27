//! The Latin letters of an app's typeface, small enough to travel in a page.
//!
//! A font file arrives after the page that names it, so the first frame can
//! only use a font that is already in the page. A whole file is too big for
//! that, and most pages draw little of it. This module cuts one down to the
//! characters of the Western European languages, which takes about 20 KB for
//! one weight, and browsers fetch the file for any others.

use skera::DEFAULT_DROP_TABLES;
use skera::DEFAULT_LAYOUT_FEATURES;
use skera::Plan;
use skera::SubsetFlags;
use skera::subset_font;
use skrifa::FontRef;
use skrifa::MetadataProvider as _;
use skrifa::Tag;
use skrifa::raw::collections::IntSet;
use ttf2woff2::BrotliQuality;
use ttf2woff2::EncodeOptions;

/// The characters to keep: ASCII, the accented letters of the Western
/// European languages, and the punctuation, currency signs, and arrows that
/// user interfaces use most.
const LATIN: [(u32, u32); 14] = [
	(0x20, 0x7e),
	(0xa0, 0xff),
	(0x131, 0x131),
	(0x152, 0x153),
	(0x2013, 0x2014),
	(0x2018, 0x201e),
	(0x2020, 0x2022),
	(0x2026, 0x2026),
	(0x2030, 0x2030),
	(0x2039, 0x203a),
	(0x20ac, 0x20ac),
	(0x2122, 0x2122),
	(0x2190, 0x2193),
	(0x2212, 0x2212),
];

/// The largest cut-down font worth compressing, in bytes. One that is bigger
/// (a font with many variable axes) stays too big for a page.
const LARGEST: usize = 128 * 1024;

/// The [`LATIN`] characters of the font in `bytes`, as WOFF2. `None` when it
/// doesn't draw the Latin alphabet, as an icon font doesn't, when what is left
/// is still too big for a page, or when the file can't be cut down.
pub(super) fn latin(bytes: &[u8]) -> Option<Vec<u8>> {
	let font = FontRef::new(bytes).ok()?;
	let characters = font.charmap();

	if !('A'..='Z')
		.chain('a'..='z')
		.all(|letter| characters.map(letter).is_some())
	{
		return None;
	}

	let cut = cut(&font, &LATIN).filter(|cut| cut.len() <= LARGEST)?;
	let options = EncodeOptions {
		quality: BrotliQuality::from(11),
		transform_glyf_loca: true,
		..EncodeOptions::default()
	};

	ttf2woff2::encode_with_options(&cut, options).ok()
}

/// `font` with only its glyphs for `characters`, given as inclusive ranges.
///
/// Every variable axis stays, and so does what browsers apply by default, such
/// as kerning and ligatures, with the equal-width digits of `tabular-nums`.
/// Optional features, such as stylistic sets, don't.
fn cut(font: &FontRef<'_>, characters: &[(u32, u32)]) -> Option<Vec<u8>> {
	let mut kept = IntSet::empty();

	for &(first, last) in characters {
		kept.insert_range(first..=last);
	}

	let plan = Plan::new(
		&IntSet::empty(),
		&kept,
		font,
		SubsetFlags::SUBSET_FLAGS_NO_HINTING,
		&DEFAULT_DROP_TABLES.iter().copied().collect(),
		&IntSet::all(),
		&DEFAULT_LAYOUT_FEATURES
			.iter()
			.copied()
			.chain([Tag::new(b"tnum")])
			.collect(),
		&IntSet::empty(),
		&IntSet::empty(),
	);

	subset_font(font, &plan).ok()
}

/// [`LATIN`] as a CSS `unicode-range`.
pub(super) fn unicode_range() -> String {
	LATIN
		.map(|(first, last)| {
			if first == last {
				format!("U+{first:X}")
			} else {
				format!("U+{first:X}-{last:X}")
			}
		})
		.join(",")
}

#[cfg(test)]
mod tests {
	use skrifa::instance::LocationRef;
	use skrifa::instance::Size;

	use super::*;
	use crate::fonts::tests::repository_font;

	#[test]
	fn the_letters_are_the_size_they_are_in_the_file() {
		let file = repository_font("devtools/assets/fonts/SkribbleNoto-DevTools.ttf");
		let file = FontRef::new(&file).expect("a font");
		let letters = cut(&file, &LATIN).expect("its letters");
		let letters = FontRef::new(&letters).expect("a font");
		let width = |font: &FontRef<'_>, letter: char| {
			let glyph = font.charmap().map(letter)?;

			font.glyph_metrics(Size::unscaled(), LocationRef::default())
				.advance_width(glyph)
		};

		for letter in "Aéz09—“”…".chars() {
			assert!(width(&letters, letter).is_some(), "{letter} is kept");
			assert_eq!(width(&letters, letter), width(&file, letter), "{letter}");
		}

		let line = |font: &FontRef<'_>| {
			let metrics = font.metrics(Size::unscaled(), LocationRef::default());

			(metrics.ascent, metrics.descent, metrics.leading)
		};
		assert_eq!(line(&letters), line(&file));

		// Polish and Czech letters stay in the file, for the pages that use them.
		assert!(width(&file, 'ą').is_some());
		assert!(width(&letters, 'ą').is_none());
	}

	#[test]
	fn a_font_without_the_latin_alphabet_has_no_letters_to_carry() {
		let file = repository_font("devtools/assets/fonts/SkribbleNoto-DevTools.ttf");
		let font = FontRef::new(&file).expect("a font");
		let digits = cut(&font, &[(0x30, 0x39)]).expect("its digits");

		assert!(latin(&file).is_some_and(|letters| letters.starts_with(b"wOF2")));
		assert_eq!(latin(&digits), None);
		assert_eq!(latin(b"\0\x01\0\0 a font"), None);
	}
}
