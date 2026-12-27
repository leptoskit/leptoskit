//! Text drawn from one Pango layout in the frame Yoga gave it.
//!
//! `GtkLabel` measures its own size: for a wrapping label, the minimum
//! width lays the text out at zero width, one shaped line per character,
//! and GTK asks for it before every height-for-width query. Yoga has
//! already measured the text, so this widget asks GTK for no size of its
//! own and draws the layout the measurer shaped, or shapes the text once
//! itself at the width it is allocated. It draws the way `GtkLabel` does:
//! the same layout GTK's Pango context makes, placed with the label's
//! alignment rules, in the CSS color of a `label` node.
//!
//! The widget is the text node's frame too, a [`Frame`] that also draws
//! its background and border, so a text node costs GTK one widget.

use gtk::glib;
use gtk::graphene;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use leptoskit_native::TextAlign;
use leptoskit_yoga::Rect;

use crate::frame::Frame;
use crate::frame::FrameImpl;

/// What a [`Text`] shows and how.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextContent {
	pub text: String,
	pub font: pango::FontDescription,
	/// The height of every line, in pixels, as CSS `line-height` gives it.
	pub line_height: Option<f32>,
	pub align: TextAlign,
	/// The color the text asked for, or `None` for its CSS color, which
	/// the theme gives a `label` node or the text inherits.
	pub color: Option<gtk::gdk::RGBA>,
	/// The space the text keeps from the edges of its widget.
	pub insets: Rect<f32>,
	/// Whether this is the hint of an empty field, in a faded color.
	pub hint: bool,
}

impl TextContent {
	/// The width left for the text in a widget `width` pixels wide. GTK gives
	/// a widget whole pixels, so what is left of one is the text's.
	fn room(&self, width: i32) -> i32 {
		(width as f32 - self.insets.left - self.insets.right)
			.ceil()
			.max(0.0) as i32
	}
}

/// Lays out and draws a [`Text`]'s content. Its frame owns it, so text is
/// one widget: the frame draws the text over its background.
#[derive(Default)]
pub(crate) struct Painter {
	content: Option<TextContent>,
	/// Laid out on first draw and kept until the content changes.
	layout: Option<pango::Layout>,
	/// The direction the layout was made for.
	rtl: bool,
	/// The text of the field this is the hint of. The hint shows while there
	/// is none.
	typed: glib::WeakRef<gtk::TextBuffer>,
}

/// How much of a field's text color its hint keeps.
const HINT_ALPHA: f32 = 0.6;

impl Painter {
	/// Shows `content` as the hint of a field while `typed` is empty. The
	/// field asks its frame to draw again with it, so there is no need to.
	pub(crate) fn set_hint(&mut self, content: TextContent, typed: &gtk::TextBuffer) {
		self.typed.set(Some(typed));
		self.set_content(content);
	}

	/// Shows `content`, returning whether it changed.
	fn set_content(&mut self, content: TextContent) -> bool {
		if self.content.as_ref() == Some(&content) {
			return false;
		}

		self.content = Some(content);
		self.layout = None;
		true
	}

	/// Fits the layout to a new width. Setting a new width shapes the text
	/// again, so a layout keeps its width while its lines stay the same.
	pub(crate) fn allocate(&self, width: i32) {
		if let (Some(layout), Some(content)) = (&self.layout, &self.content) {
			let width = content.room(width);

			if !crate::measure::fits(layout, width) {
				layout.set_width(width * pango::SCALE);
			}
		}
	}

	/// Drops the layout, made for another direction.
	pub(crate) fn forget_layout(&mut self) {
		self.layout = None;
	}

	/// Draws the text the way `GtkLabel` does: placed with the label's
	/// alignment rules, in `widget`'s CSS color unless the text set one.
	pub(crate) fn snapshot(&mut self, widget: &gtk::Widget, snapshot: &gtk::Snapshot) {
		if self
			.typed
			.upgrade()
			.is_some_and(|typed| typed.char_count() > 0)
		{
			return;
		}

		let Some(layout) = self.layout(widget) else {
			return;
		};
		let Some(content) = &self.content else {
			return;
		};
		let mut xalign = match content.align {
			TextAlign::Start => 0.0,
			TextAlign::Center => 0.5,
			TextAlign::End => 1.0,
		};

		if self.rtl {
			xalign = 1.0 - xalign;
		}

		let x = content.insets.left + origin(&layout, content.room(widget.width()), xalign);
		#[allow(deprecated)]
		let color = content
			.color
			.unwrap_or_else(|| widget.style_context().color());
		let alpha = if content.hint { HINT_ALPHA } else { 1.0 };
		let color = color.with_alpha(color.alpha() * alpha);

		snapshot.save();
		snapshot.translate(&graphene::Point::new(x, content.insets.top));
		snapshot.append_layout(&layout, &color);
		snapshot.restore();
	}

