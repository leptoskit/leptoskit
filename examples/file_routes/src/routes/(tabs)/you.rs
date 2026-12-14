//! `/you`: the account tab, written as a builder component.

use leptoskit::prelude::*;

use crate::routes::Navigation;

/// The fourth tab, with a link to settings.
#[component]
pub fn Page(navigation: &Navigation) -> Element {
	let settings = navigation
		.link(crate::routes::Route::Settings, "Open settings")
		.class(crate::routes::layout::ROW)
		.child(Text("Settings"))
		.child(Text("›").aria_hidden(true).class("text-xl"));
	View()
		.class(crate::routes::layout::PAGE)
		.child(Heading(1, "You").class(crate::routes::layout::TITLE))
		.child(settings)
}
