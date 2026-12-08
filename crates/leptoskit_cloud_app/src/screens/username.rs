//! The username at the top of the account page's Profile: the slug of the
//! person's own organisation, and the inline field that changes it
//! (`docs/agents/cloud-design.md` §14.5).

use leptoskit::native::Role;
use leptoskit::native::Capitalize;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit_cloud::access::Role as OrganizationRole;
use leptoskit_cloud::account::RenameOrganization;
use leptoskit_cloud::account::WhoAmI;

use crate::components::Kind;
use crate::components::field;
use crate::components::field_with_buttons;
use crate::components::focus_ring;
use crate::components::plain_button;
use crate::console::Console;
use crate::console::Load;
use crate::style;

/// The username, and its field while it's open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Username {
	/// The username now.
	pub slug: String,
	/// Whether the person owns their organisation, and so may change it.
	pub editable: bool,
	/// The field, while it's open.
	pub editing: Option<UsernameForm>,
}

/// The username's field, as it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsernameForm {
	/// What's typed.
	pub typed: String,
	/// What's wrong with it: the slug rules as it's typed, or the server's
	/// answer to the last save.
	pub problem: Option<String>,
	/// Whether it's being saved.
	pub saving: bool,
}

impl Username {
	/// The person's username from `whoami`, with the field as the console's
	/// state has it; `None` until `whoami` answers, or for a person with no
	/// organisation of their own.
	#[must_use]
	pub fn read(console: &Console) -> Option<Self> {
		let Load::Ready(me) = console.me() else {
			return None;
		};

		Self::of(console, &me)
	}

	fn of(console: &Console, me: &WhoAmI) -> Option<Self> {
		let own = me.organizations.iter().find(|org| org.personal)?;
		let state = console.username;
		let editing = state.editing.get().then(|| {
			let typed = state.typed.get();
			let problem = state.problem.get().or_else(|| {
				(typed != own.slug)
					.then(|| super::organizations::slug_for("", Some(&typed)).1)
					.flatten()
			});

			UsernameForm {
				typed,
				problem,
				saving: state.rename.is_pending(),
			}
		});

		Some(Self {
			slug: own.slug.clone(),
			editable: own.role == OrganizationRole::Owner,
			editing,
		})
	}
}

/// The server's refusal to rename to `typed`, as the field says it.
#[must_use]
pub fn refusal(typed: &str, message: &str) -> String {
	if message.starts_with("slug_taken") {
		format!("“{typed}” is taken; choose another.")
	} else {
		format!("Your username wasn't changed: {message}.")
	}
}

/// The username's row, or its field while it's open.
#[must_use]
pub fn view(console: &Console, username: &Username) -> Element {
	match &username.editing {
		Some(form) => editor(console, &username.slug, form),
		None => row(console, username),
	}
}

fn row(console: &Console, username: &Username) -> Element {
	let state = console.username;
	let land = console.field_focus;
	let current = username.slug.clone();

	// The section's heading names it, so the row is the value, in the mono
	// face identifiers take, and Edit beside it.
	View()
		.class("flex-row flex-wrap items-center gap-3")
		.child(
			Text(username.slug.clone())
				.class(style::BODY)
				.class(style::MONO),
		)
		.children(username.editable.then(|| {
			focus_ring(
				console.focus,
				"account-username-edit",
				plain_button(Kind::Quiet, "Edit", None, move || {
					state.problem.set(None);
					state.typed.set(current.clone());
					state.editing.set(true);
					land.request();
				})
				.accessibility_label("Edit username"),
			)
		}))
}

fn editor(console: &Console, current: &str, form: &UsernameForm) -> Element {
	let console = *console;
	let state = console.username;
	let typing = console.typing;
	let input = TextInput()
		.value(form.typed.clone())
		.placeholder(current.to_owned())
		.class(style::MONO)
		.autocomplete("username")
		.capitalize(Capitalize::None)
		.autocorrect(false)
		.focus_on(console.field_focus)
		.on_change(move |text: &str| {
			state.problem.set(None);
			state.typed.set(text.trim().to_lowercase());
		})
		.on(NativeEventSlot::Focus, move |_| {
			typing.set(true);
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			typing.set(false);
			EventOutcome::Unhandled
		});
	// Save is always pressable, so focus never lands on a control that
	// then goes away; a press with nothing new to save says why instead.
	let unchanged = form.typed.is_empty() || form.typed == current;
	let wrong = form.problem.is_some();
	let save = {
		let organization = current.to_owned();
		let slug = form.typed.clone();

		move || {
			if wrong {
				return;
			}

			if unchanged {
				state
					.problem
					.set(Some("That's already your username. Type a new one.".to_owned()));
				return;
			}

			let typed = slug.clone();
			// A personal organisation is called by its username, so the name
			// the top bar shows follows it.
			state.rename.mutate_with(
				RenameOrganization {
					organization: organization.clone(),
					slug: Some(slug.clone()),
					name: Some(slug.clone()),
				},
				MutateCallbacks::new()
					.on_success(move |_| state.editing.set(false))
					.on_error(move |error| {
						state.problem.set(Some(refusal(
							&typed,
							&crate::console::rpc_problem(&error.error),
						)));
					}),
			);
		}
	};
	let save_button = plain_button(
		Kind::Primary,
		"Save",
		form.saving.then_some("Saving…"),
		save,
	);

	let host = console.host();
	let consequences = if form.typed.is_empty() || form.typed == current {
		format!(
			"Your username is your console address, {host}/{current}, and what --org and \
			 [cloud].organization take. Environments you've deployed keep their addresses."
		)
	} else {
		let typed = &form.typed;
		format!(
			"Your console address becomes {host}/{typed}, and commands take --org {typed}; update \
			 [cloud].organization in any project that names {current}. Environments you've \
			 deployed keep their addresses. Anyone may take {current} once it's free."
		)
	};

	// What saving does is said with the field, like its error, so it comes
	// before the buttons.
	let described = View()
		.class("flex-col gap-3 w-full")
		.child(field(
			"account-username",
			"Username",
			input,
			form.problem.as_deref(),
		))
		.child(Text(consequences).class(style::MUTED));

	field_with_buttons(
		described,
		[
			focus_ring(
				console.focus,
				"account-username-save",
				crate::components::raised(save_button),
			),
			focus_ring(
				console.focus,
				"account-username-cancel",
				plain_button(Kind::Quiet, "Cancel", None, move || {
					state.rename.reset();
					state.problem.set(None);
					state.editing.set(false);
				}),
			),
		],
	)
	.role(Role::Form)
	.accessibility_label("Change your username")
}
