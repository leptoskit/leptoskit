//! One environment's pages (`docs/agents/cloud-design.md` §3): the frame
//! around them, and its overview at `/<org>/<project>/<env>`.
//!
//! The frame names the project and holds the environment switch, a row of
//! pills that keeps the page: from one environment's section to the same
//! section of another. It reads the project (`projects::project`) for its
//! environments, and stands in for the page while that loads or when the
//! address names something that isn't there. The overview reads what the
//! environment's cluster last reported (`projects::environment_status`).

use leptoskit::native::Current;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::deployments::EnvironmentStatus;
use leptoskit_cloud::deployments::ProcessCondition;
use leptoskit_cloud::deployments::ProcessStatus;
use leptoskit_cloud::projects::EnvironmentKind;
use leptoskit_cloud::projects::EnvironmentSummary;
use leptoskit_cloud::projects::ProjectSummary;

use super::project::Missing;
use super::project::ProjectPage;
use super::project::in_order;
use super::project::not_here;
use super::project::purpose;
use super::project::scale_lines;
use super::project::workings;
use crate::components::CommandBlock;
use crate::components::EnvRow;
use crate::components::Environment;
use crate::components::Tone;
use crate::components::TurnCard;
use crate::components::focus_ring;
use crate::components::link;
use crate::components::status_word;
use crate::console::Console;
use crate::console::Load;
use crate::console::environment_in;
use crate::console::rpc_problem;
use crate::routes::Navigation;
use crate::routes::OrgProject;
use crate::routes::OrgProjectEnv;
use crate::routes::Route;
use crate::screens::account::date;
use crate::screens::projects::fact;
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
						label: format!("{} overview →", detail.project.name),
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
			"Users",
			format!("{base}/users"),
			matches!(route, Route::EnvUsers(_) | Route::EnvUser(_)),
		));
		sections.push((
			"Organisations",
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
			let nav = (sections.len() > 1).then(|| {
				View()
					.class("flex-row flex-wrap items-center gap-1")
					.role(Role::Navigation)
					.accessibility_label(format!("In {}", place.environment.name))
					.children(sections.into_iter().map(|(words, href, current)| {
						let mut item = Pressable(words)
							.href(href)
							.class(if current {
								style::RAIL_ITEM_CURRENT
							} else {
								style::RAIL_ITEM
							})
							.child(Text(words));

						if current {
							item = item.aria_current(Current::Page);
						}

						focus_ring(
							console.focus,
							&format!("section-{}", words.to_lowercase()),
							item,
						)
					}))
			});

			vec![
				View()
					.class("flex-col gap-3")
					.child(
						View()
							.class("flex-col gap-1")
							.child(Heading(1, place.project.name.clone()).class(style::PAGE_TITLE))
							.child(link(
								format!(
									"{}/{} overview",
									place.organization.slug, place.project.slug
								),
								format!("/{}/{}", place.organization.slug, place.project.slug),
							)),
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
				nav.unwrap_or_else(View),
				View().class("flex-col gap-6 w-full").children(children),
			]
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

		Some(Self {
			environment: place.environment,
			status: match Load::of(&console.environment, rpc_problem) {
				// What the cluster said about this environment, not the one
				// before it.
				Load::Ready(status) if status.environment != route.env => Load::Loading,
				status => status,
			},
		})
	}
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
		Load::Ready(status) => running(&console, environment, status),
	};
	let mut scale = vec![Text(purpose(environment.kind)).class(style::SECONDARY)];
	scale.extend(scale_lines(environment));
	let scale = TurnCard {
		id: "environment-scale".to_owned(),
		title: "Scale".to_owned(),
		href: None,
		source: "projects::project".to_owned(),
		index: 1,
		front: scale,
		back: workings(environment),
	}
	.build(console.turned);

	View()
		.class("grid grid-cols-1 lg:grid-cols-2 gap-4 w-full")
		.test_id("environment-overview")
		.child(running)
		.child(scale)
}

/// What the environment runs, as its cluster last said.
fn running(
	console: &Console,
	environment: &EnvironmentSummary,
	status: &EnvironmentStatus,
) -> Element {
	let console = *console;
	let name = &environment.name;
	let (front, back) = match &status.hostname {
		None => (
			vec![
				Text(format!("Nothing has shipped to {name} yet.")).class(style::BODY),
				CommandBlock::one(deploy_command(environment)).build(console.copied),
			],
			vec![fact("Cluster", "not placed yet")],
		),
		Some(hostname) => {
			let mut front = vec![link(format!("{hostname} ↗"), format!("https://{hostname}"))];
			let mut back = vec![
				fact(
					"Cluster",
					status.cluster.as_deref().unwrap_or("not placed yet"),
				),
				fact("Host", hostname),
			];

			if status.processes.is_empty() {
				front.push(
					Text("Its cluster hasn't said what's running yet.").class(style::SECONDARY),
				);
			} else {
				front.push(
					View()
						.class("flex-col gap-1")
						.role(Role::List)
						.accessibility_label("Processes")
						.children(status.processes.iter().map(|process| {
							View().role(Role::ListItem).child(process_line(process))
						})),
				);
				back.extend(
					status
						.processes
						.iter()
						.map(|process| fact(&process.name, &process.image)),
				);
			}

			front.push(
				Text(status.reported_at.as_ref().map_or_else(
					|| "Not heard from yet.".to_owned(),
					|at| format!("Reported {}, {} UTC.", date(at), at.format("%H:%M")),
				))
				.class(style::MUTED),
			);

			(front, back)
		}
	};

	TurnCard {
		id: "environment-running".to_owned(),
		title: "Now running".to_owned(),
		href: None,
		source: "projects::environment_status".to_owned(),
		index: 0,
		front,
		back,
	}
	.build(console.turned)
}

/// A process's state in words, with its icon: `✓ app: 2 of 2 ready`.
fn process_line(process: &ProcessStatus) -> Element {
	let name = &process.name;
	let (tone, words) = match &process.state {
		ProcessCondition::Ready => (
			Tone::Good,
			format!("{name}: {} of {} ready", process.ready, process.desired),
		),
		ProcessCondition::Sleeping => (
			Tone::Info,
			format!("{name}: asleep; the next request wakes it"),
		),
		ProcessCondition::Pending => (Tone::Info, format!("{name}: starting")),
		ProcessCondition::Failed { reason } => (Tone::Bad, format!("{name}: failed. {reason}")),
	};

	let restarts = match process.restarts {
		0 => String::new(),
		1 => " · restarted once".to_owned(),
		count => format!(" · restarted {count} times"),
	};

	status_word(tone, format!("{words}{restarts}"))
}

/// The command that ships to `environment`.
#[must_use]
pub fn deploy_command(environment: &EnvironmentSummary) -> String {
	match environment.kind {
		EnvironmentKind::Production => "lk deploy".to_owned(),
		EnvironmentKind::Staging | EnvironmentKind::Preview => {
			format!("lk cloud deploy --environment {}", environment.name)
		}
	}
}
