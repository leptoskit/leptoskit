//! `PangoCairo` measurement with the renderer's fonts.
//!
//! On the GTK thread the measurer shapes text with GTK's own Pango contexts
//! and keeps each layout it measured for the rest of that commit and the
//! next, so the text widget that draws it takes the shaped lines instead of
//! shaping the text a second time.

use std::cell::RefCell;
use std::collections::HashMap;
use std::thread::ThreadId;

use gtk::pango;
use leptoskit_native::FontWeight;
use leptoskit_native::TextMeasurer;
use leptoskit_native::TextStyle;
use leptoskit_yoga::AvailableSpace;
use leptoskit_yoga::Size;

/// Uses a new Pango context per call on the calling thread's default font
/// map, so no GTK objects cross threads and fonts load once per thread, not
/// once per label.
///
/// GTK decides per widget whether to hint font metrics: GTK 4.14 always does
/// on displays at scale 1, rounding every line to whole pixels, while older
/// releases and `HiDPI` displays leave them unhinted. The measurer copies that
/// decision so Yoga frames match the drawn labels.
#[derive(Debug, Clone, Copy, Default)]
pub struct GtkTextMeasurer {
	hinted: bool,
	/// The GTK thread, where this measurer shapes with the contexts GTK
	/// draws with and keeps what it shaped.
	gtk_thread: Option<ThreadId>,
}

impl GtkTextMeasurer {
	/// Creates a measurer with unhinted metrics, without retaining
	/// thread-affine GTK objects.
	pub const fn new() -> Self {
		Self {
			hinted: false,
			gtk_thread: None,
		}
	}

	/// Creates a measurer that matches text drawn by `widget` on its current
	/// display. Create a new one after the widget moves to a display with a
	/// different scale.
	pub fn for_widget(widget: &impl gtk::prelude::IsA<gtk::Widget>) -> Self {
		use gtk::prelude::WidgetExt;
		// GTK's contexts carry the display's font options, so a layout
		// measured with one draws exactly as a text widget's own would.
		let contexts = [pango::Direction::Ltr, pango::Direction::Rtl].map(|direction| {
			let context = widget.create_pango_context();
			context.set_base_dir(direction);
			context
		});
		// GTK rounds glyph positions exactly when it hints font metrics.
		let hinted = contexts[0].is_round_glyph_positions();
		SHAPED.with_borrow_mut(|shaped| shaped.contexts = Some(contexts));

		Self {
			hinted,
			gtk_thread: Some(std::thread::current().id()),
		}
	}

	/// The context to shape `rtl` text with: GTK's on the GTK thread, else a
	/// new one with the same hinting.
	fn context(&self, rtl: bool, shaping: bool) -> pango::Context {
		use pango::prelude::*;

		if shaping
			&& let Some(context) = SHAPED.with_borrow(|shaped| {
				shaped
					.contexts
					.as_ref()
					.map(|contexts| contexts[usize::from(rtl)].clone())
			}) {
			return context;
		}

		// Pango keeps one default font map per thread, with the fonts it has
		// loaded; the one GTK draws labels with on its own thread. A new map
		// loads them again, which took about 1.3 ms per label, against about
		// 45 µs on the default map.
		let context = pangocairo::FontMap::default().create_context();
		context.set_base_dir(if rtl {
			pango::Direction::Rtl
		} else {
			pango::Direction::Ltr
		});

		let mut options =
			pangocairo::cairo::FontOptions::new().expect("Cairo font options allocation");
		context.set_round_glyph_positions(self.hinted);
		options.set_hint_metrics(if self.hinted {
			pangocairo::cairo::HintMetrics::On
		} else {
			pangocairo::cairo::HintMetrics::Off
		});

		pangocairo::functions::context_set_font_options(&context, Some(&options));
		context
	}
}

/// At most this many measured layouts wait for their widgets; text measured
/// beyond them is shaped again when drawn.
const SHAPED_LIMIT: usize = 16_384;

thread_local! {
	static SHAPED: RefCell<Shaped> = RefCell::new(Shaped::default());
}

#[derive(Default)]
struct Shaped {
	/// GTK's contexts, left to right and right to left.
	contexts: Option<[pango::Context; 2]>,
	/// The layouts measured in this commit and the one before, by their
	/// text.
	layouts: HashMap<String, Vec<Measured>>,
	count: usize,
	/// Counts commits.
	commit: u32,
}

struct Measured {
	font: pango::FontDescription,
	layout: pango::Layout,
	commit: u32,
}

/// Takes a layout measured for `text` in `font` whose lines are the ones a
/// layout `width` pixels wide would break it into.
pub(crate) fn take_measured(
	text: &str,
	font: &pango::FontDescription,
	rtl: bool,
	width: i32,
) -> Option<pango::Layout> {
	SHAPED.with_borrow_mut(|shaped| {
		let layouts = shaped.layouts.get_mut(text)?;
		let index = layouts.iter().position(|measured| {
			measured.font == *font
				&& (measured.layout.context().base_dir() == pango::Direction::Rtl) == rtl
				&& fits(&measured.layout, width)
		})?;
		let layout = layouts.swap_remove(index).layout;

		if layouts.is_empty() {
			shaped.layouts.remove(text);
		}

		shaped.count -= 1;
		Some(layout)
	})
}

/// Starts a commit, dropping the layouts measured before the last one that
/// no widget took. A commit that lands before GTK draws the last one keeps
/// that one's layouts for its widgets.
pub(crate) fn forget_old_layouts() {
	SHAPED.with_borrow_mut(|shaped| {
		shaped.commit = shaped.commit.wrapping_add(1);

		if shaped.count == 0 {
			return;
		}

		let commit = shaped.commit;
		let mut count = 0;
		shaped.layouts.retain(|_, layouts| {
			layouts.retain(|measured| commit.wrapping_sub(measured.commit) <= 1);
			count += layouts.len();
			!layouts.is_empty()
		});
		shaped.count = count;
	});
}

