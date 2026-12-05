//! The Users area end to end: the admin asks the main site for `operate`,
//! keeps the operator's token, and reaches the main site's accounts with it,
//! as one of its operators.

mod support;

use axum::http::StatusCode;
use leptoskit_db::Id;
use serde_json::json;
use support::*;

/// Replaces what changes between runs: account ids, dates and clock times.
fn redact(text: &str, ids: &[(&str, &str)]) -> String {
	let mut text = text.to_owned();

	for (id, name) in ids {
		text = text.replace(id, name);
	}

	let today = leptoskit_admin_pages::analytics::format::date(&leptoskit_db::now());
	text = text.replace(&today, "<today>");
	// How long ago, which a slow run can push past `now`.
	text = text.replace("used now", "used <ago>");

	for seconds in 5..60 {
		text = text.replace(&format!("used {seconds}s ago"), "used <ago>");
	}

	let chars: Vec<char> = text.chars().collect();
	let mut out = String::with_capacity(text.len());
	let mut index = 0;

	while index < chars.len() {
		let clock = index + 5 <= chars.len()
			&& chars[index].is_ascii_digit()
			&& chars[index + 1].is_ascii_digit()
			&& chars[index + 2] == ':'
			&& chars[index + 3].is_ascii_digit()
			&& chars[index + 4].is_ascii_digit();

		if clock {
			out.push_str("<hh:mm>");
			index += 5;
		} else {
			out.push(chars[index]);
			index += 1;
		}
	}

	out
}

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

#[tokio::test]
async fn the_users_area_says_how_to_turn_it_on() {
	let world = world().await;
	let mut ada = world.ada().await;
	let response = ada.get(&world.admin, ADMIN, &format!("{BASE}/users")).await;
	assert_eq!(response.status(), StatusCode::OK);
	let html = text(response).await;
	assert!(html.contains("users-not-configured"), "{html}");
	assert!(html.contains("operate"), "{html}");

	// An action can't reach the main site either.
	let grace = account(&world, "ada").await;
	let refused = ada
		.post_json(
			&world.admin,
			ADMIN,
			&format!("{BASE}/api/users/{grace}/unlock"),
			json!({}),
		)
		.await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	assert_eq!(json_body(refused).await["error"], "not_configured");
}

