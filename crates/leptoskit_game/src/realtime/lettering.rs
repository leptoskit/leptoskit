//! The lettering of the interface over a window's picture.
//!
//! One face both measures a text for the layout and draws it, so what is drawn
//! fills the box the layout gave it. The canvas draws each letter at the
//! window's own pixels.

use std::sync::Arc;

use leptoskit_canvas::FontError;
use leptoskit_canvas::FontFace;
use leptoskit_canvas::FontId;
use leptoskit_canvas::Point;
use leptoskit_canvas::Scene;
use leptoskit_canvas::TextAlign;
use leptoskit_canvas::TextStyle;
use leptoskit_canvas::measure_text;
use leptoskit_native::TextMeasurer;
use leptoskit_yoga::AvailableSpace;
use leptoskit_yoga::Direction;
use leptoskit_yoga::Size;

use crate::overlay::Label;
use crate::scene;

/// What a game's interface is written in unless it brings a face of its own.
const FACE: &[u8] = include_bytes!("../../assets/fonts/SkribbleNoto-Game.ttf");

/// More points than a layout rounds off a width. With them, a text that just
/// fits its box is not wrapped once more when it is drawn.
const SLACK: f32 = 1.0 / 32.0;

#[derive(Clone, Debug)]
pub(crate) struct Lettering(Arc<FontFace>);

impl Default for Lettering {
	fn default() -> Self {
		Self::new(FACE).expect("the face in this crate is TrueType")
	}
}

impl Lettering {
	/// Lettering in the TrueType face that `bytes` are the file of.
	pub(crate) fn new(bytes: &[u8]) -> Result<Self, FontError> {
		Ok(Self(Arc::new(FontFace::parse(bytes)?)))
	}

	/// Readies `canvas` to draw what [`Self::write`] adds to a scene.
	pub(crate) fn install(&self, canvas: &mut leptoskit_canvas::Renderer) -> Result<(), FontError> {
		canvas.register_font_face(FontId::DEFAULT, FontFace::clone(&self.0))
	}

	/// Adds `label` to `scene`: from the top of its box, as the layout measured
	/// it, or in the middle for a button.
	pub(crate) fn write(&self, scene: Scene, label: &Label) -> Scene {
		let (frame, insets) = (label.frame, label.insets);
		let room = frame.width - insets.left - insets.right;
		let mut style = self.style(label.style, Some(room));
		style.color = scene::color(label.color);
		let mut top = frame.y + insets.top;

		if label.is_button {
			style.align = TextAlign::Center;
			top += (frame.height - self.measure(&label.text, style).height) / 2.0;
		}

		// The canvas writes from the top of the letters, and a line is higher.
		let metrics = self.0.metrics();
		let letters = (metrics.ascender - metrics.descender) / metrics.units_per_em * style.size;
		top += (style.line_height * style.size - letters) / 2.0;
		scene.draw_text(&label.text, Point::new(frame.x + insets.left, top), style)
	}

	/// How the canvas sets text that the tree wants in `style`, in lines of up to
	/// `room` points.
	fn style(&self, style: leptoskit_native::TextStyle, room: Option<f32>) -> TextStyle {
		let is_leftward = style.direction == Direction::Rtl;
		TextStyle {
			size: style.font_size,
			line_height: style.line_height.map_or_else(
				|| self.0.metrics().default_line_height(),
				|points| points / style.font_size,
			),
			align: match style.text_align {
				leptoskit_native::TextAlign::Center => TextAlign::Center,
				leptoskit_native::TextAlign::Start if !is_leftward => TextAlign::Start,
				leptoskit_native::TextAlign::End if is_leftward => TextAlign::Start,
				_ => TextAlign::End,
			},
			max_width: room.map(|room| room + SLACK),
			..TextStyle::default()
		}
	}

	fn measure(&self, text: &str, style: TextStyle) -> Size<f32> {
		let (width, height) = measure_text(text, style, Some(&self.0));
		Size::new(width, height)
	}
}

impl TextMeasurer for Lettering {
	fn measure(
		&self,
		text: &str,
		style: leptoskit_native::TextStyle,
		available: Size<AvailableSpace>,
	) -> Size<f32> {
		let room = match available.width {
			AvailableSpace::Definite(width) => Some(width),
			AvailableSpace::MaxContent => None,
			// Lines are no shorter than the longest word.
			AvailableSpace::MinContent => text
				.split_whitespace()
				.map(|word| self.measure(word, self.style(style, None)).width)
				.reduce(f32::max),
		};
		self.measure(text, self.style(style, room))
	}
}

#[cfg(test)]
mod tests {
	use leptoskit_native::FontWeight;

	use super::*;

	/// The Efik alphabet's own letters, some of its neighbours', and what a game
	/// has besides words.
	const LETTERS: &str = "ọẹịụỌẸỊỤñÑŋŊṣṢḍɛɔẸéàôüßøłžÿ°×–—‘’“”…€£₦";

	#[test]
	fn the_face_has_the_letters_it_is_for() {
		let Lettering(face) = Lettering::default();

		for letter in LETTERS.chars() {
			let glyph = face.glyph_id(letter);
			assert_ne!(glyph, 0, "{letter}");
			// An accent is over or under its letter.
			let outline = face.glyph_outline(glyph, 16.0);
			let ink = outline.path.bounds().unwrap();
			assert!(ink.x > -2.0, "{letter}: {ink:?}");
			assert!(
				ink.x + ink.width < outline.advance_px + 2.0,
				"{letter}: {ink:?}"
			);
		}

		assert!(matches!(
			Lettering::new(b"no font at all"),
			Err(FontError::Invalid(_))
		));
	}

	#[test]
	fn a_line_is_no_shorter_than_the_longest_word() {
		let lettering = Lettering::default();
		let style = leptoskit_native::TextStyle::new(20.0, FontWeight::default());
		let measure = |text, width| {
			let height = AvailableSpace::MaxContent;
			TextMeasurer::measure(&lettering, text, style, Size { width, height })
		};
		let one = measure("lanterns", AvailableSpace::MaxContent);
		let all = measure("the lanterns lit", AvailableSpace::MinContent);
		assert_eq!((all.width, all.height), (one.width, one.height * 3.0));
		assert_eq!(measure("", AvailableSpace::MinContent).height, one.height);
		// As many lines in a box that is just wide enough.
		let again = measure(
			"the lanterns lit",
			AvailableSpace::Definite(all.width - 0.01),
		);
		assert_eq!(again.height, all.height);
	}

	#[test]
	fn text_starts_on_the_side_it_is_read_from() {
		use leptoskit_native::TextAlign as Wanted;

		let lettering = Lettering::default();

		for (direction, align, expected) in [
			(Direction::Ltr, Wanted::Start, TextAlign::Start),
			(Direction::Ltr, Wanted::End, TextAlign::End),
			(Direction::Rtl, Wanted::Start, TextAlign::End),
			(Direction::Rtl, Wanted::End, TextAlign::Start),
			(Direction::Rtl, Wanted::Center, TextAlign::Center),
		] {
			let style = leptoskit_native::TextStyle {
				text_align: align,
				direction,
				..leptoskit_native::TextStyle::new(20.0, FontWeight::default())
			};
			assert_eq!(lettering.style(style, None).align, expected);
		}
	}
}
