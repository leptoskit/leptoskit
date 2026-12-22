//! One environment's pages (`docs/agents/cloud-design.md` §3): the frame
//! around them, and its overview at `/<org>/<project>/<env>`.
//!
//! The frame names the project and holds the environment switch, a row of
//! pills that keeps the page: from one environment's section to the same
//! section of another. It reads the project (`projects::project`) for its
//! environments, and stands in for the page while that loads or when the
//! address names something that isn't there. The overview reads what the
//! environment's cluster last reported (`projects::environment_status`),
//! and, for those who see the app's users, the app's users in sum through
//! the cloud's operator routes (`/auth/operator/summary`).

use leptoskit::auth::AuthSummary;
use leptoskit::native::Current;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::deployments::EnvironmentStatus;
use leptoskit_cloud::deployments::ProcessCondition;
use leptoskit_cloud::deployments::ProcessStatus;
use leptoskit_cloud::projects::EnvironmentSummary;
use leptoskit_cloud::projects::ProjectSummary;
use leptoskit_cloud::workers::SuspendReason;

use super::TerminalRow;
use super::project::Missing;
use super::project::ProjectPage;
use super::project::in_order;
use super::project::not_here;
use super::project::purpose;
use super::project::workings;
use super::thousands;
use crate::components::CommandBlock;
use crate::components::CommandLine;
use crate::components::EnvRow;
use crate::components::Environment;
use crate::components::Tone;
use crate::components::TurnCard;
use crate::components::fact;
use crate::components::fact_code;
use crate::components::focus_ring;
use crate::components::link;
use crate::console::Console;
use crate::console::Load;
use crate::console::auth_problem;
use crate::console::environment_in;
use crate::console::rpc_problem;
use crate::routes::Navigation;
use crate::routes::OrgProject;
use crate::routes::OrgProjectEnv;
use crate::routes::Route;
use crate::screens::account::date;
use crate::style;

/// What the frame shows around an environment's page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvironmentFrame {
	/// The person or the project hasn't loaded.
	Loading,
	/// The person's organisations didn't load.
	Failed(String),
	/// The project didn't load.
	ProjectFailed(String),
	/// No organisation, project or environment at this address that the
	/// person can see.
	NotFound(Missing),
	/// The environment.
	Environment(Box<Place>),
}

/// Where an environment's page is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
	/// The organisation.
	pub organization: OrganizationSummary,
	/// The project.
	pub project: ProjectSummary,
	/// Its environments, in the console's order.
	pub environments: Vec<EnvironmentSummary>,
	/// The one in the address.
	pub environment: EnvironmentSummary,
}

impl EnvironmentFrame {
	/// The frame the console's state calls for on `route`.
	#[must_use]
	pub fn read(console: &Console, route: &Route) -> Self {
		let Some((org, project, env)) = environment_in(route) else {
			return Self::NotFound(Missing {
				sentence: "There's no page at this address, or you can't see it.".to_owned(),
				label: "Your organisations →".to_owned(),
				href: "/organizations".to_owned(),
			});
		};
		let overview = OrgProject {
			org: org.to_owned(),
			project: project.to_owned(),
		};

		match ProjectPage::read(console, &overview) {
			ProjectPage::Loading => Self::Loading,
			ProjectPage::Failed(error) => Self::Failed(error),
			ProjectPage::ProjectFailed(error) => Self::ProjectFailed(error),
			ProjectPage::NotFound(missing) => Self::NotFound(missing),
			ProjectPage::Project {
				organization,
				detail,
			} => {
				let environments = in_order(&detail.environments);
				let Some(environment) = environments
					.iter()
					.find(|environment| environment.name == env)
					.cloned()
				else {
					return Self::NotFound(Missing {
						sentence: format!("{} has no environment {env}.", detail.project.name),
						label: format!("Go to {} →", detail.project.name),
						href: format!("/{org}/{project}"),
					});
				};

				Self::Environment(Box::new(Place {
					organization,
					project: detail.project,
					environments,
					environment,
				}))
			}
		}
	}
}

/// Where the environment switch's pills go from `route`: the same page of
/// each environment, with `{env}` where its name goes, or the same list from
/// one user or organization, which belongs to its own environment's app.
/// Environment names are slugs, so the name goes into the path as it is.
#[must_use]
pub fn switch_href(route: &Route) -> String {
	let Some((org, project, _)) = environment_in(route) else {
		return String::new();
	};
	let section = match route {
		Route::EnvUsers(_) | Route::EnvUser(_) => "/users",
		Route::EnvOrganizations(_) | Route::EnvOrganization(_) => "/organizations",
		_ => "",
	};

	format!("/{org}/{project}/{{env}}{section}")
}

/// The sections of an environment, each a page in the frame: the words,
/// where it is, and whether `route` is in it. The app's users and
/// organizations are for those of the team who may see them.
fn sections(route: &Route, place: &Place) -> Vec<(&'static str, String, bool)> {
	let base = format!(
		"/{}/{}/{}",
		place.organization.slug, place.project.slug, place.environment.name
	);
	let mut sections = vec![(
		"Overview",
		base.clone(),
		matches!(route, Route::OrgProjectEnv(_)),
	)];

	if place.organization.role.allows(Permission::ViewUsers) {
		sections.push((
			"App users",
			format!("{base}/users"),
			matches!(route, Route::EnvUsers(_) | Route::EnvUser(_)),
		));
		// "orgs", so the three tabs fit a 360px phone in the words their
		// names say (the page's heading spells it out).
		sections.push((
			"App orgs",
			format!("{base}/organizations"),
			matches!(
				route,
				Route::EnvOrganizations(_) | Route::EnvOrganization(_)
			),
		));
	}

	sections
}

/// The frame around `children`, an environment's page.
pub fn frame(children: Children, route: &Route, navigation: &Navigation) -> Element {
	let console = Console::get();
	let frame = EnvironmentFrame::read(&console, route);

	if matches!(frame, EnvironmentFrame::NotFound(_)) {
		super::respond_with(404);
	}

	build(&console, navigation, route, &frame, children)
}

