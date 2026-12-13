//! Text shaping, kerning, word-boundary line wrapping, alignment, and layout
//! measurement.
//!
//! Runs identically on Wasm guests (`no-default-features`) and native/browser
//! GPU hosts, supporting both parsed TrueType [`FontFace`]s and the built-in
//! proportional geometric fallback font.

use crate::font::FALLBACK_METRICS;
use crate::font::FontFace;
use crate::font::fallback_advance_em;
use crate::model::TextAlign;
use crate::model::TextStyle;
use crate::protocol::FontId;

/// One positioned glyph in logical points relative to a text block's top-left
/// `origin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionedGlyph {
	/// TrueType glyph id when a [`FontFace`] is active, or Unicode code point
	/// when using the built-in geometric fallback font.
	pub glyph_id: u32,
	/// Original character (used by the fallback outline generator).
	pub ch: char,
	/// Font id selected for this glyph.
	pub font: FontId,
	/// Baseline X position relative to block origin, in logical points.
	pub x: f32,
	/// Baseline Y position relative to block origin, in logical points.
	pub y: f32,
	/// Horizontal advance in logical points.
	pub advance: f32,
}

/// Complete laid-out text run with overall bounding box and positioned glyphs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayout {
	pub glyphs: Vec<PositionedGlyph>,
	pub width: f32,
	pub height: f32,
	pub line_count: usize,
}

struct LineItem {
	glyph_id: u32,
	ch: char,
	x: f32,
	advance: f32,
}

/// Lays out `text` using `style` and an optional parsed [`FontFace`], applying
/// TrueType kerning, letter spacing, explicit newlines, word-boundary wrapping
/// against `style.max_width`, and `style.align`.
#[must_use]
pub fn layout_text(text: &str, style: TextStyle, face: Option<&FontFace>) -> TextLayout {
	let size = style.size.clamp(1.0, 512.0);
	let metrics = face.map_or(FALLBACK_METRICS, FontFace::metrics);
	let scale = size / metrics.units_per_em.max(1.0);
	let ascent = metrics.ascender * scale;
	let line_step = (size * style.line_height.clamp(0.5, 10.0)).max(size * 0.5);

	let mut lines: Vec<(Vec<LineItem>, f32)> = Vec::new();
	let max_w = style.max_width.filter(|w| *w > 0.0);

	for raw_para in text.split('\n') {
		let para = raw_para.strip_suffix('\r').unwrap_or(raw_para);

		if para.is_empty() {
			lines.push((Vec::new(), 0.0));
			continue;
		}

		wrap_paragraph(para, style, size, scale, face, max_w, &mut lines);
	}

	if lines.is_empty() {
		return TextLayout::default();
	}

	let max_line_width = lines.iter().map(|(_, w)| *w).fold(0.0_f32, f32::max);
	let ref_width = max_w.unwrap_or(max_line_width);
	let mut glyphs = Vec::with_capacity(text.len());

	for (line_idx, (items, line_w)) in lines.iter().enumerate() {
		let align_offset = match style.align {
			TextAlign::Start => 0.0,
			TextAlign::Center => ((ref_width - line_w) * 0.5).max(0.0),
			TextAlign::End => (ref_width - line_w).max(0.0),
		};

		let baseline_y = ascent + line_idx as f32 * line_step;

		for item in items {
			if item.ch.is_whitespace() {
				continue;
			}

			glyphs.push(PositionedGlyph {
				glyph_id: item.glyph_id,
				ch: item.ch,
				font: style.font,
				x: align_offset + item.x,
				y: baseline_y,
				advance: item.advance,
			});
		}
	}

	TextLayout {
		glyphs,
		width: max_line_width,
		height: lines.len() as f32 * line_step,
		line_count: lines.len(),
	}
}

/// Measures the `(width, height)` bounding box of `text` in logical points.
#[must_use]
pub fn measure_text(text: &str, style: TextStyle, face: Option<&FontFace>) -> (f32, f32) {
	let layout = layout_text(text, style, face);
	(layout.width, layout.height)
}

fn char_metrics(
	ch: char,
	prev_gid: Option<u16>,
	size: f32,
	scale: f32,
	letter_spacing: f32,
	face: Option<&FontFace>,
) -> (u32, Option<u16>, f32, f32) {
	if let Some(font) = face {
		let gid = font.glyph_id(ch);
		let kern = prev_gid.map_or(0.0, |prev| font.kern_units(prev, gid) * scale);
		let adv = font.advance_units(gid) * scale + letter_spacing;
		(u32::from(gid), Some(gid), kern, adv)
	} else {
		let adv = fallback_advance_em(ch) * size + letter_spacing;
		(ch as u32, None, 0.0, adv)
	}
}

