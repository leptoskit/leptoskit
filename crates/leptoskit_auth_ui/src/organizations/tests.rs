//! The organization switcher drawn headless from a filled query cache,
//! with no server: what a screen reader hears with the menu closed and
//! open, and what each entry does.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use insta::assert_snapshot;
use leptoskit_auth::client;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::NativeKind;
use leptoskit_query::QueryClient;
use leptoskit_reactive::Owner;
use leptoskit_reactive::RenderEffect;
use leptoskit_reactive::untrack;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;
use serde_json::Value;
use serde_json::json;

use super::JoinOrganization;
use super::OrganizationProfile;
use super::OrganizationSetup;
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
const ADA: &str = "00000000-0000-4000-8000-000000000002";
const GRACE: &str = "00000000-0000-4000-8000-000000000003";
const BOB: &str = "00000000-0000-4000-8000-000000000004";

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
	/// In Acme, with this role.
	In(&'static str),
}

/// Ada works in Acme as an admin.
const IN_ACME: Session = Session::In("admin");

/// What `role` may do in Acme.
fn permissions(role: &str) -> Value {
	match role {
		"owner" => json!([
			"domains:manage",
			"members:manage",
			"members:read",
			"organization:update",
			"sso:manage"
		]),
		"admin" => json!([
			"domains:manage",
			"members:manage",
			"members:read",
			"organization:update"
		]),
		"contractor" => json!([]),
		_ => json!(["members:read"]),
	}
}

fn member(id: &str, email: &str, role: &str, you: bool) -> Value {
	json!({
		"account_id": id,
		"email": email,
		"role": role,
		"joined_at": "2026-11-20T09:00:00Z",
		"you": you,
	})
}

fn role(name: &str, default: bool) -> Value {
	json!({ "name": name, "permissions": permissions(name), "default": default })
}

/// Acme's domains and the requests to join it, and what Ada's address
/// suggests she join.
fn domains(cache: &QueryClient, acme: leptoskit_db::Id<leptoskit_auth::Organization>) {
	cache.set_query_data(
		&client::organization_domains(),
		acme,
		from(json!([
			{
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
			},
			{
				"id": "00000000-0000-4000-8000-0000000000f2",
				"domain": "acme.org",
				"enrollment": "manual",
				"affiliated_at": null,
				"owned_at": null,
				"owned_elsewhere": true,
				"record": {
					"name": "_huddle-challenge.acme.org",
					"value": "huddle-domain-verification=fedcba9876543210",
				},
				"created_at": "2026-12-03T09:00:00Z",
			},
		])),
	);
	cache.set_query_data(
		&client::membership_requests(),
		acme,
		from(json!([{
			"id": "00000000-0000-4000-8000-0000000000a1",
			"account_id": "00000000-0000-4000-8000-000000000005",
			"email": "linus@acme.com",
			"created_at": "2026-12-04T10:00:00Z",
		}])),
	);
	cache.set_query_data(
		&client::organization_suggestions(),
		(),
		from(json!([
			{
				"organization_id": "00000000-0000-4000-8000-0000000000c4",
				"organization": "Hooli",
				"image_url": null,
				"domain": "hooli.example",
				"enrollment": "automatic_invitation",
				"requested": false,
			},
			{
				"organization_id": "00000000-0000-4000-8000-0000000000c5",
				"organization": "Pied Piper",
				"image_url": null,
				"domain": "piedpiper.example",
				"enrollment": "automatic_suggestion",
				"requested": false,
			},
			{
				"organization_id": "00000000-0000-4000-8000-0000000000c6",
				"organization": "Umbrella",
				"image_url": null,
				"domain": "umbrella.example",
				"enrollment": "automatic_suggestion",
				"requested": true,
			},
		])),
	);
}

/// Acme's single sign-on: its redirect URI, its domains verified by DNS,
/// and `connection`.
fn sso(domains: &[&str], connection: Option<&Value>) -> Value {
	json!({
		"redirect_uri": format!("https://huddle.example/auth/callback/sso-{ACME}"),
		"domains": domains,
		"connection": connection,
	})
}

/// Acme's Okta, on.
fn okta() -> Value {
	json!({
		"id": "00000000-0000-4000-8000-0000000000b1",
		"name": "Okta",
		"issuer": "https://acme.okta.com",
		"client_id": "0oa1b2c3d4",
		"has_secret": true,
		"enabled": true,
		"trust_idp_mfa": false,
		"created_at": "2026-12-04T09:00:00Z",
		"updated_at": "2026-12-04T09:00:00Z",
	})
}

/// `sso` where the server has SAML: with what to enter at a SAML identity
/// provider.
fn with_saml(mut sso: Value) -> Value {
	sso["saml"] = json!({
		"entity_id": format!("https://huddle.example/auth/sso/{ACME}/metadata"),
		"acs_url": format!("https://huddle.example/auth/callback/sso-{ACME}"),
		"metadata_url": format!("https://huddle.example/auth/sso/{ACME}/metadata"),
	});
	sso
}

/// The current certificate's SHA-256 fingerprint.
const CURRENT_SHA256: &str = "0B:30:55:7A:9F:C4:E9:0E:33:58:7D:A2:C7:EC:11:36:5B:80:A5:CA:EF:14:\
                              39:5E:83:A8:CD:F2:17:3C:61:86";
/// The fingerprint of the one that expires soon.
const EXPIRING_SHA256: &str = "05:3A:6F:A4:D9:0E:43:78:AD:E2:17:4C:81:B6:EB:20:55:8A:BF:F4:29:\
                               5E:93:C8:FD:32:67:9C:D1:06:3B:70";

/// Acme's Okta over SAML, on, trusting its second step, with two
/// certificates while it changes keys: the one it's moving off expires
/// soon.
fn okta_saml() -> Value {
	json!({
		"id": "00000000-0000-4000-8000-0000000000b2",
		"name": "Okta",
		"protocol": "saml",
		"issuer": "http://www.okta.com/exk1acme",
		"client_id": null,
		"has_secret": false,
		"sso_url": "https://acme.okta.com/app/exk1acme/sso/saml",
		"certificates": [
			{
				"subject": "CN=acme.okta.com",
				"sha256": CURRENT_SHA256,
				"expires_at": "2036-11-28T00:00:00Z",
				"expired": false,
				"expires_soon": false,
			},
			{
				"subject": "CN=acme.okta.com",
				"sha256": EXPIRING_SHA256,
				"expires_at": "2026-12-20T00:00:00Z",
				"expired": false,
				"expires_soon": true,
			},
		],
		"enabled": true,
		"trust_idp_mfa": true,
		"created_at": "2026-12-04T09:00:00Z",
		"updated_at": "2026-12-04T09:00:00Z",
	})
}

/// Acme's directory sync: its SCIM base URL, its domains verified by DNS,
/// and `directory`, once it has a token.
fn directory_sync(domains: &[&str], directory: Option<&Value>) -> Value {
	json!({
		"base_url": format!("https://huddle.example/auth/scim/{ACME}/v2"),
		"domains": domains,
		"directory": directory,
	})
}

/// Acme's directory, which Okta synced this morning.
fn okta_directory() -> Value {
	json!({
		"id": "00000000-0000-4000-8000-0000000000f1",
		"token_hint": "Qx7w",
		"token_created_at": "2026-12-04T09:00:00Z",
		"last_used_at": "2026-12-05T08:31:00Z",
		"users": 12,
		"active_users": 11,
		"created_at": "2026-12-04T09:00:00Z",
	})
}

/// The invitation link's token.
const TOKEN: &str = "a-token-from-the-link";

/// The setup link's token.
const SETUP_TOKEN: &str = "lksetup_a-token-from-the-setup-link";

