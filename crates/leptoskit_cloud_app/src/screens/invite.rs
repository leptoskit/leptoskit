//! `/invitations`: redeem an invite code to enter an invite-only cloud, or
//! join the waitlist.
//!
//! Shown to a signed-in person whose account is not yet admitted
//! (`whoami.admitted == false`). Redeeming calls `redeem_cloud_invite`,
//! refreshes `whoami` and `organizations`, and moves them into the console.
//! Joining calls `join_waitlist`; while they wait (`whoami.waitlisted`) the
//! sheet says since when, and an invite code still lets them in.

use leptoskit::db::Timestamp;
use leptoskit::native::Capitalize;
use leptoskit::native::SubmitLabel;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit::reactive::spawn_local;
use leptoskit::rpc::FnError;
use leptoskit_cloud::account::JoinWaitlist;
use leptoskit_cloud::account::RedeemCloudInvite;
use leptoskit_router::Routable as _;

use super::account::date;
use super::account::leave;
use super::masthead;
use super::redirect;
use crate::components::CommandBlock;
use crate::components::Kind;
use crate::components::Stamp;
use crate::components::StampSize;
use crate::components::Tone;
use crate::components::block_button;
use crate::components::focus_ring;
use crate::components::notice;
use crate::components::plain_button;
use crate::components::problem;
use crate::components::sheet;
use crate::components::sheet_rule;
use crate::console::Console;
use crate::console::Load;
use crate::console::Who;
use crate::console::first_organization;
use crate::console::rpc_message;
use crate::data::plan_name;
use crate::routes::Invitations;
use crate::routes::Navigation;
use crate::routes::Org;
use crate::routes::Route;
use crate::style;

/// Everything the invite redemption sheet shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteSheet {
	/// The signed-in person's email address, when known.
	pub email: Option<String>,
	/// The invite code, as typed or prefilled from the address.
	pub code: String,
	/// Whether redemption is in flight.
	pub redeeming: bool,
	/// Whether signing out is in flight.
	pub signing_out: bool,
	/// Validation or server error shown inline under the field.
	pub problem: Option<String>,
	/// Why the invite's plan wasn't applied, under the field: a note, not an
	/// error, since nothing they did was wrong and the code wasn't used up.
	pub plan_note: Option<String>,
	/// Where they stand on the waitlist.
	pub waitlist: Waitlist,
	/// When they joined it, once the page knows.
	pub joined_at: Option<Timestamp>,
	/// Why joining the waitlist failed, under its button.
	pub join_problem: Option<String>,
}

/// Where someone stands on the waitlist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waitlist {
	/// Not on it: the sheet offers it under the invite code.
	Open,
	/// Joining it.
	Joining,
	/// On it.
	Waiting,
}

/// What to say when joining the waitlist fails.
#[must_use]
pub fn join_problem(error: &FnError) -> String {
	match error {
		FnError::Network(_) => {
			crate::console::UNREACHABLE.to_owned()
		}
		other => {
			let message = rpc_message(other);
			if message.starts_with("email_required:") {
				"Your account has no verified email address, and the email that lets you in goes \
				 there. Sign in with an email code first."
					.to_owned()
			} else if message.starts_with("person_required:") {
				"Join the waitlist while signed in as a person, not an API token.".to_owned()
			} else if message.starts_with("waitlist_closed:") {
				"This cloud isn't invite-only any more, so there's no waitlist. Reload the page to \
				 come in."
					.to_owned()
			} else {
				message
			}
		}
	}
}

/// The server's `plan_not_applied` answer as a plain note: which plan the
/// organisation keeps, which the invite carried, and that the code wasn't
/// used up.
#[must_use]
pub fn plan_not_applied(message: &str) -> String {
	// "plan_not_applied: `ana` is already on the `pro` plan, so this invite's
	// `staff` plan wasn't applied": the names sit between backticks.
	let named: Vec<&str> = message.split('`').skip(1).step_by(2).collect();

	if let [_, current, offered] = named.as_slice() {
		format!(
			"Your organisation is already on the {} plan, so this invite's {} plan wasn't \
			 applied. The code wasn't used up.",
			plan_name(current),
			plan_name(offered)
		)
	} else {
		let sentence = message
			.split_once(": ")
			.map_or(message, |(_, sentence)| sentence);
		format!("{sentence}. The code wasn't used up.")
	}
}

