//! The list of an app's accounts, for its operators: searched by address,
//! part of one, or an ID, newest first, 50 at a time.

use std::sync::Arc;

use leptoskit_auth::Account;
use leptoskit_auth::AccountSearch;
use leptoskit_auth::AccountSummary;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::client::OPERATOR_ROUTES;
use leptoskit_auth::client::operator_accounts;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::Keyboard;
use leptoskit_native::Role;
use leptoskit_native::components::Button;
use leptoskit_native::components::Status;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;

use super::Open;
use super::PAGE;
use super::pages;
use crate::Element as Part;
use crate::parts::on_enter;
use crate::parts::row;
use crate::parts::section;
use crate::parts::unloaded;
use crate::screens;
use crate::use_appearance;
use crate::use_messages;

/// The list of an app's accounts, as its operators see it, like the Users
/// page of Clerk's dashboard: search by address, part of one, or an
/// account's ID, newest first, 50 at a time, each with whether it's
/// disabled or locked, and Open, which goes where the app says.
///
/// It reads the app's `/auth/operator` routes, or those `routes` names,
/// such as an admin's that passes them on to its main site, and the
/// signed-in person must be one of the app's operators. It reads the
/// app's [`Appearance`](crate::Appearance) and
/// [`Messages`](crate::Messages), and needs [`provide`](crate::provide)
/// when the app starts.
///
/// ```ignore
/// use leptoskit::auth_ui::operator::Users;
///
/// fn users() -> Element {
/// 	Users::new()
/// 		.on_open(|account| navigate(&format!("/users/{account}")))
/// 		.into_view()
/// }
/// ```
#[derive(Clone)]
pub struct Users {
	routes: String,
	open: Option<Open<Account>>,
}

impl Default for Users {
	fn default() -> Self {
		Self {
			routes: OPERATOR_ROUTES.to_owned(),
			open: None,
		}
	}
}

impl Users {
	/// The list, from this site's own operator routes.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Reads the accounts from `routes`, which pass the `/auth/operator`
	/// routes on, such as `/admin/api/operator`.
	#[must_use]
	pub fn routes(mut self, routes: impl Into<String>) -> Self {
		self.routes = routes.into();
		self
	}

	/// What Open does with an account, such as going to its page. Without
	/// it, the rows have no Open.
	#[must_use]
	pub fn on_open(mut self, open: impl Fn(Id<Account>) + Send + Sync + 'static) -> Self {
		self.open = Some(Arc::new(open));
		self
	}

	fn render(&self) -> Element {
		let messages = use_messages();
		let state = screens::operator_users();
		state.at(&self.routes);

		pages(
			messages.operator_users_title(),
			vec![state.view(self.open.as_ref())],
		)
	}
}

impl From<Users> for Element {
	fn from(users: Users) -> Self {
		users.render()
	}
}

impl IntoView for Users {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// The list's state, made once under the app's root owner.
#[derive(Clone, Copy)]
pub(crate) struct UsersState {
	/// Where the operator routes are.
	routes: RwSignal<String>,
	/// What the search field holds.
	typed: RwSignal<String>,
	/// What the list was searched by.
	searched: RwSignal<String>,
	/// The last account of the page before, for the next.
	before: RwSignal<Option<Id<Account>>>,
	list: QueryHandle<Vec<AccountSummary>, ErrorResponse>,
}

impl UsersState {
	/// Made in the owner that holds the `QueryClient`. The list loads once
	/// the screen says where the routes are.
	pub(crate) fn new() -> Self {
		let routes = RwSignal::new(String::new());
		let searched = RwSignal::new(String::new());
		let before = RwSignal::new(None);

		Self {
			routes,
			typed: RwSignal::new(String::new()),
			searched,
			before,
			list: use_query_with(
				operator_accounts(),
				move || {
					let routes = routes.get();
					(!routes.is_empty()).then(|| {
						(
							routes,
							AccountSearch {
								q: searched.get(),
								before: before.get(),
							},
						)
					})
				},
				QueryObserverOptions::default(),
			),
		}
	}

	/// Reads from `routes`, starting over when they change.
	fn at(&self, routes: &str) {
		if self.routes.get_untracked() != routes {
			self.routes.set(routes.to_owned());
			self.typed.set(String::new());
			self.searched.set(String::new());
			self.before.set(None);
		}
	}

	/// Searches by what the field holds, from the first page.
	fn search(&self) {
		self.searched
			.set(self.typed.get_untracked().trim().to_owned());
		self.before.set(None);
	}

	fn view(&self, open: Option<&Open<Account>>) -> Element {
		let messages = use_messages();
		let searched = self.searched.get();
		let mut body = vec![self.search_field()];

		match self.list.data() {
			Some(accounts) if accounts.is_empty() => {
				let empty = if searched.is_empty() {
					messages.operator_no_accounts()
				} else {
					messages.operator_no_matches()
				};
				body.push(Status(empty).class(use_appearance().class(Part::Empty)));
			}
			Some(accounts) => {
				body.extend(accounts.iter().map(|account| summary(account, open)));
				body.extend(self.paging(&accounts));
			}
			None => {
				let list = self.list;
				body.push(unloaded(self.list.error(), move || drop(list.refetch())));
			}
		}

		section(
			messages.operator_accounts_title(),
			messages.operator_accounts_description(
				Some(searched.as_str()).filter(|searched| !searched.is_empty()),
			),
			body,
		)
	}

	/// The search field and its button.
	fn search_field(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let typed = self.typed;
		let label = messages.operator_search_accounts();

		View()
			.class(appearance.class(Part::RowActions))
			.role(Role::Search)
			.child(
				TextInput()
					.aria_label(label)
					.keyboard(Keyboard::Email)
					.autocomplete("off")
					.placeholder("ada@example.com")
					.value(typed.get_untracked())
					.on_change(move |text| typed.set(text.to_owned()))
					.on_key(on_enter(move || this.search()))
					.class(appearance.class(Part::Input)),
			)
			.child(
				Button(messages.operator_search())
					.on_press(move || this.search())
					.class(appearance.class(Part::SecondaryButton)),
			)
	}

	/// The next page, and the way back to the first.
	fn paging(&self, accounts: &[AccountSummary]) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let before = self.before;
		let more = (accounts.len() >= PAGE)
			.then(|| accounts.last().map(|last| last.id))
			.flatten()
			.map(|last| {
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
}

/// One account: its address, whether it's disabled or locked, when it was
/// made, and Open.
fn summary(account: &AccountSummary, open: Option<&Open<Account>>) -> Element {
	let appearance = use_appearance();
	let messages = use_messages();
	let name = account
		.email
		.as_ref()
		.map_or_else(|| account.id.to_string(), |email| email.as_str().to_owned());
	let badges = [
		account.disabled.then(|| messages.disabled_badge()),
		account.locked.then(|| messages.locked_badge()),
	]
	.into_iter()
	.flatten();
	let id = account.id;
	let open = open.cloned().map(|open| {
		Button(messages.operator_open())
			.aria_label(messages.operator_open_label(&name))
			.on_press(move || open(id))
			.class(appearance.class(Part::LinkButton))
	});

	row(
		name,
		badges,
		[messages.made_on(&messages.date(account.created_at))],
		open,
	)
}
