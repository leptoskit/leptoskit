//! The text size a person chose for their whole device.

use crate::props::LineHeight;
use crate::props::NativeProps;
use crate::props::TextStyle;

/// How much larger or smaller than usual a person wants text to be, from
/// their device's settings.
///
/// An app's font sizes are what the standard setting shows. Text up to 17
/// units, the size of body text, grows by the whole factor. Larger text is
/// already easy to read, so it grows by as many units as body text does and
/// not by its own factor. That is close to the curves iOS and Android use,
/// and it keeps a title from filling the screen.
///
/// ```
/// use leptoskit_native::TextScale;
///
/// let twice = TextScale::new(2.0);
/// assert_eq!(twice.font_size(12.0), 24.0);
/// assert_eq!(twice.font_size(17.0), 34.0);
/// assert_eq!(twice.font_size(30.0), 47.0);
/// assert_eq!(TextScale::default().font_size(30.0), 30.0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextScale(f32);

impl Default for TextScale {
	fn default() -> Self {
		Self(1.0)
	}
}

impl TextScale {
	/// The size body text has, up to which text grows by the whole factor.
	const BODY: f32 = 17.0;
	/// Beyond every platform's own settings; a mistaken value still leaves
	/// text a person can read.
	const FACTORS: std::ops::RangeInclusive<f32> = 0.5..=4.0;

	/// A scale from the factor a platform reports for body text, where `1.0`
	/// is the standard size. It is kept between `0.5` and `4.0`, and a value
	/// that isn't a number means the standard size.
	#[must_use]
	pub fn new(factor: f32) -> Self {
		if factor.is_nan() {
			return Self::default();
		}

		Self(factor.clamp(*Self::FACTORS.start(), *Self::FACTORS.end()))
	}

	/// How much body text grows.
	#[must_use]
	pub const fn factor(self) -> f32 {
		self.0
	}

	/// The size text of `size` is shown at.
	#[must_use]
	pub fn font_size(self, size: f32) -> f32 {
		(self.0 - 1.0).mul_add(size.clamp(0.0, Self::BODY), size)
	}

	fn is_standard(self) -> bool {
		self == Self::default()
	}

	/// The style text is measured in: its lines grow as much as its letters.
	pub(crate) fn style(self, mut style: TextStyle) -> TextStyle {
		if self.is_standard() || style.font_size <= 0.0 {
			return style;
		}

		let shown = self.font_size(style.font_size);
		style.line_height = style
			.line_height
			.map(|height| height * shown / style.font_size);
		style.font_size = shown;
		style
	}

	/// The props a backend draws text with, in the same sizes
	/// [`style`](Self::style) measures.
	pub(crate) fn apply(self, props: &mut NativeProps) {
		let size = props.font_size.unwrap_or(TextStyle::DEFAULT_FONT_SIZE);

		if self.is_standard() || size <= 0.0 {
			return;
		}

		let shown = self.font_size(size);
		props.font_size = Some(shown);

		if let Some(LineHeight::Fixed(height)) = props.line_height {
			props.line_height = Some(LineHeight::Fixed(height * shown / size));
		}

		// Words with a size of their own grow by that size.
		if let Some(spans) = props
			.rare
			.get_mut_if_set()
			.and_then(|rare| rare.spans.as_mut())
		{
			for span in spans {
				span.font_size = span.font_size.map(|size| self.font_size(size));
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::Element;
	use crate::TextSpan;
	use crate::props::FontWeight;

	#[test]
	fn a_factor_no_platform_reports_is_kept_in_range() {
		assert!(TextScale::new(f32::NAN).is_standard());
		assert_eq!(TextScale::new(f32::INFINITY).factor(), 4.0);
		assert_eq!(TextScale::new(-1.0).factor(), 0.5);
		assert_eq!(TextScale::new(1.35).factor(), 1.35);
	}

	#[test]
	fn sizes_keep_their_order_at_every_setting() {
		for factor in [0.5, 0.82, 1.0, 1.35, 2.0, 3.1, 4.0] {
			let scale = TextScale::new(factor);
			let mut last = 0.0;

			for size in 1..=96_u8 {
				let shown = scale.font_size(f32::from(size));
				assert!(shown > last, "{size} at {factor}: {shown} after {last}");
				last = shown;
			}
		}
	}

	#[test]
	fn measuring_and_drawing_agree() {
		let scale = TextScale::new(2.0);

		for line_height in [
			None,
			Some(LineHeight::Fixed(20.0)),
			Some(LineHeight::Relative(1.5)),
		] {
			for font_size in [None, Some(12.0), Some(30.0), Some(0.0)] {
				let mut props = NativeProps {
					font_size,
					..NativeProps::default()
				};
				props.line_height = line_height;
				let measured = scale.style(props.text_style());
				scale.apply(&mut props);
				assert_eq!(props.text_style(), measured);
			}
		}

		let style = TextStyle {
			line_height: Some(20.0),
			..TextStyle::new(10.0, FontWeight::Regular)
		};
		assert_eq!(scale.style(style).line_height, Some(40.0));
	}
	#[test]
	fn words_with_their_own_size_grow_too() {
		let mut props = Element::text("Total 12")
			.spans([
				TextSpan::new("Total ").font_size(12.0),
				TextSpan::new("12").bold(),
			])
			.props;
		TextScale::new(2.0).apply(&mut props);
		let sizes: Vec<_> = props
			.spans
			.iter()
			.flatten()
			.map(|span| span.font_size)
			.collect();
		assert_eq!(sizes, [Some(24.0), None]);
	}
}
