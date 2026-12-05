//! `/organization`, written by `leptoskit generate auth` for
//! `[auth.organizations]`.

use leptoskit::prelude::*;

/// The organization the session works in: its profile, members, and
/// invitations.
pub fn page() -> Element {
	let screens = crate::auth::screens();

	if screens.sign_in.is_signed_in() {
		screens.organization()
	} else {
		screens.sign_in.screen()
	}
}
