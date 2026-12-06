//! `/<org>/<project>/<env>/users/<user>`: one of the app's users.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// One user of an environment, by its organisation's slug, its project's,
/// its own name, and the user's account ID.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct EnvUser {
	/// The organisation's slug.
	pub org: String,
	/// The project's slug.
	pub project: String,
	/// The environment's name.
	pub env: String,
	/// The account's ID.
	pub user: String,
}

/// The user.
#[component]
pub fn Page(route: &EnvUser, navigation: &Navigation) -> Element {
	crate::screens::users::user(route, navigation)
}
