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

use std::cell::Cell;
use std::cell::RefCell;

use gtk::glib;
use gtk::graphene;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use leptoskit_native::TextAlign;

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
}

mod imp {
	use super::*;

	#[derive(Default)]
	pub struct Text {
		pub(super) content: RefCell<Option<TextContent>>,
		/// Laid out on first draw and kept until the content changes.
		pub(super) layout: RefCell<Option<pango::Layout>>,
		/// The direction the layout was made for.
		pub(super) rtl: Cell<bool>,
	}

	#[glib::object_subclass]
	impl ObjectSubclass for Text {
		type ParentType = gtk::Widget;
		type Type = super::Text;

		const NAME: &'static str = "LeptoskitText";

		fn class_init(klass: &mut Self::Class) {
			// The theme's label rules, such as a disabled label's color,
			// apply as they did to `GtkLabel`.
			klass.set_css_name("label");
			klass.set_accessible_role(gtk::AccessibleRole::Label);
		}
	}

	impl ObjectImpl for Text {}

	impl WidgetImpl for Text {
		fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
			(0, 0, -1, -1)
		}

		fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
			// Setting a new width shapes the text again, so a layout keeps
			// its width while its lines stay the same.
			if let Some(layout) = self.layout.borrow().as_ref()
				&& !crate::measure::fits(layout, width)
			{
				layout.set_width(width * pango::SCALE);
			}
		}

		fn direction_changed(&self, previous: gtk::TextDirection) {
			self.parent_direction_changed(previous);
			self.layout.take();
			self.obj().queue_draw();
		}

		fn snapshot(&self, snapshot: &gtk::Snapshot) {
			let Some(layout) = self.layout() else {
				return;
			};
			let obj = self.obj();
			let (align, color) = self
				.content
				.borrow()
				.as_ref()
				.map_or((TextAlign::Start, None), |content| {
					(content.align, content.color)
				});
			let mut xalign = match align {
				TextAlign::Start => 0.0,
				TextAlign::Center => 0.5,
				TextAlign::End => 1.0,
			};

			if self.rtl.get() {
				xalign = 1.0 - xalign;
			}

			let x = origin(&layout, obj.width(), xalign);
			#[allow(deprecated)]
			let color = color.unwrap_or_else(|| obj.style_context().color());

			snapshot.save();
			snapshot.translate(&graphene::Point::new(x, 0.0));
			snapshot.append_layout(&layout, &color);
			snapshot.restore();
		}
	}

	impl Text {
		/// The layout for the current content and width, made when first
		/// needed.
		fn layout(&self) -> Option<pango::Layout> {
			if let Some(layout) = self.layout.borrow().as_ref() {
				return Some(layout.clone());
			}

			let content = self.content.borrow();
			let content = content
				.as_ref()
				.filter(|content| !content.text.is_empty())?;
			let obj = self.obj();
			let rtl = obj.direction() == gtk::TextDirection::Rtl;
			let alignment = alignment(content.align, rtl);
			// The measurer keeps no layout for text with a line height,
			// which it measures a line at a time.
			let measured = content
				.line_height
				.is_none()
				.then(|| {
					crate::measure::take_measured(&content.text, &content.font, rtl, obj.width())
				})
				.flatten();
			let layout = measured.unwrap_or_else(|| {
				let layout = obj.create_pango_layout(Some(&content.text));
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
				layout.set_width(obj.width() * pango::SCALE);
				layout
			});

			if layout.alignment() != alignment {
				layout.set_alignment(alignment);
			}

			if !crate::measure::fits(&layout, obj.width()) {
				layout.set_width(obj.width() * pango::SCALE);
			}

			self.rtl.set(rtl);
			self.layout.replace(Some(layout.clone()));
			Some(layout)
		}
	}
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
	/// A run of text that Yoga sizes and GTK only draws.
	pub struct Text(ObjectSubclass<imp::Text>)
		@extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Text {
	pub(crate) fn new() -> Self {
		glib::Object::new()
	}

	/// Shows `content`, laying the text out again only when it changed.
	pub(crate) fn set_content(&self, content: TextContent) {
		let imp = self.imp();

		if imp.content.borrow().as_ref() == Some(&content) {
			return;
		}

		imp.content.replace(Some(content));
		imp.layout.take();
		self.queue_draw();
	}
}

impl Default for Text {
	fn default() -> Self {
		Self::new()
	}
}
