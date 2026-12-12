//! `/notes/:note`: one note.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use super::_note_card::NoteCard;
use crate::NoteId;
use crate::routes::Compose;
use crate::routes::Navigation;

/// The struct is the route: nothing links here without a `NoteId`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Note {
	/// Matches the `[note]` segment, so it comes from the path.
	pub note: NoteId,
	/// Matches no segment, so it is `?highlight=`.
	pub highlight: Option<u32>,
}

/// The note, with a way back and a way to reply.
#[component]
pub fn Page(route: &Note, navigation: &Navigation) -> Element {
	let back = navigation.clone();
	let reply = Compose {
		reply_to: Some(route.note),
	};
	View()
		.class(crate::routes::layout::PAGE)
		.child(
			NoteCard::builder()
				.note(route.note)
				.highlight(route.highlight)
				.build(),
		)
		.child(
			navigation
				.link(reply, "Reply")
				.class(crate::routes::layout::ACTION)
				.class("sm:self-start sm:px-8")
				.child(Text("Reply")),
		)
		.child(
			Button("Back")
				.class(crate::routes::layout::BACK)
				.on_press(move || {
					back.back();
				}),
		)
}