/// The frame for `frame` on `route`, holding `children` once the
/// environment is known.
pub fn build(
	console: &Console,
	_navigation: &Navigation,
	route: &Route,
	frame: &EnvironmentFrame,
	children: Children,
) -> Element {
	let console = *console;
	let body = match frame {
		EnvironmentFrame::Loading => vec![super::loading(
			"Loading the environment",
			&["h-10 w-48", "h-11 w-full", "h-40 w-full"],
		)],
		EnvironmentFrame::Failed(error) => {
			let whoami = console.whoami;
			vec![super::load_failed("your organisations", error, move || {
				drop(whoami.refetch());
			})]
		}
		EnvironmentFrame::ProjectFailed(error) => {
			let project = console.project;
			vec![super::load_failed("the project", error, move || {
				drop(project.refetch());
			})]
		}
		EnvironmentFrame::NotFound(missing) => vec![not_here(missing)],
		EnvironmentFrame::Environment(place) => {
			let sections = sections(route, place);
			// The sections are tabs on a dashed rule, the current one in ink
			// over a coral bar lying on the rule, as the shared language marks
			// a chosen tab and as the drop-ins' tabs draw it: the bar starts
			// on the page's edge and the words sit in by the tab's padding.
			// It sits a little closer to the switcher than the page's gap: the
			// pills' and the tabs' 44px targets already leave air between.
			let nav = (sections.len() > 1).then(|| {
				View().class("flex-col -mt-2").child(
					View()
						.class(style::SECTION_TABS)
						.test_id("section-tabs")
						.role(Role::Navigation)
						.accessibility_label(format!("In {}", place.environment.name))
						.children(sections.into_iter().map(|(words, href, current)| {
							let mut item = Pressable(words)
								.href(href)
								.class(if current {
									style::SECTION_TAB_CURRENT
								} else {
									style::SECTION_TAB
								})
								.child(Text(words));

							if current {
								item = item.aria_current(Current::Page);
							}

							focus_ring(
								console.focus,
								&format!("section-{}", words.to_lowercase().replace(' ', "-")),
								item,
							)
						})),
				)
			});

			// Without the tabs (someone who can't see the app's users), no
			// empty row takes a gap of its own under the pills.
			[
				Some(
					View()
						.class("flex-col gap-3")
						.child(
							View()
								.class(style::PAGE_HEAD)
								.class("items-start")
								.child(
									Heading(1, place.environment.name.clone())
										.class(style::PAGE_TITLE)
										// Each section's heading is its own to a
										// screen reader, which lands on it after a
										// tab is chosen.
										.accessibility_label(match route {
											Route::EnvUsers(_) | Route::EnvUser(_) => {
												format!("{}: App users", place.environment.name)
											}
											Route::EnvOrganizations(_)
											| Route::EnvOrganization(_) => {
												format!(
													"{}: App organisations",
													place.environment.name
												)
											}
											_ => place.environment.name.clone(),
										}),
								)
								.child(
									Text(purpose(place.environment.kind)).class(style::SECONDARY),
								),
						)
						.child(
							EnvRow {
								environments: place
									.environments
									.iter()
									.map(|environment| Environment::named(&environment.name))
									.collect(),
								selected: Some(place.environment.name.clone()),
								href: switch_href(route),
							}
							.build(),
						),
				),
				nav,
				Some(View().class("flex-col gap-6 w-full").children(children)),
			]
			.into_iter()
			.flatten()
			.collect()
		}
	};

	View()
		.class("flex-col gap-6 w-full")
		.test_id("environment")
		.children(body)
}

/// Everything the environment's overview shows, once the frame has the
/// environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvironmentPage {
	/// The environment.
	pub environment: EnvironmentSummary,
	/// What its cluster last said.
	pub status: Load<EnvironmentStatus>,
	/// The app's users in sum, for those who see them, once something has
	/// shipped.
	pub users: Option<AppUsers>,
	/// Its organisation, which a stopped environment's words name.
	pub organization: OrganizationSummary,
	/// Whether nothing pays for more than the organisation's plan
	/// includes, once the plans are known: it's free, or granted on a cloud
	/// that sells none.
	pub free: Option<bool>,
	/// Whether this cloud takes payment for a plan, once the plans are
	/// known: without it, another plan is one its operators grant.
	pub sells: Option<bool>,
	/// Whether the person runs this cloud, so can grant a plan.
	pub operator: bool,
}

/// The overview's card of the app's users.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppUsers {
	/// The Users section.
	pub href: String,
	/// The app's sum of them.
	pub summary: Load<AuthSummary>,
}

impl EnvironmentPage {
	/// The page the console's state calls for on `route`, or `None` while
	/// the frame stands in for it.
	#[must_use]
	pub fn read(console: &Console, route: &OrgProjectEnv) -> Option<Self> {
		let EnvironmentFrame::Environment(place) =
			EnvironmentFrame::read(console, &Route::OrgProjectEnv(route.clone()))
		else {
			return None;
		};

		let status = match Load::of(&console.environment, rpc_problem) {
			// What the cluster said about this environment, not the one
			// before it.
			Load::Ready(status) if status.environment != route.env => Load::Loading,
			status => status,
		};
		let summary = match &status {
			_ if !place.organization.role.allows(Permission::ViewUsers) => None,
			Load::Loading => Some(Load::Loading),
			Load::Ready(status) if answers(status) => {
				Some(Load::of(&console.app_summary, auth_problem))
			}
			// Nothing shipped, stopped, its app failed, or no word from the
			// cluster: no app to ask.
			Load::Ready(_) | Load::Failed(_) => None,
		};
		let free = nothing_pays(console, &place.organization.plan);

		Some(Self {
			organization: place.organization,
			free,
			sells: console.billing.plans.data().map(|plans| plans.sells),
			operator: matches!(console.me(), Load::Ready(me) if me.operator),
			environment: place.environment,
			status,
			users: summary.map(|summary| AppUsers {
				href: format!("/{}/{}/{}/users", route.org, route.project, route.env),
				summary,
			}),
		})
	}
}

/// Whether the environment's app can be asked anything: it has shipped,
/// the cloud hasn't stopped it, and its `app` process hasn't failed.
#[must_use]
pub fn answers(status: &EnvironmentStatus) -> bool {
	status.hostname.is_some() && status.suspended.is_none() && !app_failed(status)
}

/// Whether nothing pays for more than `plan` includes, once the plans are
/// known: it costs nothing, or the cloud sells none, so it's granted. Once
/// that's used, the plan is used up, with no cap to raise.
#[must_use]
pub fn nothing_pays(console: &Console, plan: &str) -> Option<bool> {
	console.billing.plans.data().map(|plans| {
		plans.plans.iter().any(|offered| {
			offered.id == plan
				&& (offered.monthly == Some(0) || (!plans.sells && offered.monthly.is_some()))
		})
	})
}

/// Why the cloud stopped an environment, as its title says it after
/// "Stopped:", and its App users and App orgs tabs after "is stopped:".
/// `past` is the way past the cap the cloud names
/// (`EnvironmentStatus::past_the_cap`): only a cap that can be raised was
/// "reached"; a plan nothing pays more for, a trial or a grant a
/// subscription would replace, is used up. Without it, `free` is
/// [`nothing_pays`] for the organisation's `plan`.
#[must_use]
pub fn stop_reason(
	reason: SuspendReason,
	past: Option<leptoskit_cloud::billing::PastTheCap>,
	free: Option<bool>,
	plan: &str,
) -> String {
	use leptoskit_cloud::billing::PastTheCap;

	let used_up = || format!("{} is used up", crate::data::plan_name(plan));
	match reason {
		SuspendReason::SpendCapReached => match (past, free) {
			(Some(PastTheCap::CapRaised), _) | (None, Some(false)) => {
				"spend cap reached".to_owned()
			}
			(Some(_), _) | (None, Some(true)) => used_up(),
			(None, None) => "usage ran out".to_owned(),
		},
		SuspendReason::PlanLimitExceeded => "over the plan's limits".to_owned(),
		SuspendReason::IdleHibernation => "hibernating".to_owned(),
	}
}

/// Whether the process that serves the app's address failed.
#[must_use]
pub fn app_failed(status: &EnvironmentStatus) -> bool {
	status.processes.iter().any(|process| {
		process.name == "app" && matches!(process.state, ProcessCondition::Failed { .. })
	})
}

/// `/<org>/<project>/<env>`.
pub fn page(route: &OrgProjectEnv, navigation: &Navigation) -> Element {
	let console = Console::get();
	let page = EnvironmentPage::read(&console, route);
	view(&console, navigation, page.as_ref())
}

