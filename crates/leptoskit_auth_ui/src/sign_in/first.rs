//! The first step: the address to send a code to, or a provider, a
//! passkey, or a wallet. And when a provider's address turned out to be
//! another account's, the choice between that account and a new one.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::ProviderOutcome;
use leptoskit_auth::StartProvider;
use leptoskit_auth::client::PasskeyMode;
use leptoskit_auth::client::SignInMethod;
use leptoskit_auth::client::SignInStep;
use leptoskit_auth::client::cancel_passkey_sign_in;
use leptoskit_auth::client::provider_outcome;
use leptoskit_native::Element;
use leptoskit_native::Keyboard;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Image;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::SuccessArgs;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::Set;

use super::Problem;
use super::SignInState;
use super::looks_like_email;
use super::show_outcome;
use crate::Element as Part;
use crate::ProviderPlacement;
use crate::marks;
use crate::parts::badge;
use crate::parts::on_enter;
use crate::use_appearance;
use crate::use_messages;

impl SignInState {
	/// The address, with the providers and wallets above or below it, and
	/// the passkey.
	pub(super) fn email_step(&self, redirect_to: Option<&String>) -> Element {
		let appearance = use_appearance();
		let ways = self.ways(redirect_to);
		let form = self.email_form();
		let body = View().class(appearance.class(Part::Form));

		let body = match (ways, appearance.get_layout().provider_placement()) {
			(Some(ways), ProviderPlacement::Above) => body.child(ways).child(divider()).child(form),
			(Some(ways), ProviderPlacement::Below) => body.child(form).child(divider()).child(ways),
			(None, _) => body.child(form),
		};

		body.children(self.passkey_way())
	}

	/// The address and the button that emails it a code.
	fn email_form(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let email = self.email;
		let sending = self.send.is_pending();
		// Asking where the address signs in comes first, and says nothing
		// about a code yet.
		let looking = self.sso.is_pending();
		let label = messages.email_label();
		let hint = messages.email_hint();

		let send = if looking {
			messages.continue_button()
		} else {
			self.wait.label(
				sending,
				messages.continue_button(),
				messages.sending_code(),
				|seconds| messages.try_again_in(seconds),
			)
		};

		View()
			.class(appearance.class(Part::Form))
			.child(
				View()
					.class(appearance.class(Part::Field))
					.child(
						View()
							.class(appearance.class(Part::RowHeading))
							.child(Text(label.clone()).class(appearance.class(Part::Label)))
							.children(
								(self.last_used() == Some(SignInMethod::Email))
									.then(|| badge(messages.last_used())),
							),
					)
					.child(
						TextInput()
							.id("sign-in-email")
							.aria_label(label)
							.aria_required(true)
							.aria_description(hint.clone())
							.keyboard(Keyboard::Email)
							// Offers saved passkeys in the field's suggestions.
							.autocomplete("username webauthn")
							.placeholder(messages.email_placeholder())
							.value(email.get_untracked())
							.on_change(move |text| email.set(text.to_owned()))
							.submit_label(SubmitLabel::Go)
							.on_key(on_enter(move || this.submit_email()))
							.class(appearance.class(Part::Input)),
					)
					.child(Text(hint).class(appearance.class(Part::Hint))),
			)
			.children(self.problems(self.send.error()))
			.children(self.came_back())
			.child(
				Button(send)
					.enabled(!sending && !looking && self.wait.left() == 0)
					.aria_busy(sending || looking)
					.on_press(move || this.submit_email())
					.class(appearance.class(Part::PrimaryButton)),
			)
	}

	/// "Continue with …" for each provider, and "Sign in with …" for each
	/// wallet app when wallets may sign in, as buttons with words or, when
	/// the layout says so, a row of marks.
	fn ways(&self, redirect_to: Option<&String>) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let providers = self.providers.data().unwrap_or_default();
		let wallets_sign_in = self
			.wallet_settings
			.data()
			.is_some_and(|settings| settings.enabled && settings.sign_in);
		let apps = if wallets_sign_in {
			self.wallet_apps.data().unwrap_or_default()
		} else {
			Vec::new()
		};

		let problems: Vec<Element> = self
			.provider
			.error()
			.map(|error| messages.passkey_failed(&error))
			.into_iter()
			.chain(
				self.wallet
					.error()
					.map(|error| messages.wallet_failed(&error)),
			)
			.map(|problem| Alert(problem).class(appearance.class(Part::Alert)))
			.collect();

