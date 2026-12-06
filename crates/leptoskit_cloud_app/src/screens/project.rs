//! `/<org>/<project>`: a project's overview (`docs/agents/cloud-design.md`
//! §10.2): its environments, as a row of pills to switch between them and a
//! card for each.
//!
//! The overview's other cards (what's serving, this month's cost, how the
//! app fits together, its health, recent releases) need operations the
//! console doesn't read yet, so they aren't drawn rather than guessed. Each
//! environment's own page says what its cluster last reported.

use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit::rpc::FnError;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::projects::EnvironmentKind;
use leptoskit_cloud::projects::EnvironmentSummary;
use leptoskit_cloud::projects::ProcessScale;
use leptoskit_cloud::projects::ProjectDetail;
use leptoskit_cloud::size::Sleep;

use crate::components::EnvRow;
use crate::components::Environment;
use crate::components::Tone;
use crate::components::TurnCard;
use crate::components::status_word;
use crate::console::Console;
use crate::console::Load;
use crate::console::rpc_problem;
use crate::routes::Navigation;
use crate::routes::OrgProject;
use crate::screens::account::date;
use crate::screens::projects::fact;
use crate::style;

/// Everything the overview shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectPage {
	/// The person or the project hasn't loaded.
	Loading,
	/// The person's organisations didn't load.
	Failed(String),
	/// The project didn't load.
	ProjectFailed(String),
	/// No organisation or project at this address that the person can see.
	NotFound(Missing),
	/// The project.
	Project {
		/// Its organisation.
		organization: OrganizationSummary,
		/// It, with its environments.
		detail: ProjectDetail,
	},
}

/// What isn't there, and where to go instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
	/// What isn't there, in a sentence.
	pub sentence: String,
	/// The link's words.
	pub label: String,
	/// Where it goes.
	pub href: String,
}

impl ProjectPage {
	/// The page the console's state calls for on `route`.
	#[must_use]
	pub fn read(console: &Console, route: &OrgProject) -> Self {
		let me = match console.me() {
			Load::Loading => return Self::Loading,
			Load::Failed(error) => return Self::Failed(error),
			Load::Ready(me) => me,
		};
		let Some(organization) = me
			.organizations
			.iter()
			.find(|organization| organization.slug == route.org)
		else {
			return Self::NotFound(Missing {
				sentence: format!(
					"There's no organisation at {}, or you can't see it.",
					route.org
				),
				label: "Your organisations →".to_owned(),
				href: "/organizations".to_owned(),
			});
		};
		let missing_project = || {
			Self::NotFound(Missing {
				sentence: format!(
					"There's no project at {}/{}, or you can't see it.",
					route.org, route.project
				),
				label: format!("Projects in {} →", organization.name),
				href: format!("/{}", organization.slug),
			})
		};

		match (console.project.data(), console.project.error()) {
			// The project in the address, not the one before it.
			(Some(detail), _) if detail.project.slug == route.project => Self::Project {
				organization: organization.clone(),
				detail,
			},
			(_, Some(error)) if not_found(&error) => missing_project(),
			(_, Some(error)) => Self::ProjectFailed(rpc_problem(&error)),
			_ => Self::Loading,
		}
	}
}

/// Whether the server said there's no such organisation or project for
/// this person.
fn not_found(error: &FnError) -> bool {
	let message = rpc_problem(error);
	["organization_not_found:", "project_not_found:"]
		.iter()
		.any(|code| message.starts_with(code))
}

/// `/<org>/<project>`.
pub fn page(route: &OrgProject, navigation: &Navigation) -> Element {
	let console = Console::get();
	let page = ProjectPage::read(&console, route);

	if matches!(page, ProjectPage::NotFound(_)) {
		super::respond_with(404);
	}

	view(&console, navigation, &page)
}

/// The page.
pub fn view(console: &Console, _navigation: &Navigation, page: &ProjectPage) -> Element {
	let console = *console;

	let body = match page {
		ProjectPage::Loading => vec![super::loading(
			"Loading the project",
			&["h-10 w-48", "h-11 w-full", "h-28 w-full", "h-28 w-full"],
		)],
		ProjectPage::Failed(error) => {
			let whoami = console.whoami;
			vec![super::load_failed("your organisations", error, move || {
				drop(whoami.refetch());
			})]
		}
		ProjectPage::ProjectFailed(error) => {
			let project = console.project;
			vec![super::load_failed("the project", error, move || {
				drop(project.refetch());
			})]
		}
		ProjectPage::NotFound(missing) => vec![not_here(missing)],
		ProjectPage::Project {
			organization,
			detail,
		} => {
			let environments = in_order(&detail.environments);
			let project = &detail.project;
			let base = format!("/{}/{}", organization.slug, project.slug);

			vec![
				View()
					.class("flex-col gap-1")
					.child(Heading(1, project.name.clone()).class(style::PAGE_TITLE))
					.child(
						Text(format!("{}/{}", organization.slug, project.slug))
							.class(style::CODE)
							.class("text-[var(--cloud-ink-2)]"),
					)
					.child(
						Text(format!(
							"Region {} · since {}",
							project.region,
							date(&project.created_at)
						))
						.class(style::MUTED),
					),
				View()
					.class("flex-col gap-3")
					.child(Heading(2, "Environments").class(style::CARD_TITLE))
					.child(
						EnvRow {
							environments: environments
								.iter()
								.map(|environment| Environment::named(&environment.name))
								.collect(),
							selected: None,
							href: format!("{base}/{{env}}"),
						}
						.build(),
					)
					.child(
						View()
							.class("grid grid-cols-1 lg:grid-cols-2 gap-4")
							.role(Role::List)
							.accessibility_label("Environments, with their scale")
							.children(environments.iter().enumerate().map(
								|(index, environment)| {
									View().role(Role::ListItem).child(card(
										&console,
										&base,
										environment,
										index,
									))
								},
							)),
					),
			]
		}
	};

	View()
		.class("flex-col gap-6 w-full")
		.test_id("project")
		.children(body)
}

