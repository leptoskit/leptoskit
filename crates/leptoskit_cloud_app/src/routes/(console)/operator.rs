//! `/operator`: cloud invites, the waitlist and plan grants, for the people
//! who run the cloud. Anyone else gets the not-found page.

use leptoskit::prelude::*;

use crate::routes::Navigation;

/// The operator screen.
#[component]
pub fn Page(navigation: &Navigation) -> Element {
	crate::screens::operator::page(navigation)
}
