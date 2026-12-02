//! The admin's Messaging area against the real notifications service: the
//! page before the admin is connected, when the service doesn't answer, and
//! once it does, read as the app with the service's token, which never
//! reaches a page; who may see it; and the roles each capability needs.

mod support;

use axum::http::StatusCode;
use leptoskit_admin::NotificationCapability;
use leptoskit_admin::NotificationRoles;
use leptoskit_admin::SendAudience;
use support::*;

async fn page(world: &World, browser: &mut Browser, path: &str) -> (StatusCode, String) {
	let response = browser.get(&world.admin, ADMIN, path).await;
	let status = response.status();
	(status, text(response).await)
}

/// The page's content, without the shell, with the port the system gave a
/// test service written as `<port>`.
fn screen(html: &str, url: Option<&str>) -> String {
	let outline = regions(&outline(html), &["main", "drawer-aside"]);

	match url.and_then(|url| url.rsplit_once(':')) {
		Some((_, port)) => outline.replace(&format!(":{port}"), ":<port>"),
		None => outline,
	}
}

fn notifications_path() -> String {
	format!("{BASE}/notifications")
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_service_the_page_names_what_to_set() {
	let world = world().await;
	let mut ada = world.ada().await;

	let (status, html) = page(&world, &mut ada, &notifications_path()).await;
	assert_eq!(status, StatusCode::OK);
	assert!(
		html.contains("data-testid=\"notifications-not-configured\""),
		"{html}"
	);
	assert!(
		html.contains("LEPTOSKIT_SERVICE_NOTIFICATIONS_URL"),
		"{html}"
	);
	assert!(
		html.contains("LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN"),
		"{html}"
	);
	insta::assert_snapshot!("not_configured", screen(&html, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_that_doesnt_answer_is_said_so() {
	// A port something listened on a moment ago, and nothing does now.
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let url = format!("http://{}", listener.local_addr().unwrap());
	drop(listener);
	let world = world_with_notifications(
		Some(leptoskit_admin::NotificationsService::new(
			url.clone(),
			NOTIFICATIONS_TOKEN,
		)),
		None,
	)
	.await;
	let mut ada = world.ada().await;

	let (status, html) = page(&world, &mut ada, &notifications_path()).await;
	assert_eq!(status, StatusCode::OK);
	assert!(
		html.contains("data-testid=\"notifications-unreachable\""),
		"{html}"
	);
	assert!(!html.contains(NOTIFICATIONS_TOKEN), "the token stays home");
	insta::assert_snapshot!("unreachable", screen(&html, Some(&url)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_token_is_refused_and_the_page_says_which_to_set() {
	let notifications = notifications_service().await;
	let world =
		world_with_notifications(Some(notifications.connection("not-the-token")), None).await;
	let mut ada = world.ada().await;

	let (status, html) = page(&world, &mut ada, &notifications_path()).await;
	assert_eq!(status, StatusCode::OK);
	assert!(
		html.contains("data-testid=\"notifications-unreachable\""),
		"{html}"
	);
	assert!(
		html.contains("refused the admin&#39;s token")
			|| html.contains("refused the admin's token"),
		"{html}"
	);
	assert!(
		html.contains("LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN"),
		"{html}"
	);
	assert!(!html.contains("not-the-token"), "the token stays home");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_reads_the_service_as_the_app() {
	let notifications = notifications_service().await;
	notifications.seed().await;
	let world =
		world_with_notifications(Some(notifications.connection(NOTIFICATIONS_TOKEN)), None).await;
	let mut ada = world.ada().await;

	let (status, html) = page(&world, &mut ada, &notifications_path()).await;
	assert_eq!(status, StatusCode::OK);
	assert!(html.contains("data-testid=\"notifications\""), "{html}");
	insta::assert_snapshot!("connected", screen(&html, None));

	// The rail has the Messaging area, and on a phone, so does the tab bar.
	let shell = regions(&outline(&html), &["rail", "tab-bar"]);
	assert!(shell.contains("\"MESSAGING\""), "{shell}");
	assert!(
		shell.contains(&format!(
			"a label=\"Notifications\" href={} current=page",
			notifications_path()
		)),
		"{shell}"
	);
	assert!(
		shell.contains(&format!(
			"a label=\"Messaging\" href={} current=page",
			notifications_path()
		)),
		"{shell}"
	);

	// Every call the admin made went to an app-only operation, signed with
	// the service's token, and the service answered each.
	let calls = notifications.rpc_calls();
	let names: Vec<&str> = calls.iter().map(|(name, _)| name.as_str()).collect();
	for operation in ["notifications_overview", "list_sends", "send_report"] {
		assert!(names.contains(&operation), "{operation}: {names:?}");
	}
	let expected = format!("Bearer {NOTIFICATIONS_TOKEN}");
	assert!(
		calls
			.iter()
			.all(|(_, authorization)| authorization.as_deref() == Some(expected.as_str())),
		"{calls:?}"
	);

	// The page and the model the browser reads from it carry the figures,
	// never the token.
	assert!(!html.contains(NOTIFICATIONS_TOKEN), "the token stays home");
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_who_isnt_an_admin_is_refused_before_the_service_is_asked() {
	let notifications = notifications_service().await;
	let world =
		world_with_notifications(Some(notifications.connection(NOTIFICATIONS_TOKEN)), None).await;
	let mut grace = Browser::default();
	world.notes_sign_in(&mut grace, "grace@example.com").await;
	let to = world.continue_with_notes(&mut grace).await;
	assert!(to.contains("auth_error=not_allowed"), "{to}");

	let response = grace.get(&world.admin, ADMIN, &notifications_path()).await;
	assert_eq!(location(&response), format!("{BASE}/sign-in"));

	// Nobody signed in at all is sent to sign in, too.
	let response = Browser::default()
		.get(&world.admin, ADMIN, &notifications_path())
		.await;
	assert_eq!(location(&response), format!("{BASE}/sign-in"));
	assert!(
		notifications.rpc_calls().is_empty(),
		"the service was asked"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admin_without_the_read_role_is_refused_before_the_service_is_asked() {
	let notifications = notifications_service().await;
	let world = world_with_notifications(
		Some(notifications.connection(NOTIFICATIONS_TOKEN)),
		Some(NotificationRoles::default().read(["messaging"])),
	)
	.await;
	let mut ada = world.ada().await;

	let (status, html) = page(&world, &mut ada, &notifications_path()).await;
	assert_eq!(status, StatusCode::FORBIDDEN, "{html}");
	assert!(html.contains("can't see notifications"), "{html}");
	assert!(
		notifications.rpc_calls().is_empty(),
		"the service was asked"
	);
}

#[test]
fn admins_read_compose_and_send_and_nobody_broadcasts_by_default() {
	let admin = vec!["admin".to_owned()];
	let roles = NotificationRoles::default();

	for capability in [
		NotificationCapability::Read,
		NotificationCapability::Compose,
		NotificationCapability::Send,
	] {
		assert!(
			roles.allows(&admin, &["admin"], capability),
			"{capability:?}"
		);
		assert!(
			!roles.allows(&admin, &["editor"], capability),
			"{capability:?}"
		);
	}

	assert!(!roles.allows(&admin, &["admin"], NotificationCapability::Broadcast));
	assert!(roles.allows(
		&admin,
		&["admin", "notifications.broadcast"],
		NotificationCapability::Broadcast
	));
	// Broadcasting is on top of sending.
	assert!(!roles.allows(
		&admin,
		&["notifications.broadcast"],
		NotificationCapability::Broadcast
	));
}

#[test]
fn everyone_and_audiences_over_ten_thousand_need_the_broadcast_role() {
	let roles = NotificationRoles::default();

	assert_eq!(
		roles.needed_to_send(SendAudience::Everyone),
		NotificationCapability::Broadcast
	);
	assert_eq!(
		roles.needed_to_send(SendAudience::People(10_000)),
		NotificationCapability::Send
	);
	assert_eq!(
		roles.needed_to_send(SendAudience::People(10_001)),
		NotificationCapability::Broadcast
	);
	assert_eq!(
		roles
			.clone()
			.broadcast_over(100)
			.needed_to_send(SendAudience::People(101)),
		NotificationCapability::Broadcast
	);
}

#[test]
fn each_capability_can_be_given_its_own_roles() {
	let admin = vec!["admin".to_owned()];
	let roles = NotificationRoles::default()
		.read(["admin", "support"])
		.compose(["writer"])
		.send(["sender"])
		.broadcast(["sender"]);

	assert!(roles.allows(&admin, &["support"], NotificationCapability::Read));
	assert!(!roles.allows(&admin, &["admin"], NotificationCapability::Compose));
	assert!(roles.allows(&admin, &["writer"], NotificationCapability::Compose));
	assert!(roles.allows(&admin, &["sender"], NotificationCapability::Send));
	assert!(roles.allows(&admin, &["sender"], NotificationCapability::Broadcast));
	assert!(
		!NotificationRoles::default()
			.broadcast(Vec::<String>::new())
			.allows(
				&admin,
				&["admin", "notifications.broadcast"],
				NotificationCapability::Broadcast
			),
		"an empty broadcast list lets nobody"
	);
}