/// What isn't there, with the way back.
pub(crate) fn not_here(missing: &Missing) -> Element {
	View()
		.class("flex-col items-start gap-3")
		.test_id("not-here")
		.child(Heading(1, "Not here.").class(style::PAGE_TITLE))
		.child(Text(missing.sentence.clone()).class(style::SECONDARY))
		.child(crate::components::link(
			missing.label.clone(),
			missing.href.clone(),
		))
}

/// An environment's card: what it's for and its scale, with how they came
/// about on the back.
fn card(console: &Console, base: &str, environment: &EnvironmentSummary, index: usize) -> Element {
	let mut front = vec![Text(purpose(environment.kind)).class(style::SECONDARY)];
	front.extend(scale_lines(environment));

	TurnCard {
		id: format!("environment-{}", environment.name),
		title: environment.name.clone(),
		href: Some(format!("{base}/{}", environment.name)),
		source: "projects::project".to_owned(),
		index,
		front,
		back: workings(environment),
	}
	.build(console.turned)
}

/// What an environment is for, in a sentence.
#[must_use]
pub fn purpose(kind: EnvironmentKind) -> &'static str {
	match kind {
		EnvironmentKind::Production => "What people use.",
		EnvironmentKind::Staging => "For trying things before production.",
		EnvironmentKind::Preview => "A short-lived copy, such as one for a pull request.",
	}
}

/// One line for each process's scale, the app first, and a warning when
/// the console changed it since the last release's `leptoskit.toml`.
pub(crate) fn scale_lines(environment: &EnvironmentSummary) -> Vec<Element> {
	let scale = &environment.scale;
	let mut lines: Vec<Element> = std::iter::once(("app", &scale.app))
		.chain(
			scale
				.services
				.iter()
				.map(|(name, scale)| (name.as_str(), scale)),
		)
		.map(|(name, scale)| {
			Text(format!("{name}: {}", scale_words(scale)))
				.class(style::BODY)
				.class(style::MONO)
		})
		.collect();

	if environment.scale_differs {
		lines.push(status_word(
			Tone::Warn,
			"Changed here since the last release's leptoskit.toml",
		));
	}

	lines
}

/// A process's scale in words: `s, 256 MiB · 1–3 copies · always on`.
#[must_use]
pub fn scale_words(scale: &ProcessScale) -> String {
	let copies = |count: u32| {
		if count == 1 {
			"1 copy".to_owned()
		} else {
			format!("{count} copies")
		}
	};
	let replicas = if scale.min == 0 {
		format!("up to {}", copies(scale.max))
	} else if scale.min == scale.max {
		copies(scale.max)
	} else {
		format!("{}–{} copies", scale.min, scale.max)
	};
	let sleep = match scale.sleep {
		Sleep::Never => "always on",
		Sleep::WhenIdle => "sleeps when idle",
	};

	format!(
		"{}, {} MiB · {replicas} · {sleep}",
		scale.size.name(),
		scale.size.memory_mib()
	)
}

/// The back of an environment's card.
pub(crate) fn workings(environment: &EnvironmentSummary) -> Vec<Element> {
	vec![
		fact("Name", &environment.name),
		fact("ID", &environment.id.to_string()),
		fact("Revision", &environment.revision.to_string()),
		fact("Created", &date(&environment.created_at)),
		fact("Changed", &date(&environment.updated_at)),
	]
}

/// The environments as the console lists them: production, then staging,
/// then previews, the newest first.
#[must_use]
pub fn in_order(environments: &[EnvironmentSummary]) -> Vec<EnvironmentSummary> {
	let rank = |kind: EnvironmentKind| match kind {
		EnvironmentKind::Production => 0,
		EnvironmentKind::Staging => 1,
		EnvironmentKind::Preview => 2,
	};
	let mut environments = environments.to_vec();
	environments.sort_by(|a, b| {
		rank(a.kind)
			.cmp(&rank(b.kind))
			.then_with(|| match a.kind {
				EnvironmentKind::Preview => b.created_at.cmp(&a.created_at),
				EnvironmentKind::Production | EnvironmentKind::Staging => a.name.cmp(&b.name),
			})
			.then_with(|| a.name.cmp(&b.name))
	});
	environments
}
