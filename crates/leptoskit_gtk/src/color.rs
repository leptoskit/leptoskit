//! The colour of a `ColorPicker`, as GTK keeps it and as the app writes it.

use gtk::gdk::RGBA;
use gtk::prelude::*;
use leptoskit_native::NativeProps;

/// Shows the app's color, or black without one, as a browser does. The dialog
/// it opens has the app's name for it as its title.
pub(crate) fn configure(color: &gtk::ColorButton, props: &NativeProps) {
	let value = props.value.as_deref().unwrap_or_default();

	if !hex(color).eq_ignore_ascii_case(value) {
		color.set_rgba(&RGBA::parse(value).unwrap_or(RGBA::BLACK));
	}

	if let Some(label) = props.accessibility_label.as_deref() {
		color.set_title(label);
	}
}

/// The color it shows, as `#rrggbb`.
pub(crate) fn hex(color: &gtk::ColorButton) -> String {
	let color = color.rgba();
	let [red, green, blue] =
		[color.red(), color.green(), color.blue()].map(|part| (part * 255.0).round() as u8);

	format!("#{red:02x}{green:02x}{blue:02x}")
}