/// The page: what's running, and its scale.
pub fn view(
	console: &Console,
	_navigation: &Navigation,
	page: Option<&EnvironmentPage>,
) -> Element {
	let console = *console;
	let Some(page) = page else {
		return View();
	};
	let environment = &page.environment;
	let running = match &page.status {
		Load::Loading => super::loading("Loading what's running", &["h-40 w-full"]),
		Load::Failed(error) => {
			let status = console.environment;
			super::load_failed("what's running", error, move || {
				drop(status.refetch());
			})
		}
		Load::Ready(status) => running(&console, page, status),
	};
	// Whether anything has shipped: until then, "Not running yet" says how.
	let shipped = match &page.status {
		Load::Ready(status) => status.hostname.is_some(),
		Load::Loading | Load::Failed(_) => true,
	};
	// Stopped by the cloud, or with a failed process: the running card
	// carries those steps, so the terminal card doesn't repeat them, nor
	// offer what the cloud refuses while it's stopped.
	// A rollback is offered only once there is a deployment it could
	// return to, as the cloud says.
	let (suspended, failed, down, can_roll_back) = match &page.status {
		Load::Ready(status) => (
			status.suspended,
			status
				.processes
				.iter()
				.any(|process| matches!(process.state, ProcessCondition::Failed { .. })),
			app_failed(status),
			status.can_roll_back,
		),
		Load::Loading | Load::Failed(_) => (None, false, false, false),
	};

	// What a visit does to a sleeping app is news only while it runs.
	// Whether a scale set from a terminal waits for the next deployment,
	// as the cloud says; until it says, that it does.
	let pending = match &page.status {
		Load::Ready(status) => status.scale_pending,
		Load::Loading | Load::Failed(_) => true,
	};
	let scale = scale_facts(
		environment,
		shipped,
		pending,
		shipped && suspended.is_none() && !down,
	);
	let scale = TurnCard {
		id: "environment-scale".to_owned(),
		title: "Scale".to_owned(),
		about: None,
		state: None,
		level: 2,
		href: None,
		source: super::command_here(&console, None, "lk cloud env list"),
		index: 1,
		front: scale,
		lead: false,
		back: workings(environment),
	}
	.build(console.turned);

	let users = page
		.users
		.as_ref()
		.map(|users| app_users(&console, environment, users));

	// One column of cards, each across the page: what's running first, then
	// its scale as facts, so no short card sits beside a tall one.
	View()
		.class("flex-col gap-4 w-full")
		.test_id("environment-overview")
		.child(running)
		.child(scale)
		.children(users)
		.child(in_the_terminal(
			&console,
			environment,
			page.organization.role,
			match (shipped, failed) {
				(false, _) => Shipped::NotYet,
				(true, true) => Shipped::Failed,
				(true, false) => Shipped::Runs,
			},
			suspended,
			can_roll_back,
			members_above(page, suspended),
		))
}

/// Whether the stopped card above already sends this person to the
/// members, as `stopped`'s way on does for someone who can't take the
/// step, so the terminal card doesn't link them a second time.
fn members_above(page: &EnvironmentPage, suspended: Option<SuspendReason>) -> bool {
	let role = page.organization.role;
	match suspended {
		Some(SuspendReason::IdleHibernation) => !role.allows(Permission::Deploy),
		Some(SuspendReason::SpendCapReached | SuspendReason::PlanLimitExceeded) => {
			page.sells != Some(false)
				&& !role.allows(Permission::ManageBilling)
				&& !role.allows(Permission::ViewBilling)
		}
		None => false,
	}
}

/// Whether anything has shipped to an environment, and how it went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shipped {
	/// Nothing yet.
	NotYet,
	/// A release, with every process as it should be.
	Runs,
	/// A release with a failed process.
	Failed,
}

