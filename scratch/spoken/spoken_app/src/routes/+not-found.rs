//! Unmatched URLs.

use leptoskit::prelude::Element;
use leptoskit::prelude::Heading;
use leptoskit::prelude::Text;
use leptoskit::prelude::View;
use leptoskit::prelude::component;

/// Anything the router does not match.
#[component]
pub fn Page() -> Element {
	View()
		.class("min-h-full items-center justify-center gap-2 p-6")
		.child(Heading(1, "Not found").class("text-2xl font-semibold text-white"))
		.child(Text("That screen is not in this app.").class("text-base text-slate-300"))
}
