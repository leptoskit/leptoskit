//! `/setup`, written by `leptoskit generate auth` for `[auth.organizations]`:
//! the page a setup link opens, where an organization's IT admin sets up
//! its domains, single sign-on, or directory sync.

use leptoskit::prelude::*;
use leptoskit_router::Route;

/// `?setup=` comes with the link an owner sent.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Setup {
	/// The setup link's token.
	pub setup: Option<String>,
}

/// Who sent the link and what it sets up, then Start, then what it covers
/// and "I'm done". Someone signed out signs in, or up, first.
pub fn page(route: &Setup) -> Element {
	crate::auth::screens().setup(route.setup.as_deref())
}
