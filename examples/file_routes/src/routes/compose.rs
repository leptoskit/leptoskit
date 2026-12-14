//! `/compose`: a new note, presented as a sheet by the root stack navigator.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::NoteId;

/// A reply names the note it answers.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Compose {
	pub reply_to: Option<NoteId>,
}

/// The editor.
#[component]
pub fn Page(navigation: &crate::routes::Navigation) -> Element {
	let draft = leptoskit::reactive::use_context::<crate::Draft>()
		.unwrap_or_default()
		.0;
	let value = draft.get();
	let back = navigation.clone();
	View()
		.class(crate::routes::layout::PAGE)
		.child(Heading(1, "Draft").class(crate::routes::layout::TITLE))
		.child(
			TextInput()
				.value(value)
				.on_change(move |value: &str| draft.set(value.to_owned()))
				.accessibility_label("Note draft")
				.placeholder("Write a note")
				.class(
					"min-w-0 min-h-12 p-3 text-lg rounded-lg border border-slate-400 \
					 focus-visible:border-slate-900 dark:focus-visible:border-white",
				),
		)
		.child(
			Button("Back")
				.class(crate::routes::layout::BACK)
				.on_press(move || {
					back.back();
				}),
		)
}
