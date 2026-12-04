#![cfg(not(target_arch = "wasm32"))]

//! The module a plain `leptoskit generate auth` writes mounts the drop-in
//! screens: the sign-in screen to someone signed out, and the app under a
//! bar with the user button to someone signed in. With no server to reach,
//! the session is seeded the way a server render would have left it.

use std::time::Duration;

use auth_pages_example::mounted;
use leptoskit::auth::PublicSession;
use leptoskit::native::NativeKind;
use leptoskit::prelude::Element;
use leptoskit::prelude::Text;
use leptoskit::query::NetworkMode;
use leptoskit::query::QueryClient;
use leptoskit::query::QueryDefaults;
use leptoskit::query::RefetchOn;
use leptoskit::query::RetryPolicy;
use leptoskit::query::StaleTime;
use leptoskit::reactive::Executor;
use leptoskit::reactive::Owner;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;

fn session() -> PublicSession {
	let now = chrono::Utc::now();
	serde_json::from_value(serde_json::json!({
		"id": "00000000-0000-4000-8000-000000000001",
		"account_id": "00000000-0000-4000-8000-000000000002",
		"aal": "aal1",
		"authenticated_at": now,
		"mfa_at": null,
		"last_seen_at": now,
		"idle_expires_at": now,
		"expires_at": now,
		"device": "This laptop",
		"revoked_at": null,
		"created_at": now,
	}))
	.unwrap()
}

/// Provides the mounted screens over a cache whose session query says
/// whether someone is `signed_in`, and draws `draw` once reads settle.
async fn show(signed_in: bool, draw: impl Fn() -> Element + 'static) -> WidgetTester {
	Executor::init_tokio();
	let owner = Owner::new();
	let cache = owner.with(|| {
		let cache = QueryClient::new().with_defaults(
			QueryDefaults::new()
				.with_retry(RetryPolicy::Never)
				.with_refetch_on_window_focus(RefetchOn::Never)
				.with_refetch_on_reconnect(RefetchOn::Never)
				.with_network_mode(NetworkMode::Always)
				.with_stale_time(StaleTime::Static),
		);
		cache.provide();
		cache.set_query_data(
			&leptoskit::auth::client::session(),
			(),
			signed_in.then(session),
		);
		mounted::provide();
		cache
	});
	let drawing = owner.clone();
	let mut tester = WidgetTester::new(move || drawing.with(&draw), 800.0, 800.0).unwrap();

	for round in 0..50 {
		Executor::tick().await;
		tokio::time::sleep(Duration::from_millis(2)).await;
		tester.pump();

		if round >= 5 && cache.fetching_count() == 0 && cache.mutating_count() == 0 {
			break;
		}
	}

	tester
}

fn home() -> Element {
	Text("Your notes")
}

#[tokio::test(flavor = "current_thread")]
async fn someone_signed_out_sees_the_sign_in_screen() {
	tokio::task::LocalSet::new()
		.run_until(async {
			let tester = show(false, || mounted::screens().gate(home)).await;
			let outline = tester.semantics();

			assert!(outline.contains("heading(1) \"Sign in\""), "{outline}");
			assert!(
				!tester
					.find_all(&Finder::role(NativeKind::Button, "Continue"))
					.is_empty(),
				"{outline}"
			);
			assert!(!outline.contains("Your notes"), "{outline}");
		})
		.await;
}

#[tokio::test(flavor = "current_thread")]
async fn someone_signed_in_sees_the_app_under_the_user_button() {
	tokio::task::LocalSet::new()
		.run_until(async {
			let tester = show(true, || mounted::screens().gate(home)).await;
			let outline = tester.semantics();

			assert!(outline.contains("Your notes"), "{outline}");
			assert!(
				!tester
					.find_all(&Finder::role(NativeKind::Pressable, "Account menu"))
					.is_empty(),
				"{outline}"
			);
		})
		.await;
}

#[tokio::test(flavor = "current_thread")]
async fn the_account_page_needs_someone_signed_in() {
	tokio::task::LocalSet::new()
		.run_until(async {
			let signed_in = show(true, || mounted::screens().account()).await;
			assert!(
				signed_in.semantics().contains("heading(1) \"Account\""),
				"{}",
				signed_in.semantics()
			);

			let signed_out = show(false, || mounted::screens().account()).await;
			assert!(
				signed_out
					.semantics()
					.contains("Sign in to manage your account."),
				"{}",
				signed_out.semantics()
			);
		})
		.await;
}

#[tokio::test(flavor = "current_thread")]
async fn idp_mounts_the_drop_in_consent_device_and_sign_in_pages() {
	use auth_pages_example::mounted_consent;
	use auth_pages_example::mounted_device;
	use auth_pages_example::mounted_sign_in_idp;

	tokio::task::LocalSet::new()
		.run_until(async {
			let consent = show(true, || {
				mounted_consent::page(&mounted_consent::Consent { request: None })
			})
			.await;
			assert!(
				consent
					.semantics()
					.contains("This page needs the request an app sent you here with."),
				"{}",
				consent.semantics()
			);

			let device = show(true, || {
				mounted_device::page(&mounted_device::Device { user_code: None })
			})
			.await;
			assert!(
				device.semantics().contains("Connect a device"),
				"{}",
				device.semantics()
			);

			// Someone already signed in is asked before going back.
			let sign_in = show(true, || {
				mounted_sign_in_idp::page(&mounted_sign_in_idp::SignIn {
					return_to: Some("/oauth/authorize?client_id=partner".to_owned()),
				})
			})
			.await;
			assert!(
				!sign_in
					.find_all(&Finder::role(NativeKind::Button, "Sign in as someone else"))
					.is_empty(),
				"{}",
				sign_in.semantics()
			);
		})
		.await;
}
