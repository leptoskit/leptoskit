//! A text entry that answers the pointer all over its box.
//!
//! GTK focuses an entry, places its caret, and selects by dragging in the
//! `GtkText` inside it. A press on the entry's own padding does nothing, so
//! here the space around the text belongs to the `GtkText`.

use std::cell::Cell;

use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use leptoskit_yoga::Rect;

mod imp {
	use super::*;

	#[derive(Default)]
	pub struct Field {
		pub(super) insets: Cell<Rect<f32>>,
		/// Pads the text at its sides.
		pub(super) sides: gtk::CssProvider,
	}

	#[glib::object_subclass]
	impl ObjectSubclass for Field {
		type ParentType = gtk::Entry;
		type Type = super::Field;

		const NAME: &'static str = "LeptoskitField";
	}

	impl Field {
		fn text(&self) -> Option<gtk::Text> {
			self.obj().delegate().and_downcast()
		}
	}

	impl ObjectImpl for Field {
		fn constructed(&self) {
			self.parent_constructed();
			self.obj().add_css_class(crate::theme::FIELD);

			if let Some(text) = self.text() {
				text.style_context()
					.add_provider(&self.sides, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
			}
		}
	}

	impl WidgetImpl for Field {
		/// Gives the text the whole height of the field. It draws its line in
		/// the middle, so uneven insets make it reach past the edge that has
		/// the smaller one.
		///
		/// Padding would not do: a drag above or below the text's own height
		/// selects everything before or after the caret.
		fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
			self.parent_size_allocate(width, height, baseline);

			let insets = self.insets.get();
			let shift = insets.top - insets.bottom;

			if shift != 0.0
				&& let Some(text) = self.text()
			{
				let tall = height + shift.abs().ceil() as i32;
				let top = (height as f32 + shift - tall as f32) / 2.0;
				let place = gsk::Transform::new().translate(&graphene::Point::new(0.0, top));
				text.allocate(width, tall, -1, Some(place));
			}
		}

		/// Keeps a text longer than the field, and the marks where it is cut
		/// off, out of the space around it.
		fn snapshot(&self, snapshot: &gtk::Snapshot) {
			let field = self.obj();
			let start = self.text().and_then(|text| {
				let start = text.compute_point(&*field, &graphene::Point::zero())?;
				Some((start.x(), text.width()))
			});
			let Some((left, width)) = start else { return };
			let Rect { top, bottom, .. } = self.insets.get();
			let height = (field.height() as f32 - top - bottom).max(0.0);

			snapshot.push_clip(&graphene::Rect::new(left, top, width as f32, height));
			self.parent_snapshot(snapshot);
			snapshot.pop();
		}
	}

	impl EntryImpl for Field {}
}

glib::wrapper! {
	pub struct Field(ObjectSubclass<imp::Field>)
		@extends gtk::Widget, gtk::Entry,
		@implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::CellEditable,
			gtk::Editable;
}

impl Field {
	pub fn new() -> Self {
		crate::theme::load();
		glib::Object::new()
	}

	/// Sets the space between the field's edges and its text.
	pub fn set_insets(&self, insets: Rect<f32>) {
		let imp = self.imp();

		if imp.insets.replace(insets) == insets {
			return;
		}

		imp.sides.load_from_data(&format!(
			"text {{ padding: 0 {}px 0 {}px; }}",
			insets.right, insets.left
		));
		self.queue_allocate();
	}
}

impl Default for Field {
	fn default() -> Self {
		Self::new()
	}
}
