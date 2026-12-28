//! The sign-in screen drawn headless from a filled query cache, with no
//! server: what a screen reader hears at each step, and how the steps
//! move.

use std::pin::pin;
use std::sync::Arc;
use std::sync::Mutex;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;
use std::time::Duration;

use insta::assert_snapshot;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Factor;
use leptoskit_auth::ProviderOutcome;
use leptoskit_auth::SsoRoute;
use leptoskit_auth::client;
use leptoskit_auth::client::SecondFactorPrompt;
use leptoskit_native::Element;
use leptoskit_native::NativeKind;
use leptoskit_native::components::Text;
use leptoskit_query::QueryClient;
use leptoskit_query::SleepError;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::Owner;
use leptoskit_reactive::RenderEffect;
use leptoskit_reactive::Set;
use leptoskit_reactive::untrack;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;
use serde_json::Value;
use serde_json::json;

use super::SecondStep;
use super::SignIn;
use super::SignInState;
use super::is_local_path;
use super::looks_like_email;
use super::wait::count_down;
use super::wait::retry_after;
use crate::Appearance;
use crate::English;
use crate::Layout;
use crate::Messages;
use crate::ProviderPlacement;
use crate::screens;

/// An executor that drops what it's given: fetches never run, so the
/// screen draws from the cache the test filled.
struct Still;

impl leptoskit_reactive::CustomExecutor for Still {
	fn spawn(&self, _task: leptoskit_reactive::PinnedFuture<()>) {}

	fn spawn_local(&self, _task: leptoskit_reactive::PinnedLocalFuture<()>) {}
}

fn from<T: serde::de::DeserializeOwned>(value: Value) -> T {
	serde_json::from_value(value).expect("a valid fixture")
}

/// What the cache holds before the screen is drawn.
struct World {
	signed_in: bool,
	providers: Value,
	/// Whether wallets may sign in.
	wallets: bool,
	/// Whether the server takes passwords.
	passwords: bool,
	/// How this device signed in last.
	last: Value,
	layout: Layout,
}

impl Default for World {
	fn default() -> Self {
		Self {
			signed_in: false,
			providers: json!([
				{ "id": "google", "name": "Google" },
				{ "id": "github", "name": "GitHub" },
			]),
			wallets: true,
			passwords: true,
			last: Value::Null,
			layout: Layout::default(),
		}
	}
}

impl World {
	fn fill(&self, cache: &QueryClient) {
		cache.set_query_data(
			&client::session(),
			(),
			self.signed_in.then(|| {
				from(json!({
					"id": "00000000-0000-4000-8000-000000000001",
					"account_id": "00000000-0000-4000-8000-000000000002",
					"aal": "aal1",
					"authenticated_at": "2026-11-18T09:00:00Z",
					"mfa_at": null,
					"last_seen_at": "2026-12-04T08:30:00Z",
					"idle_expires_at": "2026-12-18T09:00:00Z",
					"expires_at": "2027-02-18T09:00:00Z",
					"device": "Firefox on macOS",
					"revoked_at": null,
					"created_at": "2026-11-18T09:00:00Z",
				}))
			}),
		);
		cache.set_query_data(&client::providers(), (), from(self.providers.clone()));
		cache.set_query_data(&client::last_sign_in(), (), from(self.last.clone()));
		cache.set_query_data(
			&client::password_settings(),
			(),
			from(json!({ "enabled": self.passwords, "min_length": 8, "max_length": 64 })),
		);
		cache.set_query_data(
			&client::wallet_settings(),
			(),
			from(
				json!({ "enabled": self.wallets, "sign_in": self.wallets, "chain_id": "solana:mainnet" }),
			),
		);
		cache.set_query_data(
			&client::wallet_apps(),
			(),
			from(json!([{ "name": "Phantom", "icon": "data:,", "sign_in": true }])),
		);
	}
}

struct Screen {
	tester: WidgetTester,
	owner: Owner,
}

impl Screen {
	fn prepare(world: &World) -> Owner {
		leptoskit_reactive::Executor::init_custom_executor(Still);
		let owner = Owner::new();
		owner.with(|| {
			let cache = QueryClient::new();
			cache.provide();
			world.fill(&cache);
			screens::provide(Appearance::default().layout(world.layout.clone()));
		});
		owner
	}

