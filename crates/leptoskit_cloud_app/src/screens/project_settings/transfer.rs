//! Moving a project to another organisation: where it goes, its slug there,
//! and its slug typed back, with what moves and what doesn't said first.

use std::sync::Arc;

use leptoskit::native::Capitalize;
use leptoskit::native::Keyboard;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit::query::SuccessArgs;
use leptoskit_cloud::access::RESERVED_PROJECT_SLUGS;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::projects::TransferProject;
use leptoskit_cloud::projects::TransferredProject;
use leptoskit_cloud::slug::Slug;

use super::Settings;
use crate::components::Choice;
use crate::components::Choosable;
use crate::components::Kind;
use crate::components::Tone;
use crate::components::focus_ring;
use crate::components::plain_button;
use crate::components::text_input;
use crate::console::Console;
use crate::console::project::Moved;
use crate::console::project::TransferForm;
use crate::console::project::project_moved;
use crate::console::rpc_code;
use crate::console::rpc_refusal;
use crate::console::slug_taken;
use crate::data::plan_name;
use crate::routes::Navigation;
use crate::style;

/// The id of the form's own refusal, which describes Move.
const MOVE_PROBLEM: &str = "project-move-problem";

/// The form, as it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
	/// The organisation it goes to: the one chosen, or the only one.
	pub to: Option<OrganizationSummary>,
	/// Its slug there.
	pub slug: String,
	/// What's wrong with that slug.
	pub slug_problem: Option<String>,
	/// Whether the server said it's taken there.
	pub slug_refused: bool,
	/// Whether its slug has been typed back.
	pub confirmed: bool,
}

impl Form {
	/// The form for `settings`' project, from what's chosen and typed.
	#[must_use]
	pub fn read(
		state: &TransferForm,
		settings: &Settings,
		goes_to: &[OrganizationSummary],
	) -> Self {
		let chosen = state.to.get();

		let to = match goes_to {
			[only] => Some(only.clone()),
			several => several
				.iter()
				.find(|organization| Some(&organization.slug) == chosen.as_ref())
				.cloned(),
		};

		let slug = state
			.slug
			.get()
			.unwrap_or_else(|| settings.project.slug.clone());
		let slug_refused = state
			.send
			.error()
			.is_some_and(|error| rpc_code(&error).as_deref() == Some("slug_taken"));

		Self {
			to,
			slug_problem: slug_problem(&slug).or_else(|| slug_refused.then(|| slug_taken(&slug))),
			slug_refused,
			slug,
			confirmed: state.confirm.get().trim() == settings.project.slug,
		}
	}
}

/// What's wrong with `slug` as a project's.
#[must_use]
pub fn slug_problem(slug: &str) -> Option<String> {
	if slug.is_empty() {
		return Some("Choose a slug: 3 to 40 lower-case letters, digits and hyphens.".to_owned());
	}

	if RESERVED_PROJECT_SLUGS.contains(&slug) {
		return Some("That slug is one of the console's own addresses; choose another.".to_owned());
	}

	Slug::parse(slug)
		.err()
		.map(|error| crate::console::slug_problem(&error))
}

/// What a move did, for the project's page to say once it's there.
#[must_use]
pub fn moved_sentence(moved: &Moved, organization: &str) -> String {
	let mut said = format!(
		"it's {organization}'s now, and kept running all the while. Link its app's folder again to \
		 deploy to it here."
	);

	let tokens = match moved.revoked_tokens {
		0 => None,
		1 => Some("the API token bound to it was revoked".to_owned()),
		count => Some(format!("the {count} API tokens bound to it were revoked")),
	};

	let roles = match moved.removed_roles {
		0 => None,
		1 => Some("the role given on it was taken back".to_owned()),
		count => Some(format!("the {count} roles given on it were taken back")),
	};

	let undone: Vec<String> = tokens.into_iter().chain(roles).collect();

	if !undone.is_empty() {
		said.push(' ');
		said.push_str(&crate::screens::capitalised(&undone.join(", and ")));
		said.push('.');
	}

	said
}

/// What a move did, on the project's own page.
pub fn moved_card(moved: &Moved, organization: &str) -> Element {
	View()
		.class(style::CARD)
		.role(Role::Status)
		.test_id("project-moved")
		.child(crate::components::status_said_ink(
			Tone::Good,
			&format!("Moved from {}:", moved.from),
			&moved_sentence(moved, organization),
		))
}

