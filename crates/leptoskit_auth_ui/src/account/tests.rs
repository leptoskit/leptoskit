//! The account page drawn headless from a filled query cache, with no
//! server: what a screen reader hears on each page, and how the changes
//! that need proof or a typed phrase behave.
//!
//! The "Confirm it's you" dialog stays in the tree while closed, as a
//! `Modal` should, so the headless outline lists it; the backends hide it.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::task::Context;
use std::task::Waker;

use insta::assert_snapshot;
use leptoskit_auth::ActivityQuery;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::ProviderOutcome;
use leptoskit_auth::client;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_native::components::Text;
use leptoskit_query::QueryClient;
use leptoskit_reactive::Owner;
use leptoskit_reactive::Set;
use leptoskit_reactive::untrack;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;
use serde_json::Value;
use serde_json::json;

use super::Account;
use super::AccountState;
use crate::Appearance;
use crate::English;
use crate::Messages;
use crate::screens;

thread_local! {
	static CAPTURED: RefCell<Option<Vec<leptoskit_reactive::PinnedLocalFuture<()>>>> =
		const { RefCell::new(None) };
}

/// Captures tasks spawned on this thread so a test can hold a mutation pending
/// and then poll it to completion.
struct CaptureTasks;

impl CaptureTasks {
	fn start() -> Self {
		CAPTURED.with(|cell| *cell.borrow_mut() = Some(Vec::new()));
		Self
	}

	fn poll() {
		let waker = Waker::noop();
		let mut cx = Context::from_waker(waker);

		loop {
			let tasks = CAPTURED.with(|cell| {
				cell.borrow_mut()
					.as_mut()
					.map(std::mem::take)
					.unwrap_or_default()
			});

			if tasks.is_empty() {
				break;
			}

			let mut pending = Vec::new();

			for mut task in tasks {
				if task.as_mut().poll(&mut cx).is_pending() {
					pending.push(task);
				}
			}

			if !pending.is_empty() {
				CAPTURED.with(|cell| {
					if let Some(slot) = cell.borrow_mut().as_mut() {
						slot.extend(pending);
					}
				});
				break;
			}
		}
	}
}

impl Drop for CaptureTasks {
	fn drop(&mut self) {
		CAPTURED.with(|cell| *cell.borrow_mut() = None);
	}
}

/// An executor that drops what it's given: fetches never run, so the page
/// draws from the cache the test filled. Tests that opt in via [`CaptureTasks`]
/// hold spawned tasks and poll them explicitly.
struct Still;

impl leptoskit_reactive::CustomExecutor for Still {
	fn spawn(&self, task: leptoskit_reactive::PinnedFuture<()>) {
		CAPTURED.with(|cell| {
			if let Some(tasks) = cell.borrow_mut().as_mut() {
				tasks.push(task);
			}
		});
	}

	fn spawn_local(&self, task: leptoskit_reactive::PinnedLocalFuture<()>) {
		CAPTURED.with(|cell| {
			if let Some(tasks) = cell.borrow_mut().as_mut() {
				tasks.push(task);
			}
		});
	}
}

fn from<T: serde::de::DeserializeOwned>(value: Value) -> T {
	serde_json::from_value(value).expect("a valid fixture")
}

fn session() -> Value {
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

/// What the cache holds before the page is drawn.
#[allow(
	clippy::struct_excessive_bools,
	reason = "each is one fact about the account"
)]
struct World {
	signed_in: bool,
	passkeys: u32,
	totp: bool,
	/// Whether the person made the authenticator app their default.
	default_totp: bool,
	/// Whether the server takes passwords.
	passwords: bool,
	/// Whether the person has one.
	password: bool,
	/// Whether the server takes wallets.
	wallets: bool,
	/// The wallet apps the device offers.
	wallet_apps: Value,
	/// Another account of the person's, found by connecting.
	merge: Value,
	activity: Value,
}

impl Default for World {
	fn default() -> Self {
		Self {
			signed_in: true,
			passkeys: 1,
			totp: true,
			default_totp: false,
			passwords: true,
			password: false,
			wallets: true,
			wallet_apps: json!([{ "name": "Phantom", "icon": "data:,", "sign_in": true }]),
			merge: Value::Null,
			activity: json!([
				{
					"id": "00000000-0000-4000-8000-0000000000e2",
					"kind": "passkey_added",
					"detail": "1Password",
					"at": "2026-12-03T17:05:00Z",
					"browser": "Chrome",
					"browser_version": "131.0.6778.86",
					"os": "macOS",
					"ip_address": "203.0.113.9",
					"place": { "city": "Lagos", "country": "NG" },
				},
				{
					"id": "00000000-0000-4000-8000-0000000000e1",
					"kind": "signed_in",
					"detail": null,
					"at": "2026-11-18T09:00:00Z",
					"browser": null,
					"browser_version": null,
					"os": null,
					"ip_address": null,
					"place": null,
				},
			]),
		}
	}
}

impl World {
	/// The factor the second step starts with, as the server says.
	fn default_factor(&self) -> Value {
		if self.totp && (self.default_totp || self.passkeys == 0) {
			json!("totp")
		} else if self.passkeys > 0 {
			json!("passkey")
		} else {
			Value::Null
		}
	}