		if providers.is_empty() && apps.is_empty() && problems.is_empty() {
			return None;
		}

		let icons = appearance
			.get_layout()
			.providers_as_icons(providers.len() + apps.len());
		let starting = self.provider.is_pending();
		let signing = self.wallet.is_pending();
		let mut buttons = Vec::new();

		let remembered = self.last_used();

		for provider in providers {
			let id = provider.id.clone();
			let used = remembered.as_ref() == Some(&SignInMethod::Provider(provider.id.clone()));
			let redirect_to = redirect_to.cloned();
			let label = messages.continue_with(&provider.name);
			buttons.push((
				used,
				provider_button(
					label.clone(),
					marks::mark(&provider.id),
					if icons { provider.name } else { label },
					icons,
					!starting,
					false,
					move || this.continue_with(id.clone(), redirect_to.clone()),
				),
			));
		}

		for app in apps {
			let name = app.name.clone();
			let used = remembered.as_ref() == Some(&SignInMethod::Wallet(app.name.clone()));
			let label = if signing {
				messages.waiting_for_wallet()
			} else {
				messages.sign_in_with_wallet(&app.name)
			};

			// A wallet app brings its own icon, as a data URL.
			let icon = (!app.icon.is_empty())
				.then(|| Image(app.icon.clone()).class(appearance.class(Part::ProviderIcon)));

			buttons.push((
				used,
				provider_button(
					label.clone(),
					icon,
					if icons && !signing { app.name } else { label },
					icons,
					!signing,
					signing,
					move || this.sign_in_with_wallet(name.clone()),
				),
			));
		}

		// The way this device signed in last goes first, marked.
		buttons.sort_by_key(|(used, _)| !*used);
		let buttons: Vec<Element> = buttons
			.into_iter()
			.map(|(used, button)| if used { last_used(button) } else { button })
			.collect();

		let list = if icons {
			View().class(appearance.class(Part::Providers)).child(
				View()
					.class(appearance.class(Part::ProviderRow))
					.children(buttons),
			)
		} else {
			View()
				.class(appearance.class(Part::Providers))
				.children(buttons)
		};