/// The card.
pub fn card(
	console: &Console,
	navigation: &Navigation,
	settings: &Settings,
	goes_to: &[OrganizationSummary],
) -> Element {
	let project = &settings.project;
	let from = &settings.organization.name;
	let card = View()
		.class(style::CARD)
		.role(Role::Region)
		.accessibility_label("Move to another organisation")
		.test_id("project-move")
		.child(
			View()
				.class(style::CARD_HEAD)
				.child(Heading(2, "Move to another organisation").class(style::CARD_TITLE))
				.child(
					Text(format!(
						"{} moves with everything in it and keeps running at the same addresses: \
						 its environments, deployments, databases, variables, secrets and domains.",
						project.name
					))
					.class(style::SECONDARY),
				)
				.child(
					Text(format!(
						"The roles given on it alone are taken back, and API tokens bound to it \
						 are revoked: the other organisation's roles decide from then on. What it \
						 has used so far stays on {from}'s bill."
					))
					.class(style::SECONDARY),
				),
		);

	if goes_to.is_empty() {
		return card
			.child(
				Text(
					"There's nowhere to move it yet: you need to be an owner, an admin or a \
					 developer in another organisation.",
				)
				.class(style::BODY),
			)
			.child(crate::components::link(
				"Make an organisation in Your organisations →",
				"/organizations",
			));
	}

	card.child(form(console, navigation, settings, goes_to))
}

fn form(
	console: &Console,
	navigation: &Navigation,
	settings: &Settings,
	goes_to: &[OrganizationSummary],
) -> Element {
	let console = *console;
	let state = console.project_settings.transfer;
	let form = Form::read(&state, settings, goes_to);
	let project = settings.project.clone();
	let moving = state.send.is_pending();
	let tried = state.tried.get();
	let refused = state
		.send
		.error()
		.filter(|_| !form.slug_refused)
		.map(|error| {
			format!(
				"{} wasn't moved. {}",
				settings.project.name,
				rpc_refusal(&error)
			)
		});
	let start_again = move || {
		if !state.send.is_pending() {
			state.send.reset();
		}
	};
	let submit: Arc<dyn Fn() + Send + Sync> = {
		let (form, settings, navigation) = (form.clone(), settings.clone(), navigation.clone());
		Arc::new(move || send(&state, &form, &settings, &navigation))
	};
	let choice = Choice {
		id: "project-move-to".to_owned(),
		label: "Organisation".to_owned(),
		options: goes_to
			.iter()
			.map(|organization| Choosable {
				value: organization.slug.clone(),
				key: organization.slug.clone(),
				name: organization.name.clone(),
			})
			.collect(),
		chosen: form
			.to
			.as_ref()
			.map(|organization| organization.slug.clone()),
		required: true,
		problem: (tried && form.to.is_none())
			.then(|| "Choose the organisation it goes to.".to_owned()),
		note: form.to.as_ref().map(|to| {
			format!(
				"{} is on the {} plan, and pays for {} once it's there.",
				to.name,
				plan_name(&to.plan),
				project.name
			)
		}),
		enabled: !moving,
	}
	.build(
		console.focus,
		move |slug| {
			start_again();
			state.to.set(Some(slug));
		},
		None,
		state.to_focus,
	);
	let slug = text_input(
		&console,
		&form.slug,
		Keyboard::Text,
		!moving,
		move |text| {
			start_again();
			state.slug.set(Some(text.trim().to_lowercase()));
		},
		submit.clone(),
		Some(state.confirm_focus),
	)
	.class(style::MONO)
	.capitalize(Capitalize::None)
	.autocorrect(false)
	.focus_on(state.slug_focus);
	let confirm = text_input(
		&console,
		&state.confirm.get(),
		Keyboard::Text,
		!moving,
		move |text| {
			start_again();
			state.confirm.set(text.to_owned());
		},
		submit.clone(),
		None,
	)
	.class(style::MONO)
	.capitalize(Capitalize::None)
	.autocorrect(false)
	.focus_on(state.confirm_focus);
	let there = form.to.as_ref().map_or_else(
		|| "/<organisation>/".to_owned(),
		|to| format!("/{}/", to.slug),
	);
	let button = plain_button(
		Kind::Danger,
		"Move project",
		moving.then_some("Moving…"),
		move || submit(),
	)
	.focus_on(state.send_focus);
	let button = if refused.is_some() {
		button.aria_described_by([MOVE_PROBLEM])
	} else {
		button
	};

	View()
		.class("flex-col gap-4 w-full")
		.role(Role::Form)
		.accessibility_label(format!("Move {}", project.name))
		.child(choice)
		.child(crate::screens::new_project::slug_field(
			form.slug_refused || tried,
			"project-move-slug",
			slug,
			form.slug_problem.as_deref(),
			crate::components::prose(
				&crate::screens::new_project::slug_hint(
					&there,
					&project.slug,
					&form.slug,
					form.slug_problem.is_some(),
				),
				style::MUTED,
			),
		))
		.child(crate::components::field_focused(
			"project-move-confirm",
			&format!("Type {} to confirm", project.slug),
			confirm,
			(tried && !form.confirmed)
				.then(|| format!("Type `{}`, its slug now.", project.slug))
				.as_deref(),
		))
		.child(crate::components::problem_kept(
			MOVE_PROBLEM,
			refused.as_deref(),
		))
		.child(
			View()
				.class("flex-row items-center")
				.reveal_on(state.refused, ScrollAlign::Nearest)
				.child(focus_ring(console.focus, "project-move-send", button)),
		)
}

