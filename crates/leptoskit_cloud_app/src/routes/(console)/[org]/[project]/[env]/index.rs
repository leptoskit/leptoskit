//! `/<org>/<project>/<env>`: one environment's overview.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// An environment, by its organisation's slug, its project's and its own
/// name.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct OrgProjectEnv {
	/// The organisation's slug.
	pub org: String,
	/// The project's slug.
	pub project: String,
	/// The environment's name.
	pub env: String,
}

/// The environment's overview.
#[component]
pub fn Page(route: &OrgProjectEnv, navigation: &Navigation) -> Element {
	crate::screens::environment::page(route, navigation)
}
