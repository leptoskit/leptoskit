//! `/organizations`: your organisations and your role in each, and an
//! inline form to make another (`docs/agents/cloud-design.md` §14.1).

use leptoskit::native::Role;
use leptoskit::native::Capitalize;
use leptoskit::native::SubmitLabel;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit_cloud::access::RESERVED_ORGANIZATION_SLUGS;
use leptoskit_cloud::access::Role as OrganizationRole;
use leptoskit_cloud::account::CreateOrganization;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::slug::Slug;

use crate::components::Kind;
use crate::components::field_focused;
use crate::components::focus_ring;
use crate::components::plain_button;
use crate::console::Console;
use crate::console::Load;
use crate::console::rpc_code;
use crate::console::rpc_problem;
use crate::console::slug_taken;
use crate::data::plan_name;
use crate::routes::Navigation;
use crate::style;

/// A role as the console names it.
#[must_use]
pub const fn role_name(role: OrganizationRole) -> &'static str {
	match role {
		OrganizationRole::Owner => "Owner",
		OrganizationRole::Admin => "Admin",
		OrganizationRole::Developer => "Developer",
		OrganizationRole::Billing => "Billing",
		OrganizationRole::Viewer => "Viewer",
	}
}

/// The new organisation's slug: the one typed, or else one made from the
/// name, and what's wrong with it, checked as it's typed.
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

	if RESERVED_ORGANIZATION_SLUGS.contains(&slug.as_str()) {
		let problem = "That slug is one of the console's own addresses; choose another.".to_owned();
		return (slug, Some(problem));
	}

	let problem = Slug::parse(&slug)
		.err()
		.map(|error| crate::console::slug_problem(&error));
	(slug, problem)
}

/// `words` with a capital first.
fn capitalised(words: &str) -> String {
	let mut letters = words.chars();
	letters
		.next()
		.map(|first| first.to_uppercase().chain(letters).collect())
		.unwrap_or_default()
}

/// The form for a new organisation, as it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
	/// The name.
	pub name: String,
	/// The slug it will get.
	pub slug: String,
	/// What's wrong with the slug.
	pub slug_problem: Option<String>,
	/// Whether the slug's problem is the server's: taken. Focus went to the
	/// field, which reads it then.
	pub slug_refused: bool,
	/// Whether it's being made.
	pub creating: bool,
	/// Why making it failed.
	pub problem: Option<String>,
	/// At the limit of organisations one person may make, said before
	/// anyone types: how many, and what makes room.
	pub full: Option<String>,
}

/// Everything the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrganizationsPage {
	/// The organisations.
	pub list: Load<Vec<OrganizationSummary>>,
	/// The form, while it's open.
	pub form: Option<Form>,
}

impl OrganizationsPage {
	/// The page the console's state calls for.
	#[must_use]
	pub fn read(console: &Console) -> Self {
		let new = console.new_organization;
		let form = new.open.get().then(|| {
			let name = new.name.get();
			let typed = new.slug.get();
			let (slug, slug_problem) = slug_for(&name, typed.as_deref());
			let refused = new.create.error();
			let slug_refused = refused
				.as_ref()
				.is_some_and(|error| rpc_code(error).as_deref() == Some("slug_taken"));
			let room = match console.me() {
				Load::Ready(me) => me.organization_room.filter(|room| room.full()),
				_ => None,
			};
			let at_limit = room.as_ref().map(|room| room.at_limit());
			Form {
				full: room.map(|room| {
					format!(
						"{} ({}), so a new one would be refused. To make room, {}.",
						capitalised(&room.at_limit()),
						room.counted(),
						room.way_on()
					)
				}),
				name,
				slug_problem: slug_problem.or_else(|| slug_refused.then(|| slug_taken(&slug))),
				slug_refused,
				slug,
				creating: new.create.is_pending(),
				problem: refused.filter(|_| !slug_refused).map(|error| {
					match (rpc_code(&error).as_deref(), &at_limit) {
						// The way on is said over the form.
						(Some("quota_exceeded"), Some(at_limit)) => {
							format!(
								"The organisation wasn't created: {at_limit}. What makes room \
								 is said above."
							)
						}
						_ => format!("The organisation wasn't created. {}", rpc_problem(&error)),
					}
				}),
			}
		});

		Self {
			list: Load::of(&console.organizations, rpc_problem),
			form,
		}
	}
}

/// `/organizations`.
pub fn page(navigation: &Navigation) -> Element {
	let console = Console::get();
	view(&console, navigation, &OrganizationsPage::read(&console))
}

