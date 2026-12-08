//! `/<org>/new`: a new project (`docs/agents/cloud-design.md` §8).
//!
//! Two ways in, side by side: from the terminal, for an app that already
//! exists, where `lk cloud launch` creates the project and ships its first
//! release; or an empty project made here, to deploy to later. The starter
//! and GitHub paths need operations the control plane doesn't have yet
//! (§20), so they aren't offered rather than shown as dead ends.

use leptoskit::native::Role;
use leptoskit::native::Capitalize;
use leptoskit::native::SubmitLabel;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit_cloud::access::RESERVED_PROJECT_SLUGS;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::projects::CreateProject;
use leptoskit_cloud::projects::Detected;
use leptoskit_cloud::slug::Slug;

use crate::components::CommandBlock;
use crate::components::Kind;
use crate::components::field_focused;
use crate::components::field_while_typing;
use crate::components::focus_ring;
use crate::components::link;
use crate::components::plain_button;
use crate::components::problem;
use crate::console::Console;
use crate::console::Load;
use crate::console::rpc_code;
use crate::console::rpc_problem;
use crate::console::slug_taken;
use crate::routes::Navigation;
use crate::routes::OrgNew;
use crate::routes::Route;
use crate::shell::current_organization;
use crate::style;

/// The empty project's form, as it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
	/// The name.
	pub name: String,
	/// The slug it will get.
	pub slug: String,
	/// What's missing from the name, once Create was pressed without one.
	pub name_problem: Option<String>,
	/// What's wrong with the slug.
	pub slug_problem: Option<String>,
	/// Whether the slug's problem is the server's: taken. Focus went to the
	/// field, which reads it then.
	pub slug_refused: bool,
	/// Whether it's being made.
	pub creating: bool,
	/// Why making it failed.
	pub problem: Option<String>,
}

/// Everything the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewProjectPage {
	/// The organisations haven't loaded.
	Loading,
	/// The person's organisations didn't load.
	Failed(String),
	/// No organisation by this slug that the person can see.
	NotFound {
		/// The slug in the address.
		slug: String,
	},
	/// The organisation, and the form.
	Ready {
		/// Where the project goes.
		organization: OrganizationSummary,
		/// The empty project's form.
		form: Form,
	},
}

/// A project's slug for `name`, or the one typed, and what's wrong with it.
#[must_use]
pub fn slug_for(name: &str, typed: Option<&str>) -> (String, Option<String>) {
	let slug = match typed {
		Some(typed) => typed.to_owned(),
		None => Slug::suggest(name).map_or_else(|_| String::new(), |slug| slug.as_str().to_owned()),
	};

	if slug.is_empty() {
		return (
			slug,
			(typed.is_some() || !name.trim().is_empty()).then(|| {
				"Choose a slug: 3 to 40 lower-case letters, digits and hyphens.".to_owned()
			}),
		);
	}

	if RESERVED_PROJECT_SLUGS.contains(&slug.as_str()) {
		let problem = "That slug is one of the console's own addresses; choose another.".to_owned();
		return (slug, Some(problem));
	}

	let problem = Slug::parse(&slug)
		.err()
		.map(|error| crate::console::slug_problem(&error));
	(slug, problem)
}

impl NewProjectPage {
	/// The page the console's state calls for on `route`.
	#[must_use]
	pub fn read(console: &Console, route: &OrgNew) -> Self {
		match console.me() {
			Load::Loading => Self::Loading,
			Load::Failed(error) => Self::Failed(error),
			Load::Ready(me) => {
				let current = Route::OrgNew(route.clone());
				match current_organization(&current, &me) {
					None => Self::NotFound {
						slug: route.org.clone(),
					},
					Some(organization) => {
						let new = console.new_project;
						let name = new.name.get();
						let typed = new.slug.get();
						let (slug, slug_problem) = slug_for(&name, typed.as_deref());
						let refused = new.create.error();
						let slug_refused = refused.as_ref().is_some_and(|error| {
							rpc_code(error).as_deref() == Some("slug_taken")
						});
						let name_problem = (new.tried.get() && name.trim().is_empty())
							.then(|| "Give it a name.".to_owned());
						Self::Ready {
							organization: organization.clone(),
							form: Form {
								name,
								name_problem,
								slug_problem: slug_problem
									.or_else(|| slug_refused.then(|| slug_taken(&slug))),
								slug_refused,
								slug,
								creating: new.create.is_pending(),
								problem: refused.filter(|_| !slug_refused).map(|error| {
									format!("The project wasn't created. {}", rpc_problem(&error))
								}),
							},
						}
					}
				}
			}
		}
	}
}

