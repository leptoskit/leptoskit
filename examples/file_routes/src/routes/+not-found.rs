//! Any URL no other route matches.

use leptoskit::prelude::*;

/// Says the page doesn't exist.
#[component]
pub fn Page() -> Element {
	Text("This page doesn't exist.").class("p-6 text-lg")
}