#[tokio::test]
async fn operators_find_accounts_and_open_one() {
	let (world, mut ada, _) = operating().await;
	let grace = account(&world, "grace").await;
	let ada_id = account(&world, "ada").await;
	let ids = [
		(grace.to_string(), "<grace>"),
		(ada_id.to_string(), "<ada>"),
	];
	let ids: Vec<(&str, &str)> = ids.iter().map(|(id, name)| (id.as_str(), *name)).collect();

	let list = ada
		.get(&world.admin, ADMIN, &format!("{BASE}/users?q=grace"))
		.await;
	assert_eq!(list.status(), StatusCode::OK);
	let html = text(list).await;
	insta::assert_snapshot!(
		"users_search",
		redact(&regions(&outline(&html), &["main"]), &ids)
	);

	let page = ada
		.get(&world.admin, ADMIN, &format!("{BASE}/users/{grace}"))
		.await;
	assert_eq!(page.status(), StatusCode::OK);
	let html = text(page).await;
	insta::assert_snapshot!(
		"user_page",
		redact(&regions(&outline(&html), &["main"]), &ids)
	);
	// Its buttons ask first, through the sheet the page carries.
	assert!(html.contains("confirm-sheet"), "{html}");

	// An operator's own page offers nothing to do.
	let html = text(
		ada.get(&world.admin, ADMIN, &format!("{BASE}/users/{ada_id}"))
			.await,
	)
	.await;
	assert!(html.contains("An operator"), "{html}");
	assert!(!html.contains("user-disable"), "{html}");

	// Someone who isn't there is a 404, as any admin page is.
	let nobody = ada
		.get(
			&world.admin,
			ADMIN,
			&format!("{BASE}/users/{}", Id::<leptoskit_auth::Account>::new()),
		)
		.await;
	assert_eq!(nobody.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn support_disables_an_account_for_a_while_and_enables_it() {
	let (world, mut ada, mut grace) = operating().await;
	let id = account(&world, "grace").await;

	// A reason is needed.
	let without = ada
		.post_json(
			&world.admin,
			ADMIN,
			&format!("{BASE}/api/users/{id}/disable"),
			json!({ "reason": " ", "days": 7 }),
		)
		.await;
	assert_eq!(without.status(), StatusCode::BAD_REQUEST);

	let disabled = ada
		.post_json(
			&world.admin,
			ADMIN,
			&format!("{BASE}/api/users/{id}/disable"),
			json!({ "reason": "chargeback", "days": 7 }),
		)
		.await;
	assert_eq!(disabled.status(), StatusCode::OK);
	assert_eq!(
		json_body(disabled).await["href"],
		format!("{BASE}/users/{id}")
	);

	// Grace is signed out at the main site, and the page says why and for
	// how long.
	let session = json_body(grace.get(&world.notes, NOTES, "/auth/session").await).await;
	assert!(session["session"].is_null(), "{session}");
	let html = text(
		ada.get(&world.admin, ADMIN, &format!("{BASE}/users/{id}"))
			.await,
	)
	.await;
	assert!(html.contains("chargeback"), "{html}");
	assert!(html.contains("Disabled until"), "{html}");
	assert!(html.contains("user-enable"), "{html}");
	assert!(html.contains("by support"), "{html}");

	let enabled = ada
		.post_json(
			&world.admin,
			ADMIN,
			&format!("{BASE}/api/users/{id}/enable"),
			json!({}),
		)
		.await;
	assert_eq!(enabled.status(), StatusCode::OK);
	let html = text(
		ada.get(&world.admin, ADMIN, &format!("{BASE}/users/{id}"))
			.await,
	)
	.await;
	assert!(!html.contains("Disabled until"), "{html}");
	assert!(html.contains("user-disable"), "{html}");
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
	let page = ada
		.get(&world.admin, ADMIN, &format!("{BASE}/users/{id}"))
		.await;
	assert_eq!(page.status(), StatusCode::OK);

	// Changing asks for a fresh sign-in, which comes back to the page.
	let refused = ada
		.post_json(
			&world.admin,
			ADMIN,
			&format!("{BASE}/api/users/{id}/disable"),
			json!({ "reason": "spam" }),
		)
		.await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	let body = json_body(refused).await;
	assert_eq!(body["error"], "fresh_sign_in");
	assert_eq!(
		body["sign_in"].as_str(),
		world
			.handle
			.fresh_sign_in_path(&format!("{BASE}/users/{id}"))
			.as_deref()
	);
}

#[tokio::test]
async fn support_signs_in_as_someone_from_the_admin() {
	let (world, mut ada, _) = operating().await;
	let id = account(&world, "grace").await;
	let answer = ada
		.post_json(
			&world.admin,
			ADMIN,
			&format!("{BASE}/api/users/{id}/impersonate"),
			json!({}),
		)
		.await;
	assert_eq!(answer.status(), StatusCode::OK);
	let href = json_body(answer).await["href"].as_str().unwrap().to_owned();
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
async fn deleting_takes_the_accounts_name() {
	let (world, mut ada, _) = operating().await;
	let id = account(&world, "grace").await;
	let path = format!("{BASE}/api/users/{id}/delete");

	let wrong = ada
		.post_json(&world.admin, ADMIN, &path, json!({ "confirm": "grace" }))
		.await;
	assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
	assert!(
		json_body(wrong).await["message"]
			.as_str()
			.unwrap()
			.contains("grace@example.com")
	);

	let deleted = ada
		.post_json(
			&world.admin,
			ADMIN,
			&path,
			json!({ "confirm": "grace@example.com" }),
		)
		.await;
	assert_eq!(deleted.status(), StatusCode::OK);
	assert_eq!(json_body(deleted).await["href"], format!("{BASE}/users"));
	let gone = ada
		.get(&world.admin, ADMIN, &format!("{BASE}/users/{id}"))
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
			&format!("{BASE}/api/users/{id}/disable"),
			json!({ "reason": "testing" }),
		)
		.await;
	assert_eq!(refused.status(), StatusCode::CONFLICT);
	let message = json_body(refused).await["message"]
		.as_str()
		.unwrap()
		.to_owned();
	assert!(message.ends_with("Nothing changed."), "{message}");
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
}
