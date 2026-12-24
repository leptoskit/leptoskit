//! The sign-in screen: an email address, then the code emailed to it. The
//! same steps sign up an address that has no account yet, so there's no
//! separate sign-up screen. An account with two-step verification gets
//! one more step: its authenticator app, a backup code, or its passkey.
//!
//! A passkey signs in on its own, from its button or, in a browser that
//! offers them, from the email field's suggestions as soon as the screen
//! opens. Each provider the server set up gets a "Continue with …" button,
//! and, when wallets may sign in, each Solana wallet app gets a "Sign in
//! with …" button. An address at a domain an organization proved, whose
//! single sign-on is on, goes to its provider instead of being sent a
//! code.

mod code;
mod first;
mod password;
mod second;
mod sso;
#[cfg(test)]
mod tests;
mod wait;

use std::sync::Arc;

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::PasswordSettings;
use leptoskit_auth::ProviderInfo;
use leptoskit_auth::ProviderOutcome;
use leptoskit_auth::PublicSession;
use leptoskit_auth::SsoRoute;
use leptoskit_auth::StartProvider;
use leptoskit_auth::WalletSettings;
use leptoskit_auth::client::EmailCode;
use leptoskit_auth::client::EmailPassword;
use leptoskit_auth::client::PasskeyMode;
use leptoskit_auth::client::PasswordReset;
use leptoskit_auth::client::SecondFactorPrompt;
use leptoskit_auth::client::SignInMethod;
use leptoskit_auth::client::SignInStep;
use leptoskit_auth::client::WalletApp;
use leptoskit_auth::client::complete_sign_in;
use leptoskit_auth::client::complete_sign_in_with_passkey;
use leptoskit_auth::client::continue_provider_sign_up;
use leptoskit_auth::client::go_to;
use leptoskit_auth::client::last_sign_in;
use leptoskit_auth::client::passkey_sign_in;
use leptoskit_auth::client::password_settings;
use leptoskit_auth::client::provider_outcome;
use leptoskit_auth::client::providers;
use leptoskit_auth::client::reset_password;
use leptoskit_auth::client::send_code;
use leptoskit_auth::client::sign_in_with_password;
use leptoskit_auth::client::sign_in_with_provider;
use leptoskit_auth::client::sign_out_mutation;
use leptoskit_auth::client::sso_lookup;
use leptoskit_auth::client::use_auth;
use leptoskit_auth::client::verify_code;
use leptoskit_auth::client::wallet_apps;
use leptoskit_auth::client::wallet_settings;
use leptoskit_auth::client::wallet_sign_in;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Image;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Effect;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;

pub use self::second::SecondStep;
use self::wait::Wait;
use crate::Element as Part;
use crate::Logo;
use crate::screens;
use crate::use_appearance;
use crate::use_messages;

/// The sign-in screen, like Clerk's `<SignIn />`: an email address and the
/// code emailed to it, which also signs up a new address; a passkey;
/// "Continue with …" for each provider the server set up; a Solana wallet,
/// when wallets may sign in; and the second step for an account with
/// two-step verification, after any of them.
///
/// It reads the app's [`Appearance`](crate::Appearance), with its
/// [`Layout`](crate::Layout) (logo, app name, where the providers go, and
/// the footer's links), and [`Messages`](crate::Messages), and needs
/// [`provide`](crate::provide) when the app starts.
///
/// ```ignore
/// use leptoskit::auth_ui::SignIn;
///
/// fn sign_in() -> Element {
/// 	SignIn::new()
/// 		.redirect_to("/sign-in")
/// 		.signed_in(|| Redirect("/dashboard"))
/// 		.into_view()
/// }
/// ```
#[derive(Clone, Default)]
pub struct SignIn {
	redirect_to: Option<String>,
	return_to: Option<String>,
	signed_in: Option<Render>,
}

/// Draws part of the screen.
type Render = Arc<dyn Fn() -> Element + Send + Sync>;

impl SignIn {
	/// The screen, starting with the email address.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// The page a provider sign-in comes back to, such as `/sign-in`. It
	/// should show this screen or a [`SecondStep`], which say how it ended
	/// and ask for the second step. Without it, the server's default: `/`.
	#[must_use]
	pub fn redirect_to(mut self, path: impl Into<String>) -> Self {
		self.redirect_to = Some(path.into());
		self
	}