	fn open(world: &World, draw: impl Fn() -> Element + 'static) -> Self {
		let owner = Self::prepare(world);
		let drawing = owner.clone();
		let tester = WidgetTester::new(
			// The tester draws again on `pump`, so drawing tracks nothing.
			move || drawing.with(|| untrack(&draw)),
			480.0,
			1200.0,
		)
		.expect("the screen draws");

		Self { tester, owner }
	}

	/// A screen that draws again only when a signal it reads with `get`
	/// changes, as the browser does, so a field read with `get_untracked`
	/// stays at the value it was drawn with.
	fn open_tracked(world: &World, draw: impl Fn() -> Element + Send + Sync + 'static) -> Self {
		let owner = Self::prepare(world);
		let drawn = Arc::new(Mutex::new(None::<Element>));
		let painted = Arc::clone(&drawn);
		let drawing = owner.clone();
		owner.with(|| {
			RenderEffect::new(move |_| {
				*painted.lock().expect("the drawn screen") = Some(drawing.with(&draw));
			});
		});
		let tester = WidgetTester::new(
			move || {
				drawn
					.lock()
					.expect("the drawn screen")
					.clone()
					.expect("the screen was drawn")
			},
			480.0,
			1200.0,
		)
		.expect("the screen draws");

		Self { tester, owner }
	}

	fn sign_in(world: &World) -> Self {
		Self::open(world, || SignIn::new().into())
	}

	fn sign_in_tracked(world: &World) -> Self {
		Self::open_tracked(world, || SignIn::new().into())
	}

	fn state(&self) -> SignInState {
		self.owner.with(screens::sign_in)
	}

	/// Changes the state, then draws again.
	fn change(&mut self, change: impl FnOnce(SignInState)) {
		let state = self.state();
		self.owner.with(|| change(state));
		self.tester.pump();
	}

	fn tap(&mut self, kind: NativeKind, name: &str) {
		self.tester
			.tap(&Finder::role(kind, name))
			.unwrap_or_else(|error| panic!("tapping {name}: {error}"));
	}

	fn enabled(&self, kind: NativeKind, name: &str) -> bool {
		self.tester
			.find(&Finder::role(kind, name))
			.unwrap_or_else(|error| panic!("finding {name}: {error}"))
			.props
			.enabled
			.unwrap_or(true)
	}

	fn has(&self, finder: &Finder) -> bool {
		!self.tester.find_all(finder).is_empty()
	}
}

fn prompt(factors: &[Factor]) -> SecondFactorPrompt {
	SecondFactorPrompt {
		factors: factors.to_vec(),
		expires_in: 300,
	}
}

fn refusal(error: &str, retry_after: Option<u64>) -> ErrorResponse {
	ErrorResponse {
		error: error.to_owned(),
		message: "too many attempts; try again in 30 seconds".to_owned(),
		retry_after,
	}
}

#[test]
fn the_first_step_offers_every_way_in() {
	let screen = Screen::sign_in(&World::default());

	assert_snapshot!(screen.tester.semantics());
}

#[test]
fn the_providers_can_go_below_the_address() {
	let above = Screen::sign_in(&World::default()).tester.semantics();
	let below = Screen::sign_in(&World {
		layout: Layout::default().providers(ProviderPlacement::Below),
		..World::default()
	})
	.tester
	.semantics();
	let at = |outline: &str, text: &str| outline.find(text).expect(text);

	assert!(at(&above, "Continue with Google") < at(&above, "Email address"));
	assert!(at(&below, "Continue with Google") > at(&below, "Email address"));
}

#[test]
fn many_providers_show_as_a_row_with_their_names_for_screen_readers() {
	let world = World {
		providers: json!([
			{ "id": "google", "name": "Google" },
			{ "id": "github", "name": "GitHub" },
			{ "id": "apple", "name": "Apple" },
			{ "id": "microsoft", "name": "Microsoft" },
			{ "id": "acme-sso", "name": "Acme SSO" },
		]),
		..World::default()
	};
	let screen = Screen::sign_in(&world);

	assert!(screen.has(&Finder::role(
		NativeKind::Pressable,
		"Continue with Microsoft"
	)));
	// Each known provider shows its mark alone; one without a mark shows
	// its name.
	assert!(!screen.has(&Finder::text("Microsoft")));
	assert!(!screen.has(&Finder::text("Continue with Microsoft")));
	assert!(screen.has(&Finder::text("Acme SSO")));
}

