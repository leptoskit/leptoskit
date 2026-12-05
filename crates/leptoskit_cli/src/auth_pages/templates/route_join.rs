//! `/join`, written by `leptoskit generate auth` for `[auth.organizations]`:
//! the page an invitation's emailed link opens.

use leptoskit::prelude::*;
use leptoskit_router::Route;

/// `?invitation=` comes with the emailed link.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Join {
	/// The invitation's token.
	pub invitation: Option<String>,
}

/// Who invited them to what, then Join or Decline. Someone signed out
/// signs in, or up, with the invited address first.
pub fn page(route: &Join) -> Element {
	crate::auth::screens().join(route.invitation.as_deref())
}