	/// Where to go once someone signs in here, such as back to
	/// `/oauth/authorize` when another app sent them to sign in with this
	/// one: the `?return_to=` the page was opened with. Only a path on this
	/// site is followed, so a link can't send anyone elsewhere. Someone who
	/// was already signed in is asked to continue or to sign in as someone
	/// else, so an app that asks them to sign in again can't loop.
	///
	/// A provider sign-in comes back to [`redirect_to`](Self::redirect_to)
	/// with the same `?return_to=`, to finish a second step here first, so
	/// that page should pass it on. Without `redirect_to`, it goes straight
	/// to `return_to`.
	///
	/// ```ignore
	/// fn sign_in(route: &SignInRoute) -> Element {
	/// 	SignIn::new()
	/// 		.redirect_to("/sign-in")
	/// 		.return_to(route.return_to.as_deref())
	/// 		.into_view()
	/// }
	/// ```
	#[must_use]
	pub fn return_to(mut self, path: Option<&str>) -> Self {
		self.return_to = path.filter(|path| is_local_path(path)).map(str::to_owned);
		self
	}

	/// What the screen shows once someone is signed in, such as a redirect
	/// into the app. By default, that they're signed in, and a button that
	/// signs out.
	#[must_use]
	pub fn signed_in(mut self, render: impl Fn() -> Element + Send + Sync + 'static) -> Self {
		self.signed_in = Some(Arc::new(render));
		self
	}

	fn render(&self) -> Element {
		let appearance = use_appearance();
		let state = screens::sign_in();
		state.open(self.return_to.as_deref());
		let root = View().class(appearance.class(Part::Root));

		match state.session.data() {
			Some(Some(_)) if state.return_to.get().is_some() => {
				root.child(state.continue_card()).children(footer())
			}

			Some(Some(_)) => match &self.signed_in {
				Some(render) => root.child(render()),
				None => root.child(state.signed_in_card()).children(footer()),
			},

			Some(None) => {
				let redirect_to = state.provider_return(self.redirect_to.as_deref());
				root.child(state.card(redirect_to.as_ref()))
					.children(footer())
			}
			None => root.child(state.checking()).children(footer()),
		}
	}
}

impl From<SignIn> for Element {
	fn from(sign_in: SignIn) -> Self {
		sign_in.render()
	}
}

impl IntoView for SignIn {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// What's wrong with what was typed, found before anything is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
	EmailMissing,
	CodeMissing,
	AppCodeMissing,
	/// The second step took too long, so signing in starts again.
	Expired,
	PasswordMissing,
	/// A new password, when resetting one.
	NewPasswordMissing,
	PasswordTooShort(u32),
	PasswordTooLong(u32),
}

/// The step the person is on.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
	/// The address, or a provider, passkey, or wallet.
	Email,
	/// The code emailed to the address.
	Code(String),
	/// The second step, for an account with two-step verification.
	Second(SecondFactorPrompt),
	/// A provider's address belongs to another account.
	EmailInUse,
	/// The address and its password.
	Password,
	/// The code emailed to the address, with a new password.
	Reset(String),
	/// The address is at an organization's domain, and it signs its
	/// people in with its own provider.
	Sso(SsoRoute),
}

