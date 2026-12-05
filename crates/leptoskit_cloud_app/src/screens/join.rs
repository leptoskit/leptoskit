//! The sheets an organisation's emailed links open
//! (`docs/agents/cloud-design.md` §14.2), on leptoskit's drop-in screens in
//! the console's look:
//!
//! - `/organizations/join?invitation=…`: who invited the person, to which
//!   organisation and as what, then Join, which lets them into an
//!   invite-only cloud too, or Decline. The cloud's own invitations and
//!   those sent from the organisation settings page both link here.
//! - `/organizations/setup?setup=…`: an organisation's IT admin sets up its
//!   domains, single sign-on, or directory sync from the link its owner
//!   sent, without joining it.
//!
//! Signed out, each goes through `/sign-in?next=…` and comes back.

use leptoskit::auth_ui::JoinOrganization;
use leptoskit::auth_ui::OrganizationSetup;
use leptoskit::prelude::*;
use leptoskit::query::use_query_client;
use leptoskit::rpc::client::query_scope;
use leptoskit_cloud::account::Organizations;
use leptoskit_cloud::account::Whoami;
use leptoskit_router::Routable as _;

use super::redirect;
use crate::console::Console;
use crate::console::Who;
use crate::routes::Join;
use crate::routes::Navigation;
use crate::routes::Route;
use crate::routes::Setup;

/// The sheet for someone signed in, or what stands in for it until they
/// are: `None` once they are.
fn signed_in(console: &Console, navigation: &Navigation, here: &str) -> Option<Element> {
	match console.who() {
		Who::SignedOut => {
			redirect(navigation, &super::sign_in_href(here));
			Some(super::signed_out(here))
		}
		Who::Checking => Some(super::loading(
			"Loading your session",
			&["h-80 w-full max-w-md"],
		)),
		Who::Unknown(error) => Some(super::session_failed(*console, &error)),
		Who::SignedIn(_) => None,
	}
}

/// `/organizations/join`.
pub fn page(route: &Join, navigation: &Navigation) -> Element {
	let console = Console::get();
	let here = Route::Join(route.clone()).href().to_string();

	if let Some(waiting) = signed_in(&console, navigation, &here) {
		return waiting;
	}

	let navigation = navigation.clone();
	let client = use_query_client();
	View().class("flex-col w-full").test_id("join").child(
		JoinOrganization::new(route.invitation.as_deref())
			// The console learns of the organisation, and of being let
			// in, from `whoami`; then it opens the organisation.
			.on_joined(move |organization| {
				drop(client.invalidate_scope(&query_scope::<Whoami>()));
				drop(client.invalidate_scope(&query_scope::<Organizations>()));

				if let Some(route) = crate::console::route_of(&format!("/{}", organization.slug)) {
					navigation.navigate(route);
				}
			})
			.into_view(),
	)
}

/// `/organizations/setup`.
pub fn setup_page(route: &Setup, navigation: &Navigation) -> Element {
	let console = Console::get();
	let here = Route::Setup(route.clone()).href().to_string();

	if let Some(waiting) = signed_in(&console, navigation, &here) {
		return waiting;
	}

	View()
		.class("flex-col w-full")
		.test_id("organization-setup")
		.child(OrganizationSetup::new(route.setup.as_deref()).into_view())
}