fn wrap_paragraph(
	para: &str,
	style: TextStyle,
	size: f32,
	scale: f32,
	face: Option<&FontFace>,
	max_w: Option<f32>,
	out_lines: &mut Vec<(Vec<LineItem>, f32)>,
) {
	let mut cur_items: Vec<LineItem> = Vec::new();
	let mut cur_x = 0.0_f32;
	let mut prev_gid: Option<u16> = None;
	let mut last_break: Option<usize> = None;

	for ch in para.chars() {
		let (gid, next_gid, kern, adv) =
			char_metrics(ch, prev_gid, size, scale, style.letter_spacing, face);
		let next_x = (cur_x + kern + adv).max(0.0);

		if let Some(limit) = max_w
			&& !cur_items.is_empty()
			&& !ch.is_whitespace()
			&& next_x > limit
		{
			if let Some(break_idx) = last_break {
				let carried: Vec<LineItem> = cur_items.drain(break_idx + 1..).collect();
				// Trim trailing whitespace from the committed line.
				while cur_items.last().is_some_and(|it| it.ch.is_whitespace()) {
					cur_items.pop();
				}

				let line_w = cur_items.last().map_or(0.0, |it| it.x + it.advance);
				out_lines.push((std::mem::take(&mut cur_items), line_w));

				// Reflow carried word at x = 0 on the new line.
				cur_x = 0.0;
				prev_gid = None;
				last_break = None;

				for c_item in carried {
					let (cgid, cnext, ckern, cadv) =
						char_metrics(c_item.ch, prev_gid, size, scale, style.letter_spacing, face);
					cur_x = (cur_x + ckern).max(0.0);
					cur_items.push(LineItem {
						glyph_id: cgid,
						ch: c_item.ch,
						x: cur_x,
						advance: cadv,
					});

					cur_x += cadv;
					prev_gid = cnext;
				}

				// Recompute current char on the new line.
				let (ngid, nnext, nkern, nadv) =
					char_metrics(ch, prev_gid, size, scale, style.letter_spacing, face);
				cur_x = (cur_x + nkern).max(0.0);
				cur_items.push(LineItem {
					glyph_id: ngid,
					ch,
					x: cur_x,
					advance: nadv,
				});
				cur_x += nadv;
				prev_gid = nnext;
				continue;
			}

			// Single word wider than max_w: break cleanly at character boundary.
			let line_w = cur_items.last().map_or(0.0, |it| it.x + it.advance);
			out_lines.push((std::mem::take(&mut cur_items), line_w));
			let (ngid, nnext, _, nadv) =
				char_metrics(ch, None, size, scale, style.letter_spacing, face);
			cur_items.push(LineItem {
				glyph_id: ngid,
				ch,
				x: 0.0,
				advance: nadv,
			});
			cur_x = nadv;
			prev_gid = nnext;
			continue;
		}

		cur_x = (cur_x + kern).max(0.0);

		if ch.is_whitespace() {
			last_break = Some(cur_items.len());
		}

		cur_items.push(LineItem {
			glyph_id: gid,
			ch,
			x: cur_x,
			advance: adv,
		});
		cur_x += adv;
		prev_gid = next_gid;
	}

	while cur_items.last().is_some_and(|it| it.ch.is_whitespace()) {
		cur_items.pop();
	}

	let line_w = cur_items.last().map_or(0.0, |it| it.x + it.advance);
	out_lines.push((cur_items, line_w));
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::model::Color;

	#[test]
	fn wraps_aligns_and_measures_text_accurately() {
		let style = TextStyle::new(16.0, Color::BLACK)
			.max_width(80.0)
			.align(TextAlign::Center);
		let layout = layout_text("Hello world from leptoskit", style, None);
		assert!(layout.line_count >= 2);
		assert!(layout.width <= 82.0);
		assert!(!layout.glyphs.is_empty());
		// Centered first glyph must shift right of x = 0.
		assert!(layout.glyphs[0].x > 0.0);
	}

	#[test]
	fn kerns_real_truetype_pairs_if_installed() {
		let Ok(bytes) = std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf") else {
			return;
		};
		let face = FontFace::parse(&bytes).expect("parse DejaVuSans");
		let style = TextStyle::new(32.0, Color::BLACK);
		let layout = layout_text("AVATAR\nLine 2", style, Some(&face));
		assert_eq!(layout.line_count, 2);
		assert!(layout.width > 80.0);
		assert!(layout.height >= 64.0);
	}
}
