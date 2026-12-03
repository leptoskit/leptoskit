//! `/photos/:photo`: one photo, presented as a modal by the root stack
//! navigator.

use leptoskit::prelude::*;
use leptoskit_router::Route;

/// A photo's id.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Photo {
	pub photo: u64,
}

/// The photo, full screen.
#[component]
pub fn Page(route: &Photo) -> Element {
	Text(format!("Photo {}", route.photo)).class("p-6")
}
