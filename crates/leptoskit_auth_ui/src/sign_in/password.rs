//! Signing in with an address and its password, when the server takes
//! passwords, and resetting a forgotten one with an emailed code. The
//! password fields mask what's typed and tell password managers what they
//! hold, so they can fill a saved password or save a new one.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::PasswordSettings;
use leptoskit_auth::client::EmailPassword;
use leptoskit_auth::client::PasswordReset;
use leptoskit_auth::client::SignInStep;
use leptoskit_auth::client::cancel_passkey_sign_in;
use leptoskit_native::Element;
use leptoskit_native::Keyboard;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Button;
use leptoskit_native::components::PasswordInput;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::ErrorArgs;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::SuccessArgs;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::Set;

use super::Problem;
use super::SignInState;
use super::looks_like_email;
use crate::Element as Part;
use crate::parts::field;
use crate::parts::on_enter;
use crate::use_appearance;
use crate::use_messages;

impl SignInState {
	/// The server's password settings, when it takes passwords.
	pub(super) fn passwords(&self) -> Option<PasswordSettings> {
		self.password_settings
			.data()
			.filter(|settings| settings.enabled)
	}

	/// Switches between signing in with a password and with an emailed
	/// code.
	pub(super) fn use_password(&self, on: bool) {
		self.start_over();
		self.using_password.set(on);
	}

