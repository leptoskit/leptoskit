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
use super::thousands;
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
use crate::console::auth_problem;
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
					.class("flex-col gap-2")
					.child(
						View()
							.class("flex-row flex-wrap items-center gap-x-3 gap-y-1")
							.child(
								Heading(1, place.project.name.clone())
									.class(style::PAGE_TITLE)
									.class("max-w-full"),
							)
							.child(
								link(
									format!(
										"{}/{} overview",
										place.organization.slug, place.project.slug
									),
									format!("/{}/{}", place.organization.slug, place.project.slug),
								)
								.class("max-w-full"),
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
					)
					.children(nav),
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
	/// The app's users in sum, for those who see them, once something has
	/// shipped.
	pub users: Option<AppUsers>,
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
			Load::Ready(status) if status.hostname.is_some() => {
				Some(Load::of(&console.app_summary, auth_problem))
			}
			// Nothing shipped, or no word from the cluster: no app to ask.
			Load::Ready(_) | Load::Failed(_) => None,
		};

		Some(Self {
			environment: place.environment,
			status,
			users: summary.map(|summary| AppUsers {
				href: format!("/{}/{}/{}/users", route.org, route.project, route.env),
				summary,
			}),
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

	let users = page.users.as_ref().map(|users| app_users(&console, users));

	View()
		.class("grid grid-cols-1 lg:grid-cols-2 gap-4 w-full")
		.test_id("environment-overview")
		.child(running)
		.child(scale)
		.children(users)
}

/// The app's users in sum: how many, how many came and came back lately,
/// and how they sign in, which the app's `[auth]` settings decide.
fn app_users(console: &Console, users: &AppUsers) -> Element {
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
		Text(lately(summary)).class(style::BODY),
		Text(ways_in(summary)).class(style::BODY),
		Text(second_step(summary)).class(style::BODY),
		Text("The app's [auth] settings in leptoskit.toml decide how people sign in.")
			.class(style::MUTED),
	];
	let back = vec![
		fact("Accounts", &summary.accounts.to_string()),
		fact(
			&format!("Signed up, {} days", summary.days),
			&summary.signed_up.to_string(),
		),
		fact(
			&format!("Active, {} days", summary.days),
			&summary.active.to_string(),
		),
		fact("Methods", &list_or_none(summary.methods.iter().cloned())),
		fact(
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
		href: Some(users.href.clone()),
		source: "auth operator summary".to_owned(),
		index: 2,
		front,
		back,
	}
	.build(console.turned)
}

/// How many signed up and came back in the summary's days.
fn lately(summary: &AuthSummary) -> String {
	let days = summary.days;
	match (summary.signed_up, summary.active) {
		(0, 0) => format!("No one signed up or signed in in the last {days} days."),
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
			"No one signed up or signed in in the last 30 days."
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