#[test]
fn without_providers_or_wallets_there_is_no_divider() {
	let world = World {
		providers: json!([]),
		wallets: false,
		..World::default()
	};
	let screen = Screen::sign_in(&world);

	assert!(!screen.has(&Finder::text("or")));
	assert!(!screen.has(&Finder::role(NativeKind::Pressable, "Sign in with Phantom")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Sign in with a passkey")));
}

#[test]
fn the_layout_brings_the_logo_name_and_links() {
	let world = World {
		layout: Layout::default()
			.logo("asset://logo.png", "Acme")
			.app_name("Acme")
			.privacy_url("https://acme.example/privacy")
			.terms_url("https://acme.example/terms"),
		..World::default()
	};
	let screen = Screen::sign_in(&world);

	assert!(screen.has(&Finder::text("Sign in to Acme")));
	assert!(screen.has(&Finder::label("Acme")));
	assert!(screen.has(&Finder::text("Privacy")));
	assert!(screen.has(&Finder::text("Terms")));
	assert!(!screen.has(&Finder::text("Help")));
}

#[test]
fn an_address_is_checked_before_a_code_is_sent() {
	let mut screen = Screen::sign_in(&World::default());
	screen.tap(NativeKind::Button, "Continue");
	assert!(screen.has(&Finder::text(
		"Enter an email address, such as ada@example.com."
	)));

	screen
		.tester
		.enter_text(&Finder::label("Email address"), "ada@example.com")
		.expect("typing");
	screen.tap(NativeKind::Button, "Continue");

	assert!(!screen.has(&Finder::text(
		"Enter an email address, such as ada@example.com."
	)));
	// Where the address signs in is asked first, and no code is said to be
	// on its way yet.
	assert!(!screen.enabled(NativeKind::Button, "Continue"));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Sending a code…")));
}

#[test]
fn without_single_sign_on_a_code_is_sent_at_once() {
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| state.sso_off.set(true));
	screen
		.tester
		.enter_text(&Finder::label("Email address"), "ada@example.com")
		.expect("typing");
	screen.tap(NativeKind::Button, "Continue");

	assert!(screen.has(&Finder::role(NativeKind::Button, "Sending a code…")));
}

/// Acme's single sign-on, with Okta.
fn acme() -> SsoRoute {
	SsoRoute {
		provider: "sso-00000000-0000-4000-8000-0000000000c1".to_owned(),
		name: "Okta".to_owned(),
		organization: "Acme Corp".to_owned(),
		required: false,
	}
}

#[test]
fn an_address_at_an_organizations_domain_goes_to_its_provider() {
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| {
		state.email.set("ada@acme.com".to_owned());
		state.sso_route.set(Some(acme()));
	});

	assert_snapshot!(screen.tester.semantics());
	assert!(screen.has(&Finder::text("Acme Corp signs you in with Okta.")));
	assert!(!screen.has(&Finder::label("Email address")));

	screen.tap(NativeKind::Button, "Continue with Okta");

	assert!(!screen.enabled(NativeKind::Button, "Continue with Okta"));
	assert!(!screen.enabled(NativeKind::Button, "Email me a code instead"));
}

#[test]
fn an_organizations_address_may_still_get_a_code_or_be_changed() {
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| {
		state.email.set("ada@acme.com".to_owned());
		state.sso_route.set(Some(acme()));
	});
	screen.tap(NativeKind::Button, "Use a different address");

	let field = screen
		.tester
		.find(&Finder::label("Email address"))
		.expect("the address again");
	assert_eq!(field.props.value.as_deref(), Some("ada@acme.com"));

	screen.change(|state| state.sso_route.set(Some(acme())));
	screen.tap(NativeKind::Button, "Email me a code instead");

	assert!(screen.has(&Finder::role(NativeKind::Button, "Sending a code…")));
	assert!(!screen.has(&Finder::text("Acme Corp signs you in with Okta.")));
}

