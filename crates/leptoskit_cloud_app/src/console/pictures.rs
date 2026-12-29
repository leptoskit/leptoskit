//! Logos and profile pictures: changing an organisation's, a project's,
//! and the person's own (their personal organisation's), and the members'
//! pictures for the organisation settings page.
//!
//! A change lands in what the console holds at once, so the rail, the
//! lists and the top bar show it without a reload, and then everything
//! that shows one is asked for again.

use leptoskit::prelude::*;
use leptoskit::query::MutationHandle;
use leptoskit::query::QueryClient;
use leptoskit::query::QueryHandle;
use leptoskit::query::QueryObserverOptions;
use leptoskit::query::use_mutation;
use leptoskit::query::use_query_with;
use leptoskit::rpc::FnError;
use leptoskit::rpc::client::Args;
use leptoskit::rpc::client::mutation_scope;
use leptoskit::rpc::client::query_scope;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::account::Member;
use leptoskit_cloud::account::Members;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::account::Organizations;
use leptoskit_cloud::account::RemoveOrganizationPicture;
use leptoskit_cloud::account::SetOrganizationPicture;
use leptoskit_cloud::account::WhoAmI;
use leptoskit_cloud::account::Whoami;
use leptoskit_cloud::projects;
use leptoskit_cloud::projects::ProjectSummary;
use leptoskit_cloud::projects::Projects;
use leptoskit_cloud::projects::RemoveProjectPicture;
use leptoskit_cloud::projects::SetProjectPicture;

use crate::routes::Navigation;
use crate::routes::Route;

/// What a picture row said last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
	/// The change went through: "Logo saved."
	Done(String),
	/// What went wrong, as a sentence.
	Problem(String),
}

/// Changing logos and pictures.
#[derive(Clone, Copy)]
pub struct Pictures {
	/// Giving an organisation a logo, or a person a picture.
	pub set_organization: MutationHandle<SetOrganizationPicture, OrganizationSummary, FnError>,
	/// Taking it away.
	pub remove_organization:
		MutationHandle<RemoveOrganizationPicture, OrganizationSummary, FnError>,
	/// Giving a project a logo.
	pub set_project: MutationHandle<SetProjectPicture, ProjectSummary, FnError>,
	/// Taking it away.
	pub remove_project: MutationHandle<RemoveProjectPicture, ProjectSummary, FnError>,
	/// The row whose file is being read, by its key, until it's sent.
	pub reading: RwSignal<Option<String>>,
	/// What the last change said, and the row it was on, by key.
	pub said: RwSignal<Option<(String, Said)>>,
	/// The row's upload button, where focus goes once a change is done,
	/// since Remove goes and the file chooser leaves it nowhere.
	pub upload_focus: FocusRequest,
	/// The members of the organisation on the settings page, for their
	/// pictures: asked once the page is live, for those who see who's in
	/// it.
	pub members: QueryHandle<Vec<Member>, FnError>,
}

impl Pictures {
	/// Made with the console, after every query whose key comes from the
	/// route: the members wait on `whoami` and on the page being live.
	pub(super) fn new(
		navigation: &Navigation,
		mounted: RwSignal<bool>,
		whoami: QueryHandle<WhoAmI, FnError>,
	) -> Self {
		let navigation = navigation.clone();
		let members = use_query_with(
			query_scope::<Members>(),
			move || {
				let Route::OrgSettings(route) = navigation.current() else {
					return None;
				};
				let sees = whoami.with_data(|me| {
					me.organizations.iter().any(|organization| {
						organization.slug == route.org
							&& organization.role.allows(Permission::ViewMembers)
					})
				});

				(mounted.get() && sees == Some(true)).then(|| {
					Args::new(Members {
						organization: route.org,
					})
				})
			},
			QueryObserverOptions::default(),
		);

		Self {
			set_organization: use_mutation(
				mutation_scope::<SetOrganizationPicture>()
					.with_on_success(|args| organization_pictured(&args.client, &args.data)),
			),
			remove_organization: use_mutation(
				mutation_scope::<RemoveOrganizationPicture>()
					.with_on_success(|args| organization_pictured(&args.client, &args.data)),
			),
			set_project: use_mutation(mutation_scope::<SetProjectPicture>().with_on_success(
				|args| project_pictured(&args.client, &args.variables.organization, &args.data),
			)),
			remove_project: use_mutation(mutation_scope::<RemoveProjectPicture>().with_on_success(
				|args| project_pictured(&args.client, &args.variables.organization, &args.data),
			)),
			reading: RwSignal::new(None),
			said: RwSignal::new(None),
			upload_focus: FocusRequest::new(),
			members,
		}
	}

	/// Whether a change is on its way for any row.
	#[must_use]
	pub fn busy(&self) -> bool {
		self.reading.with(Option::is_some)
			|| self.set_organization.is_pending()
			|| self.remove_organization.is_pending()
			|| self.set_project.is_pending()
			|| self.remove_project.is_pending()
	}

	/// The picture of the member with `account`, once the members are here.
	#[must_use]
	pub fn of_member(&self, account: uuid::Uuid) -> Option<String> {
		self.members.with_data(|members| {
			members
				.iter()
				.find(|member| member.account == account)
				.and_then(|member| member.picture.clone())
		})?
	}
}

/// An organisation's new logo, in place of its old one wherever the console
/// holds it; then the person, their organisations and the members again.
pub fn organization_pictured(client: &QueryClient, changed: &OrganizationSummary) {
	let replace = |organizations: &mut Vec<OrganizationSummary>| {
		for organization in organizations.iter_mut() {
			if organization.id == changed.id {
				organization.picture.clone_from(&changed.picture);
			}
		}
	};

	client.update_query_data(&query_scope::<Whoami>(), Args::new(Whoami {}), |me| {
		me.map(|mut me: WhoAmI| {
			replace(&mut me.organizations);
			me
		})
	});
	client.update_query_data(
		&query_scope::<Organizations>(),
		Args::new(Organizations {}),
		|organizations| {
			organizations.map(|mut organizations| {
				replace(&mut organizations);
				organizations
			})
		},
	);
	drop(client.invalidate_scope(&query_scope::<Whoami>()));
	drop(client.invalidate_scope(&query_scope::<Organizations>()));
	drop(client.invalidate_scope(&query_scope::<Members>()));
}

/// A project's new logo, in place of its old one wherever the console
/// holds it; then its organisation's projects and the project again.
pub fn project_pictured(client: &QueryClient, organization: &str, changed: &ProjectSummary) {
	client.update_query_data(
		&query_scope::<Projects>(),
		Args::new(Projects {
			organization: organization.to_owned(),
		}),
		|list| {
			list.map(|mut list: Vec<ProjectSummary>| {
				for project in &mut list {
					if project.id == changed.id {
						project.picture.clone_from(&changed.picture);
					}
				}

				list
			})
		},
	);
	client.update_query_data(
		&query_scope::<projects::Project>(),
		Args::new(projects::Project {
			organization: organization.to_owned(),
			slug: changed.slug.clone(),
		}),
		|detail| {
			detail.map(|mut detail: projects::ProjectDetail| {
				detail.project.picture.clone_from(&changed.picture);
				detail
			})
		},
	);
	drop(client.invalidate_scope(&query_scope::<Projects>()));
	drop(client.invalidate_scope(&query_scope::<projects::Project>()));
}