/// Acme's setup link for its IT admin, for single sign-on and directory
/// sync, which `opened_by` opened.
fn setup_link(opened_by: Option<&str>) -> Value {
	json!({
		"id": "00000000-0000-4000-8000-0000000000a9",
		"token_hint": "Kp2x",
		"email": "it@contractor.example",
		"parts": { "domains": false, "sso": true, "directory": true },
		"claimed_by": opened_by,
		"claimed_at": opened_by.map(|_| "2026-12-05T10:00:00Z"),
		"expires_at": "2026-12-12T09:00:00Z",
		"created_by": "grace@example.com",
		"created_at": "2026-12-05T09:00:00Z",
	})
}

/// What Acme's setup link asks of whoever opens it, for `parts`: opened
/// by someone else when `claimed`, and by the signed-in person when
/// `access` is the organization as they set it up.
fn setup_invitation(parts: &Value, claimed: bool, access: Option<&Value>) -> Value {
	json!({
		"organization_id": ACME,
		"organization": "Acme Corp",
		"image_url": null,
		"parts": parts,
		"email": "it@contractor.example",
		"invited_by": "grace@example.com",
		"expires_at": "2026-12-12T09:00:00Z",
		"claimed": claimed || access.is_some(),
		"yours": access.is_some(),
		"access": access,
	})
}

/// Acme as its IT admin sets up its domains and single sign-on.
fn setup_access() -> Value {
	json!({
		"id": ACME,
		"slug": "acme",
		"name": "Acme Corp",
		"image_url": null,
		"role": "setup",
		"permissions": ["domains:manage", "sso:manage"],
	})
}

struct Screen {
	tester: WidgetTester,
	owner: Owner,
}

impl Screen {
	fn prepare(session: Session) -> Owner {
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
				match session {
					Session::In(role) => Some(from(json!({
						"id": ACME,
						"slug": "acme",
						"name": "Acme Corp",
						"image_url": null,
						"role": role,
						"permissions": permissions(role),
					}))),
					_ => None,
				},
			);
			let acme: leptoskit_db::Id<leptoskit_auth::Organization> = from(json!(ACME));
			cache.set_query_data(
				&client::members(),
				acme,
				from(json!([
					member(GRACE, "grace@example.com", "owner", false),
					member(ADA, "ada@example.com", "admin", true),
					member(BOB, "bob@example.com", "member", false),
				])),
			);
			cache.set_query_data(
				&client::organization_invitations(),
				acme,
				from(json!([{
					"id": "00000000-0000-4000-8000-0000000000e1",
					"email": "linus@example.com",
					"role": "member",
					"expires_at": "2026-12-11T09:00:00Z",
					"invited_by": "ada@example.com",
					"created_at": "2026-12-04T09:00:00Z",
				}])),
			);
			domains(&cache, acme);
			cache.set_query_data(
				&client::organization_sso(),
				acme,
				from(sso(&["acme.com"], Some(&okta()))),
			);
			cache.set_query_data(
				&client::organization_policy(),
				acme,
				leptoskit_auth::OrganizationPolicy::default(),
			);
			cache.set_query_data(
				&client::organization_directory(),
				acme,
				from(directory_sync(&["acme.com"], None)),
			);
			cache.set_query_data(&client::setup_link(), acme, None);
			cache.set_query_data(
				&client::setup_invitation(),
				SETUP_TOKEN.to_owned(),
				from(setup_invitation(
					&json!({ "domains": false, "sso": true, "directory": true }),
					false,
					None,
				)),
			);
			cache.set_query_data(
				&client::organization_roles(),
				(),
				from(json!([
					role("owner", false),
					role("admin", false),
					role("member", true),
					role("billing", false),
				])),
			);
			cache.set_query_data(
				&client::invitation(),
				TOKEN.to_owned(),
				from(json!({
					"id": "00000000-0000-4000-8000-0000000000d1",
					"organization_id": "00000000-0000-4000-8000-0000000000c3",
					"organization": "Initech",
					"image_url": null,
					"email": "ada@example.com",
					"role": "admin",
					"invited_by": "bill@initech.example",
					"expires_at": "2026-12-11T09:00:00Z",
				})),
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
		owner
	}

	fn open<V: IntoView>(session: Session, draw: impl Fn() -> V + 'static) -> Self {
		let owner = Self::prepare(session);
		let drawing = owner.clone();
		let tester = WidgetTester::new(
			// The tester draws again on `pump`, so drawing tracks nothing.
			move || drawing.with(|| untrack(|| draw().into_view())),
			480.0,
			3200.0,
		)
		.expect("the screen draws");

		Self { tester, owner }
	}

