//! The operator screens drawn headless from a filled query cache, with no
//! server: what a screen reader hears, and what each button asks before it
//! acts.

use std::sync::Arc;
use std::sync::Mutex;

use insta::assert_snapshot;
use leptoskit_auth::Account;
use leptoskit_auth::AccountSearch;
use leptoskit_auth::client;
use leptoskit_auth::client::ActivityPage;
use leptoskit_auth::client::OPERATOR_ROUTES;
use leptoskit_db::Id;
use leptoskit_native::IntoView;
use leptoskit_native::NativeKind;
use leptoskit_query::QueryClient;
use leptoskit_reactive::Owner;
use leptoskit_reactive::untrack;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;
use serde_json::Value;
use serde_json::json;

use super::User;
use super::Users;
use crate::Appearance;
use crate::screens;

/// An executor that drops what it's given: fetches and changes never run,
/// so the screens draw from the cache the test filled, and a change they
/// start stays pending.
struct Still;

impl leptoskit_reactive::CustomExecutor for Still {
	fn spawn(&self, _task: leptoskit_reactive::PinnedFuture<()>) {}

	fn spawn_local(&self, _task: leptoskit_reactive::PinnedLocalFuture<()>) {}
}

fn from<T: serde::de::DeserializeOwned>(value: Value) -> T {
	serde_json::from_value(value).expect("a valid fixture")
}

const ADA: &str = "00000000-0000-4000-8000-000000000002";
const BOB: &str = "00000000-0000-4000-8000-000000000004";
const ACME: &str = "00000000-0000-4000-8000-0000000000c1";

fn ada() -> Id<Account> {
	from(json!(ADA))
}

fn routes() -> String {
	OPERATOR_ROUTES.to_owned()
}

/// One account, as the list shows it.
fn summary(id: &str, email: &str, disabled: bool, locked: bool) -> Value {
	json!({
		"id": id,
		"email": email,
		"created_at": "2026-11-18T09:00:00Z",
		"disabled": disabled,
		"locked": locked,
	})
}

