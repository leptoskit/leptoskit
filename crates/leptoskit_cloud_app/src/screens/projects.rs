//! `/<org>`: every project in the organisation, and the first-run sheet when
//! there are none (`docs/agents/cloud-design.md` §10.1).
//!
//! Each project is a `TurnCard`: its front is what `projects::projects`
//! says, and its back says so. The environment row, the production URL and
//! the month's cost on each card need operations the control plane doesn't
//! have yet (§20 #3, #4, #9), so they aren't drawn rather than guessed.

use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::projects::ProjectSummary;

use crate::components::CommandBlock;
use crate::components::Kind;
use crate::components::TurnCard;
use crate::components::fact;
use crate::components::fact_code;
use crate::components::focus_ring;
use crate::components::link_button;
use crate::components::sheet;
use crate::console::Console;
use crate::console::Load;
use crate::console::rpc_problem;
use crate::data::PlanTerms;
use crate::routes::Navigation;
use crate::routes::Org;
use crate::screens::account::date;
use crate::shell::current_organization;
use crate::style;

/// Everything the projects page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectsPage {
	/// The organisations haven't loaded.
	Loading,
	/// The person's organisations didn't load.
	Failed(String),
	/// No organisation by this slug that the person can see.
	NotFound {
		/// The slug in the address.
		slug: String,
	},
	/// The organisation.
	Organization {
		/// It.
		organization: OrganizationSummary,
		/// Its projects.
		projects: Load<Vec<ProjectSummary>>,
		/// What its plan includes, once `billing::plans` exists.
		plan: PlanTerms,
	},
}

impl ProjectsPage {
	/// The page the console's state calls for on `route`.
	#[must_use]
	pub fn read(console: &Console, route: &Org) -> Self {
		match console.me() {
			Load::Loading => Self::Loading,
			Load::Failed(error) => Self::Failed(error),
			Load::Ready(me) => {
				let current = crate::routes::Route::Org(route.clone());
				match current_organization(&current, &me) {
					None => Self::NotFound {
						slug: route.org.clone(),
					},
					Some(organization) => Self::Organization {
						plan: PlanTerms::NotAvailable,
						organization: organization.clone(),
						projects: Load::of(&console.projects, rpc_problem),
					},
				}
			}
		}
	}
}

/// `/<org>`.
pub fn page(route: &Org, navigation: &Navigation) -> Element {
	let console = Console::get();
	let page = ProjectsPage::read(&console, route);

	if matches!(page, ProjectsPage::NotFound { .. }) {
		super::respond_with(404);
	}

	view(&console, navigation, &page)
}

/// The page.
pub fn view(console: &Console, _navigation: &Navigation, page: &ProjectsPage) -> Element {
	let console = *console;

	let body = match page {
		ProjectsPage::Loading => {
			vec![
				header(&console, None),
				super::loading("Loading projects", &["h-28 w-full", "h-28 w-full"]),
			]
		}
		ProjectsPage::Failed(error) => {
			let whoami = console.whoami;
			vec![
				header(&console, None),
				super::load_failed("your organisations", error, move || {
					drop(whoami.refetch());
				}),
			]
		}
		ProjectsPage::NotFound { slug } => {
			vec![
				View()
					.class("flex-col items-start gap-3")
					.test_id("organization-not-found")
					.child(Heading(1, "Page not found").class(style::PAGE_TITLE))
					.child(
						Text(format!(
							"There's no organisation at {slug}, or you can't see it."
						))
						.class(style::SECONDARY),
					)
					.child(crate::components::link(
						"Your organisations →",
						"/organizations",
					)),
			]
		}
		ProjectsPage::Organization {
			organization,
			projects,
			plan,
		} => match projects {
			Load::Loading => {
				vec![
					header(&console, Some(organization)),
					super::loading("Loading projects", &["h-28 w-full", "h-28 w-full"]),
				]
			}
			Load::Failed(error) => {
				let projects = console.projects;
				vec![
					header(&console, Some(organization)),
					super::load_failed("the projects", error, move || {
						drop(projects.refetch());
					}),
				]
			}
			Load::Ready(projects) if projects.is_empty() => {
				vec![empty(&console, organization, plan)]
			}
			Load::Ready(projects) => {
				vec![
					header(&console, Some(organization)),
					View()
						.class("grid grid-cols-1 xl:grid-cols-2 gap-4")
						.role(Role::List)
						.accessibility_label("Projects")
						.children(projects.iter().enumerate().map(|(index, project)| {
							View().role(Role::ListItem).child(
								card(&console, organization, project, index).class("flex-1"),
							)
						})),
				]
			}
		},
	};

	View()
		.class("flex-col gap-6 w-full")
		.test_id("projects")
		.children(body)
}

