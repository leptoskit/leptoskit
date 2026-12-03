//! Any address that isn't one of Commonplace's screens.

use leptoskit::prelude::*;

use crate::routes::Library;
use crate::routes::Navigation;
use crate::ui;

#[component]
pub fn Page(navigation: &Navigation) -> Element {
	View()
		.class("gap-3")
		.child(ui::Title::builder().text("Nothing here").build())
		.child(Text("This page doesn't exist, or it moved."))
		.child(
			navigation
				.link(Library, "Back to your library")
				.child(Text("Back to your library").class("text-amber-700")),
		)
}
