//! `/<org>/<project>/settings`: who works on one project
//! ([`people`]), and moving it to another organisation ([`transfer`]).
//!
//! It's for the project's admins, who are its organisation's owners and
//! admins and whoever was made an admin of this project alone; moving it is
//! for the organisation's. Anyone else is told so, with the way back.

mod collection;
pub mod people;
pub mod transfer;

use leptoskit::prelude::*;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::access::ProjectRole;
use leptoskit_cloud::access::who_may_on_a_project;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::project_access::ProjectPeople;
use leptoskit_cloud::projects::ProjectSummary;
use uuid::Uuid;

use super::TerminalRow;
use super::project::Missing;
use super::project::ProjectPage;
use super::project::not_here;
use crate::console::Console;
use crate::console::Load;
use crate::console::rpc_problem;
use crate::routes::Navigation;
use crate::routes::OrgProject;
use crate::routes::OrgProjectSettings;
use crate::style;

/// Everything the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsPage {
	/// The person or the project hasn't loaded.
	Loading,
	/// The person's organisations didn't load.
	Failed(String),
	/// The project didn't load.
	ProjectFailed(String),
	/// No organisation or project at this address that the person can see.
	NotFound(Missing),
	/// The person doesn't choose who works on the project.
	NotAllowed {
		/// The organisation.
		organization: OrganizationSummary,
		/// The project.
		project: ProjectSummary,
	},
	/// The settings.
	Settings(Box<Settings>),
}

/// The settings of a project, for someone who may change them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
	/// Collection currently authorized by the owner.
	pub collection: leptoskit_cloud::projects::CollectionSettings,
	/// The organisation the project is in.
	pub organization: OrganizationSummary,
	/// The project.
	pub project: ProjectSummary,
	/// The person's account.
	pub me: Uuid,
	/// Who can see it, and who's invited to it.
	pub people: Load<ProjectPeople>,
	/// Whether the person may invite people to the organisation.
	pub invites: bool,
	/// The organisations the person may move it to, or `None` when it isn't
	/// theirs to move.
	pub goes_to: Option<Vec<OrganizationSummary>>,
}

impl SettingsPage {
	/// The page the console's state calls for on `route`.
	#[must_use]
	pub fn read(console: &Console, route: &OrgProjectSettings) -> Self {
		let overview = OrgProject {
			org: route.org.clone(),
			project: route.project.clone(),
		};

		let (organization, project, collection) = match ProjectPage::read(console, &overview) {
			ProjectPage::Loading => return Self::Loading,
			ProjectPage::Failed(error) => return Self::Failed(error),
			ProjectPage::ProjectFailed(error) => return Self::ProjectFailed(error),
			ProjectPage::NotFound(missing) => return Self::NotFound(missing),
			ProjectPage::Project {
				organization,
				detail,
			} => (organization, detail.project, detail.collection),
		};

		if !project.role.allows(Permission::ManageProjectAccess) {
			return Self::NotAllowed {
				organization,
				project,
			};
		}

		let Load::Ready(me) = console.me() else {
			return Self::Loading;
		};
		let goes_to = organization
			.role
			.allows(Permission::TransferProject)
			.then(|| {
				me.organizations
					.iter()
					.filter(|other| {
						other.id != organization.id && other.role.allows(Permission::CreateProject)
					})
					.cloned()
					.collect()
			});

		Self::Settings(Box::new(Settings {
			me: me.account,
			collection,
			people: Load::of(&console.project_settings.people, rpc_problem),
			invites: organization.role.allows(Permission::ManageMembers),
			goes_to,
			organization,
			project,
		}))
	}
}

/// `/<org>/<project>/settings`.
pub fn page(route: &OrgProjectSettings, navigation: &Navigation) -> Element {
	let console = Console::get();
	console.project_settings.visit(&route.org, &route.project);
	let page = SettingsPage::read(&console, route);

	if matches!(page, SettingsPage::NotFound(_)) {
		super::respond_with(404);
	}

	view(&console, navigation, &page)
}

