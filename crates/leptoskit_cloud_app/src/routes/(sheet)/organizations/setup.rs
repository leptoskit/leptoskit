//! `/organizations/setup?setup=…`: an organisation's IT admin sets up its
//! single sign-on and directory sync from the link its owner sent.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// The setup link's token.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Setup {
	/// The token, when the link carried it.
	pub setup: Option<String>,
}

/// The setup sheet.
#[component]
pub fn Page(route: &Setup, navigation: &Navigation) -> Element {
	crate::screens::join::setup_page(route, navigation)
}
