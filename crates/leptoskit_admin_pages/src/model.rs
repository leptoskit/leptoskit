//! What a page is rendered from: small values the admin builds from the
//! signed-in admin and the page's data.
//!
//! The server renders a page from a [`Model`] and hands the same value to
//! the browser, which builds the same tree before it attaches to the markup.
//! A model carries what the page shows and nothing else: no secret, and no
//! other person's data than the page displays.

use serde::Deserialize;
use serde::Serialize;

use crate::components::Tone;
use crate::workings::Drawer;

pub mod analytics;
pub mod crashes;
pub mod insight;
pub mod library;
pub mod live;
pub mod notifications;
pub mod people;
pub mod project;
pub mod signin;

pub mod users;

/// Which environment the admin acts on, shown as the pill in the top bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
	/// Real people use it: the pill fills with ember.
	#[default]
	Production,
	/// A rehearsal of production.
	Staging,
	/// A developer's own machine.
	Development,
}

/// A name that isn't an [`Environment`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownEnvironment(pub String);

impl std::fmt::Display for UnknownEnvironment {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(
			f,
			"`{}` isn't an environment: use production, staging, or development",
			self.0
		)
	}
}

impl std::error::Error for UnknownEnvironment {}

impl std::str::FromStr for Environment {
	type Err = UnknownEnvironment;

	fn from_str(value: &str) -> Result<Self, Self::Err> {
		match value {
			"production" => Ok(Self::Production),
			"staging" => Ok(Self::Staging),
			"development" => Ok(Self::Development),
			other => Err(UnknownEnvironment(other.to_owned())),
		}
	}
}

/// How fast analytics events arrive.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Pulse {
	/// Events a second, over the last ten seconds.
	pub per_second: f64,
	/// Events in the last minute.
	#[serde(default)]
	pub per_minute: u64,
	/// Events in each of the last sixty seconds, oldest first.
	pub seconds: Vec<u64>,
	/// Whether the admin is hearing the stream now.
	pub live: bool,
	/// Why it isn't, once it has lost the stream; nothing while it connects.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reason: Option<String>,
	/// The newest event's number: a page that read its data before a larger
	/// one has something new to show.
	#[serde(default)]
	pub latest: u64,
}

/// Who is looking, and how they like the admin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Viewer {
	/// The app's name: `Notes`.
	pub app_name: String,
	/// Which environment this admin acts on.
	pub environment: Environment,
	/// Whether infrastructure actions run against a stand-in cloud.
	pub simulated: bool,
	/// The signed-in admin's email, or their name at the main site.
	pub who: String,
	/// Whether mint tabs show their sources.
	pub workings_mode: bool,
	/// `light` or `dark` when the person chose one.
	pub appearance: Option<String>,
	/// Registered projects, for the rail and the switcher.
	pub projects: Vec<String>,
	/// Lessons finished and lessons there are.
	pub progress: (usize, usize),
	/// How fast analytics events arrive, when the admin is connected.
	pub pulse: Option<Pulse>,
}

impl Viewer {
	/// Up to two letters for the avatar: `AL` for `ada.lovelace@…`.
	#[must_use]
	pub fn initials(&self) -> String {
		let name = self.who.split('@').next().unwrap_or(&self.who);
		let mut initials: String = name
			.split(['.', '_', '-', ' '])
			.filter_map(|part| part.chars().next())
			.take(2)
			.collect();

		if initials.is_empty() {
			initials.push('?');
		}

		initials.to_uppercase()
	}
}

/// Where a screen sits in the rail.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Section {
	Overview,
	Live,
	Trends,
	Funnels,
	Retention,
	Library,
	People,
	Crashes,
	Notifications,
	Audiences,
	Users,
	Organizations,
	Projects,
	Project(String),
	ProjectHealth(String),
	ProjectOperations(String),
	Learn,
	Glossary,
}

/// A project on the Projects page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectCard {
	pub id: String,
	pub environment: String,
	/// `Serving v42 · 3 hours ago`, or that nothing is.
	pub serving: String,
	/// Its last health check, in a word.
	pub health: (Tone, String),
	/// Its newest operation and how it went.
	pub last: String,
}

/// One step of an operation's timeline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
	/// Steps count from 1, in the order they happened.
	pub sequence: u64,
	pub message: String,
	pub tone: Tone,
	/// The phase in a word: `Running`.
	pub word: String,
	/// `5 minutes ago`.
	pub when: String,
}

/// One resource a plan changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRow {
	/// `+ create`.
	pub label: String,
	pub tone: Tone,
	pub address: String,
}

