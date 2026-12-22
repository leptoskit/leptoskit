//! Tooltips, hovering, and secondary clicks on one widget.
//!
//! Every controller GTK adds costs a listener per crossing, so a widget gets
//! one only while its props ask for it.

use std::rc::Rc;

use gtk::gdk;
use gtk::graphene;
use gtk::prelude::*;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeProps;

/// Delivers a widget's own pointer events.
pub type Emit = Rc<dyn Fn(NativeEvent)>;

/// The pointer controllers a widget has now.
#[derive(Default)]
pub struct Pointer {
	hover: Option<gtk::EventControllerMotion>,
	menu: Option<gtk::GestureClick>,
}

/// Whether a widget with these props needs anything from this module, and so
/// cannot give its frame to another node when it goes.
pub fn tracks(props: &NativeProps) -> bool {
	props.tooltip.is_some() || props.tracks_hover.is_some() || props.tracks_context_menu.is_some()
}

impl Pointer {
	/// Matches the tooltip and controllers of `widget` to `props`.
	///
	/// `widget` is the outer frame, so a control's padding answers the
	/// pointer as the rest of it does.
	pub fn sync(&mut self, widget: &gtk::Widget, props: &NativeProps, emit: &Emit) {
		if widget.tooltip_text().as_deref() != props.tooltip.as_deref() {
			widget.set_tooltip_text(props.tooltip.as_deref());
		}

		match (&self.hover, props.tracks_hover.is_some()) {
			(None, true) => {
				let hover = gtk::EventControllerMotion::new();
				let entered = Rc::clone(emit);
				hover.connect_enter(move |_, _, _| entered(NativeEvent::Hover { entered: true }));
				let left = Rc::clone(emit);
				hover.connect_leave(move |_| left(NativeEvent::Hover { entered: false }));
				widget.add_controller(hover.clone());
				self.hover = Some(hover);
			}
			(Some(hover), false) => {
				widget.remove_controller(hover);
				self.hover = None;
			}
			_ => {}
		}

		match (&self.menu, props.tracks_context_menu == Some(true)) {
			(None, true) => {
				let menu = gtk::GestureClick::new();
				menu.set_button(gdk::BUTTON_SECONDARY);
				let emit = Rc::clone(emit);
				menu.connect_pressed(move |menu, _, x, y| {
					let Some((x, y)) = in_window(menu.widget().as_ref(), x, y) else {
						return;
					};
					// The innermost widget with a menu shows it, so one
					// around it does not open its own as well.
					menu.set_state(gtk::EventSequenceState::Claimed);
					emit(NativeEvent::ContextMenu { x, y });
				});
				widget.add_controller(menu.clone());
				self.menu = Some(menu);
			}
			(Some(menu), false) => {
				widget.remove_controller(menu);
				self.menu = None;
			}
			_ => {}
		}
	}
}

/// A point in `widget` as the surface counts it: from the top left corner of
/// the content of its window.
fn in_window(widget: Option<&gtk::Widget>, x: f64, y: f64) -> Option<(f32, f32)> {
	let widget = widget?;
	let window = widget.root().and_downcast::<gtk::Window>()?;
	let content = window.child()?;
	let point = widget.compute_point(&content, &graphene::Point::new(x as f32, y as f32))?;
	Some((point.x(), point.y()))
}
