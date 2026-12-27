//! `/sign-in` and `/sign-in/email` (`docs/agents/cloud-design.md` §7.1–7.2).
//!
//! One sheet for signing in and signing up: the server knows whether an
//! account exists, so the person never has to. GitHub comes first, an
//! emailed code second, then a quiet row of the other ways that can work
//! here. A way the server hasn't set up never shows. An address at a domain
//! an organisation proved, whose single sign-on is on, goes to that
//! organisation's identity provider, or gets its code after all.

use leptoskit::auth::ErrorResponse;
use leptoskit::auth::ProviderOutcome;
use leptoskit::auth::SsoRoute;
use leptoskit::auth::StartProvider;
use leptoskit::auth::client::EmailCode;
use leptoskit::auth::client::PasskeyMode;
use leptoskit::auth::client::SignInStep;
use leptoskit::native::Capitalize;
use leptoskit::native::FocusRequest;
use leptoskit::native::Keyboard;
use leptoskit::native::Live;
use leptoskit::native::Role;
use leptoskit::native::SubmitLabel;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit::query::SuccessArgs;
use leptoskit_router::Routable as _;

use super::masthead;
use super::redirect;
use crate::components::Connection;
use crate::components::Kind;
use crate::components::block_button;
use crate::components::button;
use crate::components::field;
use crate::components::field_focused;
use crate::components::focus_ring;
use crate::components::link;
use crate::components::margin_note;
use crate::components::plain_button;
use crate::components::problem;
use crate::components::sheet;
use crate::components::sheet_rule;
use crate::console::Console;
use crate::console::SignInFlow;
use crate::console::Who;
use crate::console::local_path;
use crate::routes::Navigation;
use crate::routes::Route;
use crate::routes::SignIn;
use crate::routes::SignInEmail;
use crate::style;

/// How long before another code can be sent.
pub const RESEND_AFTER: u32 = 30;

/// The ways to sign in that can work here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Methods {
	/// The server set GitHub up.
	pub github: bool,
	/// The server set Google up.
	pub google: bool,
	/// This browser can use passkeys.
	pub passkey: bool,
	/// A Solana wallet this browser offers, by name, when the server lets
	/// wallets sign in.
	pub wallet: Option<String>,
}

/// Which way to sign in is running.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Busy {
	/// None.
	#[default]
	Idle,
	/// Going to GitHub.
	GitHub,
	/// Going to Google.
	Google,
	/// Asking whether the address signs in with single sign-on.
	Looking,
	/// Going to an organisation's single sign-on.
	Sso,
	/// Sending a code.
	Email,
	/// Waiting for a passkey.
	Passkey,
	/// Waiting for a wallet.
	Wallet,
}

/// Everything the sign-in sheet shows.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
	clippy::struct_excessive_bools,
	reason = "facts about the visit that don't depend on each other"
)]
pub struct SignInSheet {
	/// Where to go after, on this site.
	pub next: Option<String>,
	/// The ways that can work here; `None` while the server's list loads.
	pub methods: Option<Methods>,
	/// Whether a terminal sent the person here.
	pub from_terminal: bool,
	/// Whether signing in is on the way to an invitation: to the cloud, or
	/// to an organisation.
	pub from_invitation: bool,
	/// Whether they came from the invite page itself, where an invite code
	/// lets a person in and the waitlist is.
	pub from_invite_page: bool,
	/// What went wrong last: a provider's answer, or the last action's error.
	pub problem: Option<String>,
	/// What's wrong with the address, found before anything is sent.
	pub email_problem: Option<String>,
	/// The account asked for a second step after a provider signed in.
	pub second_step: bool,
	/// The organisation's single sign-on the address signs in with.
	pub sso: Option<SsoRoute>,
	/// What's running.
	pub busy: Busy,
	/// The console can't reach the cloud.
	pub offline: bool,
}

impl SignInSheet {
	/// The sheet the console's state calls for on `route`.
	#[must_use]
	pub fn read(console: &Console, route: &SignIn) -> Self {
		let flow = console.sign_in;
		let next = local_path(route.next.as_deref());
		let outcome = outcome(route);
		let methods = console.providers.data().map(|providers| {
			let has = |id: &str| providers.iter().any(|provider| provider.id == id);
			let wallet_allowed = console
				.wallet_settings
				.data()
				.is_some_and(|settings| settings.enabled && settings.sign_in);
			Methods {
				github: has("github"),
				google: has("google"),
				passkey: console.mounted.get() && cfg!(target_arch = "wasm32"),
				wallet: wallet_allowed
					.then(|| {
						console.wallet_apps.data().and_then(|apps| {
							apps.into_iter().find(|app| app.sign_in).map(|app| app.name)
						})
					})
					.flatten(),
			}
		});
		let busy = if flow.provider.is_pending() {
			match flow.opening.get().as_deref() {
				Some("google") => Busy::Google,

				Some(id) if is_sso(id) => Busy::Sso,
				_ => Busy::GitHub,
			}
		} else if flow.sso.is_pending() {
			Busy::Looking
		} else if flow.send.is_pending() {
			Busy::Email
		} else if flow.passkey.is_pending() {
			Busy::Passkey
		} else if flow.wallet.is_pending() {
			Busy::Wallet
		} else {
			Busy::Idle
		};

		let action_error = flow
			.provider
			.error()
			.or_else(|| flow.send.error())
			.or_else(|| flow.passkey.error())
			.or_else(|| flow.wallet.error())
			.or_else(|| flow.finish.error())
			.map(|error| sign_in_problem(&error));
		let second_step = matches!(outcome, Some(ProviderOutcome::SecondFactor(_)))
			|| matches!(flow.wallet.data(), Some(SignInStep::SecondFactor(_)));
		let provider = route.via.as_deref().unwrap_or("github");

		Self {
			from_terminal: next
				.as_deref()
				.is_some_and(|next| next.starts_with("/device")),
			// Only a link that carries an invitation: the invite page on its
			// own is also where the waitlist is.
			from_invitation: next.as_deref().is_some_and(|next| {
				next.starts_with("/invitations?code=") || next.starts_with("/organizations/join")
			}),
			from_invite_page: next.as_deref() == Some("/invitations"),
			next,
			methods,
			problem: action_error.or_else(|| {
				outcome
					.as_ref()
					.and_then(|outcome| outcome_problem(outcome, provider))
			}),
			email_problem: flow.problem.get(),
			second_step,
			sso: flow.sso_route.get(),
			busy,
			offline: console.connection.get() == Connection::Offline,
		}
	}
}

