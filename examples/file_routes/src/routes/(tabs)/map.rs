//! `/map?near=`: notes on a map.

use leptoskit::prelude::*;
use leptoskit_router::Route;

/// `near` matches no segment, so it comes from the query string.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Map {
	pub near: Option<String>,
}

/// The second tab.
#[component]
pub fn Page() -> Element {
	View()
		.class(crate::routes::layout::PAGE)
		.child(Heading(1, "Map").class(crate::routes::layout::TITLE))
		.child(Text("No locations to display.").class("text-slate-600 dark:text-slate-300"))
}
