//! The organization screens: the switcher, which chooses the organization
//! a session works in; the organization page, which manages it; the page
//! an invitation's link opens; and the page a setup link opens, where an
//! organization's IT admin sets it up.

mod directory;
mod domains;
mod general;
mod join;
mod members;
mod menus;
mod policy;
mod profile;

mod setup;
mod setup_link;
mod sso;
mod switcher;
#[cfg(test)]
mod tests;

use std::sync::Arc;

pub use join::JoinOrganization;
pub(crate) use join::JoinState;
use leptoskit_native::Element;
use leptoskit_native::components::Image;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
pub use profile::OrganizationProfile;
pub(crate) use profile::ProfileState;
pub use setup::OrganizationSetup;
pub(crate) use setup::SetupState;
pub use switcher::OrganizationSwitcher;
pub(crate) use switcher::SwitcherState;

use crate::Element as Part;
use crate::use_appearance;
use crate::user_button::initials;

/// What the app does after something happened.
type Then = Arc<dyn Fn() + Send + Sync>;

/// An organization's logo, or the initials of its name.
fn logo(image_url: Option<&str>, name: &str) -> Element {
	let logo = View().class(use_appearance().class(Part::OrganizationLogo));

	match image_url {
		Some(image_url) => logo.child(Image(image_url).class("h-full w-full")),
		None => logo.child(Text(initials(Some(name), None))),
	}
}
