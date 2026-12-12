//! A private module beside the routes that use it. It is never a route.

use leptoskit::prelude::*;

use crate::NoteId;

/// A note's summary card.
#[component]
pub fn NoteCard(note: NoteId, highlight: Option<u32>) -> Element {
	let title = match highlight {
		Some(line) => format!("Note {note}, line {line}"),
		None => format!("Note {note}"),
	};

	View()
		.class("border-l-4 border-slate-400 pl-4 py-3")
		.child(Heading(1, title).class(crate::routes::layout::TITLE))
}