/// Moves the project as the form says, or says what's missing from it.
fn send(state: &TransferForm, form: &Form, settings: &Settings, navigation: &Navigation) {
	let state = *state;

	if state.send.is_pending() {
		return;
	}

	state.tried.set(true);

	// Focus goes to the first thing that's missing, so its problem is read.
	let Some(to) = &form.to else {
		return crate::focus::again(state.to_focus);
	};

	if slug_problem(&form.slug).is_some() {
		return crate::focus::again(state.slug_focus);
	}

	if !form.confirmed {
		return crate::focus::again(state.confirm_focus);
	}

	state.tried.set(false);
	let from = settings.organization.name.clone();
	let navigation = navigation.clone();
	state.send.mutate_with(
		TransferProject {
			organization: settings.organization.slug.clone(),
			project: settings.project.slug.clone(),
			to: to.slug.clone(),
			slug: Some(form.slug.clone()),
			confirm: settings.project.slug.clone(),
		},
		MutateCallbacks::new()
			// A taken slug is the Slug field's: focus goes there.
			.on_error(move |error| {
				if rpc_code(&error.error).as_deref() == Some("slug_taken") {
					crate::focus::again(state.slug_focus);
				} else {
					crate::focus::again(state.send_focus);
					state.refused.request();
				}
			})
			.on_success(
				move |args: SuccessArgs<TransferredProject, TransferProject, ()>| {
					let moved = args.data;
					let there = format!("/{}/{}", moved.organization, moved.project.slug);
					state.moved.set(Some(Moved {
						from,
						organization: moved.organization.clone(),
						project: moved.project.slug.clone(),
						revoked_tokens: moved.revoked_tokens,
						removed_roles: moved.removed_roles,
					}));
					project_moved(
						&args.client,
						&args.variables.organization,
						&args.variables.project,
						&moved,
						|| {
							if let Some(route) = crate::console::route_of(&there) {
								navigation.navigate(route);
							}
						},
					);
				},
			),
	);
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_move_says_what_it_undid_and_nothing_it_did_not() {
		let moved = |revoked_tokens, removed_roles| Moved {
			from: "Ana".to_owned(),
			organization: "acme".to_owned(),
			project: "web".to_owned(),
			revoked_tokens,
			removed_roles,
		};
		let nothing = "it's Acme's now, and kept running all the while. Link its app's folder \
		               again to deploy to it here.";

		assert_eq!(moved_sentence(&moved(0, 0), "Acme"), nothing);
		assert_eq!(
			moved_sentence(&moved(1, 0), "Acme"),
			format!("{nothing} The API token bound to it was revoked.")
		);
		assert_eq!(
			moved_sentence(&moved(2, 3), "Acme"),
			format!(
				"{nothing} The 2 API tokens bound to it were revoked, and the 3 roles given on it \
				 were taken back."
			)
		);
	}

	#[test]
	fn a_slug_is_held_to_a_projects_rules() {
		assert_eq!(slug_problem("web"), None);
		assert!(slug_problem("settings").is_some());
		assert!(slug_problem("new").is_some());
		assert!(slug_problem("Web").is_some());
		assert!(slug_problem("").is_some());
	}
}
