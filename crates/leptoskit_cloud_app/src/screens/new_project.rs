//! `/<org>/new`: a new project (`docs/agents/cloud-design.md` §8).
//!
//! Two ways in, side by side: from the terminal, for an app that already
//! exists, where `lk cloud launch` creates the project and ships its first
//! release; or an empty project made here, to deploy to later. The starter
//! and GitHub paths need operations the control plane doesn't have yet
//! (§20), so they aren't offered rather than shown as dead ends.

use leptoskit::native::Capitalize;
use leptoskit::native::Role;
use leptoskit::native::SubmitLabel;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit::rpc::FnError;
use leptoskit_cloud::access::RESERVED_PROJECT_SLUGS;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::projects::CreateProject;
use leptoskit_cloud::projects::Detected;
use leptoskit_cloud::slug::Slug;

use crate::components::GetStarted;
use crate::components::Kind;
use crate::components::Tone;
use crate::components::field_while_typing;
use crate::components::focus_ring;
use crate::components::link;
use crate::components::plain_button;
use crate::console::Console;
use crate::console::Load;
use crate::console::rpc_code;
use crate::console::rpc_refusal;
use crate::console::slug_taken;
use crate::routes::Navigation;
use crate::routes::OrgNew;
use crate::routes::Route;
use crate::shell::current_organization;
use crate::style;

/// The id of the form's own refusal, which describes Create.
const CREATE_PROBLEM: &str = "new-project-create-problem";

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
	/// Whether Create was refused at the plan's limit: a way back up to
	/// what makes room follows it.
	pub refused_full: bool,
	/// The organisation has as many projects as its plan allows, said
	/// before anyone types: how many, and the way on.
	pub full: Option<Full>,
}

/// An organisation at its plan's project limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Full {
	/// The sentence said before anyone types: how many projects it has,
	/// what the plan allows, and that a new one would be refused. Create
	/// is described by it.
	pub said: String,
	/// What makes room, after it.
	pub way: String,
	/// Said under the form once a press was refused: short, and followed
	/// by a way back up to what makes room.
	pub refused: String,
	/// The projects, by link: for someone who may delete one, where each
	/// project's page shows the command.
	pub projects: Option<(String, String)>,
	/// Billing, where this person can move the organisation to another
	/// plan.
	pub billing: Option<String>,
	/// On a cloud that takes no payment, an operator grants the plan:
	/// Operator's grant form is the way on.
	pub grants: bool,
	/// For someone who can take none of those steps, where to see who can:
	/// the organisation's members and their roles.
	pub members: Option<String>,
}

/// [`Full`] for `organization`, once its plan and projects have loaded:
/// `None` while it has room, or while the plan allows any number.
fn full(console: &Console, organization: &OrganizationSummary) -> Option<Full> {
	use leptoskit_cloud::access::Permission;

	let plan = super::plan_of(console, &organization.slug)?;
	let limit = plan.limits.projects?;
	let count = u64::try_from(console.projects.data()?.len()).unwrap_or(u64::MAX);

	if count < limit {
		return None;
	}

	let sells = console
		.billing
		.plans
		.data()
		.is_some_and(|plans| plans.sells);
	let operator = matches!(console.me(), Load::Ready(me) if me.operator);
	let role = organization.role;

	// Room is made by deleting one, which only some roles may do, or by
	// another plan, which the cloud sells or its operators grant: the
	// server's refusal says it in the same words.
	let way = leptoskit_cloud::billing::project_room(
		&organization.name,
		&organization.slug,
		role,
		sells,
		operator,
		leptoskit_cloud::billing::Said::Console,
	);
	let has =
		leptoskit_cloud::billing::projects_at_limit(&organization.name, count, limit, &plan.name);
	let projects = role.allows(Permission::DeleteProject).then(|| {
		(
			format!("Projects in {} →", organization.name),
			format!("/{}", organization.slug),
		)
	});
	let billing = (sells && role.allows(Permission::ManageBilling))
		.then(|| format!("/{}/settings/billing", organization.slug));
	let grants = !sells && operator;
	// Asked to ask someone, the person is shown where to see who.
	let members = (projects.is_none() && billing.is_none() && !grants)
		.then(|| format!("/{}/settings/organization", organization.slug));
	Some(Full {
		said: format!("{has}, so a new one would be refused."),
		way: format!("To make room, {way}."),
		refused: format!("The project wasn't created: {has}."),
		projects,
		billing,
		grants,
		members,
	})
}

