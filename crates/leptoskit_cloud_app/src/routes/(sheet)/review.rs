//! `/review?at=r-…&organization=acme&project=web`: get in at a review
//! someone shared with `lk review --share`.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// The review that sent the person here, and what it says it is about.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Review {
	/// The review's label, such as `r-…`.
	pub at: Option<String>,
	/// The organisation's slug.
	pub organization: Option<String>,
	/// The project's slug.
	pub project: Option<String>,
	/// The version to open by itself: `before` or `after`.
	pub version: Option<String>,
}

/// The review sheet.
#[component]
pub fn Page(route: &Review, navigation: &Navigation) -> Element {
	crate::screens::review::page(route, navigation)
}
