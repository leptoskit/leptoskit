//! The user button drawn headless from a filled query cache, with no
//! server: what a screen reader hears with the menu closed and open, and
//! what each entry does.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use insta::assert_snapshot;
use leptos::prelude::Owner;
use leptos::prelude::untrack;
use leptoskit_auth::client;
use leptoskit_native::IntoView;
use leptoskit_native::NativeKind;
use leptoskit_query::QueryClient;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;
use serde_json::Value;
use serde_json::json;

use super::UserButton;
use super::initials;
use crate::Appearance;
use crate::screens;

/// An executor that drops what it's given: fetches and sign-outs never
/// run, so the button draws from the cache the test filled.
struct Still;

impl any_spawner::CustomExecutor for Still {
	fn spawn(&self, _task: any_spawner::PinnedFuture<()>) {}

	fn spawn_local(&self, _task: any_spawner::PinnedLocalFuture<()>) {}

	fn poll_local(&self) {}
}

fn from<T: serde::de::DeserializeOwned>(value: Value) -> T {
	serde_json::from_value(value).expect("a valid fixture")
}

struct Screen {
	tester: WidgetTester,
}

impl Screen {
	fn open(signed_in: bool, draw: impl Fn() -> UserButton + 'static) -> Self {
		let _ = any_spawner::Executor::init_local_custom_executor(Still);
		let owner = Owner::new();
		owner.with(|| {
			let cache = QueryClient::new();
			cache.provide();
			cache.set_query_data(
				&client::session(),
				(),
				signed_in.then(|| {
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
			cache.set_query_data(
				&client::emails(),
				(),
				from(json!([
					{
						"id": "00000000-0000-4000-8000-0000000000a2",
						"email": "ada@work.example",
						"primary": false,
						"verified_at": "2026-11-18T09:00:00Z",
						"created_at": "2026-11-18T09:00:00Z",
					},
					{
						"id": "00000000-0000-4000-8000-0000000000a1",
						"email": "ada@example.com",
						"primary": true,
						"verified_at": "2026-11-18T09:00:00Z",
						"created_at": "2026-11-18T09:00:00Z",
					},
				])),
			);
			screens::provide(Appearance::default());
		});
		let tester = WidgetTester::new(
			// The tester draws again on `pump`, so drawing tracks nothing.
			move || owner.with(|| untrack(|| draw().into_view())),
			480.0,
			900.0,
		)
		.expect("the button draws");

		Self { tester }
	}

	fn tap(&mut self, kind: NativeKind, name: &str) {
		self.tester
			.tap(&Finder::role(kind, name))
			.unwrap_or_else(|error| panic!("tapping {name}: {error}"));
	}

	fn has(&self, finder: &Finder) -> bool {
		!self.tester.find_all(finder).is_empty()
	}

	fn open_menu(&mut self) {
		self.tap(NativeKind::Pressable, "Account menu");
	}
}

fn ada() -> UserButton {
	UserButton::new().name("Ada Lovelace")
}

#[test]
fn nothing_shows_while_signed_out() {
	let screen = Screen::open(false, ada);

	assert!(!screen.has(&Finder::role(NativeKind::Pressable, "Account menu")));
	assert_eq!(screen.tester.semantics().trim(), "");
}

#[test]
fn the_button_shows_initials_and_opens_the_menu() {
	let mut screen = Screen::open(true, ada);
	let button = screen
		.tester
		.find(&Finder::role(NativeKind::Pressable, "Account menu"))
		.expect("the button");
	assert_eq!(button.props.aria().expanded, Some(false));
	assert!(screen.has(&Finder::text("AL")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Manage account")));

	screen.open_menu();

	assert_snapshot!(screen.tester.semantics());
}

#[test]
fn without_a_name_the_menu_shows_the_address_alone() {
	let mut screen = Screen::open(true, UserButton::new);
	assert!(screen.has(&Finder::text("A")));

	screen.open_menu();

	assert!(screen.has(&Finder::text("ada@example.com")));
	assert!(!screen.has(&Finder::text("ada@work.example")));
}

#[test]
fn the_name_can_show_beside_the_picture() {
	let screen = Screen::open(true, || {
		ada().show_name(true).picture("https://example.com/ada.png")
	});
	let button = screen
		.tester
		.find(&Finder::role(NativeKind::Pressable, "Account menu"))
		.expect("the button");

	assert!(
		!screen.has(&Finder::text("AL")),
		"the picture shows instead"
	);
	assert_eq!(
		button.props.aria().description.as_deref(),
		Some("Ada Lovelace")
	);
}

#[test]
fn manage_account_opens_the_account_page_in_a_dialog() {
	let mut screen = Screen::open(true, ada);
	screen.open_menu();
	screen.tap(NativeKind::Button, "Manage account");

	assert!(
		!screen.has(&Finder::role(NativeKind::Button, "Manage account")),
		"the menu closes"
	);
	assert!(screen.has(&Finder::role(NativeKind::Button, "Close")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Security")));

	screen.tap(NativeKind::Button, "Close");

	assert!(!screen.has(&Finder::role(NativeKind::Button, "Close")));
}

#[test]
fn the_apps_own_account_route_replaces_the_dialog() {
	let pressed = Arc::new(AtomicUsize::new(0));
	let counted = Arc::clone(&pressed);
	let mut screen = Screen::open(true, move || {
		let counted = Arc::clone(&counted);
		ada().manage_account(move || {
			counted.fetch_add(1, Ordering::SeqCst);
		})
	});
	screen.open_menu();
	screen.tap(NativeKind::Button, "Manage account");

	assert_eq!(pressed.load(Ordering::SeqCst), 1);
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Close")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Manage account")));
}

#[test]
fn the_apps_entries_come_after_manage_account() {
	let pressed = Arc::new(AtomicUsize::new(0));
	let counted = Arc::clone(&pressed);
	let mut screen = Screen::open(true, move || {
		let counted = Arc::clone(&counted);
		ada()
			.item("Billing", move || {
				counted.fetch_add(1, Ordering::SeqCst);
			})
			.link("Help", "https://example.com/help")
	});
	screen.open_menu();
	let outline = screen.tester.semantics();
	let at = |name: &str| {
		outline
			.find(name)
			.unwrap_or_else(|| panic!("{name} in {outline}"))
	};
	assert!(at("Manage account") < at("Billing"));
	assert!(at("Billing") < at("Help"));
	assert!(at("Help") < at("Sign out"));

	screen.tap(NativeKind::Button, "Billing");

	assert_eq!(pressed.load(Ordering::SeqCst), 1);
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Billing")));
}

#[test]
fn signing_out_waits_while_it_runs() {
	let mut screen = Screen::open(true, ada);
	screen.open_menu();
	screen.tap(NativeKind::Button, "Sign out");

	let button = screen
		.tester
		.find(&Finder::role(NativeKind::Button, "Signing out…"))
		.expect("signing out");
	assert_eq!(button.props.enabled, Some(false));
}

#[test]
fn initials_come_from_the_first_and_last_names() {
	assert_eq!(initials(Some("Ada Lovelace"), None), "AL");
	assert_eq!(initials(Some("Ada King Lovelace"), None), "AL");
	assert_eq!(initials(Some("ada"), None), "A");
	assert_eq!(initials(Some("  "), Some("bob@example.com")), "B");
	assert_eq!(initials(None, Some("élodie@example.com")), "É");
	assert_eq!(initials(Some("ǆemal"), None), "Ǆ");
	assert_eq!(initials(None, None), "");
}
