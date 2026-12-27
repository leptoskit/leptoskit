//! The username at the top of the account page's Profile: the slug of the
//! person's own organisation, and the inline field that changes it
//! (`docs/agents/cloud-design.md` §14.5).

use leptoskit::native::Capitalize;
use leptoskit::native::Role;
use leptoskit::native::SubmitLabel;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit::rpc::FnError;
use leptoskit_cloud::access::Role as OrganizationRole;
use leptoskit_cloud::account::RenameOrganization;
use leptoskit_cloud::account::WhoAmI;

use crate::components::Kind;
use crate::components::field_focused_hinted;
use crate::components::field_while_typing;
use crate::components::field_with_buttons;
use crate::components::focus_ring;
use crate::components::plain_button;
use crate::console::Console;
use crate::console::Load;
use crate::style;

/// The id of the form's own refusal, which describes Save.
const SAVE_PROBLEM: &str = "account-username-save-problem";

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
	/// Whether the problem is the answer to a press, which put focus on
	/// the field: it's read then. Otherwise it's said politely as typed.
	pub pressed: bool,
	/// The server's refusal of the last save when it isn't about the name
	/// (a deployment under way, a server that couldn't be reached): the
	/// form's, said after its buttons, and the field stays as typed.
	pub refused: Option<String>,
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
			let pressed = state.problem.get().is_some();
			let problem = state.problem.get().or_else(|| {
				(typed != own.slug)
					.then(|| super::organizations::slug_for("", Some(&typed)).1)
					.flatten()
			});

			UsernameForm {
				typed,
				problem,
				pressed,
				refused: state.refused.get(),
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

/// Whether the server refused the name itself (taken, or not a slug),
/// which the field says; any other refusal is the form's.
#[must_use]
pub fn refuses_the_name(message: &str) -> bool {
	let code = crate::console::rpc_code(&FnError::Server(message.to_owned()));
	matches!(code.as_deref(), Some("slug_taken" | "invalid_slug"))
}

/// The server's refusal to rename to `typed`, as the field or, when it
/// isn't about the name, the form says it.
#[must_use]
pub fn refusal(typed: &str, message: &str) -> String {
	let error = FnError::Server(message.to_owned());

	let code = crate::console::rpc_code(&error);

	if code.as_deref() == Some("slug_taken") {
		crate::console::slug_taken(typed)
	} else if code.as_deref() == Some("deployment_in_flight") {
		// The cloud names the deployment, then the command that follows
		// it; here, its own words up to that, about the username.
		let message = crate::console::rpc_message(&error);
		let problem = message
			.split_once(": ")
			.map_or(message.as_str(), |(_, rest)| rest);
		let what = problem
			.split(';')
			.next()
			.unwrap_or_default()
			.trim_end_matches('.')
			.replace("the slug", "your username");
		format!("Your username wasn't changed: {what}. Change it once that's done.")
	} else {
		format!(
			"Your username wasn't changed. {}",
			crate::console::rpc_refusal(&error)
		)
	}
}

/// The username's row, or its field while it's open.
#[must_use]
pub fn view(console: &Console, username: &Username) -> Element {
	let shown = match &username.editing {
		Some(form) => editor(console, &username.slug, form),
		None => row(console, username),
	};

	// The status is there before a save, so its words are announced when
	// one goes through; it's seen too, as the row's confirmation.
	let saved = console.username.saved.get() && username.editing.is_none();
	View().class("flex-col gap-2 w-full").child(shown).child(
		crate::components::notice(if saved { "Username saved." } else { "" })
			.test_id("username-saved"),
	)
}

fn row(console: &Console, username: &Username) -> Element {
	let state = console.username;
	let land = console.field_focus;
	let back = console.back_focus;
	let current = username.slug.clone();

	// The section's heading names it, so the row is the value, in the mono
	// face identifiers take, and Edit beside it.
	// Edit's 44px target reaches past the row rather than making it
	// taller, so the card's padding reads even above and below.
	View()
		.class("flex-row flex-wrap items-center gap-3")
		.class(if username.editable { "-my-2.5" } else { "" })
		.child(Text(username.slug.clone()).class(style::CODE_READING))
		.children(username.editable.then(|| {
			focus_ring(
				console.focus,
				"account-username-edit",
				plain_button(Kind::Quiet, "Edit", None, move || {
					state.problem.set(None);
					state.saved.set(false);
					state.typed.set(current.clone());
					state.editing.set(true);
					land.request();
				})
				.accessibility_label("Edit username")
				.focus_on(back),
			)
		}))
}

#[expect(
	clippy::too_many_lines,
	reason = "one form, top to bottom: its field, what went wrong, its buttons"
)]
fn editor(console: &Console, current: &str, form: &UsernameForm) -> Element {
	let console = *console;
	let state = console.username;
	let back = console.back_focus;
	let typing = console.typing;
	let input = TextInput()
		.submit_label(SubmitLabel::Go)
		.value(form.typed.clone())
		.class(style::MONO)
		// Not "username": that's for signing in, and phones offer saved
		// sign-ins over a field that names a new one.
		.autocomplete("off")
		.capitalize(Capitalize::None)
		.autocorrect(false)
		.focus_on(console.field_focus)
		.on_change(move |text: &str| {
			state.problem.set(None);
			state.refused.set(None);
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
	let nothing_typed = form.typed.is_empty();
	let unchanged = nothing_typed || form.typed == current;
	let wrong = form.problem.is_some();

	let field = console.field_focus;
	let save = {
		let organization = current.to_owned();
		let slug = form.typed.clone();

		// A press refused for what's typed puts focus on the field, so its
		// problem is read with it; one refused for anything else puts focus
		// on Save (after Enter in the field too, so a phone's keyboard goes
		// down and doesn't hide it), which tries again, and the form says
		// why after its buttons.
		move || {
			state.refused.set(None);

			if wrong {
				crate::focus::again(field);

				return;
			}

			if unchanged {
				state.problem.set(Some(if nothing_typed {
					"Type the username you want.".to_owned()
				} else {
					"That's already your username. Type a new one.".to_owned()
				}));

				crate::focus::again(field);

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
					.on_success(move |_| {
						state.saved.set(true);
						state.editing.set(false);
						back.request();
					})
					.on_error(move |error| match &error.error {
						FnError::Network(_) => {
							state
								.refused
								.set(Some(crate::console::UNREACHABLE.to_owned()));
							crate::focus::again(state.save_focus);
							state.reveal.request();
						}
						error => {
							let message = crate::console::rpc_message(error);
							if refuses_the_name(&message) {
								crate::focus::again(field);
								state.problem.set(Some(refusal(&typed, &message)));
							} else {
								state.refused.set(Some(refusal(&typed, &message)));
								crate::focus::again(state.save_focus);
								state.reveal.request();
							}
						}
					}),
			);
		}
	};
	let cancel = move || {
		state.rename.reset();
		state.problem.set(None);
		state.refused.set(None);
		state.editing.set(false);
		back.request();
	};
	// Enter saves and Escape leaves, as in the console's other one-field
	// forms.
	let input = input.on_key({
		let save = save.clone();
		move |key| {
			if key.is("Enter", false, false, false) {
				save();
				return EventOutcome::Handled;
			}

			if key.is("Escape", false, false, false) {
				cancel();
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		}
	});
	let save_button = plain_button(
		Kind::Primary,
		"Save",
		form.saving.then_some("Saving…"),
		save,
	)
	.focus_on(state.save_focus);
	// Refused, Save reads why as focus comes back to it.
	let save_button = if form.refused.is_some() {
		save_button.aria_described_by([SAVE_PROBLEM])
	} else {
		save_button
	};

	let host = console.host();
	// While what's typed breaks a rule, the field is described by that and
	// a short line, not by an address that can't be.
	let consequences = if form.problem.is_some() {
		format!("Your console address stays `{host}/{current}` until another username is saved.")
	} else if form.typed.is_empty() || form.typed == current {
		format!(
			"Your username is your console address, `{host}/{current}`, and what `--org` and \
			 `[cloud].organization` take. Environments you've shipped keep their addresses."
		)
	} else {
		let typed = &form.typed;
		format!(
			"Your console address becomes `{host}/{typed}`, and commands take `--org {typed}`; \
			 update `[cloud].organization` in any project that names `{current}`. Environments \
			 you've shipped keep their addresses. Anyone may take `{current}` once it's free."
		)
	};

	// What saving does is said with the field, like its error, so it comes
	// before the buttons.
	// A problem found as it's typed is said politely; a refused press puts
	// focus on the field, so its problem is the field's description then.
	let field = if form.pressed {
		field_focused_hinted
	} else {
		field_while_typing
	};

	let described = field(
		"account-username",
		"Username",
		input,
		form.problem.as_deref(),
		crate::components::prose(&consequences, style::MUTED),
	);

	// A refusal that isn't about the name is the form's, after its
	// buttons, in a place that's always there, so the buttons keep their
	// place as it comes; Save, which focus goes back to, reads it.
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
				plain_button(Kind::Quiet, "Cancel", None, cancel),
			),
		],
	)
	// Brought into view with a little room under it, so on a phone it
	// stops short of the tab bar.
	.child(
		View()
			.class(if form.refused.is_some() { "pb-3" } else { "" })
			.reveal_on(state.reveal, ScrollAlign::Nearest)
			.child(crate::components::problem_kept(
				SAVE_PROBLEM,
				form.refused.as_deref(),
			)),
	)
	.role(Role::Form)
	.accessibility_label("Change your username")
}

#[cfg(test)]
mod tests {
	#[test]
	fn a_deployment_under_way_is_named_as_a_sentence_says_it() {
		let message = "deployment_in_flight: deployment #7 of `blog/production` is building, and \
		               its build carries the slug; change the slug once it's done (`lk cloud \
		               deployments --org ana --project blog --environment production` lists it)";

		assert_eq!(
			super::refusal("ana-lima", message),
			"Your username wasn't changed: deployment #7 of `blog/production` is building, and its \
			 build carries your username. Change it once that's done."
		);
	}
}