	fn fill(&self, cache: &QueryClient) {
		cache.set_query_data(
			&client::session(),
			(),
			self.signed_in.then(|| from(session())),
		);
		cache.set_query_data(
			&client::mfa(),
			(),
			from(json!({
				"totp": self.totp,
				"recovery_codes": if self.totp { 10 } else { 0 },
				"passkeys": self.passkeys,
				"required": false,
				"password": self.password,
				"default_factor": self.default_factor(),
			})),
		);
		cache.set_query_data(
			&client::password_settings(),
			(),
			from(json!({ "enabled": self.passwords, "min_length": 8, "max_length": 64 })),
		);
		let passkeys: Vec<Value> = (0..self.passkeys)
			.map(|index| {
				json!({
					"id": format!("00000000-0000-4000-8000-0000000000b{index}"),
					"name": if index == 0 { "1Password".to_owned() } else { format!("Passkey {index}") },
					"backed_up": index == 0,
					"automatic": index == 1,
					"created_at": "2026-12-01T10:00:00Z",
					"last_used_at": (index == 0).then_some("2026-12-03T17:05:00Z"),
				})
			})
			.collect();
		cache.set_query_data(&client::passkeys(), (), from(Value::Array(passkeys)));
		cache.set_query_data(
			&client::identities(),
			(),
			from(json!([
				{
					"id": "00000000-0000-4000-8000-0000000000c1",
					"provider": "google",
					"provider_name": "Google",
					"name": "Ada Lovelace",
					"email": "ada@example.com",
					"email_confirmed": true,
					"created_at": "2026-11-18T09:00:00Z",
					"last_used_at": "2026-12-03T09:00:00Z",
				},
				{
					"id": "00000000-0000-4000-8000-0000000000c2",
					"provider": "github",
					"provider_name": "GitHub",
					"name": null,
					"email": "ada@users.example",
					"email_confirmed": false,
					"created_at": "2026-11-25T09:00:00Z",
					"last_used_at": null,
				},
			])),
		);
		cache.set_query_data(
			&client::providers(),
			(),
			from(json!([
				{ "id": "google", "name": "Google" },
				{ "id": "github", "name": "GitHub" },
				{ "id": "apple", "name": "Apple" },
			])),
		);
		cache.set_query_data(&client::merge_offer(), (), from(self.merge.clone()));

		cache.set_query_data(
			&client::wallet_settings(),
			(),
			from(json!({ "enabled": self.wallets, "sign_in": true, "chain_id": "solana:mainnet" })),
		);
		cache.set_query_data(
			&client::wallets(),
			(),
			from(json!([
				{
					"id": "00000000-0000-4000-8000-0000000000d1",
					"chain": "solana",
					"address": "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU",
					"label": null,
					"can_sign_in": true,
					"is_public": false,
					"verified_at": "2026-11-30T09:00:00Z",
					"last_proved_at": "2026-11-30T09:00:00Z",
				},
			])),
		);
		cache.set_query_data(&client::wallet_apps(), (), from(self.wallet_apps.clone()));
		cache.set_query_data(
			&client::emails(),
			(),
			from(json!([
				{
					"id": "00000000-0000-4000-8000-0000000000a1",
					"email": "ada@example.com",
					"primary": true,
					"verified_at": "2026-11-18T09:00:00Z",
					"created_at": "2026-11-18T09:00:00Z",
				},
				{
					"id": "00000000-0000-4000-8000-0000000000a2",
					"email": "ada@work.example",
					"primary": false,
					"verified_at": "2026-11-20T09:00:00Z",
					"created_at": "2026-11-20T09:00:00Z",
				},
				{
					"id": "00000000-0000-4000-8000-0000000000a3",
					"email": "ada@old.example",
					"primary": false,
					"verified_at": null,
					"created_at": "2026-12-01T09:00:00Z",
				},
			])),
		);
		let mut laptop = session();
		laptop["current"] = json!(true);
		laptop["browser"] = json!("Firefox");
		laptop["browser_version"] = json!("133.0");
		laptop["os"] = json!("macOS");
		laptop["kind"] = json!("desktop");
		laptop["ip_address"] = json!("203.0.113.9");
		laptop["place"] = json!({ "city": "Lagos", "country": "NG" });
		let mut phone = session();
		phone["id"] = json!("00000000-0000-4000-8000-000000000003");
		phone["device"] = json!("Ada's iPhone");
		phone["last_seen_at"] = json!("2026-12-01T12:00:00Z");
		phone["current"] = json!(false);
		phone["kind"] = json!("phone");
		cache.set_query_data(&client::devices(), (), from(json!([laptop, phone])));
		cache.set_query_data(
			&client::activity(),
			ActivityQuery::default(),
			from(self.activity.clone()),
		);
		#[cfg(feature = "idp")]
		fill_apps(cache);
	}
}

/// The apps the person registered in the developer portal.
#[cfg(feature = "idp")]
fn developer_apps() -> Value {
	json!([
		{
			"client_id": "notes-web",
			"name": "Notes",
			"auth_method": "client_secret_basic",
			"grant_types": ["authorization_code"],
			"id_token_alg": "ES256",
			"redirect_uris": ["https://notes.example/auth/callback"],
			"post_logout_redirect_uris": [],
			"scopes": ["openid", "email"],
			"first_party": false,
			"introspection": false,
			"created_at": "2026-11-20T09:00:00Z",
		},
		{
			"client_id": "notes-cli",
			"name": "Notes CLI",
			"auth_method": "none",
			"grant_types": ["authorization_code"],
			"id_token_alg": "ES256",
			"redirect_uris": ["http://127.0.0.1/callback"],
			"post_logout_redirect_uris": [],
			"scopes": [],
			"first_party": false,
			"introspection": false,
			"created_at": "2026-11-20T09:00:00Z",
		},
	])
}