#[test]
fn an_organization_that_asks_for_its_sign_on_offers_no_code() {
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| {
		state.email.set("ada@acme.com".to_owned());
		state.sso_route.set(Some(SsoRoute {
			required: true,
			..acme()
		}));
	});

	assert!(screen.has(&Finder::role(NativeKind::Button, "Continue with Okta")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Email me a code instead")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Use a different address")));
}

#[test]
fn starting_over_forgets_the_organizations_sign_on() {
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| {
		state.sso_route.set(Some(acme()));
		state.start_over();
	});

	assert!(screen.has(&Finder::label("Email address")));
}

#[test]
fn a_sent_code_is_asked_for() {
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| state.sent_to.set(Some("ada@example.com".to_owned())));

	assert_snapshot!(screen.tester.semantics());

	screen.tap(NativeKind::Button, "Sign in");
	assert!(screen.has(&Finder::text("Enter the code from the email.")));

	screen.tap(NativeKind::Button, "Use a different address");
	assert!(screen.has(&Finder::label("Email address")));
	assert!(!screen.has(&Finder::text("Enter the code from the email.")));
}

#[test]
fn the_second_step_asks_for_what_the_account_has() {
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| {
		state.second.set(Some(prompt(&[
			Factor::Totp,
			Factor::RecoveryCode,
			Factor::Passkey,
		])));
	});

	assert_snapshot!(screen.tester.semantics());

	screen.tap(NativeKind::Button, "Continue");
	assert!(screen.has(&Finder::text("Enter the code from your authenticator app.")));
}

#[test]
fn a_passkey_first_keeps_the_codes_behind_another_method() {
	const CODE: &str = "Code from your authenticator app, or a backup code";
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| {
		state.second.set(Some(prompt(&[
			Factor::Passkey,
			Factor::Totp,
			Factor::RecoveryCode,
		])));
	});

	assert_snapshot!(screen.tester.semantics());
	assert!(screen.has(&Finder::text("Use your passkey.")));
	assert!(!screen.has(&Finder::label(CODE)));

	screen.tap(NativeKind::Button, "Use another method");
	assert!(screen.has(&Finder::label(CODE)));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Use a passkey")));
	assert!(!screen.has(&Finder::text("Use your passkey.")));

	// The next sign-in starts with the passkey again.
	screen.tap(NativeKind::Button, "Start again");
	screen.change(|state| {
		state
			.second
			.set(Some(prompt(&[Factor::Passkey, Factor::RecoveryCode])));
	});
	assert!(!screen.has(&Finder::label(CODE)));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Use another method")));
}

#[test]
fn a_passkey_alone_needs_no_code_field() {
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| state.second.set(Some(prompt(&[Factor::Passkey]))));

	assert!(screen.has(&Finder::text("Use your passkey.")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Use a passkey")));
	assert!(!screen.has(&Finder::label(
		"Code from your authenticator app, or a backup code"
	)));

	screen.tap(NativeKind::Button, "Start again");
	assert!(screen.has(&Finder::label("Email address")));
}

#[test]
fn a_provider_that_came_back_says_how_it_ended() {
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| {
		state
			.outcome
			.set(Some(ProviderOutcome::Failed("access_denied".to_owned())));
	});
	assert!(screen.has(&Finder::text("Signing in was cancelled.")));

	screen.change(|state| state.outcome.set(Some(ProviderOutcome::EmailInUse)));
	assert!(screen.has(&Finder::role(
		NativeKind::Button,
		"Continue with a separate account"
	)));

	screen.tap(NativeKind::Button, "Sign in with my email");
	assert!(screen.has(&Finder::label("Email address")));
}

#[test]
fn a_rate_limit_counts_down_on_the_button() {
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| state.wait.hold_off(&refusal("rate_limited", Some(30))));

	assert!(!screen.enabled(NativeKind::Button, "Try again in 30 s"));

	// Starting over stops the countdown: the next address may be fine.
	screen.change(|state| state.start_over());
	assert!(screen.enabled(NativeKind::Button, "Continue"));
}

