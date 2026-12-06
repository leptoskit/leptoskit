//! Users and organizations: the main site's, which the `leptoskit_auth_ui`
//! operator screens read in the browser through the admin's own routes,
//! [`routes`]. The server only says whether the admin can reach them.

use serde::Deserialize;
use serde::Serialize;

use crate::BASE;

/// Where the admin passes the main site's `/auth/operator` routes on, for
/// the operator screens.
#[must_use]
pub fn routes() -> String {
	format!("{BASE}/api/operator")
}

/// Whether the admin can reach the main site's accounts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reach {
	/// It can: the screens read them in the browser.
	Ready,
	/// The admin doesn't ask the main site for the `operate` scope.
	NotConfigured,
	/// The admin holds no token for the main site that still works:
	/// signing in there again gets one. The address starts that sign-in.
	SignInAgain(String),
	/// The main site has no organizations to show: its `[auth]` settings
	/// don't turn them on.
	NoOrganizations,
}

/// Which of the area's screens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Screen {
	/// The accounts, searched.
	Users,
	/// One account, by its ID.
	User(String),
	/// The organizations, searched.
	Organizations,
	/// One organization, by its ID.
	Organization(String),
}

/// A page of the Users area.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Users {
	/// Which screen.
	pub screen: Screen,
	/// Whether the admin can reach the main site's accounts.
	pub reach: Reach,
	/// Whether the margin note about what support sees shows.
	pub note: bool,
}

impl Users {
	/// The page's title.
	#[must_use]
	pub fn title(&self) -> &'static str {
		match self.screen {
			Screen::Users => "Users",
			Screen::User(_) => "User",
			Screen::Organizations => "Organizations",
			Screen::Organization(_) => "Organization",
		}
	}
}