/// The page.
pub fn view(console: &Console, navigation: &Navigation, page: &OrganizationsPage) -> Element {
	let console = *console;
	let new = console.new_organization;
	let header = View()
		.class("flex-row flex-wrap items-start gap-x-3 gap-y-4")
		.child(
			Heading(1, "Your organisations")
				.class(style::PAGE_TITLE)
				.class("grow"),
		)
		.children(page.form.is_none().then(|| {
			focus_ring(
				console.focus,
				"organizations-create",
				crate::components::raised(
					plain_button(Kind::Primary, "New organisation", None, move || {
						new.create.reset();
						new.open.set(true);
						console.field_focus.request();
					})
					.focus_on(console.back_focus),
				),
			)
			.class("-my-1")
		}));
	let list = match &page.list {
		Load::Loading => super::loading("Loading organisations", &["h-20 w-full", "h-20 w-full"]),
		Load::Failed(error) => {
			let organizations = console.organizations;
			super::load_failed("your organisations", error, move || {
				drop(organizations.refetch());
			})
		}
		Load::Ready(organizations) => View()
			.class("flex-col gap-4")
			.role(Role::List)
			.accessibility_label("Your organisations")
			.children(
				organizations
					.iter()
					.map(|organization| row(&console, organization)),
			),
	};

	View()
		.class("flex-col gap-6")
		.class(style::PAGE_NARROW)
		.test_id("organizations")
		.child(header)
		.children(
			page.form
				.as_ref()
				.map(|form| self::form(&console, navigation, form)),
		)
		.child(list)
}

fn row(console: &Console, organization: &OrganizationSummary) -> Element {
	let console = *console;
	let href = format!("/{}", organization.slug);
	// With several, the one the tab bar's Projects, Billing and Settings
	// open is marked, so a phone says which one you're in.
	let current = console.whoami.data().is_some_and(|me| {
		me.organizations.len() > 1
			&& crate::console::remembered(&me, console.last_organization())
				.is_some_and(|remembered| remembered.slug == organization.slug)
	});
	let mut facts = Vec::new();
	if current {
		facts.push(
			View()
				.class(style::CURRENT_FACT)
				.child(crate::components::glyph(crate::components::ICON_CHECK))
				// The word gives the fact its baseline, so it sits on the
				// line the other facts do; the check is centred on it.
				.child(Text("Current").class(style::FIELD_LABEL).test_id("baseline")),
		);
	}
	// Each fact says what it is in its own words, seen and heard alike:
	// what kind of organisation it is first, then a role's name, and the
	// plan named a plan, so a wrapped line never leaves "Personal" alone.
	if organization.personal {
		facts.push(Text("Personal").class(style::SECONDARY));
	}
	facts.push(Text(role_name(organization.role).to_owned()).class(style::SECONDARY));
	facts.push(Text(format!("{} plan", plan_name(&organization.plan))).class(style::SECONDARY));

	View()
		.class(style::CARD)
		.role(Role::ListItem)
		.child(
			View()
				.class(style::CARD_HEADER)
				// The name and the slug beside it share a baseline, though
				// their sizes and faces differ.
				.test_id("pair")
				.child(focus_ring(
					console.focus,
					&format!("organization-{}", organization.slug),
					Pressable(format!("{}: projects", organization.name))
						.href(href)
						.class("-my-2 min-h-11 flex-col justify-center gap-px cursor-pointer").class(style::PRESS)
						// A heading, as a project card's name is, so heading
						// navigation finds each organisation.
						.child(
							Heading(2, organization.name.clone())
								.class(style::CARD_TITLE)
								.class(style::LINK_HOVER)
								.test_id("link-words"),
						)
						.child(
							View()
								.class(style::LINK_LINE)
								.test_id("link-line")
								.aria_hidden(true),
						),
				)
				// On the name's baseline, not the header's top.
				.test_id("baseline"))
				// Seen as a path; heard as what it is.
				.child(
					View()
						.class("flex-row min-w-0 shrink")
						.child(Text("Address: ").test_id("spoken"))
						.child(
							Text(format!("/{}", organization.slug))
								.class(style::SLUG_PATH)
								.class("min-w-0 shrink")
								.test_id("address"),
						),
				),
		)
		.child(crate::components::facts_row(facts))
}

