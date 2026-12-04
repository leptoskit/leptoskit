//! The organization switcher drawn headless from a filled query cache,
//! with no server: what a screen reader hears with the menu closed and
//! open, and what each entry does.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use insta::assert_snapshot;
use leptoskit_auth::client;
use leptoskit_native::IntoView;
use leptoskit_native::NativeKind;
use leptoskit_query::QueryClient;
use leptoskit_reactive::Owner;
use leptoskit_reactive::untrack;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;
use serde_json::Value;
use serde_json::json;

use super::OrganizationSwitcher;
use crate::Appearance;
use crate::screens;

/// An executor that drops what it's given: fetches and changes never run,
/// so the switcher draws from the cache the test filled, and a change it
/// starts stays pending.
struct Still;

impl leptoskit_reactive::CustomExecutor for Still {
	fn spawn(&self, _task: leptoskit_reactive::PinnedFuture<()>) {}

	fn spawn_local(&self, _task: leptoskit_reactive::PinnedLocalFuture<()>) {}
}

fn from<T: serde::de::DeserializeOwned>(value: Value) -> T {
	serde_json::from_value(value).expect("a valid fixture")
}

const ACME: &str = "00000000-0000-4000-8000-0000000000c1";
const GLOBEX: &str = "00000000-0000-4000-8000-0000000000c2";

fn organization(id: &str, slug: &str, name: &str, role: &str) -> Value {
	json!({
		"id": id,
		"slug": slug,
		"name": name,
		"image_url": null,
		"role": role,
		"permissions": ["members:read"],
		"members": 3,
		"created_at": "2026-11-18T09:00:00Z",
	})
}

/// Who is signed in, and where they work.
#[derive(Clone, Copy)]
enum Session {
	SignedOut,
	Personal,
	InAcme,
}

struct Screen {
	tester: WidgetTester,
}