/// The sign-in screen's state, made once under the app's root owner (see
/// [`screens`]) so its queries and the address typed outlive any one
/// render.
#[derive(Clone, Copy)]
pub(crate) struct SignInState {
	session: QueryHandle<Option<PublicSession>, ErrorResponse>,
	email: RwSignal<String>,
	code: RwSignal<String>,
	/// The address the last code went to. The screen asks for the code once
	/// it's set.
	sent_to: RwSignal<Option<String>>,
	/// A code from the authenticator app, or a backup code.
	factor_code: RwSignal<String>,
	/// The second step, once a first one asked for it.
	second: RwSignal<Option<SecondFactorPrompt>>,
	/// Whether the person asked for the codes, when the second step starts
	/// with a passkey.
	other_method: RwSignal<bool>,
	problem: RwSignal<Option<Problem>>,
	wait: Wait,
	/// How a provider sign-in that just came back ended.
	outcome: RwSignal<Option<ProviderOutcome>>,
	/// Whether the person pressed the passkey button, so its failure is
	/// worth saying. The request from the field's suggestions fails
	/// quietly.
	asked_for_passkey: RwSignal<bool>,
	send: MutationHandle<String, (), ErrorResponse>,
	verify: MutationHandle<EmailCode, SignInStep, ErrorResponse>,
	finish: MutationHandle<String, PublicSession, ErrorResponse>,
	passkey: MutationHandle<PasskeyMode, PublicSession, ErrorResponse>,
	passkey_second: MutationHandle<(), PublicSession, ErrorResponse>,
	providers: QueryHandle<Vec<ProviderInfo>, ErrorResponse>,
	provider: MutationHandle<StartProvider, (), ErrorResponse>,
	separately: MutationHandle<(), PublicSession, ErrorResponse>,
	sign_out: MutationHandle<(), (), ErrorResponse>,
	wallet_settings: QueryHandle<WalletSettings, ErrorResponse>,
	wallet_apps: QueryHandle<Vec<WalletApp>, ErrorResponse>,
	wallet: MutationHandle<String, SignInStep, ErrorResponse>,
	/// The password as typed: to sign in, or the new one in a reset.
	password: RwSignal<String>,
	/// Whether the person chose to sign in with a password.
	using_password: RwSignal<bool>,
	/// Whether the code the screen asks for resets a forgotten password.
	resetting: RwSignal<bool>,
	/// Whether the code the screen asks for confirms a password on a device
	/// the account hasn't used.
	new_device: RwSignal<bool>,
	password_settings: QueryHandle<PasswordSettings, ErrorResponse>,
	with_password: MutationHandle<EmailPassword, SignInStep, ErrorResponse>,
	reset: MutationHandle<PasswordReset, SignInStep, ErrorResponse>,
	/// How this device signed in last, which it keeps to itself.
	last: QueryHandle<Option<SignInMethod>, ErrorResponse>,
	/// Where to go once someone signs in here, from the page's
	/// `?return_to=`.
	return_to: RwSignal<Option<String>>,
	/// Whether the browser was sent there.
	going: RwSignal<bool>,
	/// Asks where an address signs in, before a code is sent to it.
	sso: MutationHandle<String, Option<SsoRoute>, ErrorResponse>,
	/// The organization's single sign-on the address goes to.
	sso_route: RwSignal<Option<SsoRoute>>,
	/// Whether the server has no single sign-on, so addresses are sent a
	/// code without asking.
	sso_off: RwSignal<bool>,
}

impl SignInState {
	/// Made in the owner that holds the `QueryClient`. The providers and
	/// wallets are asked for only while no one is signed in.
	pub(crate) fn new() -> Self {
		let session = use_auth();
		let signed_out = move || matches!(session.data(), Some(None));
		let passkey = use_mutation(passkey_sign_in());
		let wallet_settings = use_query_with(
			wallet_settings(),
			|| (),
			QueryObserverOptions::default().with_enabled(signed_out),
		);
		let wallets_sign_in = move || {
			signed_out()
				&& wallet_settings
					.data()
					.is_some_and(|settings| settings.enabled && settings.sign_in)
		};
		let second = RwSignal::new(None);
		let outcome = RwSignal::new(None);
		// A provider sign-in that came back says how it ended, in the page's
		// query in the browser.
		show_outcome(outcome, second, provider_outcome());

		let return_to = RwSignal::new(None::<String>);
		let going = RwSignal::new(false);
		// Once someone signs in here, go where the page was opened to go:
		// after they were seen signed out, or back from a provider that
		// signed them in. Someone already signed in isn't sent on by
		// itself; the screen asks them instead.
		Effect::new_isomorphic(move |seen_signed_out: Option<bool>| {
			if leptoskit_query::is_server() {
				return false;
			}

			let seen = seen_signed_out.unwrap_or(false);
			let back = matches!(outcome.get_untracked(), Some(ProviderOutcome::SignedIn));

			match (session.data(), return_to.get()) {
				(Some(None), _) => true,
				(Some(Some(_)), Some(path)) if (seen || back) && !going.get_untracked() => {
					outcome.set(None);
					going.set(go_to(&path).is_ok());
					false
				}

				_ => seen,
			}
		});
		// Each time someone is signed out, offer their saved passkeys in the
		// email field's suggestions, where the browser can. Not while
		// rendering on the server, so the first HTML matches the browser's.
		let offered = RwSignal::new(false);
		Effect::new_isomorphic(move |_| {
			if leptoskit_query::is_server() {
				return;
			}
			match session.data() {
				Some(None) if !offered.get_untracked() => {
					offered.set(true);
					passkey.mutate(PasskeyMode::Autofill);
				}

				Some(Some(_)) => offered.set(false),
				_ => {}
			}
		});

		Self {
			session,
			email: RwSignal::new(String::new()),
			code: RwSignal::new(String::new()),
			sent_to: RwSignal::new(None),
			factor_code: RwSignal::new(String::new()),
			second,
			other_method: RwSignal::new(false),
			problem: RwSignal::new(None),
			wait: Wait::new(),
			outcome,
			asked_for_passkey: RwSignal::new(false),
			send: use_mutation(send_code()),
			verify: use_mutation(verify_code()),
			finish: use_mutation(complete_sign_in()),
			passkey,
			passkey_second: use_mutation(complete_sign_in_with_passkey()),
			providers: use_query_with(
				providers(),
				|| (),
				QueryObserverOptions::default().with_enabled(signed_out),
			),
			provider: use_mutation(sign_in_with_provider()),
			separately: use_mutation(continue_provider_sign_up()),
			sign_out: use_mutation(sign_out_mutation()),
			wallet_settings,
			wallet_apps: use_query_with(
				wallet_apps(),
				|| (),
				QueryObserverOptions::default().with_enabled(wallets_sign_in),
			),
			wallet: use_mutation(wallet_sign_in()),
			password: RwSignal::new(String::new()),
			using_password: RwSignal::new(false),
			resetting: RwSignal::new(false),
			new_device: RwSignal::new(false),
			password_settings: use_query_with(
				password_settings(),
				|| (),
				QueryObserverOptions::default().with_enabled(signed_out),
			),
			with_password: use_mutation(sign_in_with_password()),
			reset: use_mutation(reset_password()),
			last: use_query_with(
				last_sign_in(),
				|| (),
				QueryObserverOptions::default().with_enabled(signed_out),
			),
			return_to,
			going,
			sso: use_mutation(sso_lookup()),
			sso_route: RwSignal::new(None),
			sso_off: RwSignal::new(false),
		}
	}

