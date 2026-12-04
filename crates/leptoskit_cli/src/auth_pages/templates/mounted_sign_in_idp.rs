//! `/sign-in`, written by `leptoskit generate auth --idp`.

use leptoskit::prelude::*;
use leptoskit_router::Route;

/// `?return_to=` is where to go once signed in, such as back to
/// `/oauth/authorize` for an app signing in with yours.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct SignIn {
	/// A path on this site; anything else is ignored.
	pub return_to: Option<String>,
}

/// Signs someone in, then goes on to `return_to`. Someone already signed in
/// is asked to continue or to sign in as someone else. A provider sign-in
/// comes back here, to finish any second step before going on.
pub fn page(route: &SignIn) -> Element {
	leptoskit::auth_ui::SignIn::new()
		.redirect_to("/sign-in")
		.return_to(route.return_to.as_deref())
		.into_view()
}
