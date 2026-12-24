//! The Users area end to end: the admin asks the main site for `operate`,
//! keeps the operator's token, and passes the operator screens' calls on to
//! the main site's accounts with it, as one of its operators.

mod support;

use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use leptoskit_db::Id;
use serde_json::json;
use support::*;

/// The main site's account for `name`.
async fn account(world: &World, name: &str) -> Id<leptoskit_auth::Account> {
	User::query()
		.filter(|user| user.name.eq(name.to_owned()))
		.first(&world.notes_db.system("test: who"))
		.await
		.unwrap()
		.unwrap()
		.id
}

/// Both sites, the admin asking for `operate`, and Grace, who has an
/// account at the main site and is signed in there.
async fn operating() -> (World, Browser, Browser) {
	let world = world_operating(None, false, true, |admin| admin).await;
	let ada = world.ada().await;
	let mut grace = Browser::default();
	world.notes_sign_in(&mut grace, "grace@example.com").await;
	(world, ada, grace)
}

/// The admin's route for the main site's operator `path`.
fn operator(path: &str) -> String {
	format!("{BASE}/api/operator/{path}")
}

#[tokio::test]
async fn the_users_area_says_how_to_turn_it_on() {
	let world = world().await;
	let mut ada = world.ada().await;

	for page in ["/users", "/organizations"] {
		let response = ada.get(&world.admin, ADMIN, &format!("{BASE}{page}")).await;
		assert_eq!(response.status(), StatusCode::OK);
		let html = text(response).await;
		assert!(html.contains("users-not-configured"), "{html}");
		assert!(html.contains("operate"), "{html}");
	}

	// The screens' calls can't reach the main site either.
	let grace = account(&world, "ada").await;
	let refused = ada
		.post_json(
			&world.admin,
			ADMIN,
			&operator(&format!("accounts/{grace}/unlock")),
			json!({}),
		)
		.await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	assert_eq!(json_body(refused).await["error"], "not_configured");
}

#[tokio::test]
async fn the_pages_hold_the_operator_screens() {
	let (world, mut ada, _) = operating().await;
	let grace = account(&world, "grace").await;

	for (page, title) in [
		("/users".to_owned(), "Users"),
		(format!("/users/{grace}"), "User"),
		("/organizations".to_owned(), "Organizations"),
		(
			format!(
				"/organizations/{}",
				Id::<leptoskit_auth::Organization>::new()
			),
			"Organization",
		),
	] {
		let response = ada.get(&world.admin, ADMIN, &format!("{BASE}{page}")).await;
		assert_eq!(response.status(), StatusCode::OK, "{page}");
		let html = text(response).await;
		assert!(html.contains("data-testid=\"users\""), "{page}: {html}");
		assert!(
			html.contains(&format!("<title>{title} · ")),
			"{page}: {html}"
		);
		assert!(!html.contains("users-not-configured"), "{page}: {html}");
	}

	// An address whose ID isn't one is a 404, as any admin page is.
	for page in ["/users/nobody", "/organizations/nothing"] {
		let response = ada.get(&world.admin, ADMIN, &format!("{BASE}{page}")).await;
		assert_eq!(response.status(), StatusCode::NOT_FOUND, "{page}");
	}
}

#[tokio::test]
async fn operators_read_the_main_site_through_the_admin() {
	let (world, mut ada, _) = operating().await;
	let grace = account(&world, "grace").await;

	let found = ada
		.get(&world.admin, ADMIN, &operator("accounts?q=grace"))
		.await;
	assert_eq!(found.status(), StatusCode::OK);
	let found = json_body(found).await;
	assert_eq!(found[0]["id"], grace.to_string(), "{found}");
	assert_eq!(found[0]["email"], "grace@example.com", "{found}");

	let overview = json_body(
		ada.get(&world.admin, ADMIN, &operator(&format!("accounts/{grace}")))
			.await,
	)
	.await;
	assert_eq!(overview["emails"][0]["email"], "grace@example.com");

	let summary = json_body(ada.get(&world.admin, ADMIN, &operator("summary")).await).await;
	assert!(summary["accounts"].as_u64() >= Some(2), "{summary}");

	// The notes app has no organizations, and its Organizations page says
	// so.
	assert_eq!(summary["organizations"], false, "{summary}");
	let html = text(
		ada.get(&world.admin, ADMIN, &format!("{BASE}/organizations"))
			.await,
	)
	.await;
	assert!(html.contains("users-no-organizations"), "{html}");

	// The main site's own answers pass back as they came.
	let nobody = ada
		.get(
			&world.admin,
			ADMIN,
			&operator(&format!(
				"accounts/{}",
				Id::<leptoskit_auth::Account>::new()
			)),
		)
		.await;
	assert_eq!(nobody.status(), StatusCode::NOT_FOUND);
	assert_eq!(json_body(nobody).await["error"], "not_found");
}

#[tokio::test]
async fn support_disables_an_account_for_a_while_and_enables_it() {
	let (world, mut ada, mut grace) = operating().await;
	let id = account(&world, "grace").await;

	let disabled = ada
		.post_json(
			&world.admin,
			ADMIN,
			&operator(&format!("accounts/{id}/disable")),
			json!({ "reason": "chargeback", "until": null }),
		)
		.await;
	assert!(disabled.status().is_success(), "{disabled:?}");

	// Grace is signed out at the main site, and her account says why.
	let session = json_body(grace.get(&world.notes, NOTES, "/auth/session").await).await;
	assert!(session["session"].is_null(), "{session}");
	let overview = json_body(
		ada.get(&world.admin, ADMIN, &operator(&format!("accounts/{id}")))
			.await,
	)
	.await;
	assert_eq!(overview["disabled"]["reason"], "chargeback", "{overview}");

	let enabled = ada
		.post_json(
			&world.admin,
			ADMIN,
			&operator(&format!("accounts/{id}/enable")),
			json!({}),
		)
		.await;
	assert!(enabled.status().is_success(), "{enabled:?}");
	let overview = json_body(
		ada.get(&world.admin, ADMIN, &operator(&format!("accounts/{id}")))
			.await,
	)
	.await;
	assert!(overview["disabled"].is_null(), "{overview}");
}

