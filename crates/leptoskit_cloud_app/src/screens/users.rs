//! An environment's users and organizations: the app's own, which live in
//! its database (`docs/agents/cloud-hosted-auth.md`).
//!
//! Each page is one of `leptoskit_auth_ui`'s operator screens, the ones an
//! app's admin uses, reading and changing the app through the cloud's
//! operator routes for the environment
//! ([`operator_routes`](leptoskit_cloud::users::operator_routes)). The
//! control plane passes each call on to the app's own auth, after checking
//! the person's role and a recent sign-in, and writes its audit log first.
//!
//! Signing in as one of the app's users asks why: in production it waits for
//! an answer, elsewhere it goes on without one. An environment with nothing
//! shipped has no users to show, so its pages say how to ship instead of
//! asking the app.

use leptoskit::auth::Account;
use leptoskit::auth::Organization;
use leptoskit::auth_ui::operator;
use leptoskit::auth_ui::operator::AskWhy;
use leptoskit::db::Id;
use leptoskit::prelude::*;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::access::ProjectRole;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::projects::EnvironmentKind;
use leptoskit_cloud::projects::EnvironmentSummary;
use leptoskit_cloud::users::operator_routes;

use super::environment::EnvironmentFrame;
use super::environment::first_ship_commands;
use crate::components::CommandBlock;
use crate::components::ICON_ACCOUNT;
use crate::components::ICON_PEOPLE;
use crate::components::notice;
use crate::console::AppAuth;
use crate::console::Console;
use crate::console::Load;
use crate::console::rpc_problem;
use crate::routes::EnvOrganization;
use crate::routes::EnvOrganizations;
use crate::routes::EnvUser;
use crate::routes::EnvUsers;
use crate::routes::Navigation;
use crate::routes::Route;
use crate::style;

/// What an environment's users or organizations page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Section {
	/// The frame stands in for the page: it's loading, or not there.
	Hidden,
	/// The person's role doesn't see the app's users.
	NotAllowed {
		/// The organisation, for the link to who can.
		organization: OrganizationSummary,
		/// The project's name.
		project: String,
		/// What the person is on it.
		role: ProjectRole,
		/// The environment's name, for the way back to its overview.
		environment: String,
	},
	/// What the environment runs hasn't loaded.
	Loading,
	/// Nothing has shipped to it, so there are no users to show.
	NotShipped(EnvironmentSummary),
	/// Its release doesn't take the cloud's calls yet: it needs `[auth]` and
	/// `auth-platform`, which is optional setup, not an outage.
	OptionalSetup(EnvironmentSummary),
	/// The app's users didn't load for another reason, such as an
	/// authorization refusal or an app that didn't answer.
	Failed(String),
	/// Its app can't be asked: the cloud stopped it (its organisation's
	/// usage, its plan's limits, or hibernation), or, when `failed`, its
	/// `app` process failed.
	Stopped {
		/// The environment.
		environment: EnvironmentSummary,
		/// Whether its app failed, rather than the cloud stopping it.
		failed: bool,
		/// Whether the cloud hibernated it, unused, rather than stopping
		/// it for its plan.
		hibernating: bool,
		/// Why the cloud stopped it, as the overview's title says it
		/// (`environment::stop_reason`), when it did.
		why: Option<String>,
	},
	/// The app's users, through the cloud's routes.
	Ready(Reach),
}

/// How the console reaches an environment's app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
	/// The cloud's operator routes for the environment.
	pub routes: String,
	/// The environment.
	pub environment: EnvironmentSummary,
	/// Whether the person may change the app's users here: owners and
	/// admins anywhere, developers outside production.
	pub changes: bool,
}

