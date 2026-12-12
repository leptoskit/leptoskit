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
        .class("rounded-xl border border-teal-200 bg-teal-50 px-4 sm:px-8 hover:bg-teal-100 dark:border-teal-800 dark:bg-teal-950 dark:hover:bg-teal-900")
        .child(
            View()
                .class("flex-row items-center gap-3 py-8 sm:py-12")
                .child(
                    View()
                        .class("flex-1 gap-2")
                        .child(Text("Note 1").class("font-serif text-3xl sm:text-5xl leading-tight"))
                        .child(Text("Started this morning").class("text-sm sm:text-lg text-teal-800 dark:text-teal-200")),
                )
                .child(notebook()),
        )
        .child(
            View()
                .class("min-h-12 flex-row items-center justify-between border-t border-teal-200 py-4 font-semibold dark:border-teal-800")
                .child(Text("Continue note 1"))
                .child(Text("›").aria_hidden(true).class("text-xl")),
        );
	let compose = navigation
		.link(Compose { reply_to: None }, "Write a note")
		.class(crate::routes::layout::ACTION)
		.child(Text("Write a note"));
	View()
		.class(crate::routes::layout::PAGE)
		.child(
			View()
				.class("flex-row items-center justify-between gap-2 sm:pt-6")
				.child(Heading(1, "Today").class(crate::routes::layout::TITLE))
				.child(compose),
		)
		.child(latest)
}

// A cloth cover, ruled label, elastic strap and paper edge.
fn notebook() -> Element {
	View()
        .aria_hidden(true)
        .class("w-20 sm:w-32 rounded-lg bg-teal-950 pb-1")
        .child(
            View()
                .class("h-24 sm:h-40 flex-row items-start rounded-lg border-l-8 border-teal-900 bg-teal-700 pl-2 pr-2 sm:px-4 gap-2 sm:gap-4")
                .child(
                    View()
                        .class("flex-1 mt-5 sm:mt-8 gap-1 rounded-sm bg-amber-50 p-2 sm:p-3")
                        .child(View().class("h-px bg-teal-700"))
                        .child(View().class("h-px bg-teal-700")),
                )
                .child(View().class("w-1 sm:w-2 self-stretch bg-amber-400")),
        )
        .child(View().class("h-1 sm:h-2 ml-2 mr-1 rounded-full bg-amber-50"))
}
