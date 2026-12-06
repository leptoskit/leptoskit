//! `/<org>/<project>/<env>/organizations/<organization>`: one of the app's
//! organizations.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// One organization of an environment's app, by the Cloud organisation's
/// slug, the project's, the environment's name, and the app
/// organization's ID.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct EnvOrganization {
	/// The Cloud organisation's slug.
	pub org: String,
	/// The project's slug.
	pub project: String,
	/// The environment's name.
	pub env: String,
	/// The app organization's ID.
	pub organization: String,
}

/// The organization.
#[component]
pub fn Page(route: &EnvOrganization, navigation: &Navigation) -> Element {
	crate::screens::users::organization(route, navigation)
}