impl Section {
	/// The section the console's state calls for on `route`.
	#[must_use]
	pub fn read(console: &Console, route: &Route) -> Self {
		let EnvironmentFrame::Environment(place) = EnvironmentFrame::read(console, route) else {
			return Self::Hidden;
		};
		let role = place.project.role;

		if !role.allows(Permission::ViewUsers) {
			return Self::NotAllowed {
				organization: place.organization,
				project: place.project.name,
				role,
				environment: place.environment.name.clone(),
			};
		}

		let production = place.environment.kind == EnvironmentKind::Production;
		let changes = role.allows(if production {
			Permission::ManageProductionUsers
		} else {
			Permission::ManageUsers
		});

		match Load::of(&console.environment, rpc_problem) {
			Load::Loading => Self::Loading,
			// What the cluster said about this environment, not the one
			// before it.
			Load::Ready(status) if status.environment != place.environment.name => Self::Loading,

			Load::Ready(status) if status.hostname.is_none() => Self::NotShipped(place.environment),

			Load::Ready(status) if let Some(reason) = status.suspended => Self::Stopped {
				environment: place.environment,
				failed: false,
				hibernating: reason == leptoskit_cloud::workers::SuspendReason::IdleHibernation,
				why: Some(super::environment::stop_reason(
					reason,
					status.past_the_cap,
					super::environment::nothing_pays(console, &place.organization.plan),
					&place.organization.plan,
				)),
			},

			Load::Ready(status) if super::environment::app_failed(&status) => Self::Stopped {
				environment: place.environment,
				failed: true,
				hibernating: false,
				why: None,
			},

			// When the status didn't load, the app may still answer: ask it.
			Load::Ready(_) | Load::Failed(_) => match AppAuth::of(&console.app_summary) {
				AppAuth::Loading => Self::Loading,
				AppAuth::OptionalSetup => Self::OptionalSetup(place.environment),
				AppAuth::Failed(error) => Self::Failed(error),
				AppAuth::Ready(_) => Self::Ready(Reach {
					routes: operator_routes(
						&place.organization.slug,
						&place.project.slug,
						&place.environment.name,
					),
					environment: place.environment,
					changes,
				}),
			},
		}
	}
}

/// `/<org>/<project>/<env>/users`.
pub fn users(route: &EnvUsers, _navigation: &Navigation) -> Element {
	let console = Console::get();
	let section = Section::read(&console, &Route::EnvUsers(route.clone()));
	let route = route.clone();

	view(&console, &section, Kind::Users, move |reach| {
		let navigation = console.navigation();
		let route = route.clone();
		operator::Users::new()
			.routes(reach.routes.clone())
			.on_open(move |account| {
				navigation.navigate(Route::EnvUser(EnvUser {
					org: route.org.clone(),
					project: route.project.clone(),
					env: route.env.clone(),
					user: account.to_string(),
				}));
			})
			.into_view()
	})
}

/// `/<org>/<project>/<env>/users/<user>`.
pub fn user(route: &EnvUser, _navigation: &Navigation) -> Element {
	let console = Console::get();
	let section = Section::read(&console, &Route::EnvUser(route.clone()));
	let Ok(account) = route.user.parse::<Id<Account>>() else {
		return missing(&section, &format!("There's no user {} here.", route.user));
	};
	let route = route.clone();

	view(&console, &section, Kind::Users, move |reach| {
		let navigation = console.navigation();
		let to_list = {
			let navigation = navigation.clone();
			let route = route.clone();
			move || {
				navigation.navigate(Route::EnvUsers(EnvUsers {
					org: route.org.clone(),
					project: route.project.clone(),
					env: route.env.clone(),
				}));
			}
		};
		let to_organization = {
			let route = route.clone();
			move |organization: Id<Organization>| {
				navigation.navigate(Route::EnvOrganization(EnvOrganization {
					org: route.org.clone(),
					project: route.project.clone(),
					env: route.env.clone(),
					organization: organization.to_string(),
				}));
			}
		};

		operator::User::new(account)
			.routes(reach.routes.clone())
			.ask_why(ask_why(&reach.environment))
			.on_deleted(to_list)
			.on_organization(to_organization)
			.into_view()
	})
}

/// `/<org>/<project>/<env>/organizations`.
pub fn organizations(route: &EnvOrganizations, _navigation: &Navigation) -> Element {
	let console = Console::get();
	let section = Section::read(&console, &Route::EnvOrganizations(route.clone()));
	let route = route.clone();

	view(&console, &section, Kind::Organisations, move |reach| {
		let navigation = console.navigation();
		let route = route.clone();
		operator::Organizations::new()
			.routes(reach.routes.clone())
			.on_open(move |organization| {
				navigation.navigate(Route::EnvOrganization(EnvOrganization {
					org: route.org.clone(),
					project: route.project.clone(),
					env: route.env.clone(),
					organization: organization.to_string(),
				}));
			})
			.into_view()
	})
}

/// `/<org>/<project>/<env>/organizations/<organization>`.
pub fn organization(route: &EnvOrganization, _navigation: &Navigation) -> Element {
	let console = Console::get();
	let section = Section::read(&console, &Route::EnvOrganization(route.clone()));
	let Ok(organization) = route.organization.parse::<Id<Organization>>() else {
		return missing(
			&section,
			&format!("There's no organisation {} here.", route.organization),
		);
	};
	let route = route.clone();

	view(&console, &section, Kind::Organisations, move |reach| {
		let navigation = console.navigation();
		let to_list = {
			let navigation = navigation.clone();
			let route = route.clone();
			move || {
				navigation.navigate(Route::EnvOrganizations(EnvOrganizations {
					org: route.org.clone(),
					project: route.project.clone(),
					env: route.env.clone(),
				}));
			}
		};
		let to_user = {
			let route = route.clone();
			move |account: Id<Account>| {
				navigation.navigate(Route::EnvUser(EnvUser {
					org: route.org.clone(),
					project: route.project.clone(),
					env: route.env.clone(),
					user: account.to_string(),
				}));
			}
		};

		operator::Organization::new(organization)
			.routes(reach.routes.clone())
			.on_deleted(to_list)
			.on_account(to_user)
			.into_view()
	})
}

