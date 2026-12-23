//! `/<org>/<project>/settings`: who works on the project, and moving it to
//! another organisation.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// A project's settings, by its organisation's slug and its own.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct OrgProjectSettings {
	/// The organisation's slug.
	pub org: String,
	/// The project's slug.
	pub project: String,
}

/// The project's settings.
#[component]
pub fn Page(route: &OrgProjectSettings, navigation: &Navigation) -> Element {
	crate::screens::project_settings::page(route, navigation)
}
