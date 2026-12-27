//! The drop-down list of a `Select`.
//!
//! GTK's own list is made of strings, all of which can be chosen. This one also
//! has lines that cannot: the headings of groups, options that are off, and the
//! placeholder that shows while the app has no value.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk::gio;
use gtk::glib::BoxedAnyObject;
use gtk::prelude::*;
use leptoskit_native::NativeProps;
use leptoskit_native::SelectRow;

/// The check marks of the lines on screen, by their position.
type Marks = Rc<RefCell<HashMap<u32, gtk::Image>>>;

/// A drop-down without lines, which [`configure`] fills.
pub(crate) fn new() -> gtk::DropDown {
	crate::theme::load();
	let rows = gio::ListStore::new::<BoxedAnyObject>();
	let select = gtk::DropDown::new(Some(rows), gtk::Expression::NONE);
	select.add_css_class(crate::theme::SELECT);
	select.set_factory(Some(&shown_line(&select)));
	select.set_list_factory(Some(&list_lines(&select)));
	select
}

/// Whether `focused` is in the open list of a drop-down, whose keys are the
/// list's own.
pub(crate) fn in_open_list(focused: &gtk::Widget) -> bool {
	focused
		.ancestor(gtk::Popover::static_type())
		.is_some_and(|list| {
			list.parent()
				.is_some_and(|parent| parent.is::<gtk::DropDown>())
		})
}

/// Shows the app's options and the one it has chosen.
pub(crate) fn configure(select: &gtk::DropDown, props: &NativeProps) {
	let (rows, chosen) = props.select_rows();
	let Some(model) = select.model().and_downcast::<gio::ListStore>() else {
		return;
	};
	let unchanged = model.n_items() as usize == rows.len()
		&& (0..).zip(&rows).all(|(position, new)| {
			row_at(&model, position).is_some_and(|old| *old.borrow::<SelectRow>() == *new)
		});

	if !unchanged {
		let rows: Vec<_> = rows.into_iter().map(BoxedAnyObject::new).collect();
		model.splice(0, model.n_items(), &rows);
	}

	let chosen = u32::try_from(chosen).unwrap_or(gtk::INVALID_LIST_POSITION);

	if select.selected() != chosen {
		select.set_selected(chosen);
	}

	if let Some(button) = select.first_child() {
		direct(&button, select.direction());
	}
}

/// What the drop-down shows, which a screen reader says after its name.
pub(crate) fn shown(select: &gtk::DropDown) -> String {
	select
		.selected_item()
		.and_downcast::<BoxedAnyObject>()
		.map(|row| row.borrow::<SelectRow>().label().to_owned())
		.unwrap_or_default()
}

/// The value of the option a person has just chosen.
pub(crate) fn proposed(select: &gtk::DropDown) -> Option<String> {
	select
		.selected_item()
		.and_downcast::<BoxedAnyObject>()
		.and_then(|row| row.borrow::<SelectRow>().proposes().map(str::to_owned))
}

fn row_at(model: &gio::ListStore, position: u32) -> Option<BoxedAnyObject> {
	model.item(position).and_downcast()
}

/// The chosen line on the button, which gives way when the button is narrow.
fn shown_line(select: &gtk::DropDown) -> gtk::SignalListItemFactory {
	let factory = gtk::SignalListItemFactory::new();
	let select = select.downgrade();
	factory.connect_setup(|_, item| {
		let label = gtk::Label::new(None);
		label.set_xalign(0.0);
		label.set_ellipsize(gtk::pango::EllipsizeMode::End);
		item.set_child(Some(&label));
	});
	factory.connect_bind(move |_, item| {
		if let (Some(label), Some(row)) = (
			item.child().and_downcast::<gtk::Label>(),
			item.item().and_downcast::<BoxedAnyObject>(),
		) {
			let row = row.borrow::<SelectRow>();
			label.set_label(row.label());

			if matches!(*row, SelectRow::Placeholder(_)) {
				label.add_css_class("dim-label");
			} else {
				label.remove_css_class("dim-label");
			}

			if let Some(select) = select.upgrade() {
				label.set_direction(select.direction());
			}
		}
	});
	factory
}

/// The lines of the open list, with a mark at the chosen one.
fn list_lines(select: &gtk::DropDown) -> gtk::SignalListItemFactory {
	let marks = Marks::default();
	let factory = gtk::SignalListItemFactory::new();
	factory.connect_setup(|_, item| {
		let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
		let label = gtk::Label::new(None);
		label.set_xalign(0.0);
		label.set_hexpand(true);
		line.append(&label);
		line.append(&gtk::Image::from_icon_name("object-select-symbolic"));
		item.set_child(Some(&line));
	});

	let bound = Rc::clone(&marks);
	let weak = select.downgrade();
	factory.connect_bind(move |_, item| {
		let (Some(select), Some(line), Some(row)) = (
			weak.upgrade(),
			item.child(),
			item.item().and_downcast::<BoxedAnyObject>(),
		) else {
			return;
		};
		let row = row.borrow::<SelectRow>();
		let can_choose = row.proposes().is_some();
		item.set_activatable(can_choose);
		item.set_selectable(can_choose);
		direct(&line, select.direction());

		if let Some(label) = line.first_child().and_downcast::<gtk::Label>() {
			label.set_label(row.label());
			label.set_sensitive(can_choose || matches!(*row, SelectRow::Heading(_)));
			let bold = gtk::pango::AttrList::new();

			if matches!(*row, SelectRow::Heading(_)) {
				bold.insert(gtk::pango::AttrInt::new_weight(gtk::pango::Weight::Bold));
			}

			label.set_attributes(Some(&bold));
		}

		if let Some(mark) = line.last_child().and_downcast::<gtk::Image>() {
			mark.set_opacity(marked(select.selected() == item.position()));
			bound.borrow_mut().insert(item.position(), mark);
		}
	});

	let unbound = Rc::clone(&marks);
	factory.connect_unbind(move |_, item| {
		unbound.borrow_mut().remove(&item.position());
	});
	select.connect_selected_notify(move |select| {
		for (position, mark) in marks.borrow().iter() {
			mark.set_opacity(marked(select.selected() == *position));
		}
	});
	factory
}

/// A mark that is not shown keeps its place, so every label starts and ends at
/// the same line.
const fn marked(chosen: bool) -> f64 {
	if chosen { 1.0 } else { 0.0 }
}

/// GTK's widgets do not take over the text direction of the one around them.
fn direct(widget: &gtk::Widget, direction: gtk::TextDirection) {
	widget.set_direction(direction);
	let mut child = widget.first_child();

	while let Some(inside) = child {
		direct(&inside, direction);
		child = inside.next_sibling();
	}
}
