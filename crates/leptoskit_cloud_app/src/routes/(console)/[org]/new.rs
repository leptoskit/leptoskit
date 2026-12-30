//! `/<org>/new`: a new project, from the terminal or empty.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// A new project in an organisation, by the organisation's slug.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct OrgNew {
	/// The organisation's slug.
	pub org: String,
}

/// The new project page.
#[component]
pub fn Page(route: &OrgNew, navigation: &Navigation) -> Element {
	crate::screens::new_project::page(route, navigation)
}
