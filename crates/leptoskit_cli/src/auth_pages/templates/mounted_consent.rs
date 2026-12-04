//! `/consent`, written by `leptoskit generate auth --idp`. `/oauth/authorize`
//! sends people here when an app asks for something they haven't allowed.

use leptoskit::auth_ui::Consent as Screen;
use leptoskit::prelude::*;
use leptoskit_router::Route;

/// `?request=` names what the app asked for.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Consent {
	/// The request's handle, which works once.
	pub request: Option<String>,
}

/// The app asking, what it asks for, and Allow and Cancel, which both go
/// back to it. Someone signed out signs in first.
pub fn page(route: &Consent) -> Element {
	Screen::new(route.request.as_deref()).into_view()
}