/// What's done from a terminal rather than here: logs, variables,
/// secrets, domains and going back, each as the commands that do it,
/// pointed at this environment so they run as printed. Only what `role`
/// may do is offered: a viewer or a billing member reads its logs and
/// deployments, and is told who changes the rest.
#[expect(
	clippy::too_many_lines,
	reason = "one list of commands, in the card's order, each with who may run it"
)]
fn in_the_terminal(
	console: &Console,
	environment: &EnvironmentSummary,
	role: leptoskit_cloud::access::Role,
	state: Shipped,
	suspended: Option<SuspendReason>,
	can_roll_back: bool,
	members_above: bool,
) -> Element {
	let shipped = state != Shipped::NotYet;
	let failed = state == Shipped::Failed;
	let may = |permission: Permission| role.allows(permission);
	// At the cap, the cloud refuses a deploy, a rollback and a scale
	// change until the month turns or the plan or cap changes. Over the
	// plan's limits, a scale the plan allows starts it again: its card has
	// that change, and a deploy whose scale fits does it too.
	let capped = suspended == Some(SuspendReason::SpendCapReached);
	let over = suspended == Some(SuspendReason::PlanLimitExceeded);
	let console = *console;
	let here = |command: &str| super::command_here(&console, Some(environment), command);
	let route = console.navigation().current();
	let organization = crate::shell::organization_slug(&route)
		.unwrap_or_default()
		.to_owned();
	let mut rows = Vec::new();
	// Before anything has shipped, "Not running yet" shows how to sign in, link
	// and deploy, and there are no logs or deployments to go back to yet:
	// the list is the settings the first ship will start with.
	if shipped {
		let environment = super::named(environment)
			.map_or_else(String::new, |name| format!(" --environment {name}"));
		// While the cloud has it stopped, the deploy isn't the one line a
		// phone shows; at the cap, nothing new ships at all.
		let deploy = TerminalRow::new(
			"Ship a new version from the app's folder, once it's linked",
			vec![format!("lk cloud deploy{environment}")],
		);
		// At the cap nothing new ships.
		if !capped && may(Permission::Deploy) {
			rows.push(if suspended.is_some() {
				deploy
			} else {
				deploy.pinned()
			});
		}
		// A failed process has its logs and the way back on its card.
		// Stopped, nothing writes: the last lines it wrote, from a week's
		// window (the default is the last hour, which has none), not a
		// stream that waits.
		if !failed {
			rows.push(if let Some(reason) = suspended {
				TerminalRow::new(
					// The window is said, so an empty answer reads as one
					// (the command says how to read further back).
					if reason == SuspendReason::IdleHibernation {
						"Read the last lines it logged before it hibernated, from the past week"
					} else {
						"Read the last lines it logged before it stopped, from the past week"
					},
					vec![here("lk cloud logs --since-minutes 10080")],
				)
			} else {
				TerminalRow::new("Follow its logs", vec![here("lk cloud logs --follow")])
			});
		}
	}
	let configures = may(Permission::ManageConfig);
	if configures {
		rows.extend([
			TerminalRow::new(
				"Set a variable",
				vec![here("lk cloud var set <NAME> <value>")],
			),
			TerminalRow::new(
				"Keep a secret, read from a variable in your shell",
				vec![here("lk cloud secret set <NAME> --from-env <VARIABLE>")],
			),
		]);
	}
	// A plan with no custom domains says so, and where another plan is,
	// rather than offer a command the cloud refuses.
	let plan = super::plan_of(&console, &organization);
	let domains = match plan.filter(|plan| plan.limits.custom_domains == Some(0)) {
		Some(plan) => TerminalRow {
			what: format!(
				"Custom domains come with another plan: {} has none, and the app keeps its own \
				 address.",
				plan.name
			),
			commands: Vec::new(),
			link: Some((
				"Billing →".to_owned(),
				format!("/{organization}/settings/billing"),
			)),
			danger: false,
			pinned: false,
			note: None,
		},
		None => TerminalRow::new(
			"Add a domain: it prints the DNS records to set; once they're up, verify it",
			vec![
				here("lk cloud domain add <hostname>"),
				here("lk cloud domain verify <hostname>"),
			],
		),
	};
	if configures {
		rows.push(domains);
	}
	if shipped && !failed && !capped && can_roll_back && may(Permission::Deploy) {
		rows.push(TerminalRow::new(
			"Go back to an earlier deployment that ran: find its number, then roll back",
			vec![
				here("lk cloud deployments"),
				here("lk cloud rollback <number>"),
			],
		));
	}
	// At the cap there's no rolling back, but its deployments still read.
	if shipped && capped && may(Permission::Deploy) {
		rows.push(TerminalRow::new(
			"See its deployments, the newest first",
			vec![here("lk cloud deployments")],
		));
	}
	// Over the plan's limits, its card has the scale change.
	if !capped && !over && may(Permission::ManageEnvironments) {
		rows.push(super::scale_row(
			&console,
			&organization,
			&environment.name,
			&environment.scale.app,
			(!environment.scale.services.is_empty()).then_some("app"),
			shipped,
			|command| super::command_here(&console, None, command),
		));
	}
	if super::named(environment).is_some() && may(Permission::DeleteEnvironment) {
		rows.push(TerminalRow::danger(
			format!(
				"Delete {name} with its database, files and addresses, while production and the \
				 other environments stay: type `{name}`, its name, in place of `<environment>`",
				name = environment.name
			),
			vec![super::command_here(
				&console,
				None,
				&format!(
					"lk cloud env delete {name} --confirm <environment>",
					name = environment.name
				),
			)],
		));
	}

	// Someone who only reads: what they can run, then who changes the
	// rest, and where to see who that is.
	let reads_only = !may(Permission::Deploy) && !configures;
	if reads_only {
		if shipped {
			rows.push(TerminalRow::new(
				"See its deployments, the newest first",
				vec![here("lk cloud deployments")],
			));
		} else {
			// Nothing to read yet but whether it has shipped: the command
			// that says so, and says what runs once it has.
			rows.push(TerminalRow::new(
				"See whether it has shipped, and what's running once it has",
				vec![here("lk cloud status")],
			));
		}
		rows.push(TerminalRow {
			// Who, from the rule the server refuses by.
			what: format!(
				"{} ship it and change its variables, secrets, domains and scale.",
				super::capitalised(&leptoskit_cloud::access::who_may(Permission::Deploy))
			),
			commands: Vec::new(),
			// Once, where the stopped card above hasn't linked them.
			link: (!members_above).then(|| {
				(
					"See the members and their roles in Organisation settings →".to_owned(),
					format!("/{organization}/settings/organization"),
				)
			}),
			danger: false,
			pinned: false,
			note: None,
		});
	}

	super::terminal_card(
		&console,
		"environment-terminal",
		// Stopped, nothing runs: they read what it did before.
		if reads_only && shipped && suspended == Some(SuspendReason::IdleHibernation) {
			"These work from any folder, and read what it did before it hibernated."
		} else if reads_only && shipped && suspended.is_some() {
			"These work from any folder, and read what it did before it stopped."
		} else if reads_only && shipped {
			"These work from any folder, and read what it's doing."
		} else if reads_only {
			"This works from any folder. Once it ships, the commands that read its logs and \
			 deployments are here too."
		} else if capped {
			"These work from any folder. Variables, secrets and domains take effect at the next \
			 deployment, once it can ship again."
		} else if shipped {
			"Deploy runs in the app's folder; the rest work from any folder. Variables, secrets \
			 and domains take effect at the next deployment."
		} else {
			"These work from any folder. Variables, secrets and domains take effect at the first \
			 deployment."
		},
		rows,
	)
}

/// The app's users in sum: how many, how many came and came back lately,
/// and how they sign in, which the app's `[auth]` settings decide.
fn app_users(console: &Console, environment: &EnvironmentSummary, users: &AppUsers) -> Element {
	let console = *console;
	let summary = match &users.summary {
		Load::Loading => return super::loading("Loading the app's users", &["h-40 w-full"]),
		Load::Failed(error) => {
			let query = console.app_summary;
			return super::load_failed("the app's users", error.trim_end_matches('.'), move || {
				drop(query.refetch());
			});
		}
		Load::Ready(summary) => summary,
	};
	let front = vec![
		View()
			.class("flex-row flex-wrap items-end gap-2")
			.child(Text(thousands(summary.accounts)).class(style::HERO_NUMBER))
			.child(
				Text(if summary.accounts == 1 {
					"user"
				} else {
					"users"
				})
				.class(style::SECONDARY),
			),
		crate::components::figured(&lately(summary), style::BODY, style::FIGURE_BODY),
		Text(ways_in(summary)).class(style::BODY),
		Text(second_step(summary)).class(style::BODY),
		crate::components::prose(
			"How people sign in is set by `[auth]` in `leptoskit.toml`.",
			style::MUTED,
		),
	];
	let back = vec![
		fact_code("Accounts", &summary.accounts.to_string()),
		fact_code(
			&format!("Signed up, {} days", summary.days),
			&summary.signed_up.to_string(),
		),
		fact_code(
			&format!("Active, {} days", summary.days),
			&summary.active.to_string(),
		),
		fact("Methods", &list_or_none(summary.methods.iter().cloned())),
		fact_code(
			"Providers",
			&list_or_none(summary.providers.iter().map(|provider| provider.id.clone())),
		),
		fact(
			"Second step",
			&if summary.second_step_required {
				"everyone".to_owned()
			} else if summary.second_step_roles.is_empty() {
				"optional".to_owned()
			} else {
				format!("roles: {}", summary.second_step_roles.join(", "))
			},
		),
		fact(
			"Organisations",
			if summary.organizations { "on" } else { "off" },
		),
	];

	TurnCard {
		id: "environment-users".to_owned(),
		title: "App users".to_owned(),
		about: None,
		state: None,
		level: 2,
		href: Some(users.href.clone()),
		source: super::command_here(&console, Some(environment), "lk cloud users summary"),
		index: 2,
		front,
		lead: false,
		back,
	}
	.build(console.turned)
}

/// How many signed up and came back in the summary's days.
fn lately(summary: &AuthSummary) -> String {
	let days = summary.days;
	match (summary.signed_up, summary.active) {
		(0, 0) => format!("No one signed up or signed in during the last {days} days."),
		(signed_up, active) => format!(
			"In the last {days} days, {} signed up and {} {} active.",
			thousands(signed_up),
			thousands(active),
			if active == 1 { "was" } else { "were" },
		),
	}
}

