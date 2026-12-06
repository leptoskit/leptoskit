//! `/<org>/<project>`: the project's overview and its environments.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// A project, by its organisation's slug and its own.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct OrgProject {
	/// The organisation's slug.
	pub org: String,
	/// The project's slug.
	pub project: String,
}

/// The project's overview.
#[component]
pub fn Page(route: &OrgProject, navigation: &Navigation) -> Element {
	crate::screens::project::page(route, navigation)
}