	/// A screen that draws again only when a signal it reads with `get`
	/// changes, as the browser does, so a field read with `get_untracked`
	/// stays at the value it was drawn with.
	fn open_tracked<V: IntoView>(
		session: Session,
		draw: impl Fn() -> V + Send + Sync + 'static,
	) -> Self {
		let owner = Self::prepare(session);
		let drawn = Arc::new(Mutex::new(None::<Element>));
		let painted = Arc::clone(&drawn);
		let drawing = owner.clone();
		owner.with(|| {
			RenderEffect::new(move |_| {
				*painted.lock().expect("the drawn screen") =
					Some(drawing.with(|| draw().into_view()));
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
			3200.0,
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
	let mut screen = Screen::open(IN_ACME, OrganizationSwitcher::new);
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
	let mut screen = Screen::open(IN_ACME, OrganizationSwitcher::new);
	screen.open_menu();
	assert_eq!(screen.button("Globex").props.enabled, Some(true));

	screen.tap(NativeKind::Button, "Globex");

	assert_eq!(screen.button("Globex").props.enabled, Some(false));
	assert_eq!(screen.button("Personal account").props.enabled, Some(false));
	let joins = screen
		.tester
		.find_all(&Finder::role(NativeKind::Button, "Join"));
	assert_eq!(joins.len(), 2, "Initech's invitation, and Hooli by domain");
	assert!(joins.iter().all(|join| join.props.enabled == Some(false)));
}

#[test]
fn manage_organization_runs_the_apps_own_route() {
	let pressed = Arc::new(AtomicUsize::new(0));
	let counted = Arc::clone(&pressed);
	let mut screen = Screen::open(IN_ACME, move || {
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
fn manage_organization_opens_the_organization_page_in_a_dialog() {
	let mut screen = Screen::open(IN_ACME, OrganizationSwitcher::new);
	screen.open_menu();
	screen.tap(NativeKind::Button, "Manage organization");

	assert!(
		!screen.has(&Finder::role(NativeKind::Button, "Globex")),
		"the menu closes"
	);
	assert!(screen.has(&Finder::role(NativeKind::Button, "Members")));

	screen.tap(NativeKind::Button, "Close");

	assert!(!screen.has(&Finder::role(NativeKind::Button, "Members")));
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

#[test]
fn the_organization_page_asks_for_an_organization_while_in_none() {
	let screen = Screen::open(Session::Personal, OrganizationProfile::new);

	assert!(screen.has(&Finder::text("Choose an organization to manage it.")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Members")));
}

#[test]
fn an_admin_changes_the_organizations_profile() {
	let mut screen = Screen::open(IN_ACME, OrganizationProfile::new);

	assert_snapshot!(screen.tester.semantics());
	// Save stays pressable, with nothing changed and while saving, so focus
	// never lands on a control that then goes away.
	assert_ne!(screen.button("Save").props.enabled, Some(false));
	assert!(
		!screen.has(&Finder::role(NativeKind::Button, "Delete organization")),
		"only owners delete it"
	);

	screen
		.tester
		.enter_text(&Finder::label("Name"), "Acme Labs")
		.expect("the name");

	screen.tap(NativeKind::Button, "Save");

	assert_ne!(screen.button("Working…").props.enabled, Some(false));
}

#[test]
fn typing_keeps_the_profile_fields_showing_what_was_typed() {
	let mut screen = Screen::open_tracked(IN_ACME, OrganizationProfile::new);

	for (label, text) in [
		("Name", "Acme Labs"),
		("Short name", "acme-labs"),
		("Logo", "https://acme.example/logo.png"),
	] {
		screen
			.tester
			.enter_text(&Finder::label(label), text)
			.unwrap_or_else(|error| panic!("typing {label}: {error}"));
		let field = screen
			.tester
			.find(&Finder::label(label))
			.unwrap_or_else(|error| panic!("the {label} field: {error}"));
		assert_eq!(field.props.value.as_deref(), Some(text), "{label}");
	}
}

#[test]
fn a_member_sees_the_profile_and_may_leave() {
	let mut screen = Screen::open(Session::In("member"), OrganizationProfile::new);

	assert!(screen.has(&Finder::text("Acme Corp")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Save")));

	screen.tap(NativeKind::Button, "Leave organization");
	screen.tap(NativeKind::Button, "Leave Acme Corp");

	assert!(screen.waits("Working…"));
}

#[test]
fn an_owner_deletes_the_organization_by_typing_its_name() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Delete organization");

	assert_eq!(
		screen.button("Delete this organization").props.enabled,
		Some(false)
	);

	screen
		.tester
		.enter_text(&Finder::label("To confirm, type “Acme Corp”."), "acme corp")
		.expect("the name");

	assert_eq!(
		screen.button("Delete this organization").props.enabled,
		Some(true)
	);
}

#[test]
fn an_organization_the_app_keeps_says_why_in_place_of_deleting() {
	let screen = Screen::open(Session::In("owner"), || {
		OrganizationProfile::new().undeletable("It goes when you delete your account.")
	});
	assert!(screen.has(&Finder::text("It goes when you delete your account.")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Delete organization")));
}

#[test]
fn an_admin_manages_members_and_invitations() {
	let mut screen = Screen::open(IN_ACME, OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Members");

	assert_snapshot!(screen.tester.semantics());
	assert!(
		!screen
			.tester
			.semantics()
			.contains("button \"Role of ada@example.com"),
		"not their own role"
	);
	assert!(
		!screen.has(&Finder::role(
			NativeKind::Button,
			"Remove grace@example.com"
		)),
		"only owners touch owners"
	);

	screen.tap(NativeKind::Pressable, "Role of bob@example.com: Member");

	assert!(screen.has(&Finder::role(NativeKind::Button, "Billing")));
	assert!(
		!screen.has(&Finder::role(NativeKind::Button, "Owner")),
		"only owners make owners"
	);

	screen.tap(NativeKind::Button, "Admin");

	assert!(!screen.has(&Finder::role(NativeKind::Button, "Billing")));
	assert!(
		screen.waits("Remove bob@example.com"),
		"waits while the role changes"
	);
}

#[test]
fn an_owner_may_change_another_owner() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Members");

	assert!(screen.has(&Finder::role(
		NativeKind::Button,
		"Remove grace@example.com"
	)));

	screen.tap(NativeKind::Pressable, "Role of grace@example.com: Owner");

	assert!(screen.has(&Finder::role(NativeKind::Button, "Owner")));
}

#[test]
fn inviting_someone_waits_while_it_sends() {
	let mut screen = Screen::open(IN_ACME, OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Members");
	assert_eq!(chooser(&screen, "Role").0.as_deref(), Some("Member"));
	assert!(screen.waits("Send invitation"));

	screen
		.tester
		.enter_text(&Finder::label("Email address"), "linus@example.com")
		.expect("the address");
	screen.tap(NativeKind::Button, "Send invitation");

	assert!(screen.waits("Working…"));
}

#[test]
fn a_member_sees_who_is_there_and_nothing_to_manage() {
	let mut screen = Screen::open(Session::In("member"), OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Members");

	assert!(screen.has(&Finder::text("grace@example.com")));
	assert!(!screen.has(&Finder::text("Invite members")));
	assert!(!screen.has(&Finder::text("Pending invitations")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Remove bob@example.com")));
}

#[test]
fn the_apps_own_pages_come_after_members() {
	let mut screen = Screen::open(IN_ACME, || {
		OrganizationProfile::new().page("Billing", |organization| {
			leptoskit_native::components::Text(format!("Billing for {}", organization.slug))
		})
	});
	screen.tap(NativeKind::Button, "Billing");

	assert!(screen.has(&Finder::text("Billing for acme")));
}

#[test]
fn a_role_that_does_not_see_members_has_no_members_page() {
	let mut screen = Screen::open(Session::In("contractor"), || {
		OrganizationProfile::new().page("Billing", |organization| {
			leptoskit_native::components::Text(format!("Invoices of {}", organization.name))
		})
	});

	assert!(!screen.has(&Finder::text("Members")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Leave organization")));

	screen.tap(NativeKind::Button, "Billing");

	assert!(screen.has(&Finder::text("Invoices of Acme Corp")));
}

#[test]
fn the_join_page_shows_the_invitation_above_sign_in() {
	let screen = Screen::open(Session::SignedOut, || JoinOrganization::new(Some(TOKEN)));

	assert!(screen.has(&Finder::text(
		"bill@initech.example invited you to join Initech as an admin."
	)));
	assert!(screen.has(&Finder::text("Sign in as ada@example.com to join.")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Join")));
}

#[test]
fn signed_in_the_join_page_joins() {
	let mut screen = Screen::open(Session::Personal, || JoinOrganization::new(Some(TOKEN)));

	assert_snapshot!(screen.tester.semantics());

	screen.tap(NativeKind::Button, "Join");

	assert!(screen.waits("Working…"));
	assert!(screen.waits("Decline"));
}

#[test]
fn the_join_page_needs_the_link() {
	let screen = Screen::open(Session::Personal, || JoinOrganization::new(Some("  ")));

	assert!(screen.has(&Finder::text(
		"This page needs the link from your invitation email. Open it again from there."
	)));
}

#[test]
fn the_menu_suggests_organizations_the_persons_address_lets_them_join() {
	let mut screen = Screen::open(IN_ACME, OrganizationSwitcher::new);
	screen.open_menu();
	let outline = screen.tester.semantics();
	let at = |name: &str| {
		outline
			.find(name)
			.unwrap_or_else(|| panic!("{name} in {outline}"))
	};
	assert!(at("Initech") < at("Suggestions"));
	assert!(at("Suggestions") < at("Hooli"));
	assert!(at("Umbrella") < at("Create organization"));
	assert!(screen.has(&Finder::text("For people at hooli.example")));

	assert!(screen.has(&Finder::text("Requested")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Request to join")));

	screen.tap(NativeKind::Button, "Request to join");

	assert_eq!(
		screen.button("Request to join").props.enabled,
		Some(false),
		"waits while it asks"
	);
	assert_eq!(screen.button("Globex").props.enabled, Some(false));
}

#[test]
fn an_admin_sees_the_organizations_domains_on_the_general_page() {
	let screen = Screen::open(IN_ACME, OrganizationProfile::new);
	let outline = screen.tester.semantics();
	let at = |name: &str| {
		outline
			.find(name)
			.unwrap_or_else(|| panic!("{name} in {outline}"))
	};
	assert!(at("Organization profile") < at("Verified domains"));
	assert!(at("Verified domains") < at("Leave organization"));

	assert!(screen.has(&Finder::text("Verified by DNS on 2 December 2026")));
	assert!(screen.has(&Finder::text(
		"Another organization verified this domain by DNS, so its setting applies until you \
		 verify it by DNS too."
	)));
	let verified = screen
		.tester
		.find(&Finder::role(
			NativeKind::Pressable,
			"How people at acme.com join: Anyone there can join",
		))
		.expect("acme.com's enrollment");
	assert_eq!(verified.props.enabled, Some(true));
	let unverified = screen
		.tester
		.find(&Finder::role(
			NativeKind::Pressable,
			"How people at acme.org join: Invitation only",
		))
		.expect("acme.org's enrollment");
	assert_eq!(
		unverified.props.enabled,
		Some(false),
		"only invitations until it's verified"
	);
	assert!(
		!screen.has(&Finder::role(NativeKind::Button, "Verify acme.com")),
		"verified by DNS already"
	);
}

#[test]
fn an_admin_changes_how_people_at_a_domain_join() {
	let mut screen = Screen::open(IN_ACME, OrganizationProfile::new);
	screen.tap(
		NativeKind::Pressable,
		"How people at acme.com join: Anyone there can join",
	);

	assert!(screen.has(&Finder::role(NativeKind::Button, "Invitation only")));

	screen.tap(NativeKind::Button, "Anyone there can ask to join");

	assert!(!screen.has(&Finder::role(NativeKind::Button, "Invitation only")));
	assert!(screen.waits("Remove acme.com"), "waits while it changes");
}

#[test]
fn verifying_a_domain_offers_a_code_or_a_dns_record() {
	let mut screen = Screen::open(IN_ACME, OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Verify acme.org");

	assert_snapshot!(screen.tester.semantics());
	assert!(screen.has(&Finder::text("_huddle-challenge.acme.org")));
	assert!(screen.has(&Finder::text("huddle-domain-verification=fedcba9876543210")));
	assert!(screen.waits("Send a code"));

	screen.tap(NativeKind::Button, "Cancel");

	assert!(!screen.has(&Finder::text("_huddle-challenge.acme.org")));

	screen.tap(NativeKind::Button, "Verify acme.org");
	screen
		.tester
		.enter_text(&Finder::label("Email address"), "ada@acme.org")
		.expect("the address");
	screen.tap(NativeKind::Button, "Send a code");

	assert!(screen.waits("Working…"));
	assert!(screen.waits("Check DNS record"));
}

#[test]
fn checking_a_domains_dns_record_waits_while_it_looks() {
	let mut screen = Screen::open(IN_ACME, OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Verify acme.org");
	screen.tap(NativeKind::Button, "Check DNS record");

	assert!(screen.waits("Working…"));
	assert!(screen.waits("Remove acme.org"));
}

#[test]
fn adding_a_domain_waits_while_it_runs() {
	let mut screen = Screen::open(IN_ACME, OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Add domain");

	assert!(screen.waits("Add"));

	screen
		.tester
		.enter_text(&Finder::label("Domain"), "acme.net")
		.expect("the domain");
	screen.tap(NativeKind::Button, "Add");

	assert!(screen.waits("Working…"));
}

#[test]
fn a_member_doesnt_see_the_domains() {
	let screen = Screen::open(Session::In("member"), OrganizationProfile::new);

	assert!(!screen.has(&Finder::text("Verified domains")));
}

#[test]
fn an_admin_answers_requests_to_join() {
	let mut screen = Screen::open(IN_ACME, OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Members");
	let outline = screen.tester.semantics();
	let at = |name: &str| {
		outline
			.find(name)
			.unwrap_or_else(|| panic!("{name} in {outline}"))
	};
	assert!(at("bob@example.com") < at("Requests"));
	assert!(at("Requests") < at("Invite members"));
	assert!(screen.has(&Finder::text("Asked 4 December 2026")));

	screen.tap(NativeKind::Button, "Accept the request from linus@acme.com");

	assert!(screen.waits("Decline the request from linus@acme.com"));
	assert!(screen.waits("Remove bob@example.com"));
}

#[test]
fn a_member_doesnt_see_requests() {
	let mut screen = Screen::open(Session::In("member"), OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Members");

	assert!(!screen.has(&Finder::text("Requests")));
}

#[test]
fn an_owner_sees_single_sign_on_on_the_general_page() {
	let screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	let outline = screen.tester.semantics();
	let at = |name: &str| {
		outline
			.find(name)
			.unwrap_or_else(|| panic!("{name} in {outline}"))
	};
	assert!(at("Verified domains") < at("Single sign-on"));
	assert!(at("Single sign-on") < at("Delete organization"));

	assert!(screen.has(&Finder::text(format!(
		"https://huddle.example/auth/callback/sso-{ACME}"
	))));
	assert!(screen.has(&Finder::text("Okta")));
	assert!(screen.has(&Finder::text("Client ID 0oa1b2c3d4")));
	assert!(screen.has(&Finder::text(
		"People's own two-step verification is asked for too"
	)));
	assert!(screen.has(&Finder::text("For acme.com")));
	assert!(
		!screen.has(&Finder::text(
			"It signs in only people at domains verified by DNS: verify one above first."
		)),
		"acme.com is verified by DNS"
	);
}

#[test]
fn an_admin_doesnt_see_single_sign_on() {
	let screen = Screen::open(IN_ACME, OrganizationProfile::new);

	assert!(screen.has(&Finder::text("Verified domains")));
	assert!(!screen.has(&Finder::text("Single sign-on")));
}

#[test]
fn an_owner_sets_up_single_sign_on() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	let acme: leptoskit_db::Id<leptoskit_auth::Organization> = from(json!(ACME));
	screen.fill(|cache| {
		cache.set_query_data(&client::organization_sso(), acme, from(sso(&[], None)));
	});

	assert!(screen.has(&Finder::text(
		"It signs in only people at domains verified by DNS: verify one above first."
	)));

	screen.tap(NativeKind::Button, "Set up single sign-on");

	assert_snapshot!(screen.tester.semantics());
	assert!(
		screen.waits("Save single sign-on"),
		"it needs a name, an issuer, and a client ID"
	);
	assert!(screen.has(&Finder::text(
		"Leave it empty for a public client, which PKCE protects."
	)));

	for (label, text) in [
		("Provider name", "Okta"),
		("Issuer URL", "https://acme.okta.com"),
		("Client ID", "0oa1b2c3d4"),
	] {
		screen
			.tester
			.enter_text(&Finder::label(label), text)
			.unwrap_or_else(|error| panic!("{label}: {error}"));
	}
	screen.tap(
		NativeKind::Pressable,
		"Two-step verification: Ask for their own too",
	);
	screen.tap(NativeKind::Button, "Trust the provider's");

	assert_eq!(
		chooser(&screen, "Two-step verification").0.as_deref(),
		Some("Trust the provider's")
	);

	screen.tap(NativeKind::Button, "Save single sign-on");

	let saving = screen.button("Save single sign-on");
	assert_eq!(saving.props.aria().busy, Some(true));
	assert!(screen.waits("Cancel"));
}

#[test]
fn single_sign_on_is_tested_before_its_turned_on() {
	let acme: leptoskit_db::Id<leptoskit_auth::Organization> = from(json!(ACME));
	let open = |connection: Value| {
		let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
		screen.fill(|cache| {
			cache.set_query_data(
				&client::organization_sso(),
				acme,
				from(sso(&["acme.com"], Some(&connection))),
			);
		});
		screen
	};
	let mut off = okta();
	off["enabled"] = json!(false);

	// Never tested, while it's off: test it first.
	let mut screen = open(off.clone());
	assert!(screen.has(&Finder::text(
		"Test it before you turn it on: you'll sign in at Okta, as anyone, and come back here. \
		 No one is signed in to this app, and it stays off."
	)));
	screen.tap(NativeKind::Button, "Test single sign-on");
	let testing = screen.button("Test single sign-on");
	assert_eq!(testing.props.aria().busy, Some(true));
	assert!(screen.has(&Finder::text("Working…")));
	assert!(screen.waits("Turn on single sign-on"));

	// It failed: why, as the server says it.
	let mut failed = off.clone();
	failed["last_test"] = json!({
		"tested_at": "2026-12-05T10:00:00Z",
		"error": "the provider refused: invalid_client",
	});
	let screen = open(failed);
	assert!(screen.has(&Finder::text(
		"Tested 5 December 2026: it didn't work, because the provider refused: invalid_client."
	)));

	// It worked, for an address elsewhere, with the provider's second
	// factor: what it sent.
	let mut worked = off;
	worked["last_test"] = json!({
		"tested_at": "2026-12-05T10:00:00Z",
		"email": "bob@other.com",
		"domain_verified": false,
		"subject": "00ubob",
		"mfa": true,
		"claims": ["email", "groups", "name"],
	});
	let screen = open(worked);
	assert!(screen.has(&Finder::text(
		"Tested 5 December 2026: it worked, and signed in bob@other.com. other.com isn't a \
		 domain this organization verified, so addresses there don't sign in through it. The \
		 provider asked for a second factor. It sent email, groups, name."
	)));
	assert!(
		!screen.has(&Finder::text(
			"Test it before you turn it on: you'll sign in at Okta, as anyone, and come back \
			 here. No one is signed in to this app, and it stays off."
		)),
		"once tested, no hint"
	);
}

#[test]
fn an_owner_sees_what_to_enter_for_saml_and_its_certificates() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	let acme: leptoskit_db::Id<leptoskit_auth::Organization> = from(json!(ACME));
	screen.fill(|cache| {
		cache.set_query_data(
			&client::organization_sso(),
			acme,
			from(with_saml(sso(&["acme.com"], Some(&okta_saml())))),
		);
	});

	for text in [
		format!("https://huddle.example/auth/sso/{ACME}/metadata"),
		format!("https://huddle.example/auth/callback/sso-{ACME}"),
		"http://www.okta.com/exk1acme".to_owned(),
		"SAML".to_owned(),
		"The provider's two-step verification counts".to_owned(),
		format!("CN=acme.okta.com, SHA-256 {CURRENT_SHA256}. Expires 28 November 2036."),
		format!(
			"CN=acme.okta.com, SHA-256 {EXPIRING_SHA256}. Expires 20 December 2026: add the \
			 provider's next certificate soon."
		),
		"For acme.com".to_owned(),
	] {
		assert!(screen.says(&text), "{text}");
	}
	assert!(screen.has(&Finder::text("Entity ID (audience)")));
	assert!(
		!screen.has(&Finder::text("Redirect URI")),
		"a SAML provider takes the entity ID and ACS URL instead"
	);
	assert!(
		!screen.has(&Finder::text("Sign-in requests go by form post")),
		"by redirect, as most go"
	);
}

#[test]
fn a_saml_connection_that_posts_its_requests_says_so() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	let acme: leptoskit_db::Id<leptoskit_auth::Organization> = from(json!(ACME));
	let mut google = okta_saml();
	google["name"] = json!("Google Workspace");
	google["sso_binding"] = json!("post");
	screen.fill(|cache| {
		cache.set_query_data(
			&client::organization_sso(),
			acme,
			from(with_saml(sso(&["acme.com"], Some(&google)))),
		);
	});

	assert!(screen.has(&Finder::text("Sign-in requests go by form post")));

	screen.tap(NativeKind::Button, "Edit single sign-on");

	assert!(
		screen.has(&Finder::text("By form post (HTTP POST)")),
		"the form shows how it's saved"
	);
}

#[test]
fn an_owner_sets_up_single_sign_on_over_saml() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	let acme: leptoskit_db::Id<leptoskit_auth::Organization> = from(json!(ACME));
	screen.fill(|cache| {
		cache.set_query_data(
			&client::organization_sso(),
			acme,
			from(with_saml(sso(&["acme.com"], None))),
		);
	});
	screen.tap(NativeKind::Button, "Set up single sign-on");

	assert!(
		screen.has(&Finder::text("Redirect URI")),
		"OpenID Connect first"
	);
	assert!(screen.has(&Finder::label("Client ID")));

	screen.tap(NativeKind::Pressable, "Protocol: OpenID Connect");
	screen.tap(NativeKind::Button, "SAML");

	assert_snapshot!(screen.tester.semantics());
	assert!(!screen.has(&Finder::text("Redirect URI")));
	assert!(!screen.has(&Finder::label("Client ID")));
	assert!(screen.has(&Finder::text("Entity ID (audience)")));
	assert!(screen.waits("Save single sign-on"));

	let enter = |screen: &mut Screen, label: &str, text: &str| {
		screen
			.tester
			.enter_text(&Finder::label(label), text)
			.unwrap_or_else(|error| panic!("{label}: {error}"));
	};
	enter(&mut screen, "Provider name", "Okta");
	enter(
		&mut screen,
		"Identity provider metadata",
		"https://acme.okta.com/app/exk1acme/sso/saml/metadata",
	);

	assert_eq!(
		screen.button("Save single sign-on").props.enabled,
		Some(true),
		"the metadata gives the rest"
	);

	enter(&mut screen, "Identity provider metadata", "");
	enter(
		&mut screen,
		"Identity provider issuer (entity ID)",
		"http://www.okta.com/exk1acme",
	);
	enter(
		&mut screen,
		"Identity provider SSO URL",
		"https://acme.okta.com/app/exk1acme/sso/saml",
	);

	assert!(
		screen.has(&Finder::text("By redirect")),
		"as every identity provider takes them"
	);
	screen.tap(NativeKind::Pressable, "Sign-in requests: By redirect");
	screen.tap(NativeKind::Button, "By form post (HTTP POST)");
	assert!(screen.has(&Finder::text("By form post (HTTP POST)")));

	assert!(
		screen.waits("Save single sign-on"),
		"without metadata, it needs a certificate too"
	);

	enter(
		&mut screen,
		"Signing certificate",
		"-----BEGIN CERTIFICATE-----\nMIIC\n-----END CERTIFICATE-----",
	);
	screen.tap(NativeKind::Button, "Save single sign-on");

	assert_eq!(
		screen.button("Save single sign-on").props.aria().busy,
		Some(true)
	);
}

#[test]
fn editing_a_saml_connection_keeps_its_certificates() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	let acme: leptoskit_db::Id<leptoskit_auth::Organization> = from(json!(ACME));
	screen.fill(|cache| {
		cache.set_query_data(
			&client::organization_sso(),
			acme,
			from(with_saml(sso(&["acme.com"], Some(&okta_saml())))),
		);
	});
	screen.tap(NativeKind::Button, "Edit single sign-on");

	assert!(screen.has(&Finder::text(
		"Leave it empty to keep the certificates saved. When the provider changes keys, give its \
		 old and new certificates together."
	)));
	assert_eq!(
		screen.button("Save single sign-on").props.enabled,
		Some(true),
		"filled in from what's saved"
	);

	screen.tap(NativeKind::Pressable, "Protocol: SAML");
	screen.tap(NativeKind::Button, "OpenID Connect");

	assert!(screen.has(&Finder::text("Redirect URI")));
	assert!(
		screen.waits("Save single sign-on"),
		"OpenID Connect needs its own issuer and client"
	);
	assert!(screen.has(&Finder::text(
		"Leave it empty for a public client, which PKCE protects."
	)));

	screen.tap(NativeKind::Pressable, "Protocol: OpenID Connect");
	screen.tap(NativeKind::Button, "SAML");

	assert_eq!(
		screen.button("Save single sign-on").props.enabled,
		Some(true),
		"back to what's saved"
	);
}

#[test]
fn without_saml_the_form_offers_no_protocol() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Edit single sign-on");

	assert!(screen.has(&Finder::label("Issuer URL")));
	assert!(!screen.has(&Finder::role(NativeKind::Pressable, "Protocol")));
}

#[test]
fn editing_single_sign_on_keeps_the_secret_unless_another_is_typed() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Edit single sign-on");

	assert!(screen.has(&Finder::text("Leave it empty to keep the secret saved.")));
	assert_eq!(
		screen.button("Save single sign-on").props.enabled,
		Some(true),
		"filled in from what's saved"
	);

	screen.tap(NativeKind::Button, "Cancel");

	assert!(!screen.has(&Finder::label("Issuer URL")));
	assert!(screen.has(&Finder::text("Client ID 0oa1b2c3d4")));
}

#[test]
fn turning_single_sign_on_off_waits_while_it_runs() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Turn off single sign-on");

	assert!(screen.waits("Edit single sign-on"));
}

#[test]
fn removing_single_sign_on_asks_first() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	screen.tap(NativeKind::Button, "Remove single sign-on");

	assert!(screen.has(&Finder::text(
		"People at your domains sign in another way after this, such as an emailed code."
	)));

	screen.tap(NativeKind::Button, "Remove single sign-on");

	assert!(screen.waits("Working…"));
	assert!(screen.waits("Edit single sign-on"));
}

/// Fills in Acme's directory sync with `directory`.
fn with_directory(screen: &mut Screen, domains: &[&str], directory: Option<&Value>) {
	let acme: leptoskit_db::Id<leptoskit_auth::Organization> = from(json!(ACME));
	screen.fill(|cache| {
		cache.set_query_data(
			&client::organization_directory(),
			acme,
			from(directory_sync(domains, directory)),
		);
	});
}

/// Acme's sign-in policy, in the cache.
fn with_policy(screen: &mut Screen, policy: leptoskit_auth::OrganizationPolicy) {
	let acme: leptoskit_db::Id<leptoskit_auth::Organization> = from(json!(ACME));
	screen.fill(|cache| cache.set_query_data(&client::organization_policy(), acme, policy));
}

/// A menu button's value, read from its name ("Label: value"), and
/// whether it can be pressed.
fn chooser(screen: &Screen, label: &str) -> (Option<String>, Option<bool>) {
	let outline = screen.tester.semantics();
	let prefix = format!("button \"{label}: ");
	let value = outline
		.lines()
		.find_map(|line| line.trim().strip_prefix(prefix.as_str()))
		.and_then(|rest| rest.split('"').next())
		.map_or_else(|| panic!("{label} in {outline}"), str::to_owned);
	let chooser = screen
		.tester
		.find(&Finder::role(
			NativeKind::Pressable,
			format!("{label}: {value}"),
		))
		.unwrap_or_else(|error| panic!("{label}: {error}"));
	(Some(value), chooser.props.enabled)
}

#[test]
fn an_owner_sets_how_members_sign_in() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	let outline = screen.tester.semantics();
	let at = |name: &str| {
		outline
			.find(name)
			.unwrap_or_else(|| panic!("{name} in {outline}"))
	};
	assert!(at("Single sign-on") < at("Sign-in policy"));
	assert!(at("Sign-in policy") < at("Directory sync"));

	assert_eq!(
		chooser(&screen, "Sign in through").0.as_deref(),
		Some("Any way the app offers")
	);
	assert_eq!(
		chooser(&screen, "Members' two-step verification")
			.0
			.as_deref(),
		Some("Optional")
	);
	assert_eq!(
		chooser(&screen, "Sign in again").0.as_deref(),
		Some("Not asked")
	);
	assert!(screen.has(&Finder::text(
		"Owners can still come in another way with two-step verification, so an identity \
		 provider that breaks can't lock everyone out."
	)));

	screen.tap(NativeKind::Pressable, "Sign in again: Not asked");
	for choice in [
		"Not asked",
		"Every hour",
		"Every 8 hours",
		"Every day",
		"Every week",
		"Every 30 days",
	] {
		assert!(
			screen.has(&Finder::role(NativeKind::Button, choice)),
			"{choice}"
		);
	}
	screen.tap(NativeKind::Button, "Every day");

	let two_step = screen
		.tester
		.find(&Finder::role(
			NativeKind::Pressable,
			"Members' two-step verification: Optional",
		))
		.expect("the two-step menu");
	assert_eq!(
		two_step.props.aria().busy,
		Some(true),
		"waits while it saves"
	);
}

#[test]
fn the_policy_shows_what_it_asks_now() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	with_policy(
		&mut screen,
		leptoskit_auth::OrganizationPolicy {
			require_sso: true,
			require_second_step: true,
			session_hours: Some(12),
		},
	);

	assert_eq!(
		chooser(&screen, "Sign in through").0.as_deref(),
		Some("Okta only")
	);
	assert_eq!(
		chooser(&screen, "Members' two-step verification")
			.0
			.as_deref(),
		Some("Required")
	);
	assert_eq!(
		chooser(&screen, "Sign in again").0.as_deref(),
		Some("Every 12 hours")
	);

	screen.tap(NativeKind::Pressable, "Sign in again: Every 12 hours");
	assert!(
		screen.has(&Finder::role(NativeKind::Button, "Every 12 hours")),
		"hours the menu wouldn't offer stay a choice"
	);
}

#[test]
fn single_sign_on_is_asked_for_only_while_its_on() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	let acme: leptoskit_db::Id<leptoskit_auth::Organization> = from(json!(ACME));
	let mut off = okta();
	off["enabled"] = json!(false);
	screen.fill(|cache| {
		cache.set_query_data(
			&client::organization_sso(),
			acme,
			from(sso(&["acme.com"], Some(&off))),
		);
	});

	assert!(screen.has(&Finder::text("Sign-in policy")));
	assert!(
		!screen
			.tester
			.semantics()
			.contains("button \"Sign in through:")
	);

	with_policy(
		&mut screen,
		leptoskit_auth::OrganizationPolicy {
			require_sso: true,
			..leptoskit_auth::OrganizationPolicy::default()
		},
	);

	assert_eq!(
		chooser(&screen, "Sign in through").0.as_deref(),
		Some("Okta only"),
		"so it can be undone"
	);
	assert!(screen.has(&Finder::text(
		"Single sign-on is off, so this asks nothing until it's on again."
	)));
}

#[test]
fn an_admin_doesnt_see_the_sign_in_policy() {
	let screen = Screen::open(IN_ACME, OrganizationProfile::new);

	assert!(!screen.has(&Finder::text("Sign-in policy")));
}

/// Ada's organizations, where Globex asks `need` of her session.
fn globex_asks(screen: &mut Screen, need: Value) {
	let mut globex = organization(GLOBEX, "globex", "Globex", "member");
	globex["needs"] = need;
	screen.fill(|cache| {
		cache.set_query_data(
			&client::organizations(),
			(),
			from(json!([
				organization(ACME, "acme", "Acme Corp", "admin"),
				globex
			])),
		);
		cache.set_query_data(
			&client::mfa(),
			(),
			from(json!({
				"totp": true,
				"recovery_codes": 8,
				"passkeys": 0,
				"default_factor": null,
			})),
		);
	});
}

#[test]
fn the_menu_says_what_an_organization_asks_and_a_second_step_lets_her_in() {
	let mut screen = Screen::open(IN_ACME, OrganizationSwitcher::new);
	globex_asks(
		&mut screen,
		json!({ "kind": "second_step", "enrolled": true }),
	);
	screen.open_menu();

	let globex = screen.button("Globex");
	assert_eq!(
		globex.props.aria().description.as_deref(),
		Some("Confirm it's you to switch")
	);
	assert!(screen.has(&Finder::text("Confirm it's you to switch")));

	screen.tap(NativeKind::Button, "Globex");

	assert!(screen.has(&Finder::text(
		"Globex asks for two-step verification. Confirm it's you to work in it."
	)));
	assert!(screen.has(&Finder::label(
		"Code from your authenticator app, or a backup code"
	)));
}

#[test]
fn a_second_step_the_account_hasnt_set_up_is_said_in_the_menu() {
	let mut screen = Screen::open(IN_ACME, OrganizationSwitcher::new);
	globex_asks(
		&mut screen,
		json!({ "kind": "second_step", "enrolled": false }),
	);
	screen.open_menu();
	screen.tap(NativeKind::Button, "Globex");

	assert!(screen.has(&Finder::text(
		"Globex asks for two-step verification. Set it up in your account, then switch to it."
	)));
	assert_eq!(
		screen.button("Globex").props.enabled,
		Some(true),
		"nothing ran"
	);
}

#[test]
fn an_organization_that_asks_for_a_recent_sign_in_offers_signing_in_again() {
	let mut screen = Screen::open(IN_ACME, OrganizationSwitcher::new);
	globex_asks(&mut screen, json!({ "kind": "sign_in_again", "hours": 8 }));
	screen.open_menu();

	assert!(screen.has(&Finder::text("Sign in again to switch")));

	screen.tap(NativeKind::Button, "Globex");

	assert!(screen.has(&Finder::text(
		"Globex asks you to sign in again every 8 hours."
	)));
	assert!(screen.has(&Finder::role(
		NativeKind::Button,
		"Sign out to sign in again"
	)));
}

#[test]
fn an_organization_that_asks_for_its_sign_on_goes_there() {
	let mut screen = Screen::open(IN_ACME, OrganizationSwitcher::new);
	globex_asks(
		&mut screen,
		json!({
			"kind": "single_sign_on",
			"provider": format!("sso-{GLOBEX}"),
			"name": "Okta",
		}),
	);
	screen.open_menu();

	assert!(screen.has(&Finder::text("Sign in with Okta to switch")));

	screen.tap(NativeKind::Button, "Globex");

	assert_eq!(
		screen.button("Globex").props.enabled,
		Some(false),
		"waits while it goes"
	);
}

#[test]
fn an_owner_sees_directory_sync_after_single_sign_on() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	with_directory(&mut screen, &["acme.com"], Some(&okta_directory()));
	let outline = screen.tester.semantics();
	let at = |name: &str| {
		outline
			.find(name)
			.unwrap_or_else(|| panic!("{name} in {outline}"))
	};
	assert!(at("Single sign-on") < at("Directory sync"));
	assert!(at("Directory sync") < at("Delete organization"));

	for text in [
		format!("https://huddle.example/auth/scim/{ACME}/v2"),
		"SCIM token".to_owned(),
		"Ends in Qx7w, made 4 December 2026".to_owned(),
		"Last synced 5 December 2026, 08:31 UTC".to_owned(),
		"12 people, 11 active".to_owned(),
	] {
		assert!(screen.says(&text), "{text}");
	}
	assert!(
		!screen.has(&Finder::text(
			"It adds only people at domains verified by DNS: verify one above first."
		)),
		"acme.com is verified by DNS"
	);
	assert!(screen.has(&Finder::role(NativeKind::Button, "Make a new SCIM token")));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Turn off directory sync")));
}

#[test]
fn an_admin_doesnt_see_directory_sync() {
	let screen = Screen::open(IN_ACME, OrganizationProfile::new);

	assert!(screen.has(&Finder::text("Verified domains")));
	assert!(!screen.has(&Finder::text("Directory sync")));
	assert!(
		!screen.has(&Finder::text("IT admin setup")),
		"only those who may set up single sign-on send setup links"
	);
}

#[test]
fn making_the_first_token_waits_while_it_runs() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	with_directory(&mut screen, &[], None);

	assert!(screen.has(&Finder::text(
		"It adds only people at domains verified by DNS: verify one above first."
	)));

	screen.tap(NativeKind::Button, "Make a token");

	let making = screen.button("Working…");
	assert_eq!(making.props.aria().busy, Some(true));
}

#[test]
fn a_new_token_shows_once_until_its_copied() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	// What the server answers with a token made: the token, and the
	// directory it's for.
	let made: leptoskit_auth::DirectoryToken = from(json!({
		"token": "lkscim_c2VjcmV0LXRva2VuLWZvci1hY21l",
		"directory": directory_sync(&["acme.com"], Some(&json!({
			"id": "00000000-0000-4000-8000-0000000000f1",
			"token_hint": "YWNl",
			"token_created_at": "2026-12-05T09:00:00Z",
			"last_used_at": null,
			"users": 0,
			"active_users": 0,
			"created_at": "2026-12-05T09:00:00Z",
		}))),
	}));
	let directory = made.directory.clone();
	screen.fill(|cache| {
		cache.set_query_data(
			&client::organization_directory(),
			from(json!(ACME)),
			directory,
		);
	});
	screen.owner.with(|| {
		screens::organization_profile().directory().show_token(made);
	});
	screen.tester.pump();

	assert_snapshot!(screen.tester.semantics());
	for text in [
		"lkscim_c2VjcmV0LXRva2VuLWZvci1hY21l",
		"Copy the token now: it won't be shown again. Enter it at your identity provider as the \
		 bearer or API token.",
		"Ends in YWNl, made 5 December 2026",
		"Not synced yet",
		"No one synced yet",
	] {
		assert!(screen.says(text), "{text}");
	}

	screen.tap(NativeKind::Button, "I've copied it");
	assert!(!screen.has(&Finder::text("lkscim_c2VjcmV0LXRva2VuLWZvci1hY21l")));
	assert!(screen.says("Ends in YWNl, made 5 December 2026"));
}

#[test]
fn a_new_token_asks_first_and_waits_while_it_runs() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	with_directory(&mut screen, &["acme.com"], Some(&okta_directory()));
	screen.tap(NativeKind::Button, "Make a new SCIM token");

	assert!(screen.has(&Finder::text(
		"The token your identity provider has now stops working as soon as there's a new one: \
		 enter the new one there."
	)));
	assert!(
		!screen.has(&Finder::role(NativeKind::Button, "Turn off directory sync")),
		"one question at a time"
	);

	screen.tap(NativeKind::Button, "New token");

	assert!(screen.waits("Working…"));
	assert!(screen.waits("Cancel"));
}

#[test]
fn turning_directory_sync_off_asks_first() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	with_directory(&mut screen, &["acme.com"], Some(&okta_directory()));
	screen.tap(NativeKind::Button, "Turn off directory sync");

	assert!(screen.has(&Finder::text(
		"Your identity provider can't add or remove anyone after this. Those it added keep their \
		 accounts and their place here."
	)));

	screen.tap(NativeKind::Button, "Cancel");
	assert!(screen.has(&Finder::role(NativeKind::Button, "Make a new SCIM token")));

	screen.tap(NativeKind::Button, "Turn off directory sync");
	screen.tap(NativeKind::Button, "Turn off directory sync");

	let working = screen.button("Working…");
	assert_eq!(working.props.aria().busy, Some(true));
}

#[test]
fn an_owner_chooses_what_their_it_admin_sets_up() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	let outline = screen.tester.semantics();
	let at = |name: &str| {
		outline
			.find(name)
			.unwrap_or_else(|| panic!("{name} in {outline}"))
	};
	assert!(at("Directory sync") < at("IT admin setup"));
	assert!(at("IT admin setup") < at("Leave organization"));

	for part in ["Domains", "Single sign-on", "Directory sync"] {
		let choice = screen
			.tester
			.find(&Finder::role(NativeKind::Pressable, part))
			.unwrap_or_else(|error| panic!("{part}: {error}"));
		assert_eq!(
			choice.props.aria().pressed,
			Some(leptoskit_native::Tristate::True),
			"{part}"
		);
	}

	screen.tap(NativeKind::Pressable, "Domains");
	let domains = screen
		.tester
		.find(&Finder::role(NativeKind::Pressable, "Domains"))
		.expect("the choice");
	assert_eq!(
		domains.props.aria().pressed,
		Some(leptoskit_native::Tristate::False)
	);

	screen
		.tester
		.enter_text(
			&Finder::label("IT admin's email (optional)"),
			"it@contractor.example",
		)
		.expect("the field");
	screen.tap(NativeKind::Button, "Make a link");

	let making = screen.button("Working…");
	assert_eq!(making.props.aria().busy, Some(true));
}

#[test]
fn a_setup_link_needs_something_to_set_up() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);

	for part in ["Domains", "Single sign-on", "Directory sync"] {
		screen.tap(NativeKind::Pressable, part);
	}

	assert_eq!(screen.button("Make a link").props.enabled, Some(false));
}

#[test]
fn a_new_setup_link_shows_once_until_its_copied() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	// What the server answers with a link made and emailed.
	let made: leptoskit_auth::SetupLinkMade = from(json!({
		"link": format!("https://huddle.example/setup?setup={SETUP_TOKEN}"),
		"emailed": true,
		"setup": setup_link(None),
	}));
	let link = made.setup.clone();
	screen.fill(|cache| {
		cache.set_query_data(&client::setup_link(), from(json!(ACME)), Some(link));
	});
	screen.owner.with(|| {
		screens::organization_profile().setup_link().show_link(made);
	});
	screen.tester.pump();

	assert_snapshot!(screen.tester.semantics());
	for text in [
		"We emailed this link to it@contractor.example. You'll only see it here this once.",
		"https://huddle.example/setup?setup=lksetup_a-token-from-the-setup-link",
		"For it@contractor.example, who hasn't opened it yet",
		"Sets up single sign-on and directory sync; works until 12 December 2026",
	] {
		assert!(screen.says(text), "{text}");
	}
	assert!(
		!screen.has(&Finder::role(NativeKind::Button, "Make a link")),
		"one link at a time"
	);

	screen.tap(NativeKind::Button, "I've copied it");
	assert!(!screen.has(&Finder::text(
		"https://huddle.example/setup?setup=lksetup_a-token-from-the-setup-link"
	)));
	assert!(screen.has(&Finder::text(
		"For it@contractor.example, who hasn't opened it yet"
	)));
}

#[test]
fn an_owner_sees_who_opened_the_setup_link_and_ends_it() {
	let mut screen = Screen::open(Session::In("owner"), OrganizationProfile::new);
	screen.fill(|cache| {
		cache.set_query_data(
			&client::setup_link(),
			from(json!(ACME)),
			Some(from(setup_link(Some("it@contractor.example")))),
		);
	});

	assert!(screen.has(&Finder::text("Opened")));
	assert!(screen.has(&Finder::text(
		"Opened by it@contractor.example on 5 December 2026"
	)));

	screen.tap(NativeKind::Button, "End the setup link");

	let ending = screen.button("End the setup link");
	assert!(screen.has(&Finder::text("Working…")));
	assert_eq!(ending.props.aria().busy, Some(true));
}

#[test]
fn the_setup_page_shows_the_link_above_sign_in() {
	let screen = Screen::open(Session::SignedOut, || {
		OrganizationSetup::new(Some(SETUP_TOKEN))
	});

	assert!(screen.has(&Finder::text(
		"grace@example.com asked you to set up single sign-on and directory sync for Acme Corp."
	)));
	assert!(screen.has(&Finder::text("Sign in as it@contractor.example to start.")));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Start")));
}

#[test]
fn signed_in_the_setup_page_starts() {
	let mut screen = Screen::open(Session::Personal, || {
		OrganizationSetup::new(Some(SETUP_TOKEN))
	});

	assert_snapshot!(screen.tester.semantics());

	screen.tap(NativeKind::Button, "Start");

	let starting = screen.button("Working…");
	assert_eq!(starting.props.aria().busy, Some(true));
}

#[test]
fn the_setup_page_says_when_someone_else_opened_the_link() {
	let mut screen = Screen::open(Session::Personal, || {
		OrganizationSetup::new(Some(SETUP_TOKEN))
	});
	screen.fill(|cache| {
		cache.set_query_data(
			&client::setup_invitation(),
			SETUP_TOKEN.to_owned(),
			from(setup_invitation(&json!({ "sso": true }), true, None)),
		);
	});

	assert!(screen.has(&Finder::text(
		"Someone else opened this setup link. Ask whoever sent it for a new one."
	)));
	assert!(!screen.has(&Finder::role(NativeKind::Button, "Start")));
}

#[test]
fn the_setup_page_needs_the_link() {
	let screen = Screen::open(Session::Personal, || OrganizationSetup::new(None));

	assert!(screen.has(&Finder::text(
		"This page needs the setup link you were sent. Open it again from there."
	)));
}

/// The setup page, once the signed-in person opened the link for Acme's
/// domains and single sign-on.
fn setting_up() -> Screen {
	let mut screen = Screen::open(Session::Personal, || {
		OrganizationSetup::new(Some(SETUP_TOKEN))
	});
	screen.fill(|cache| {
		cache.set_query_data(
			&client::setup_invitation(),
			SETUP_TOKEN.to_owned(),
			from(setup_invitation(
				&json!({ "domains": true, "sso": true, "directory": false }),
				true,
				Some(&setup_access()),
			)),
		);
	});
	screen
}

#[test]
fn an_it_admin_sets_up_only_what_the_link_covers() {
	let screen = setting_up();

	assert_snapshot!(screen.tester.semantics());
	assert!(screen.has(&Finder::text("Set up Acme Corp")));
	assert!(screen.has(&Finder::text(
		"You can set things up until 12 December 2026."
	)));
	assert!(screen.has(&Finder::text("Verified domains")));
	assert!(screen.has(&Finder::text("Single sign-on")));
	assert!(
		!screen.has(&Finder::text("Directory sync")),
		"the link doesn't cover it"
	);
	assert!(!screen.has(&Finder::text("IT admin setup")));
	// They prove domains, but only members remove them or choose who
	// joins.
	assert!(screen.has(&Finder::role(NativeKind::Button, "Verify acme.org")));

	assert!(!screen.has(&Finder::role(NativeKind::Button, "Remove acme.com")));
	assert!(!screen.has(&Finder::role(
		NativeKind::Pressable,
		"How people at acme.com join"
	)));
	assert!(screen.has(&Finder::role(NativeKind::Button, "Edit single sign-on")));
}

#[test]
fn saying_done_ends_the_link() {
	let mut screen = setting_up();
	screen.tap(NativeKind::Button, "I'm done");

	let finishing = screen.button("Working…");
	assert_eq!(finishing.props.aria().busy, Some(true));

	screen.owner.with(|| {
		screens::organization_setup().show_finished("Acme Corp");
	});
	screen.tester.pump();

	assert!(screen.has(&Finder::text(
		"You're done setting up Acme Corp. The link has stopped working."
	)));
	assert!(!screen.has(&Finder::text("Verified domains")));
}
