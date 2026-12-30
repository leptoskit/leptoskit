//! An address at a domain an organization proved, whose single sign-on is
//! on: the organization's provider signs it in, or a code is emailed to it
//! after all.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::SsoRoute;
use leptoskit_auth::client::cancel_passkey_sign_in;
use leptoskit_native::Element;
use leptoskit_native::components::Button;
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
use crate::use_appearance;
use crate::use_messages;

impl SignInState {
	/// "Continue with" the organization's provider, or a code after all
	/// unless the organization asks for its single sign-on, or another
	/// address.
	pub(super) fn sso_step(&self, route: &SsoRoute, redirect_to: Option<&String>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let starting = self.provider.is_pending();
		let sending = self.send.is_pending();
		let provider = route.provider.clone();
		let redirect_to = redirect_to.cloned();

		View()
			.class(appearance.class(Part::Form))
			.children(self.came_back())
			.children(self.server_problem(self.provider.error()))
			.child(
				Button(messages.continue_with(&route.name))
					.enabled(!starting)
					.aria_busy(starting)
					.on_press(move || this.continue_with(provider.clone(), redirect_to.clone()))
					.class(appearance.class(Part::PrimaryButton)),
			)
			.children((!route.required).then(|| {
				Button(messages.email_code_instead())
					.enabled(!starting && !sending)
					.on_press(move || this.code_instead())
					.class(appearance.class(Part::SecondaryButton))
			}))
			.child(
				Button(messages.use_another_address())
					.on_press(move || this.another_address())
					.class(appearance.class(Part::LinkButton)),
			)
	}

	/// Continue from the address: to its organization's single sign-on when
	/// it has one, or a code emailed to it. A server without single sign-on
	/// says so once, and addresses go straight to a code after that.
	pub(super) fn submit_email(&self) {
		let email = self.email.get_untracked().trim().to_owned();

		if !looks_like_email(&email) {
			self.problem.set(Some(Problem::EmailMissing));

			return;
		}

		if self.sso_off.get_untracked() {
			self.send_code();

			return;
		}

		if self.sso.is_pending() || self.send.is_pending() || self.wait.holding() {
			return;
		}

		cancel_passkey_sign_in();
		self.problem.set(None);
		self.outcome.set(None);
		self.provider.reset();
		let this = *self;
		self.sso.mutate_with(
			email,
			MutateCallbacks::new()
				.on_success(move |found: SuccessArgs<Option<SsoRoute>, String, ()>| {
					match found.data {
						Some(route) => this.sso_route.set(Some(route)),
						None => this.send_code(),
					}
				})
				// Single sign-on is a shortcut: the code still works when the
				// server couldn't say.
				.on_error(move |failed: ErrorArgs<ErrorResponse, String, ()>| {
					if failed.error.error == "not_found" {
						this.sso_off.set(true);
					}

					this.send_code();
				}),
		);
	}

	/// A code emailed to the address after all.
	fn code_instead(&self) {
		self.sso_route.set(None);
		self.provider.reset();
		self.outcome.set(None);
		self.send_code();
	}

	/// Back to the address, as typed.
	fn another_address(&self) {
		self.sso_route.set(None);
		self.sso.reset();
		self.provider.reset();
		self.outcome.set(None);
	}
}
