//! The second step of signing in, for an account with two-step
//! verification, after any first step: the authenticator app, a backup
//! code, or a passkey.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Factor;
use leptoskit_auth::client::SecondFactorPrompt;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Status;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::ErrorArgs;
use leptoskit_query::MutateCallbacks;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::Set;

use super::Problem;
use super::SignInState;
use super::Step;
use super::header;
use crate::Element as Part;
use crate::parts::field;
use crate::parts::on_enter;
use crate::screens;
use crate::use_appearance;
use crate::use_messages;

/// The second step of signing in on its own, for a page that a provider
/// sign-in comes back to which doesn't show [`SignIn`](crate::SignIn).
/// When the account has two-step verification, it asks for the
/// authenticator app's code, a backup code, or a passkey; otherwise it
/// shows nothing.
///
/// [`SignIn`](crate::SignIn) takes this step itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct SecondStep;

impl SecondStep {
	/// The step, when there's one to take.
	#[must_use]
	pub const fn new() -> Self {
		Self
	}

	fn render() -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let state = screens::sign_in();
		let root = View().class(appearance.class(Part::Root));

		match (state.session.data(), state.step()) {
			(Some(None), Step::Second(prompt)) => root.child(
				View()
					.class(appearance.class(Part::Card))
					.child(header(
						messages.second_step_title(),
						Status(messages.second_step_hint(&state.shown_factors(&prompt))),
					))
					.child(state.second_step(&prompt)),
			),
			_ => root,
		}
	}
}

impl From<SecondStep> for Element {
	fn from(_: SecondStep) -> Self {
		SecondStep::render()
	}
}

impl IntoView for SecondStep {
	fn into_view(self) -> Element {
		Self::render()
	}
}

impl SignInState {
	/// Whether the step offers only the passkey, with the codes behind "Use
	/// another method": when the passkey comes first, as it does until the
	/// person makes the authenticator app their default.
	fn passkey_first(&self, prompt: &SecondFactorPrompt) -> bool {
		prompt.factors.first() == Some(&Factor::Passkey)
			&& prompt.factors.len() > 1
			&& !self.other_method.get()
	}

	/// The factors the step offers now, for its hint.
	pub(super) fn shown_factors(&self, prompt: &SecondFactorPrompt) -> Vec<Factor> {
		if self.passkey_first(prompt) {
			vec![Factor::Passkey]
		} else {
			prompt.factors.clone()
		}
	}

	/// The factor the step starts with, and the others: a passkey on its own
	/// with "Use another method", or the code field when the account has a
	/// code to give, with the passkey under it when it has one. Then
	/// starting again.
	pub(super) fn second_step(&self, prompt: &SecondFactorPrompt) -> Element {
		if self.passkey_first(prompt) {
			return self.passkey_step();
		}

		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let code = self.factor_code;
		let codes = prompt
			.factors
			.iter()
			.any(|factor| matches!(factor, Factor::Totp | Factor::RecoveryCode));
		let passkey = prompt.factors.contains(&Factor::Passkey);
		let finishing = self.finish.is_pending();
		let using_passkey = self.passkey_second.is_pending();

		let waiting = self.wait.left() > 0;
		let label = messages.step_up_code_label();
		let finish = self.wait.label(
			finishing,
			messages.continue_button(),
			messages.checking(),
			|seconds| messages.try_again_in(seconds),
		);

		View()
			.class(appearance.class(Part::Form))
			.children(codes.then(|| {
				field(
					label.clone(),
					TextInput()
						.id("sign-in-second-factor")
						.aria_label(label)
						.aria_required(true)
						.autocomplete("one-time-code")
						.placeholder("123456")
						.value(code.get_untracked())
						.on_change(move |text| code.set(text.to_owned()))
						.submit_label(SubmitLabel::Go)
						.on_key(on_enter(move || this.complete()))
						.class(appearance.class(Part::CodeInput)),
				)
			}))
			.children(self.problems(self.finish.error()))
			.children(codes.then(|| {
				Button(finish)
					.enabled(!finishing && !waiting)
					.aria_busy(finishing)
					.on_press(move || this.complete())
					.class(appearance.class(Part::PrimaryButton))
			}))
			.children(passkey.then(|| {
				Button(if using_passkey {
					messages.waiting_for_passkey()
				} else {
					messages.use_passkey()
				})
				.enabled(!using_passkey)
				.aria_busy(using_passkey)
				.on_press(move || this.complete_with_passkey())
				.class(appearance.class(if codes {
					Part::SecondaryButton
				} else {
					Part::PrimaryButton
				}))
			}))
			.children(self.passkey_second.error().map(|error| {
				Alert(messages.passkey_failed(&error)).class(appearance.class(Part::Alert))
			}))
			.child(
				Button(messages.start_again())
					.on_press(move || this.start_over())
					.class(appearance.class(Part::LinkButton)),
			)
	}

	/// The passkey, with the codes one press away.
	fn passkey_step(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let other = self.other_method;
		let using_passkey = self.passkey_second.is_pending();

		View()
			.class(appearance.class(Part::Form))
			.child(
				Button(if using_passkey {
					messages.waiting_for_passkey()
				} else {
					messages.use_passkey()
				})
				.enabled(!using_passkey)
				.aria_busy(using_passkey)
				.on_press(move || this.complete_with_passkey())
				.class(appearance.class(Part::PrimaryButton)),
			)
			.children(self.passkey_second.error().map(|error| {
				Alert(messages.passkey_failed(&error)).class(appearance.class(Part::Alert))
			}))
			.children(self.problems(None))
			.child(
				Button(messages.use_another_method())
					.on_press(move || other.set(true))
					.class(appearance.class(Part::LinkButton)),
			)
			.child(
				Button(messages.start_again())
					.on_press(move || this.start_over())
					.class(appearance.class(Part::LinkButton)),
			)
	}

	/// Finishes signing in with a code from the authenticator app or a
	/// backup code.
	fn complete(&self) {
		let code = self.factor_code.get_untracked().trim().to_owned();

		if code.is_empty() {
			self.problem.set(Some(Problem::AppCodeMissing));

			return;
		}

		if self.finish.is_pending() || self.wait.holding() {
			return;
		}

		self.problem.set(None);
		let this = *self;
		self.finish.mutate_with(
			code,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.factor_code.set(String::new());
					this.second.set(None);
					this.other_method.set(false);
				})
				.on_error(move |failed: ErrorArgs<ErrorResponse, String, ()>| {
					this.failed(&failed.error);
				}),
		);
	}

	/// Finishes signing in with a passkey.
	fn complete_with_passkey(&self) {
		if self.passkey_second.is_pending() {
			return;
		}

		let this = *self;
		self.problem.set(None);
		self.passkey_second.mutate_with(
			(),
			MutateCallbacks::new()
				.on_success(move |_| {
					this.second.set(None);
					this.other_method.set(false);
				})
				.on_error(move |failed: ErrorArgs<ErrorResponse, (), ()>| {
					this.failed(&failed.error);
				}),
		);
	}

	/// A second step that took too long starts again from the address;
	/// too many attempts wait.
	fn failed(&self, error: &ErrorResponse) {
		if error.error == "sign_in_expired" {
			self.start_over();
			self.problem.set(Some(Problem::Expired));
		} else {
			self.wait.hold_off(error);
		}
	}
}