/// The ways in, in words: "People sign in with emailed codes, passkeys and
/// Google."
fn ways_in(summary: &AuthSummary) -> String {
	let ways: Vec<String> = summary
		.methods
		.iter()
		.map(|method| {
			match method.as_str() {
				"email" => "emailed codes",
				"password" => "passwords",
				"passkey" => "passkeys",
				"wallet" => "wallets",
				other => other,
			}
			.to_owned()
		})
		.chain(
			summary
				.providers
				.iter()
				.map(|provider| provider.name.clone()),
		)
		.collect();

	if ways.is_empty() {
		"No way to sign in is turned on.".to_owned()
	} else {
		format!("People sign in with {}.", and_list(&ways))
	}
}

/// Who needs a second step, in words.
fn second_step(summary: &AuthSummary) -> String {
	if summary.second_step_required {
		"Everyone needs a second step.".to_owned()
	} else if summary.second_step_roles.is_empty() {
		"A second step is up to each person.".to_owned()
	} else {
		let roles = &summary.second_step_roles;
		let list = match roles.as_slice() {
			[one] => one.clone(),
			[rest @ .., last] => format!("{} or {last}", rest.join(", ")),
			[] => String::new(),
		};
		format!(
			"People whose role is {list} need a second step; for everyone else it's up to them."
		)
	}
}

/// `a`, `a and b`, `a, b and c`.
fn and_list(items: &[String]) -> String {
	match items {
		[] => String::new(),
		[one] => one.clone(),
		[rest @ .., last] => format!("{} and {last}", rest.join(", ")),
	}
}

/// The items joined by commas, or "none".
fn list_or_none(items: impl Iterator<Item = String>) -> String {
	let items: Vec<String> = items.collect();
	if items.is_empty() {
		"none".to_owned()
	} else {
		items.join(", ")
	}
}

/// What the environment runs, as its cluster last said.
/// The environment's scale as facts, a label over each value: per process,
/// its size, how many instances, and what it does when idle; a note when it
/// was changed here since the last deployment.
fn scale_facts(
	environment: &EnvironmentSummary,
	shipped: bool,
	pending: bool,
	runs: bool,
) -> Vec<Element> {
	use leptoskit_cloud::size::Sleep;

	let scale = &environment.scale;
	let several = !scale.services.is_empty();
	let processes = std::iter::once(("app", &scale.app)).chain(
		scale
			.services
			.iter()
			.map(|(name, scale)| (name.as_str(), scale)),
	);
	// A label over its value, three across; on a phone, a label beside its
	// value, a fact a line. Each is a list item, so the pair is heard
	// together.
	let fact = |label: &str, value: Element| {
		View()
			.role(Role::ListItem)
			.class(
				"flex-row items-center sm:flex-col sm:items-start gap-x-3 gap-y-0.5 sm:min-w-[120px]",
			)
			.child(
				Text(label.to_owned())
					.class(style::LABEL)
					.class("w-24 sm:w-auto shrink-0"),
			)
			.child(value)
	};
	let mut lines: Vec<Element> = processes
		.map(|(name, process)| {
			// The label says what they are; the value is how many.
			let replicas = if process.min == 0 {
				format!("up to {}", process.max)
			} else if process.min == process.max {
				process.max.to_string()
			} else {
				format!("{}–{}", process.min, process.max)
			};
			let idle = match process.sleep {
				Sleep::Never => "Stays on",
				Sleep::WhenIdle => "Sleeps",
			};

			View()
				.class("flex-col gap-2")
				.children(several.then(|| Text(name.to_owned()).class(style::FIGURE)))
				.child(
					// Its labels share a baseline, and so do its values, though a
					// size is in mono and the others in the hand: from 640px the
					// list is a two-row grid each fact subgrids into
					// (`style::document_css`).
					View()
						.class("flex-col sm:flex-row sm:flex-wrap gap-x-8 gap-y-2")
						.role(Role::List)
						.test_id("scale-facts")
						.child(fact(
							"Size",
							Text(format!(
								"{}, {} MiB",
								process.size.name(),
								process.size.memory_mib()
							))
							.class(style::FIGURE),
						))
						.child(fact(
							"Instances",
							crate::components::figured(&replicas, style::BODY, style::FIGURE_BODY),
						))
						.child(fact("When idle", Text(idle).class(style::BODY))),
				)
		})
		.collect();

	// What sleeping costs, where it bites: nothing while asleep, and a
	// wait for the visit that wakes it. Only while it runs: stopped, or
	// before a first ship, there's nothing a visit wakes.
	if runs
		&& std::iter::once(&scale.app)
			.chain(scale.services.values())
			.any(|process| matches!(process.sleep, Sleep::WhenIdle))
	{
		lines.push(
			Text(
				"Asleep, it uses no compute, and the first visit after waits a moment while it \
				 wakes.",
			)
			.class(style::MUTED),
		);
	}

	if environment.scale_differs {
		// Changed from a terminal: news, not a problem, saying what the
		// cloud did with it, as the cloud says it. A saved scale outranks
		// `leptoskit.toml`'s until a deployment ships it; the one after
		// that takes `leptoskit.toml`'s again (`scale_kept`, the scale
		// row's words).
		let kept = super::scale_kept(&environment.name, None, &[]);
		lines.push(crate::components::status_said(
			Tone::Info,
			"Scale changed:",
			&if !shipped {
				format!("the first deployment starts at it; {kept}")
			} else if pending {
				format!("the next deployment starts at it; {kept}")
			} else if runs {
				format!("it runs at this scale now, and the next deployment keeps it; {kept}")
			} else {
				format!("it starts again at this scale, and the next deployment keeps it; {kept}")
			},
		));
	}

	lines
}

