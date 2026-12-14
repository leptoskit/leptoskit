//! `/notes`: every note.

use leptoskit::prelude::*;

use crate::routes::Navigation;
use crate::routes::Note;

/// The third tab's first screen: a link to each note.
#[component]
pub fn Page(navigation: &Navigation) -> Element {
	let notes = [1, 2, 3].map(|note| {
		navigation
			.link(
				Note {
					note,
					highlight: None,
				},
				format!("Open note {note}"),
			)
			.class(crate::routes::layout::ROW)
			.child(Text(format!("Note {note}")))
			.child(Text("›").aria_hidden(true).class("text-xl"))
	});
	View()
		.class(crate::routes::layout::PAGE)
		.child(Heading(1, "Notes").class(crate::routes::layout::TITLE))
		.child(
			View()
				.class("gap-3 sm:grid sm:grid-cols-3")
				.children(notes.into_iter().collect::<Fragment>()),
		)
}