#[test]
fn signed_in_shows_the_apps_screen_or_signing_out() {
	let world = World {
		signed_in: true,
		..World::default()
	};
	let screen = Screen::sign_in(&world);
	assert!(screen.has(&Finder::text("You're signed in.")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Sign out")));

	let screen = Screen::open(&world, || {
		SignIn::new().signed_in(|| Text("Dashboard")).into()
	});
	assert!(screen.has(&Finder::text("Dashboard")));
	assert!(!screen.has(&Finder::text("You're signed in.")));
}

/// Where an app signing in with this one sends people to sign in first.
const AUTHORIZE: &str = "/oauth/authorize?client_id=partner&request_uri=urn%3Aexample";

#[test]
fn someone_already_signed_in_is_asked_before_going_back() {
	let world = World {
		signed_in: true,
		..World::default()
	};
	let screen = Screen::open(&world, || {
		SignIn::new()
			.return_to(Some(AUTHORIZE))
			.signed_in(|| Text("Dashboard"))
			.into()
	});

	assert!(screen.has(&Finder::text(
		"You're signed in. Continue, or sign in as someone else."
	)));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Continue")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Sign in as someone else")));
	assert!(!screen.has(&Finder::text("Dashboard")));

	// Only a path on this site is followed.
	for elsewhere in ["https://evil.example", "//evil.example", "/\t/evil.example"] {
		let screen = Screen::open(&world, move || {
			SignIn::new()
				.return_to(Some(elsewhere))
				.signed_in(|| Text("Dashboard"))
				.into()
		});
		assert!(screen.has(&Finder::text("Dashboard")), "{elsewhere}");
	}
}

#[test]
fn a_provider_comes_back_here_to_finish_before_going_on() {
	let screen = Screen::open(&World::default(), || {
		SignIn::new()
			.redirect_to("/sign-in")
			.return_to(Some(AUTHORIZE))
			.into()
	});
	// Still the first step, as for anyone signed out.
	assert!(screen.has(&Finder::label("Email address")));
	let state = screen.state();

	assert_eq!(
		state.provider_return(Some("/sign-in")).as_deref(),
		Some(
			"/sign-in?return_to=%2Foauth%2Fauthorize%3Fclient_id%3Dpartner%26request_uri%3Durn%\
			 253Aexample"
		),
	);
	assert_eq!(
		state.provider_return(Some("/sign-in?lang=en")).as_deref(),
		Some(
			"/sign-in?lang=en&return_to=%2Foauth%2Fauthorize%3Fclient_id%3Dpartner%26request_uri%\
			 3Durn%253Aexample"
		),
	);
	// Without the page, or past what the server takes, straight there.
	assert_eq!(state.provider_return(None).as_deref(), Some(AUTHORIZE));
	let long = format!("/oauth/authorize?state={}", "a".repeat(1000));
	state.return_to.set(Some(long.clone()));
	assert_eq!(
		state.provider_return(Some("/sign-in")).as_deref(),
		Some(long.as_str())
	);
	// With nowhere to go on to, the page alone.
	state.return_to.set(None);
	assert_eq!(
		state.provider_return(Some("/sign-in")).as_deref(),
		Some("/sign-in")
	);
}

#[test]
fn only_paths_on_this_site_are_gone_back_to() {
	assert!(is_local_path(AUTHORIZE));
	assert!(!is_local_path("https://evil.example"));
	assert!(!is_local_path("//evil.example"));
	assert!(!is_local_path("/\\evil.example"));
	assert!(!is_local_path("/\t/evil.example"));
	assert!(!is_local_path("/\n/evil.example"));
	assert!(!is_local_path(""));
}

#[test]
fn the_second_step_alone_shows_only_when_there_is_one() {
	let mut screen = Screen::open(&World::default(), || SecondStep::new().into());
	assert!(!screen.has(&Finder::text("Two-step verification")));

	screen.change(|state| state.second.set(Some(prompt(&[Factor::Totp]))));
	assert!(screen.has(&Finder::text("Two-step verification")));
	assert!(screen.has(&Finder::text(
		"Enter the 6-digit code from your authenticator app."
	)));
}

