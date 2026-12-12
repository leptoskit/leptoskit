//! Unmatched URLs.

use leptoskit::prelude::Element;
use leptoskit::prelude::Heading;
use leptoskit::prelude::Text;
use leptoskit::prelude::View;
use leptoskit::prelude::component;

use crate::home::screen;

/// Anything the router does not match.
#[component]
pub fn Page() -> Element {
	screen(
		View()
			.class("gap-2")
			.child(Heading(1, "Not found").class("text-3xl font-bold tracking-tight text-white"))
			.child(
				Text("Return to the home screen to scan a QR code or enter a development address.")
					.class("text-base leading-6 text-slate-300"),
			),
	)
}