/// What to say when redeeming an invite code fails.
#[must_use]
pub fn invite_problem(error: &FnError) -> String {
	match error {
		FnError::Network(_) => {
			crate::console::UNREACHABLE.to_owned()
		}
		other => {
			let message = rpc_message(other);
			if message.starts_with("invite_invalid:") {
				"That invite code is invalid, already used, revoked, or expired. Check the code \
				 and try again."
					.to_owned()
			} else if message.starts_with("wrong_email:") {
				"This invite code was issued for a different email address. Sign out and sign in \
				 with the invited email."
					.to_owned()
			} else if message.starts_with("person_required:") {
				"Redeem an invite code while signed in as a person, not an API token.".to_owned()
			} else {
				message
			}
		}
	}
}

impl InviteSheet {
	/// The sheet the console's state calls for. `waitlisted` is what
	/// `whoami` says.
	#[must_use]
	pub fn read(
		console: &Console,
		prefill: Option<&str>,
		email: Option<String>,
		waitlisted: bool,
	) -> Self {
		let flow = console.invite;
		let typed = flow.code.get();
		let code = if typed.is_empty() {
			prefill.unwrap_or_default().to_owned()
		} else {
			typed
		};
		let redeem_error = flow.redeem.error();
		let plan_note = redeem_error
			.as_ref()
			.map(rpc_message)
			.filter(|message| message.starts_with("plan_not_applied:"))
			.map(|message| plan_not_applied(&message));
		let action_problem = redeem_error
			.filter(|_| plan_note.is_none())
			.map(|error| invite_problem(&error))
			.or_else(|| {
				console
					.account
					.sign_out
					.error()
					.map(|error| crate::console::auth_problem(&error))
			});

		let place = flow.join.data();
		let waitlist = if waitlisted || place.as_ref().is_some_and(|place| !place.admitted) {
			Waitlist::Waiting
		} else if flow.join.is_pending() {
			Waitlist::Joining
		} else {
			Waitlist::Open
		};

		Self {
			email,
			code,
			redeeming: flow.redeem.is_pending(),
			signing_out: console.account.sign_out.is_pending(),
			problem: flow.problem.get().or(action_problem),
			plan_note,
			waitlist,
			joined_at: place.and_then(|place| place.joined_at),
			join_problem: flow.join.error().map(|error| join_problem(&error)),
		}
	}
}

/// Someone waiting whose joining date the page doesn't know: asks once, in
/// the browser, by joining again, which changes nothing for someone on the
/// list and answers when they joined (`whoami` says only that they wait).
fn ask_when_they_joined(console: &Console, state: &InviteSheet) {
	let flow = console.invite;

	if !console.mounted.get() || state.waitlist != Waitlist::Waiting || state.joined_at.is_some() {
		return;
	}

	spawn_local(async move {
		if flow.asked_place.get_untracked() {
			return;
		}

		flow.asked_place.set(true);
		flow.join.mutate(JoinWaitlist {});
	});
}

/// `/invitations`.
pub fn page(route: &Invitations, navigation: &Navigation) -> Element {
	let console = Console::get();
	let here = Route::Invitations(route.clone()).href().to_string();

	match console.who() {
		Who::SignedOut => {
			redirect(navigation, &super::sign_in_href(&here));
			return super::signed_out(&here);
		}
		Who::Checking => return super::loading("Loading your session", &["h-80 w-full max-w-md"]),
		Who::Unknown(error) => return super::session_failed(console, &error),
		Who::SignedIn(_) => {}
	}

	let me = match console.me() {
		Load::Loading => return super::loading("Loading your account", &["h-80 w-full max-w-md"]),
		Load::Failed(error) => {
			let whoami = console.whoami;
			return sheet([super::load_failed("your account", &error, move || {
				drop(whoami.refetch());
			})]);
		}
		Load::Ready(me) => me,
	};

	// Joining can answer that they're in already, before `whoami` says so.
	let in_already = console
		.invite
		.join
		.data()
		.is_some_and(|place| place.admitted);

	if me.admitted || in_already {
		let href = first_organization(&me).map_or_else(
			|| "/organizations".to_owned(),
			|org| format!("/{}", org.slug),
		);
		redirect(navigation, &href);
		return super::desk_message(
			"You're in.",
			"Opening your console.",
			Some(("Continue", &href)),
		);
	}

	view(
		&console,
		navigation,
		&InviteSheet::read(&console, route.code.as_deref(), me.email, me.waitlisted),
	)
}

