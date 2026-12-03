//! The frame around every screen: the page colors, opencode's keyboard
//! shortcuts, and the command palette over the screen when it is open.

use leptoskit::prelude::*;
use leptoskit_native::KeyPress;

use crate::Action;
use crate::Store;
use crate::routes::Home;
use crate::routes::Navigation;
use crate::ui::palette;

/// Wraps the current screen. Keys reach this view before the focused field,
/// so ctrl+p opens the palette even while the prompt is focused.
#[component]
pub fn Layout(children: Children, navigation: &Navigation) -> Element {
	let store = Store::current();
	let open = store.palette().get();
	let keys = {
		let store = store.clone();
		let navigation = navigation.clone();
		move |key: &KeyPress| shortcut(&store, &navigation, key)
	};

	let palette = open.map(|open| {
		palette::PaletteView::builder()
			.palette(&open)
			.rows(store.size().get().1)
			.store(&store)
			.build()
	});

	View()
		.class("w-full h-full bg-[#0a0a0a] text-[#eeeeee]")
		.on_key(keys)
		.children(children)
		.children(Fragment::new().with(palette))
}

/// What a key does before the focused field sees it: ctrl+p toggles the
/// palette, shift+tab switches agents, and while the palette is open the
/// arrows, enter, and escape drive it.
fn shortcut(store: &Store, navigation: &Navigation, key: &KeyPress) -> EventOutcome {
	let open = store.palette().get().is_some();
	let action = if key.is("p", true, false, false) {
		Action::TogglePalette
	} else if open && key.is("Escape", false, false, false) {
		Action::Dismiss
	} else if open && key.is("ArrowUp", false, false, false) {
		Action::MoveSelection(-1)
	} else if open && key.is("ArrowDown", false, false, false) {
		Action::MoveSelection(1)
	} else if open && key.is("Enter", false, false, false) {
		let command = store
			.palette()
			.get()
			.as_ref()
			.and_then(palette::selected_command);
		store.apply(Action::Dismiss);

		if command.is_some_and(|command| command.title == "New session") {
			store.apply(Action::NewSession);
			navigation.navigate(Home);
		}

		return EventOutcome::Handled;
	} else if !open && key.is("Tab", false, false, true) {
		Action::CycleAgent
	} else {
		return EventOutcome::Unhandled;
	};

	store.apply(action);
	EventOutcome::Handled
}
