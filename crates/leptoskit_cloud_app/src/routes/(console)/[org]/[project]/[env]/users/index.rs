//! `/<org>/<project>/<env>/users`: the app's users in one environment.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// An environment's users, by its organisation's slug, its project's and
/// its own name.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct EnvUsers {
	/// The organisation's slug.
	pub org: String,
	/// The project's slug.
	pub project: String,
	/// The environment's name.
	pub env: String,
}

/// The users.
#[component]
pub fn Page(route: &EnvUsers, navigation: &Navigation) -> Element {
	crate::screens::users::users(route, navigation)
}