/// The invite redemption sheet.
pub fn view(console: &Console, navigation: &Navigation, state: &InviteSheet) -> Element {
	let console = *console;
	let flow = console.invite;
	let current_code = state.code.clone();

	let submit = {
		let navigation = navigation.clone();
		let current_code = current_code.clone();
		move || {
			let typed = flow.code.get_untracked();
			let candidate = if typed.is_empty() {
				current_code.as_str()
			} else {
				typed.as_str()
			};
			let trimmed = candidate.trim().to_owned();

			if trimmed.is_empty() {
				flow.problem.set(Some("Enter your invite code.".to_owned()));
				return;
			}

			if flow.redeem.is_pending() {
				return;
			}

			flow.problem.set(None);
			let navigation = navigation.clone();
			flow.redeem.mutate_with(
				RedeemCloudInvite { code: trimmed },
				MutateCallbacks::new().on_success(
					move |args: leptoskit::query::SuccessArgs<
						leptoskit_cloud::account::OrganizationSummary,
						RedeemCloudInvite,
						(),
					>| {
						flow.code.set(String::new());
						flow.problem.set(None);
						navigation.replace(Route::Org(Org {
							org: args.data.slug,
						}));
					},
				),
			);
		}
	};

	let sign_out = {
		let navigation = navigation.clone();
		move || {
			let navigation = navigation.clone();
			console.account.sign_out.mutate_with(
				(),
				MutateCallbacks::new().on_success(move |_| leave(&navigation)),
			);
		}
	};

	ask_when_they_joined(&console, state);

	let field = invite_field(&console, state, submit.clone());
	let redeem = focus_ring(
		console.focus,
		"invite-redeem",
		block_button(
			"Redeem invite",
			state.redeeming.then_some("Redeeming…"),
			submit,
		),
	)
	.class("w-full");
	let sign_out = focus_ring(
		console.focus,
		"invite-sign-out",
		plain_button(
			Kind::Quiet,
			"Sign out",
			state.signing_out.then_some("Signing out…"),
			sign_out,
		),
	);
	let to = state
		.email
		.as_deref()
		.map_or_else(|| "you".to_owned(), str::to_owned);

	let body = match state.waitlist {
		Waitlist::Waiting => waiting(state, &to, field, redeem, sign_out),
		Waitlist::Open | Waitlist::Joining => open(&console, state, &to, field, redeem, sign_out),
	};

	sheet(body).test_id("invite")
}

/// The sheet while they wait: since when, where the mail goes, and the code,
/// which still lets them in.
fn waiting(
	state: &InviteSheet,
	to: &str,
	field: Element,
	redeem: Element,
	sign_out: Element,
) -> Vec<Element> {
	let joined = state.joined_at.as_ref().map(date);
	let sentence = joined.as_ref().map_or_else(
		|| format!("An email goes to {to} when you're let in."),
		|joined| format!("You joined on {joined}. An email goes to {to} when you're let in."),
	);
	let stamp_label = joined.as_ref().map_or_else(
		|| "Waiting".to_owned(),
		|joined| format!("Waiting since {joined}"),
	);

	vec![
		masthead(),
		View()
			.class("flex-col gap-3")
			.child(Heading(1, "You're on the waitlist").class(style::DISPLAY))
			.child(Text(sentence).class(style::SECONDARY))
			.child(
				Stamp {
					words: "Waiting".to_owned(),
					label: stamp_label,
					tone: Tone::Info,
					seed: "waitlist".to_owned(),
					size: StampSize::Sheet,
				}
				.build(),
			),
		sheet_rule(),
		Text("Have an invite code? It lets you in now.").class(style::SECONDARY),
		field,
		redeem,
		sign_out,
	]
}

/// The sheet before they've joined: the code first, then the waitlist,
/// quieter, under it.
fn open(
	console: &Console,
	state: &InviteSheet,
	to: &str,
	field: Element,
	redeem: Element,
	sign_out: Element,
) -> Vec<Element> {
	let flow = console.invite;
	let join = move || {
		flow.join.reset();
		flow.join.mutate(JoinWaitlist {});
	};
	let joining = state.waitlist == Waitlist::Joining;
	let intro = match &state.email {
		Some(email) => {
			format!(
				"This cloud is invite-only. You're signed in as {email}: enter your invite \
				 code to start using it."
			)
		}
		None => {
			"This cloud is invite-only. Enter your invite code to start using it.".to_owned()
		}
	};

	vec![
		masthead(),
		View()
			.class("flex-col gap-2")
			.child(Heading(1, "Enter your invite code").class(style::DISPLAY))
			.child(Text(intro).class(style::SECONDARY)),
		field,
		redeem,
		View()
			.class("flex-col gap-2 w-full")
			.child(
				Text("Or redeem it from your terminal, signed in as the same account:")
					.class(style::SECONDARY),
			)
			.child(
				CommandBlock {
					commands: vec![
						crate::commands::login(&console.host()),
						format!(
							"lk cloud invite redeem <code>{}",
							crate::commands::url_flag(&console.host())
						),
					],
				}
				.build(console.copied),
			),
		sheet_rule(),
		View()
			.class("flex-col gap-3 w-full")
			.test_id("invite-waitlist")
			.child(
				Text(format!(
					"No code? Join the waitlist, and an email goes to {to} when you're let in."
				))
				.class(style::SECONDARY),
			)
			.child(focus_ring(
				console.focus,
				"invite-join-waitlist",
				plain_button(
					Kind::Secondary,
					"Join the waitlist",
					joining.then_some("Joining…"),
					join,
				),
			))
			.children(state.join_problem.clone().map(problem)),
		sign_out,
	]
}

