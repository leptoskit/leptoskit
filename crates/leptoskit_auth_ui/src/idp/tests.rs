//! The consent and device screens drawn headless from a filled query
//! cache, with no server: what a screen reader hears, and what each step
//! shows.

use insta::assert_snapshot;
use leptoskit_auth::client;
use leptoskit_idp::client::consent;
use leptoskit_idp::client::device_request;
use leptoskit_native::IntoView;
use leptoskit_native::NativeKind;
use leptoskit_query::QueryClient;
use leptoskit_reactive::Owner;
use leptoskit_reactive::untrack;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;
use serde_json::Value;
use serde_json::json;

use super::Consent;
use super::DeviceCode;
use crate::Appearance;
use crate::Layout;
use crate::screens;

/// An executor that drops what it's given: fetches and answers never run,
/// so the screens draw from the cache the test filled.
struct Still;

impl leptoskit_reactive::CustomExecutor for Still {
	fn spawn(&self, _task: leptoskit_reactive::PinnedFuture<()>) {}

	fn spawn_local(&self, _task: leptoskit_reactive::PinnedLocalFuture<()>) {}
}

fn from<T: serde::de::DeserializeOwned>(value: Value) -> T {
	serde_json::from_value(value).expect("a valid fixture")
}

/// The request's handle in the fixtures.
const REQUEST: &str = "req-1";

fn signed_in() -> Value {
	json!({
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
	})
}

/// Notes' scopes, as the fixtures ask for them.
fn scopes() -> Value {
	json!([
		{ "name": "openid", "description": "Sign you in with your account." },
		{ "name": "notes:read", "description": "" },
	])
}

struct Screen {
	tester: WidgetTester,
	owner: Owner,
}

impl Screen {
	fn open(
		signed_in: bool,
		fill: impl FnOnce(&QueryClient),
		draw: impl Fn() -> leptoskit_native::Element + 'static,
	) -> Self {
		leptoskit_reactive::Executor::init_custom_executor(Still);
		let owner = Owner::new();
		owner.with(|| {
			let cache = QueryClient::new();
			cache.provide();
			cache.set_query_data(
				&client::session(),
				(),
				signed_in.then(|| from(self::signed_in())),
			);
			fill(&cache);
			screens::provide(Appearance::default().layout(Layout::default().app_name("Notes")));
		});
		let drawing = owner.clone();
		let tester = WidgetTester::new(
			// The tester draws again on `pump`, so drawing tracks nothing.
			move || drawing.with(|| untrack(&draw)),
			480.0,
			900.0,
		)
		.expect("the screen draws");

		Self { tester, owner }
	}

	fn has(&self, finder: &Finder) -> bool {
		!self.tester.find_all(finder).is_empty()
	}

	fn tap(&mut self, kind: NativeKind, name: &str) {
		self.tester
			.tap(&Finder::role(kind, name))
			.unwrap_or_else(|error| panic!("tapping {name}: {error}"));
	}
}

fn consent_for(request: Value) -> impl FnOnce(&QueryClient) {
	move |cache| cache.set_query_data(&consent(), REQUEST.to_owned(), from(request))
}

