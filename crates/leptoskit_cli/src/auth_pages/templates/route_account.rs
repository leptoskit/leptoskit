//! `/account`, written by `leptoskit generate auth`.

use leptoskit::prelude::*;

/// The signed-in person's account: their addresses, passkeys, two-step
/// verification, and where they're signed in.
pub fn page() -> Element {
	let screens = crate::auth::screens();

	if screens.sign_in.is_signed_in() {
		screens.account()
	} else {
		screens.sign_in.screen()
	}
}
