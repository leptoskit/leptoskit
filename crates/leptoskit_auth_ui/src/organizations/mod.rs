//! The organization screens: the switcher, which chooses the organization
//! a session works in.

mod switcher;
#[cfg(test)]
mod tests;

use leptoskit_native::Element;
use leptoskit_native::components::Image;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
pub use switcher::OrganizationSwitcher;
pub(crate) use switcher::SwitcherState;

use crate::Element as Part;
use crate::use_appearance;
use crate::user_button::initials;

/// An organization's logo, or the initials of its name.
fn logo(image_url: Option<&str>, name: &str) -> Element {
	let logo = View().class(use_appearance().class(Part::OrganizationLogo));

	match image_url {
		Some(image_url) => logo.child(Image(image_url).class("h-full w-full")),
		None => logo.child(Text(initials(Some(name), None))),
	}
}
