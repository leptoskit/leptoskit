//! What this backend changes in the theme for every widget of one kind.

use std::cell::RefCell;

use gtk::gdk;

/// The class every overlay's window carries, so the theme's own panel,
/// shadow and padding leave the application's drawing alone.
pub(crate) const OVERLAY: &str = "leptoskit-overlay";
/// The class every text field carries. The theme gives selected text a color
/// that suits the theme's own field, which cannot be read on an application's
/// dark one, so selected text keeps the field's color.
pub(crate) const FIELD: &str = "leptoskit-field";

/// The class every drop-down carries. The theme gives space only to the lines
/// of its list that can be chosen, so the others would not line up with them.
pub(crate) const SELECT: &str = "leptoskit-select";

const CSS: &str = "window.leptoskit-overlay, popover.leptoskit-overlay, popover.leptoskit-overlay \
                   > contents { background: none; box-shadow: none; border: none; padding: 0; \
                   margin: 0; border-radius: 0; min-width: 0; min-height: 0; } \
                   entry.leptoskit-field > text > selection { color: inherit; } \
                   dropdown.leptoskit-select > popover listview > row { min-height: 20px; margin: \
                   0; padding: 6px 8px; } dropdown.leptoskit-select > popover listview > \
                   row:selected label { color: inherit; opacity: 1; }";

thread_local! {
	static STYLED: RefCell<Vec<gdk::Display>> = const { RefCell::new(Vec::new()) };
}

/// Loads the stylesheet once for the display a widget is about to show on.
pub(crate) fn load() {
	let Some(display) = gdk::Display::default() else {
		return;
	};

	STYLED.with_borrow_mut(|styled| {
		if styled.contains(&display) {
			return;
		}

		let provider = gtk::CssProvider::new();
		provider.load_from_data(CSS);
		gtk::style_context_add_provider_for_display(
			&display,
			&provider,
			gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
		);
		styled.push(display);
	});
}
