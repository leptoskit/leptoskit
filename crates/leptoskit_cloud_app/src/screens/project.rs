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

use super::TerminalRow;
use crate::components::Tone;
use crate::components::TurnCard;
use crate::components::status_word;
use crate::console::Console;
use crate::console::Load;
use crate::console::rpc_problem;
use crate::routes::Navigation;
use crate::routes::OrgProject;
use crate::screens::account::date;
use crate::components::fact;
use crate::components::fact_code;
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
					"There's no organisation at /{}, or you can't see it.",
					route.org
				),
				label: "Your organisations →".to_owned(),
				href: "/organizations".to_owned(),
			});
		};
		let missing_project = || {
			Self::NotFound(Missing {
				sentence: format!(
					"There's no project at /{}/{}, or you can't see it.",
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
	let message = crate::console::rpc_message(error);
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
					.class("flex-col gap-2")
					.child(Heading(1, project.name.clone()).class(style::PAGE_TITLE))
					.child(
						View()
							.class("flex-row flex-wrap items-center gap-x-3 gap-y-1")
							.child(facts_led(
								Text(format!("/{}/{}", organization.slug, project.slug))
									.class(style::CODE)
									.class("text-[var(--cloud-ink-2)] min-w-0 shrink")
									.test_id("address"),
								region_facts(&project.region, &project.created_at),
							)),
					),
				View()
					.class("flex-col gap-4 pt-2")
					// The section's heading, set as an eyebrow: the cards'
					// titles are a level under it.
					.child(Heading(2, "Environments").class(style::GROUP_LABEL))
					.child(
						View()
							.class("grid grid-cols-1 xl:grid-cols-2 gap-4")
							.role(Role::List)
							.accessibility_label("Environments, with their scale")
							.children(environments.iter().enumerate().map(
								|(index, environment)| {
									View().role(Role::ListItem).child(
										card(&console, &base, environment, index)
											.class("flex-1"),
									)
								},
							)),
					),
				from_your_terminal(&console, organization, project),
			]
		}
	};

	View()
		.class("flex-col gap-6 w-full")
		.test_id("project")
		.children(body)
}

/// The project's own commands: more environments, another scale, and
/// deleting it, which only the terminal does.
fn from_your_terminal(
	console: &Console,
	organization: &OrganizationSummary,
	project: &leptoskit_cloud::projects::ProjectSummary,
) -> Element {
	let host = console.host();
	let scope = crate::commands::Scope {
		host: &host,
		organization: Some(&organization.slug),
		project: Some(&project.slug),
		environment: None,
	};
	let unscoped = crate::commands::Scope {
		project: None,
		..scope
	};
	let rows = vec![
		TerminalRow::new(
			"Ship to production: link the app's folder once, then deploy from it",
			crate::commands::deploy(&host, &organization.slug, &project.slug, None),
		)
		.pinned(),
		TerminalRow::new(
			"Add another environment: its name goes in place of `<name>`, and `--kind preview` \
			 makes a short-lived one",
			vec![scope.command("lk cloud env create <name> --kind staging")],
		),
		super::scale_row(console, &organization.slug, "<name>", "an environment's", |command| {
			scope.command(command)
		}),
		TerminalRow::danger(
			format!(
				"Delete the project with its environments, their databases, files and \
				 addresses. Type `{slug}`, its slug, in place of `<project>`.",
				slug = project.slug
			),
			vec![unscoped.command(&format!(
				"lk cloud project delete {slug} --confirm <project>",
				slug = project.slug
			))],
		),
	];

	super::terminal_card(
		console,
		"project-terminal",
		"Run `lk cloud link` and `lk cloud deploy` in your app's folder; the rest work from any \
		 folder.",
		rows,
	)
}

/// What isn't there, with the way back.
pub(crate) fn not_here(missing: &Missing) -> Element {
	super::missing_page(
		missing.sentence.clone(),
		vec![(missing.label.clone(), missing.href.clone())],
	)
	.test_id("not-here")
}

/// An environment's card: what it's for and its scale, with how they came
/// about on the back.
fn card(console: &Console, base: &str, environment: &EnvironmentSummary, index: usize) -> Element {
	let mut front = vec![
		Text(purpose(environment.kind))
			.class(style::SECONDARY)
			.class("min-w-0 shrink"),
	];
	front.extend(scale_lines(environment));

	TurnCard {
		id: format!("environment-{}", environment.name),
		title: environment.name.clone(),
		level: 3,
		href: Some(format!("{base}/{}", environment.name)),
		source: super::command_here(console, None, "lk cloud env list"),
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
		EnvironmentKind::Preview => "A short-lived environment, such as one for a pull request.",
	}
}