/// Runs a future that never waits.
fn finish<T>(future: impl Future<Output = T>) -> T {
	let mut future = pin!(future);

	match future
		.as_mut()
		.poll(&mut Context::from_waker(Waker::noop()))
	{
		Poll::Ready(value) => value,
		Poll::Pending => panic!("the future waited"),
	}
}

#[test]
fn the_countdown_stops_when_a_newer_one_starts_or_the_timer_fails() {
	let owner = Owner::new();
	owner.with(|| {
		let wait = super::wait::Wait::new();
		let state = || (wait.left_untracked(), wait.manual_untracked());

		// A timer that works counts to zero.
		wait.set_left(3);
		finish(count_down(wait, wait.generation(), |_| {
			Box::pin(async { Ok(()) })
		}));
		assert_eq!(state(), (0, false));

		// A countdown that isn't current changes nothing.
		wait.set_left(3);
		finish(count_down(wait, wait.generation() + 1, |_| {
			Box::pin(async { Ok(()) })
		}));
		assert_eq!(state(), (3, false));

		// Without a timer, the person tries again by hand.
		finish(count_down(wait, wait.generation(), |_: Duration| {
			Box::pin(async { Err(SleepError::Unavailable) })
		}));
		assert_eq!(state(), (0, true));
	});
}

#[test]
fn only_a_rate_limit_asks_to_wait() {
	assert_eq!(retry_after(&refusal("rate_limited", Some(30))), Some(30));
	assert_eq!(retry_after(&refusal("rate_limited", None)), Some(1));
	assert_eq!(retry_after(&refusal("invalid_code", Some(30))), None);
}

#[test]
fn addresses_are_checked_loosely() {
	assert!(looks_like_email("ada@example.com"));
	assert!(!looks_like_email("ada"));
	assert!(!looks_like_email("@example.com"));
	assert!(!looks_like_email("ada@localhost"));
	assert!(!looks_like_email("ada @example.com"));
}

#[test]
fn failures_are_explained_in_words() {
	let english = English;

	assert_eq!(
		english.passkey_failed(&refusal("cancelled", None)),
		"No passkey was used."
	);
	assert_eq!(
		english.passkey_failed(&refusal("passkey_failed", None)),
		"Too many attempts; try again in 30 seconds."
	);
	assert_eq!(
		english.wallet_failed(&refusal("cancelled", None)),
		"Nothing was signed."
	);
	assert!(
		english
			.wallet_failed(&refusal("unsupported", None))
			.starts_with("This device can't use that yet.")
	);
	assert_eq!(
		english.sign_in_failed("sign_in_expired"),
		"That took too long. Try again."
	);
	assert_eq!(
		english.second_step_hint(&[Factor::RecoveryCode, Factor::Passkey]),
		"Use your passkey, or enter one of your backup codes."
	);
}

#[test]
fn the_screen_keeps_what_was_typed_between_draws() {
	let mut screen = Screen::sign_in(&World::default());
	screen
		.tester
		.enter_text(&Finder::label("Email address"), "ada@example.com")
		.expect("typing");
	screen.tester.pump();

	assert_eq!(screen.state().email.get_untracked(), "ada@example.com");
	let field = screen
		.tester
		.find(&Finder::label("Email address"))
		.expect("the field");
	assert_eq!(field.props.value.as_deref(), Some("ada@example.com"));
}

#[test]
fn typing_the_email_keeps_it_showing_when_a_change_redraws_the_screen() {
	let mut screen = Screen::sign_in_tracked(&World::default());
	screen
		.tester
		.enter_text(&Finder::label("Email address"), "ada@example.com")
		.expect("typing");
	let field = screen
		.tester
		.find(&Finder::label("Email address"))
		.expect("the field");
	assert_eq!(field.props.value.as_deref(), Some("ada@example.com"));
}