/// The page.
pub fn view(console: &Console, navigation: &Navigation, page: &SettingsPage) -> Element {
	let console = *console;

	let body = match page {
		SettingsPage::Loading => vec![super::loading(
			"Loading the project's settings",
			&["h-10 w-48", "h-11 w-full", "h-48 w-full", "h-28 w-full"],
		)],
		SettingsPage::Failed(error) => {
			let whoami = console.whoami;
			vec![super::load_failed("your organisations", error, move || {
				drop(whoami.refetch());
			})]
		}
		SettingsPage::ProjectFailed(error) => {
			let project = console.project;
			vec![super::load_failed("the project", error, move || {
				drop(project.refetch());
			})]
		}
		SettingsPage::NotFound(missing) => vec![not_here(missing)],
		SettingsPage::NotAllowed {
			organization,
			project,
		} => [
			Some(super::project::head(&console, organization, project, true)),
			logo(&console, organization, project),
			Some(not_allowed(organization, project)),
		]
		.into_iter()
		.flatten()
		.collect(),
		SettingsPage::Settings(settings) => [
			Some(super::project::head(
				&console,
				&settings.organization,
				&settings.project,
				true,
			)),
			logo(&console, &settings.organization, &settings.project),
			settings
				.organization
				.role
				.allows(Permission::ManageCollection)
				.then(|| collection::card(&console, settings)),
			Some(people::card(&console, settings)),
			people::through_the_organization(settings),
			settings
				.goes_to
				.as_ref()
				.map(|goes_to| transfer::card(&console, navigation, settings, goes_to)),
			Some(from_your_terminal(&console, settings)),
		]
		.into_iter()
		.flatten()
		.collect(),
	};

	View()
		.class("flex-col gap-6 w-full")
		.test_id("project-settings")
		.children(body)
}

/// The project's logo, for those who may change it: whoever may change its
/// environments, as the server holds.
fn logo(
	console: &Console,
	organization: &OrganizationSummary,
	project: &ProjectSummary,
) -> Option<Element> {
	project
		.role
		.allows(Permission::ManageEnvironments)
		.then(|| {
			View()
				.class(style::CARD)
				.test_id("project-logo")
				.child(super::picture::view(
					console,
					&super::picture::PictureRow {
						owner: super::picture::Owner::Project {
							organization: organization.slug.clone(),
							project: project.slug.clone(),
						},
						title: "Logo",
						subject: crate::components::Subject::Logo,
						name: project.name.clone(),
						picture: project.picture.clone(),
						label: super::picture::Label::Heading,
					},
				))
		})
}

/// Who changes these, for someone who doesn't, and the way back.
fn not_allowed(organization: &OrganizationSummary, project: &ProjectSummary) -> Element {
	// Who does, from the rule the server refuses by.
	let admins = who_may_on_a_project(Permission::ManageProjectAccess);

	View()
		.class(style::CARD)
		.test_id("project-settings-not-allowed")
		.child(
			View()
				.class(style::CARD_HEAD)
				.child(
					Heading(2, format!("{} only", super::capitalised(&admins)))
						.class(style::CARD_TITLE),
				)
				.child(
					Text(format!(
						"As {} on {}, you don't choose who works on it. Its admins do.",
						project.role.in_a_sentence(),
						project.name
					))
					.class(style::SECONDARY),
				),
		)
		.child(crate::components::link(
			format!("{}'s overview →", project.name),
			format!("/{}/{}", organization.slug, project.slug),
		))
}

/// The same from a terminal, for a script or an agent.
fn from_your_terminal(console: &Console, settings: &Settings) -> Element {
	let host = console.host();
	let scope = crate::commands::Scope {
		host: &host,
		organization: Some(&settings.organization.slug),
		project: Some(&settings.project.slug),
		environment: None,
	};
	let role = ProjectRole::Developer;
	let mut rows = vec![
		TerminalRow::new(
			"See who can see the project, and why",
			vec![scope.command("lk cloud project access")],
		),
		TerminalRow::new(
			"Give someone a role, or change the one they have",
			vec![scope.command(&format!("lk cloud project grant <email> --role {role}"))],
		),
		TerminalRow::new(
			"Take their role back",
			vec![scope.command("lk cloud project revoke <email>")],
		),
	];

	if settings.invites {
		rows.push(TerminalRow::new(
			format!(
				"Invite someone who isn't in {} yet, to this project alone",
				settings.organization.name
			),
			vec![format!(
				"lk cloud org invite {} <email> --role contributor --on {}:{role}{}",
				settings.organization.slug,
				settings.project.slug,
				crate::commands::url_flag(&host)
			)],
		));
	}

	if settings.goes_to.is_some() {
		let unscoped = crate::commands::Scope {
			project: None,
			..scope
		};
		rows.push(TerminalRow::new(
			format!(
				"Move it to another organisation: its slug in place of `<organisation>`, and \
				 `{}` in place of `<project>`",
				settings.project.slug
			),
			vec![unscoped.command(&format!(
				"lk cloud project transfer {} --to <organisation> --confirm <project>",
				settings.project.slug
			))],
		));
	}

	super::terminal_card(
		console,
		"project-settings-terminal",
		"These work from any folder. An API token can't run them: they need you.",
		rows,
	)
}