	/// Keeps where the page was opened to go, when it changes.
	fn open(&self, return_to: Option<&str>) {
		if self.return_to.get_untracked().as_deref() != return_to {
			self.going.set(false);
			self.return_to.set(return_to.map(str::to_owned));
		}
	}

	/// Where a provider sign-in comes back to: the sign-in page with the
	/// same `?return_to=`, so a second step is finished here first, or
	/// straight there when the page isn't known or the address would be too
	/// long for the server to take.
	fn provider_return(&self, redirect_to: Option<&str>) -> Option<String> {
		let Some(path) = self.return_to.get() else {
			return redirect_to.map(str::to_owned);
		};

		redirect_to
			.map(|page| {
				let joiner = if page.contains('?') { '&' } else { '?' };
				format!("{page}{joiner}return_to={}", encode(&path))
			})
			.filter(|back| back.len() <= MAX_RETURN)
			.or(Some(path))
	}

	/// For someone already signed in when the page opened to go somewhere:
	/// go on, or sign in as someone else.
	fn continue_card(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let app = appearance.get_layout().name().map(str::to_owned);
		let sign_out = self.sign_out;
		let signing_out = sign_out.is_pending();
		let going = self.going.get();
		let this = *self;

		View()
			.class(appearance.class(Part::Card))
			.child(header(
				messages.sign_in_title(app.as_deref()),
				Status(messages.continue_signed_in()),
			))
			.child(
				View()
					.class(appearance.class(Part::Form))
					.children(self.server_problem(sign_out.error()))
					.child(
						Button(messages.continue_button())
							.enabled(!signing_out && !going)
							.aria_busy(going)
							.on_press(move || this.go_on())
							.class(appearance.class(Part::PrimaryButton)),
					)
					.child(
						Button(if signing_out {
							messages.signing_out()
						} else {
							messages.sign_in_as_someone_else()
						})
						.enabled(!signing_out && !going)
						.aria_busy(signing_out)
						.on_press(move || sign_out.mutate(()))
						.class(appearance.class(Part::SecondaryButton)),
					),
			)
	}

	/// Goes where the page was opened to go.
	fn go_on(&self) {
		if let Some(path) = self.return_to.get_untracked() {
			self.going.set(go_to(&path).is_ok());
		}
	}

	/// How this device signed in last, for the "Last used" badge.
	fn last_used(&self) -> Option<SignInMethod> {
		self.last.data().flatten()
	}

