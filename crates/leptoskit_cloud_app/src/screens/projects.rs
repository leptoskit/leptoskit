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
#[expect(
	clippy::large_enum_variant,
	reason = "read once for each draw and never kept in a list"
)]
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
						)
						.for_operator(me.operator, &organization.name),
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
							View()
								.role(Role::ListItem)
								.child(card(&console, organization, project, index).class("flex-1"))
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
						.child(crate::components::link(
							"Your organisations →",
							"/organizations",
						))
				})),
		)
		.children(
			organization
				.filter(|organization| {
					organization
						.role
						.allows(leptoskit_cloud::access::Permission::CreateProject)
				})
				.map(|organization| {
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
				}),
		)
}

fn card(
	console: &Console,
	organization: &OrganizationSummary,
	project: &ProjectSummary,
	index: usize,
) -> Element {
	let console = *console;
	let front = vec![
		// Seen as a path; heard as what it is, as the project page says it.
		View()
			.class("flex-row min-w-0 shrink")
			.child(Text("Address: ").test_id("spoken"))
			.child(
				Text(format!("/{}/{}", organization.slug, project.slug))
					.class(style::SLUG_PATH)
					.class("min-w-0 shrink")
					.test_id("address"),
			),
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
		mark: Some(crate::components::avatar(
			crate::components::Subject::Logo,
			&project.name,
			project.picture.as_deref(),
			32,
		)),
		title: project.name.clone(),
		about: None,
		state: None,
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
		lead: false,
		back,
	}
	.build(console.turned)
}

/// No projects yet: a sheet in Welcome's order, so a first run reads the
/// same wherever it starts: the steps from the terminal, which is where an
/// app ships from, then what the plan includes, then the other way in, an
/// empty project made here. On a phone, someone in more than one
/// organisation switches from here, as from the list.
fn empty(console: &Console, organization: &OrganizationSummary, plan: &PlanTerms) -> Element {
	let console = *console;
	let org = &organization.slug;
	let several = matches!(console.me(), Load::Ready(me) if me.organizations.len() > 1);
	// Someone who can't make projects is told who does, rather than shown
	// steps the cloud would refuse.
	if !organization
		.role
		.allows(leptoskit_cloud::access::Permission::CreateProject)
	{
		let members = super::members_link(organization);
		// The plan is the team's business: a contributor sees neither it nor
		// the bill.
		let plan = members
			.is_some()
			.then(|| crate::components::plan_terms(plan));
		let mut lines = vec![
			View()
				.class("flex-col gap-2")
				.child(Heading(1, "No projects yet").class(style::DISPLAY))
				.child(
					Text(if members.is_some() {
						format!(
							"A project is one app here: its environments, its deployments and \
							 what they cost. Owners, admins and developers make them in {}; \
							 once they do, they show here.",
							organization.name
						)
					} else {
						// A contributor sees only what they're given.
						format!(
							"As a contributor in {}, you see the projects you're given a role \
							 on, and none has been given to you yet. Its owners and admins, \
							 and a project's own admins, give them.",
							organization.name
						)
					})
					.class(style::SECONDARY),
				),
			View()
				.class("flex-col gap-1")
				.children(members.map(|(words, href)| crate::components::link(words, href)))
				// A phone has no rail: the way to another organisation,
				// as the creator's page ends with it.
				.children(several.then(|| {
					View()
						.class("flex md:hidden")
						.child(crate::components::link(
							"Your organisations →",
							"/organizations",
						))
				})),
		];
		lines.extend(plan);
		return View()
			.class("flex-col items-start w-full")
			.test_id("projects-empty")
			.child(crate::components::wide_sheet(lines));
	}
	let lines = vec![
		View()
			.class("flex-col gap-2")
			.child(Heading(1, "No projects yet").class(style::DISPLAY))
			.child(
				Text(
					"A project is one app here: its environments, its deployments and what they \
					 cost. Ship one from your terminal, or make an empty one now and ship to it \
					 later.",
				)
				.class(style::SECONDARY),
			)
			// A phone has no rail with New project, and the steps run a
			// screen or two: the empty project is a tap from the top there,
			// and closes the sheet from 768px.
			.child(
				View()
					.class("flex md:hidden")
					.child(crate::components::link(
						"Start with an empty project →",
						format!("/{org}/new"),
					)),
			),
		crate::components::sheet_rule(),
		GetStarted {
			host: console.host(),
			organization: (!organization.personal).then(|| org.clone()),
			level: 2,
			explain_launch: true,
		}
		.build(console.copied),
	];
	// A project often starts as someone's own, before there's a team to give
	// it to.
	let bring = (!organization.personal)
		.then(|| match console.me() {
			Load::Ready(me) => me.organizations.into_iter().find(|own| own.personal),
			_ => None,
		})
		.flatten()
		.map(|own| {
			crate::components::link(
				"Have a project of your own already? Move it here from its Settings →",
				format!("/{}", own.slug),
			)
		});
	// A team is for working with other people: a new one says how they
	// get in, where the person may invite them.
	let invite = (!organization.personal
		&& organization
			.role
			.allows(leptoskit_cloud::access::Permission::ManageMembers))
	.then(|| {
		crate::components::link(
			// The drop-in opens on General, its Members tab beside it: the
			// link names the page it opens.
			"Invite people in Organisation settings →",
			format!("/{org}/settings/organization"),
		)
	});

	let mut lines = lines;
	// The plan after the steps, on its own card, as on Welcome; an operator
	// of a cloud that takes no payment is linked to the grant it names, as
	// Billing links it.
	let grant = (plan.sells == Some(false) && plan.operator).then(|| {
		super::billing::grant_link(
			&console,
			organization,
			(
				format!("{}'s projects", organization.name),
				format!("/{org}"),
			),
		)
	});
	lines.push(crate::components::plan_terms_and(
		plan,
		grant.into_iter().collect(),
	));
	// Then the other ways in, and the ways on: inviting people, and on a
	// phone, which has no rail, switching to another organisation.
	let switch = several.then(|| {
		View()
			.class("flex md:hidden")
			.child(crate::components::link(
				"Your organisations →",
				"/organizations",
			))
	});
	lines.push(
		// A little room between links, so one that wraps keeps apart from
		// its neighbours.
		View()
			.class("flex-col gap-1")
			.child(
				View()
					.class("hidden md:flex")
					.child(crate::components::link(
						"Or start with an empty project →",
						format!("/{org}/new"),
					)),
			)
			.children(bring)
			.children(invite)
			.children(switch),
	);

	View()
		.class("flex-col items-start w-full")
		.test_id("projects-empty")
		.child(crate::components::wide_sheet(lines))
}