/// How a provider's sign-in ended, from the address it sent the person back
/// to.
fn outcome(route: &SignIn) -> Option<ProviderOutcome> {
	let mut query = Vec::new();

	if let Some(auth) = &route.auth {
		query.push(format!("auth={auth}"));
	}

	if let Some(error) = &route.auth_error {
		query.push(format!("auth_error={error}"));
	}

	if let Some(factors) = &route.auth_factors {
		query.push(format!("auth_factors={factors}"));
	}

	ProviderOutcome::from_query(&query.join("&"))
}

/// Whether a provider's ID is an organisation's single sign-on: `sso-` and
/// the organisation's ID.
fn is_sso(id: &str) -> bool {
	id.starts_with("sso-")
}

/// A provider's name, from its ID.
fn provider_name(id: &str) -> &'static str {
	match id {
		"google" => "Google",

		id if is_sso(id) => "Single sign-on",
		_ => "GitHub",
	}
}

/// What to say about a provider's answer, when it needs saying.
#[must_use]
pub fn outcome_problem(outcome: &ProviderOutcome, provider: &str) -> Option<String> {
	let name = provider_name(provider);

	match outcome {
		ProviderOutcome::Failed(code) => {
			let why = match code.as_str() {
				"cancelled" | "access_denied" => "the request was cancelled".to_owned(),
				"provider" => format!("{name} couldn't be reached"),
				other => format!("it answered “{other}”"),
			};

			Some(format!(
				"{name} didn't sign you in: {why}. Try again, or use another way."
			))
		}
		ProviderOutcome::EmailInUse => Some(format!(
			"An account with this email already signs in another way. Sign in that way to add \
				 {} to it.",
			if is_sso(provider) {
				"single sign-on"
			} else {
				name
			}
		)),
		ProviderOutcome::SignedIn
		| ProviderOutcome::SecondFactor(_)
		| ProviderOutcome::Linked
		| ProviderOutcome::AlreadyLinked
		| ProviderOutcome::Merge
		| ProviderOutcome::SsoTested => None,
	}
}

/// What to say when signing in failed, from the server's error.
#[must_use]
pub fn sign_in_problem(error: &ErrorResponse) -> String {
	match error.error.as_str() {
		"invalid_email" => "That doesn't look like an email address.".to_owned(),
		"invalid_code" => {
			"That code didn't match, or it has expired. Check it and enter it again, or send a new \
			 one."
				.to_owned()
		}
		"rate_limited" => {
			format!(
				"Too many tries from this network. {}",
				retry_sentence(error.retry_after)
			)
		}
		"sign_in_expired" => "That took too long. Start again from the email.".to_owned(),
		// A dead end without the next step: only the cloud's operators can
		// turn an account back on.
		"disabled" => {
			"This account is turned off. Ask this cloud's operators to turn it back on.".to_owned()
		}
		"cancelled" => "The request was cancelled. Try again, or use another way.".to_owned(),
		"passkey_failed" => {
			"Your passkey didn't sign you in. Try again, or use another way.".to_owned()
		}
		"wallet_failed" => {
			"Your wallet didn't sign you in. Try again, or use another way.".to_owned()
		}
		_ => sentence(&error.message),
	}
}

/// "Try again in 12 minutes.", from the server's 720 seconds.
pub(crate) fn retry_sentence(seconds: Option<u64>) -> String {
	match seconds {
		Some(seconds) if seconds >= 90 => format!("Try again in {} minutes.", seconds.div_ceil(60)),
		Some(seconds) => {
			format!(
				"Try again in {seconds} second{}.",
				if seconds == 1 { "" } else { "s" }
			)
		}
		None => "Try again later.".to_owned(),
	}
}

/// The server's message as a sentence: a capital and a full stop.
pub(crate) fn sentence(message: &str) -> String {
	let mut chars = message.trim().chars();
	let mut sentence: String = chars
		.next()
		.map(|first| first.to_uppercase().chain(chars).collect())
		.unwrap_or_default();

	if !sentence.ends_with('.') {
		sentence.push('.');
	}

	sentence
}

/// Whether `email` could be an address: something, an `@`, and a domain
/// with a dot. The server checks it properly.
#[must_use]
pub fn looks_like_email(email: &str) -> bool {
	let email = email.trim();
	let Some((local, domain)) = email.split_once('@') else {
		return false;
	};

	!local.is_empty()
		&& domain.contains('.')
		&& !domain.starts_with('.')
		&& !domain.ends_with('.')
		&& !email.contains(char::is_whitespace)
}