fn header(console: &Console, organization: Option<&OrganizationSummary>) -> Element {
	let console = *console;
	// A phone has no rail: someone in more than one organisation switches
	// from here.
	let several = matches!(console.me(), Load::Ready(me) if me.organizations.len() > 1);

	View()
		.class("flex-row flex-wrap items-center gap-3")
		.child(
			View()
				.class("grow flex-col items-start")
				.child(Heading(1, "Projects").class(style::PAGE_TITLE))
				.children(several.then(|| {
					View()
						.class("flex md:hidden")
						.child(crate::components::link("Your organisations →", "/organizations"))
				})),
		)
		.children(organization.map(|organization| {
			focus_ring(
				console.focus,
				"projects-new",
				link_button(
					Kind::Primary,
					"New project",
					format!("/{}/new", organization.slug),
				),
			)
		}))
}

fn card(
	console: &Console,
	organization: &OrganizationSummary,
	project: &ProjectSummary,
	index: usize,
) -> Element {
	let console = *console;
	let front = vec![
		Text(format!("{}/{}", organization.slug, project.slug))
			.class(style::CODE)
			.class("text-[var(--cloud-ink-2)]"),
		super::project::region_line(&project.region, &project.created_at),
	];
	let back = vec![
		fact_code("Slug", &project.slug),
		fact_code("Region", &project.region),
		fact("Created", &date(&project.created_at)),
		fact_code("ID", &project.id.to_string()),
	];

	TurnCard {
		id: format!("project-{}", project.slug),
		title: project.name.clone(),
		href: Some(format!("/{}/{}", organization.slug, project.slug)),
		source: crate::commands::Scope {
			host: &console.host(),
			organization: Some(&organization.slug),
			project: Some(&project.slug),
			environment: None,
		}
		.command("lk cloud project show"),
		index,
		front,
		back,
	}
	.build(console.turned)
}

/// No projects yet: a sheet with the one way in, New project, and how to
/// make an app first for someone who has none.
fn empty(console: &Console, organization: &OrganizationSummary, plan: &PlanTerms) -> Element {
	let console = *console;
	let org = &organization.slug;
	let mut lines = vec![
		Heading(1, "No projects yet").class(style::DISPLAY),
		Text(
			"A project is one app here: its environments, its deployments and what they cost. \
			 Ship one from your terminal, or make an empty one to ship to later.",
		)
		.class(style::SECONDARY),
		focus_ring(
			console.focus,
			"projects-new",
			link_button(Kind::Primary, "New project", format!("/{org}/new")),
		),
		View()
			.class("flex-col gap-2 w-full")
			.child(
				Text("Or from your terminal: make an app, connect your terminal, and launch it.")
					.class(style::SECONDARY),
			)
			.child(
				CommandBlock {
					commands: vec![
						"lk new my-app --cloud".to_owned(),
						"cd my-app".to_owned(),
						crate::commands::login(&console.host()),
						crate::commands::launch(
							&console.host(),
							(!organization.personal).then_some(org.as_str()),
						),
					],
				}
				.build(console.copied),
			),
	];

	if let PlanTerms::Known { name, includes } = plan {
		lines.push(Text(format!("{name}: {includes}.")).class(style::MUTED));
	}

	View()
		.class("flex-col items-start w-full max-w-xl")
		.test_id("projects-empty")
		.child(sheet(lines))
}
