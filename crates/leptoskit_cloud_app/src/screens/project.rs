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
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::projects::EnvironmentKind;
use leptoskit_cloud::projects::EnvironmentSummary;
use leptoskit_cloud::projects::ProcessScale;
use leptoskit_cloud::projects::ProjectDetail;
use leptoskit_cloud::projects::ProjectSummary;
use leptoskit_cloud::size::Sleep;

use super::TerminalRow;
use crate::components::Tone;
use crate::components::TurnCard;
use crate::components::fact;
use crate::components::fact_code;
use crate::components::facts_row;
use crate::console::Console;
use crate::console::Load;
use crate::console::rpc_problem;
use crate::routes::Navigation;
use crate::routes::OrgProject;
use crate::screens::account::date;
use crate::style;

/// Everything the overview shows.
#[derive(Clone, Debug, PartialEq, Eq)]
// Only past wasm's pointer size: the browser's variants are close enough.
#[cfg_attr(
	not(target_arch = "wasm32"),
	expect(
		clippy::large_enum_variant,
		reason = "read once for each draw and never kept in a list"
	)
)]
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

			let moved = console
				.project_settings
				.transfer
				.moved
				.get()
				.filter(|moved| {
					moved.organization == organization.slug && moved.project == project.slug
				})
				.map(|moved| {
					super::project_settings::transfer::moved_card(&moved, &organization.name)
				});

			[
				Some(head(&console, organization, project, false)),
				moved,
				Some(
					View()
						.class("flex-col gap-3 pt-2")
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
				),
				Some(from_your_terminal(&console, organization, project)),
			]
			.into_iter()
			.flatten()
			.collect()
		}
	};

	View()
		.class("flex-col gap-6 w-full")
		.test_id("project")
		.children(body)
}

/// The head of a project's pages: its name, its address and where it runs,
/// then its sections, for those who have more than one: its settings are its
/// admins'.
pub(crate) fn head(
	console: &Console,
	organization: &OrganizationSummary,
	project: &ProjectSummary,
	on_settings: bool,
) -> Element {
	let base = format!("/{}/{}", organization.slug, project.slug);
	let tabs = project
		.role
		.allows(Permission::ManageProjectAccess)
		.then(|| {
			super::section_tabs(
				console,
				&format!("In {}", project.name),
				vec![
					("Overview", base.clone(), !on_settings),
					("Settings", format!("{base}/settings"), on_settings),
				],
			)
		});
	let title = Heading(1, project.name.clone()).class(style::PAGE_TITLE);

	View()
		.class("flex-col gap-6 w-full")
		.child(
			View()
				.class(style::PAGE_HEAD)
				.child(if on_settings {
					// The section's heading is its own to a screen reader,
					// which lands on it after a tab is chosen.
					title.accessibility_label(format!("{}: Settings", project.name))
				} else {
					title
				})
				.child(
					View()
						.class("flex-row flex-wrap items-center gap-x-3 gap-y-1")
						.child(facts_row(
							// Its siblings say what they are ("Region",
							// "Created"); the path says it to a screen
							// reader too.
							std::iter::once(
								View()
									.class("flex-row min-w-0 shrink")
									.child(Text("Address: ").test_id("spoken"))
									.child(
										Text(format!("/{}/{}", organization.slug, project.slug))
											.class(style::SLUG_PATH)
											.class("min-w-0 shrink")
											.test_id("address"),
									),
							)
							.chain(region_facts(&project.region, &project.created_at))
							.collect(),
						)),
				),
		)
		.children(tabs)
}

