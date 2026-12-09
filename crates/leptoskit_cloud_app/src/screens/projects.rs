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

use crate::components::GetStarted;
use crate::components::Kind;
use crate::components::TurnCard;
use crate::components::fact;
use crate::components::fact_code;
use crate::components::focus_ring;
use crate::components::link_button;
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
		/// Its plan's terms.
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
						plan: crate::data::plan_terms(
							console.billing.plans.data().as_ref(),
							&organization.plan,
							console
								.billing
								.subscription
								.data()
								.and_then(|subscription| subscription.grant)
								.as_ref(),
							(!organization.personal).then_some(organization.name.as_str()),
						),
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
		ProjectsPage::NotFound { slug } => vec![super::no_organization(slug)],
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

	// The action is drawn 4px past the title's line above and below, so
	// the title sits where a page without one sets it.
	View()
		.class("flex-row flex-wrap items-start gap-x-3 gap-y-4")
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
			.class("-my-1")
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
		Text(format!("/{}/{}", organization.slug, project.slug))
			.class(style::CODE)
			.class("text-[var(--cloud-ink-2)] min-w-0 shrink")
			.test_id("address"),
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
		level: 2,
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

/// No projects yet: a sheet with the one way in, New project, what the
/// plan includes, and how to ship from the terminal for someone who'd
/// rather. On a phone, someone in more than one organisation switches from
/// here, as from the list.
fn empty(console: &Console, organization: &OrganizationSummary, plan: &PlanTerms) -> Element {
	let console = *console;
	let org = &organization.slug;
	let several = matches!(console.me(), Load::Ready(me) if me.organizations.len() > 1);
	let lines = vec![
		Heading(1, "No projects yet").class(style::DISPLAY),
		Text(
			"A project is one app here: its environments, its deployments and what they cost. \
			 Make an empty one now and ship to it later, or ship one from your terminal.",
		)
		.class(style::SECONDARY),
		focus_ring(
			console.focus,
			"projects-new",
			link_button(Kind::Primary, "New project", format!("/{org}/new")),
		),
		// More room above the heading than under it, so it heads the steps
		// rather than captioning what's above.
		View()
			.class("flex-col gap-3 w-full mt-4")
			.child(Heading(2, "Or from your terminal").class(style::CARD_TITLE))
			.child(
				GetStarted {
					host: console.host(),
					organization: (!organization.personal).then(|| org.clone()),
					level: 3,
					explain_launch: true,
				}
				.build(console.copied),
			),
	];
	// A team is for working with other people: a new one says how they
	// get in, where the person may invite them.
	let invite = (!organization.personal
		&& organization.role.allows(leptoskit_cloud::access::Permission::ManageMembers))
	.then(|| {
		View().child(crate::components::link(
			// The drop-in opens on General, its Members tab beside it: the
			// link names the page it opens.
			"Invite people in Organisation settings →",
			format!("/{org}/settings/organization"),
		))
	});
	let mut lines = lines;
	// The plan after the ways to start, in its own well.
	lines.push(crate::components::plan_terms(plan).class("mt-4"));
	// Then the ways on: inviting people, and on a phone, which has no
	// rail, switching to another organisation.
	let switch = several.then(|| {
		View()
			.class("flex md:hidden")
			.child(crate::components::link("Your organisations →", "/organizations"))
	});
	if invite.is_some() || switch.is_some() {
		lines.push(View().class("flex-col").children(invite).children(switch));
	}

	View()
		.class("flex-col items-start w-full")
		.test_id("projects-empty")
		.child(crate::components::wide_sheet(lines))
}