impl Screen {
	fn open(session: Session, draw: impl Fn() -> OrganizationSwitcher + 'static) -> Self {
		leptoskit_reactive::Executor::init_custom_executor(Still);
		let owner = Owner::new();
		owner.with(|| {
			let cache = QueryClient::new();
			cache.provide();
			cache.set_query_data(
				&client::session(),
				(),
				(!matches!(session, Session::SignedOut)).then(|| {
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
				&client::active_organization(),
				(),
				matches!(session, Session::InAcme).then(|| {
					from(json!({
						"id": ACME,
						"slug": "acme",
						"name": "Acme Corp",
						"image_url": null,
						"role": "admin",
						"permissions": ["members:manage", "members:read", "organization:update"],
					}))
				}),
			);
			cache.set_query_data(
				&client::organizations(),
				(),
				from(json!([
					organization(ACME, "acme", "Acme Corp", "admin"),
					organization(GLOBEX, "globex", "Globex", "member"),
				])),
			);
			cache.set_query_data(
				&client::my_invitations(),
				(),
				from(json!([{
					"id": "00000000-0000-4000-8000-0000000000d1",
					"organization_id": "00000000-0000-4000-8000-0000000000c3",
					"organization": "Initech",
					"image_url": null,
					"email": "ada@example.com",
					"role": "admin",
					"invited_by": "bill@initech.example",
					"expires_at": "2026-12-11T09:00:00Z",
				}])),
			);
			screens::provide(Appearance::default());
		});
		let tester = WidgetTester::new(
			// The tester draws again on `pump`, so drawing tracks nothing.
			move || owner.with(|| untrack(|| draw().into_view())),
			480.0,
			900.0,
		)
		.expect("the switcher draws");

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

	fn button(&self, name: &str) -> leptoskit_testing::Widget {
		self.tester
			.find(&Finder::role(NativeKind::Button, name))
			.unwrap_or_else(|error| panic!("{name}: {error}"))
	}

	fn open_menu(&mut self) {
		self.tap(NativeKind::Pressable, "Organization menu");
	}
}

#[test]
fn nothing_shows_while_signed_out() {
	let screen = Screen::open(Session::SignedOut, OrganizationSwitcher::new);

	assert!(!screen.has(&Finder::role(NativeKind::Pressable, "Organization menu")));
	assert_eq!(screen.tester.semantics().trim(), "");
}

#[test]
fn the_button_shows_the_organization_and_opens_the_menu() {
	let mut screen = Screen::open(Session::InAcme, OrganizationSwitcher::new);
	let button = screen
		.tester
		.find(&Finder::role(NativeKind::Pressable, "Organization menu"))
		.expect("the button");
	assert_eq!(button.props.aria().expanded, Some(false));
	assert_eq!(
		button.props.aria().description.as_deref(),
		Some("Acme Corp")
	);
	assert!(screen.has(&Finder::text("AC")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Globex")));

	screen.open_menu();

	assert_snapshot!(screen.tester.semantics());
}

#[test]
fn the_personal_account_is_where_a_session_starts() {
	let mut screen = Screen::open(Session::Personal, OrganizationSwitcher::new);
	let button = screen
		.tester
		.find(&Finder::role(NativeKind::Pressable, "Organization menu"))
		.expect("the button");
	assert_eq!(
		button.props.aria().description.as_deref(),
		Some("Personal account")
	);

	screen.open_menu();

	assert!(screen.has(&Finder::role(NativeKind::Button, "Acme Corp")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Globex")));
	assert!(
		!screen.has(&Finder::role(NativeKind::Button, "Personal account")),
		"the session already works there"
	);
	assert!(
		!screen.has(&Finder::role(NativeKind::Button, "Manage organization")),
		"nothing to manage"
	);
}

#[test]
fn without_a_personal_account_the_button_asks_for_an_organization() {
	let mut screen = Screen::open(Session::Personal, || {
		OrganizationSwitcher::new()
			.personal_account(false)
			.create_organization(false)
	});
	let button = screen
		.tester
		.find(&Finder::role(NativeKind::Pressable, "Organization menu"))
		.expect("the button");
	assert_eq!(
		button.props.aria().description.as_deref(),
		Some("Choose an organization")
	);

	screen.open_menu();

	assert!(!screen.has(&Finder::role(NativeKind::Button, "Personal account")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Create organization")));
}

#[test]
fn choosing_an_organization_waits_while_it_runs() {
	let mut screen = Screen::open(Session::InAcme, OrganizationSwitcher::new);
	screen.open_menu();
	assert_eq!(screen.button("Globex").props.enabled, Some(true));

	screen.tap(NativeKind::Button, "Globex");

	assert_eq!(screen.button("Globex").props.enabled, Some(false));
	assert_eq!(screen.button("Personal account").props.enabled, Some(false));
	assert_eq!(screen.button("Join").props.enabled, Some(false));
}

#[test]
fn manage_organization_runs_the_apps_own_route() {
	let pressed = Arc::new(AtomicUsize::new(0));
	let counted = Arc::clone(&pressed);
	let mut screen = Screen::open(Session::InAcme, move || {
		let counted = Arc::clone(&counted);
		OrganizationSwitcher::new().manage_organization(move || {
			counted.fetch_add(1, Ordering::SeqCst);
		})
	});
	screen.open_menu();
	let outline = screen.tester.semantics();
	let at = |name: &str| {
		outline
			.find(name)
			.unwrap_or_else(|| panic!("{name} in {outline}"))
	};
	assert!(at("Manage organization") < at("Globex"));
	assert!(at("Globex") < at("Personal account"));
	assert!(at("Personal account") < at("Initech"));
	assert!(at("Initech") < at("Create organization"));

	screen.tap(NativeKind::Button, "Manage organization");

	assert_eq!(pressed.load(Ordering::SeqCst), 1);
	assert!(
		!screen.has(&Finder::role(NativeKind::Button, "Globex")),
		"the menu closes"
	);
}

#[test]
fn create_organization_asks_for_a_name_in_a_dialog() {
	let mut screen = Screen::open(Session::Personal, OrganizationSwitcher::new);
	screen.open_menu();
	screen.tap(NativeKind::Button, "Create organization");

	assert!(
		!screen.has(&Finder::role(NativeKind::Button, "Globex")),
		"the menu closes"
	);
	assert_eq!(screen.button("Create").props.enabled, Some(false));

	screen
		.tester
		.enter_text(&Finder::label("Name"), "Hooli")
		.expect("the name");

	assert_eq!(screen.button("Create").props.enabled, Some(true));

	screen.tap(NativeKind::Button, "Cancel");

	assert!(!screen.has(&Finder::role(NativeKind::Button, "Create")));

	screen.open_menu();
	screen.tap(NativeKind::Button, "Create organization");

	assert_eq!(
		screen.button("Create").props.enabled,
		Some(false),
		"nothing typed is kept"
	);
}

#[test]
fn creating_an_organization_waits_while_it_runs() {
	let mut screen = Screen::open(Session::Personal, OrganizationSwitcher::new);
	screen.open_menu();
	screen.tap(NativeKind::Button, "Create organization");
	screen
		.tester
		.enter_text(&Finder::label("Name"), "Hooli")
		.expect("the name");
	screen.tap(NativeKind::Button, "Create");

	assert_eq!(screen.button("Working…").props.enabled, Some(false));
	assert_eq!(screen.button("Cancel").props.enabled, Some(false));
}