#[test]
fn a_password_signs_in_when_the_server_takes_them() {
	let mut screen = Screen::sign_in(&World::default());
	screen.tap(NativeKind::Button, "Sign in with a password");
	assert!(screen.has(&Finder::label("Password")));

	screen.tap(NativeKind::Button, "Sign in");
	assert!(screen.has(&Finder::text(
		"Enter an email address, such as ada@example.com."
	)));

	screen
		.tester
		.enter_text(&Finder::label("Email address"), "ada@example.com")
		.expect("typing");
	screen.tap(NativeKind::Button, "Sign in");
	assert!(screen.has(&Finder::text("Enter your password.")));

	screen
		.tester
		.enter_text(&Finder::label("Password"), "correct horse battery staple")
		.expect("typing");
	screen.tap(NativeKind::Button, "Sign in");
	assert!(screen.has(&Finder::role(NativeKind::Button, "Signing in…")));
}

#[test]
fn a_forgotten_password_is_reset_with_a_code() {
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| {
		state.using_password.set(true);
		state.resetting.set(true);
		state.sent_to.set(Some("ada@example.com".to_owned()));
	});

	assert_snapshot!(screen.tester.semantics());

	screen.tap(NativeKind::Button, "Save and sign in");
	assert!(screen.has(&Finder::text("Enter the code from the email.")));

	screen
		.tester
		.enter_text(&Finder::label("Code"), "ABCD-EFGH")
		.expect("typing");
	screen
		.tester
		.enter_text(&Finder::label("New password"), "short")
		.expect("typing");
	screen.tap(NativeKind::Button, "Save and sign in");
	assert!(screen.has(&Finder::text("Use at least 8 characters.")));

	screen.tap(NativeKind::Button, "Back to signing in");
	assert!(screen.has(&Finder::label("Password")));
	assert!(!screen.has(&Finder::label("New password")));

	screen.tap(NativeKind::Button, "Email me a code instead");
	assert!(screen.has(&Finder::role(NativeKind::Button, "Continue")));
}

#[test]
fn a_password_on_a_new_device_asks_for_the_emailed_code() {
	let mut screen = Screen::sign_in(&World::default());
	screen.change(|state| {
		state.using_password.set(true);
		state.new_device.set(true);
		state.sent_to.set(Some("ada@example.com".to_owned()));
	});

	assert!(screen.has(&Finder::text(
		"This device is new to your account, so we sent a code to ada@example.com to confirm \
		 it's you."
	)));
	assert!(screen.has(&Finder::label("Code")));

	screen.tap(NativeKind::Button, "Use a different address");
	assert!(!screen.state().new_device.get_untracked());
	assert!(!screen.has(&Finder::label("Code")));
}

#[test]
fn without_passwords_there_is_no_password_way() {
	let world = World {
		passwords: false,
		..World::default()
	};
	let mut screen = Screen::sign_in(&world);
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Sign in with a password")));

	// Even a screen that chose passwords earlier asks for the address.
	screen.change(|state| state.using_password.set(true));
	assert!(!screen.has(&Finder::label("Password")));
}

#[test]
fn a_forgotten_password_needs_the_address_first() {
	let mut screen = Screen::sign_in(&World::default());
	screen.tap(NativeKind::Button, "Sign in with a password");
	screen.tap(NativeKind::Button, "Forgot your password?");

	assert!(screen.has(&Finder::text(
		"Enter an email address, such as ada@example.com."
	)));
	assert!(!screen.state().resetting.get_untracked());
}

#[test]
fn the_way_this_device_signed_in_last_comes_first_and_says_so() {
	let world = World {
		last: json!({ "Provider": "github" }),
		..World::default()
	};
	let outline = Screen::sign_in(&world).tester.semantics();
	let at = |text: &str| outline.find(text).expect(text);

	assert!(at("Continue with GitHub") < at("Continue with Google"));
	assert!(outline.contains(r#"button "Continue with GitHub" description="Last used""#));
	assert_eq!(outline.matches("Last used").count(), 1);

	let world = World {
		last: json!("Passkey"),
		..World::default()
	};
	let screen = Screen::sign_in(&world);
	assert!(
		screen
			.tester
			.semantics()
			.contains(r#"button "Sign in with a passkey" description="Last used""#)
	);

	let world = World {
		last: json!("Email"),
		..World::default()
	};
	let screen = Screen::sign_in(&world);
	assert!(screen.has(&Finder::text("Last used")));
}
