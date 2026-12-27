//! The operator screens drawn headless from a filled query cache, with no
//! server: what a screen reader hears, and what each button asks before it
//! acts.

use std::sync::Arc;
use std::sync::Mutex;

use insta::assert_snapshot;
use leptoskit_auth::Account;
use leptoskit_auth::AccountSearch;
use leptoskit_auth::OrganizationSearch;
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

use super::AskWhy;
use super::Organization;
use super::Organizations;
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

fn acme() -> Id<leptoskit_auth::Organization> {
	from(json!(ACME))
}

/// Acme, whole, as an operator sees it: Grace owns it, Ada is an admin,
/// and the operator is a member.
fn acme_overview() -> Value {
	json!({
		"id": ACME,
		"slug": "acme",
		"name": "Acme Corp",
		"image_url": null,
		"created_at": "2026-11-18T09:00:00Z",
		"members": [
			{
				"account_id": "00000000-0000-4000-8000-000000000003",
				"email": "grace@example.com",
				"role": "owner",
				"joined_at": "2026-11-18T09:00:00Z",
				"you": false,
			},
			{
				"account_id": ADA,
				"email": "ada@example.com",
				"role": "admin",
				"joined_at": "2026-11-20T09:00:00Z",
				"you": false,
			},
			{
				"account_id": "00000000-0000-4000-8000-000000000009",
				"email": "support@example.com",
				"role": "member",
				"joined_at": "2026-11-21T09:00:00Z",
				"you": true,
			},
		],
		"invitations": [{
			"id": "00000000-0000-4000-8000-0000000000e1",
			"email": "linus@example.com",
			"role": "member",
			"expires_at": "2026-12-11T09:00:00Z",
			"invited_by": "ada@example.com",
			"created_at": "2026-12-04T09:00:00Z",
		}],
		"domains": [{
			"id": "00000000-0000-4000-8000-0000000000f1",
			"domain": "acme.com",
			"enrollment": "automatic_invitation",
			"affiliated_at": "2026-12-01T09:00:00Z",
			"owned_at": "2026-12-02T09:00:00Z",
			"owned_elsewhere": false,
			"record": {
				"name": "_huddle-challenge.acme.com",
				"value": "huddle-domain-verification=0123456789abcdef",
			},
			"created_at": "2026-12-01T09:00:00Z",
		}],
		"policy": { "require_sso": true, "require_second_step": false, "session_hours": 24 },
		"sso": {
			"id": "00000000-0000-4000-8000-0000000000b1",
			"name": "Okta",
			"issuer": "https://acme.okta.com",
			"client_id": "0oa1b2c3d4",
			"has_secret": true,
			"enabled": true,
			"trust_idp_mfa": false,
			"last_test": {
				"tested_at": "2026-12-04T10:00:00Z",
				"error": null,
				"email": "grace@acme.com",
				"domain_verified": true,
			},
			"created_at": "2026-12-04T09:00:00Z",
			"updated_at": "2026-12-04T09:00:00Z",
		},
		"directory": {
			"id": "00000000-0000-4000-8000-0000000000f1",
			"token_hint": "Qx7w",
			"token_created_at": "2026-12-04T09:00:00Z",
			"last_used_at": "2026-12-05T08:31:00Z",
			"users": 12,
			"active_users": 11,
			"created_at": "2026-12-04T09:00:00Z",
		},
		"setup_link": null,
		"offers": { "domains": true, "sso": true, "directory": false },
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
			cache.set_query_data(
				&client::operator_organizations(),
				(routes(), OrganizationSearch::default()),
				from(json!([
					{
						"id": ACME,
						"slug": "acme",
						"name": "Acme Corp",
						"image_url": null,
						"members": 3,
						"created_at": "2026-11-18T09:00:00Z",
					},
					{
						"id": "00000000-0000-4000-8000-0000000000c2",
						"slug": "globex",
						"name": "Globex",
						"image_url": null,
						"members": 1,
						"created_at": "2026-11-17T09:00:00Z",
					},
				])),
			);
			cache.set_query_data(
				&client::operator_organization(),
				(routes(), acme()),
				from(acme_overview()),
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

	/// Whether the button `name` can't act now: disabled, for want of
	/// something, or busy, while a change runs. A busy one stays pressable,
	/// so focus never lands on a control that then goes away.
	fn waits(&self, name: &str) -> bool {
		let props = self
			.tester
			.find(&Finder::role(NativeKind::Button, name))
			.unwrap_or_else(|error| panic!("{name}: {error}"))
			.props;
		props.enabled == Some(false) || props.aria().busy == Some(true)
	}

	/// Whether the page says `words`, whichever of their spaces hold them
	/// together.
	fn says(&self, words: &str) -> bool {
		self.tester
			.semantics()
			.replace("\\u{a0}", " ")
			.contains(&format!(" \"{words}\""))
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
	assert!(screen.waits("Disable"), "not without a reason");
	assert!(
		!screen.has_button("Delete account"),
		"one question at a time"
	);

	screen.tap(NativeKind::Button, "Cancel");

	assert!(screen.has_button("Delete account"));

	screen.tap(NativeKind::Button, "Disable");
	screen.type_in("Why, for other operators", "Chargeback");
	screen.tap(NativeKind::Pressable, "A week");

	let week = screen
		.tester
		.find(&Finder::role(NativeKind::Pressable, "A week"))
		.expect("the choice");
	assert_eq!(
		week.props.aria().checked,
		Some(leptoskit_native::Tristate::True)
	);
	assert_eq!(screen.button("Disable").props.enabled, Some(true));

	screen.tap(NativeKind::Button, "Disable");

	assert!(screen.has_button("Working…"), "the change is on its way");

	screen.tap(NativeKind::Button, "Cancel");

	assert!(
		screen.has_button("Working…"),
		"the question stays until it's answered"
	);
}

#[test]
fn signing_in_as_them_asks_why_where_the_routes_keep_it() {
	let reason = "Why are you signing in as them?";
	let mut screen = Screen::open(|| User::new(ada()));
	screen.tap(NativeKind::Button, "Sign in as them");
	assert!(
		!screen.has(&Finder::label(reason)),
		"an app's own routes take no reason"
	);
	assert_eq!(screen.button("Sign in as them").props.enabled, Some(true));

	let mut screen = Screen::open(|| User::new(ada()).ask_why(AskWhy::Required));
	screen.tap(NativeKind::Button, "Sign in as them");
	assert!(screen.has_text("Their activity and the audit log keep what you write."));
	assert_eq!(
		screen.button("Sign in as them").props.enabled,
		Some(false),
		"not without a reason"
	);
	screen.type_in(reason, "   ");
	assert_eq!(screen.button("Sign in as them").props.enabled, Some(false));
	screen.type_in(reason, "Ticket 4512: checkout fails for them");
	assert_eq!(screen.button("Sign in as them").props.enabled, Some(true));

	screen.tap(NativeKind::Button, "Sign in as them");
	assert!(screen.has_button("Working…"), "the request is on its way");

	let mut screen = Screen::open(|| User::new(ada()).ask_why(AskWhy::Optional));
	screen.tap(NativeKind::Button, "Sign in as them");
	assert!(screen.has_text("Optional. Their activity and the audit log keep what you write."));
	assert_eq!(screen.button("Sign in as them").props.enabled, Some(true));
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

	assert!(screen.says("30 November 2026, 10:00 UTC, by LeptosKit Cloud: Ana Lima"));
	assert!(screen.says("30 November 2026, 09:00 UTC, by support"));

	screen.tap(NativeKind::Button, "Back to the newest");

	assert!(!screen.says("30 November 2026, 09:00 UTC, by support"));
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

#[test]
fn the_organizations_list_shows_each_with_its_people() {
	let opened = Arc::new(Mutex::new(Vec::new()));
	let mut screen = Screen::open({
		let opened = opened.clone();
		move || {
			let opened = opened.clone();
			Organizations::new()
				.on_open(move |organization| opened.lock().unwrap().push(organization))
		}
	});

	assert_snapshot!(screen.tester.semantics());

	screen.tap(NativeKind::Button, "Open Acme Corp");

	assert_eq!(*opened.lock().unwrap(), vec![acme()]);
}

#[test]
fn the_organization_page_shows_it_whole() {
	let screen = Screen::open(|| Organization::new(acme()).on_account(|_| {}));

	assert_snapshot!(screen.tester.semantics());
}

#[test]
fn making_a_member_an_owner_asks_first() {
	let mut screen = Screen::open(|| Organization::new(acme()));
	screen.tap(NativeKind::Button, "Make ada@example.com an owner");

	assert!(screen.has_text(
		"ada@example.com becomes an owner of Acme Corp, who may change anything in it, delete it \
		 included."
	));
	assert!(
		!screen.has_button("Remove grace@example.com"),
		"one question at a time"
	);

	screen.tap(NativeKind::Button, "Make owner");

	assert!(screen.has_button("Working…"), "the change is on its way");
}

#[test]
fn the_operators_own_membership_and_owners_only_show_what_fits() {
	let screen = Screen::open(|| Organization::new(acme()));

	assert!(!screen.has_button("Remove support@example.com"));
	assert!(!screen.has_button("Make support@example.com an owner"));
	assert!(
		!screen.has_button("Make grace@example.com an owner"),
		"she is one"
	);
	assert!(screen.has_button("Remove grace@example.com"));
}

#[test]
fn deleting_an_organization_waits_for_its_slug() {
	let mut screen = Screen::open(|| Organization::new(acme()));
	screen.tap(NativeKind::Button, "Delete organization");
	let prompt = "Type acme to delete the organization with its memberships, invitations, \
	              domains and connections, for good. Its people keep their accounts.";

	screen.type_in(prompt, "acm");
	assert_eq!(
		screen.button("Delete organization").props.enabled,
		Some(false)
	);

	screen.type_in(prompt, "ACME");
	assert_eq!(
		screen.button("Delete organization").props.enabled,
		Some(true)
	);
}

#[test]
fn a_setup_link_offers_what_the_app_has() {
	let mut screen = Screen::open(|| Organization::new(acme()));

	assert!(screen.has(&Finder::role(NativeKind::Pressable, "Domains")));
	assert!(screen.has(&Finder::role(NativeKind::Pressable, "Single sign-on")));
	assert!(!screen.has(&Finder::role(NativeKind::Pressable, "Directory sync")));

	screen.tap(NativeKind::Pressable, "Domains");
	screen.tap(NativeKind::Pressable, "Single sign-on");

	assert_eq!(screen.button("Make a link").props.enabled, Some(false));

	screen.tap(NativeKind::Pressable, "Single sign-on");
	screen.tap(NativeKind::Button, "Make a link");

	assert!(screen.has_button("Working…"));
}

#[test]
fn a_working_setup_link_can_be_ended() {
	let mut screen = Screen::open(|| Organization::new(acme()));
	let mut overview = acme_overview();
	overview["setup_link"] = json!({
		"id": "00000000-0000-4000-8000-0000000000a9",
		"token_hint": "Kp2x",
		"email": "it@contractor.example",
		"parts": { "domains": false, "sso": true, "directory": false },
		"claimed_by": null,
		"claimed_at": null,
		"expires_at": "2026-12-12T09:00:00Z",
		"created_by": null,
		"created_at": "2026-12-05T09:00:00Z",
	});
	screen.fill(|cache| {
		cache.set_query_data(
			&client::operator_organization(),
			(routes(), acme()),
			from(overview),
		);
	});

	assert!(!screen.has_button("Make a link"));

	screen.tap(NativeKind::Button, "End the setup link");

	assert!(screen.waits("End the setup link"), "ending");
}