/// A session, as a device shows it.
fn session() -> Value {
	json!({
		"id": "00000000-0000-4000-8000-000000000001",
		"account_id": ADA,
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

/// Ada's account, whole, as an operator sees it.
fn overview() -> Value {
	let mut laptop = session();
	laptop["current"] = json!(false);
	laptop["browser"] = json!("Firefox");
	laptop["browser_version"] = json!("133.0");
	laptop["os"] = json!("macOS");
	laptop["kind"] = json!("desktop");
	laptop["ip_address"] = json!("203.0.113.9");
	laptop["place"] = json!({ "city": "Lagos", "country": "NG" });

	json!({
		"id": ADA,
		"created_at": "2026-11-18T09:00:00Z",
		"disabled": null,
		"locked_until": null,
		"operator": false,
		"emails": [
			{
				"id": "00000000-0000-4000-8000-0000000000a1",
				"email": "ada@example.com",
				"primary": true,
				"verified_at": "2026-11-18T09:00:00Z",
				"created_at": "2026-11-18T09:00:00Z",
			},
			{
				"id": "00000000-0000-4000-8000-0000000000a2",
				"email": "ada@old.example",
				"primary": false,
				"verified_at": null,
				"created_at": "2026-12-01T09:00:00Z",
			},
		],
		"mfa": {
			"totp": true,
			"recovery_codes": 8,
			"passkeys": 1,
			"password": false,
		},
		"passkeys": [{
			"id": "00000000-0000-4000-8000-0000000000b0",
			"name": "1Password",
			"backed_up": true,
			"automatic": false,
			"created_at": "2026-12-01T10:00:00Z",
			"last_used_at": "2026-12-03T17:05:00Z",
		}],
		"identities": [{
			"id": "00000000-0000-4000-8000-0000000000c9",
			"provider": "github",
			"provider_name": "GitHub",
			"name": null,
			"email": "ada@users.example",
			"email_confirmed": false,
			"created_at": "2026-11-25T09:00:00Z",
			"last_used_at": null,
		}],
		"wallets": [{
			"id": "00000000-0000-4000-8000-0000000000d1",
			"chain": "solana",
			"address": "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU",
			"label": null,
			"can_sign_in": true,
			"is_public": false,
			"verified_at": "2026-11-30T09:00:00Z",
			"last_proved_at": "2026-11-30T09:00:00Z",
		}],
		"devices": [laptop],
		"activity": [
			{
				"id": "00000000-0000-4000-8000-0000000000e3",
				"kind": "enabled",
				"by_operator": true,
				"actor_name": "LeptosKit Cloud: Ana Lima",
				"detail": null,
				"at": "2026-12-04T10:00:00Z",
			},
			{
				"id": "00000000-0000-4000-8000-0000000000e2",
				"kind": "disabled",
				"by_operator": true,
				"detail": "Chargeback",
				"at": "2026-12-04T09:00:00Z",
			},
			{
				"id": "00000000-0000-4000-8000-0000000000e1",
				"kind": "signed_in",
				"detail": null,
				"at": "2026-11-18T09:00:00Z",
				"browser": "Firefox",
				"browser_version": "133.0",
				"os": "macOS",
				"ip_address": "203.0.113.9",
				"place": { "city": "Lagos", "country": "NG" },
			},
		],
		"organizations": [{
			"id": ACME,
			"slug": "acme",
			"name": "Acme Corp",
			"role": "admin",
			"joined_at": "2026-11-20T09:00:00Z",
		}],
	})
}

struct Screen {
	tester: WidgetTester,
	owner: Owner,
}

impl Screen {
	fn open<V: IntoView>(draw: impl Fn() -> V + 'static) -> Self {
		Self::with(overview(), draw)
	}

	/// Ada's account as `overview` has it.
	fn with<V: IntoView>(overview: Value, draw: impl Fn() -> V + 'static) -> Self {
		leptoskit_reactive::Executor::init_custom_executor(Still);
		let owner = Owner::new();
		owner.with(|| {
			let cache = QueryClient::new();
			cache.provide();
			cache.set_query_data(&client::session(), (), Some(from(session())));
			cache.set_query_data(
				&client::mfa(),
				(),
				from(json!({ "totp": true, "recovery_codes": 8, "passkeys": 0 })),
			);
			cache.set_query_data(
				&client::operator_accounts(),
				(routes(), AccountSearch::default()),
				from(json!([
					summary(BOB, "bob@example.com", true, true),
					summary(ADA, "ada@example.com", false, false),
				])),
			);
			cache.set_query_data(
				&client::operator_account(),
				(routes(), ada()),
				from(overview),
			);
			screens::provide(Appearance::default());
		});
		let drawing = owner.clone();
		let tester = WidgetTester::new(
			// The tester draws again on `pump`, so drawing tracks nothing.
			move || drawing.with(|| untrack(|| draw().into_view())),
			480.0,
			6000.0,
		)
		.expect("the screen draws");

		Self { tester, owner }
	}

	/// Changes what the cache holds, then draws again.
	fn fill(&mut self, fill: impl FnOnce(&QueryClient)) {
		self.owner
			.with(|| fill(&leptoskit_query::use_query_client()));
		self.tester.pump();
	}

	fn tap(&mut self, kind: NativeKind, name: &str) {
		self.tester
			.tap(&Finder::role(kind, name))
			.unwrap_or_else(|error| panic!("tapping {name}: {error}"));
	}

	fn type_in(&mut self, label: &str, text: &str) {
		self.tester
			.enter_text(&Finder::label(label), text)
			.unwrap_or_else(|error| panic!("typing in {label}: {error}"));
	}

	fn has(&self, finder: &Finder) -> bool {
		!self.tester.find_all(finder).is_empty()
	}

	fn has_text(&self, text: &str) -> bool {
		self.has(&Finder::text(text))
	}

	fn has_button(&self, name: &str) -> bool {
		self.has(&Finder::role(NativeKind::Button, name))
	}

	fn button(&self, name: &str) -> leptoskit_testing::Widget {
		self.tester
			.find(&Finder::role(NativeKind::Button, name))
			.unwrap_or_else(|error| panic!("{name}: {error}"))
	}
}

#[test]
fn the_list_shows_each_account_with_its_state() {
	let opened = Arc::new(Mutex::new(Vec::new()));
	let mut screen = Screen::open({
		let opened = opened.clone();
		move || {
			let opened = opened.clone();
			Users::new().on_open(move |account| opened.lock().unwrap().push(account))
		}
	});

	assert_snapshot!(screen.tester.semantics());

	screen.tap(NativeKind::Button, "Open ada@example.com");

	assert_eq!(*opened.lock().unwrap(), vec![ada()]);
}

#[test]
fn without_open_the_rows_only_show() {
	let screen = Screen::open(Users::new);

	assert!(screen.has_text("ada@example.com"));
	assert!(!screen.has_button("Open ada@example.com"));
}

#[test]
fn a_search_reads_what_was_typed_and_says_when_nothing_matches() {
	let mut screen = Screen::open(Users::new);
	screen.type_in("Search accounts", "  zed@ ");
	screen.tap(NativeKind::Button, "Search");
	screen.fill(|cache| {
		cache.set_query_data(
			&client::operator_accounts(),
			(
				routes(),
				AccountSearch {
					q: "zed@".to_owned(),
					before: None,
				},
			),
			Vec::new(),
		);
	});

	assert!(screen.has_text("Nothing matches."));
	assert!(screen.has_text("Matching \u{201c}zed@\u{201d}, newest first."));
}

#[test]
fn a_full_page_offers_the_next_and_the_way_back() {
	let mut screen = Screen::open(Users::new);
	let page: Vec<Value> = (0..50)
		.map(|index| {
			summary(
				&format!("00000000-0000-4000-8000-{:012x}", 0x100 + index),
				&format!("user{index}@example.com"),
				false,
				false,
			)
		})
		.collect();
	let last: Id<Account> = from(page[49]["id"].clone());
	screen.fill(|cache| {
		cache.set_query_data(
			&client::operator_accounts(),
			(routes(), AccountSearch::default()),
			from(Value::Array(page)),
		);
	});
	assert!(!screen.has_button("Back to the first page"));

	screen.tap(NativeKind::Button, "Show more");
	screen.fill(|cache| {
		cache.set_query_data(
			&client::operator_accounts(),
			(
				routes(),
				AccountSearch {
					q: String::new(),
					before: Some(last),
				},
			),
			from(json!([summary(BOB, "bob@example.com", false, false)])),
		);
	});

	assert!(screen.has_text("bob@example.com"));
	assert!(!screen.has_button("Show more"));

	screen.tap(NativeKind::Button, "Back to the first page");

	assert!(screen.has_text("user0@example.com"));
}

#[test]
fn the_account_page_shows_it_whole() {
	let screen = Screen::open(|| User::new(ada()).on_organization(|_| {}));

	assert_snapshot!(screen.tester.semantics());
}

#[test]
fn disabling_asks_why_and_for_how_long() {
	let mut screen = Screen::open(|| User::new(ada()));
	screen.tap(NativeKind::Button, "Disable");

	assert!(screen.has_text(
		"Ends every session it has, and it can't sign in until you enable it or the time you \
		 choose runs out. Its owner is told it's disabled, but not why."
	));
	assert_eq!(
		screen.button("Disable").props.enabled,
		Some(false),
		"not without a reason"
	);
	assert!(
		!screen.has_button("Delete account"),
		"one question at a time"
	);

	screen.type_in("Why, for other operators", "Chargeback");
	screen.tap(NativeKind::Pressable, "A week");

	let week = screen
		.tester
		.find(&Finder::role(NativeKind::Pressable, "A week"))
		.expect("the choice");
	assert_eq!(
		week.props.aria().pressed,
		Some(leptoskit_native::Tristate::True)
	);
	assert_eq!(screen.button("Disable").props.enabled, Some(true));

	screen.tap(NativeKind::Button, "Disable");

	assert!(screen.has_button("Working…"), "the change is on its way");

	screen.tap(NativeKind::Button, "Cancel");

	assert!(screen.has_button("Delete account"));
}

#[test]
fn deleting_waits_for_the_address() {
	let mut screen = Screen::open(|| User::new(ada()));
	screen.tap(NativeKind::Button, "Delete account");
	let prompt = "Type ada@example.com to delete the account and everything the app keeps with \
	              it, for good.";

	screen.type_in(prompt, "ada@example");
	assert_eq!(screen.button("Delete account").props.enabled, Some(false));

	screen.type_in(prompt, " ADA@example.com ");
	assert_eq!(screen.button("Delete account").props.enabled, Some(true));
}

#[test]
fn a_disabled_account_offers_enable_and_says_why() {
	let mut disabled = overview();
	disabled["disabled"] = json!({
		"at": "2026-12-04T09:00:00Z",
		"reason": "Chargeback.",
		"until": "2026-12-11T09:00:00Z",
	});
	disabled["locked_until"] = json!("2026-12-04T09:15:00Z");
	let screen = Screen::with(disabled, || User::new(ada()));

	assert!(screen.has_text(
		"Disabled 4 December 2026: Chargeback. It may sign in again 11 December 2026, 09:00 UTC."
	));
	assert!(
		screen.has_text("Too many failed attempts locked it until 4 December 2026, 09:15 UTC.")
	);
	assert!(screen.has_button("Enable"));
	assert!(screen.has_button("Unlock"));
	assert!(!screen.has_button("Disable"));
	assert!(
		!screen.has_button("Sign in as them"),
		"no one signs in to a disabled account"
	);
}

#[test]
fn an_operators_account_only_shows() {
	let mut operator = overview();
	operator["operator"] = json!(true);
	let screen = Screen::with(operator, || User::new(ada()));

	assert!(
		screen
			.has_text("It's an operator's account: operators can't change each other's accounts.")
	);

	for button in [
		"Disable",
		"Sign out everywhere",
		"Reset two-step verification",
		"Sign in as them",
		"Delete account",
	] {
		assert!(!screen.has_button(button), "{button}");
	}
}

#[test]
fn activity_says_who_did_it_and_pages_back() {
	let mut overview = overview();
	let entries: Vec<Value> = (0..50)
		.map(|index| {
			json!({
				"id": format!("00000000-0000-4000-8000-{:012x}", 0x200 + index),
				"kind": "signed_in",
				"at": "2026-12-01T09:00:00Z",
			})
		})
		.collect();
	let last = entries[49]["id"].clone();
	overview["activity"] = Value::Array(entries);
	let mut screen = Screen::with(overview, || User::new(ada()));
	screen.tap(NativeKind::Button, "Show older activity");
	screen.fill(|cache| {
		cache.set_query_data(
			&client::operator_activity(),
			ActivityPage {
				routes: routes(),
				account: ada(),
				before: Some(from(last)),
			},
			from(json!([
				{
					"id": "00000000-0000-4000-8000-0000000000e3",
					"kind": "enabled",
					"by_operator": true,
					"actor_name": "LeptosKit Cloud: Ana Lima",
					"at": "2026-11-30T10:00:00Z",
				},
				{
					"id": "00000000-0000-4000-8000-0000000000e2",
					"kind": "disabled",
					"by_operator": true,
					"detail": "Chargeback",
					"at": "2026-11-30T09:00:00Z",
				},
			])),
		);
	});

	assert!(screen.has_text("30 November 2026, 10:00 UTC · By LeptosKit Cloud: Ana Lima"));
	assert!(screen.has_text("30 November 2026, 09:00 UTC · By support"));

	screen.tap(NativeKind::Button, "Back to the newest");

	assert!(!screen.has_text("30 November 2026, 09:00 UTC · By support"));
}

#[test]
fn another_account_starts_over() {
	let shown = Arc::new(Mutex::new(ada()));
	let mut screen = Screen::open({
		let shown = shown.clone();
		move || User::new(*shown.lock().unwrap())
	});
	screen.tap(NativeKind::Button, "Disable");
	screen.type_in("Why, for other operators", "Chargeback");

	*shown.lock().unwrap() = from(json!(BOB));
	screen.tester.pump();

	assert!(!screen.has_text("Chargeback"));
	assert!(screen.has_text("Loading…"));
}