/// The labelled invite-code input with its inline accessible error alert.
fn invite_field(
	console: &Console,
	state: &InviteSheet,
	submit: impl Fn() + Send + Sync + 'static,
) -> Element {
	let flow = console.invite;
	let typing = console.typing;
	let mut input = TextInput()
		.submit_label(SubmitLabel::Go)
		.id("invite-code")
		.aria_labelled_by(["invite-code-label"])
		.value(state.code.clone())
		.aria_required(true)
		.class(style::MONO)
		.autocomplete("off")
		.read_only(state.redeeming)
		.capitalize(Capitalize::None)
		.autocorrect(false)
		.class(if state.problem.is_some() {
			style::INPUT_ERROR
		} else {
			style::INPUT
		})
		.class("w-full")
		.class(style::MONO)
		.on_change(move |text: &str| {
			flow.problem.set(None);
			flow.redeem.reset();
			flow.code.set(text.to_owned());
		})
		.on_key(move |key| {
			if key.is("Enter", false, false, false) {
				submit();
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Focus, move |_| {
			typing.set(true);
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			typing.set(false);
			EventOutcome::Unhandled
		});

	// Described by its problem, if there is one, then by what a code looks
	// like, which stays under the field as it's typed in.
	input = if state.problem.is_some() {
		input
			.aria_invalid(true)
			.aria_described_by(["invite-code-error", "invite-code-hint"])
	} else {
		input.aria_described_by(["invite-code-hint"])
	};

	View()
		.class("flex-col gap-1.5 w-full")
		.child(
			Text("Invite code")
				.id("invite-code-label")
				.class(style::FIELD_LABEL_ABOVE),
		)
		.child(input)
		.children(
			state
				.problem
				.as_ref()
				.map(|text| problem(text.clone()).id("invite-code-error")),
		)
		.child(
			crate::components::prose("Your invite has it, starting `lki_`.", style::MUTED)
				.id("invite-code-hint"),
		)
		.child(notice(state.plan_note.clone().unwrap_or_default()))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn invite_errors_become_plain_sentences() {
		assert_eq!(
			invite_problem(&FnError::Server(
				"invite_invalid: that invite code is unknown, used, revoked, or expired".to_owned()
			)),
			"That invite code is invalid, already used, revoked, or expired. Check the code and \
			 try again."
		);
		assert_eq!(
			invite_problem(&FnError::Server(
				"wrong_email: sign in with the verified email address this invite code was issued \
				 for"
				.to_owned()
			)),
			"This invite code was issued for a different email address. Sign out and sign in with \
			 the invited email."
		);
		assert_eq!(
			invite_problem(&FnError::Network("offline".to_owned())),
			crate::console::UNREACHABLE
		);
	}

	#[test]
	fn a_plan_that_was_not_applied_is_a_plain_note() {
		assert_eq!(
			plan_not_applied(
				"plan_not_applied: `ana` is already on the `pro` plan, so this invite's `staff` \
				 plan wasn't applied"
			),
			"Your organisation is already on the Pro plan, so this invite's Staff plan wasn't \
			 applied. The code wasn't used up."
		);
		assert_eq!(
			plan_not_applied("plan_not_applied: something else"),
			"something else. The code wasn't used up."
		);
	}

	#[test]
	fn waitlist_errors_become_plain_sentences() {
		assert_eq!(
			join_problem(&FnError::Server(
				"email_required: verify an email address first".to_owned()
			)),
			"Your account has no verified email address, and the email that lets you in goes \
			 there. Sign in with an email code first."
		);
		assert_eq!(
			join_problem(&FnError::Network("offline".to_owned())),
			crate::console::UNREACHABLE
		);
	}
}
