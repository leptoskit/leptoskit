//! The second step for an address: the code emailed to it.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::client::EmailCode;
use leptoskit_auth::client::SignInStep;
use leptoskit_native::Element;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Button;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::ErrorArgs;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::SuccessArgs;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::Set;

use super::Problem;
use super::SignInState;
use crate::Element as Part;
use crate::parts::field;
use crate::parts::on_enter;
use crate::use_appearance;
use crate::use_messages;

impl SignInState {
	/// The code, and sending another or going back to the address.
	pub(super) fn code_step(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let code = self.code;
		let verifying = self.verify.is_pending();
		let waiting = self.wait.left() > 0;
		let label = messages.code_label();
		let sign_in = self.wait.label(
			verifying,
			messages.sign_in(),
			messages.signing_in(),
			|seconds| messages.try_again_in(seconds),
		);

		View()
			.class(appearance.class(Part::Form))
			.child(field(
				label.clone(),
				TextInput()
					.id("sign-in-code")
					.aria_label(label)
					.aria_required(true)
					// Offers the code from the email, where the system can.
					.autocomplete("one-time-code")
					.placeholder(messages.code_placeholder())
					.value(code.get())
					.on_change(move |text| code.set(text.to_owned()))
					.submit_label(SubmitLabel::Go)
					.on_key(on_enter(move || this.verify_code()))
					.class(appearance.class(Part::CodeInput)),
			))
			.children(self.problems(self.verify.error().or_else(|| self.send.error())))
			.child(
				Button(sign_in)
					.enabled(!verifying && !waiting)
					.aria_busy(verifying)
					.on_press(move || this.verify_code())
					.class(appearance.class(Part::PrimaryButton)),
			)
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(messages.send_new_code())
							.enabled(!self.send.is_pending() && !waiting)
							.on_press(move || this.send_code())
							.class(appearance.class(Part::LinkButton)),
					)
					.child(
						Button(messages.use_another_address())
							.on_press(move || this.start_over())
							.class(appearance.class(Part::LinkButton)),
					),
			)
	}

	/// Signs in with the code, or moves on to the second step.
	fn verify_code(&self) {
		let Some(email) = self.sent_to.get_untracked() else {
			return;
		};
		let code = self.code.get_untracked().trim().to_owned();

		if code.is_empty() {
			self.problem.set(Some(Problem::CodeMissing));

			return;
		}

		if self.verify.is_pending() || self.wait.holding() {
			return;
		}

		self.problem.set(None);
		self.send.reset();
		let this = *self;
		self.verify.mutate_with(
			EmailCode { email, code },
			MutateCallbacks::new()
				// Signed in, the session query holds the new session, so the
				// screen moves on by itself.
				.on_success(move |success: SuccessArgs<SignInStep, EmailCode, ()>| {
					this.code.set(String::new());
					this.sent_to.set(None);

					if let SignInStep::SecondFactor(prompt) = success.data {
						this.second.set(Some(prompt));
					}
				})
				.on_error(move |failed: ErrorArgs<ErrorResponse, EmailCode, ()>| {
					this.wait.hold_off(&failed.error);
				}),
		);
	}
}
