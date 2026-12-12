//! Any URL no other route matches.

use leptoskit::prelude::*;

/// Says the page doesn't exist.
#[component]
pub fn Page() -> Element {
	Heading(1, "This page doesn't exist.").class("p-4 sm:p-8 text-xl font-semibold")
}
