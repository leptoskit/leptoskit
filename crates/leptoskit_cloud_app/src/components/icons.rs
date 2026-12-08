//! Icon buttons: a glyph in a 44-pixel target with its focus ring, named for
//! assistive technology by what it does. The glyphs are line icons drawn the
//! way `mark.rs` draws the rail's, in the current text colour, so they follow
//! the appearance.

use leptoskit::native::Role;
use leptoskit::prelude::*;

use super::focus_ring;
use super::icon;
use crate::style;

/// Remove: a bin with a lid.
pub const ICON_BIN: &str = "M4 7h16|M9 7V4h6v3|M6 7l1 13h10l1-13|M10 11v6|M14 11v6";
/// Rename: a pencil.
pub const ICON_PENCIL: &str = "M4 20h4L19 9l-4-4L4 16z|M13 7l4 4";

/// An icon button's colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconTone {
	/// The secondary ink, as a quiet button's text.
	Ink,
	/// The bad colour, for an action that takes something away.
	Danger,
}

/// A button showing only `glyph`, announced as `label`, such as
/// `Remove Work laptop`. It keeps the 44-pixel target and the focus ring
/// (`focus_ring`) under `id`; `focus` moves keyboard focus to it once when
/// given.
pub fn icon_button(
	focus_signal: RwSignal<Option<String>>,
	id: &str,
	label: &str,
	glyph: &str,
	tone: IconTone,
	focus: Option<FocusRequest>,
	action: impl Fn() + Send + Sync + 'static,
) -> Element {
	let mut button = Pressable(label)
		.role(Role::Button)
		.class(style::TARGET)
		.class("rounded-lg cursor-pointer hover:bg-[var(--cloud-sunken)] active:bg-[var(--cloud-sunken)]")
		.class(match tone {
			IconTone::Ink => "text-[var(--cloud-ink-2)]",
			IconTone::Danger => "text-[var(--cloud-bad)]",
		})
		.test_id(id)
		.on_press(action)
		.child(icon(glyph));

	if let Some(request) = focus {
		button = button.focus_on(request);
	}

	focus_ring(focus_signal, id, button)
}

#[cfg(test)]
mod tests {
	use leptoskit::native::PathData;

	use super::ICON_BIN;
	use super::ICON_PENCIL;

	#[test]
	fn every_glyph_parses() {
		for glyph in [ICON_BIN, ICON_PENCIL] {
			for part in glyph.split('|') {
				assert!(PathData::parse(part).is_ok(), "{part}");
			}
		}
	}
}
