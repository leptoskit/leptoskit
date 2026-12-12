//! `/sign-in`. The `(auth)` group adds nothing to the URL.

use leptoskit::prelude::*;

/// The sign-in form.
#[component]
pub fn Page() -> Element {
	Button("Sign in")
		.class(crate::routes::layout::ACTION)
		.class("m-4 sm:m-8 sm:self-start")
}