	/// The step the person is on.
	fn step(&self) -> Step {
		match (self.second.get(), self.sent_to.get(), self.outcome.get()) {
			(Some(prompt), ..) => Step::Second(prompt),

			(None, Some(email), _) if self.resetting.get() => Step::Reset(email),
			(None, Some(email), _) => Step::Code(email),
			(None, None, Some(ProviderOutcome::EmailInUse)) => Step::EmailInUse,

			(None, None, _) => match self.sso_route.get() {
				Some(route) => Step::Sso(route),

				None if self.using_password.get() && self.passwords().is_some() => Step::Password,
				None => Step::Email,
			},
		}
	}

	/// The card for the step the person is on.
	fn card(&self, redirect_to: Option<&String>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let app = appearance.get_layout().name().map(str::to_owned);

		let (header, body) = match self.step() {
			Step::Email => (
				header(
					messages.sign_in_title(app.as_deref()),
					Text(messages.sign_in_subtitle()),
				),
				self.email_step(redirect_to),
			),
			Step::EmailInUse => (
				header(
					messages.sign_in_title(app.as_deref()),
					Text(messages.sign_in_subtitle()),
				),
				self.email_in_use(),
			),
			Step::Password => (
				header(
					messages.sign_in_title(app.as_deref()),
					Text(messages.sign_in_subtitle()),
				),
				self.password_step(),
			),
			Step::Reset(email) => (
				header(
					messages.reset_password_title(),
					Status(messages.reset_code_sent(&email)),
				),
				self.reset_step(self.passwords()),
			),
			Step::Code(email) => (
				header(
					messages.check_email_title(),
					Status(if self.new_device.get() {
						messages.confirm_new_device(&email)
					} else {
						messages.check_email(&email)
					}),
				),
				self.code_step(),
			),
			Step::Second(prompt) => (
				header(
					messages.second_step_title(),
					Status(messages.second_step_hint(&self.shown_factors(&prompt))),
				),
				self.second_step(&prompt),
			),
			Step::Sso(route) => (
				header(
					messages.sign_in_title(app.as_deref()),
					Status(messages.sso_found(&route.organization, &route.name)),
				),
				self.sso_step(&route, redirect_to),
			),
		};

		View()
			.class(appearance.class(Part::Card))
			.child(header)
			.child(body)
	}

	/// While the session is checked, or when it couldn't be.
	fn checking(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let app = appearance.get_layout().name().map(str::to_owned);
		let session = self.session;

		let body = match self.session.error() {
			Some(error) => View()
				.class(appearance.class(Part::Form))
				.child(Alert(messages.error(&error)).class(appearance.class(Part::Alert)))
				.child(
					Button(messages.try_again())
						.on_press(move || drop(session.refetch()))
						.class(appearance.class(Part::SecondaryButton)),
				),
			None => Status(messages.checking_session()).class(appearance.class(Part::Loading)),
		};

		View()
			.class(appearance.class(Part::Card))
			.child(header(
				messages.sign_in_title(app.as_deref()),
				Text(messages.sign_in_subtitle()),
			))
			.child(body)
	}

	/// What a signed-in person sees, unless the app shows something else.
	fn signed_in_card(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let app = appearance.get_layout().name().map(str::to_owned);
		let sign_out = self.sign_out;
		let signing_out = sign_out.is_pending();

		View()
			.class(appearance.class(Part::Card))
			.child(header(
				messages.sign_in_title(app.as_deref()),
				Status(messages.signed_in()),
			))
			.child(
				View()
					.class(appearance.class(Part::Form))
					.children(self.server_problem(sign_out.error()))
					.child(
						Button(if signing_out {
							messages.signing_out()
						} else {
							messages.sign_out()
						})
						.enabled(!signing_out)
						.aria_busy(signing_out)
						.on_press(move || sign_out.mutate(()))
						.class(appearance.class(Part::SecondaryButton)),
					),
			)
	}

	/// What's wrong with what was typed, if anything.
	fn typed_problem(&self) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();