	/// The address and its password.
	pub(super) fn password_step(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let email = self.email;
		let password = self.password;
		let signing_in = self.with_password.is_pending();
		let waiting = self.wait.left() > 0;
		let email_label = messages.email_label();

		let password_label = messages.password_label(false);
		let sign_in = self.wait.label(
			signing_in,
			messages.sign_in(),
			messages.signing_in(),
			|seconds| messages.try_again_in(seconds),
		);

		View()
			.class(appearance.class(Part::Form))
			.child(field(
				email_label.clone(),
				TextInput()
					.id("sign-in-email")
					.aria_label(email_label)
					.aria_required(true)
					.keyboard(Keyboard::Email)
					.autocomplete("username")
					.placeholder(messages.email_placeholder())
					.value(email.get_untracked())
					.on_change(move |text| email.set(text.to_owned()))
					.class(appearance.class(Part::Input)),
			))
			.child(field(
				password_label.clone(),
				PasswordInput()
					.id("sign-in-password")
					.aria_label(password_label)
					.aria_required(true)
					.autocomplete("current-password")
					.value(password.get_untracked())
					.on_change(move |text| password.set(text.to_owned()))
					.submit_label(SubmitLabel::Go)
					.on_key(on_enter(move || this.sign_in_with_password()))
					.class(appearance.class(Part::Input)),
			))
			.children(self.problems(self.with_password.error().or_else(|| self.send.error())))
			.child(
				Button(sign_in)
					.enabled(!signing_in && !waiting)
					.aria_busy(signing_in)
					.on_press(move || this.sign_in_with_password())
					.class(appearance.class(Part::PrimaryButton)),
			)
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(messages.forgot_password())
							.enabled(!self.send.is_pending() && !waiting)
							.on_press(move || this.forgot_password())
							.class(appearance.class(Part::LinkButton)),
					)
					.child(
						Button(messages.email_code_instead())
							.on_press(move || this.use_password(false))
							.class(appearance.class(Part::LinkButton)),
					),
			)
	}

	/// A forgotten password: the code from the email, and a new password.
	pub(super) fn reset_step(&self, settings: Option<PasswordSettings>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let code = self.code;
		let password = self.password;
		let saving = self.reset.is_pending();
		let waiting = self.wait.left() > 0;
		let code_label = messages.code_label();

		let password_label = messages.password_label(true);
		let rules = settings.map(|settings| messages.password_rules(settings.min_length));
		let save = self.wait.label(
			saving,
			messages.save_and_sign_in(),
			messages.saving(),
			|seconds| messages.try_again_in(seconds),
		);
		let new_password = PasswordInput()
			.id("sign-in-new-password")
			.aria_label(password_label.clone())
			.aria_required(true)
			.autocomplete("new-password")
			.value(password.get_untracked())
			.on_change(move |text| password.set(text.to_owned()))
			.submit_label(SubmitLabel::Go)
			.on_key(on_enter(move || this.reset_password()))
			.class(appearance.class(Part::Input));

		View()
			.class(appearance.class(Part::Form))
			.child(field(
				code_label.clone(),
				TextInput()
					.id("sign-in-reset-code")
					.aria_label(code_label)
					.aria_required(true)
					.autocomplete("one-time-code")
					.placeholder(messages.code_placeholder())
					.value(code.get_untracked())
					.on_change(move |text| code.set(text.to_owned()))
					.class(appearance.class(Part::CodeInput)),
			))
			.child(
				View()
					.class(appearance.class(Part::Field))
					.child(Text(password_label).class(appearance.class(Part::Label)))
					.child(match rules.clone() {
						Some(rules) => new_password.aria_description(rules),
						None => new_password,
					})
					.children(rules.map(|rules| Text(rules).class(appearance.class(Part::Hint)))),
			)
			.children(self.problems(self.reset.error().or_else(|| self.send.error())))
			.child(
				Button(save)
					.enabled(!saving && !waiting)
					.aria_busy(saving)
					.on_press(move || this.reset_password())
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
						Button(messages.back_to_sign_in())
							.on_press(move || this.use_password(true))
							.class(appearance.class(Part::LinkButton)),
					),
			)
	}

	fn sign_in_with_password(&self) {
		let email = self.email.get_untracked().trim().to_owned();
		let password = self.password.get_untracked();

		if !looks_like_email(&email) {
			self.problem.set(Some(Problem::EmailMissing));

			return;
		}

		if password.is_empty() {
			self.problem.set(Some(Problem::PasswordMissing));

			return;
		}

		if self.with_password.is_pending() || self.wait.holding() {
			return;
		}

		cancel_passkey_sign_in();
		self.problem.set(None);
		self.send.reset();
		let this = *self;
		let address = email.clone();
		self.with_password.mutate_with(
			EmailPassword { email, password },
			MutateCallbacks::new()
				// Signed in, the session query holds the new session, so the
				// screen moves on by itself.
				.on_success(move |success: SuccessArgs<SignInStep, EmailPassword, ()>| {
					this.password.set(String::new());

					if let SignInStep::SecondFactor(prompt) = success.data {
						this.second.set(Some(prompt));
					}
				})
				.on_error(move |failed: ErrorArgs<ErrorResponse, EmailPassword, ()>| {
					// The password was right on a device the account hasn't
					// used: the code it emailed signs in.
					if failed.error.error == "new_device" {
						this.password.set(String::new());
						this.code.set(String::new());
						this.new_device.set(true);
						this.sent_to.set(Some(address.clone()));
						this.with_password.reset();
						return;
					}

					this.wait.hold_off(&failed.error);
				}),
		);
	}

	/// Emails a code to reset a forgotten password with.
	fn forgot_password(&self) {
		if !looks_like_email(self.email.get_untracked().trim()) {
			self.problem.set(Some(Problem::EmailMissing));

			return;
		}

		self.with_password.reset();
		self.password.set(String::new());
		self.resetting.set(true);
		self.send_code();
	}

	fn reset_password(&self) {
		let Some(email) = self.sent_to.get_untracked() else {
			return;
		};
		let code = self.code.get_untracked().trim().to_owned();
		let password = self.password.get_untracked();

		if code.is_empty() {
			self.problem.set(Some(Problem::CodeMissing));

			return;
		}

		if let Some(problem) = new_password_problem(&password, self.password_settings.data()) {
			self.problem.set(Some(problem));

			return;
		}

		if self.reset.is_pending() || self.wait.holding() {
			return;
		}

		self.problem.set(None);
		self.send.reset();
		let this = *self;
		self.reset.mutate_with(
			PasswordReset {
				email,
				code,
				password,
			},
			MutateCallbacks::new()
				.on_success(move |success: SuccessArgs<SignInStep, PasswordReset, ()>| {
					this.code.set(String::new());
					this.password.set(String::new());
					this.sent_to.set(None);
					this.resetting.set(false);

					if let SignInStep::SecondFactor(prompt) = success.data {
						this.second.set(Some(prompt));
					}
				})
				.on_error(move |failed: ErrorArgs<ErrorResponse, PasswordReset, ()>| {
					this.wait.hold_off(&failed.error);
				}),
		);
	}
}

/// What's wrong with a new password, found before it's sent. The server
/// checks the rest, such as the most common passwords.
pub(super) fn new_password_problem(
	password: &str,
	settings: Option<PasswordSettings>,
) -> Option<Problem> {
	let length = u32::try_from(password.chars().count()).unwrap_or(u32::MAX);

	match settings {
		_ if length == 0 => Some(Problem::NewPasswordMissing),

		Some(settings) if length < settings.min_length => {
			Some(Problem::PasswordTooShort(settings.min_length))
		}

		Some(settings) if length > settings.max_length => {
			Some(Problem::PasswordTooLong(settings.max_length))
		}

		_ => None,
	}
}
