//! The list of an app's organizations, for its operators: searched by
//! name, slug, or ID, newest first, 50 at a time.

use std::sync::Arc;

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Organization;
use leptoskit_auth::OrganizationSearch;
use leptoskit_auth::OrganizationSummary;
use leptoskit_auth::client::OPERATOR_ROUTES;
use leptoskit_auth::client::operator_organizations;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::Keyboard;
use leptoskit_native::components::Button;
use leptoskit_native::components::Status;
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
use super::paging;
use super::search_field;
use crate::Element as Part;
use crate::parts::row;
use crate::parts::section;
use crate::parts::unloaded;
use crate::screens;
use crate::use_appearance;
use crate::use_messages;

/// The list of an app's organizations, as its operators see it, like the
/// Organizations page of Clerk's dashboard: search by part
/// of a name or slug, or an organization's ID, newest first, 50 at a time,
/// each with its slug, how many people are in it, and Open, which goes
/// where the app says.
///
/// It reads the app's `/auth/operator` routes, or those `routes` names,
/// and the signed-in person must be one of the app's operators. It reads
/// the app's [`Appearance`](crate::Appearance) and
/// [`Messages`](crate::Messages), and needs [`provide`](crate::provide)
/// when the app starts.
///
/// ```ignore
/// use leptoskit::auth_ui::operator::Organizations;
///
/// fn organizations() -> Element {
/// 	Organizations::new()
/// 		.on_open(|organization| navigate(&format!("/organizations/{organization}")))
/// 		.into_view()
/// }
/// ```
#[derive(Clone)]
pub struct Organizations {
	routes: String,
	open: Option<Open<Organization>>,
}

impl Default for Organizations {
	fn default() -> Self {
		Self {
			routes: OPERATOR_ROUTES.to_owned(),
			open: None,
		}
	}
}

impl Organizations {
	/// The list, from this site's own operator routes.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Reads the organizations from `routes`, which pass the
	/// `/auth/operator` routes on, such as `/admin/api/operator`.
	#[must_use]
	pub fn routes(mut self, routes: impl Into<String>) -> Self {
		self.routes = routes.into();
		self
	}

	/// What Open does with an organization, such as going to its page.
	/// Without it, the rows have no Open.
	#[must_use]
	pub fn on_open(mut self, open: impl Fn(Id<Organization>) + Send + Sync + 'static) -> Self {
		self.open = Some(Arc::new(open));
		self
	}

	fn render(&self) -> Element {
		let messages = use_messages();
		let state = screens::operator_organizations();
		state.at(&self.routes);

		pages(
			messages.operator_organizations_title(),
			vec![state.view(self.open.as_ref())],
		)
	}
}

impl From<Organizations> for Element {
	fn from(organizations: Organizations) -> Self {
		organizations.render()
	}
}

impl IntoView for Organizations {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// The list's state, made once under the app's root owner.
#[derive(Clone, Copy)]
pub(crate) struct OrganizationsState {
	/// Where the operator routes are.
	routes: RwSignal<String>,
	/// What the search field holds.
	typed: RwSignal<String>,
	/// What the list was searched by.
	searched: RwSignal<String>,
	/// The last organization of the page before, for the next.
	before: RwSignal<Option<Id<Organization>>>,
	list: QueryHandle<Vec<OrganizationSummary>, ErrorResponse>,
}

impl OrganizationsState {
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
				operator_organizations(),
				move || {
					let routes = routes.get();
					(!routes.is_empty()).then(|| {
						(
							routes,
							OrganizationSearch {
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

	fn view(&self, open: Option<&Open<Organization>>) -> Element {
		let messages = use_messages();
		let searched = self.searched.get();
		let this = *self;
		let mut body = vec![search_field(
			messages.operator_search_organizations(),
			Keyboard::Text,
			"acme",
			self.typed,
			move || this.search(),
		)];

		match self.list.data() {
			Some(organizations) if organizations.is_empty() => {
				let empty = if searched.is_empty() {
					messages.operator_no_organizations()
				} else {
					messages.operator_no_matches()
				};

				body.push(Status(empty).class(use_appearance().class(Part::Empty)));
			}

			Some(organizations) => {
				body.extend(
					organizations
						.iter()
						.map(|organization| summary(organization, open)),
				);
				let last = (organizations.len() >= PAGE)
					.then(|| organizations.last().map(|last| last.id))
					.flatten();
				body.extend(paging(self.before, last));
			}
			None => {
				let list = self.list;
				body.push(unloaded(self.list.error(), move || drop(list.refetch())));
			}
		}

		section(
			messages.operator_all_organizations(),
			messages.operator_organizations_description(
				Some(searched.as_str()).filter(|searched| !searched.is_empty()),
			),
			body,
		)
	}
}

/// One organization: its name, slug, how many people are in it, when it
/// was made, and Open.
fn summary(organization: &OrganizationSummary, open: Option<&Open<Organization>>) -> Element {
	let appearance = use_appearance();
	let messages = use_messages();
	let id = organization.id;
	let open = open.cloned().map(|open| {
		Button(messages.operator_open())
			.aria_label(messages.operator_open_label(&organization.name))
			.on_press(move || open(id))
			.class(appearance.class(Part::LinkButton))
	});

	row(
		organization.name.clone(),
		[],
		[
			organization.slug.clone(),
			messages.operator_members_count(organization.members),
			messages.made_on(&messages.date(organization.created_at)),
		],
		open,
	)
}
