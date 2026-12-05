//! `/organizations/join?invitation=…`: join the organisation an emailed
//! invitation names.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// The invitation's token, from its link.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Join {
	/// The token, when the link carried it.
	pub invitation: Option<String>,
}

/// The invitation sheet.
#[component]
pub fn Page(route: &Join, navigation: &Navigation) -> Element {
	crate::screens::join::page(route, navigation)
}