		self.problem.get().map(|problem| {
			Alert(match problem {
				Problem::EmailMissing => messages.email_missing(),
				Problem::CodeMissing => messages.code_missing(),
				Problem::AppCodeMissing => messages.app_code_missing(),
				Problem::Expired => messages.second_step_expired(),
				Problem::PasswordMissing => messages.enter_password(),
				Problem::NewPasswordMissing => messages.password_missing(),
				Problem::PasswordTooShort(min) => messages.password_too_short(min),
				Problem::PasswordTooLong(max) => messages.password_too_long(max),
			})
			.class(appearance.class(Part::FieldError))
		})
	}

	/// The server's refusal, unless the countdown it started is over.
	fn server_problem(&self, error: Option<ErrorResponse>) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();

		error
			.filter(|error| self.wait.shows(error))
			.map(|error| Alert(messages.error(&error)).class(appearance.class(Part::Alert)))
	}

	/// What went wrong: a problem with what was typed first, then the
	/// server's answer.
	fn problems(&self, error: Option<ErrorResponse>) -> Option<Element> {
		self.typed_problem().or_else(|| self.server_problem(error))
	}

	/// Back to the address, forgetting the code, the second step, and how
	/// a provider sign-in ended.
	fn start_over(&self) {
		self.code.set(String::new());
		self.factor_code.set(String::new());
		self.sent_to.set(None);
		self.second.set(None);
		self.other_method.set(false);
		self.problem.set(None);
		self.outcome.set(None);
		self.wait.stop();

		self.send.reset();
		self.verify.reset();
		self.finish.reset();
		self.passkey_second.reset();
		self.password.set(String::new());
		self.resetting.set(false);
		self.new_device.set(false);
		self.with_password.reset();

		self.reset.reset();
		self.sso_route.set(None);
		self.sso.reset();
	}
}

/// The top of the card: the app's logo, the title, and the line under it.
pub(crate) fn header(title: String, subtitle: Element) -> Element {
	let appearance = use_appearance();

	View()
		.class(appearance.class(Part::Header))
		.children(appearance.get_layout().logo_image().map(logo))
		.child(Heading(1, title).class(appearance.class(Part::Title)))
		.child(subtitle.class(appearance.class(Part::Subtitle)))
}

/// The app's logo, a link when it has somewhere to go.
fn logo(logo: &Logo) -> Element {
	let class = use_appearance().class(Part::Logo).to_owned();

	match &logo.href {
		// The link carries the name; the picture inside it is decoration.
		Some(href) => Pressable(logo.label.clone())
			.href(href.clone())
			.child(Image(logo.source.clone()).class(class)),
		None => Image(logo.source.clone())
			.aria_label(logo.label.clone())
			.class(class),
	}
}

/// The links under the card, when the layout has any.
pub(crate) fn footer() -> Option<Element> {
	let appearance = use_appearance();
	let messages = use_messages();
	let links: Vec<Element> = appearance
		.get_layout()
		.links()
		.map(|(link, url)| {
			let label = messages.footer_link(link);
			Pressable(label.clone())
				.href(url.to_owned())
				.child(Text(label).class(appearance.class(Part::FooterLink)))
		})
		.collect();

	(!links.is_empty()).then(|| View().class(appearance.class(Part::Footer)).children(links))
}

/// Shows how a provider sign-in ended, with its second step when it asked
/// for one.
fn show_outcome(
	outcome: RwSignal<Option<ProviderOutcome>>,
	second: RwSignal<Option<SecondFactorPrompt>>,
	ended: Option<ProviderOutcome>,
) {
	if let Some(ProviderOutcome::SecondFactor(factors)) = &ended {
		second.set(Some(SecondFactorPrompt {
			factors: factors.clone(),
			expires_in: 300,
		}));
	}

	outcome.set(ended);
}

/// The longest address the server takes to come back to.
const MAX_RETURN: usize = 1024;

/// A path on this site, which no browser reads as another site's address,
/// so a `return_to` can't send anyone elsewhere. Browsers drop tabs and line
/// breaks from addresses, so `/\t/evil.example` would be `//evil.example`:
/// whitespace and control characters are refused too.
fn is_local_path(path: &str) -> bool {
	path.starts_with('/')
		&& !path.starts_with("//")
		&& !path
			.chars()
			.any(|c| c == '\\' || c.is_whitespace() || c.is_control())
}

/// A query value, percent-encoded: everything but the unreserved characters
/// (RFC 3986 §2.3).
fn encode(value: &str) -> String {
	use std::fmt::Write;

	let mut encoded = String::with_capacity(value.len());

	for byte in value.bytes() {
		if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
			encoded.push(char::from(byte));
		} else {
			let _ = write!(encoded, "%{byte:02X}");
		}
	}

	encoded
}

/// Whether `email` is worth sending to the server, which checks it
/// properly.
fn looks_like_email(email: &str) -> bool {
	email
		.split_once('@')
		.is_some_and(|(name, domain)| !name.is_empty() && domain.contains('.'))
		&& !email.contains(char::is_whitespace)
}
