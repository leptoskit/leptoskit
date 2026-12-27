//! The screens "Sign in with your app" needs, with the `idp` feature:
//! [`Consent`], where people let another app use their account, and
//! [`DeviceCode`], where they enter the code a CLI or a TV shows.

mod consent;
mod device;
#[cfg(test)]
mod tests;

use leptoskit_idp::ScopeDescription;
use leptoskit_native::Element;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;

pub use self::consent::Consent;
pub use self::consent::ConsentAccessLevel;
pub(crate) use self::consent::ConsentState;
pub use self::device::DeviceCode;
pub(crate) use self::device::DeviceState;
use crate::Element as Part;
use crate::use_appearance;
use crate::use_messages;

/// What an app asks to do, under "It will be able to:", or nothing when it
/// asks only to know who the person is.
fn permissions(scopes: &[ScopeDescription]) -> Option<Element> {
	if scopes.is_empty() {
		return None;
	}

	let appearance = use_appearance();
	let messages = use_messages();

	Some(
		View()
			.class(appearance.class(Part::Permissions))
			.child(Text(messages.app_can()).class(appearance.class(Part::Label)))
			.children(scopes.iter().map(|scope| {
				let text = if scope.description.is_empty() {
					scope.name.clone()
				} else {
					scope.description.clone()
				};

				Text(text).class(appearance.class(Part::Permission))
			})),
	)
}