/// One operation: what it is doing or did, step by step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Operation {
	pub id: String,
	pub project: String,
	/// What it does: `Deploy v42`.
	pub title: String,
	/// Its phase, in a word.
	pub phase: (Tone, String),
	/// `Started by ada · 5 minutes ago · took 2 minutes`.
	pub started: String,
	/// Whether it is still queued or running, so the page follows it.
	pub running: bool,
	pub steps: Vec<Step>,
	/// How it ended, once it has.
	pub result: String,
	/// What its plan found, when it made one.
	pub changes: Vec<ChangeRow>,
	/// Its Workings.
	pub drawer: Drawer,
}

/// A lesson as a row in its track on the Learn hub.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LessonRow {
	/// The lesson's slug, which names its test id.
	pub slug: String,
	pub title: String,
	pub minutes: u8,
	/// The lesson's own page.
	pub href: String,
	/// What shows the outcome holds, once it does.
	pub evidence: Option<String>,
	/// The outcome it checks: `Check: you applied a plan`.
	pub check: String,
	/// What the viewer's account lacks to do it, when it lacks something:
	/// `Needs the role that sends notifications, which your account
	/// doesn't have.`
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub needs: Option<String>,
}

/// The first lesson whose outcome doesn't hold yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpNext {
	pub title: String,
	pub minutes: u8,
	/// The track's title.
	pub track: String,
	/// What it teaches.
	pub body: String,
	/// The outcome it checks: `Check: you applied a plan`.
	pub check: String,
	/// Where it's done, and the button that goes there.
	pub target: String,
	pub label: String,
	/// The lesson's own page.
	pub href: String,
}

/// The Learn hub: every lesson, checked against the project's real state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Learn {
	pub analytics: Vec<LessonRow>,
	pub infrastructure: Vec<LessonRow>,
	/// Whether the admin could read analytics to check its lessons.
	pub analytics_readable: bool,
	/// The Notifications track, for a viewer who may read notifications.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub notifications: Option<NotificationsTrack>,
	/// `None` once every lesson holds.
	pub up_next: Option<UpNext>,
}

/// The Notifications track: its lessons, checked against what the
/// notifications service holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationsTrack {
	pub rows: Vec<LessonRow>,
	/// Why the admin can't check them, when it can't: which variables to
	/// set, or that the service didn't answer.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub unreadable: Option<String>,
}

/// Where on a lesson's screen to look: a control's words, and its test id,
/// such as `workings-tab:notification:address`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookFor {
	pub words: String,
	pub test_id: String,
}

/// One lesson's page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lesson {
	pub title: String,
	/// The track's title.
	pub track: String,
	pub minutes: u8,
	/// What it teaches.
	pub body: String,
	/// The outcome it checks: `You applied a plan`.
	pub outcome: String,
	/// Where it's done.
	pub target: String,
	/// What shows the outcome holds, once it does.
	pub evidence: Option<String>,
	/// Where on that screen to look, when it's one control.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub look_for: Option<LookFor>,
	/// What the viewer's account lacks to do it, when it lacks something.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub needs: Option<String>,
}

/// The pages this crate builds. Every other page is still rendered by
/// `leptoskit_admin` alone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Page {
	/// The glossary of words the admin uses.
	Glossary,
	/// The Learn hub: progress, what's next, and every lesson.
	Learn(Learn),
	/// One lesson.
	Lesson(Lesson),
	/// Every registered project.
	Projects(Vec<ProjectCard>),
	/// One operation, followed live while it runs.
	Operation(Box<Operation>),
	/// One tab of one project.
	Project(Box<project::Project>),
	/// Saved insights and dashboards.
	Library(library::Library),
	/// Everyone the events came from.
	People(people::People),
	/// One person.
	Person(Box<people::Person>),
	/// What went wrong, grouped by cause.
	Crashes(crashes::Crashes),
	/// One crash.
	Crash(Box<crashes::Crash>),
	/// A builder: trends, funnels or retention, new or saved.
	Insight(Box<insight::Insight>),
	/// Events as they arrive.
	Live(Box<live::Live>),
	/// The web overview.
	Web(Box<analytics::Web>),
	/// A dashboard's cards.
	Dashboard(Box<analytics::Dashboard>),
	/// The people behind one point of a chart.
	Actors(Box<analytics::Actors>),
	/// What an analytics page says when it has nothing to read.
	Notice(Box<analytics::Notice>),
	/// The Messaging area's send list, with its figures.
	Notifications(Box<notifications::Notifications>),
	/// The results of one send: a campaign's, or the server's.
	NotificationResults(Box<notifications::Results>),
	/// What a send can be addressed to.
	Audiences(Box<notifications::Audiences>),
	/// One draft, written in the composer.
	Composer(Box<notifications::Composer>),
	/// The main site's accounts and organizations, searched, or one of
	/// them.
	Users(Box<users::Users>),
	/// Signing in, or being refused: the one page without the shell.
	SignIn(Box<signin::SignIn>),
}