/// Everything the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
	clippy::large_enum_variant,
	reason = "read once for each draw and never kept in a list"
)]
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
						let slug_refused = refused
							.as_ref()
							.is_some_and(|error| rpc_code(error).as_deref() == Some("slug_taken"));
						let name_problem = (new.tried.get() && name.trim().is_empty())
							.then(|| "Give it a name.".to_owned());
						let full_now = full(console, organization);
						let refused_full = full_now.is_some()
							&& refused.as_ref().is_some_and(|error| {
								rpc_code(error).as_deref() == Some("quota_exceeded")
							});
						Self::Ready {
							organization: organization.clone(),
							form: Form {
								name,
								name_problem,
								slug_problem: slug_problem
									.or_else(|| slug_refused.then(|| slug_taken(&slug))),
								slug_refused,
								refused_full,
								slug,
								creating: new.create.is_pending(),
								problem: refused
									.filter(|_| !slug_refused)
									.map(|error| refusal(&error, organization, full_now.as_ref())),
								full: full_now,
							},
						}
					}
				}
			}
		}
	}
}

/// Why the project wasn't created, over the button. At the plan's limit it's
/// what the sentence above the form says, in the console's words.
fn refusal(error: &FnError, organization: &OrganizationSummary, full: Option<&Full>) -> String {
	if rpc_code(error).as_deref() != Some("quota_exceeded") {
		return format!("The project wasn't created. {}", rpc_refusal(error));
	}

	full.map_or_else(
		|| {
			format!(
				"The project wasn't created: {}'s plan allows no more projects.",
				organization.name
			)
		},
		|full| full.refused.clone(),
	)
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
#[expect(clippy::too_many_lines, reason = "one page, top to bottom")]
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
		// Someone who can't make one is told who does.
		NewProjectPage::Ready { organization, .. }
			if !organization
				.role
				.allows(leptoskit_cloud::access::Permission::CreateProject) =>
		{
			use leptoskit_cloud::access::Permission;
			use leptoskit_cloud::access::who_may;
			// Who makes projects and who gives roles, from the rule the
			// server refuses by, so the words never drift from it.
			let makers = who_may(Permission::CreateProject);
			let givers = who_may(Permission::ManageMembers).replace(" and ", " or ");
			vec![
				View()
					.class(style::PAGE_HEAD)
					.child(Heading(1, "New project").class(style::PAGE_TITLE))
					.child(
						Text(format!(
							"As {} in {}, you can't make projects.",
							organization.role.in_a_sentence(),
							organization.name
						))
						.class(style::SECONDARY),
					),
				// Who to ask, on a card as the creator's two ways are, with
				// the members' list it points to; as wide as a form.
				View().class(style::PAGE_NARROW).child(
					View()
						.class(style::CARD)
						.role(Role::Region)
						.accessibility_label("Ask for a project")
						.child(
							View()
								.class(style::CARD_HEAD)
								.child(Heading(2, "Ask for a project").class(style::CARD_TITLE))
								.child(
									Text(format!(
										"{}'s {makers} make them: ask one of them to make it, or \
										 ask one of its {givers} to give you the developer role.",
										organization.name,
									))
									.class(style::SECONDARY),
								),
						)
						.child(link(
							"See the members and their roles in Organisation settings →",
							format!("/{}/settings/organization", organization.slug),
						)),
				),
				// The way back, as the creator's page ends with it.
				link(
					format!("Projects in {} →", organization.name),
					format!("/{}", organization.slug),
				),
			]
		}
		NewProjectPage::Ready { organization, form } => vec![
			View()
				.class(style::PAGE_HEAD)
				.child(Heading(1, "New project").class(style::PAGE_TITLE))
				.child(
					Text(if form.full.is_some() {
						format!(
							"Once {} has room for another, either way below makes a project in it, \
							 with a production environment.",
							organization.name
						)
					} else {
						format!(
							"Two ways in. Both make a project in {}, with a production environment.",
							organization.name
						)
					})
					.class(style::SECONDARY),
				)
				// At the plan's limit, before anyone types and before the
				// jump past it: both ways would be refused, so it's said
				// first, and Create is described by it.
				.child(
					View()
						.class("flex-col")
						.class(if form.full.is_some() { "" } else { "hidden" })
						.test_id("new-project-full")
						// A refused press's "How to make room ↑" brings
						// focus back here, marked as it lands.
						.children(form.full.as_ref().map(|full| {
							// Named, so arriving here says where; its ring
							// shows only where a jump landed.
							// On the page, not in a card: as wide as its words,
							// so its ring doesn't run past the cards under it.
							let landed = console.new_project.landed.get();
							View()
								.class(style::AT_LIMIT_PAGE)
								.test_id(if landed { "lands-here" } else { "at-limit" })
								.id("new-project-full-group")
								.role(Role::Group)
								.accessibility_label("At the plan's limit")
								// Named for the state, so described by the fact
								// alone and the way on: the name isn't said
								// twice.
								.aria_described_by([
									"new-project-full-fact",
									"new-project-full-way",
								])
								// Focusable only while a jump lands on it, so
								// a click on its words doesn't take focus
								// there.
								.with_aria(|aria| aria.tab_index = landed.then_some(-1))
								.focus_on(console.new_project.full_focus)
								// The ring is the landing's: once focus
								// leaves, a click on the words doesn't bring
								// it back.
								.on(NativeEventSlot::Blur, {
									let landed = console.new_project.landed;
									move |_| {
										// Not when the window loses focus: focus comes back here.
										if crate::focus::page_has_focus() {
											landed.set(false);
										}

										EventOutcome::Unhandled
									}
								})
								.child(
									crate::components::status_said_ink_with(
										Tone::Warn,
										"At the plan's limit:",
										&full.said,
										Some("new-project-full-fact"),
									)
									.id("new-project-full-said"),
								)
								.child(
									View()
										.class(style::AT_LIMIT_WAY)
										.child(
											crate::components::prose(&full.way, style::SECONDARY)
												.id("new-project-full-way"),
										)
										.child(
											View()
												.class(style::AT_LIMIT_LINKS)
												.children(
													full.projects
														.clone()
														.map(|(words, href)| link(words, href)),
												)
												.children(
													full.billing.clone().map(|href| {
														link("Plans in Billing →", href)
													}),
												)
												.children(full.grants.then(|| {
													super::billing::grant_link(
														console,
														organization,
														(
															"New project".to_owned(),
															format!("/{}/new", organization.slug),
														),
													)
												}))
												.children(full.members.clone().map(|href| {
													link(
														"See the members and their roles in \
														 Organisation settings →",
														href,
													)
												})),
										),
								)
						})),
				)
				// Stacked, the empty project's form is a long way down:
				// this takes focus straight to its name.
				// At the limit, to its heading: the warning above already
				// said Create would be refused.
				.child({
					let field = console.field_focus;
					let heading = console.new_project.form_focus;
					let landed = console.new_project.form_landed;
					let at_limit = form.full.is_some();
					// At the limit, a step clear of the warning's links, so
					// it reads as the page's own.
					focus_ring(
						console.focus,
						"new-project-jump",
						plain_button(
							Kind::Quiet,
							"Start with an empty project ↓",
							None,
							move || {
								if at_limit {
									landed.set(true);
									heading.request();
								} else {
									field.request();
								}
							},
						),
					)
					.class("xl:hidden")
					.class(if at_limit { "mt-3" } else { "" })
				}),
			View()
				.class("grid grid-cols-1 xl:grid-cols-2 gap-4 items-stretch")
				.child(terminal(console, organization))
				.child(empty_form(console, navigation, organization, form)),
			// The warning at the limit links them already.
			link(
				format!("Projects in {} →", organization.name),
				format!("/{}", organization.slug),
			)
			.class(
				if form
					.full
					.as_ref()
					.is_some_and(|full| full.projects.is_some())
				{
					"hidden"
				} else {
					""
				},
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
	View()
		.class(style::CARD)
		.test_id("new-project-terminal")
		.child(Heading(2, "From your terminal").class(style::CARD_TITLE))
		// Its first line, what the steps use, sits under the title as a
		// card's purpose does (`style::CARD_HEAD`), level with the empty
		// project card's beside it.
		.child(
			GetStarted {
				host: console.host(),
				organization: (!organization.personal).then(|| organization.slug.clone()),
				level: 3,
				explain_launch: true,
			}
			.build(console.copied)
			.class("-mt-2"),
		)
}

/// An empty project, made here, to deploy to later.
#[expect(
	clippy::too_many_lines,
	reason = "one form, top to bottom: its fields, what went wrong, its buttons"
)]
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
						} else {
							// The refusal over Create pushed it down: it comes
							// back into view, with focus, which it takes from a
							// field (the keyboard's Go) so a phone's keyboard
							// no longer hides it, and reads the refusal.
							crate::focus::again(new.create_focus);
							new.refused.request();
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
	// At the plan's limit it would be refused: it stays pressable, but
	// isn't the page's loudest thing, and says why as it's reached.
	let at_limit = form.full.is_some();
	let create_button = plain_button(
		if at_limit {
			Kind::Secondary
		} else {
			Kind::Primary
		},
		"Create project",
		form.creating.then_some("Creating…"),
		create,
	)
	.focus_on(new.create_focus);
	// Refused, it's described by the refusal, which focus comes back to
	// it with; at the limit otherwise, by the warning's first sentence.
	let create_button = if form.problem.is_some() {
		create_button.aria_described_by([CREATE_PROBLEM])
	} else if at_limit {
		create_button.aria_described_by(["new-project-full-said"])
	} else {
		create_button
	};

	let hint = slug_hint(
		&format!("/{}/", organization.slug),
		"my-app",
		&form.slug,
		form.slug_problem.is_some(),
	);

	// Where the jump at the limit lands, the form named as it's reached,
	// ringed on its own edge as it lands; once focus leaves, a click on its
	// words draws none.
	let landed = new.form_landed.get();
	let card = View()
		.class(style::CARD)
		.role(Role::Form)
		.accessibility_label("Start with an empty project")
		.test_id(if landed {
			"lands-here"
		} else {
			"new-project-empty"
		})
		// Focusable only while the jump lands, so a click on its blank parts
		// doesn't move focus.
		.with_aria(|aria| aria.tab_index = landed.then_some(-1))
		.focus_on(new.form_focus)
		.on(NativeEventSlot::Blur, {
			let landed = new.form_landed;
			move |_| {
				// Not when the window loses focus: focus comes back here.
				if crate::focus::page_has_focus() {
					landed.set(false);
				}

				EventOutcome::Unhandled
			}
		});

	card.child(
		View()
			.class(style::FORM_HEAD)
			.child(Heading(2, "Start with an empty project").class(style::CARD_TITLE))
			.child(
				Text(
					"Make the project now, and ship to it later: its page shows the commands \
						 to run in the app's folder.",
				)
				.class(style::SECONDARY),
			),
	)
	.child(crate::components::field_focused_also(
		"project-name",
		"Name",
		name,
		form.name_problem.as_deref(),
		// At the plan's limit, the warning over the page is heard with it:
		// its first sentence, short, as Create's is; what makes room is
		// over the form.
		form.full.is_some().then_some("new-project-full-said"),
	))
	.child(slug_field(
		// A problem a press brought to light moved focus to the field,
		// which reads it: it isn't said politely as well.
		form.slug_refused || (new.tried.get() && new.slug.get().is_none()),
		"project-slug",
		slug,
		// While the slug follows the name, a problem with it waits for
		// Create: "A" on the way to "Acme" isn't wrong yet.
		form.slug_problem
			.as_deref()
			.filter(|_| form.slug_refused || new.slug.get().is_some() || new.tried.get()),
		crate::components::prose(&hint, style::MUTED),
	))
	// Kept in place, so the button under it keeps focus as it comes.
	// Refused at the limit, a way back to what makes room ends it: on
	// a phone that's screens up.
	.child(crate::components::problem_kept_with(
		CREATE_PROBLEM,
		form.problem.as_deref(),
		form.refused_full.then(|| {
			let full_focus = new.full_focus;
			focus_ring(
				console.focus,
				"project-room",
				plain_button(Kind::Quiet, "How to make room ↑", None, move || {
					new.landed.set(true);
					full_focus.request();
				}),
			)
		}),
	))
	// One row, so Create keeps its place, and focus, as the refusal
	// comes, and is brought back into view after it.
	.child(
		View()
			.class("flex-row flex-wrap items-center gap-3")
			.test_id("create-row")
			.reveal_on(new.refused, ScrollAlign::Nearest)
			.child(focus_ring(
				console.focus,
				"project-create",
				if at_limit {
					create_button
				} else {
					crate::components::raised(create_button)
				},
			)),
	)
}

/// The Slug field's hint: the rule, then the address as code, one
/// sentence that wraps as words do. Before a slug, and while the one
/// typed is refused, an example's address rather than one that can't
/// exist: the slug the refusal suggests, where it suggests one, so the
/// hint and the refusal never name two slugs; else `example`. `prefix`
/// is the address up to the slug, `/acme/`.
pub(crate) fn slug_hint(prefix: &str, example: &str, slug: &str, refused: bool) -> String {
	if slug.is_empty() || refused {
		let suggested = (!slug.is_empty())
			.then(|| Slug::suggest(slug).ok())
			.flatten()
			.map(|suggestion| suggestion.as_str().to_owned())
			.filter(|suggestion| suggestion != slug);
		let example = suggested.as_deref().unwrap_or(example);
		format!(
			"3 to 40 lower-case letters, digits and hyphens, such as `{example}`; its address is \
			 then `{prefix}{example}`."
		)
	} else {
		format!(
			"3 to 40 lower-case letters, digits and hyphens; its address is then `{prefix}{slug}`."
		)
	}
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