/// `/sign-in`.
pub fn page(route: &SignIn, navigation: &Navigation) -> Element {
	let console = Console::get();
	let next = local_path(route.next.as_deref());

	if let Who::SignedIn(_) = console.who() {
		let to = next.unwrap_or_else(|| "/welcome".to_owned());
		redirect(navigation, &to);

		return continuing(&to);
	}

	// A sent code goes on to its own sheet.
	if console.sign_in.send.is_success()
		&& let Some(to) = console.sign_in.sent_to.get()
	{
		redirect(navigation, &email_href(&to, next.as_deref()));
	}

	view(&console, &SignInSheet::read(&console, route))
}

/// Signed in already: on to where they were going.
fn continuing(to: &str) -> Element {
	sheet([
		masthead(),
		Heading(1, "You're signed in").class(style::DISPLAY),
		link(format!("{} →", onward(to)), to.to_owned()),
	])
}

/// Where a signed-in person goes on to, named as that page names itself,
/// or by its address.
fn onward(to: &str) -> String {
	let path = to.split(['?', '#']).next().unwrap_or(to);

	match path {
		"/device" => "Sign in a terminal".to_owned(),
		"/account" => "Your account".to_owned(),
		"/organizations" => "Your organisations".to_owned(),
		"/operator" => "Operator".to_owned(),
		// Welcome is where a signed-in person lands with nowhere else to
		// go, and it opens their projects once there are any: someone
		// coming back reads where they'll be.
		"" | "/" | "/welcome" => "Your projects".to_owned(),
		// A page with no name of its own here: back to it, not its address.
		_ => "Back to where you were".to_owned(),
	}
}

/// `/sign-in/email?to=…&next=…`.
fn email_href(to: &str, next: Option<&str>) -> String {
	Route::SignInEmail(SignInEmail {
		to: Some(to.to_owned()),
		next: next.map(str::to_owned),
	})
	.href()
	.to_string()
}

/// `/sign-in?via=<provider>&next=…`: where a provider sends the person back
/// to, so its answer can be named.
fn return_href(provider: &str, next: Option<&str>) -> String {
	Route::SignIn(SignIn {
		next: next.map(str::to_owned),
		via: Some(provider.to_owned()),
		auth: None,
		auth_error: None,
		auth_factors: None,
	})
	.href()
	.to_string()
}

/// The sign-in sheet.
pub fn view(console: &Console, state: &SignInSheet) -> Element {
	let console = *console;
	let flow = console.sign_in;
	let ring = |id: &str, control: Element| focus_ring(console.focus, id, control);
	let busy = state.busy;
	let disabled = state.offline || busy != Busy::Idle;
	let next = state.next.clone();

	let mut lines = vec![
		masthead(),
		View()
			.class("flex-col gap-2")
			.child(Heading(1, "Sign in").class(style::DISPLAY))
			.child(
				Text(
					"One account for your apps' servers, databases and domains. New here? \
					 Signing in makes your account.",
				)
				.class(style::SECONDARY),
			),
	];

	if state.from_terminal {
		lines.push(margin_note(
			"Your terminal is waiting. Sign in, then approve it.",
		));
	}

	if state.from_invitation {
		lines.push(margin_note(
			"You have an invitation. Sign in, and it's waiting for you.",
		));
	}

	if state.from_invite_page {
		lines.push(margin_note(
			"Have an invite code? Sign in, then enter it. No code yet? After signing in you can \
			 join the waitlist.",
		));
	}

	lines.push(sheet_rule());
	// Someone with an invitation knows why they're here: on a phone the
	// field comes first, without the list.
	let invited = state.from_invitation || state.from_invite_page;
	lines.push(
		View()
			.class(if invited {
				"hidden sm:flex flex-col gap-2"
			} else {
				"flex-col gap-2"
			})
			.role(Role::List)
			.accessibility_label("What you get")
			.children(
				[
					"Ship an app from its folder",
					"Go back to an earlier deployment that ran",
					// True on every cloud, whether or not it sells a plan.
					"Start free, with no card asked for",
				]
				.into_iter()
				.map(|line| {
					View()
						.class("flex-row items-start gap-2")
						.role(Role::ListItem)
						.child(
							View()
								.class(style::LIST_MARK)
								.child(crate::components::glyph(crate::components::ICON_CHECK)),
						)
						.child(Text(line).class(style::BODY).class("flex-1"))
				}),
			),
	);
	// The list's closing rule goes with it, so no two rules meet.
	lines.push(if invited {
		sheet_rule().class("hidden sm:flex")
	} else {
		sheet_rule()
	});

	if let Some(problem_text) = &state.problem {
		lines.push(problem(problem_text.clone()));
	}

	if state.offline {
		lines.push(problem("You're offline. Signing in needs a connection."));
	}

	if state.second_step {
		lines.push(second_step(&console));
	}

	match (&state.sso, &state.methods) {
		(Some(route), _) => lines.push(sso_step(&console, route, state)),
		(None, None) => {
			lines.push(super::loading(
				"Loading the ways to sign in",
				&["h-11 w-full"],
			));
		}
		(None, Some(methods)) => {
			if methods.github {
				let next = next.clone();
				lines.push(
					ring(
						"sign-in-github",
						block_button(
							"Continue with GitHub",
							(busy == Busy::GitHub).then_some("Opening GitHub…"),
							move || {
								flow.opening.set(Some("github".to_owned()));
								flow.provider.mutate(StartProvider {
									provider: "github".to_owned(),
									redirect_to: Some(return_href("github", next.as_deref())),
									prompt: None,
								});
							},
						)
						.class("w-full"),
					)
					.class("w-full"),
				);
			}

			// Without GitHub the code by email is the main way in.
			lines.push(email_row(&console, state, disabled, !methods.github));

			let quiet = quiet_ways(&console, methods, state, disabled);

			if !quiet.is_empty() {
				lines.push(
					View()
						.class("flex-row flex-wrap items-center gap-x-6")
						.role(Role::Group)
						.accessibility_label("Other ways to sign in")
						.children(quiet),
				);
			}
		}
	}

	lines.push(sheet_rule());
	lines.push(
		Text("By continuing you accept the Terms and the Privacy notice.").class(style::LABEL),
	);

	sheet(lines).test_id("sign-in")
}