impl Page {
	/// The page's title, before the app's name.
	#[must_use]
	pub fn title(&self) -> &str {
		match self {
			Self::Glossary => "Glossary",
			Self::Learn(_) => "Your progress",
			Self::Lesson(lesson) => &lesson.title,
			Self::Projects(_) => "Projects",
			Self::Operation(operation) => &operation.title,
			Self::Project(project) => &project.title,
			Self::Library(_) => "Library",
			Self::People(_) => "People",
			Self::Person(person) => &person.name,
			Self::Crashes(_) => "Crashes",
			Self::Crash(crash) => &crash.title,
			Self::Insight(insight) => &insight.name,
			Self::Live(_) => "Live",
			Self::Web(_) => "Web analytics",
			Self::Dashboard(dashboard) => &dashboard.name,
			Self::Actors(actors) => &actors.title,
			Self::Notice(notice) => &notice.title,
			Self::Notifications(_) => "Notifications",
			Self::NotificationResults(results) => &results.title,
			Self::Audiences(_) => "Audiences",
			Self::Composer(composer) => &composer.title,
			Self::Users(users) => users.title(),

			Self::SignIn(sign_in) => match sign_in.outcome {
				signin::Outcome::Refused(_) => "Not an admin",
				_ => "Sign in",
			},
		}
	}

	/// The page's Workings drawers, in the order its cards show them.
	#[must_use]
	pub fn drawers(&self) -> &[Drawer] {
		match self {
			Self::Glossary
			| Self::Learn(_)
			| Self::Lesson(_)
			| Self::Projects(_)
			| Self::Library(_)
			| Self::People(_)
			| Self::Crashes(_)
			| Self::Dashboard(_)
			| Self::Notice(_)
			| Self::Notifications(_)
			| Self::Audiences(_)
			| Self::Users(_)
			| Self::SignIn(_) => &[],
			Self::NotificationResults(results) => &results.drawers,
			Self::Composer(composer) => &composer.drawers,
			Self::Actors(actors) => std::slice::from_ref(&actors.drawer),
			Self::Web(web) => &web.drawers,
			Self::Person(person) => std::slice::from_ref(&person.drawer),
			Self::Crash(crash) => std::slice::from_ref(&crash.drawer),
			Self::Insight(insight) => std::slice::from_ref(&insight.drawer),
			Self::Live(live) => std::slice::from_ref(&live.drawer),
			Self::Operation(operation) => std::slice::from_ref(&operation.drawer),
			Self::Project(project) => &project.drawers,
		}
	}

	/// Where the page sits in the rail.
	#[must_use]
	pub fn section(&self) -> Section {
		match self {
			Self::Glossary => Section::Glossary,
			Self::Learn(_) | Self::Lesson(_) => Section::Learn,
			// Sign-in has no rail; Projects is where signing in leads.
			Self::Projects(_) | Self::SignIn(_) => Section::Projects,
			Self::Library(_) | Self::Dashboard(_) => Section::Library,
			Self::People(_) | Self::Person(_) => Section::People,
			Self::Crashes(_) | Self::Crash(_) => Section::Crashes,
			Self::Insight(insight) => insight.kind.section(),
			Self::Live(_) => Section::Live,
			Self::Actors(actors) => actors.section.clone(),
			Self::Web(_) => Section::Overview,
			Self::Notice(notice) => notice.section.clone(),
			Self::Notifications(_) | Self::NotificationResults(_) | Self::Composer(_) => {
				Section::Notifications
			}
			Self::Audiences(_) => Section::Audiences,

			Self::Users(users) => match users.screen {
				users::Screen::Users | users::Screen::User(_) => Section::Users,
				users::Screen::Organizations | users::Screen::Organization(_) => {
					Section::Organizations
				}
			},

			Self::Operation(operation) => Section::ProjectOperations(operation.project.clone()),

			Self::Project(project) => match project.tab {
				project::Tab::Health => Section::ProjectHealth(project.id.clone()),
				project::Tab::Operations => Section::ProjectOperations(project.id.clone()),
				_ => Section::Project(project.id.clone()),
			},
		}
	}
}

/// Everything a page is built from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Model {
	/// Who is looking.
	pub viewer: Viewer,
	/// Which page, with its data.
	pub page: Page,
	/// The drawer open when the page loads: `?workings=plan`.
	pub open: Option<String>,
}

impl Model {
	/// The document's title: `Glossary · Notes admin`.
	#[must_use]
	pub fn document_title(&self) -> String {
		format!("{} · {} admin", self.page.title(), self.viewer.app_name)
	}
}
