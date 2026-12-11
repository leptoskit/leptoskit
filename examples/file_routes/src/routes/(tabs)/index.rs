//! `/`: today's notes.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Compose;
use crate::routes::Navigation;
use crate::routes::Note;

/// Names the route `Today` instead of `Index`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Today;

/// The first tab: what was written today, with a way back into it and a
/// way to start another.
#[component]
pub fn Page(navigation: &Navigation) -> Element {
	let latest = navigation
		.link(
			Note {
				note: 1,
				highlight: None,
			},
			"Continue note 1",
		)
		.class("p-4")
		.child(Text("Continue note 1"));
	let compose = navigation
		.link(Compose { reply_to: None }, "Write a note")
		.class("p-4")
		.child(Text("Write a note"));
	View()
		.class("gap-2 p-6")
		.child(Text("Today").class("text-3xl font-bold"))
		.child(Text("One note started this morning.").class("text-slate-600 dark:text-slate-400"))
		.child(latest)
		.child(compose)
}
