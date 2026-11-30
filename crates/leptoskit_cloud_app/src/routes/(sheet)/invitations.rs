//! `/invitations`: redeem a cloud invite code on an invite-only cloud.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// Optional prefilled invite code from the link (`/invitations?code=lki_…`).
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Invitations {
	/// The invite code, when the link carried it.
	pub code: Option<String>,
}

/// The invite redemption sheet.
#[component]
pub fn Page(route: &Invitations, navigation: &Navigation) -> Element {
	crate::screens::invite::page(route, navigation)
}
