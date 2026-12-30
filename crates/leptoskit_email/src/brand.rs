//! An app's look, described once: its name, colours, shape and small print.

use crate::Color;
use crate::Element;
use crate::Img;
use crate::IntoNode;
use crate::Node;
use crate::ThemedImg;
use crate::WebUrl;
use crate::color::TEXT_CONTRAST;

/// How an app's emails look, and what their footer says.
///
/// A name and a colour are enough: the rest is worked out from them, light
/// and dark, with text that is readable whatever the colour. Every field is
/// public, so anything can be changed.
///
/// ```
/// use leptoskit_email::Brand;
/// use leptoskit_email::Color;
/// use leptoskit_email::Logo;
/// use leptoskit_email::WebUrl;
///
/// let brand = Brand::new("Notes", Color::hex(0x3b5bdb))
/// 	.url(WebUrl::parse("https://notes.example")?)
/// 	.logo(Logo::mark(
/// 		WebUrl::parse("https://notes.example/logo.png")?,
/// 		32,
/// 	))
/// 	.support("help@notes.example")
/// 	.footer(["Notes Ltd, 1 High Street, London"]);
/// # Ok::<(), leptoskit_email::NotAWebUrl>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Brand {
	/// What people call the app.
	pub name: String,
	/// Where the app lives. The footer names it and leads there.
	pub url: Option<WebUrl>,
	/// The logo at the top. Without one, the name's first letter is drawn
	/// on the accent colour.
	pub logo: Option<Logo>,
	/// The colours in a light mail app.
	pub light: Palette,
	/// The colours in a dark one.
	pub dark: Palette,
	/// The corners and borders.
	pub shape: Shape,
	/// The last lines of every email, such as the company's address.
	pub footer: Vec<String>,
	/// Where to get help: an email address, or a web address.
	pub support: Option<String>,
	/// The language of the emails, such as `en` or `pt-BR`. A language
	/// written from right to left turns the layout round.
	pub lang: String,
	/// The words that are the same in every email.
	pub words: BrandWords,
}

impl Brand {
	/// A brand from its name and its colour, with [`Palette::light`],
	/// [`Palette::dark`] and [`Shape::SOFT`].
	#[must_use]
	pub fn new(name: impl Into<String>, color: Color) -> Self {
		Self {
			name: name.into(),
			url: None,
			logo: None,
			light: Palette::light(color),
			dark: Palette::dark(color),
			shape: Shape::SOFT,
			footer: Vec::new(),
			support: None,
			lang: "en".to_owned(),
			words: BrandWords::default(),
		}
	}

	/// Sets where the app lives.
	#[must_use]
	pub fn url(mut self, url: WebUrl) -> Self {
		self.url = Some(url);
		self
	}

	/// Sets the logo.
	#[must_use]
	pub fn logo(mut self, logo: Logo) -> Self {
		self.logo = Some(logo);
		self
	}

	/// Sets the colours, in a light mail app and in a dark one.
	#[must_use]
	pub const fn palette(mut self, light: Palette, dark: Palette) -> Self {
		self.light = light;
		self.dark = dark;
		self
	}

	/// Sets the corners and borders.
	#[must_use]
	pub const fn shape(mut self, shape: Shape) -> Self {
		self.shape = shape;
		self
	}

	/// Sets the last lines of every email.
	#[must_use]
	pub fn footer<I, T>(mut self, lines: I) -> Self
	where
		I: IntoIterator<Item = T>,
		T: Into<String>,
	{
		self.footer = lines.into_iter().map(Into::into).collect();
		self
	}

	/// Sets where to get help: an email address, or a web address.
	#[must_use]
	pub fn support(mut self, support: impl Into<String>) -> Self {
		self.support = Some(support.into());
		self
	}

	/// Sets the language, and the words every email has in it.
	#[must_use]
	pub fn translated(mut self, lang: impl Into<String>, words: BrandWords) -> Self {
		self.lang = lang.into();
		self.words = words;
		self
	}

	/// `rtl` for a language written from right to left, or `ltr`.
	pub(crate) fn direction(&self) -> &'static str {
		const RIGHT_TO_LEFT: [&str; 10] =
			["ar", "ckb", "dv", "fa", "he", "ps", "sd", "ug", "ur", "yi"];
		let language = self.lang.split('-').next().unwrap_or_default();