/// The apps that use the account.
#[cfg(feature = "idp")]
fn fill_apps(cache: &QueryClient) {
	cache.set_query_data(
		&leptoskit_idp::client::my_apps(),
		(),
		from(developer_apps()),
	);
	cache.set_query_data(
		&leptoskit_idp::client::connected_apps(),
		(),
		from(json!([
			{
				"app": {
					"client_id": "https://editor.example/client.json",
					"name": "Editor",
					"site": "editor.example",
				},
				"scopes": [
					{ "name": "openid", "description": "Sign you in with your account." },
					{ "name": "email", "description": "See your email address." },
				],
				"connected_at": "2026-11-20T09:00:00Z",
				"last_used_at": "2026-12-03T18:00:00Z",
			},
			{
				"app": { "client_id": "cli", "name": "Notes CLI" },
				"scopes": [{ "name": "notes:read", "description": "" }],
				"connected_at": "2026-12-01T09:00:00Z",
				"last_used_at": null,
			},
		])),
	);
}

struct Screen {
	tester: WidgetTester,
	owner: Owner,
}

impl Screen {
	fn open(world: &World, account: impl Fn() -> Account + 'static) -> Self {
		leptoskit_reactive::Executor::init_custom_executor(Still);
		let owner = Owner::new();
		owner.with(|| {
			let cache = QueryClient::new();
			cache.provide();
			world.fill(&cache);
			screens::provide(Appearance::default());
		});
		let drawing = owner.clone();
		let tester = WidgetTester::new(
			// The tester draws again on `pump`, so drawing tracks nothing.
			move || drawing.with(|| untrack(|| account().into())),
			1024.0,
			4800.0,
		)
		.expect("the page draws");

		Self { tester, owner }
	}