/// `/<org>/new`.
pub fn page(route: &OrgNew, navigation: &Navigation) -> Element {
	let console = Console::get();
	let page = NewProjectPage::read(&console, route);

	if matches!(page, NewProjectPage::NotFound { .. }) {
		super::respond_with(404);
	}

	view(&console, navigation, &page)
}

/// The page.
pub fn view(console: &Console, navigation: &Navigation, page: &NewProjectPage) -> Element {
	let body = match page {
		NewProjectPage::Loading => {
			vec![super::loading("Loading", &["h-10 w-64", "h-64 w-full"])]
		}
		NewProjectPage::Failed(error) => {
			let whoami = console.whoami;
			vec![super::load_failed("your organisations", error, move || {
				drop(whoami.refetch());
			})]
		}
		NewProjectPage::NotFound { slug } => vec![super::no_organization(slug)],
		NewProjectPage::Ready { organization, form } => vec![
			View()
				.class("flex-col gap-2")
				.child(Heading(1, "New project").class(style::PAGE_TITLE))
				.child(
					Text(format!(
						"Two ways in. Both make a project in {}, with a production environment.",
						organization.name
					))
					.class(style::SECONDARY),
				)
				// Stacked, the empty project's form is a long way down:
				// this takes focus straight to its name.
				.child({
					let field = console.field_focus;
					focus_ring(
						console.focus,
						"new-project-jump",
						plain_button(Kind::Quiet, "Or start with an empty project", None, move || {
							field.request();
						}),
					)
					.class("xl:hidden")
				}),
			View()
				.class("grid grid-cols-1 xl:grid-cols-2 gap-4 items-start")
				.child(terminal(console, organization))
				.child(empty_form(console, navigation, organization, form)),
			link(
				format!("Projects in {} →", organization.name),
				format!("/{}", organization.slug),
			),
		],
	};

	View()
		.class("flex-col gap-6 w-full")
		.test_id("new-project")
		.children(body)
}

/// From the terminal: `lk cloud launch` makes the project and ships it.
fn terminal(console: &Console, organization: &OrganizationSummary) -> Element {
	let host = console.host();
	let launch = crate::commands::launch(
		&host,
		(!organization.personal).then_some(organization.slug.as_str()),
	);

	View()
		.class(style::CARD)
		.test_id("new-project-terminal")
		.child(Heading(2, "From your terminal").class(style::CARD_TITLE))
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-x-3")
				.child(
					Text("These use lk, leptoskit's command line.")
						.class(style::SECONDARY)
						.class("min-w-0 shrink"),
				)
				.child(link("Install it ↗", crate::INSTALL_URL)),
		)
		// The same two steps as the welcome page, each command written once.
		.child(
			View()
				.class("flex-col gap-2")
				.child(Heading(3, "Make an app").class(style::BODY))
				.child(Text("Skip this if you have one.").class(style::SECONDARY))
				.child(
					CommandBlock {
						commands: vec!["lk new my-app --cloud".to_owned(), "cd my-app".to_owned()],
					}
					.build(console.copied),
				),
		)
		.child(
			View()
				.class("flex-col gap-2")
				.child(Heading(3, "Launch it").class(style::BODY))
				.child(
					Text("In the app's folder, connect your terminal (once), then launch:")
						.class(style::SECONDARY),
				)
				.child(
					CommandBlock {
						commands: vec![crate::commands::login(&host), launch],
					}
					.build(console.copied),
				)
				.child(
					Text(
						"Launch makes the project, shows what it will cost each month, and ships \
						 the first deployment when you say yes. The project then appears in \
						 Projects.",
					)
					.class(style::MUTED),
				),
		)
}