		if RIGHT_TO_LEFT
			.iter()
			.any(|code| code.eq_ignore_ascii_case(language))
		{
			"rtl"
		} else {
			"ltr"
		}
	}

	/// Where a line starts: `left`, or `right` from right to left.
	pub(crate) fn start(&self) -> &'static str {
		if self.direction() == "rtl" {
			"right"
		} else {
			"left"
		}
	}

	/// The classes that give `utility` a colour of the palettes, such as
	/// `text-[#16111f] dark:text-[#ffffff]`.
	pub(crate) fn tint(&self, utility: &str, pick: impl Fn(&Palette) -> Color) -> String {
		let (light, dark) = (pick(&self.light), pick(&self.dark));
		format!("{utility}-[{light}] dark:{utility}-[{dark}]")
	}

	/// Each pair of colours the emails set text in that's hard to read, in
	/// words. Empty for a brand made of a name and a colour: it's for one
	/// whose [`Palette`] was set by hand, in a test.
	///
	/// ```
	/// use leptoskit_email::Brand;
	/// use leptoskit_email::Color;
	///
	/// let mut brand = Brand::new("Notes", Color::hex(0x3b5bdb));
	/// assert!(brand.hard_to_read().is_empty());
	///
	/// brand.light.muted = Color::hex(0xcccccc);
	/// assert!(brand.hard_to_read()[0].starts_with("In light mode, small print"));
	/// ```
	#[must_use]
	pub fn hard_to_read(&self) -> Vec<String> {
		[("light", &self.light), ("dark", &self.dark)]
			.into_iter()
			.flat_map(|(theme, palette)| {
				palette
					.text_pairs()
					.into_iter()
					.filter(|(_, text, background)| text.contrast(*background) < TEXT_CONTRAST)
					.map(move |(pair, text, background)| {
						format!(
							"In {theme} mode, {pair} ({text} on {background}) has a contrast of \
							 {:.2}; text needs {TEXT_CONTRAST}.",
							text.contrast(background)
						)
					})
			})
			.collect()
	}
}

/// The words in every email of a brand, around whatever it says.
///
/// Each is one sentence. `{brand}`, `{recipient}` and `{support}` stand for
/// the values, so a translation can put them where its grammar wants them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrandWords {
	/// Who the email is for and from: `Sent to {recipient} by {brand}.`
	pub sent_to: String,
	/// Where to get help: `Questions? Write to {support}.`
	pub support: String,
	/// Over a button's link written out: `Or open this link in your
	/// browser:`
	pub open_link: String,
}

impl Default for BrandWords {
	fn default() -> Self {
		Self {
			sent_to: "Sent to {recipient} by {brand}.".to_owned(),
			support: "Questions? Write to {support}.".to_owned(),
			open_link: "Or open this link in your browser:".to_owned(),
		}
	}
}

/// A brand's logo: a picture on the web, with one for dark mail apps when
/// the first wouldn't show on a dark card.
///
/// Use a PNG at twice the size it's shown at. Gmail and Outlook don't show
/// SVG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Logo {
	/// The picture.
	pub light: WebUrl,
	/// The picture in a dark mail app, or the same one.
	pub dark: Option<WebUrl>,
	/// How wide it's shown, in pixels.
	pub width: u16,
	/// How tall it's shown, in pixels.
	pub height: u16,
	/// Whether the brand's name is written beside it. When it isn't, the
	/// picture is described by the name, so a reader with pictures off
	/// still sees who wrote.
	pub named: bool,
}

impl Logo {
	/// A square mark, `size` pixels a side, with the name written beside
	/// it.
	#[must_use]
	pub const fn mark(url: WebUrl, size: u16) -> Self {
		Self {
			light: url,
			dark: None,
			width: size,
			height: size,
			named: true,
		}
	}

	/// A logo that already says the name.
	#[must_use]
	pub const fn wordmark(url: WebUrl, width: u16, height: u16) -> Self {
		Self {
			light: url,
			dark: None,
			width,
			height,
			named: false,
		}
	}

	/// Sets the picture a dark mail app shows instead, of the same size.
	#[must_use]
	pub fn dark(mut self, url: WebUrl) -> Self {
		self.dark = Some(url);
		self
	}

