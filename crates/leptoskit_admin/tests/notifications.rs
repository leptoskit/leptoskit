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
	for operation in ["notifications_overview", "list_sends", "send_counts"] {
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

// ── The send list, results, and audiences ─────────────────────────────

/// The world with a connected service holding the A1 seed, and three
/// campaigns: a draft, a scheduled one, and a sent one.
async fn seeded() -> (NotificationsFixture, World, [uuid::Uuid; 3]) {
	let notifications = notifications_service().await;
	notifications.seed().await;
	let campaigns = notifications.seed_campaigns().await;
	let world =
		world_with_notifications(Some(notifications.connection(NOTIFICATIONS_TOKEN)), None).await;

	(notifications, world, campaigns)
}

/// `screen` with each campaign's id written as `<draft>`, `<scheduled>`
/// and `<sent>`.
fn named(html: &str, campaigns: &[uuid::Uuid; 3]) -> String {
	let mut screen = screen(html, None);

	for (id, name) in campaigns.iter().zip(["<draft>", "<scheduled>", "<sent>"]) {
		screen = screen.replace(&id.to_string(), name);
	}

	screen
}

fn tab_path(tab: &str) -> String {
	format!("{BASE}/notifications?tab={tab}")
}

/// The rows of the list on the page: the `send-row` lines of its outline.
fn rows(html: &str) -> usize {
	outline(html).matches("[send-row]").count()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_send_list_shows_each_tab_with_its_rows() {
	let (notifications, world, campaigns) = seeded().await;
	let mut ada = world.ada().await;

	// With a campaign sent, the list opens on Sent.
	let (status, html) = page(&world, &mut ada, &notifications_path()).await;
	assert_eq!(status, StatusCode::OK);
	assert_eq!(rows(&html), 1, "{html}");
	assert!(
		outline(&html)
			.lines()
			.any(|line| line.contains("a label=\"Sent\"") && line.ends_with("current=page")),
		"{}",
		outline(&html)
	);

	for (tab, expected) in [("drafts", 1), ("scheduled", 1), ("sent", 1), ("server", 2)] {
		let (status, html) = page(&world, &mut ada, &tab_path(tab)).await;
		assert_eq!(status, StatusCode::OK, "{tab}: {html}");
		assert_eq!(rows(&html), expected, "{tab}: {}", outline(&html));
		assert!(!html.contains(NOTIFICATIONS_TOKEN), "the token stays home");
		insta::assert_snapshot!(format!("tab_{tab}"), named(&html, &campaigns));
	}

	// One call counts every row's reads; no row asks for a report.
	let calls = notifications.rpc_calls();
	let names: Vec<&str> = calls.iter().map(|(name, _)| name.as_str()).collect();
	for operation in ["campaigns", "send_counts", "count_sends", "list_sends"] {
		assert!(names.contains(&operation), "{operation}: {names:?}");
	}
	assert!(!names.contains(&"send_report"), "{names:?}");
	let expected = format!("Bearer {NOTIFICATIONS_TOKEN}");
	assert!(
		calls
			.iter()
			.all(|(_, authorization)| authorization.as_deref() == Some(expected.as_str())),
		"{calls:?}"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_empty_tab_teaches_what_fills_it() {
	let notifications = notifications_service().await;
	let world =
		world_with_notifications(Some(notifications.connection(NOTIFICATIONS_TOKEN)), None).await;
	let mut ada = world.ada().await;

	// With nothing sent at all, the list opens on the server's tab, which
	// shows the code that sends.
	let (status, html) = page(&world, &mut ada, &notifications_path()).await;
	assert_eq!(status, StatusCode::OK);
	assert!(html.contains("data-testid=\"empty-state\""), "{html}");
	assert!(
		html.contains("call_as_app(leptoskit_notifications::Send {"),
		"{html}"
	);

	for tab in ["drafts", "scheduled", "sent", "server"] {
		let (status, html) = page(&world, &mut ada, &tab_path(tab)).await;
		assert_eq!(status, StatusCode::OK, "{tab}: {html}");
		assert_eq!(rows(&html), 0, "{tab}");
		assert!(
			html.contains("data-testid=\"empty-state\""),
			"{tab}: {html}"
		);
		insta::assert_snapshot!(format!("tab_{tab}_empty"), screen(&html, None));
	}
}

#[tokio::test(flavor = "multi_thread")]
async fn the_servers_tab_pages_through_its_sends() {
	let notifications = notifications_service().await;
	notifications.seed_bulk(30).await;
	let world =
		world_with_notifications(Some(notifications.connection(NOTIFICATIONS_TOKEN)), None).await;
	let mut ada = world.ada().await;

	let (_, first) = page(&world, &mut ada, &tab_path("server")).await;
	assert_eq!(rows(&first), 25, "{}", outline(&first));
	assert!(outline(&first).contains("\"bulk-30\""));
	assert!(
		outline(&first).contains("\"30\""),
		"the tab counts every send"
	);
	let older = outline(&first)
		.lines()
		.find_map(|line| {
			line.contains("[older]")
				.then(|| line.split("href=").nth(1).map(str::to_owned))
				.flatten()
		})
		.unwrap_or_else(|| panic!("an older page: {}", outline(&first)));
	let older = older
		.split_whitespace()
		.next()
		.unwrap()
		.replace("&amp;", "&");

	let (status, second) = page(&world, &mut ada, &older).await;
	assert_eq!(status, StatusCode::OK, "{second}");
	assert_eq!(rows(&second), 5, "{}", outline(&second));
	assert!(outline(&second).contains("\"bulk-1\""));
	assert!(!outline(&second).contains("[older]"));
	assert!(outline(&second).contains("[newest]"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_campaigns_results_show_its_ledger_and_its_trail() {
	let (_notifications, world, campaigns) = seeded().await;
	let mut ada = world.ada().await;

	let path = format!("{BASE}/notifications/campaigns/{}", campaigns[2]);
	let (status, html) = page(&world, &mut ada, &path).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(html.contains("data-testid=\"results\""), "{html}");
	assert!(!html.contains(NOTIFICATIONS_TOKEN), "the token stays home");
	insta::assert_snapshot!("campaign_results", named(&html, &campaigns));

	// A draft has nothing to count yet, and says so.
	let path = format!("{BASE}/notifications/campaigns/{}", campaigns[0]);
	let (status, html) = page(&world, &mut ada, &path).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(html.contains("data-testid=\"results-pending\""), "{html}");

	// A campaign the service doesn't know is not found.
	let path = format!("{BASE}/notifications/campaigns/{}", uuid::Uuid::nil());
	let (status, html) = page(&world, &mut ada, &path).await;
	assert_eq!(status, StatusCode::NOT_FOUND, "{html}");
	assert!(
		html.contains("data-testid=\"notifications-missing\""),
		"{html}"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_sends_results_show_its_ledger() {
	let (_notifications, world, campaigns) = seeded().await;
	let mut ada = world.ada().await;

	let path = format!("{BASE}/notifications/sends/welcome");
	let (status, html) = page(&world, &mut ada, &path).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(html.contains("data-testid=\"results\""), "{html}");
	insta::assert_snapshot!("send_results", named(&html, &campaigns));

	let path = format!("{BASE}/notifications/sends/nobody%2Fmade%20this");
	let (status, html) = page(&world, &mut ada, &path).await;
	assert_eq!(status, StatusCode::NOT_FOUND, "{html}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_audiences_page_lists_what_an_audience_is_built_from() {
	let (_notifications, world, _) = seeded().await;
	let mut ada = world.ada().await;

	let path = format!("{BASE}/notifications/audiences");
	let (status, html) = page(&world, &mut ada, &path).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(!html.contains(NOTIFICATIONS_TOKEN), "the token stays home");
	insta::assert_snapshot!("audiences", screen(&html, None));

	let shell = regions(&outline(&html), &["rail"]);
	assert!(
		shell.contains(&format!("a label=\"Audiences\" href={path} current=page")),
		"{shell}"
	);
}

/// Every Messaging page, for the checks that hold on all of them.
fn messaging_paths(campaigns: &[uuid::Uuid; 3]) -> Vec<String> {
	let mut paths: Vec<String> = ["drafts", "scheduled", "sent", "server"]
		.iter()
		.map(|tab| tab_path(tab))
		.collect();
	paths.push(format!("{BASE}/notifications/campaigns/{}", campaigns[2]));
	paths.push(format!("{BASE}/notifications/sends/welcome"));
	paths.push(format!("{BASE}/notifications/audiences"));
	paths
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admin_who_may_only_read_sees_every_page() {
	let notifications = notifications_service().await;
	notifications.seed().await;
	let campaigns = notifications.seed_campaigns().await;
	let world = world_with_notifications(
		Some(notifications.connection(NOTIFICATIONS_TOKEN)),
		Some(
			NotificationRoles::default()
				.compose(["writer"])
				.send(["writer"]),
		),
	)
	.await;
	let mut ada = world.ada().await;

	for path in messaging_paths(&campaigns) {
		let (status, html) = page(&world, &mut ada, &path).await;
		assert_eq!(status, StatusCode::OK, "{path}: {html}");
		assert!(
			!html.contains(NOTIFICATIONS_TOKEN),
			"{path}: the token stays home"
		);
	}
}

#[tokio::test(flavor = "multi_thread")]
async fn every_page_refuses_who_may_not_read_before_the_service_is_asked() {
	let notifications = notifications_service().await;
	notifications.seed().await;
	let campaigns = notifications.seed_campaigns().await;
	let world = world_with_notifications(
		Some(notifications.connection(NOTIFICATIONS_TOKEN)),
		Some(NotificationRoles::default().read(["messaging"])),
	)
	.await;
	let mut ada = world.ada().await;
	let mut grace = Browser::default();
	world.notes_sign_in(&mut grace, "grace@example.com").await;
	world.continue_with_notes(&mut grace).await;

	for path in messaging_paths(&campaigns) {
		let (status, html) = page(&world, &mut ada, &path).await;
		assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {html}");
		assert!(html.contains("can't see notifications"), "{path}: {html}");

		let response = grace.get(&world.admin, ADMIN, &path).await;
		assert_eq!(location(&response), format!("{BASE}/sign-in"), "{path}");
	}

	assert!(
		notifications.rpc_calls().is_empty(),
		"the service was asked"
	);
}
