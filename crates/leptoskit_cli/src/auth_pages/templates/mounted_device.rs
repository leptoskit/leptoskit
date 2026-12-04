//! `/device`, written by `leptoskit generate auth --idp`: where people enter
//! the code a CLI or a TV shows them.

use leptoskit::auth_ui::DeviceCode;
use leptoskit::prelude::*;
use leptoskit_router::Route;

/// `?user_code=` comes with the link a device shows, so the code needn't be
/// typed.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Device {
	/// The code the device shows, such as `WDJB-MJHT`.
	pub user_code: Option<String>,
}

/// The code field, then the app the code belongs to and what it asks for.
/// Someone signed out signs in first.
pub fn page(route: &Device) -> Element {
	DeviceCode::new(route.user_code.as_deref()).into_view()
}