/// The project's own commands: shipping it, more environments, and
/// deleting it, which only the terminal does.
fn from_your_terminal(
	console: &Console,
	organization: &OrganizationSummary,
	project: &ProjectSummary,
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
	// Only what the person may do on this project: someone who only reads it
	// is told who ships and changes it.
	let may = |permission: Permission| project.role.allows(permission);
	let mut rows = Vec::new();

	if may(Permission::Deploy) {
		rows.push(
			TerminalRow::new(
				"Ship to production: sign in and link the app's folder once, then deploy from it",
				crate::commands::first_ship(&host, &organization.slug, &project.slug, None),
			)
			.pinned(),
		);
	}

	// An environment's scale is changed from its own page, where the
	// example starts from the scale it has.
	if may(Permission::ManageEnvironments) {
		rows.push(TerminalRow::new(
			"Add another environment, its name in place of `<name>`; for a throwaway one, such as \
			 for a pull request, use `--kind preview` instead of `--kind staging`",
			vec![scope.command("lk cloud env create <name> --kind staging")],
		));
	}

	if may(Permission::DeleteProject) {
		rows.push(TerminalRow::danger(
			format!(
				"Delete the project with its environments, their databases, files and \
				 addresses: type `{slug}`, its slug, in place of `<project>`",
				slug = project.slug
			),
			vec![unscoped.command(&format!(
				"lk cloud project delete {slug} --confirm <project>",
				slug = project.slug
			))],
		));
	}

	let reads_only = rows.is_empty();

	if reads_only {
		rows.extend([
			TerminalRow::new(
				"See its environments and their scale",
				vec![scope.command("lk cloud env list")],
			),
			TerminalRow {
				// Who, from the rule the server refuses by.
				what: format!(
					"{} ship it and add environments.",
					super::capitalised(&leptoskit_cloud::access::who_may(Permission::Deploy))
				),
				commands: Vec::new(),
				link: super::members_link(organization),
				danger: false,
				pinned: false,
				note: None,
			},
		]);
	}

	super::terminal_card(
		console,
		"project-terminal",
		if reads_only {
			"These work from any folder, and read what it runs."
		} else if may(Permission::Deploy) {
			"Link and deploy run in the app's folder; the rest work from any folder."
		} else {
			"These work from any folder."
		},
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
		mark: None,
		title: environment.name.clone(),
		about: None,
		state: None,
		level: 3,
		href: Some(format!("{base}/{}", environment.name)),
		source: super::command_here(console, None, "lk cloud env list"),
		index,
		front,
		// What it's for is the card's head, close under its name.
		lead: true,
		back: workings(environment),
	}
	.build(console.turned)
}

/// What an environment is for, in a sentence.
#[must_use]
pub fn purpose(kind: EnvironmentKind) -> &'static str {
	match kind {
		EnvironmentKind::Production => "Where people use your app.",
		EnvironmentKind::Staging => "Where you try things before production.",
		EnvironmentKind::Preview => {
			"Where you try one change, such as a pull request, then delete it."
		}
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
		// Changed from a terminal: news, not a problem. Whether it runs at
		// it yet is the environment's page to say; what's true either way
		// is that the next deployment keeps it, and the one after takes
		// `leptoskit.toml`'s again (`scale_kept`).
		lines.push(crate::components::status_said(
			Tone::Info,
			"Scale changed:",
			&format!(
				"the next deployment keeps it; {}",
				super::scale_kept(&environment.name, None, &[])
			),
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
			.test_id("pair")
			.child(Text("Region").class(style::MUTED))
			.child(Text(region.to_owned()).class(style::FIGURE_QUIET)),
		Text(format!("Created {}", date(created_at))).class(style::MUTED),
	]
}

/// One process's scale as a row of facts that wrap between facts, never
/// inside one: its name, when there are several, and size in mono, then
/// instances and sleep in words, as `scale_words` writes them.
fn scale_line(name: Option<&str>, scale: &ProcessScale) -> Element {
	let words = scale_words(scale);
	let facts =
		words
			.split(" · ")
			.enumerate()
			.map(|(index, fact)| {
				// The size is the cloud's own name for it, after the process's;
				// instances and sleep are plain words. One mono size on the
				// line: the size, the process's name and the instances' figure
				// at the words' size.
				if index == 0 {
					View()
						.class("flex-row items-center gap-x-2")
						.test_id("pair")
						.children(name.map(|name| {
							Text(format!("{name}:")).class(style::figure_for(style::BODY))
						}))
						.child(Text(fact.to_owned()).class(style::figure_for(style::SECONDARY)))
				} else {
					crate::components::figured(
						fact,
						style::SECONDARY,
						style::figure_for(style::SECONDARY),
					)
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