/// One line for each process's scale, the app first, and a warning when
/// the console changed it since the last release's `leptoskit.toml`.
pub(crate) fn scale_lines(environment: &EnvironmentSummary) -> Vec<Element> {
	let scale = &environment.scale;
	// Processes are named only when there are several, as the
	// environment's own page names them.
	let several = !scale.services.is_empty();
	let mut lines: Vec<Element> = std::iter::once(("app", &scale.app))
		.chain(
			scale
				.services
				.iter()
				.map(|(name, scale)| (name.as_str(), scale)),
		)
		.map(|(name, scale)| scale_line(several.then_some(name), scale))
		.collect();

	if environment.scale_differs {
		lines.push(status_word(
			Tone::Warn,
			"Changed here since the last deployment",
		));
	}

	lines
}

/// Where a project runs and when it was made, as facts in a row.
pub(crate) fn region_line(region: &str, created_at: &leptoskit::db::Timestamp) -> Element {
	facts_row(region_facts(region, created_at))
}

/// The region, then the day the project was made.
pub(crate) fn region_facts(region: &str, created_at: &leptoskit::db::Timestamp) -> Vec<Element> {
	vec![
		View()
			.class("flex-row items-end gap-x-1.5")
			.child(Text("Region").class(style::MUTED))
			.child(
				Text(region.to_owned())
					.class(style::CODE)
					.class("text-[var(--cloud-ink-3)]"),
			),
		Text(format!("Created {}", date(created_at))).class(style::MUTED),
	]
}

/// Facts in a row, a dot between each, wrapping between facts; a phone
/// sets them two to a line instead, so no line starts or ends on a dot.
pub(crate) fn facts_row(facts: Vec<Element>) -> Element {
	fact_items(pairs_of(facts))
}

/// A [`facts_row`] led by a fact that may fill a phone's line on its own,
/// such as an address: it's an item alone, so the fact after it never
/// starts a line with its dot.
pub(crate) fn facts_led(lead: Element, facts: Vec<Element>) -> Element {
	fact_items(std::iter::once((lead, None)).chain(pairs_of(facts)).collect())
}

fn pairs_of(facts: Vec<Element>) -> Vec<(Element, Option<Element>)> {
	let mut facts = facts.into_iter();
	let mut pairs = Vec::new();
	while let Some(first) = facts.next() {
		pairs.push((first, facts.next()));
	}
	pairs
}

fn fact_items(pairs: Vec<(Element, Option<Element>)>) -> Element {
	let dot = || Text("·").class(style::MUTED).aria_hidden(true);

	// A list of facts two to an item, so a phone sets two to a line (a dot
	// between them, never at a line's start or end) rather than one; from
	// 640px the items run on in one row, a dot between each.
	View()
		.class("min-w-0 shrink flex-col sm:flex-row sm:flex-wrap sm:items-center gap-x-2 gap-y-0.5")
		.role(Role::List)
		.children(pairs.into_iter().enumerate().map(move |(index, (first, second))| {
			View()
				.class("min-w-0 flex-row flex-wrap items-center gap-x-2")
				.role(Role::ListItem)
				.children((index > 0).then(|| dot().class("hidden sm:flex")))
				.child(first)
				.children(second.map(|second| {
					View()
						.class("flex-row items-center gap-x-2 min-w-0")
						.child(dot())
						.child(second)
				}))
		}))
}

/// One process's scale as a row of facts that wrap between facts, never
/// inside one: its name, when there are several, and size in mono, then
/// instances and sleep in words, as `scale_words` writes them.
fn scale_line(name: Option<&str>, scale: &ProcessScale) -> Element {
	let words = scale_words(scale);
	let facts = words
		.split(" · ")
		.enumerate()
		.map(|(index, fact)| {
			// The size is the cloud's own name for it, after the process's;
			// instances and sleep are plain words.
			if index == 0 {
				View()
					.class("flex-row items-center gap-x-2")
					.children(name.map(|name| Text(format!("{name}:")).class(style::CODE)))
					.child(Text(fact.to_owned()).class(style::FIGURE_QUIET))
			} else {
				crate::components::figured(fact, style::SECONDARY, style::FIGURE_QUIET)
			}
		})
		.collect();

	facts_row(facts)
}

/// How many instances of a process run, from `min` to `max`: "up to 3
/// instances", "1 instance", "1–3 instances". Not "copies": a preview is a
/// copy of an app, and every command has a Copy.
#[must_use]
pub fn instances(min: u32, max: u32) -> String {
	let count = |count: u32| {
		if count == 1 {
			"1 instance".to_owned()
		} else {
			format!("{count} instances")
		}
	};
	if min == 0 {
		format!("up to {}", count(max))
	} else if min == max {
		count(max)
	} else {
		format!("{min}–{max} instances")
	}
}

/// A process's scale in words: `s, 256 MiB · 1–3 instances · always on`.
#[must_use]
pub fn scale_words(scale: &ProcessScale) -> String {
	let replicas = instances(scale.min, scale.max);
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
		fact_code("Name", &environment.name),
		fact_code("ID", &environment.id.to_string()),
		fact_code("Revision", &environment.revision.to_string()),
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