#[expect(
	clippy::too_many_lines,
	reason = "one card, top to bottom: its state, its address, its processes"
)]
fn running(console: &Console, page: &EnvironmentPage, status: &EnvironmentStatus) -> Element {
	let console = *console;
	let environment = &page.environment;
	let name = &environment.name;
	let (front, back) = match &status.hostname {
		// The first ship is offered to those who may deploy; anyone else
		// reads the state alone, and the terminal card under it says who
		// ships.
		None if !page.organization.role.allows(Permission::Deploy) => (
			vec![Text(format!("Nothing has shipped to {name} yet.")).class(style::SECONDARY)],
			vec![fact("Cluster", "none yet")],
		),
		None => (
			vec![
				Text(format!(
					"Nothing has shipped to {name} yet. In the app's folder, sign in and link it \
					 once, then deploy:"
				))
				.class(style::SECONDARY),
				CommandBlock {
					commands: first_ship_commands(&console, environment),
				}
				.build(console.copied),
			],
			vec![fact("Cluster", "none yet")],
		),
		Some(hostname) => {
			// While the cloud has it stopped, or its app is down, the
			// address answers nothing: it's said in a sentence, in the
			// state's own word, not linked, the address a figure in the
			// mono face at the sentence's size, as a value standing among
			// words is, not a chip of code.
			let silent = match status.suspended {
				Some(SuspendReason::IdleHibernation) => Some("while it's hibernating"),
				Some(_) => Some("while it's stopped"),
				None if app_failed(status) => Some("while its app is down"),
				None => None,
			};
			let mut front = vec![if let Some(silent) = silent {
				// One sentence, its lines even (`balanced`).
				View().test_id("balanced").child(
					View()
						.class("max-w-[560px] flex-row flex-wrap gap-x-1")
						.test_id("prose")
						.child(
							Text(hostname.to_owned())
								.class(style::FIGURE_INLINE)
								.test_id("address"),
						)
						.child(
							Text(crate::components::glue_last(&format!(
								" isn't answering {silent}."
							)))
							.class(style::SECONDARY),
						),
				)
			} else {
				crate::components::link_code(format!("{hostname} ↗"), format!("https://{hostname}"))
			}];
			let mut back = vec![
				status.cluster.as_deref().map_or_else(
					|| fact("Cluster", "none yet"),
					|cluster| fact_code("Cluster", cluster),
				),
				fact_code("Host", hostname),
			];

			let several = status.processes.len() > 1;
			if let Some(reason) = status.suspended {
				// Stopped by the cloud, not by its processes: why, and the
				// way on, rather than processes that read as asleep.
				front.extend(stopped(&console, page, reason, status));
				back.extend(
					status
						.processes
						.iter()
						.map(|process| fact_code(&process.name, &process.image)),
				);
			} else if status.processes.is_empty() {
				front.push(
					Text("Its cluster hasn't said what's running yet.").class(style::SECONDARY),
				);
			} else {
				// Each process is its own group, its next step with it; the
				// first that failed also offers the way back.
				let first_failed = status
					.processes
					.iter()
					.position(|process| matches!(process.state, ProcessCondition::Failed { .. }));
				front.push(
					View()
						.class("flex-col gap-3")
						.role(Role::List)
						.accessibility_label("Processes")
						.children(status.processes.iter().enumerate().map(|(index, process)| {
							View()
								.role(Role::ListItem)
								.class("flex-col gap-2")
								.child(process_line(process))
								.children(failed_logs(
									&console,
									environment,
									process,
									several,
									// Rolling back is a deploy's to make, once an
									// earlier deployment ran.
									first_failed == Some(index)
										&& status.can_roll_back && page
										.organization
										.role
										.allows(Permission::Deploy),
								))
						})),
				);
				back.extend(
					status
						.processes
						.iter()
						.map(|process| fact_code(&process.name, &process.image)),
				);
			}

			// The date in words, the time a figure.
			front.push(crate::components::figured(
				&status.reported_at.as_ref().map_or_else(
					|| "Not heard from yet.".to_owned(),
					|at| format!("Reported {}, {} UTC.", date(at), at.format("%H:%M")),
				),
				style::MUTED,
				style::FIGURE_MUTED,
			));

			(front, back)
		}
	};

	// Its title says what's true: nothing runs before a first ship, nor
	// once every process has failed.
	let failed = status
		.processes
		.iter()
		.filter(|process| matches!(process.state, ProcessCondition::Failed { .. }))
		.count();
	// The state is drawn before it too, as a status line's is.
	let (title, state) = if status.hostname.is_none() {
		("Not running yet".to_owned(), Some(Tone::Info))
	} else if let Some(reason) = status.suspended {
		match reason {
			SuspendReason::IdleHibernation => ("Hibernating".to_owned(), Some(Tone::Info)),
			reason => (
				format!(
					"Stopped: {}",
					stop_reason(
						reason,
						status.past_the_cap,
						page.free,
						&page.organization.plan
					)
				),
				Some(Tone::Bad),
			),
		}
	} else if app_failed(status) {
		// The process that serves its address is down, whatever else runs
		// or failed: the words its address line and its tabs use too.
		("Down: the app failed".to_owned(), Some(Tone::Bad))
	} else if failed > 0 && failed == status.processes.len() {
		// Nothing serves an address, and everything that ran failed.
		("Down: it failed".to_owned(), Some(Tone::Bad))
	} else if failed > 0 {
		("Partly running".to_owned(), Some(Tone::Warn))
	} else {
		("Now running".to_owned(), Some(Tone::Good))
	};

	TurnCard {
		id: "environment-running".to_owned(),
		title,
		state,
		// Its title is a state; the back is about the environment.
		about: Some((
			name.clone(),
			format!(
				"What runs in {name}, as its cluster reports it, and the command that prints it \
				 in a terminal."
			),
		)),
		level: 2,
		href: None,
		source: super::command_here(&console, Some(environment), "lk cloud status"),
		index: 0,
		front,
		// Before a first ship its sentence says how to get one running, and
		// while its address answers nothing, the sentence that says so: the
		// card's head, close under the title, as every card's lead is.
		lead: !answers(status),
		back,
	}
	.build(console.turned)
}