/// An empty project, made here, to deploy to later.
fn empty_form(
	console: &Console,
	navigation: &Navigation,
	organization: &OrganizationSummary,
	form: &Form,
) -> Element {
	let console = *console;
	let new = console.new_project;
	let typing = console.typing;
	let focus_events = |input: Element| {
		input
			.on(NativeEventSlot::Focus, move |_| {
				typing.set(true);
				EventOutcome::Unhandled
			})
			.on(NativeEventSlot::Blur, move |_| {
				typing.set(false);
				EventOutcome::Unhandled
			})
	};
	let name = focus_events(
		TextInput()
			.submit_label(SubmitLabel::Next)
			.value(form.name.clone())
			.placeholder("My app")
			.autocomplete("off")
			.focus_on(console.field_focus)
			.on_change(move |text: &str| {
				if !new.create.is_pending() {
					new.create.reset();
				}
				new.name.set(text.to_owned());
			}),
	);
	let slug = focus_events(
		TextInput()
			.submit_label(SubmitLabel::Go)
			.value(form.slug.clone())
			.placeholder("my-app")
			.class(style::MONO)
			.autocomplete("off")
			.capitalize(Capitalize::None)
			.autocorrect(false)
			.on_change(move |text: &str| {
				if !new.create.is_pending() {
					new.create.reset();
				}
				new.slug
					.set((!text.is_empty()).then(|| text.trim().to_lowercase()));
			}),
	);
	let ready =
		!form.name.trim().is_empty() && form.slug_problem.is_none() && !form.slug.is_empty();
	// Create can always be pressed: with something missing, the fields say
	// what, rather than a button that can't be reached saying nothing.
	let name_missing = form.name.trim().is_empty();
	let field_focus = console.field_focus;
	let next_field = console.next_field;
	let create = {
		let navigation = navigation.clone();
		let organization = organization.slug.clone();
		let slug = form.slug.clone();
		let name = form.name.trim().to_owned();
		move || {
			if !ready {
				// Focus goes to what's missing, so its problem is read.
				new.tried.set(true);
				if name_missing {
					crate::focus::again(field_focus);
				} else {
					crate::focus::again(next_field);
				}
				return;
			}

			let to = format!("/{organization}/{slug}");
			let navigation = navigation.clone();
			new.create.mutate_with(
				CreateProject {
					organization: organization.clone(),
					slug: slug.clone(),
					name: name.clone(),
					region: None,
					detected: Detected::default(),
				},
				MutateCallbacks::new()
					// A taken slug is the Slug field's: focus goes there.
					.on_error(move |error| {
						if rpc_code(&error.error).as_deref() == Some("slug_taken") {
							crate::focus::again(next_field);
						}
					})
					.on_success(move |_| {
					new.name.set(String::new());
					new.slug.set(None);
					new.tried.set(false);

					if let Some(route) = crate::console::route_of(&to) {
						navigation.navigate(route);
					}
				}),
			);
		}
	};

	// Enter on Name moves to Slug; Enter on Slug creates, as the keyboard's
	// Next and Go keys say.
	let name = name.on_key(move |key| {
		if key.is("Enter", false, false, false) {
			next_field.request();
			return EventOutcome::Handled;
		}

		EventOutcome::Unhandled
	});
	let slug = slug.focus_on(next_field).on_key({
		let create = create.clone();
		move |key| {
			if key.is("Enter", false, false, false) {
				create();
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		}
	});
	let create_button = plain_button(
		Kind::Primary,
		"Create project",
		form.creating.then_some("Creating…"),
		create,
	);

	let address = if form.slug.is_empty() {
		format!("/{}/…", organization.slug)
	} else {
		format!("/{}/{}", organization.slug, form.slug)
	};

	View()
		.class(style::CARD)
		.role(Role::Form)
		.accessibility_label("Start with an empty project")
		.test_id("new-project-empty")
		.child(Heading(2, "Start with an empty project").class(style::CARD_TITLE))
		.child(
			Text(
				"Make the project now, and ship to it later: its page shows the commands to \
				 run in your app's folder.",
			)
			.class(style::SECONDARY),
		)
		.child(field_focused("project-name", "Name", name, form.name_problem.as_deref()))
		.child(slug_field(
			form.slug_refused,
			"project-slug",
			slug,
			// While the slug follows the name, a problem with it waits for
			// Create: "A" on the way to "Acme" isn't wrong yet.
			form.slug_problem
				.as_deref()
				.filter(|_| form.slug_refused || new.slug.get().is_some() || new.tried.get()),
			View()
				.class("flex-row flex-wrap items-center gap-x-2")
				.child(Text("Its address in the console and on the command line:").class(style::MUTED).class("min-w-0 shrink"))
				.child(Text(address).class(style::CODE).class("text-[var(--cloud-ink-2)]")),
		))
		.children(form.problem.as_ref().map(|text| problem(text.clone())))
		.child(focus_ring(
			console.focus,
			"project-create",
			crate::components::raised(create_button),
		))
}

/// The Slug field, checked as it's typed: a problem is said politely. A
/// slug the server `refused` as taken moved focus to the field instead,
/// so the field reads it as focus arrives, and nothing says it twice.
pub(crate) fn slug_field(
	refused: bool,
	id: &str,
	input: Element,
	problem: Option<&str>,
	hint: Element,
) -> Element {
	if refused {
		crate::components::field_focused_hinted(id, "Slug", input, problem, hint)
	} else {
		field_while_typing(id, "Slug", input, problem, hint)
	}
}
