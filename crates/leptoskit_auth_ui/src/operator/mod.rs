//! The operator screens: an app's support staff, or the platform hosting
//! it, finding people's accounts and helping them, as the Users pages of
//! Clerk's and Supabase's dashboards do, while the people stay in the
//! app's own database.
//!
//! - **[`Users`]**: the list of accounts, searched by address, part of one,
//!   or an ID, newest first, 50 at a time.
//! - **[`User`]**: one account whole: its state, addresses, how it signs
//!   in, where it's signed in, its organizations, and what happened to it,
//!   with what support can do: disable it for a reason, enable it, unlock
//!   it, sign it out everywhere, reset its two-step verification, sign in
//!   as its owner, and delete it.
//!
//! They call the app's `/auth/operator` routes (see
//! [`OPERATOR_ROUTES`](leptoskit_auth::client::OPERATOR_ROUTES)), or a
//! path that passes them on to another app's, such as an admin's for its
//! main site, or LeptosKit Cloud's for one deployment. A change the server
//! wants fresh proof for asks for it ("Confirm it's you") and then goes
//! through.

mod user;
mod users;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::Role;
use leptoskit_native::components::Heading;
use leptoskit_native::components::View;
pub use user::User;
pub(crate) use user::UserState;
pub use users::Users;
pub(crate) use users::UsersState;

use crate::Element as Part;
use crate::use_appearance;

/// How many the server sends at a time.
const PAGE: usize = 50;

/// What the app does to open something, such as going to its page.
type Open<T> = Arc<dyn Fn(Id<T>) + Send + Sync>;

/// What the app does after something happened.
type Then = Arc<dyn Fn() + Send + Sync>;

/// A screen: its title over its sections, in a labelled region.
fn pages(title: String, sections: Vec<Element>) -> Element {
	let appearance = use_appearance();

	View().class(appearance.class(Part::Root)).child(
		View().class(appearance.class(Part::Page)).child(
			View()
				.class(appearance.class(Part::PageBody))
				.role(Role::Region)
				.aria_label(title.clone())
				.child(Heading(2, title).class(appearance.class(Part::Title)))
				.children(sections),
		),
	)
}