/// Continue from the typed address: to its organisation's single sign-on
/// when it has one, or a code emailed to it.
fn submit(flow: SignInFlow, field: FocusRequest) {
	let email = flow.email.get_untracked().trim().to_owned();

	// Focus goes to the address, so its problem is read with it.
	if !looks_like_email(&email) {
		flow.problem
			.set(Some("That doesn't look like an email address.".to_owned()));
		crate::focus::again(field);

		return;
	}

	if flow.sso.is_pending() || flow.send.is_pending() {
		return;
	}

	flow.problem.set(None);
	flow.provider.reset();
	let without = email.clone();
	let unsure = email.clone();
	flow.sso.mutate_with(
		email,
		MutateCallbacks::new()
			.on_success(
				move |found: SuccessArgs<Option<SsoRoute>, String, ()>| match found.data {
					Some(route) => flow.sso_route.set(Some(route)),
					None => send_code(flow, without.clone()),
				},
			)
			// Single sign-on is a shortcut: the code still works when the
			// server couldn't say.
			.on_error(move |_| send_code(flow, unsure.clone())),
	);
}

/// A code emailed to `email`.
fn send_code(flow: SignInFlow, email: String) {
	flow.problem.set(None);
	flow.sent_to.set(None);
	flow.resent.set(false);
	let sent = email.clone();
	let sent_to = flow.sent_to;
	flow.send.mutate_with(
		email,
		MutateCallbacks::new().on_success(move |_| {
			sent_to.set(Some(sent));
			countdown(flow, RESEND_AFTER);
		}),
	);
}

/// The address's organisation signs in with its own identity provider:
/// continue there, have a code emailed after all unless the organisation
/// asks for its single sign-on, or use another address.
fn sso_step(console: &Console, route: &SsoRoute, state: &SignInSheet) -> Element {
	let console = *console;
	let flow = console.sign_in;
	let busy = state.busy;
	let disabled = state.offline || busy != Busy::Idle;
	let provider = route.provider.clone();
	let next = state.next.clone();
	let opening = format!("Opening {}…", route.name);
	let mut code = plain_button(
		Kind::Secondary,
		"Email me a code instead",
		(busy == Busy::Email).then_some("Sending…"),
		move || {
			let email = flow.email.get_untracked().trim().to_owned();
			flow.sso_route.set(None);
			flow.provider.reset();
			send_code(flow, email);
		},
	);

	let mut another = plain_button(Kind::Quiet, "Use a different email", None, move || {
		flow.sso_route.set(None);
		flow.sso.reset();
		flow.provider.reset();
	});

	if disabled && busy != Busy::Email {
		code = code.enabled(false);
	}

	if disabled {
		another = another.enabled(false);
	}

	View()
		.class("flex-col gap-3 w-full")
		.role(Role::Group)
		.accessibility_label("Single sign-on")
		.child(
			Text(format!(
				"{} signs you in with {}.",
				route.organization, route.name
			))
			.class(style::BODY),
		)
		.child(
			focus_ring(
				console.focus,
				"sign-in-sso",
				block_button(
					format!("Continue with {}", route.name),
					(busy == Busy::Sso).then_some(opening.as_str()),
					move || {
						flow.opening.set(Some(provider.clone()));
						flow.provider.mutate(StartProvider {
							provider: provider.clone(),
							redirect_to: Some(return_href(&provider, next.as_deref())),
							prompt: None,
						});
					},
				)
				.class("w-full"),
			)
			.class("w-full"),
		)
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-2")
				.children(
					(!route.required).then(|| focus_ring(console.focus, "sign-in-sso-code", code)),
				)
				.child(focus_ring(console.focus, "sign-in-sso-another", another)),
		)
}