fn form(console: &Console, navigation: &Navigation, form: &Form) -> Element {
	let console = *console;
	let new = console.new_organization;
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
			.autocomplete("organization")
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
	// Create is always pressable; pressed with something missing, the
	// fields say what.
	let ready =
		!form.name.trim().is_empty() && form.slug_problem.is_none() && !form.slug.is_empty();
	let name_problem =
		(new.tried.get() && form.name.trim().is_empty()).then(|| "Give it a name.".to_owned());
	let name_missing = form.name.trim().is_empty();
	let field_focus = console.field_focus;
	let next_field = console.next_field;
	let create = {
		let navigation = navigation.clone();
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

			new.tried.set(false);
			let to = format!("/{slug}");
			let navigation = navigation.clone();
			new.create.mutate_with(
				CreateOrganization {
					slug: slug.clone(),
					name: name.clone(),
				},
				MutateCallbacks::new()
					// A taken slug is the Slug field's: focus goes there.
					.on_error(move |error| {
						if rpc_code(&error.error).as_deref() == Some("slug_taken") {
							crate::focus::again(next_field);
						}
					})
					.on_success(move |_| {
					new.open.set(false);
					new.name.set(String::new());
					new.slug.set(None);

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
	// At the limit it would be refused: it stays pressable, but isn't the
	// form's loudest thing, and says why as it's reached.
	let at_limit = form.full.is_some();
	let create_button = plain_button(
		if at_limit { Kind::Secondary } else { Kind::Primary },
		"Create organisation",
		form.creating.then_some("Creating…"),
		create,
	);
	let create_button = if at_limit {
		create_button.aria_described_by(["organization-full-said"])
	} else {
		crate::components::raised(create_button)
	};

	View()
		.class(style::CARD)
		.role(Role::Form)
		.accessibility_label("New organisation")
		.child(
			View()
				.class(style::FORM_HEAD)
				.child(Heading(2, "New organisation").class(style::CARD_TITLE))
				.child(
					Text("A team's own address, projects, plan and bill, with the people you invite.")
						.class(style::SECONDARY),
				),
		)
		// At the limit, before anyone types: Create would be refused.
		.children(form.full.as_ref().map(|full| {
			crate::components::status_said(crate::components::Tone::Warn, "At the limit:", full)
				.id("organization-full-said")
		}))
		.child(field_focused("organization-name", "Name", name, name_problem.as_deref()))
		.child(super::new_project::slug_field(
			// A problem a press brought to light moved focus to the field,
			// which reads it: it isn't said politely as well.
			form.slug_refused || (new.tried.get() && new.slug.get().is_none()),
			"organization-slug",
			slug,
			// While the slug follows the name, a problem with it waits for
			// Create: "A" on the way to "Acme" isn't wrong yet.
			form.slug_problem
				.as_deref()
				.filter(|_| form.slug_refused || new.slug.get().is_some() || new.tried.get()),
			// As New project says it: the address in mono, "…" until
			// there's a slug.
			View()
				.class("flex-row flex-wrap items-center gap-x-2")
				.child(Text("Its address in the console and on the command line:").class(style::MUTED).class("min-w-0 shrink"))
				.child(
					Text(if form.slug.is_empty() {
						"/…".to_owned()
					} else {
						format!("/{}", form.slug)
					})
					.class(style::SLUG_PATH),
				),
		))
		// Kept in place, so the button under it keeps focus as it comes.
		.child(crate::components::problem_kept(form.problem.as_deref()))
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-3")
				.child(focus_ring(console.focus, "organization-create", create_button))
				.child(focus_ring(
					console.focus,
					"organization-cancel",
					plain_button(Kind::Quiet, "Cancel", None, move || {
						new.open.set(false);
						new.create.reset();
						console.back_focus.request();
					}),
				)),
		)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_slug_follows_the_name_until_it_is_typed() {
		assert_eq!(slug_for("Acme Labs", None), ("acme-labs".to_owned(), None));
		assert_eq!(
			slug_for("Acme Labs", Some("acme")),
			("acme".to_owned(), None)
		);
		assert_eq!(slug_for("", None), (String::new(), None));
	}

	#[test]
	fn console_addresses_and_broken_slugs_are_caught_as_they_are_typed() {
		let (_, problem) = slug_for("", Some("device"));
		assert_eq!(
			problem.as_deref(),
			Some("That slug is one of the console's own addresses; choose another.")
		);
		let (_, problem) = slug_for("", Some("ab"));
		assert_eq!(
			problem.as_deref(),
			Some("A slug has 3 to 40 characters, and this has 2; choose another.")
		);
		// What's wrong is named, with the nearest slug that keeps the rules.
		let (_, problem) = slug_for("", Some("my app"));
		assert_eq!(
			problem.as_deref(),
			Some("A slug is lower-case letters, digits and hyphens, so no spaces: try “my-app”.")
		);
		let (_, problem) = slug_for("", Some("1acme"));
		assert_eq!(
			problem.as_deref(),
			Some("A slug starts with a lower-case letter: try “acme”.")
		);
		let (slug, problem) = slug_for("Go", None);
		assert_eq!(slug, "");
		assert_eq!(
			problem.as_deref(),
			Some("Choose a slug: 3 to 40 lower-case letters, digits and hyphens.")
		);
	}
}