/// Whether signing in as one of `environment`'s users asks why: production
/// waits for an answer, which its audit log and the user's activity keep.
#[must_use]
pub fn ask_why(environment: &EnvironmentSummary) -> AskWhy {
	match environment.kind {
		EnvironmentKind::Production => AskWhy::Required,
		EnvironmentKind::Staging | EnvironmentKind::Preview => AskWhy::Optional,
	}
}

/// Which of the app's own lists a page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	/// The people who sign in to the app.
	Users,
	/// The organisations they make in it.
	Organisations,
}

/// The setup card for an app whose live release doesn't take the cloud's
/// calls yet, on its users or organisations page and the overview's App users
/// card: what to turn on, and how to ship it again. It's optional, so it says
/// the app keeps running and never uses the problem colours.
#[must_use]
pub(crate) fn optional_setup(
	console: &Console,
	environment: &EnvironmentSummary,
	kind: Kind,
) -> Element {
	let environment_name = &environment.name;
	let (title, sentence) = match kind {
		Kind::Users => (
			"App users are optional",
			format!(
				"This release doesn't connect {environment_name}'s users to the console yet, and \
				 the app keeps running as it is. To list and manage its users here, add `[auth]` \
				 to `leptoskit.toml`, turn on the `auth-platform` feature of `leptoskit` in the \
				 server crate, and deploy again:"
			),
		),
		Kind::Organisations => (
			"App organisations are optional",
			format!(
				"This release doesn't connect {environment_name}'s organisations to the console \
				 yet, and the app keeps running as it is. To list and manage them here, add \
				 `[auth]` and `[auth.organizations]` to `leptoskit.toml`, turn on the \
				 `auth-platform` and `auth-organizations` features of `leptoskit` in the server \
				 crate, and deploy again:"
			),
		),
	};

	View()
		.class(style::CARD)
		.test_id("optional-setup")
		.child(super::empty_mark(match kind {
			Kind::Users => ICON_ACCOUNT,
			Kind::Organisations => ICON_PEOPLE,
		}))
		.child(
			View()
				.class(style::CARD_HEAD)
				.child(Heading(2, title).class(style::CARD_TITLE))
				.child(crate::components::prose(&sentence, style::SECONDARY)),
		)
		.child(
			CommandBlock {
				commands: vec![super::command_here(
					console,
					Some(environment),
					"lk cloud deploy",
				)],
			}
			.build(console.copied),
		)
}

/// The overview of `environment` in the project the page is in.
fn overview_of(console: &Console, environment: &str) -> String {
	let navigation = console.navigation();
	let route = leptoskit::reactive::untrack(|| navigation.current());
	crate::console::project_in(&route).map_or_else(String::new, |(organization, project)| {
		format!("/{organization}/{project}/{environment}")
	})
}

