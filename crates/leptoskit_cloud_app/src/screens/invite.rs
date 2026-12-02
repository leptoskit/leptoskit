//! `/invitations`: redeem an invite code to enter an invite-only cloud.
//!
//! Shown to a signed-in person whose account is not yet admitted
//! (`whoami.admitted == false`). Redeeming calls `redeem_cloud_invite`,
//! refreshes `whoami` and `organizations`, and moves them into the console.

use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit::rpc::FnError;
use leptoskit_cloud::account::RedeemCloudInvite;
use leptoskit_router::Routable as _;

use super::account::leave;
use super::masthead;
use super::redirect;
use crate::components::CommandBlock;
use crate::components::Kind;
use crate::components::block_button;
use crate::components::focus_ring;
use crate::components::plain_button;
use crate::components::problem;
use crate::components::sheet;
use crate::components::sheet_rule;
use crate::console::Console;
use crate::console::Load;
use crate::console::Who;
use crate::console::first_organization;
use crate::console::rpc_problem;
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
}

/// What to say when redeeming an invite code fails.
#[must_use]
pub fn invite_problem(error: &FnError) -> String {
	match error {
		FnError::Network(_) => {
			"We couldn't reach the server. Check your connection and try again.".to_owned()
		}
		other => {
			let message = rpc_problem(other);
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
	/// The sheet the console's state calls for.
	#[must_use]
	pub fn read(console: &Console, prefill: Option<&str>, email: Option<String>) -> Self {
		let flow = console.invite;
		let typed = flow.code.get();
		let code = if typed.is_empty() {
			prefill.unwrap_or_default().to_owned()
		} else {
			typed
		};
		let action_problem = flow
			.redeem
			.error()
			.map(|error| invite_problem(&error))
			.or_else(|| {
				console
					.account
					.sign_out
					.error()
					.map(|error| crate::console::auth_problem(&error))
			});

		Self {
			email,
			code,
			redeeming: flow.redeem.is_pending(),
			signing_out: console.account.sign_out.is_pending(),
			problem: flow.problem.get().or(action_problem),
		}
	}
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

	if me.admitted {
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
		&InviteSheet::read(&console, route.code.as_deref(), me.email),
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

	let intro = match &state.email {
		Some(email) => {
			format!(
				"This cloud is invite-only. Signed in as {email} — enter your invite code to \
				 create your workspace."
			)
		}
		None => {
			"This cloud is invite-only. Enter your invite code to create your workspace.".to_owned()
		}
	};

	sheet([
		masthead(),
		View()
			.class("flex-col gap-2")
			.child(Heading(1, "Enter your invite code.").class(style::DISPLAY))
			.child(Text(intro).class(style::SECONDARY)),
		invite_field(&console, state, submit.clone()),
		focus_ring(
			console.focus,
			"invite-redeem",
			block_button(
				"Redeem invite",
				state.redeeming.then_some("Redeeming…"),
				submit,
			),
		)
		.class("w-full"),
		sheet_rule(),
		View()
			.class("flex-col gap-2 w-full")
			.child(Text("Or redeem from your terminal:").class(style::SECONDARY))
			.child(
				CommandBlock {
					commands: vec!["lk cloud invite redeem <code>".to_owned()],
				}
				.build(console.copied),
			),
		focus_ring(
			console.focus,
			"invite-sign-out",
			plain_button(
				Kind::Quiet,
				"Sign out",
				state.signing_out.then_some("Signing out…"),
				sign_out,
			),
		),
	])
	.test_id("invite")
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
		.id("invite-code")
		.aria_labelled_by(["invite-code-label"])
		.aria_label("Invite code")
		.value(state.code.clone())
		.placeholder("lki_…")
		.autocomplete("off")
		.enabled(!state.redeeming)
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

	if state.problem.is_some() {
		input = input
			.aria_invalid(true)
			.aria_described_by(["invite-code-error"]);
	}

	View()
		.class("flex-col gap-1.5 w-full")
		.child(
			Text("Invite code")
				.id("invite-code-label")
				.class(style::LABEL),
		)
		.child(input)
		.children(
			state
				.problem
				.as_ref()
				.map(|text| problem(text.clone()).id("invite-code-error")),
		)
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
			"We couldn't reach the server. Check your connection and try again."
		);
	}
}