#[test]
fn an_app_asks_to_use_the_account() {
	let screen = Screen::open(
		true,
		consent_for(json!({
			"app": { "client_id": "partner", "name": "Partner" },
			"scopes": scopes(),
			"redirect_host": "partner.example",
		})),
		|| Consent::new(Some(REQUEST)).into_view(),
	);

	assert!(screen.has(&Finder::text("Partner wants to use your account")));
	assert!(screen.has(&Finder::text(
		"Either way, you'll go back to partner.example."
	)));
	assert!(screen.has(&Finder::text("notes:read")));
	assert!(screen.has(&Finder::text("Sign you in with your account.")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Allow")));
	assert_snapshot!(screen.tester.semantics());
}

#[test]
fn an_app_named_by_its_url_shows_its_host_and_a_caution() {
	let screen = Screen::open(
		true,
		consent_for(json!({
			"app": {
				"client_id": "https://editor.example/client.json",
				"name": "Editor",
				"site": "editor.example",
			},
			"scopes": [],
			"redirect_host": "127.0.0.1",
			"returns_to_device": true,
		})),
		|| Consent::new(Some(REQUEST)).into_view(),
	);

	assert!(screen.has(&Finder::text("From editor.example")));
	assert!(screen.has(&Finder::text(
		"Only allow this if you just started signing in from Editor on this device: another app \
		 here could be pretending to be it."
	)));
	assert!(screen.has(&Finder::text("Either way, you'll go back to 127.0.0.1.")));
	assert!(
		!screen.has(&Finder::text("It will be able to:")),
		"it asks only who's signing in"
	);
}

#[test]
fn allowing_waits_while_the_answer_is_sent() {
	let mut screen = Screen::open(
		true,
		consent_for(json!({
			"app": { "client_id": "partner", "name": "Partner" },
			"scopes": scopes(),
			"redirect_host": "partner.example",
		})),
		|| Consent::new(Some(REQUEST)).into_view(),
	);
	screen.tap(NativeKind::Button, "Allow");

	let button = screen
		.tester
		.find(&Finder::role(NativeKind::Button, "Allowing…"))
		.expect("allowing");
	assert_eq!(button.props.enabled, Some(false));
	let cancel = screen
		.tester
		.find(&Finder::role(NativeKind::Button, "Cancel"))
		.expect("cancel");
	assert_eq!(cancel.props.enabled, Some(false));
}

#[test]
fn a_page_without_a_request_says_so() {
	let screen = Screen::open(true, |_| {}, || Consent::new(None).into_view());

	assert!(screen.has(&Finder::text("Sign in with Notes")));
	assert!(screen.has(&Finder::text(
		"This page needs the request an app sent you here with. Go back to the app and start \
		 again."
	)));
}

#[test]
fn someone_signed_out_signs_in_first() {
	let screen = Screen::open(false, |_| {}, || Consent::new(Some(REQUEST)).into_view());

	assert!(screen.has(&Finder::text("Sign in to Notes")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Allow")));
}

fn device_for(code: &str, request: Value) -> impl FnOnce(&QueryClient) {
	let code = code.to_owned();
	move |cache| cache.set_query_data(&device_request(), code, from(request))
}

#[test]
fn a_device_code_is_asked_for_then_looked_up() {
	let mut screen = Screen::open(true, |_| {}, || DeviceCode::new(None).into_view());
	assert!(screen.has(&Finder::text("Connect a device")));
	assert_snapshot!("device_code_field", screen.tester.semantics());

	screen.tap(NativeKind::Button, "Continue");
	assert!(screen.has(&Finder::text("Enter the code your device shows.")));

	screen
		.tester
		.enter_text(&Finder::label("Code"), " wdjb-mjht ")
		.expect("typing");
	screen.tap(NativeKind::Button, "Continue");
	assert!(screen.has(&Finder::text("Looking up the code…")));
}

#[test]
fn a_devices_link_carries_its_code() {
	let screen = Screen::open(
		true,
		device_for(
			"WDJB-MJHT",
			json!({
				"app": { "client_id": "cli", "name": "Notes CLI" },
				"scopes": scopes(),
				"user_code": "WDJB-MJHT",
			}),
		),
		|| DeviceCode::new(Some("wdjb-mjht")).into_view(),
	);

	assert!(screen.has(&Finder::text("Let Notes CLI use your account?")));
	assert!(screen.has(&Finder::text("Check that your device shows WDJB-MJHT.")));
	assert!(screen.has(&Finder::text("notes:read")));
	assert_snapshot!("device_ask", screen.tester.semantics());
}

#[test]
fn a_device_that_wants_a_recent_sign_in_waits_for_one() {
	let mut screen = Screen::open(
		true,
		device_for(
			"WDJB-MJHT",
			json!({
				"app": { "client_id": "cli", "name": "Notes CLI" },
				"scopes": scopes(),
				"user_code": "WDJB-MJHT",
			}),
		),
		|| DeviceCode::new(Some("WDJB-MJHT")).into_view(),
	);
	assert!(!screen.has(&Finder::text("Confirm it's you")));

	// The server refused the approval: the account has no second factor,
	// so the person signs in again, and allows it then.
	let refused = screen.owner.with(|| {
		let messages = crate::use_messages();
		screens::device().confirm.refused(
			&leptoskit_auth::ErrorResponse {
				error: "reauthenticate".to_owned(),
				message: "sign in again".to_owned(),
				retry_after: None,
			},
			Some(messages.device_sign_in_again("Notes CLI")),
			|| {},
		)
	});
	assert!(refused);
	screen.tester.pump();

	assert!(screen.has(&Finder::text("Confirm it's you")));
	assert!(screen.has(&Finder::text(
		"Notes CLI asks for a recent sign-in. Sign in again, then allow it."
	)));
	assert!(screen.has(&Finder::role(
		NativeKind::Button,
		"Sign out to sign in again"
	)));
}

#[test]
fn consent_access_levels_preselect_default_cap_and_allow_downgrade() {
	let levels = vec![
		super::ConsentAccessLevel {
			scope: "budget:read".to_owned(),
			title: "Read only".to_owned(),
			description: "Inspect accounts and balances.".to_owned(),
			cumulative_scopes: vec!["budget:read".to_owned()],
			default_cap: false,
		},
		super::ConsentAccessLevel {
			scope: "budget:propose".to_owned(),
			title: "Suggest changes".to_owned(),
			description: "Draft moves for your approval.".to_owned(),
			cumulative_scopes: vec!["budget:read".to_owned(), "budget:propose".to_owned()],
			default_cap: true,
		},
		super::ConsentAccessLevel {
			scope: "budget:write".to_owned(),
			title: "Full control".to_owned(),
			description: "Apply edits and deletes directly.".to_owned(),
			cumulative_scopes: vec![
				"budget:read".to_owned(),
				"budget:propose".to_owned(),
				"budget:write".to_owned(),
			],
			default_cap: false,
		},
	];
	let mut screen = Screen::open(
		true,
		consent_for(json!({
			"app": { "client_id": "claude", "name": "Claude" },
			"scopes": [
				{ "name": "openid", "description": "Sign in" },
				{ "name": "budget:read", "description": "Read" },
				{ "name": "budget:propose", "description": "Propose" },
				{ "name": "budget:write", "description": "Write" }
			],
			"redirect_host": "claude.ai",
		})),
		move || {
			Consent::new(Some(REQUEST))
				.access_levels(levels.clone())
				.into_view()
		},
	);

	assert!(screen.has(&Finder::text("Choose access level")));
	assert!(screen.has(&Finder::text("Suggest changes (Recommended)")));
	assert!(screen.has(&Finder::text("Read only")));
	assert!(screen.has(&Finder::text("Full control")));

	let before = screen.tester.semantics();
	assert!(
		before.contains(r#"radio "Suggest changes" [checked=true]"#),
		"expected default_cap radio checked:\n{before}"
	);
	assert!(
		before.contains(r#"radio "Full control" [checked=false]"#),
		"expected Full control radio unchecked:\n{before}"
	);

	screen
		.tester
		.toggle(&Finder::role(NativeKind::Radio, "Read only"), true)
		.expect("downgrade to Read only");
	let after = screen.tester.semantics();
	assert!(
		after.contains(r#"radio "Read only" [checked=true]"#),
		"expected Read only checked after downgrade:\n{after}"
	);
}
