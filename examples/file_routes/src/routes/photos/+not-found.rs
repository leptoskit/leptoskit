//! `/photos` and every URL below it that names no photo, such as
//! `/photos/beach`: a photo's id is a number.

use leptoskit::prelude::*;

/// Says the photo doesn't exist, rather than the whole page.
#[component]
pub fn Page() -> Element {
	Heading(1, "This photo doesn't exist.").class("p-4 sm:p-8 text-xl font-semibold")
}
