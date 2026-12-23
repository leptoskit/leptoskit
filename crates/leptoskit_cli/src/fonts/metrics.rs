//! Fallback faces that take up the same room as an app's own typeface.
//!
//! A browser draws text in a local font until a web font's file arrives, then
//! draws it again in the web font. When the two are different sizes, every
//! line changes length and the page jumps. CSS can scale a local font to
//! match: `size-adjust` sets its width, and `ascent-override`,
//! `descent-override`, and `line-gap-override` set its line height. This
//! module reads the app's font file and works out those four numbers.

use std::fmt::Write as _;

use skrifa::FontRef;
use skrifa::MetadataProvider as _;
use skrifa::instance::Size;

/// The heaviest weight that falls back to a regular local face. Heavier text
/// falls back to a bold one, as `font-semibold` and up are drawn in the bold
/// face of a system font that has no semibold.
const HEAVIEST_REGULAR: u16 = 599;

/// The weight bold text is drawn at.
const BOLD: u16 = 700;

/// How often each character appears in English text. The fallback matches
/// the average width these give, so a line of copy keeps its length.
const LETTER_FREQUENCIES: [(char, f64); 30] = [
	(' ', 0.1818),
	('e', 0.0941),
	('t', 0.0694),
	('a', 0.0617),
	('o', 0.0573),
	('i', 0.0548),
	('n', 0.0539),
	('s', 0.0503),
	('r', 0.0465),
	('h', 0.0414),
	('l', 0.0328),
	('d', 0.0303),
	('c', 0.0234),
	('u', 0.0222),
	('m', 0.0201),
	('f', 0.0175),
	('p', 0.0163),
	('g', 0.0151),
	('w', 0.0143),
	('y', 0.0135),
	('b', 0.0114),
	('v', 0.0076),
	(',', 0.0072),
	('.', 0.0067),
	('k', 0.0052),
	('T', 0.0033),
	('I', 0.0030),
	('A', 0.0027),
	('S', 0.0024),
	('C', 0.0023),
];

/// A font that is installed almost everywhere, under each name it goes by,
/// with the fonts other systems ship at the same widths.
#[derive(Debug, PartialEq, Eq)]
struct Local {
	names: &'static [&'static str],
	/// The average width of English text, in hundred-thousandths of an em.
	average: u32,
}

/// Arial on macOS, iOS, and Windows, Liberation Sans on Linux, and Roboto on
/// Android: their widths agree to within 0.1%.
const SANS: Local = Local {
	names: &[
		"Arial",
		"ArialMT",
		"Helvetica",
		"Liberation Sans",
		"LiberationSans",
		"Roboto",
		"Roboto-Regular",
	],
	average: 43_672,
};

const SANS_BOLD: Local = Local {
	names: &[
		"Arial Bold",
		"Arial-BoldMT",
		"Helvetica Bold",
		"Helvetica-Bold",
		"Liberation Sans Bold",
		"LiberationSans-Bold",
		"Roboto Bold",
		"Roboto-Bold",
	],
	average: 47_134,
};

/// Every one of these draws every character 0.6 em wide.
const MONO: Local = Local {
	names: &[
		"Courier New",
		"CourierNewPSMT",
		"Liberation Mono",
		"LiberationMono",
		"Roboto Mono",
		"RobotoMono-Regular",
		"Droid Sans Mono",
	],
	average: 60_010,
};

const MONO_BOLD: Local = Local {
	names: &[
		"Courier New Bold",
		"CourierNewPS-BoldMT",
		"Liberation Mono Bold",
		"LiberationMono-Bold",
		"Roboto Mono Bold",
		"RobotoMono-Bold",
		"Droid Sans Mono",
	],
	average: 60_010,
};

/// One `@font-face` rule that scales a local font to the size of the app's.
#[derive(Debug, PartialEq)]
pub(super) struct Fallback {
	/// The weights it stands in for.
	pub(super) weight: [u16; 2],
	/// Whether every character of the app's font has the same width.
	pub(super) monospace: bool,
	local: &'static Local,
	size_adjust: f64,
	ascent: f64,
	descent: f64,
	line_gap: f64,
}

impl Fallback {
	/// The rule, declaring its face as `family`.
	pub(super) fn rule(&self, family: &str, style: &str) -> String {
		let mut css = format!("@font-face{{font-family:\"{family}\";src:");

		for (index, name) in self.local.names.iter().enumerate() {
			let comma = if index == 0 { "" } else { "," };
			let _ = write!(css, "{comma}local(\"{name}\")");
		}

		let _ = write!(
			css,
			";font-weight:{};font-style:{style};size-adjust:{:.2}%;ascent-override:{:.2}%;\
			 descent-override:{:.2}%;line-gap-override:{:.2}%;}}",
			super::css_weight(self.weight),
			self.size_adjust * 100.0,
			self.ascent * 100.0,
			self.descent * 100.0,
			self.line_gap * 100.0,
		);

		css
	}
}

/// The fallbacks for one face of the app: one for the regular weights it
/// draws and one for the bold weights, so a variable font gets both. Empty
/// for a file whose metrics can't be read or that has no Latin letters to
/// compare, such as an icon font: it falls back to the system font as is.
pub(super) fn fallbacks(font: &[u8], [min, max]: [u16; 2]) -> Vec<Fallback> {
	let Ok(font) = FontRef::new(font) else {
		return Vec::new();
	};
	let ranges = if min <= HEAVIEST_REGULAR && max > HEAVIEST_REGULAR {
		vec![[min, HEAVIEST_REGULAR], [HEAVIEST_REGULAR + 1, max]]
	} else {
		vec![[min, max]]
	};

	ranges
		.into_iter()
		.filter_map(|weight| fallback(&font, weight))
		.collect()
}

fn fallback(font: &FontRef<'_>, weight: [u16; 2]) -> Option<Fallback> {
	let bold = weight[0] > HEAVIEST_REGULAR;
	// The weight pages use most from the range: 400 or 700 where it has them.
	let measured = if bold { BOLD } else { super::REGULAR }.clamp(weight[0], weight[1]);
	// A font without a `wght` axis has nothing to set, and stays as drawn.
	let location = font.axes().location([("wght", f32::from(measured))]);
	let metrics = font.metrics(Size::unscaled(), &location);
	let glyphs = font.glyph_metrics(Size::unscaled(), &location);
	let charmap = font.charmap();
	let em = f64::from(metrics.units_per_em);
	let advance = |character: char| {
		let glyph = charmap.map(character)?;
		let advance = f64::from(glyphs.advance_width(glyph)?);

		(advance > 0.0 && em > 0.0).then_some(advance / em)
	};

	let mut total = 0.0;
	let mut frequencies = 0.0;

	for (character, frequency) in LETTER_FREQUENCIES {
		total += advance(character)? * frequency;
		frequencies += frequency;
	}

	let average = total / frequencies;
	let monospace = (advance('i')? - advance('M')?).abs() < 0.001;

	let local = match (monospace, bold) {
		(true, true) => &MONO_BOLD,
		(true, false) => &MONO,
		(false, true) => &SANS_BOLD,
		(false, false) => &SANS,
	};

	let size_adjust = average / (f64::from(local.average) / 100_000.0);
	// The overrides are fractions of the adjusted size, so dividing by it
	// leaves lines exactly as tall as the app's font makes them.
	let line = |units: f32| f64::from(units).abs() / em / size_adjust;

	Some(Fallback {
		weight,
		monospace,
		local,
		size_adjust,
		ascent: line(metrics.ascent),
		descent: line(metrics.descent),
		line_gap: line(metrics.leading),
	})
}