/// Why the cloud stopped an environment, and the way on, naming its
/// organisation and when it starts again: Billing for a plan's usage or
/// limits (or who manages it, for someone who can't), the scale command
/// for one over its plan, the wake command for one that hibernated.
#[expect(
	clippy::too_many_lines,
	reason = "one card for each reason the cloud stops an environment"
)]
fn stopped(
	console: &Console,
	page: &EnvironmentPage,
	reason: SuspendReason,
	status: &EnvironmentStatus,
) -> Vec<Element> {
	let environment = &page.environment;
	let organization = &page.organization;
	let org = &organization.name;
	let plan = crate::data::plan_name(&organization.plan);
	let until = status.reported_at.as_ref().map_or_else(
		|| "next month".to_owned(),
		|at| crate::data::next_month(&at.format("%Y-%m").to_string()),
	);
	// Its title says the state; the card says why, until when, and the
	// way on: the step itself for those who can take it (Billing's, or on
	// a cloud that takes no payment, Operator's grant for an operator),
	// Billing for those who only see it, and for anyone else, who can.
	// Where the sentence already names who (a cloud's operators, whom the
	// organisation can't list), nothing repeats it.
	let manage = organization.role.allows(Permission::ManageBilling);
	let sees_billing = organization.role.allows(Permission::ViewBilling);
	let billing = format!("/{}/settings/billing", organization.slug);
	let granted = page.sells == Some(false);
	let to_billing = || link("Plan and usage in Billing →", billing.clone());
	let onward = |step: String, who: &str| {
		if granted && page.operator {
			vec![super::billing::grant_link(
				console,
				organization,
				(
					format!("{}'s overview", environment.name),
					crate::console::project_in(&leptoskit::reactive::untrack(|| {
						console.navigation().current()
					}))
					.map_or_else(String::new, |(organization, project)| {
						format!("/{organization}/{project}/{}", environment.name)
					}),
				),
			)]
		} else if granted {
			sees_billing.then(to_billing).into_iter().collect()
		} else if manage {
			vec![link(step, billing.clone())]
		} else {
			// Who changes it, unless the sentence above already said so.
			let who = (!who.is_empty()).then(|| Text(who.to_owned()).class(style::SECONDARY));
			let then = if sees_billing {
				to_billing()
			} else {
				link(
					"See the members and their roles in Organisation settings →",
					format!("/{}/settings/organization", organization.slug),
				)
			};
			who.into_iter().chain([then]).collect()
		}
	};
	let another_plan = if page.operator {
		// Said to an operator, who can do it.
		format!("or until you or another operator grants {org} another plan")
	} else {
		format!("or until this cloud's operators grant {org} another plan")
	};
	let said = |sentence: &str| {
		crate::components::figured(sentence, style::SECONDARY, style::FIGURE_INLINE)
	};

	match reason {
		SuspendReason::SpendCapReached => {
			use leptoskit_cloud::billing::PastTheCap;
			// The way past the cap is the cloud's to say (a trial or a
			// grant on a cloud that sells is past it once a subscription
			// pays): the refusals and Billing name the same one.
			let past = status.past_the_cap.or(match page.free {
				Some(true) if granted => Some(PastTheCap::OperatorsGrant),
				Some(true) => Some(PastTheCap::PaidPlan),
				Some(false) => Some(PastTheCap::CapRaised),
				None => None,
			});
			let used_all =
				format!("{org} has used everything the {plan} plan includes this month.");
			let (why, way_on, step, who) = match past {
				Some(PastTheCap::OperatorsGrant) => (
					used_all,
					another_plan,
					format!("Change {org}'s plan in Billing →"),
					"Owners and billing members change the plan.",
				),
				Some(PastTheCap::PaidPlan) => (
					used_all,
					format!("or until {org} moves to a paid plan"),
					format!("Change {org}'s plan in Billing →"),
					"Owners and billing members change the plan.",
				),
				Some(PastTheCap::Subscription) => (
					used_all,
					"or until a subscription pays for more".to_owned(),
					format!("Subscribe to {plan} in Billing →"),
					"Owners and billing members subscribe.",
				),
				Some(PastTheCap::CapRaised) => (
					format!("{org} reached its spend cap for this month."),
					"or until the cap is raised".to_owned(),
					format!("Raise {org}'s cap in Billing →"),
					"Owners and billing members change the cap.",
				),
				None => (
					format!("{org}'s usage ran out for this month."),
					"or until its plan or cap changes".to_owned(),
					"Plan and usage in Billing →".to_owned(),
					"Owners and billing members change the plan and the cap.",
				),
			};
			std::iter::once(said(&format!(
				"{why} Nothing new ships, and its environments stay stopped until {until} {way_on}. \
				 Their data, domains and secrets are kept."
			)))
			.chain(onward(step, who))
			.collect()
		}
		SuspendReason::PlanLimitExceeded => {
			// A scale the plan allows starts it again: the scale change
			// releases it at once (a deployment whose own scale fits does
			// too). What fits is the plan's to say.
			let offered = console.billing.plans.data().and_then(|plans| {
				plans
					.plans
					.into_iter()
					.find(|offered| offered.id == organization.plan)
			});
			let allows = offered
				.as_ref()
				.and_then(|offered| super::scale_limits(&offered.limits));
			// Each process that asks for more than the plan allows, the
			// app first: `--process` names a service. Without the plan's
			// limits, the app.
			let scale = &environment.scale;
			let over_plan: Option<Vec<(&str, &leptoskit_cloud::projects::ProcessScale)>> =
				offered.as_ref().map(|offered| {
					std::iter::once(("app", &scale.app))
						.chain(
							scale
								.services
								.iter()
								.map(|(name, scale)| (name.as_str(), scale)),
						)
						.filter(|(_, scale)| super::over_plan(scale, &offered.limits))
						.collect()
				});
			// Every process fits now, but the change that brought the last
			// one within the plan couldn't start it (a deployment or a
			// restore held it then): waking it applies that scale, as the
			// server's wake does.
			if over_plan.as_ref().is_some_and(Vec::is_empty) {
				return std::iter::once(said(&format!(
					"Every process now fits what {plan} allows {org}, and it's still stopped: \
					 waking it starts it at that scale. Its data, domains and secrets are kept."
				)))
				.chain(wake_steps(console, environment, organization))
				.collect();
			}
			let over = over_plan
				.filter(|over| !over.is_empty())
				.unwrap_or_else(|| vec![("app", &scale.app)]);
			let commands: Vec<String> = over
				.iter()
				.map(|(process, scale)| {
					let fits = offered.as_ref().map_or_else(
						|| "--size xs --min 0 --max 1 --sleep when-idle".to_owned(),
						|offered| super::fitting_scale(&offered.limits, scale),
					);
					let flag = if *process == "app" {
						String::new()
					} else {
						format!(" --process {process}")
					};
					super::command_here(
						console,
						None,
						&format!(
							"lk cloud env update {name}{flag} {fits}",
							name = environment.name
						),
					)
				})
				.collect();
			let why = allows.map_or_else(
				|| {
					format!(
						"Its scale is more than {plan} allows {org}, so the cloud stopped it; its \
						 data, domains and secrets are kept."
					)
				},
				|allows| {
					format!(
						"{plan} allows {org} {allows} for each process; this environment asks for \
						 more, so the cloud stopped it. Its data, domains and secrets are kept."
					)
				},
			);
			let or_plan = if granted && page.operator {
				format!(" As one of this cloud's operators, you can also grant {org} another plan.")
			} else if granted {
				format!(" This cloud's operators can also grant {org} another plan.")
			} else if manage {
				format!(" Or move {org} to a plan that allows more.")
			} else {
				// Said to someone who can't: who can.
				format!(
					" An owner or a billing member can also move {org} to a plan that allows more."
				)
			};
			// The scale is changed by those who may change it; anyone else
			// is told who does.
			let rescales = organization.role.allows(Permission::ManageEnvironments);
			std::iter::once(crate::components::prose(
				&if rescales && !environment.scale_differs {
					format!(
						"{why} Change its scale to one {plan} allows and it starts again; a \
						 deployment that asks for one in `leptoskit.toml` starts it too.{or_plan}"
					)
				} else if rescales {
					// A scale set from a terminal outranks
					// `leptoskit.toml`'s until a deployment ships it, so
					// only a scale change starts it.
					format!(
						"{why} Change its scale to one {plan} allows and it starts again.{or_plan}"
					)
				} else {
					format!(
						"{why} It starts again once an owner, an admin or a developer changes its \
						 scale to one {plan} allows.{or_plan}"
					)
				},
				style::SECONDARY,
			))
			.chain(rescales.then(|| {
				// Several over: each is named, and what happens between
				// the commands is said.
				let names: Vec<String> = over.iter().map(|(name, _)| format!("`{name}`")).collect();
				let label = match names.as_slice() {
					// A service is named, so "its" isn't read as the
					// environment's.
					[only] if over.first().is_some_and(|(name, _)| *name != "app") => {
						format!("Change the scale of {only}, from any folder")
					}
					[] | [_] => "Change its scale, from any folder".to_owned(),
					[first, second] => format!(
						"Change the scale of {first} and {second}, both over the plan, from any \
						 folder; it stays stopped until both fit"
					),
					[rest @ .., last] => format!(
						"Change the scale of {} and {last}, each over the plan, from any folder; it \
						 stays stopped until they all fit",
						rest.join(", ")
					),
				};
				View()
					.class("flex-col gap-2")
					.child(
						View()
							.test_id("row-label")
							.child(crate::components::prose(&label, style::LABEL)),
					)
					.children(
						commands
							.into_iter()
							.map(|command| CommandLine { command }.build(console.copied)),
					)
			}))
			// Who changes the plan is said in the sentence above.
			.chain(onward(format!("Change {org}'s plan in Billing →"), ""))
			.collect()
		}
		SuspendReason::IdleHibernation => std::iter::once(said(
			"It went unused for a long time, so the cloud hibernated it. A visit won't wake it; \
			 its data, domains and secrets are kept.",
		))
		.chain(wake_steps(console, environment, organization))
		.collect(),
	}
}