/// The page for `section`, with `screen` drawing the app's own once the
/// console can reach it.
#[expect(
	clippy::too_many_lines,
	reason = "one page, top to bottom, for each of its sections"
)]
pub fn view(
	console: &Console,
	section: &Section,
	kind: Kind,
	screen: impl FnOnce(&Reach) -> Element,
) -> Element {
	let console = *console;

	let body = match section {
		Section::Hidden => Vec::new(),
		Section::NotAllowed {
			organization,
			project,
			role,
			environment,
		} => {
			let what = match kind {
				Kind::Users => "users",
				Kind::Organisations => "organisations",
			};

			// Who does, from the rule the server refuses by.
			let seers = leptoskit_cloud::access::who_may(Permission::ViewUsers);
			// A card with a title, as the tab's other states are.
			vec![
				View()
					.class(style::CARD)
					.child(
						View()
							.class(style::CARD_HEAD)
							.child(
								Heading(2, format!("{} only", super::capitalised(&seers)))
									.class(style::CARD_TITLE),
							)
							.child(
								Text(format!(
									"As {} on {project}, you don't see the app's {what}.",
									role.in_a_sentence()
								))
								.class(style::SECONDARY),
							),
					)
					// The way back first: a viewer has no section tabs, and a
					// phone's back arrow goes to the project. Who may see the
					// users is on the organisation's Members tab, as Billing
					// says too.
					.child(
						View()
							.class("flex-col")
							.child(crate::components::link(
								format!("{environment}'s overview →"),
								overview_of(&console, environment),
							))
							.children(
								super::members_link(organization)
									.map(|(words, href)| crate::components::link(words, href)),
							),
					),
			]
		}
		Section::Loading => vec![super::loading(
			"Loading the app's users",
			&["h-11 w-full", "h-40 w-full"],
		)],
		Section::NotShipped(environment) => {
			let (title, sentence) = match kind {
				Kind::Users => (
					"No app users yet",
					format!(
						"Once a deployment runs in {}, the people who sign in to its app show here, \
						 with what you can do for them.",
						environment.name
					),
				),
				Kind::Organisations => (
					"No app organisations yet",
					format!(
						"Once a deployment runs in {}, and `[auth]` in its `leptoskit.toml` turns \
						 organisations on, the organisations its users make show here, with their \
						 members.",
						environment.name
					),
				),
			};

			vec![
				// No landmark or named group: an empty state is no section of
				// the page to jump to, and its heading already names it.
				View()
					.class(style::CARD)
					.child(super::empty_mark(match kind {
						Kind::Users => crate::components::ICON_ACCOUNT,
						Kind::Organisations => crate::components::ICON_PEOPLE,
					}))
					.child(
						View()
							.class(style::CARD_HEAD)
							.child(Heading(2, title).class(style::CARD_TITLE))
							.child(crate::components::prose(&sentence, style::SECONDARY)),
					)
					.child(
						Text("In the app's folder, sign in and link it once, then deploy:")
							.class(style::SECONDARY),
					)
					.child(
						CommandBlock {
							commands: first_ship_commands(&console, environment),
						}
						.build(console.copied),
					),
			]
		}

		Section::OptionalSetup(environment) => {
			vec![optional_setup(&console, environment, kind)]
		}
		Section::Failed(error) => {
			let query = console.app_summary;
			vec![super::load_failed(
				"the app's users",
				error.trim_end_matches('.'),
				move || {
					drop(query.refetch());
				},
			)]
		}

		Section::Stopped {
			environment,
			failed,
			hibernating,
			why,
		} => {
			// The console reads an app's users from the app itself: say so,
			// and what they're called on this page.
			let what = match kind {
				Kind::Users => "users",
				Kind::Organisations => "organisations",
			};

			let name = &environment.name;
			let (title, sentence) = if *failed {
				(
					format!("{name} is down: the app failed"),
					format!(
						"The console reads {name}'s {what} from the app, and the app's process \
						 failed. Its {what} show here once it runs again; the overview says why it \
						 failed."
					),
				)
			} else if *hibernating {
				(
					format!("{name} is hibernating"),
					format!(
						"The console reads {name}'s {what} from the app, and the cloud hibernated \
						 it, unused. Its {what} show here once it's woken; the overview says how."
					),
				)
			} else {
				// The overview's reason after the colon, so the state reads the
				// same on all three tabs.
				(
					why.as_ref().map_or_else(
						|| format!("{name} is stopped"),
						|why| format!("{name} is stopped: {why}"),
					),
					format!(
						"The console reads {name}'s {what} from the app, and the cloud has stopped \
						 {name}. Its {what} show here once it runs again; the overview says what \
						 starts it."
					),
				)
			};

			// The state's mark, as the overview's title has it.
			let tone = if *hibernating {
				crate::components::Tone::Info
			} else {
				crate::components::Tone::Bad
			};

			let overview = overview_of(&console, &environment.name);
			vec![
				// No landmark or named group: the page's one card, named by
				// its heading, so its title is said once.
				View()
					.class(style::CARD)
					.child(
						View()
							.class(style::CARD_HEAD)
							.child(crate::components::state_title(
								tone,
								crate::components::state_heading(2, &title, style::CARD_TITLE),
							))
							.child(Text(sentence).class(style::SECONDARY)),
					)
					.child(crate::components::link(
						format!("{}'s overview →", environment.name),
						overview,
					)),
			]
		}
		Section::Ready(reach) => {
			let mut body = Vec::new();

			if !reach.changes {
				// Only a developer, in production, sees without changing.
				body.push(notice(format!(
					"As a developer, you can see {}'s users; the organisation's {} change them.",
					reach.environment.name,
					leptoskit_cloud::access::who_may(Permission::ManageProductionUsers,),
				)));
			}

			body.push(screen(reach));
			body
		}
	};

	View()
		.class("flex-col gap-4 w-full")
		.test_id("app-users")
		.children(body)
}

/// The page for an address whose ID isn't one: a 404 once the frame shows
/// the environment.
fn missing(section: &Section, sentence: &str) -> Element {
	if matches!(section, Section::Hidden) {
		return View();
	}

	super::respond_with(404);
	Text(sentence.to_owned()).class(style::SECONDARY)
}
