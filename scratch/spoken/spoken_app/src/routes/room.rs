//! `/room`: a screen someone goes to and comes back from.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::components::BUTTON;

/// Names the route `Room`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Room;

/// A bar above the heading, as on many phone screens.
#[component]
pub fn Page(navigation: &crate::routes::Navigation) -> Element {
	let back = navigation.clone();
	let paid = remember(|| false);

	View()
		.class("gap-5 p-5")
		.child(Button("Back").class(BUTTON).on_press(move || {
			back.back();
		}))
		.child(Heading(1, "Room 12").class("text-3xl font-bold"))
		.child(Text("Two beds and a view of the sea."))
		.child(
			Button("Show the bill")
				.class(BUTTON)
				.on_press(move || paid.set(true)),
		)
		.child(if paid.get() {
			Text("Nothing left to pay.")
		} else {
			View()
		})
}