	fn state(&self) -> AccountState {
		self.owner.with(screens::account)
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

	fn modal_open(&self, name: &str) -> bool {
		modal_is_open(&self.tester, name)
	}
}

fn modal_is_open(tester: &WidgetTester, name: &str) -> bool {
	tester
		.find_all(&Finder::role(NativeKind::Modal, name))
		.into_iter()
		.any(|modal| {
			modal
				.props
				.overlay
				.as_ref()
				.is_some_and(|overlay| overlay.open)
		})
}

fn dispatch_modal_dismiss(tester: &WidgetTester) {
	let surface = tester.surface();
	let mut stack = vec![surface.root().expect("committed root")];

	while let Some(id) = stack.pop() {
		if surface.kind(id) == NativeKind::Modal {
			let _ = surface.dispatch_event(id, &NativeEvent::Dismiss);
			return;
		}

		stack.extend(surface.children(id).iter().rev());
	}

	panic!("modal in tree")
}

fn refusal(error: &str) -> ErrorResponse {
	ErrorResponse {
		error: error.to_owned(),
		message: "confirm it's you first".to_owned(),
		retry_after: None,
	}
}

#[test]
fn the_profile_page_lists_the_addresses() {
	let screen = Screen::open(&World::default(), Account::new);

	assert_snapshot!(screen.tester.semantics());
}

#[test]
fn the_security_page_lists_devices_and_activity() {
	let mut screen = Screen::open(&World::default(), Account::new);
	screen.tap(NativeKind::Button, "Security");

	#[cfg(not(feature = "idp"))]
	assert_snapshot!(screen.tester.semantics());
	// The apps that use the account come after its devices.
	#[cfg(feature = "idp")]
	assert_snapshot!(
		"the_security_page_lists_devices_apps_and_activity",
		screen.tester.semantics()
	);
}

#[test]
fn the_factor_asked_for_first_is_marked_and_can_be_changed() {
	let mut screen = Screen::open(&World::default(), Account::new);
	screen.tap(NativeKind::Button, "Security");

	// A passkey comes first until the person chooses the app.
	assert!(screen.has(&Finder::text("Your passkey works as the second step too.")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Ask for a passkey first")));
	screen.tap(NativeKind::Button, "Ask for the authenticator app first");
	assert!(
		screen.waits("Turn off the authenticator app"),
		"one change at a time"
	);

	// Once the app is the default, the passkey can be again.
	let world = World {
		default_totp: true,
		..World::default()
	};
	let mut screen = Screen::open(&world, Account::new);
	screen.tap(NativeKind::Button, "Security");
	assert!(screen.has(&Finder::role(NativeKind::Button, "Ask for a passkey first")));
	assert!(!screen.has(&Finder::role(
		NativeKind::Button,
		"Ask for the authenticator app first"
	)));
}

#[cfg(feature = "idp")]
#[test]
fn a_connected_app_can_be_disconnected() {
	let mut screen = Screen::open(&World::default(), Account::new);
	screen.tap(NativeKind::Button, "Security");

	assert!(screen.has(&Finder::text("From editor.example")));
	assert!(screen.has(&Finder::text(
		"Sign you in with your account. See your email address."
	)));
	assert!(screen.has(&Finder::text("Last used 3 December 2026")));
	assert!(screen.has(&Finder::text("Connected 1 December 2026")));
	assert!(screen.has(&Finder::text("notes:read")));
	screen.tap(NativeKind::Button, "Disconnect Notes CLI");

	assert!(screen.waits("Disconnect Editor"), "one at a time");
}

#[test]
fn adding_an_address_waits_for_one() {
	let mut screen = Screen::open(&World::default(), Account::new);
	screen.tap(NativeKind::Button, "Add an email address");
	assert!(screen.waits("Send a code"));

	screen
		.tester
		.enter_text(&Finder::label("Email address"), "ada@new.example")
		.expect("typing");
	assert!(screen.enabled(NativeKind::Button, "Send a code"));

	screen.tap(NativeKind::Button, "Cancel");
	assert!(!screen.has(&Finder::label("Email address")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Add an email address")));
}

#[test]
fn a_new_password_is_checked_before_it_is_sent() {
	let mut screen = Screen::open(&World::default(), Account::new);
	screen.tap(NativeKind::Button, "Security");
	screen.tap(NativeKind::Button, "Set a password");
	assert!(screen.has(&Finder::text(
		"Use at least 8 characters. A few unrelated words make a strong password that's easy to \
		 remember."
	)));

	screen.tap(NativeKind::Button, "Save");
	assert!(screen.has(&Finder::text("Enter a new password.")));

	screen
		.tester
		.enter_text(&Finder::label("Password"), "short")
		.expect("typing");
	screen.tap(NativeKind::Button, "Save");
	assert!(screen.has(&Finder::text("Use at least 8 characters.")));

	screen.tap(NativeKind::Button, "Cancel");
	assert!(screen.has(&Finder::role(NativeKind::Button, "Set a password")));
}

#[test]
fn a_password_can_be_changed_or_removed() {
	let world = World {
		password: true,
		..World::default()
	};
	let mut screen = Screen::open(&world, Account::new);
	screen.tap(NativeKind::Button, "Security");
	assert!(screen.has(&Finder::text("Your password is set.")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Remove password")));

	screen.tap(NativeKind::Button, "Change password");
	assert!(screen.has(&Finder::label("New password")));
}

#[test]
fn the_password_section_follows_the_server() {
	let world = World {
		passwords: false,
		..World::default()
	};
	let mut screen = Screen::open(&world, Account::new);
	screen.tap(NativeKind::Button, "Security");

	assert!(!screen.has(&Finder::text("Password")));
	assert!(screen.has(&Finder::text("Passkeys")));
}

#[test]
fn a_passkey_is_renamed_in_place() {
	let mut screen = Screen::open(&World::default(), Account::new);
	screen.tap(NativeKind::Button, "Security");
	screen.tap(NativeKind::Button, "Rename 1Password");

	let field = screen
		.tester
		.find(&Finder::label("Passkey name"))
		.expect("the name field");
	assert_eq!(field.props.value.as_deref(), Some("1Password"));

	screen
		.tester
		.enter_text(&Finder::label("Passkey name"), "  ")
		.expect("typing");
	assert!(!screen.enabled(NativeKind::Button, "Save"));

	screen
		.tester
		.enter_text(&Finder::label("Passkey name"), "Work laptop")
		.expect("typing");
	assert!(screen.enabled(NativeKind::Button, "Save"));

	screen.tap(NativeKind::Button, "Cancel");
	assert!(screen.has(&Finder::role(NativeKind::Button, "Rename 1Password")));
}

#[test]
fn no_passkeys_says_so() {
	let world = World {
		passkeys: 0,
		..World::default()
	};
	let mut screen = Screen::open(&world, Account::new);
	screen.tap(NativeKind::Button, "Security");

	assert!(screen.has(&Finder::text("No passkeys yet.")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Add a passkey")));
}

#[test]
fn a_passkey_the_password_manager_saved_says_so() {
	let world = World {
		passkeys: 2,
		..World::default()
	};
	let mut screen = Screen::open(&world, Account::new);
	screen.tap(NativeKind::Button, "Security");

	let saved =
		Finder::text("Saved by your password manager when you signed in with your password");
	assert_eq!(screen.tester.find_all(&saved).len(), 1, "only the second");
}

#[test]
fn setting_up_the_app_shows_its_code_and_key() {
	let world = World {
		totp: false,
		passkeys: 0,
		..World::default()
	};
	let mut screen = Screen::open(&world, Account::new);
	screen.tap(NativeKind::Button, "Security");
	assert!(screen.has(&Finder::role(
		NativeKind::Button,
		"Set up an authenticator app"
	)));
	assert!(!screen.has(&Finder::text("Backup codes")));

	screen.state().two_step.setup.set(Some(from(json!({
		"secret": "JBSWY3DPEHPK3PXPJBSWY3DP",
		"uri": "otpauth://totp/Acme:ada@example.com?secret=JBSWY3DPEHPK3PXPJBSWY3DP&issuer=Acme",
	}))));
	screen.tester.pump();

	assert!(screen.has(&Finder::label("QR code for your authenticator app")));
	assert!(screen.has(&Finder::text("JBSW Y3DP EHPK 3PXP JBSW Y3DP")));
	assert!(!screen.enabled(NativeKind::Button, "Turn on"));

	screen
		.tester
		.enter_text(&Finder::label("Code from the app"), "123456")
		.expect("typing");
	assert!(screen.enabled(NativeKind::Button, "Turn on"));

	screen.tap(NativeKind::Button, "Cancel");
	assert!(screen.has(&Finder::role(
		NativeKind::Button,
		"Set up an authenticator app"
	)));
}

#[test]
fn new_backup_codes_show_once() {
	let mut screen = Screen::open(&World::default(), Account::new);
	screen.tap(NativeKind::Button, "Security");
	screen.state().two_step.codes.set(Some(vec![
		"K7QMR-2XDPA".to_owned(),
		"9WTBC-HF3QE".to_owned(),
	]));
	screen.tester.pump();

	assert!(screen.has(&Finder::text("K7QMR-2XDPA")));
	assert!(screen.has(&Finder::text("9WTBC-HF3QE")));

	screen.tap(NativeKind::Button, "I've saved them");
	assert!(!screen.has(&Finder::text("K7QMR-2XDPA")));
	assert!(screen.has(&Finder::text("10 left. Each one works once.")));
}

#[test]
fn an_unvouched_address_from_a_provider_can_be_added() {
	let screen = Screen::open(&World::default(), Account::new);

	assert!(screen.has(&Finder::role(NativeKind::Button, "Add ada@users.example")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Add ada@example.com")));
}

#[test]
fn a_failed_connection_says_why() {
	let mut screen = Screen::open(&World::default(), Account::new);
	screen
		.state()
		.connected
		.outcome
		.set(Some(ProviderOutcome::Failed("cancelled".to_owned())));
	screen.tester.pump();

	assert!(screen.has(&Finder::text("Connecting was cancelled.")));
}

#[test]
fn another_account_can_be_merged_in() {
	let world = World {
		merge: json!({
			"provider": "github",
			"created_at": "2026-10-01T09:00:00Z",
			"emails": ["ada@users.example"],
			"identities": ["GitHub"],
			"passkeys": 2,
			"wallets": [],
			"data": [
				{ "label": "posts", "count": 12, "fate": "moves" },
				{ "label": "drafts", "count": 3, "fate": "dropped" },
			],
			"second_factor": ["totp", "passkey"],
			"modes": ["bring_data", "move_login"],
			"expires_in": 600,
		}),
		..World::default()
	};
	let mut screen = Screen::open(&world, Account::new);

	assert_snapshot!(screen.tester.semantics());

	let bring = Finder::role(NativeKind::Pressable, "Bring its data here");
	let chosen = |screen: &Screen, finder: &Finder| {
		screen
			.tester
			.find(finder)
			.expect("the choice")
			.props
			.aria()
			.checked
	};
	assert_eq!(
		chosen(&screen, &bring),
		Some(leptoskit_native::Tristate::True)
	);

	screen
		.tester
		.tap(&Finder::role(
			NativeKind::Pressable,
			"Move only how it signs in",
		))
		.expect("choosing");
	assert_eq!(
		chosen(&screen, &bring),
		Some(leptoskit_native::Tristate::False)
	);
}

#[test]
fn wallets_show_whether_they_are_public_and_sign_in() {
	let screen = Screen::open(&World::default(), Account::new);

	assert!(screen.has(&Finder::text("7xKX…gAsU")));
	assert!(screen.has(&Finder::role(
		NativeKind::Button,
		"Show 7xKX…gAsU on your profile"
	)));
	assert!(screen.has(&Finder::role(
		NativeKind::Button,
		"Stop signing in with 7xKX…gAsU"
	)));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Link Phantom")));
}

#[test]
fn wallets_follow_the_server_and_the_device() {
	let world = World {
		wallets: false,
		..World::default()
	};
	let screen = Screen::open(&world, Account::new);
	assert!(!screen.has(&Finder::text("Wallets")));

	let world = World {
		wallet_apps: json!([]),
		..World::default()
	};
	let screen = Screen::open(&world, Account::new);
	assert!(screen.has(&Finder::text(
		"Install a Solana wallet, such as Phantom or Solflare, to link one here."
	)));
}

#[test]
fn the_app_adds_its_profile_details() {
	let screen = Screen::open(&World::default(), || {
		Account::new().profile_details(|| Text("Ada Lovelace"))
	});

	assert!(screen.has(&Finder::text("Ada Lovelace")));
}

#[test]
fn signed_out_people_are_asked_to_sign_in() {
	let world = World {
		signed_in: false,
		..World::default()
	};
	let screen = Screen::open(&world, Account::new);

	assert!(screen.has(&Finder::text("Sign in to manage your account.")));
	assert!(!screen.has(&Finder::text("Email addresses")));
}

#[test]
fn app_pages_follow_security() {
	let mut screen = Screen::open(&World::default(), || {
		Account::new().page("Billing", || Text("You're on the Pro plan."))
	});
	assert!(!screen.has(&Finder::text("You're on the Pro plan.")));

	screen.tap(NativeKind::Button, "Billing");

	assert!(screen.has(&Finder::text("You're on the Pro plan.")));
	assert!(!screen.has(&Finder::text("ada@example.com")));
}

#[cfg(feature = "idp")]
#[test]
fn the_developers_page_lists_the_apps_registered() {
	let mut screen = Screen::open(&World::default(), || {
		Account::new()
			.developer_apps()
			.page("Billing", || Text("You're on the Pro plan."))
	});
	screen.tap(NativeKind::Button, "Developers");

	assert_snapshot!(screen.tester.semantics());
	// An app without a secret has none to replace.
	assert!(screen.has(&Finder::role(NativeKind::Button, "New secret for Notes")));
	assert!(!screen.has(&Finder::role(
		NativeKind::Button,
		"New secret for Notes CLI"
	)));

	// The app's own pages come after it.
	screen.tap(NativeKind::Button, "Billing");
	assert!(screen.has(&Finder::text("You're on the Pro plan.")));
	assert!(
		!Screen::open(&World::default(), Account::new)
			.has(&Finder::role(NativeKind::Button, "Developers")),
		"off unless the app turns it on"
	);
}

#[cfg(feature = "idp")]
#[test]
fn replacing_a_secret_or_deleting_an_app_asks_first() {
	let mut screen = Screen::open(&World::default(), || Account::new().developer_apps());
	screen.tap(NativeKind::Button, "Developers");

	screen.tap(NativeKind::Button, "Delete Notes");
	assert!(screen.has(&Finder::text(
		"Delete Notes? Everyone signed in with it is signed out, and it can't sign anyone in again."
	)));
	screen.tap(NativeKind::Button, "Cancel");
	assert!(screen.has(&Finder::role(NativeKind::Button, "Delete Notes")));

	screen.tap(NativeKind::Button, "New secret for Notes");
	assert!(screen.has(&Finder::text(
		"The secret Notes has now stops working as soon as there's a new one."
	)));
	screen.tap(NativeKind::Button, "New secret");
	assert!(screen.waits("Delete Notes CLI"), "one change at a time");
}

#[cfg(feature = "idp")]
#[test]
fn registering_an_app_needs_a_name_and_an_address() {
	let mut screen = Screen::open(&World::default(), || Account::new().developer_apps());
	screen.tap(NativeKind::Button, "Developers");

	screen.tap(NativeKind::Button, "Register with a secret");
	assert!(screen.has(&Finder::text("Give the app a name.")));

	screen
		.tester
		.enter_text(&Finder::label("App name"), "Docs")
		.expect("typing");
	screen.tap(NativeKind::Button, "Register with a secret");
	assert!(screen.has(&Finder::text(
		"Add the address the app's sign-in comes back to."
	)));

	screen
		.tester
		.enter_text(
			&Finder::label("Redirect URI"),
			"https://docs.example/auth/callback",
		)
		.expect("typing");
	screen.tap(NativeKind::Button, "Register without a secret");
	assert!(!screen.has(&Finder::text("Give the app a name.")));
	assert!(screen.waits("Working…"), "sending");

	// The new secret shows once, until it's copied.
	let made: leptoskit_idp::RegisteredApp = from(json!({
		"app": developer_apps()[0],
		"secret": "s3cr3t",
	}));
	let state = screen.state();
	screen.owner.with(|| state.developers.show_secret(made));
	screen.tester.pump();
	assert!(screen.has(&Finder::text("s3cr3t")));
	assert!(screen.has(&Finder::text(
		"Copy the secret for Notes now: it won't be shown again."
	)));
	screen.tap(NativeKind::Button, "I've copied it");
	assert!(!screen.has(&Finder::text("s3cr3t")));
}

#[test]
fn deleting_waits_for_the_phrase() {
	let mut screen = Screen::open(&World::default(), Account::new);
	screen.tap(NativeKind::Button, "Security");
	screen.tap(NativeKind::Button, "Delete account");
	assert!(!screen.enabled(NativeKind::Button, "Delete my account"));

	screen
		.tester
		.enter_text(
			&Finder::label("To confirm, type “delete my account”."),
			"delete my acc",
		)
		.expect("typing");
	assert!(!screen.enabled(NativeKind::Button, "Delete my account"));

	screen
		.tester
		.enter_text(
			&Finder::label("To confirm, type “delete my account”."),
			" Delete My Account ",
		)
		.expect("typing");
	assert!(screen.enabled(NativeKind::Button, "Delete my account"));

	screen.tap(NativeKind::Button, "Cancel");
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Delete my account")));
}

#[test]
fn the_account_can_hide_deleting() {
	let mut screen = Screen::open(&World::default(), || Account::new().delete_account(false));
	screen.tap(NativeKind::Button, "Security");

	assert!(screen.has(&Finder::text("Active devices")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Delete account")));
}

#[test]
fn a_change_that_needs_a_step_up_asks_for_it() {
	let mut screen = Screen::open(&World::default(), Account::new);
	assert!(!screen.has(&Finder::text("Confirm it's you")));

	let refused = screen
		.state()
		.proof
		.refused(&refusal("step_up_required"), || {});
	screen.tester.pump();

	assert!(refused);
	// The passkey comes first, with the codes one press away.
	assert!(screen.has(&Finder::role(NativeKind::Button, "Use a passkey")));
	assert!(!screen.has(&Finder::label(
		"Code from your authenticator app, or a backup code"
	)));
	screen.tap(NativeKind::Button, "Use another method");
	assert!(screen.has(&Finder::role(NativeKind::Button, "Use a passkey")));
	assert!(screen.has(&Finder::label(
		"Code from your authenticator app, or a backup code"
	)));
	assert!(!screen.enabled(NativeKind::Button, "Confirm"));

	screen
		.tester
		.enter_text(
			&Finder::label("Code from your authenticator app, or a backup code"),
			"123456",
		)
		.expect("typing");
	assert!(screen.enabled(NativeKind::Button, "Confirm"));

	screen.tap(NativeKind::Button, "Cancel");
	assert!(!screen.has(&Finder::text("Confirm it's you")));
}

#[test]
fn a_step_up_offers_only_the_factors_the_account_has() {
	let world = World {
		passkeys: 0,
		..World::default()
	};
	let mut screen = Screen::open(&world, Account::new);
	screen
		.state()
		.proof
		.refused(&refusal("step_up_required"), || {});
	screen.tester.pump();

	assert!(!screen.has(&Finder::role(NativeKind::Button, "Use a passkey")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Confirm")));

	// With the app as the default, its code comes first, then the passkey.
	let world = World {
		default_totp: true,
		..World::default()
	};
	let mut screen = Screen::open(&world, Account::new);
	screen
		.state()
		.proof
		.refused(&refusal("step_up_required"), || {});
	screen.tester.pump();

	assert!(screen.has(&Finder::role(NativeKind::Button, "Confirm")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Use a passkey")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Use another method")));

	let world = World {
		totp: false,
		..World::default()
	};
	let mut screen = Screen::open(&world, Account::new);
	screen
		.state()
		.proof
		.refused(&refusal("step_up_required"), || {});
	screen.tester.pump();

	assert!(screen.has(&Finder::role(NativeKind::Button, "Use a passkey")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Confirm")));
}

#[test]
fn a_change_that_needs_a_fresh_sign_in_says_so() {
	let mut screen = Screen::open(&World::default(), Account::new);
	let refused = screen
		.state()
		.proof
		.refused(&refusal("reauthenticate"), || {});
	screen.tester.pump();

	assert!(refused);
	assert!(screen.has(&Finder::text(
		"For your security, sign in again before you change this."
	)));
	assert!(screen.has(&Finder::role(
		NativeKind::Button,
		"Sign out to sign in again"
	)));
}

#[test]
fn an_app_can_say_how_to_sign_in_again() {
	use std::sync::Arc;
	use std::sync::atomic::AtomicBool;
	use std::sync::atomic::Ordering;

	let mut screen = Screen::open(&World::default(), Account::new);
	let sent = Arc::new(AtomicBool::new(false));
	screen.owner.with(|| {
		let sent = Arc::clone(&sent);
		crate::provide_sign_in_again(move || sent.store(true, Ordering::SeqCst));
	});
	screen
		.state()
		.proof
		.refused(&refusal("reauthenticate"), || {});
	screen.tester.pump();

	assert!(!screen.has(&Finder::role(
		NativeKind::Button,
		"Sign out to sign in again"
	)));
	screen.tap(NativeKind::Button, "Sign in again");
	assert!(sent.load(Ordering::SeqCst));
}

#[test]
fn other_errors_are_not_a_request_for_proof() {
	let screen = Screen::open(&World::default(), Account::new);

	assert!(
		!screen
			.state()
			.proof
			.refused(&refusal("rate_limited"), || {})
	);
	assert!(!screen.state().proof.is_asking());
}

#[test]
fn a_step_up_passkey_closes_the_dialog_until_it_finishes() {
	let _tasks = CaptureTasks::start();
	let mut screen = Screen::open(&World::default(), Account::new);
	let original = Arc::new(AtomicBool::new(false));
	let original_retry = Arc::clone(&original);

	assert!(!screen.modal_open("Confirm it's you"));
	assert!(
		screen
			.state()
			.proof
			.refused(&refusal("step_up_required"), move || {
				original_retry.store(true, Ordering::SeqCst);
			})
	);
	screen.tester.pump();

	assert!(screen.modal_open("Confirm it's you"));
	assert!(screen.state().proof.is_asking());
	assert!(screen.has(&Finder::role(NativeKind::Button, "Use a passkey")));

	// Starting the passkey ceremony closes the modal so a password manager's
	// overlay isn't trapped behind it, while keeping the waiting change.
	screen.tap(NativeKind::Button, "Use a passkey");

	assert!(!screen.modal_open("Confirm it's you"));
	assert!(!screen.has(&Finder::text("Confirm it's you")));
	assert!(screen.state().proof.is_asking());

	// Pressing the original action again while the ceremony runs must not
	// reopen the dialog or replace the waiting change.
	let second = Arc::new(AtomicBool::new(false));
	let second_retry = Arc::clone(&second);
	assert!(
		screen
			.state()
			.proof
			.refused(&refusal("step_up_required"), move || {
				second_retry.store(true, Ordering::SeqCst);
			})
	);
	screen.tester.pump();
	assert!(!screen.modal_open("Confirm it's you"));
	assert!(screen.state().proof.is_asking());

	// A dismiss event arriving while the passkey ceremony is pending must not
	// drop the waiting change.
	dispatch_modal_dismiss(&screen.tester);
	screen.tester.pump();
	assert!(screen.state().proof.is_asking());

	// Once the passkey attempt fails, the dialog comes back with the problem
	// shown and the options to try again or use another method.
	CaptureTasks::poll();
	screen.tester.pump();

	assert!(screen.modal_open("Confirm it's you"));
	assert!(screen.state().proof.is_asking());
	assert!(screen.has(&Finder::text("Confirm it's you")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Use a passkey")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Use another method")));

	let semantics = screen.tester.semantics();
	assert!(
		semantics.contains("alert \""),
		"expected an error alert when the dialog returns:\n{semantics}"
	);
	assert!(!original.load(Ordering::SeqCst));
	assert!(!second.load(Ordering::SeqCst));
}

struct PasskeyRig {
	_tasks: CaptureTasks,
	_owner: Owner,
	proof: crate::proof::Proof,
	tester: WidgetTester,
	outcome: Arc<std::sync::Mutex<Option<Result<leptoskit_auth::PublicSession, ErrorResponse>>>>,
	calls: Arc<std::sync::atomic::AtomicUsize>,
}

impl PasskeyRig {
	fn open() -> Self {
		let tasks = CaptureTasks::start();
		leptoskit_reactive::Executor::init_custom_executor(Still);

		let outcome = Arc::new(std::sync::Mutex::new(None));
		let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
		let owner = Owner::new();
		let proof = Self::build_proof(&owner, &outcome, &calls);
		let drawing = owner.clone();
		let tester = WidgetTester::new(
			move || drawing.with(|| untrack(|| proof.view())),
			VIEWPORT_WIDTH,
			VIEWPORT_HEIGHT,
		)
		.expect("proof draws");

		Self {
			_tasks: tasks,
			_owner: owner,
			proof,
			tester,
			outcome,
			calls,
		}
	}

	fn build_proof(
		owner: &Owner,
		outcome: &Arc<
			std::sync::Mutex<Option<Result<leptoskit_auth::PublicSession, ErrorResponse>>>,
		>,
		calls: &Arc<std::sync::atomic::AtomicUsize>,
	) -> crate::proof::Proof {
		let queued = Arc::clone(outcome);
		let count = Arc::clone(calls);

		owner.with(|| {
			let cache = QueryClient::new();
			cache.provide();
			World::default().fill(&cache);
			screens::provide(Appearance::default());

			let mfa = leptoskit_query::use_query(client::mfa(), || ());
			let scope = leptoskit_query::MutationScope::new(move |()| {
				count.fetch_add(1, Ordering::SeqCst);
				let result = queued
					.lock()
					.unwrap()
					.take()
					.expect("test queued a passkey outcome");
				async move { result }
			});

			crate::proof::Proof::with_passkey_scope(mfa, scope)
		})
	}

	fn start_passkey(&mut self, result: Result<leptoskit_auth::PublicSession, ErrorResponse>) {
		*self.outcome.lock().unwrap() = Some(result);
		self.tester
			.tap(&Finder::role(NativeKind::Button, "Use a passkey"))
			.expect("tap use passkey");
	}

	fn finish_passkey(&mut self) {
		CaptureTasks::poll();
		self.tester.pump();
	}

	fn is_open(&self) -> bool {
		modal_is_open(&self.tester, "Confirm it's you")
	}
}

const VIEWPORT_WIDTH: f32 = 1024.0;
const VIEWPORT_HEIGHT: f32 = 1200.0;

#[test]
fn a_step_up_with_a_code_keeps_the_dialog_open() {
	let mut screen = Screen::open(&World::default(), Account::new);
	screen
		.state()
		.proof
		.refused(&refusal("step_up_required"), || {});
	screen.tester.pump();

	screen.tap(NativeKind::Button, "Use another method");
	screen
		.tester
		.enter_text(
			&Finder::label("Code from your authenticator app, or a backup code"),
			"123456",
		)
		.expect("typing");
	screen.tap(NativeKind::Button, "Confirm");

	assert!(screen.modal_open("Confirm it's you"));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Working…")));
	assert!(screen.state().proof.is_asking());
}

#[test]
fn a_step_up_passkey_returns_after_cancel_or_failure_and_runs_on_success() {
	let mut rig = PasskeyRig::open();
	let first_runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
	let first_retry = Arc::clone(&first_runs);

	assert!(rig.proof.refused(&refusal("step_up_required"), move || {
		first_retry.fetch_add(1, Ordering::SeqCst);
	}));
	rig.tester.pump();
	assert!(rig.is_open());

	// 1. Cancelled passkey: closes while pending, returns without an error alert.
	rig.start_passkey(Err(refusal("cancelled")));
	assert!(!rig.is_open());
	assert!(rig.proof.is_asking());

	rig.finish_passkey();
	assert_eq!(rig.calls.load(Ordering::SeqCst), 1);
	assert!(rig.is_open());
	assert!(rig.proof.is_asking());
	assert!(!rig.tester.semantics().contains("alert \""));

	// 2. Failed passkey: closes while pending, returns with the problem shown.
	rig.start_passkey(Err(refusal("passkey_failed")));
	assert!(!rig.is_open());
	assert!(rig.proof.is_asking());

	rig.finish_passkey();
	assert_eq!(rig.calls.load(Ordering::SeqCst), 2);
	assert!(rig.is_open());
	assert!(rig.proof.is_asking());
	assert!(
		!rig.tester
			.find_all(&Finder::text(English.error(&refusal("passkey_failed"))))
			.is_empty()
	);

	// 3. Successful passkey: ignores a second refusal while pending, runs the
	// original retry once, and leaves the dialog closed.
	rig.start_passkey(Ok(from(session())));
	assert!(!rig.is_open());
	assert!(rig.proof.is_asking());

	let second_runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
	let second_retry = Arc::clone(&second_runs);
	assert!(rig.proof.refused(&refusal("step_up_required"), move || {
		second_retry.fetch_add(1, Ordering::SeqCst);
	}));
	rig.tester.pump();
	assert!(!rig.is_open());

	rig.finish_passkey();
	assert_eq!(rig.calls.load(Ordering::SeqCst), 3);
	assert!(!rig.is_open());
	assert!(!rig.proof.is_asking());
	assert_eq!(first_runs.load(Ordering::SeqCst), 1);
	assert_eq!(second_runs.load(Ordering::SeqCst), 0);
}

#[test]
fn an_empty_history_says_so() {
	let world = World {
		activity: json!([]),
		..World::default()
	};
	let mut screen = Screen::open(&world, Account::new);
	screen.tap(NativeKind::Button, "Security");

	assert!(screen.has(&Finder::text("Nothing has happened yet.")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Show older activity")));
}

#[test]
fn what_support_did_says_so() {
	let world = World {
		activity: json!([{
			"id": "00000000-0000-4000-8000-0000000000e3",
			"kind": "disabled",
			"by_operator": true,
			"detail": null,
			"at": "2026-12-03T17:05:00Z",
		}]),
		..World::default()
	};
	let mut screen = Screen::open(&world, Account::new);
	screen.tap(NativeKind::Button, "Security");
	let at = serde_json::from_value(json!("2026-12-03T17:05:00Z")).unwrap();

	assert!(screen.has(&Finder::text("Disabled the account")));
	assert!(screen.says(&format!("{}, by support", English.date_time(at))));
}

#[test]
fn devices_are_named_from_their_browser_or_the_app() {
	let messages = English;

	assert_eq!(
		super::devices::browser_name(
			&messages,
			Some("Chrome"),
			Some("131.0.6778.86"),
			Some("macOS")
		),
		Some("Chrome 131 on macOS".to_owned())
	);
	assert_eq!(
		super::devices::browser_name(&messages, Some("Safari"), None, Some("iOS")),
		Some("Safari on iOS".to_owned())
	);
	assert_eq!(
		super::devices::browser_name(&messages, None, None, Some("iOS")),
		None
	);
	assert_eq!(
		super::devices::whereabouts(None, Some("203.0.113.9")),
		Some("203.0.113.9".to_owned())
	);
	assert_eq!(super::devices::whereabouts(None, None), None);
	assert_eq!(
		messages.unknown_device(leptoskit_auth::DeviceKind::Phone),
		"A phone"
	);
}