	/// The layout for the current content and width, made when first
	/// needed.
	fn layout(&mut self, widget: &gtk::Widget) -> Option<pango::Layout> {
		if let Some(layout) = &self.layout {
			return Some(layout.clone());
		}

		let content = self
			.content
			.as_ref()
			.filter(|content| !content.text.is_empty())?;
		let rtl = widget.direction() == gtk::TextDirection::Rtl;
		let width = content.room(widget.width());
		let alignment = alignment(content.align, rtl);
		// The measurer keeps no layout for text with a line height, which
		// it measures a line at a time.
		let measured = content
			.line_height
			.is_none()
			.then(|| crate::measure::take_measured(&content.text, &content.font, rtl, width))
			.flatten();
		let layout = measured.unwrap_or_else(|| {
			let layout = widget.create_pango_layout(Some(&content.text));
			layout.set_auto_dir(false);

			let attrs = pango::AttrList::new();

			if let Some(line_height) = content.line_height {
				attrs.insert(pango::AttrInt::new_line_height_absolute(
					(f64::from(line_height) * f64::from(pango::SCALE)) as i32,
				));
			}

			attrs.insert(pango::AttrFontDesc::new(&content.font));
			layout.set_attributes(Some(&attrs));
			layout.set_wrap(pango::WrapMode::WordChar);
			layout.set_width(width * pango::SCALE);
			layout
		});

		if layout.alignment() != alignment {
			layout.set_alignment(alignment);
		}

		if !crate::measure::fits(&layout, width) {
			layout.set_width(width * pango::SCALE);
		}

		self.rtl = rtl;
		self.layout = Some(layout.clone());
		Some(layout)
	}
}

mod imp {
	use super::*;

	#[derive(Default)]
	pub struct Text;

	#[glib::object_subclass]
	impl ObjectSubclass for Text {
		type ParentType = Frame;
		type Type = super::Text;

		const NAME: &'static str = "LeptoskitText";

		fn class_init(klass: &mut Self::Class) {
			// The theme's label rules, such as a disabled label's color,
			// apply as they did to `GtkLabel`.
			klass.set_css_name("label");
			klass.set_accessible_role(gtk::AccessibleRole::Label);
			crate::frame::skip_unwatched_notify::<Self>(klass);
		}
	}

	impl ObjectImpl for Text {}

	impl WidgetImpl for Text {}

	impl FrameImpl for Text {}
}

/// Where to draw `layout`, placed in `width` pixels the way `GtkLabel`
/// places its layout, with its lines where a layout `width` pixels wide
/// puts them. A layout kept at another width has the same lines; a line
/// Pango centers or aligns right sits elsewhere in it, so this works out
/// where Pango would put a single line in `width`.
fn origin(layout: &pango::Layout, width: i32, xalign: f32) -> f32 {
	let wrap = width * pango::SCALE;
	let (_, logical) = layout.extents();
	let offset = match layout.alignment() {
		_ if layout.width() == wrap => logical.x(),
		pango::Alignment::Right => wrap - logical.width(),
		// Pango centers to whole pixels when both widths are whole pixels.
		pango::Alignment::Center if (wrap | logical.width()) & (pango::SCALE - 1) == 0 => {
			((wrap - logical.width()) / 2 + pango::SCALE / 2) & !(pango::SCALE - 1)
		}
		pango::Alignment::Center => (wrap - logical.width()) / 2,
		_ => logical.x(),
	};
	// `GtkLabel` places the logical extents rounded out to whole pixels.
	let left = offset.div_euclid(pango::SCALE);
	let right = (offset + logical.width() + pango::SCALE - 1).div_euclid(pango::SCALE);
	let x = (xalign * (width - (right - left)) as f32 - left as f32).floor();

	x + (offset - logical.x()) as f32 / pango::SCALE as f32
}

/// Pango's alignment for text aligned to `align` in `rtl` text.
pub(crate) const fn alignment(align: TextAlign, rtl: bool) -> pango::Alignment {
	match (align, rtl) {
		(TextAlign::Start, false) | (TextAlign::End, true) => pango::Alignment::Left,
		(TextAlign::Start, true) | (TextAlign::End, false) => pango::Alignment::Right,
		(TextAlign::Center, _) => pango::Alignment::Center,
	}
}

glib::wrapper! {
	/// A run of text that Yoga sizes and GTK only draws, in a frame that
	/// draws its background and border.
	pub struct Text(ObjectSubclass<imp::Text>)
		@extends Frame, gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Text {
	pub(crate) fn new() -> Self {
		glib::Object::new()
	}

	/// Shows `content`, laying the text out again only when it changed.
	pub(crate) fn set_content(&self, content: TextContent) {
		if self
			.upcast_ref::<Frame>()
			.paint_text(|painter| painter.set_content(content))
		{
			self.queue_draw();
		}
	}
}

impl Default for Text {
	fn default() -> Self {
		Self::new()
	}
}