		Some(list.children(problems))
	}

	/// "Sign in with a passkey", and why it didn't work when the person
	/// asked, and "Sign in with a password" when the server takes them.
	fn passkey_way(&self) -> Vec<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let asked = self.asked_for_passkey.get();
		let waiting = asked && self.passkey.is_pending();

		let last = self.last_used();

		let mut way = vec![link_way(
			if waiting {
				messages.waiting_for_passkey()
			} else {
				messages.sign_in_with_passkey()
			},
			last == Some(SignInMethod::Passkey),
			!waiting,
			move || this.sign_in_with_passkey(),
		)];

		way.extend(self.passwords().map(|_| {
			link_way(
				messages.sign_in_with_password(),
				last == Some(SignInMethod::Password),
				true,
				move || this.use_password(true),
			)
		}));
		// A passkey picked from the email field's suggestions that failed
		// says why too.
		let shown = |error: &ErrorResponse| asked || error.passkey_was_chosen();
		way.extend(self.passkey.error().filter(shown).map(|error| {
			Alert(messages.passkey_failed(&error)).class(appearance.class(Part::Alert))
		}));

		way
	}

	/// Why a provider sign-in that came back failed.
	pub(super) fn came_back(&self) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();

		match self.outcome.get()? {
			ProviderOutcome::Failed(code) => {
				Some(Alert(messages.sign_in_failed(&code)).class(appearance.class(Part::Alert)))
			}
			_ => None,
		}
	}

	/// The provider's address is another account's: sign in to that one,
	/// or make a separate account.
	pub(super) fn email_in_use(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let outcome = self.outcome;
		let separately = self.separately;
		let creating = separately.is_pending();

		View()
			.class(appearance.class(Part::Form))
			.child(Status(messages.email_in_use()).class(appearance.class(Part::Notice)))
			.children(self.server_problem(separately.error()))
			.child(
				Button(messages.sign_in_with_email())
					.on_press(move || outcome.set(None))
					.class(appearance.class(Part::PrimaryButton)),
			)
			.child(
				Button(if creating {
					messages.creating_account()
				} else {
					messages.separate_account()
				})
				.enabled(!creating)
				.aria_busy(creating)
				.on_press(move || separately.mutate(()))
				.class(appearance.class(Part::SecondaryButton)),
			)
	}

	/// Emails the address a code.
	pub(super) fn send_code(&self) {
		let email = self.email.get_untracked().trim().to_owned();

		if !looks_like_email(&email) {
			self.problem.set(Some(Problem::EmailMissing));

			return;
		}

		if self.send.is_pending() || self.wait.holding() {
			return;
		}

		cancel_passkey_sign_in();
		self.problem.set(None);
		self.outcome.set(None);
		self.verify.reset();
		let this = *self;
		self.send.mutate_with(
			email.clone(),
			MutateCallbacks::new()
				.on_success(move |_| this.sent_to.set(Some(email)))
				.on_error(move |failed| this.wait.hold_off(&failed.error)),
		);
	}

	/// Signs in with a provider. A browser leaves for its page and reads
	/// how it ended when it comes back; a native app learns once the
	/// system browser closes.
	pub(super) fn continue_with(&self, provider: String, redirect_to: Option<String>) {
		if self.provider.is_pending() {
			return;
		}

		cancel_passkey_sign_in();
		let this = *self;
		self.problem.set(None);
		self.outcome.set(None);
		self.provider.mutate_with(
			StartProvider {
				provider,
				redirect_to,
				prompt: None,
			},
			MutateCallbacks::new().on_success(move |_| {
				show_outcome(this.outcome, this.second, provider_outcome());

				// Signed in, or on to the second step: an organization's single
				// sign-on that started it is done. A failure stays to say why.
				if !matches!(
					this.outcome.get_untracked(),
					None | Some(ProviderOutcome::Failed(_))
				) {
					this.sso_route.set(None);
				}
			}),
		);
	}

	fn sign_in_with_passkey(&self) {
		self.asked_for_passkey.set(true);
		self.passkey.mutate(PasskeyMode::Prompt);
	}

	/// Signs in with the wallet app called `wallet`, which asks the person
	/// to sign a message for this site.
	fn sign_in_with_wallet(&self, wallet: String) {
		if self.wallet.is_pending() {
			return;
		}

		cancel_passkey_sign_in();
		let this = *self;
		self.problem.set(None);
		self.wallet.mutate_with(
			wallet,
			MutateCallbacks::new().on_success(move |args: SuccessArgs<SignInStep, String, ()>| {
				if let SignInStep::SecondFactor(prompt) = args.data {
					this.second.set(Some(prompt));
				}
			}),
		);
	}
}

/// One way in: its mark, when there is one, and its words, unless the
/// row shows only marks. `label` is what a screen reader says.
fn provider_button(
	label: String,
	mark: Option<Element>,
	words: String,
	icons: bool,
	enabled: bool,
	busy: bool,
	press: impl Fn() + Send + Sync + 'static,
) -> Element {
	let appearance = use_appearance();
	let words = (!icons || mark.is_none()).then(|| Text(words));

	Pressable(label)
		.enabled(enabled)
		.aria_busy(busy)
		.on_press(press)
		.class(appearance.class(Part::ProviderButton))
		.children(mark)
		.children(words)
}

/// A way in shown as a link, such as "Sign in with a passkey", marked
/// when it's the way this device signed in last.
fn link_way(
	label: String,
	used: bool,
	enabled: bool,
	press: impl Fn() + Send + Sync + 'static,
) -> Element {
	let appearance = use_appearance();

	if used {
		last_used(
			Pressable(label.clone())
				.enabled(enabled)
				.aria_busy(!enabled)
				.on_press(press)
				.class(appearance.class(Part::LinkButton))
				.child(Text(label)),
		)
	} else {
		Button(label)
			.enabled(enabled)
			.aria_busy(!enabled)
			.on_press(press)
			.class(appearance.class(Part::LinkButton))
	}
}

/// Marks a way in "Last used": a badge to see, and a description to hear.
fn last_used(way: Element) -> Element {
	let words = use_messages().last_used();

	way.aria_description(words.clone()).child(badge(words))
}

/// "or", between the providers and the address.
fn divider() -> Element {
	let appearance = use_appearance();

	View()
		.class(appearance.class(Part::Divider))
		.child(View().class(appearance.class(Part::DividerLine)))
		.child(Text(use_messages().or()).class(appearance.class(Part::DividerText)))
		.child(View().class(appearance.class(Part::DividerLine)))
}