/// The address field and its button, which wraps under it on phones. As
/// the main way in, the button is the sheet's raised one, under the field.
fn email_row(console: &Console, state: &SignInSheet, disabled: bool, main: bool) -> Element {
	let console = *console;
	let flow = console.sign_in;
	let typing = console.typing;
	let field_focus = console.field_focus;
	let send = move || submit(flow, field_focus);
	let input = TextInput()
		.submit_label(SubmitLabel::Send)
		.focus_on(field_focus)
		.value(flow.email.get())
		.autocomplete("email")
		.keyboard(Keyboard::Email)
		.capitalize(Capitalize::None)
		.autocorrect(false)
		.read_only(disabled)
		.on_change(move |text: &str| flow.email.set(text.to_owned()))
		.on(NativeEventSlot::Focus, move |_| {
			typing.set(true);
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			typing.set(false);
			EventOutcome::Unhandled
		})
		.on_key(move |key| {
			if key.is("Enter", false, false, false) {
				send();
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		});

	let working = match state.busy {
		Busy::Looking => Some("Checking…"),
		Busy::Email => Some("Sending…"),
		_ => None,
	};

	let field = field_focused(
		"sign-in-email",
		"Email",
		input,
		state.email_problem.as_deref(),
	);

	if main {
		let mut action =
			plain_button(Kind::Primary, "Email me a code", working, send).class("w-full");

		if disabled && working.is_none() {
			action = action.enabled(false);
		}

		return View().class("flex-col gap-4 w-full").child(field).child(
			focus_ring(
				console.focus,
				"sign-in-send",
				crate::components::raised_block(action),
			)
			.class("w-full"),
		);
	}

	let mut action = plain_button(Kind::Secondary, "Email me a code", working, send);

	if disabled && working.is_none() {
		action = action.enabled(false);
	}

	View()
		.class("flex-row flex-wrap items-end gap-2 w-full")
		.child(View().class("flex-1 min-w-[200px]").child(field))
		// The ring hugs its button (`self-start` in its own column); this
		// box puts the pair on the field's baseline in the row.
		.child(
			View()
				.class("self-end")
				.child(focus_ring(console.focus, "sign-in-send", action)),
		)
}

/// Passkey, Google and a Solana wallet: each only when it can work here.
fn quiet_ways(
	console: &Console,
	methods: &Methods,
	state: &SignInSheet,
	disabled: bool,
) -> Vec<Element> {
	let console = *console;
	let flow = console.sign_in;
	let busy = state.busy;
	let mut ways = Vec::new();
	let quiet = |label: &str, busy_label: Option<&str>, action: Box<dyn Fn() + Send + Sync>| {
		let mut control = plain_button(Kind::Quiet, label, busy_label, action);

		if disabled && busy_label.is_none() {
			control = control.enabled(false);
		}

		control
	};

	if methods.passkey {
		ways.push(quiet(
			"Use a passkey",
			(busy == Busy::Passkey).then_some("Waiting for your passkey…"),
			Box::new(move || flow.passkey.mutate(PasskeyMode::Prompt)),
		));
	}

	if methods.google {
		let next = state.next.clone();
		ways.push(quiet(
			"Use Google",
			(busy == Busy::Google).then_some("Opening Google…"),
			Box::new(move || {
				flow.opening.set(Some("google".to_owned()));
				flow.provider.mutate(StartProvider {
					provider: "google".to_owned(),
					redirect_to: Some(return_href("google", next.as_deref())),
					prompt: None,
				});
			}),
		));
	}

	if let Some(wallet) = &methods.wallet {
		let wallet = wallet.clone();
		ways.push(quiet(
			"Use a Solana wallet",
			(busy == Busy::Wallet).then_some("Waiting for your wallet…"),
			Box::new(move || flow.wallet.mutate(wallet.clone())),
		));
	}

	// Set apart by space, not dots, so a wrapped row never starts or ends
	// on one.
	ways
}

/// The second step, for an account with two-step verification.
fn second_step(console: &Console) -> Element {
	let console = *console;
	let flow = console.sign_in;
	let finish = move || {
		flow.finish
			.mutate(flow.factor_code.get_untracked().trim().to_owned());
	};
	let input = TextInput()
		.submit_label(SubmitLabel::Go)
		.value(flow.factor_code.get())
		.autocomplete("one-time-code")
		// A recovery code has letters, so the full keyboard, in capitals.
		.capitalize(Capitalize::Characters)
		.autocorrect(false)
		.class(style::MONO)
		.focus_on(console.field_focus)
		.on_change(move |text: &str| flow.factor_code.set(text.to_owned()))
		.on_key(move |key| {
			if key.is("Enter", false, false, false) {
				finish();
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		});

	View()
		.class("flex-col gap-3")
		.role(Role::Group)
		.accessibility_label("Two-step verification")
		.child(
			Text(
				"This account has two-step verification. Enter the code from your authenticator \
				 app, or a recovery code.",
			)
			.class(style::BODY),
		)
		.child(field(
			"sign-in-factor",
			"Authenticator or recovery code",
			input,
			None,
		))
		.child(focus_ring(
			console.focus,
			"sign-in-finish",
			button(
				Kind::Primary,
				"Continue",
				flow.finish.is_pending().then_some("Checking…"),
				finish,
			),
		))
}

/// Counts `seconds` down to zero, a second at a time, in the browser. Off
/// the browser it only sets the start, which the tests read. Whoever
/// pressed "Send a new code" during the wait hears when it's over.
fn countdown(flow: SignInFlow, seconds: u32) {
	flow.wait_pressed.set(false);
	flow.wait_note.set(None);
	flow.resend_in.set(seconds);
	tick(flow, seconds);
}

/// A second of the wait, then the next: each a timeout of its own, held by
/// nothing that a redraw cleans up. One that finds the time changed under
/// it stops: a newer wait counts from there.
fn tick(flow: SignInFlow, left: u32) {
	later(
		move || {
			if left == 0 || flow.resend_in.get_untracked() != left {
				return;
			}

			let left = left - 1;
			flow.resend_in.set(left);
			if left > 0 {
				tick(flow, left);
			} else if flow.wait_pressed.get_untracked() {
				let resent = flow.resent.get_untracked();
				say_wait(flow, move |_| said_wait_words(resent, 0));
			}
		},
		std::time::Duration::from_secs(1),
	);
}

/// Runs `work` once `delay` has passed, in the browser. Without the web
/// runtime (the crate's own default features) there is no clock to wait on.
#[cfg(feature = "web")]
fn later(work: impl FnOnce() + 'static, delay: std::time::Duration) {
	leptoskit::web::set_timeout(work, delay);
}

/// See the version above: nothing is waited for here.
#[cfg(not(feature = "web"))]
fn later(_work: impl FnOnce() + 'static, _delay: std::time::Duration) {}

/// Says `words` once through the wait's status, which nobody sees, then
/// clears it, so reading the page back finds the time under the buttons,
/// not a stale one. Cleared for a moment first, so a second press with
/// the same words is said again; the words are made then, from the seconds
/// left at that moment, so they say what the line on screen says. Only the
/// newest call speaks: two presses close together say one thing.
fn say_wait(flow: SignInFlow, words: impl FnOnce(u32) -> String + 'static) {
	thread_local! {
		#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
		static NEWEST: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
	}
	let call = NEWEST.with(|newest| {
		newest.set(newest.get().wrapping_add(1));
		newest.get()
	});
	let note = flow.wait_note;
	note.set(None);
	later(
		move || {
			if NEWEST.with(std::cell::Cell::get) != call {
				return;
			}

			let words = words(flow.resend_in.get_untracked());
			note.set(Some(words.clone()));
			later(
				move || {
					if note.with_untracked(|said| said.as_deref() == Some(words.as_str())) {
						note.set(None);
					}
				},
				std::time::Duration::from_secs(3),
			);
		},
		std::time::Duration::from_millis(150),
	);
}

/// What the line under the buttons says during the wait, `left` seconds
/// from its end, and what a press in it says: after a new code went, that
/// the newest one is the one to enter, first, then the wait in the same
/// words as before it went (and as the drop-ins say it). "Enter the newest
/// code" is held together, so no word of it ends a line alone.
#[must_use]
pub fn wait_words(resent: bool, left: u32) -> String {
	let wait = match left {
		0 => "You can send a new one now.".to_owned(),
		left => format!("You can send a new one in {}.", clock(left)),
	};

	if resent {
		format!("{NEWEST_CODE} {wait}")
	} else {
		wait
	}
}

/// [`wait_words`] as a press says them aloud, the time in words ("24
/// seconds"), since a reader says "0:24" as a clock time. The line on
/// screen keeps the figure.
#[must_use]
pub fn said_wait_words(resent: bool, left: u32) -> String {
	let wait = match left {
		0 => "You can send a new one now.".to_owned(),
		left => format!(
			"You can send a new one in {}.",
			leptoskit::auth_ui::seconds_in_words(left)
		),
	};

	if resent {
		format!("{} {wait}", NEWEST_CODE.replace('\u{a0}', " "))
	} else {
		wait
	}
}

/// What the code field is described by once a new code went, a hidden
/// line that holds still while the one under the buttons counts down.
const NEWEST_CODE: &str = "Enter\u{a0}the\u{a0}newest\u{a0}code.";

/// `0:24`.
#[must_use]
pub fn clock(seconds: u32) -> String {
	format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// The wait's line while it counts, [`wait_words`] on one line: the time
/// a clock figure in mono for the eye ("0:28"), hidden from reading, and
/// beside it the same time in words for a reader ("28 seconds"), so a
/// touch reader finds the line where it's seen and hears it whole.
fn wait_line(resent: bool, left: u32) -> Element {
	let before = if resent {
		format!("{NEWEST_CODE} You can send a new one in")
	} else {
		"You can send a new one in".to_owned()
	};

	// Its runs are inline in a browser, as a sentence's are; "in 0:28."
	// is held together, so the figure never starts a line alone.
	View()
		.class("max-w-[560px] flex-row flex-wrap")
		.test_id("prose")
		.child(Text(before).class(style::MUTED))
		.child(Text("\u{a0}").class(style::MUTED))
		.child(
			Text(clock(left))
				.class(style::FIGURE_MUTED)
				.aria_hidden(true),
		)
		.child(Text(".").class(style::MUTED).aria_hidden(true))
		.child(
			Text(format!("{}.", leptoskit::auth_ui::seconds_in_words(left)))
				.class(style::SR_ONLY)
				.test_id("said"),
		)
}

/// Everything the code sheet shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmailSheet {
	/// Where the code went.
	pub to: String,
	/// Where to go after, on this site.
	pub next: Option<String>,
	/// Whether the account asked for a second step.
	pub second_step: bool,
	/// What went wrong last with the code.
	pub problem: Option<String>,
	/// Why another code didn't go out: the sheet's, not the code field's,
	/// whose code isn't wrong for it.
	pub send_problem: Option<String>,
	/// Whether the problem is an empty press, which put focus on the
	/// field: the field reads it then, rather than an alert saying it too.
	pub problem_on_focus: bool,
	/// What the sheet is waiting for.
	pub waiting: EmailWait,
	/// Whether another code went out, asked for from this sheet, after the
	/// first. The sheet's own sentence already says where the first went.
	pub resent: bool,
	/// Seconds until another code can be sent.
	pub resend_in: u32,
}

/// What the code sheet is waiting for: one press at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmailWait {
	/// Nothing.
	Nothing,
	/// The code to be checked.
	Checking,
	/// Another code to go out.
	Sending,
}

/// `/sign-in/email`.
pub fn email_page(route: &SignInEmail, navigation: &Navigation) -> Element {
	let console = Console::get();
	let flow = console.sign_in;
	let next = local_path(route.next.as_deref());

	if let Who::SignedIn(_) = console.who() {
		let to = next.unwrap_or_else(|| "/welcome".to_owned());
		redirect(navigation, &to);

		return continuing(&to);
	}

	let Some(to) = route.to.clone().filter(|to| looks_like_email(to)) else {
		let back = next
			.as_deref()
			.map_or_else(|| "/sign-in".to_owned(), super::sign_in_href);
		redirect(navigation, &back);

		return continuing(&back);
	};

	let empty_press = flow.code_problem.get();
	let state = EmailSheet {
		second_step: matches!(flow.verify.data(), Some(SignInStep::SecondFactor(_))),
		problem_on_focus: empty_press.is_some(),
		// A press with no code says so before anything is sent.
		problem: empty_press.or_else(|| {
			flow.verify
				.error()
				.or_else(|| flow.finish.error())
				.map(|error| sign_in_problem(&error))
		}),
		send_problem: flow.send.error().map(|error| sign_in_problem(&error)),

		waiting: if flow.verify.is_pending() {
			EmailWait::Checking
		} else if flow.send.is_pending() {
			EmailWait::Sending
		} else {
			EmailWait::Nothing
		},

		resent: flow.resent.get() && flow.sent_to.get().as_deref() == Some(to.as_str()),
		resend_in: flow.resend_in.get(),
		to,
		next,
	};

	email_view(&console, navigation, &state)
}

/// The code sheet.
#[expect(clippy::too_many_lines, reason = "one sheet, top to bottom")]
pub fn email_view(console: &Console, navigation: &Navigation, state: &EmailSheet) -> Element {
	let console = *console;
	let flow = console.sign_in;
	let to = state.to.clone();
	let typing = console.typing;
	let land = console.field_focus;
	let verify = {
		let to = to.clone();
		move || {
			let code = flow.code.get_untracked().trim().to_owned();

			// An empty press is answered on the field, where focus goes so
			// it's read.
			if code.is_empty() {
				flow.code_problem
					.set(Some("Enter the code from the email.".to_owned()));
				crate::focus::again(land);

				return;
			}

			flow.code_problem.set(None);
			flow.verify.mutate_with(
				EmailCode {
					email: to.clone(),
					code,
				},
				// The account has a second step: its field takes focus,
				// once, as it appears. A refused code is an alert under
				// the field, with focus left where it was.
				MutateCallbacks::new().on_success(
					move |step: SuccessArgs<SignInStep, EmailCode, ()>| {
						if matches!(step.data, SignInStep::SecondFactor(_)) {
							land.request();
						}
					},
				),
			);
		}
	};
	let mut input = TextInput()
		.submit_label(SubmitLabel::Go)
		.value(flow.code.get())
		.autocomplete("one-time-code")
		.class(style::MONO)
		.capitalize(Capitalize::Characters)
		.autocorrect(false)
		.on_change(move |text: &str| {
			flow.code_problem.set(None);
			flow.code.set(text.to_owned());
		})
		.on(NativeEventSlot::Focus, move |_| {
			typing.set(true);
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			typing.set(false);
			EventOutcome::Unhandled
		})
		.on_key({
			let verify = verify.clone();
			move |key| {
				if key.is("Enter", false, false, false) {
					verify();
					return EventOutcome::Handled;
				}

				EventOutcome::Unhandled
			}
		});
	// Arriving here, focus lands in the code field, once (`app::start_live`).
	if !state.second_step {
		input = input.focus_on(land);
	}

	let different = {
		let navigation = navigation.clone();
		let back = super::sign_in_href(state.next.as_deref().unwrap_or("/"));
		move || {
			flow.send.reset();
			flow.verify.reset();
			flow.code_problem.set(None);
			flow.code.set(String::new());
			flow.resent.set(false);

			if let Some(route) = crate::console::route_of(&back) {
				navigation.navigate(route);
			}
		}
	};
	let resend = {
		let to = to.clone();
		move || {
			let sent_to = flow.sent_to;
			let resent = flow.resent;
			let sent = to.clone();
			flow.send.mutate_with(
				to.clone(),
				MutateCallbacks::new().on_success(move |_| {
					// Said once, as the lede now reads.
					let said =
						format!("A new code is on its way to {sent}. Enter the newest code.");
					sent_to.set(Some(sent));
					resent.set(true);
					countdown(flow, RESEND_AFTER);
					say_wait(flow, move |_| said);
				}),
			);
		}
	};
	// Waiting, it keeps focus and its name, so a screen reader isn't told
	// a new name every second; a press says the time left instead of
	// sending, and shows it under the buttons.
	let resend_button = plain_button(
		Kind::Quiet,
		"Send a new code",
		(state.waiting == EmailWait::Sending).then_some("Sending…"),
		move || {
			let left = flow.resend_in.get_untracked();
			if left > 0 {
				// A press during the wait says how long is left, once, and
				// the end of the wait is said when it comes.
				flow.wait_pressed.set(true);
				let again = flow.resent.get_untracked();
				say_wait(flow, move |left| said_wait_words(again, left));
			} else {
				flow.wait_note.set(None);
				resend();
			}
		},
	);
	// Nothing beside the button changes with the wait, so the row never
	// rewraps and the button keeps its place, and focus, when it ends. As
	// in the drop-ins, it carries no description of the wait: a press says
	// the time left.

	// A new code went: the line under the buttons says to enter the newest
	// one, through the wait and after it.
	let newest = state.resent;

	let mut lines = vec![
		masthead(),
		View()
			.class("flex-col gap-2")
			.child(Heading(1, "Check your email").class(style::DISPLAY))
			// The same sentence whichever code is newest, so nothing under
			// it moves as a new one goes: that's said under the buttons. "It
			// works" is held together, so "It" never ends a line alone.
			.child(
				crate::components::figured(
					&format!(
						"A code is on its way to {}. It\u{a0}works for 10 minutes.",
						state.to
					),
					style::SECONDARY,
					style::FIGURE_INLINE,
				)
				.id("sign-in-sent"),
			),
	];

	if state.second_step {
		if let Some(problem_text) = &state.problem {
			lines.push(problem(problem_text.clone()));
		}

		lines.push(second_step(&console));
	} else {
		// A wrong code is the field's: it's marked, and says so under it.
		// Where to look when it hasn't come is the field's hint, read
		// with it.
		// Focus lands in it on arrival, so it's described by where the code
		// went too, as /device's field is by its lead.
		let field = if state.problem_on_focus {
			crate::components::field_focused_led
		} else {
			crate::components::field_led
		};

		// After a new code went, the field is described by that too, so
		// coming back to it says which code to enter.
		let lead = if newest {
			"sign-in-sent sign-in-newest"
		} else {
			"sign-in-sent"
		};

		lines.push(field(
			"sign-in-code",
			"Code from the email",
			input,
			state.problem.as_deref(),
			crate::components::prose(
				"Eight letters and digits, such as `K7QM-R2XD`; the dash can be left out. Not \
				 there after a minute? Look in spam, or send a new one below.",
				style::MUTED,
			),
			lead,
		));
		lines.push(
			focus_ring(
				console.focus,
				"sign-in-verify",
				block_button(
					"Continue",
					(state.waiting == EmailWait::Checking).then_some("Checking…"),
					verify,
				),
			)
			.class("w-full"),
		);
	}

	// Sending another code failed: said by the sheet, by the button that
	// asked, so the code field isn't marked wrong for it.
	if let Some(send_problem) = &state.send_problem {
		lines.push(problem(send_problem.clone()));
	}

	lines.push(
		View()
			.class("flex-row flex-wrap items-center gap-x-6 gap-y-1")
			.child(focus_ring(
				console.focus,
				"sign-in-different",
				plain_button(Kind::Quiet, "Use a different email", None, different),
			))
			.child(focus_ring(console.focus, "sign-in-resend", resend_button)),
	);
	// The wait, under the buttons, once "Send a new code" was pressed
	// during it: the time left, counting down, then that it's over, as
	// the drop-ins show it; nothing sits below it to move. Beside it a
	// status nobody sees says a press's words, the end of the wait and a
	// new code going out, once each.
	// After a new code went it says so, and through a press's countdown it
	// still says which code to enter. "Enter the newest code" is held
	// together, so no word of it ends a line alone.
	let seen = if flow.wait_pressed.get() {
		Some(wait_words(newest, state.resend_in))
	} else {
		newest.then(|| "A new code is on its way. Enter\u{a0}the\u{a0}newest\u{a0}code.".to_owned())
	};

	// A reader reads the figure as a clock time, so while it counts the
	// line reads the time in words instead ("24 seconds").
	let counting = flow.wait_pressed.get() && state.resend_in > 0;
	let hidden = style::SR_ONLY;
	lines.push(
		View()
			// Close under the buttons it answers: their tap height is taken
			// back.
			.class(if seen.is_some() {
				"flex-col -mt-2.5"
			} else {
				hidden
			})
			.test_id("sign-in-wait")
			.child(
				Status(flow.wait_note.get().unwrap_or_default())
					.aria_live(Live::Polite)
					.class(hidden),
			)
			.child(match &seen {
				Some(_) if counting => wait_line(newest, state.resend_in).id("sign-in-wait-left"),
				// The wait's figures in mono, as every time is.
				Some(words) => crate::components::figured(words, style::MUTED, style::FIGURE_MUTED)
					.id("sign-in-wait-left"),
				None => Text(String::new()).class(hidden),
			})
			// What the code field is described by after a new code went:
			// these words alone, which hold still while the line above
			// counts down, so coming back to the field never reads out a
			// time that has moved on. Hidden from reading, as the line
			// above says them already.
			.child(
				Text(if newest {
					NEWEST_CODE.replace('\u{a0}', " ")
				} else {
					String::new()
				})
				.class(hidden)
				.aria_hidden(true)
				.id("sign-in-newest"),
			),
	);

	sheet(lines).test_id("sign-in-email")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn addresses_are_checked_loosely_before_sending() {
		assert!(looks_like_email("ana@example.com"));
		assert!(looks_like_email(" ana@example.com "));
		assert!(!looks_like_email("ana"));
		assert!(!looks_like_email("ana@example"));
		assert!(!looks_like_email("@example.com"));
		assert!(!looks_like_email("ana @example.com"));
		assert!(!looks_like_email("ana@.com"));
	}

	#[test]
	fn the_wait_after_too_many_tries_is_read_from_the_server() {
		assert_eq!(retry_sentence(Some(720)), "Try again in 12 minutes.");
		assert_eq!(retry_sentence(Some(1)), "Try again in 1 second.");
		assert_eq!(retry_sentence(None), "Try again later.");
	}

	#[test]
	fn provider_answers_are_named() {
		assert_eq!(
			outcome_problem(&ProviderOutcome::Failed("cancelled".to_owned()), "github").as_deref(),
			Some(
				"GitHub didn't sign you in: the request was cancelled. Try again, or use another \
				 way."
			)
		);
		assert_eq!(
			outcome_problem(&ProviderOutcome::Failed("provider".to_owned()), "google").as_deref(),
			Some(
				"Google didn't sign you in: Google couldn't be reached. Try again, or use another \
				 way."
			)
		);
		assert_eq!(outcome_problem(&ProviderOutcome::SignedIn, "github"), None);
	}

	#[test]
	fn server_errors_become_sentences() {
		let error = |code: &str, message: &str| ErrorResponse {
			error: code.to_owned(),
			message: message.to_owned(),
			retry_after: None,
		};
		assert_eq!(
			sign_in_problem(&error("invalid_code", "that code didn't work")),
			"That code didn't match, or it has expired. Check it and enter it again, or send a new \
			 one."
		);
		assert_eq!(
			sign_in_problem(&error("disabled", "this account is disabled")),
			"This account is turned off. Ask this cloud's operators to turn it back on."
		);
	}

	#[test]
	fn countdowns_read_as_a_clock() {
		assert_eq!(clock(24), "0:24");
		assert_eq!(clock(30), "0:30");
		assert_eq!(clock(61), "1:01");
	}
}