	/// The picture, described by `brand`'s name unless that's beside it.
	pub(crate) fn picture(&self, brand: &Brand) -> Node {
		let alt = if self.named { "" } else { brand.name.as_str() };
		let picture = |url: &WebUrl| -> Element {
			Img(url.as_str(), alt)
				.width(self.width.to_string())
				.height(self.height.to_string())
				.style("width", format!("{}px", self.width))
				.style("height", format!("{}px", self.height))
				// How the name reads where pictures are off.
				.class(brand.tint("text", |palette| palette.ink))
				.class("font-sans text-[18px] font-semibold")
		};

		match &self.dark {
			Some(dark) => ThemedImg(picture(&self.light), picture(dark)),
			None => picture(&self.light).into_node(),
		}
	}
}

/// The colours of an email in one theme.
///
/// The text on a button has no colour here: it's [`Palette::on_accent`],
/// whichever of the others reads best on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
	/// Behind the card.
	pub page: Color,
	/// The card everything is on.
	pub card: Color,
	/// The fill behind a code, a link or a list of details.
	pub well: Color,
	/// The lines between things.
	pub line: Color,
	/// The border of the card and of the button, and their shadow.
	pub edge: Color,
	/// Text.
	pub ink: Color,
	/// Small print.
	pub muted: Color,
	/// The brand's colour, for the button and the drawn mark.
	pub accent: Color,
	/// The mark on a warning.
	pub alert: Color,
}

impl Palette {
	/// Light colours around `accent`: a white card on a page with a little
	/// of it.
	#[must_use]
	pub fn light(accent: Color) -> Self {
		let well = Color::WHITE.mix(accent, 0.08);
		let ink = Color::hex(0x12_1217).mix(accent, 0.1);
		let line = Color::WHITE.mix(accent, 0.1).mix(ink, 0.1);
		Self {
			page: Color::WHITE.mix(accent, 0.06),
			card: Color::WHITE,
			well,
			line,
			edge: line,
			ink,
			muted: ink.mix(Color::WHITE, 0.36).readable_on(well, Color::BLACK),
			accent,
			alert: Color::hex(0xa8_3a0b).readable_on(well, Color::BLACK),
		}
	}

	/// Dark colours around `accent`, which is brightened when it would be
	/// lost on a dark card: navy becomes a brighter blue, and black becomes
	/// the colour of the text.
	#[must_use]
	pub fn dark(accent: Color) -> Self {
		let card = Color::hex(0x18_181c).mix(accent, 0.05);
		let well = Color::hex(0x26_262c).mix(accent, 0.07);
		let ink = Color::hex(0xf6_f6f8);
		let line = Color::hex(0x3a_3a42).mix(accent, 0.08);
		Self {
			page: Color::hex(0x0c_0c0f).mix(accent, 0.04),
			card,
			well,
			line,
			edge: line,
			ink,
			muted: ink.mix(card, 0.3).readable_on(well, Color::WHITE),
			accent: accent.bright_on(card, ink),
			alert: Color::hex(0xff_b454).readable_on(well, Color::WHITE),
		}
	}

	/// The colour of text on the accent: this palette's own ink or card
	/// when either is readable there, or black or white, one of which
	/// always is.
	#[must_use]
	pub fn on_accent(&self) -> Color {
		let readable = |color: &Color| color.contrast(self.accent) >= TEXT_CONTRAST;
		[self.card, self.ink]
			.into_iter()
			.find(readable)
			.unwrap_or_else(|| {
				if Color::WHITE.contrast(self.accent) >= Color::BLACK.contrast(self.accent) {
					Color::WHITE
				} else {
					Color::BLACK
				}
			})
	}

	/// Whether a button in the accent is too close to the card to be seen
	/// on it, as a pale yellow is on white.
	pub(crate) fn button_fades(&self) -> bool {
		self.accent != self.accent.visible_on(self.card, self.ink)
	}

	/// The line round a button: the brand's edge where it `has_border`, and
	/// otherwise the accent, which doesn't show. A button that fades into
	/// the card has a darker shade of the accent instead, unless the edge
	/// already shows.
	pub(crate) fn button_edge(&self, has_border: bool) -> Color {
		let edge = if has_border { self.edge } else { self.accent };

		if self.button_fades() && edge != edge.visible_on(self.card, self.ink) {
			self.accent.visible_on(self.card, self.ink)
		} else {
			edge
		}
	}