/// Whether a text widget `width` pixels wide can draw `layout` without
/// laying it out again.
///
/// The layout must break its text into the lines a layout that wide would.
/// Lines break greedily, so they do when the layout wraps no narrower than
/// `width` and no line is wider than it. Then a layout aligned left puts its
/// lines in the same place at any width, and the widget works out where a
/// single centered or right-aligned line goes; a paragraph aligned so is
/// laid out again at `width`.
pub(crate) fn fits(layout: &pango::Layout, width: i32) -> bool {
	let width = width.saturating_mul(pango::SCALE);
	let wrap = layout.width();

	wrap == width
		|| (wrap < 0 || wrap > width)
			&& layout.size().0 <= width
			&& (layout.alignment() == pango::Alignment::Left || layout.line_count() == 1)
}

/// Whether `text` probably fits in `width` pixels on one line, judged by
/// its length: half an em a character is about the average Latin advance.
fn looks_short(text: &str, font_size: f32, width: f32) -> bool {
	text.chars().count() as f32 * font_size * 0.5 <= width
}

/// Whether the unwrapped `layout` breaks its text into the lines a layout
/// `wrap` Pango units wide would, and places them the same way.
fn fits_unwrapped(layout: &pango::Layout, wrap: i32) -> bool {
	layout.size().0 <= wrap
		&& (layout.alignment() == pango::Alignment::Left || layout.line_count() == 1)
}

/// The declared face `style` names, or the system Sans one, optionally in the
/// italic slant so measurement and drawing agree when a node sets `italic`.
pub(crate) fn font_with_italic(style: TextStyle, italic: bool) -> pango::FontDescription {
	let mut font = style
		.face
		.and_then(crate::fonts::declared)
		.unwrap_or_else(|| system_font(style.font_weight, italic));
	font.set_absolute_size(f64::from(style.font_size) * f64::from(pango::SCALE));

	font
}

fn system_font(font_weight: FontWeight, italic: bool) -> pango::FontDescription {
	let mut font = pango::FontDescription::new();
	font.set_family("Sans");
	font.set_weight(weight(font_weight));
	font.set_style(if italic {
		pango::Style::Italic
	} else {
		pango::Style::Normal
	});

	font
}

/// Pango's weight for each CSS weight; Pango numbers them the same way.
pub(crate) const fn weight(weight: FontWeight) -> pango::Weight {
	match weight {
		FontWeight::Thin => pango::Weight::Thin,
		FontWeight::ExtraLight => pango::Weight::Ultralight,
		FontWeight::Light => pango::Weight::Light,
		FontWeight::Regular => pango::Weight::Normal,
		FontWeight::Medium => pango::Weight::Medium,
		FontWeight::Semibold => pango::Weight::Semibold,
		FontWeight::Bold => pango::Weight::Bold,
		FontWeight::ExtraBold => pango::Weight::Ultrabold,
		FontWeight::Black => pango::Weight::Heavy,
	}
}

impl TextMeasurer for GtkTextMeasurer {
	fn measure(&self, text: &str, style: TextStyle, available: Size<AvailableSpace>) -> Size<f32> {
		let rtl = style.direction == leptoskit_yoga::Direction::Rtl;
		let shaping = self.gtk_thread == Some(std::thread::current().id());
		let layout = pango::Layout::new(&self.context(rtl, shaping));
		let font = font_with_italic(style, style.italic);
		layout.set_auto_dir(false);
		layout.set_font_description(Some(&font));
		layout.set_alignment(crate::text::alignment(style.text_align, rtl));

		layout.set_text(if text.is_empty() { " " } else { text });
		layout.set_wrap(pango::WrapMode::WordChar);

		match available.width {
			AvailableSpace::Definite(width) => {
				let wrap = (width.max(0.0) * pango::SCALE as f32) as i32;

				// Pango shapes every run twice when it wraps a line, once to
				// find the breaks and once to place it, so text that looks
				// short enough for one line is laid out unwrapped first. Its
				// lines are the ones a layout `width` wide makes when it fits.
				if !looks_short(text, style.font_size, width) || !fits_unwrapped(&layout, wrap) {
					layout.set_width(wrap);
				}
			}
			AvailableSpace::MinContent => {
				let width = text
					.split_whitespace()
					.map(|word| {
						layout.set_text(word);
						layout.pixel_size().0
					})
					.max()
					.unwrap_or(0);
				layout.set_text(if text.is_empty() { " " } else { text });
				layout.set_width(width * pango::SCALE);
			}
			AvailableSpace::MaxContent => {}
		}

		let (width, height) = layout.pixel_size();
		let size = Size::new(
			if text.is_empty() { 0.0 } else { width as f32 },
			height as f32,
		);

		// GTK's CSS `line-height` sets every line of the label to the line
		// height, so the label is that many lines tall.
		if style.line_height.is_some() {
			layout.set_text(" ");
			layout.set_width(-1);
			return style.fit_line_height(size, layout.pixel_size().1 as f32);
		}

		if shaping && !text.is_empty() {
			SHAPED.with_borrow_mut(|shaped| {
				if shaped.count < SHAPED_LIMIT {
					let commit = shaped.commit;
					shaped
						.layouts
						.entry(text.to_owned())
						.or_default()
						.push(Measured {
							font,
							layout,
							commit,
						});
					shaped.count += 1;
				}
			});
		}

		size
	}
}

#[cfg(test)]
mod font_tests;
