//! `/<org>/<project>/<env>/organizations`: the app's organizations in one
//! environment.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// An environment's organizations, by its organisation's slug, its
/// project's and its own name.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct EnvOrganizations {
	/// The organisation's slug.
	pub org: String,
	/// The project's slug.
	pub project: String,
	/// The environment's name.
	pub env: String,
}

/// The organizations.
#[component]
pub fn Page(route: &EnvOrganizations, navigation: &Navigation) -> Element {
	crate::screens::users::organizations(route, navigation)
}
