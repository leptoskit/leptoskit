//! GTK's keys under the names the application knows them by.

use gtk::gdk;
use leptoskit_native::KeyPress;

/// A GTK key as the application hears it, named the way the web names keys.
/// A modifier on its own has no name, and neither does a dead key.
pub(crate) fn key_press(key: gdk::Key, held: gdk::ModifierType) -> Option<KeyPress> {
	let name = key.name()?;
	let name = match name.trim_start_matches("KP_") {
		"Return" | "Enter" | "ISO_Enter" => "Enter",
		"Escape" => "Escape",
		"Tab" | "ISO_Left_Tab" => "Tab",
		"BackSpace" => "Backspace",
		"Delete" => "Delete",
		"Up" => "ArrowUp",
		"Down" => "ArrowDown",
		"Left" => "ArrowLeft",
		"Right" => "ArrowRight",
		"Home" => "Home",
		"End" => "End",
		"Page_Up" | "Prior" => "PageUp",
		"Page_Down" | "Next" => "PageDown",
		name if name
			.strip_prefix('F')
			.and_then(|number| number.parse().ok())
			.is_some_and(|number: u8| (1..=12).contains(&number)) =>
		{
			name
		}
		name if name.starts_with("dead_") => return None,
		_ => "",
	};
	let key = if name.is_empty() {
		key.to_unicode()
			.filter(|symbol| !symbol.is_control())?
			.to_string()
	} else {
		name.to_owned()
	};

	Some(KeyPress {
		key,
		ctrl: held.contains(gdk::ModifierType::CONTROL_MASK),
		alt: held.contains(gdk::ModifierType::ALT_MASK),
		shift: held.contains(gdk::ModifierType::SHIFT_MASK),
		meta: held.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::META_MASK),
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn keys_have_the_webs_names() {
		let none = gdk::ModifierType::empty();
		let name = |key| key_press(key, none).map(|press| press.key);

		for (key, expected) in [
			(gdk::Key::Return, "Enter"),
			(gdk::Key::KP_Enter, "Enter"),
			(gdk::Key::Escape, "Escape"),
			(gdk::Key::BackSpace, "Backspace"),
			(gdk::Key::KP_Left, "ArrowLeft"),
			(gdk::Key::Page_Down, "PageDown"),
			(gdk::Key::F5, "F5"),
			(gdk::Key::space, " "),
			(gdk::Key::slash, "/"),
			(gdk::Key::eacute, "é"),
			(gdk::Key::KP_7, "7"),
		] {
			assert_eq!(name(key).as_deref(), Some(expected));
		}

		for key in [
			gdk::Key::Shift_L,
			gdk::Key::Control_R,
			gdk::Key::dead_acute,
			gdk::Key::Caps_Lock,
		] {
			assert_eq!(name(key), None);
		}

		assert_eq!(
			key_press(gdk::Key::ISO_Left_Tab, gdk::ModifierType::SHIFT_MASK),
			Some(KeyPress::new("Tab").shift())
		);
		assert_eq!(
			key_press(gdk::Key::k, gdk::ModifierType::CONTROL_MASK),
			Some(KeyPress::new("k").ctrl())
		);
	}
}
