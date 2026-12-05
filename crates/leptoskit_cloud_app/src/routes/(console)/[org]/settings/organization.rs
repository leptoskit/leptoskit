//! `/<org>/settings/organization`: the organisation's name and slug, its
//! members and invitations, its verified domains, single sign-on and
//! directory sync, and leaving or deleting it.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;

/// An organisation's settings, by the organisation's slug.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct OrgSettings {
	/// The organisation's slug.
	pub org: String,
}

/// The settings page.
#[component]
pub fn Page(route: &OrgSettings, navigation: &Navigation) -> Element {
	crate::screens::organization::page(route, navigation)
}