/// The way to wake a stopped environment: the command, for those who may
/// run it, and for anyone else who can.
fn wake_steps(
	console: &Console,
	environment: &EnvironmentSummary,
	organization: &OrganizationSummary,
) -> Vec<Element> {
	if organization.role.allows(Permission::Deploy) {
		vec![
			View()
				.class("flex-col gap-2")
				.child(Text("Wake it").class(style::LABEL))
				.child(
					CommandLine {
						command: super::command_here(
							console,
							Some(environment),
							"lk cloud env wake",
						),
					}
					.build(console.copied),
				),
		]
	} else {
		// Who wakes it, and where to see who they are.
		vec![
			Text("Owners, admins and developers wake it.").class(style::SECONDARY),
			link(
				"See the members and their roles in Organisation settings →",
				format!("/{}/settings/organization", organization.slug),
			),
		]
	}
}

/// Under a process that failed, the next steps: its logs say why, with
/// the command that follows them (for that process, when there are
/// several), and, under the first that failed, the way back to a
/// deployment that ran.
fn failed_logs(
	console: &Console,
	environment: &EnvironmentSummary,
	process: &ProcessStatus,
	several: bool,
	way_back: bool,
) -> Option<Element> {
	if !matches!(process.state, ProcessCondition::Failed { .. }) {
		return None;
	}

	// Its last lines rather than a follow: a follow starts at the last
	// hour, and the failure may be older than that. A day reaches it, and
	// the command prints the newest lines in the window.
	let command = if several {
		format!(
			"lk cloud logs --since-minutes 1440 --process {}",
			process.name
		)
	} else {
		"lk cloud logs --since-minutes 1440".to_owned()
	};
	let here = |command: &str| super::command_here(console, Some(environment), command);
	let step = |label: &str, commands: Vec<String>| {
		View()
			.class("flex-col gap-2")
			.child(Text(label.to_owned()).class(style::LABEL))
			.children(
				commands
					.into_iter()
					.map(|command| CommandLine { command }.build(console.copied)),
			)
	};

	Some(
		View()
			// Under the process's name past its icon; on a phone the
			// commands take the card's width, as every well there does.
			.class("flex-col gap-3 sm:pl-[22px]")
			.test_id("failed-logs")
			.child(step(
				"Its last lines from the past day say why",
				vec![here(&command)],
			))
			.children(way_back.then(|| {
				step(
					"To go back to an earlier deployment that ran, find its number, then roll back",
					vec![
						here("lk cloud deployments"),
						here("lk cloud rollback <number>"),
					],
				)
			})),
	)
}

/// A process's state, with its icon: the process's name (in mono) and
/// its state in the state's colour, what that means in the quieter ink,
/// as `✓ app ready: 2 of 2 instances`.
fn process_line(process: &ProcessStatus) -> Element {
	let instances = |count: u32| if count == 1 { "instance" } else { "instances" };
	let (tone, state, rest) = match &process.state {
		ProcessCondition::Ready => (
			Tone::Good,
			"ready:",
			format!(
				"{} of {} {}",
				process.ready,
				process.desired,
				instances(process.desired)
			),
		),
		ProcessCondition::Sleeping => (
			Tone::Info,
			"asleep:",
			"the next request wakes it".to_owned(),
		),
		ProcessCondition::Pending => (
			Tone::Info,
			"starting:",
			format!(
				"{} of {} {} ready",
				process.ready,
				process.desired,
				instances(process.desired)
			),
		),
		ProcessCondition::Failed { reason } => (
			Tone::Bad,
			"failed:",
			crate::screens::billing::lower_first(reason.trim().trim_end_matches('.')),
		),
	};

	let restarts = match process.restarts {
		0 => String::new(),
		1 => " (restarted once)".to_owned(),
		count => format!(" (restarted {count} times)"),
	};

	crate::components::status_lead(
		tone,
		vec![
			Text(process.name.clone()).class(style::STATE_CODE),
			Text(format!(" {state}")).class(style::STATE_WORDS),
		],
		crate::components::figured(
			&format!("{rest}{restarts}."),
			style::SECONDARY,
			style::FIGURE_INLINE,
		),
	)
}

/// The commands that ship the app in a folder to `environment`, on the
/// page's project and this cloud.
#[must_use]
pub fn deploy_commands(console: &Console, environment: &EnvironmentSummary) -> Vec<String> {
	let navigation = console.navigation();
	let route = leptoskit::reactive::untrack(|| navigation.current());
	let (organization, project) =
		crate::console::project_in(&route).unwrap_or(("<organisation>", "<project>"));

	crate::commands::deploy(
		&console.host(),
		organization,
		project,
		super::named(environment),
	)
}

/// [`deploy_commands`] after signing the terminal in, for an environment
/// nothing has shipped to yet.
#[must_use]
pub fn first_ship_commands(console: &Console, environment: &EnvironmentSummary) -> Vec<String> {
	std::iter::once(crate::commands::login(&console.host()))
		.chain(deploy_commands(console, environment))
		.collect()
}

#[cfg(test)]
mod tests {
	use leptoskit::auth::ProviderInfo;

	use super::*;

	fn summary() -> AuthSummary {
		AuthSummary {
			accounts: 1,
			signed_up: 0,
			active: 0,
			days: 30,
			methods: Vec::new(),
			providers: Vec::new(),
			second_step_required: false,
			second_step_roles: Vec::new(),
			organizations: false,
		}
	}

	#[test]
	fn the_users_card_says_how_many_came_lately() {
		assert_eq!(
			lately(&summary()),
			"No one signed up or signed in during the last 30 days."
		);
		assert_eq!(
			lately(&AuthSummary {
				signed_up: 1,
				active: 1,
				..summary()
			}),
			"In the last 30 days, 1 signed up and 1 was active."
		);
		assert_eq!(
			lately(&AuthSummary {
				signed_up: 0,
				active: 12_000,
				..summary()
			}),
			"In the last 30 days, 0 signed up and 12,000 were active."
		);
	}

	#[test]
	fn the_users_card_names_the_ways_in() {
		assert_eq!(ways_in(&summary()), "No way to sign in is turned on.");
		assert_eq!(
			ways_in(&AuthSummary {
				methods: vec!["password".to_owned()],
				..summary()
			}),
			"People sign in with passwords."
		);
		assert_eq!(
			ways_in(&AuthSummary {
				methods: vec!["email".to_owned(), "wallet".to_owned()],
				providers: vec![
					ProviderInfo {
						id: "github".to_owned(),
						name: "GitHub".to_owned(),
					},
					ProviderInfo {
						id: "google".to_owned(),
						name: "Google".to_owned(),
					},
				],
				..summary()
			}),
			"People sign in with emailed codes, wallets, GitHub and Google."
		);
	}

	#[test]
	fn the_users_card_says_who_needs_a_second_step() {
		assert_eq!(
			second_step(&summary()),
			"A second step is up to each person."
		);
		assert_eq!(
			second_step(&AuthSummary {
				second_step_required: true,
				second_step_roles: vec!["admin".to_owned()],
				..summary()
			}),
			"Everyone needs a second step."
		);
		assert_eq!(
			second_step(&AuthSummary {
				second_step_roles: vec![
					"owner".to_owned(),
					"admin".to_owned(),
					"billing".to_owned()
				],
				..summary()
			}),
			"People whose role is owner, admin or billing need a second step; for everyone else \
			 it's up to them."
		);
	}
}