#[tokio::test]
async fn changes_need_a_sign_in_from_the_last_five_minutes() {
	let world = world_operating(None, false, true, |admin| admin).await;
	let mut grace = Browser::default();
	world.notes_sign_in(&mut grace, "grace@example.com").await;
	let mut ada = Browser::default();
	world.notes_sign_in(&mut ada, "ada@example.com").await;
	world.promote("ada").await;
	world.notes_signed_in_ago(10).await;
	world.continue_with_notes(&mut ada).await;

	let id = account(&world, "grace").await;

	// Reading is fine.
	let read = ada
		.get(&world.admin, ADMIN, &operator(&format!("accounts/{id}")))
		.await;
	assert_eq!(read.status(), StatusCode::OK);

	// Changing asks to sign in again, which the screens send the person to
	// do at the main site.
	let refused = ada
		.post_json(
			&world.admin,
			ADMIN,
			&operator(&format!("accounts/{id}/disable")),
			json!({ "reason": "spam" }),
		)
		.await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	assert_eq!(json_body(refused).await["error"], "reauthenticate");
}

#[tokio::test]
async fn changes_come_only_from_the_admins_own_pages() {
	let (world, mut ada, _) = operating().await;
	let id = account(&world, "grace").await;
	let request = Request::post(operator(&format!("accounts/{id}/unlock")))
		.header(header::ORIGIN, "https://elsewhere.example");
	let refused = ada.send(&world.admin, ADMIN, request, Body::empty()).await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	assert_eq!(json_body(refused).await["error"], "forbidden");
}

#[tokio::test]
async fn only_the_operator_routes_are_passed_on() {
	let (world, mut ada, _) = operating().await;

	for path in ["accounts%2F..%2F..%2Fsession", "accounts/x%20y"] {
		let refused = ada.get(&world.admin, ADMIN, &operator(path)).await;
		assert_eq!(refused.status(), StatusCode::NOT_FOUND, "{path}");
		assert_eq!(json_body(refused).await["error"], "not_found", "{path}");
	}

	// Signed out, nothing is.
	let mut stranger = Browser::default();
	let refused = stranger
		.get(&world.admin, ADMIN, &operator("accounts"))
		.await;
	assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn support_signs_in_as_someone_from_the_admin() {
	let (world, mut ada, _) = operating().await;
	let id = account(&world, "grace").await;
	let answer = ada
		.post_json(
			&world.admin,
			ADMIN,
			&operator(&format!("accounts/{id}/impersonate")),
			json!({}),
		)
		.await;
	assert_eq!(answer.status(), StatusCode::OK);
	let href = json_body(answer).await["url"].as_str().unwrap().to_owned();
	assert!(
		href.starts_with(&format!("{NOTES}/auth/impersonate?token=")),
		"{href}"
	);

	// Ada's own browser, signed in at the main site, follows it.
	let path = href.strip_prefix(NOTES).unwrap();
	let followed = ada.get(&world.notes, NOTES, path).await;
	assert_eq!(followed.status(), StatusCode::SEE_OTHER);
	let session = json_body(ada.get(&world.notes, NOTES, "/auth/session").await).await;
	assert_eq!(session["impersonated"], true, "{session}");
	assert_eq!(
		session["session"]["account_id"],
		id.to_string(),
		"{session}"
	);
}

#[tokio::test]
async fn deleting_an_account_takes_it_away() {
	let (world, mut ada, _) = operating().await;
	let id = account(&world, "grace").await;
	let deleted = ada
		.post_json(
			&world.admin,
			ADMIN,
			&operator(&format!("accounts/{id}/delete")),
			json!({}),
		)
		.await;
	assert!(deleted.status().is_success(), "{deleted:?}");
	let gone = ada
		.get(&world.admin, ADMIN, &operator(&format!("accounts/{id}")))
		.await;
	assert_eq!(gone.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn operators_accounts_are_left_alone() {
	let (world, mut ada, _) = operating().await;
	world.promote("grace").await;
	let id = account(&world, "grace").await;
	let refused = ada
		.post_json(
			&world.admin,
			ADMIN,
			&operator(&format!("accounts/{id}/disable")),
			json!({ "reason": "testing" }),
		)
		.await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	assert_eq!(json_body(refused).await["error"], "operator_refused");
}

#[tokio::test]
async fn without_a_token_the_page_asks_to_sign_in_again() {
	let (world, mut ada, _) = operating().await;
	{
		use leptoskit_db::Connection as _;

		world
			.admin_db
			.system("test: forget the main site's tokens")
			.execute(leptoskit_db::Statement {
				sql: "DELETE FROM auth_provider_tokens".into(),
				args: Vec::new(),
			})
			.await
			.unwrap();
	}

	let html = text(ada.get(&world.admin, ADMIN, &format!("{BASE}/users")).await).await;
	assert!(html.contains("users-sign-in-again"), "{html}");
	assert!(html.contains("/sign-in/fresh?return_to="), "{html}");

	let refused = ada.get(&world.admin, ADMIN, &operator("accounts")).await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	assert_eq!(json_body(refused).await["error"], "reauthenticate");
}