	/// Every pair of colours text is set in: what it is, the text and what
	/// it's on.
	fn text_pairs(&self) -> [(&'static str, Color, Color); 8] {
		[
			("text on the card", self.ink, self.card),
			("text on a well", self.ink, self.well),
			("text on the page", self.ink, self.page),
			("small print on the card", self.muted, self.card),
			("small print on a well", self.muted, self.well),
			("small print on the page", self.muted, self.page),
			("a warning on a well", self.alert, self.well),
			("text on the button", self.on_accent(), self.accent),
		]
	}
}

/// The corners and borders of an email, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
	/// How round the card's corners are.
	pub card_radius: u16,
	/// How round a button's corners are. Half its height (24) or more
	/// makes a pill.
	pub button_radius: u16,
	/// How thick the card's border is, in [`Palette::edge`].
	pub card_border: u16,
	/// How thick a button's border is. A button too pale to show on the
	/// card has a thin one even at 0.
	pub button_border: u16,
	/// How far down and across a solid shadow lies under the card and the
	/// button, or 0 for none.
	pub shadow: u16,
}

impl Shape {
	/// Round corners, a thin line round the card, and a plain button.
	pub const SOFT: Self = Self {
		card_radius: 14,
		button_radius: 10,
		card_border: 1,
		button_border: 0,
		shadow: 0,
	};
	/// Square corners and thin lines.
	pub const SQUARE: Self = Self {
		card_radius: 0,
		button_radius: 0,
		card_border: 1,
		button_border: 1,
		shadow: 0,
	};
	/// Drawn with a pen: borders round the card and the button, and a solid
	/// shadow under both. Set [`Palette::edge`] to the ink's colour for it.
	pub const DRAWN: Self = Self {
		card_radius: 6,
		button_radius: 8,
		card_border: 2,
		button_border: 2,
		shadow: 4,
	};

	/// How round a well inside the card is: as round as the card, up to
	/// what a small box can take.
	pub(crate) fn well_radius(self) -> u16 {
		self.card_radius.min(10)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Colours across the whole range: every step of 51 in each channel.
	fn colors() -> impl Iterator<Item = Color> {
		(0..6 * 6 * 6).map(|index| {
			let (red, green, blue) = (index / 36, index / 6 % 6, index % 6);
			Color::hex((red * 51) << 16 | (green * 51) << 8 | (blue * 51))
		})
	}

	#[test]
	fn text_is_readable_whatever_the_brand_colour() {
		for color in colors() {
			let brand = Brand::new("Notes", color);
			assert_eq!(brand.hard_to_read(), Vec::<String>::new(), "{color}");
			assert_eq!(brand.light.accent, color, "light mode keeps the colour");
			assert!(
				brand.dark.accent.contrast(brand.dark.card) >= 3.0,
				"{color}: the button shows on a dark card"
			);

			for has_border in [false, true] {
				let edge = brand.light.button_edge(has_border);
				assert!(
					!brand.light.button_fades() || edge.contrast(brand.light.card) >= 3.0,
					"{color}: a line shows where the button ends on a light card"
				);
			}
		}
	}

	#[test]
	fn text_on_the_button_is_the_brands_own_colour_where_it_can_be() {
		let blue = Palette::light(Color::hex(0x3b_5bdb));
		assert_eq!(blue.on_accent(), blue.card);
		let sun = Palette::light(Color::hex(0xfa_db2c));
		assert_eq!(sun.on_accent(), sun.ink);
		let pale = Palette {
			card: Color::hex(0xff_f0f0),
			ink: Color::hex(0x88_8888),
			accent: Color::hex(0xff_ffff),
			..blue
		};
		assert_eq!(pale.on_accent(), Color::BLACK);
		let dark = Palette {
			accent: Color::BLACK,
			card: Color::hex(0x11_1111),
			ink: Color::hex(0x44_4444),
			..blue
		};
		assert_eq!(dark.on_accent(), Color::WHITE);
	}

	#[test]
	fn a_palette_that_is_hard_to_read_says_where() {
		let mut brand = Brand::new("Notes", Color::hex(0x3b_5bdb));
		brand.dark.muted = Color::hex(0x44_4444);
		let problems = brand.hard_to_read();
		assert_eq!(problems.len(), 3, "{problems:?}");
		assert!(
			problems[0].starts_with("In dark mode, small print on the card (#444444 on #"),
			"{problems:?}"
		);
	}

	#[test]
	fn a_language_decides_which_way_the_email_runs() {
		let brand =
			|lang: &str| Brand::new("Notes", Color::BLACK).translated(lang, BrandWords::default());
		assert_eq!(brand("ar-EG").direction(), "rtl");
		assert_eq!(brand("HE").start(), "right");
		assert_eq!(brand("pt-BR").direction(), "ltr");
		assert_eq!(brand("").start(), "left");
	}
}
