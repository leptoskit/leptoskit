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
//! - **[`Organizations`]**: the list of organizations, searched by name,
//!   slug, or ID, newest first, 50 at a time.
//! - **[`Organization`]**: one organization whole: its members, waiting
//!   invitations, domains, how its people sign in, and its setup link, with
//!   what support can do: make a member an owner, take one out, make or end
//!   the setup link for its IT admin, and delete it.
//!
//! They call the app's `/auth/operator` routes (see
//! [`OPERATOR_ROUTES`](leptoskit_auth::client::OPERATOR_ROUTES)), or a
//! path that passes them on to another app's, such as an admin's for its
//! main site, or LeptosKit Cloud's for one deployment. A change the server
//! wants fresh proof for asks for it ("Confirm it's you") and then goes
//! through.

mod organization;
mod organizations;
mod user;
mod users;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use leptoskit_db::Id;
use leptoskit_native::SubmitLabel;
use leptoskit_native::Element;
use leptoskit_native::Keyboard;
use leptoskit_native::Role;
use leptoskit_native::components::Button;
use leptoskit_native::components::Heading;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
pub use organization::Organization;
pub(crate) use organization::OrganizationState;
pub use organizations::Organizations;
pub(crate) use organizations::OrganizationsState;
pub use user::AskWhy;
pub use user::User;
pub(crate) use user::UserState;
pub use users::Users;
pub(crate) use users::UsersState;

use crate::Element as Part;
use crate::parts::on_enter;
use crate::use_appearance;
use crate::use_messages;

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

/// A search field labelled `label`, with its button: Enter or the button
/// runs `search`.
fn search_field(
	label: String,
	keyboard: Keyboard,
	placeholder: &str,
	typed: RwSignal<String>,
	search: impl Fn() + Clone + Send + Sync + 'static,
) -> Element {
	let appearance = use_appearance();
	let messages = use_messages();

	View()
		.class(appearance.class(Part::RowActions))
		.role(Role::Search)
		.child(
			TextInput()
				.aria_label(label)
				.keyboard(keyboard)
				.autocomplete("off")
				.placeholder(placeholder)
				.value(typed.get_untracked())
				.on_change(move |text| typed.set(text.to_owned()))
				.submit_label(SubmitLabel::Search)
				.on_key(on_enter(search.clone()))
				.class(appearance.class(Part::Input)),
		)
		.child(
			Button(messages.operator_search())
				.on_press(search)
				.class(appearance.class(Part::SecondaryButton)),
		)
}

/// "Show more", after a full page whose `last` row it reads on from, and
/// the way back to the first page once `before` left it.
fn paging<T: ?Sized + 'static>(
	before: RwSignal<Option<Id<T>>>,
	last: Option<Id<T>>,
) -> Option<Element> {
	let appearance = use_appearance();
	let messages = use_messages();
	let more = last.map(|last| {
		Button(messages.operator_next_page())
			.on_press(move || before.set(Some(last)))
			.class(appearance.class(Part::SecondaryButton))
	});
	let first = before.get().is_some().then(|| {
		Button(messages.operator_first_page())
			.on_press(move || before.set(None))
			.class(appearance.class(Part::LinkButton))
	});

	(more.is_some() || first.is_some()).then(|| {
		View()
			.class(appearance.class(Part::RowActions))
			.children(more)
			.children(first)
	})
}
