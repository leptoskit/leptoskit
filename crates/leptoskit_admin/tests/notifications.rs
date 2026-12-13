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

// The composer: a new draft, the composer page, and the operations its
// page calls from the browser. Each acts as the signed-in admin, and only
// for one who may write.

/// Where the browser sends the composer's operation `name`.
fn op_path(name: &str) -> String {
	format!("{BASE}/rpc/{name}")
}

/// What the composer's fields hold, with `title`, as the page sends them.
fn fields(title: &str) -> serde_json::Value {
	serde_json::json!({
		"name": "Spring sale",
		"category": "news",
		"title": title,
		"body": "Everything in the shop, today only.",
		"image": "",
		"link": "/shop",
		"sound": "Default",
		"sound_name": "",
		"badge": "Unread",
		"badge_number": "",
		"priority": "High",
		"silent": false,
		"data": "{\"sale\": \"spring\"}",
		"collapse_key": "spring",
		"push_ttl": "3600",
		"channel": "offers",
	})
}

/// Sends the composer's operation `name` with `arguments`, as `browser`,
/// from the admin's own pages.
async fn op(
	world: &World,
	browser: &mut Browser,
	name: &str,
	arguments: serde_json::Value,
) -> (StatusCode, String) {
	let response = browser
		.post_json(&world.admin, ADMIN, &op_path(name), arguments)
		.await;
	let status = response.status();
	(status, text(response).await)
}

/// A campaign, as the service holds it.
async fn campaign(
	notifications: &NotificationsFixture,
	id: uuid::Uuid,
) -> leptoskit_notifications::campaign::SavedCampaign {
	notifications
		.app()
		.call(leptoskit_notifications::campaign::Campaign { id })
		.await
		.unwrap()
}

/// The campaign id at the end of a composer's address.
fn edited(href: &str) -> uuid::Uuid {
	let id = href
		.strip_prefix(&format!("{BASE}/notifications/campaigns/"))
		.and_then(|rest| rest.strip_suffix("/edit"))
		.unwrap_or_else(|| panic!("not a composer's address: {href}"));
	id.parse().unwrap()
}

/// The admin, connected to a fresh service, and Ada signed in to it.
async fn composing() -> (NotificationsFixture, World, Browser) {
	let notifications = notifications_service().await;
	notifications.seed().await;
	let world =
		world_with_notifications(Some(notifications.connection(NOTIFICATIONS_TOKEN)), None).await;
	let ada = world.ada().await;

	(notifications, world, ada)
}

#[tokio::test(flavor = "multi_thread")]
async fn new_starts_a_draft_as_the_admin_and_opens_its_composer() {
	let (notifications, world, mut ada) = composing().await;

	let response = ada
		.post_json(
			&world.admin,
			ADMIN,
			&format!("{BASE}/notifications/new"),
			serde_json::json!({}),
		)
		.await;
	let to = location(&response);
	let id = edited(&to);
	let saved = campaign(&notifications, id).await;
	assert_eq!(saved.draft.name, "Untitled notification");
	assert_eq!(saved.created_by, "ada@example.com");
	assert_eq!(
		saved.state,
		leptoskit_notifications::campaign::CampaignState::Draft
	);

	let (status, html) = page(&world, &mut ada, &to).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(html.contains("data-testid=\"composer\""), "{html}");
	assert!(!html.contains(NOTIFICATIONS_TOKEN), "the token stays home");
	insta::assert_snapshot!(
		"composer_empty",
		screen(&html, None).replace(&id.to_string(), "<draft>")
	);

	// The page's own button does the same through its typed operation.
	// Whoever the browser says made it, the draft is the signed-in admin's.
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_new",
		serde_json::json!({ "by": "mallory@example.com" }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let href: String = serde_json::from_str(&body).unwrap();
	let made = campaign(&notifications, edited(&href)).await;
	assert_eq!(made.created_by, "ada@example.com");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_draft_from_another_site_is_refused() {
	let (notifications, world, mut ada) = composing().await;
	notifications.authorizations.lock().unwrap().clear();

	for path in [format!("{BASE}/notifications/new"), op_path("compose_new")] {
		let response = ada
			.post_json(
				&world.admin,
				"https://elsewhere.example",
				&path,
				serde_json::json!({}),
			)
			.await;
		assert!(
			response.status().is_client_error(),
			"{path}: {:?}",
			response.status()
		);
	}

	assert!(
		notifications.rpc_calls().is_empty(),
		"the service was asked"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_composer_shows_a_filled_draft_with_the_services_bytes() {
	let (notifications, world, mut ada) = composing().await;
	let saved = notifications
		.app()
		.call(leptoskit_notifications::campaign::CreateCampaign {
			draft: serde_json::from_value(serde_json::json!({
				"name": "Spring sale",
				"spec": {
					"category": "news",
					"title": "Half price today",
					"body": "Everything in the shop, today only.",
					"data": "{\"sale\": \"spring\"}",
					"options": {
						"image": "https://cdn.notes.example/sale.png",
						"link": "https://elsewhere.example/sale",
						"sound": "default",
						"badge": "unread",
						"priority": "high",
						"collapse_key": "spring",
						"push_ttl": 3600,
						"android": { "channel_id": "offers" }
					}
				},
				"target": { "topic": "news" }
			}))
			.unwrap(),
			by: "grace@example.com".into(),
		})
		.await
		.unwrap();
	let path = format!("{BASE}/notifications/campaigns/{}/edit", saved.id);

	let (status, html) = page(&world, &mut ada, &path).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(!html.contains(NOTIFICATIONS_TOKEN), "the token stays home");

	// Each proof's meter is the service's own measure of the draft.
	let previews = notifications
		.app()
		.call(leptoskit_notifications::preview::PreviewPush {
			spec: saved.draft.spec.clone(),
			sample: leptoskit_notifications::preview::PreviewSample::default(),
		})
		.await
		.unwrap();
	let outline = outline(&html);

	for preview in &previews {
		let measured = format!("\"{} of 4,096 bytes\"", preview.bytes);
		assert!(
			outline.contains(&measured),
			"{:?}: {measured}\n{outline}",
			preview.platform
		);
	}

	insta::assert_snapshot!(
		"composer_filled",
		screen(&html, None).replace(&saved.id.to_string(), "<draft>")
	);

	// Launched, it is no longer a draft: its address opens its results.
	notifications
		.app()
		.call(leptoskit_notifications::campaign::LaunchCampaign {
			id: saved.id,
			revision: saved.revision,
			by: "grace@example.com".into(),
			broadcast: false,
		})
		.await
		.unwrap();
	let response = ada.get(&world.admin, ADMIN, &path).await;
	assert_eq!(
		location(&response),
		format!("{BASE}/notifications/campaigns/{}", saved.id)
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_writes_the_fields_and_a_stale_one_says_who_changed_it() {
	let (notifications, world, mut ada) = composing().await;
	let (_, body) = op(&world, &mut ada, "compose_new", serde_json::json!({})).await;
	let id = edited(&serde_json::from_str::<String>(&body).unwrap());

	let (status, body) = op(
		&world,
		&mut ada,
		"compose_save",
		serde_json::json!({ "id": id, "revision": 1, "message": fields("Half price") }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let answer = serde_json::from_str::<serde_json::Value>(&body).unwrap();
	assert_eq!(answer["Saved"]["revision"], 2, "{body}");
	let saved = campaign(&notifications, id).await;
	// It answers what it saved, which the page's Workings are drawn from:
	// the service's own spec, and no audience yet.
	assert_eq!(
		answer["Saved"]["held"],
		serde_json::json!({ "spec": serde_json::to_value(&saved.draft.spec).unwrap() }),
		"{body}"
	);
	assert_eq!(saved.draft.spec.title, "Half price");
	assert_eq!(saved.draft.spec.options.link.as_deref(), Some("/shop"));

	assert_eq!(saved.draft.spec.options.push_ttl, Some(3600));
	assert_eq!(saved.updated_by, "ada@example.com");

	// Grace saves from revision 2 on her own screen.
	let mut theirs = saved.draft.clone();
	theirs.spec.title = "Grace's title".into();
	notifications
		.app()
		.call(leptoskit_notifications::campaign::UpdateCampaign {
			id,
			revision: 2,
			draft: theirs,
			by: "grace@example.com".into(),
		})
		.await
		.unwrap();

	// Ada's page still holds revision 2: her save is refused, says who,
	// and Grace's title stays.
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_save",
		serde_json::json!({ "id": id, "revision": 2, "message": fields("Ada's title") }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	assert_eq!(
		serde_json::from_str::<serde_json::Value>(&body).unwrap(),
		serde_json::json!({ "Conflict": { "by": "grace@example.com", "when": "just now" } })
	);
	let now = campaign(&notifications, id).await;
	assert_eq!(now.revision, 3);
	assert_eq!(now.draft.spec.title, "Grace's title");

	// Saving as often as the person types writes no event per save.
	let events = notifications
		.app()
		.call(leptoskit_notifications::campaign::CampaignEvents {
			id,
			page: leptoskit_rpc::PageArgs::first(10),
		})
		.await
		.unwrap();
	assert_eq!(events.items.len(), 1, "{:?}", events.items);

	// A name the service refuses is said, and nothing is saved.
	let mut unnamed = fields("Half price");
	unnamed["name"] = serde_json::json!(" ");
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_save",
		serde_json::json!({ "id": id, "revision": 3, "message": unnamed }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	assert!(body.contains("Refused") && body.contains("name"), "{body}");
	assert_eq!(campaign(&notifications, id).await.revision, 3);
	assert!(!body.contains(NOTIFICATIONS_TOKEN), "the token stays home");
}

/// A filled draft to a topic, as Grace saved it.
async fn filled_draft(
	notifications: &NotificationsFixture,
) -> leptoskit_notifications::campaign::SavedCampaign {
	notifications
		.app()
		.call(leptoskit_notifications::campaign::CreateCampaign {
			draft: serde_json::from_value(serde_json::json!({
				"name": "Spring sale",
				"spec": {
					"category": "news",
					"title": "Half price \"today\"",
					"body": "Everything in the shop, today only.",
					"data": "{\"sale\": \"spring\"}",
					"options": {
						"link": "/shop",
						"badge": "unread",
						"priority": "high",
						"android": { "channel_id": "offers" }
					}
				},
				"target": { "topic": "news" }
			}))
			.unwrap(),
			by: "grace@example.com".into(),
		})
		.await
		.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_composers_workings_show_the_saved_send_as_rust() {
	let (notifications, world, mut ada) = composing().await;
	let saved = filled_draft(&notifications).await;
	let path = format!("{BASE}/notifications/campaigns/{}/edit", saved.id);

	let (status, html) = page(&world, &mut ada, &path).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(!html.contains(NOTIFICATIONS_TOKEN), "the token stays home");
	let outline = outline(&html);
	let anonymous = |text: String| text.replace(&saved.id.to_string(), "<draft>");

	// The drawer: five stations, each with the draft's own values.
	insta::assert_snapshot!(
		"composer_workings",
		anonymous(subtree(&outline, "drawer:notification"))
	);

	// Each card has a mint tab to its station.
	for (card, station) in [
		("composer-message", "write"),
		("composer-audience", "address"),
		("composer-delivery", "deliver"),
		("composer-review", "check"),
		("proofs", "deliver"),
	] {
		assert!(
			subtree(&outline, card).contains(&format!("[workings-tab:notification:{station}]")),
			"{card} has no tab to {station}\n{outline}"
		);
	}

	// The review: the Workings in five lines, and the send as Rust, which
	// is the generator's, written from what the service holds.
	insta::assert_snapshot!(
		"review_workings",
		anonymous(subtree(&outline, "review:workings"))
	);
	let key = leptoskit_notifications::campaign::launch_key(saved.id, saved.revision);
	let rust = leptoskit_admin_pages::send_code::send(
		&key,
		&saved.draft.spec,
		saved.draft.target.as_ref().unwrap(),
		false,
	);
	let call = subtree(&outline, "review:call");

	// An outline trims each line's indent; the page keeps it.
	for line in rust.lines() {
		assert!(
			call.contains(&format!("{:?}", line.trim_start())),
			"{line}\n{call}"
		);
	}

	assert!(call.contains("label=\"Copy as Rust\""), "{call}");
	assert!(
		!call.contains("launch_campaign(id"),
		"the call in words is gone"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sent_campaigns_workings_hold_what_was_sent() {
	let (notifications, world, mut ada) = composing().await;
	let saved = filled_draft(&notifications).await;
	notifications
		.app()
		.call(leptoskit_notifications::campaign::LaunchCampaign {
			id: saved.id,
			revision: saved.revision,
			by: "grace@example.com".into(),
			broadcast: false,
		})
		.await
		.unwrap();

	let path = format!("{BASE}/notifications/campaigns/{}", saved.id);
	let (status, html) = page(&world, &mut ada, &path).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	let drawer = subtree(&outline(&html), "drawer:notification");

	// Deliver is the send the service made, written as the app would make
	// it again, under the key it was made with.
	let key = leptoskit_notifications::campaign::launch_key(saved.id, saved.revision);
	let rust = leptoskit_admin_pages::send_code::send(
		&key,
		&saved.draft.spec,
		saved.draft.target.as_ref().unwrap(),
		false,
	);

	let shown = code_texts(&drawer).join("\n");
	let written: Vec<String> = rust.lines().map(without_spaces).collect();
	assert!(shown.contains(&written.join("\n")), "{rust}\n---\n{shown}");

	// Check and Fan out are what it came to.
	assert!(drawer.contains("Counted: matched"), "{drawer}");
	assert!(drawer.contains(&format!("{key:?}")), "{drawer}");
}

/// `text` without its spaces: the drawer colours code in spans, and an
/// outline doesn't keep a span of spaces.
fn without_spaces(text: &str) -> String {
	text.chars().filter(|character| *character != ' ').collect()
}

/// Each line of code in `outline`, its coloured spans joined, without
/// spaces.
fn code_texts(outline: &str) -> Vec<String> {
	let mut lines = Vec::new();
	let mut under: Option<usize> = None;

	for line in outline.lines() {
		let depth = line.len() - line.trim_start().len();

		if under.is_some_and(|top| depth <= top) {
			under = None;
		}

		if under.is_some() {
			let text = line.trim();
			let text = serde_json::from_str::<String>(text).unwrap_or_else(|_| text.to_owned());

			if let Some(last) = lines.last_mut() {
				let last: &mut String = last;
				last.push_str(&without_spaces(&text));
			}
		} else if line.contains("[code-text]") {
			under = Some(depth);

			lines.push(String::new());
		}
	}

	lines
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_message_shows_nothing_in_every_proof() {
	let (_notifications, world, mut ada) = composing().await;
	let (_, body) = op(&world, &mut ada, "compose_new", serde_json::json!({})).await;
	let href = serde_json::from_str::<String>(&body).unwrap();
	let id = edited(&href);
	let mut silent = fields("Half price");
	silent["silent"] = serde_json::json!(true);
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_save",
		serde_json::json!({ "id": id, "revision": 1, "message": silent }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");

	let (status, html) = page(&world, &mut ada, &href).await;
	assert_eq!(status, StatusCode::OK);
	let outline = outline(&html);
	assert_eq!(
		outline.matches("[proof-silent]").count(),
		4,
		"each proof is a dashed outline: {outline}"
	);
	assert!(
		outline.contains("Nothing shown — your app's code receives"),
		"{outline}"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_preview_answers_the_services_own_bytes() {
	let (notifications, world, mut ada) = composing().await;
	let (_, body) = op(&world, &mut ada, "compose_new", serde_json::json!({})).await;
	let id = edited(&serde_json::from_str::<String>(&body).unwrap());

	let (status, body) = op(
		&world,
		&mut ada,
		"compose_preview",
		serde_json::json!({ "id": id, "message": fields("Half price") }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let proofs: serde_json::Value = serde_json::from_str(&body).unwrap();

	// The same message, measured by the service directly.
	let mut spec: leptoskit_notifications::SendSpec = serde_json::from_value(serde_json::json!({
		"category": "news",
		"title": "Half price",
		"body": "Everything in the shop, today only.",
		"data": "{\"sale\": \"spring\"}",
		"options": {
			"link": "/shop",
			"sound": "default",
			"badge": "unread",
			"priority": "high",
			"collapse_key": "spring",
			"push_ttl": 3600,
			"android": { "channel_id": "offers" }
		}
	}))
	.unwrap();
	spec.label = None;
	let previews = notifications
		.app()
		.call(leptoskit_notifications::preview::PreviewPush {
			spec,
			sample: leptoskit_notifications::preview::PreviewSample::default(),
		})
		.await
		.unwrap();
	let meters = proofs["meters"].as_array().unwrap();
	assert_eq!(meters.len(), previews.len(), "{proofs}");

	for (meter, preview) in meters.iter().zip(&previews) {
		assert_eq!(meter["bytes"], preview.bytes, "{proofs}");
		assert_eq!(meter["limit"], preview.limit, "{proofs}");
		assert_eq!(meter["fits"], preview.fits, "{proofs}");
	}

	// A message the service can't measure yet says why.
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_preview",
		serde_json::json!({ "id": id, "message": fields("") }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let proofs: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert!(
		proofs["unmeasured"].as_str().unwrap().contains("title"),
		"{proofs}"
	);
	assert!(!body.contains(NOTIFICATIONS_TOKEN), "the token stays home");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_is_duplicated_and_a_draft_archived() {
	let (notifications, world, campaigns) = seeded().await;
	let mut ada = world.ada().await;
	let [draft, _, sent] = campaigns;

	// The list offers both, and Archive only on a draft.
	let (_, html) = page(&world, &mut ada, &tab_path("drafts")).await;
	let drafts = outline(&html);
	assert!(drafts.contains("row:archive"), "{drafts}");
	assert!(drafts.contains("write-notification"), "{drafts}");
	let (_, html) = page(&world, &mut ada, &tab_path("sent")).await;
	let sent_tab = outline(&html);
	assert!(sent_tab.contains("row:duplicate"), "{sent_tab}");
	assert!(!sent_tab.contains("row:archive"), "{sent_tab}");

	let (status, body) = op(
		&world,
		&mut ada,
		"compose_duplicate",
		serde_json::json!({ "source": { "Campaign": { "id": sent, "revision": 1, "draft": false } } }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let copy = campaign(
		&notifications,
		edited(&serde_json::from_str::<String>(&body).unwrap()),
	)
	.await;
	assert_eq!(copy.created_by, "ada@example.com");
	assert_eq!(copy.draft.spec.title, "What's new in Notes");

	let (status, body) = op(
		&world,
		&mut ada,
		"compose_duplicate",
		serde_json::json!({ "source": { "Send": { "key": "welcome" } } }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	edited(&serde_json::from_str::<String>(&body).unwrap());

	// A launched campaign isn't archived here.
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_archive",
		serde_json::json!({ "id": sent, "revision": 1 }),
	)
	.await;
	assert_eq!(status, StatusCode::CONFLICT, "{body}");

	let (status, body) = op(
		&world,
		&mut ada,
		"compose_archive",
		serde_json::json!({ "id": draft, "revision": 1 }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	assert_eq!(
		serde_json::from_str::<String>(&body).unwrap(),
		tab_path("drafts")
	);
	let archived = campaign(&notifications, draft).await;
	assert_eq!(
		archived.state,
		leptoskit_notifications::campaign::CampaignState::Archived
	);
	assert_eq!(archived.updated_by, "ada@example.com");
}

#[tokio::test(flavor = "multi_thread")]
async fn who_may_only_read_is_refused_every_change_before_the_service_is_asked() {
	let notifications = notifications_service().await;
	notifications.seed().await;
	let [draft, _, sent] = notifications.seed_campaigns().await;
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
	let mut grace = Browser::default();
	world.notes_sign_in(&mut grace, "grace@example.com").await;
	world.continue_with_notes(&mut grace).await;

	notifications.authorizations.lock().unwrap().clear();

	let response = ada
		.post_json(
			&world.admin,
			ADMIN,
			&format!("{BASE}/notifications/new"),
			serde_json::json!({}),
		)
		.await;
	assert_eq!(response.status(), StatusCode::FORBIDDEN);
	assert!(text(response).await.contains("can't write notifications"));

	for (name, arguments) in [
		("compose_new", serde_json::json!({})),
		(
			"compose_save",
			serde_json::json!({ "id": draft, "revision": 1, "message": fields("Mine") }),
		),
		(
			"compose_preview",
			serde_json::json!({ "id": draft, "message": fields("Mine") }),
		),
		(
			"compose_duplicate",
			serde_json::json!({ "source": { "Campaign": { "id": sent, "revision": 1, "draft": false } } }),
		),
		(
			"compose_archive",
			serde_json::json!({ "id": draft, "revision": 1 }),
		),
		(
			"compose_estimate",
			serde_json::json!({ "target": { "topic": "news.product" }, "category": "news" }),
		),
		(
			"compose_choices",
			serde_json::json!({ "of": "Topics", "prefix": "news" }),
		),
	] {
		let (status, body) = op(&world, &mut ada, name, arguments.clone()).await;
		assert_eq!(status, StatusCode::FORBIDDEN, "{name}: {body}");
		assert!(body.contains("can't write notifications"), "{name}: {body}");

		// Someone who isn't an admin at all was never given an admin
		// session, so they're told to sign in, as every admin API does.
		let (status, body) = op(&world, &mut grace, name, arguments).await;
		assert_eq!(status, StatusCode::UNAUTHORIZED, "{name}: {body}");
	}

	assert!(
		notifications.rpc_calls().is_empty(),
		"the service was asked"
	);

	// They can still read the draft, as it is, and the list offers them
	// nothing to change.
	let (status, html) = page(
		&world,
		&mut ada,
		&format!("{BASE}/notifications/campaigns/{draft}/edit"),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(
		html.contains("can read drafts but not change them"),
		"{html}"
	);
	let (_, html) = page(&world, &mut ada, &tab_path("drafts")).await;
	let outline = outline(&html);
	assert!(!outline.contains("row:archive"), "{outline}");
	assert!(!outline.contains("write-notification"), "{outline}");
}

// ── The audience card ──────────────────────────────────────────────────
//
// Card 2 of the composer: who a draft goes to, saved with the rest of it,
// and how many people that is, counted by the service as the app.

/// The service's own estimate of `target`, with `category`'s opt-outs.
async fn estimated(
	notifications: &NotificationsFixture,
	target: leptoskit_notifications::SendTarget,
	category: Option<&str>,
) -> leptoskit_notifications::catalogue::AudienceEstimate {
	notifications
		.app()
		.call(leptoskit_notifications::catalogue::EstimateAudience {
			target,
			category: category.map(str::to_owned),
		})
		.await
		.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_estimate_answers_the_services_own_counts() {
	let (notifications, world, _) = seeded().await;
	let mut ada = world.ada().await;

	// Four people hold `news.product`; Alan opted out of `news`; Ada has
	// a phone.
	let service = estimated(
		&notifications,
		leptoskit_notifications::SendTarget::Topic("news.product".into()),
		Some("news"),
	)
	.await;
	assert_eq!(
		(service.targeted, service.delivered, service.exact),
		(4, 3, true)
	);

	let (status, body) = op(
		&world,
		&mut ada,
		"compose_estimate",
		serde_json::json!({ "target": { "topic": "news.product" }, "category": "news" }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	assert!(!body.contains(NOTIFICATIONS_TOKEN), "the token stays home");
	assert_eq!(
		serde_json::from_str::<serde_json::Value>(&body).unwrap(),
		serde_json::json!({
			"people": format!("About {} people", service.targeted),
			"after_opt_outs": format!("{} after opt-outs from news", service.delivered),
			"devices": "1 with a device",
			"platforms": [["iOS and macOS", "1"]],
			"exact": true,
			"matched": service.targeted,
		})
	);

	// Without a category nobody is left out, and the meter doesn't say
	// so.
	let (_, body) = op(
		&world,
		&mut ada,
		"compose_estimate",
		serde_json::json!({ "target": { "condition": "user.plan == 'pro'" } }),
	)
	.await;
	let reach: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert_eq!(reach["people"], "About 3 people", "{reach}");
	assert_eq!(reach.get("after_opt_outs"), None, "{reach}");

	// Everyone always needs the broadcast role to send.
	let (_, body) = op(
		&world,
		&mut ada,
		"compose_estimate",
		serde_json::json!({ "target": "everyone", "category": "news" }),
	)
	.await;
	let reach: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert_eq!(reach["people"], "About 4 people", "{reach}");
	assert!(
		reach["broadcast"]
			.as_str()
			.unwrap()
			.starts_with("Sending to everyone needs the notifications.broadcast role"),
		"{reach}"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_audience_is_counted_at_least_and_needs_the_broadcast_role() {
	let notifications = notifications_service().await;
	notifications.seed().await;
	let app = notifications.app();

	// Six thousand more people: past what an estimate walks.
	for batch in 0..6_u128 {
		app.call(leptoskit_notifications::SetPersonAttributes {
			persons: (0..1_000)
				.map(|n| uuid::Uuid::from_u128(0xB000_0000 + batch * 1_000 + n))
				.collect(),
			set: [("cohort".to_owned(), "bulk".to_owned())].into(),
			remove: Vec::new(),
		})
		.await
		.unwrap();
	}

	let world = world_with_notifications(
		Some(notifications.connection(NOTIFICATIONS_TOKEN)),
		Some(NotificationRoles::default().broadcast_over(5)),
	)
	.await;
	let mut ada = world.ada().await;

	// The service stops counting at five thousand, and says so.
	let service = estimated(
		&notifications,
		leptoskit_notifications::SendTarget::Condition("user.cohort == 'bulk'".into()),
		None,
	)
	.await;
	assert!(!service.exact, "{service:?}");
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_estimate",
		serde_json::json!({ "target": { "condition": "user.cohort == 'bulk'" } }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let reach: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert_eq!(reach["exact"], false, "{reach}");
	assert_eq!(
		reach["people"],
		format!(
			"At least {} people",
			leptoskit_admin_test_thousands(service.targeted)
		),
		"{reach}"
	);
	assert!(
		reach["broadcast"]
			.as_str()
			.unwrap()
			.starts_with("Over 5 people: sending it will need the notifications.broadcast role"),
		"{reach}"
	);

	// A topic is walked through its subscribers: four, counted whole, and
	// not over five.
	let (_, body) = op(
		&world,
		&mut ada,
		"compose_estimate",
		serde_json::json!({ "target": { "topic": "news.product" } }),
	)
	.await;
	let reach: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert_eq!(reach["exact"], true, "{reach}");
	assert_eq!(reach["people"], "About 4 people", "{reach}");
	assert_eq!(reach.get("broadcast"), None, "{reach}");

	// A condition is judged person by person, so a narrow one among many
	// people is counted only as far as the walk went: it may be over five,
	// and says so rather than staying quiet.
	let (_, body) = op(
		&world,
		&mut ada,
		"compose_estimate",
		serde_json::json!({ "target": { "condition": "user.plan == 'pro'" } }),
	)
	.await;
	let reach: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert_eq!(reach["exact"], false, "{reach}");
	assert!(
		reach["broadcast"].as_str().unwrap().starts_with(
			"The service counted only part of this audience, so it may be over 5 people"
		),
		"{reach}"
	);

	// Past the threshold by default, a count that stopped short may be
	// over it, and says that.
	let world =
		world_with_notifications(Some(notifications.connection(NOTIFICATIONS_TOKEN)), None).await;
	let mut ada = world.ada().await;
	let (_, body) = op(
		&world,
		&mut ada,
		"compose_estimate",
		serde_json::json!({ "target": { "condition": "user.cohort == 'bulk'" } }),
	)
	.await;
	let reach: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert!(
		reach["broadcast"]
			.as_str()
			.unwrap()
			.contains("may be over 10,000"),
		"{reach}"
	);
}

/// The part of an outline under the element with test id `id`, wherever
/// it sits, moved to the left edge.
fn subtree(outline: &str, id: &str) -> String {
	let mut out = String::new();
	let mut under: Option<usize> = None;

	for line in outline.lines() {
		let depth = line.len() - line.trim_start().len();

		match under {
			Some(top) if depth > top => {}
			Some(_) => under = None,
			None => {}
		}

		if under.is_none() && line.contains(&format!("[{id}]")) {
			under = Some(depth);
		}

		if let Some(top) = under {
			out.push_str(&line[top..]);
			out.push('\n');
		}
	}

	out
}

/// `1204` as `1,204`.
fn leptoskit_admin_test_thousands(value: u32) -> String {
	let digits = value.to_string();
	let mut out = String::new();

	for (index, digit) in digits.chars().enumerate() {
		if index > 0 && (digits.len() - index).is_multiple_of(3) {
			out.push(',');
		}

		out.push(digit);
	}

	out
}

#[tokio::test(flavor = "multi_thread")]
async fn the_pickers_offer_the_services_topics_and_values() {
	let (_notifications, world, mut ada) = composing().await;

	let (status, body) = op(
		&world,
		&mut ada,
		"compose_choices",
		serde_json::json!({ "of": "Topics", "prefix": "news" }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	assert_eq!(
		serde_json::from_str::<serde_json::Value>(&body).unwrap(),
		serde_json::json!([
			{ "label": "news.product", "detail": "4 subscribers", "targetable": true },
		])
	);

	let (status, body) = op(
		&world,
		&mut ada,
		"compose_choices",
		serde_json::json!({ "of": { "Values": { "key": "plan" } } }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	assert_eq!(
		serde_json::from_str::<serde_json::Value>(&body).unwrap(),
		serde_json::json!([{ "label": "pro", "detail": "3 people", "targetable": true }])
	);
	assert!(!body.contains(NOTIFICATIONS_TOKEN), "the token stays home");
}

#[tokio::test(flavor = "multi_thread")]
async fn each_audience_saves_into_the_drafts_target() {
	use leptoskit_notifications::SendTarget;

	let (notifications, world, mut ada) = composing().await;
	let (_, body) = op(&world, &mut ada, "compose_new", serde_json::json!({})).await;
	let id = edited(&serde_json::from_str::<String>(&body).unwrap());
	let mut revision = 1;

	for (audience, target) in [
		(serde_json::json!("everyone"), SendTarget::Everyone),
		(
			serde_json::json!({ "topic": "news.product" }),
			SendTarget::Topic("news.product".into()),
		),
		(
			serde_json::json!({ "condition": "'news.product' in topics && user.plan == 'pro'" }),
			SendTarget::Condition("'news.product' in topics && user.plan == 'pro'".into()),
		),
		(
			serde_json::json!({ "everyone_except": "user.plan == 'pro'" }),
			SendTarget::EveryoneExcept("user.plan == 'pro'".into()),
		),
		(
			serde_json::json!({ "recipients": [person("ada"), person("grace")] }),
			SendTarget::Recipients(vec![person("ada"), person("grace")]),
		),
	] {
		let (status, body) = op(
			&world,
			&mut ada,
			"compose_save",
			serde_json::json!({
				"id": id,
				"revision": revision,
				"message": fields("Half price"),
				"audience": audience,
			}),
		)
		.await;
		assert_eq!(status, StatusCode::OK, "{body}");
		revision += 1;
		let answer = serde_json::from_str::<serde_json::Value>(&body).unwrap();
		assert_eq!(answer["Saved"]["revision"], revision, "{body}");
		let saved = campaign(&notifications, id).await;
		assert_eq!(saved.draft.target.as_ref(), Some(&target));
		// The answer holds the target saved, for the Workings.
		assert_eq!(
			answer["Saved"]["held"]["target"],
			serde_json::to_value(&target).unwrap(),
			"{body}"
		);
	}

	// A save without an audience keeps the one the draft has: a page whose
	// condition is half built sends none.
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_save",
		serde_json::json!({ "id": id, "revision": revision, "message": fields("Later") }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	revision += 1;
	let saved = campaign(&notifications, id).await;
	assert_eq!(saved.draft.spec.title, "Later");
	assert_eq!(
		saved.draft.target,
		Some(SendTarget::Recipients(vec![person("ada"), person("grace")]))
	);

	// Saving is still not an event, whatever the audience.
	let events = notifications
		.app()
		.call(leptoskit_notifications::campaign::CampaignEvents {
			id,
			page: leptoskit_rpc::PageArgs::first(10),
		})
		.await
		.unwrap();
	assert_eq!(events.items.len(), 1, "{:?}", events.items);

	// An audience that isn't one is refused with why, and nothing is saved.
	for (audience, why) in [
		(
			serde_json::json!({ "condition": "!('news.product' in topics)" }),
			"must not match a person who holds no topics",
		),
		(
			serde_json::json!({ "topic": "news product" }),
			"a topic name uses the characters FCM accepts",
		),
		(
			serde_json::json!({ "recipients": [] }),
			"1 to 1000 recipients",
		),
	] {
		let (status, body) = op(
			&world,
			&mut ada,
			"compose_save",
			serde_json::json!({
				"id": id,
				"revision": revision,
				"message": fields("Never"),
				"audience": audience,
			}),
		)
		.await;
		assert_eq!(status, StatusCode::OK, "{body}");
		let answer: serde_json::Value = serde_json::from_str(&body).unwrap();
		let refused = answer["Refused"]
			.as_str()
			.unwrap_or_else(|| panic!("{answer}"));
		assert!(refused.starts_with("The audience isn't one: "), "{refused}");
		assert!(refused.contains(why), "{refused}");
		assert_eq!(campaign(&notifications, id).await.revision, revision);
	}
}

#[tokio::test(flavor = "multi_thread")]
async fn an_estimate_that_isnt_one_is_refused_with_why() {
	let (notifications, world, mut ada) = composing().await;

	for (target, why) in [
		(
			serde_json::json!({ "condition": "'news.product' in topics &&" }),
			"(at byte 27)",
		),
		(
			serde_json::json!({ "topic": "news product" }),
			"a topic name uses the characters FCM accepts",
		),
		(
			serde_json::json!({ "recipients": [] }),
			"1 to 1000 recipients",
		),
	] {
		let (status, body) = op(
			&world,
			&mut ada,
			"compose_estimate",
			serde_json::json!({ "target": target }),
		)
		.await;
		assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
		assert!(body.contains("can't be counted"), "{body}");
		assert!(body.contains(why), "{body}");
	}

	assert!(
		notifications.rpc_calls().is_empty(),
		"the service wasn't asked to count what isn't an audience"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_composer_shows_each_audience() {
	use leptoskit_notifications::SendTarget;
	use leptoskit_notifications::campaign::CampaignDraft;

	let (notifications, world, _) = seeded().await;
	let mut ada = world.ada().await;

	for (name, target) in [
		("audience_none", None),
		("audience_everyone", Some(SendTarget::Everyone)),
		(
			"audience_topic",
			Some(SendTarget::Topic("news.product".into())),
		),
		(
			"audience_sentence",
			Some(SendTarget::Condition(
				"'news.product' in topics && (user.plan == 'pro' || user.plan == 'team') && \
				 !(device.platform == 'web_push')"
					.into(),
			)),
		),
		(
			"audience_by_hand",
			Some(SendTarget::Condition(
				"'news.product' in topics && !(user.plan == 'pro' && has(user.beta))".into(),
			)),
		),
		(
			"audience_people",
			Some(SendTarget::Recipients(vec![person("ada"), person("grace")])),
		),
		(
			"audience_everyone_except",
			Some(SendTarget::EveryoneExcept(
				"'news.muted' in topics || user.plan == 'pro'".into(),
			)),
		),
	] {
		let saved = notifications
			.app()
			.call(leptoskit_notifications::campaign::CreateCampaign {
				draft: CampaignDraft {
					name: "Spring sale".into(),
					spec: leptoskit_notifications::SendSpec {
						category: "news".into(),
						title: "Half price today".into(),
						..leptoskit_notifications::SendSpec::default()
					},
					target,
					note: None,
				},
				by: "grace@example.com".into(),
			})
			.await
			.unwrap();
		let path = format!("{BASE}/notifications/campaigns/{}/edit", saved.id);
		let (status, html) = page(&world, &mut ada, &path).await;
		assert_eq!(status, StatusCode::OK, "{name}: {html}");
		assert!(!html.contains(NOTIFICATIONS_TOKEN), "the token stays home");
		insta::assert_snapshot!(
			name,
			subtree(&outline(&html), "composer-audience").replace(&saved.id.to_string(), "<draft>")
		);
	}
}

#[tokio::test(flavor = "multi_thread")]
async fn who_may_only_read_sees_the_audience_and_isnt_counted_for() {
	let notifications = notifications_service().await;
	notifications.seed().await;
	let [draft, _, _] = notifications.seed_campaigns().await;
	let world = world_with_notifications(
		Some(notifications.connection(NOTIFICATIONS_TOKEN)),
		Some(NotificationRoles::default().compose(["writer"])),
	)
	.await;
	let mut ada = world.ada().await;
	notifications.authorizations.lock().unwrap().clear();

	let (status, html) = page(
		&world,
		&mut ada,
		&format!("{BASE}/notifications/campaigns/{draft}/edit"),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{html}");
	let card = subtree(&outline(&html), "composer-audience");
	assert!(card.contains("news.product"), "{card}");
	assert!(
		card.contains("Counting an audience needs the role that writes notifications"),
		"{card}"
	);
	let asked: Vec<String> = notifications
		.rpc_calls()
		.into_iter()
		.map(|(name, _)| name)
		.collect();
	assert!(
		!asked.iter().any(|name| name == "estimate_audience"),
		"{asked:?}"
	);
}

// ── Delivery, test, review, launch and cancel ──────────────────────────
//
// Cards 3 and 4 of the composer: when a draft goes, a test on the admin's
// own devices, the whole count before sending, the launch with its
// safeguards, and cancelling a scheduled send. Every one is checked on the
// admin's server, whatever the page offers.

/// When a draft goes, as the delivery card sends it.
fn delivery(when: &str, at: &str, zone: &str, expires: &str) -> serde_json::Value {
	serde_json::json!({ "when": when, "at": at, "zone": zone, "expires": expires })
}

/// A whole draft, made through the service as `by`: a message to `target`,
/// shown at `visible_at` when it has one.
async fn whole_draft(
	notifications: &NotificationsFixture,
	target: leptoskit_notifications::SendTarget,
	visible_at: Option<chrono::DateTime<chrono::Utc>>,
) -> leptoskit_notifications::campaign::SavedCampaign {
	notifications
		.app()
		.call(leptoskit_notifications::campaign::CreateCampaign {
			draft: leptoskit_notifications::campaign::CampaignDraft {
				name: "Spring sale".into(),
				spec: leptoskit_notifications::SendSpec {
					category: "news".into(),
					title: "Half price today".into(),
					body: "Everything in the shop.".into(),
					visible_at,
					..leptoskit_notifications::SendSpec::default()
				},
				target: Some(target),
				note: None,
			},
			by: "grace@example.com".into(),
		})
		.await
		.unwrap()
}

/// What was done to campaign `id`, oldest first.
async fn events_of(
	notifications: &NotificationsFixture,
	id: uuid::Uuid,
) -> Vec<leptoskit_notifications::campaign::CampaignEvent> {
	notifications
		.app()
		.call(leptoskit_notifications::campaign::CampaignEvents {
			id,
			page: leptoskit_rpc::PageArgs::first(50),
		})
		.await
		.unwrap()
		.items
}

/// The names of the operations the service was asked, in order.
fn asked(notifications: &NotificationsFixture) -> Vec<String> {
	notifications
		.rpc_calls()
		.into_iter()
		.map(|(name, _)| name)
		.collect()
}

/// The admin, connected to a fresh seeded service, deciding who may do
/// what with `roles`, and knowing Ada at the main site as the service's
/// Ada, whose phone the seed enrolled.
async fn launching(roles: NotificationRoles) -> (NotificationsFixture, World) {
	let notifications = notifications_service().await;
	notifications.seed().await;
	let connection = notifications.connection(NOTIFICATIONS_TOKEN);
	let world = world_configured(None, false, move |admin| {
		admin
			.notifications(connection)
			.notification_roles(roles)
			.notification_person(|account: &leptoskit_admin::MainSiteAccount| {
				(account.email.as_deref() == Some("ada@example.com")).then(|| person("ada"))
			})
	})
	.await;

	(notifications, world)
}

/// Ada, who signed in at the main site `minutes` ago and came to the admin
/// just now.
async fn ada_signed_in_there_ago(world: &World, minutes: i64) -> Browser {
	let mut ada = Browser::default();
	world.notes_sign_in(&mut ada, "ada@example.com").await;
	world.promote("ada").await;
	world.notes_signed_in_ago(minutes).await;
	let to = world.continue_with_notes(&mut ada).await;
	assert!(to.contains("auth=signed_in"), "{to}");
	ada
}

/// The year after this one, for a schedule that is always ahead.
fn next_year() -> i32 {
	use chrono::Datelike as _;

	chrono::Utc::now().year() + 1
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_saves_as_the_services_schedule_and_one_that_has_passed_is_refused() {
	use chrono::TimeZone as _;

	let (notifications, world, mut ada) = composing().await;
	let (_, body) = op(&world, &mut ada, "compose_new", serde_json::json!({})).await;
	let id = edited(&serde_json::from_str::<String>(&body).unwrap());
	let year = next_year();
	let mut revision = 1;
	let mut save = async |delivery: serde_json::Value, revision: u32| {
		let (status, body) = op(
			&world,
			&mut ada,
			"compose_save",
			serde_json::json!({
				"id": id,
				"revision": revision,
				"message": fields("Half price"),
				"delivery": delivery,
			}),
		)
		.await;
		assert_eq!(status, StatusCode::OK, "{body}");
		serde_json::from_str::<serde_json::Value>(&body).unwrap()
	};

	// Nine in the morning in New York, in January, is two in the afternoon
	// in UTC; the expiry is on the same wall.
	let answer = save(
		delivery(
			"At",
			&format!("{year}-01-15T09:00"),
			"America/New_York",
			&format!("{year}-01-16T09:00"),
		),
		revision,
	)
	.await;
	revision += 1;
	assert_eq!(answer["Saved"]["revision"], revision, "{answer}");
	let spec = campaign(&notifications, id).await.draft.spec;
	// The answer holds the schedule saved, for the Workings.
	assert_eq!(
		answer["Saved"]["held"]["spec"],
		serde_json::to_value(&spec).unwrap()
	);
	assert_eq!(
		spec.visible_at,
		Some(chrono::Utc.with_ymd_and_hms(year, 1, 15, 14, 0, 0).unwrap())
	);
	assert_eq!(
		spec.expires_at,
		Some(chrono::Utc.with_ymd_and_hms(year, 1, 16, 14, 0, 0).unwrap())
	);
	assert_eq!(spec.local_time, None);

	// At each person's own nine o'clock, with London for people the
	// service knows no zone for.
	let answer = save(
		delivery("Local", &format!("{year}-01-15T09:00"), "Europe/London", ""),
		revision,
	)
	.await;
	revision += 1;
	assert_eq!(answer["Saved"]["revision"], revision, "{answer}");
	let spec = campaign(&notifications, id).await.draft.spec;
	assert_eq!(
		answer["Saved"]["held"]["spec"],
		serde_json::to_value(&spec).unwrap()
	);
	assert_eq!(spec.visible_at, None);
	assert_eq!(spec.expires_at, None);
	assert_eq!(
		spec.local_time,
		Some(leptoskit_notifications::LocalTime {
			at: format!("{year}-01-15T09:00"),
			default_time_zone: Some("Europe/London".into()),
		})
	);

	// Now clears the schedule.
	let answer = save(delivery("Now", "", "Europe/London", ""), revision).await;
	revision += 1;
	assert_eq!(answer["Saved"]["revision"], revision, "{answer}");
	let spec = campaign(&notifications, id).await.draft.spec;
	assert_eq!(
		answer["Saved"]["held"]["spec"],
		serde_json::to_value(&spec).unwrap()
	);
	assert_eq!((spec.visible_at, spec.local_time), (None, None));

	// Saving a schedule is no more an event than saving the message.
	assert_eq!(events_of(&notifications, id).await.len(), 1);

	// A time that has passed, a zone that isn't one, a time that isn't
	// one, and an expiry before the time it shows are refused with why,
	// and nothing is saved.
	for (delivery, why) in [
		(
			delivery("At", "2020-01-15T09:00", "Europe/London", ""),
			"has passed",
		),
		(
			delivery("Local", "2020-01-15T09:00", "Europe/London", ""),
			"has passed",
		),
		(
			delivery(
				"At",
				&format!("{year}-01-15T09:00"),
				"Mars/Olympus_Mons",
				"",
			),
			"`Mars/Olympus_Mons` isn't a time zone",
		),
		(
			delivery("At", &format!("{year}-02-30T09:00"), "Europe/London", ""),
			"isn't a date and time",
		),
		(
			delivery(
				"At",
				&format!("{year}-01-15T09:00"),
				"Europe/London",
				&format!("{year}-01-15T08:00"),
			),
			"after it",
		),
	] {
		let answer = save(delivery, revision).await;
		let refused = answer["Refused"]
			.as_str()
			.unwrap_or_else(|| panic!("{answer}"));
		assert!(refused.starts_with("The delivery isn't one: "), "{refused}");
		assert!(refused.contains(why), "{refused}");
		assert_eq!(campaign(&notifications, id).await.revision, revision);
	}
}

#[tokio::test(flavor = "multi_thread")]
async fn a_test_goes_to_the_admins_own_devices_and_is_recorded() {
	let (notifications, world) = launching(NotificationRoles::default()).await;
	let mut ada = world.ada().await;
	let draft = whole_draft(
		&notifications,
		leptoskit_notifications::SendTarget::Topic("news.product".into()),
		None,
	)
	.await;

	// The admin's server knows Ada as the service's Ada, and lists her
	// phone without its token.
	let (status, body) = op(&world, &mut ada, "compose_devices", serde_json::json!({})).await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let devices: serde_json::Value = serde_json::from_str(&body).unwrap();
	let listed = devices["devices"].as_array().unwrap();
	assert_eq!(listed.len(), 1, "{devices}");
	assert_eq!(listed[0]["label"], "iOS or macOS");
	assert_eq!(listed[0]["live"], true);
	assert!(!body.contains("aaaaaaaa"), "the token stays in the service");

	// A test pushes it to her phone now, through APNs, which accepts it.
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_test",
		serde_json::json!({ "id": draft.id }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let outcomes: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert_eq!(outcomes.as_array().unwrap().len(), 1, "{outcomes}");
	assert_eq!(outcomes[0]["device"], "iOS or macOS");
	assert_eq!(outcomes[0]["word"], "Accepted");
	assert_eq!(outcomes[0]["tone"], "Good");

	// The trail says Ada tested it, and the draft is still a draft.
	let events = events_of(&notifications, draft.id).await;
	let tested = events
		.iter()
		.find(|event| event.kind == leptoskit_notifications::campaign::CampaignEventKind::Tested)
		.unwrap_or_else(|| panic!("{events:?}"));
	assert_eq!(tested.by, "ada@example.com");
	assert_eq!(
		campaign(&notifications, draft.id).await.state,
		leptoskit_notifications::campaign::CampaignState::Draft
	);

	// One of her devices by its id, too; another's id is refused.
	let device = listed[0]["id"].as_str().unwrap();
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_test",
		serde_json::json!({ "id": draft.id, "device": device }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_test",
		serde_json::json!({ "id": draft.id, "device": uuid::Uuid::nil() }),
	)
	.await;
	assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
	assert!(body.contains("isn't one of your devices"), "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admin_the_service_doesnt_know_has_no_devices_to_test_on() {
	// By default the admin is the person whose id is their main-site
	// account's, and the service has never heard of Ada's account.
	let (notifications, world, mut ada) = composing().await;
	let (status, body) = op(&world, &mut ada, "compose_devices", serde_json::json!({})).await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let devices: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert_eq!(devices["devices"], serde_json::json!(null), "{devices}");
	assert!(
		devices["note"]
			.as_str()
			.unwrap()
			.contains("no devices enrolled"),
		"{devices}"
	);
	let draft = whole_draft(
		&notifications,
		leptoskit_notifications::SendTarget::Topic("news.product".into()),
		None,
	)
	.await;
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_test",
		serde_json::json!({ "id": draft.id }),
	)
	.await;

	assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
	assert!(body.contains("no devices enrolled"), "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn launching_and_cancelling_need_the_send_role_before_the_service_is_asked() {
	let (notifications, world) = launching(NotificationRoles::default().send(["sender"])).await;
	let mut ada = world.ada().await;
	let draft = whole_draft(
		&notifications,
		leptoskit_notifications::SendTarget::Recipients(vec![person("ada")]),
		None,
	)
	.await;
	notifications.authorizations.lock().unwrap().clear();

	for (name, arguments) in [
		(
			"compose_launch",
			serde_json::json!({ "id": draft.id, "revision": draft.revision, "counted": 1 }),
		),
		("compose_cancel", serde_json::json!({ "id": draft.id })),
	] {
		let (status, body) = op(&world, &mut ada, name, arguments).await;
		assert_eq!(status, StatusCode::FORBIDDEN, "{name}: {body}");
		assert!(body.contains("can't send notifications"), "{name}: {body}");
	}

	assert_eq!(asked(&notifications), Vec::<String>::new());
	assert_eq!(
		campaign(&notifications, draft.id).await.state,
		leptoskit_notifications::campaign::CampaignState::Draft
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_launch_sends_once_however_often_it_is_pressed() {
	let (notifications, world) = launching(NotificationRoles::default()).await;
	let mut ada = world.ada().await;
	let draft = whole_draft(
		&notifications,
		leptoskit_notifications::SendTarget::Recipients(vec![person("ada"), person("grace")]),
		None,
	)
	.await;

	// The review counts the whole audience first.
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_check",
		serde_json::json!({ "id": draft.id }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let checked: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert_eq!(checked["people"], 2, "{checked}");
	assert_eq!(checked["broadcast"], false, "{checked}");
	assert_eq!(checked["button"], "Send to 2 people", "{checked}");

	let launch = serde_json::json!({ "id": draft.id, "revision": draft.revision, "counted": 2 });
	let (status, first) = op(&world, &mut ada, "compose_launch", launch.clone()).await;
	assert_eq!(status, StatusCode::OK, "{first}");
	let (status, again) = op(&world, &mut ada, "compose_launch", launch).await;
	assert_eq!(status, StatusCode::OK, "{again}");
	let first: serde_json::Value = serde_json::from_str(&first).unwrap();
	let again: serde_json::Value = serde_json::from_str(&again).unwrap();
	assert_eq!(first["duplicate"], false, "{first}");

	assert_eq!(again["duplicate"], true, "{again}");
	assert_eq!(first["href"], again["href"]);
	assert_eq!(
		first["href"],
		format!("{BASE}/notifications/campaigns/{}", draft.id)
	);
	assert_eq!(first["words"], "Sent to 2 people.", "{first}");

	// One send, launched once, by Ada.
	let saved = campaign(&notifications, draft.id).await;
	assert_eq!(
		saved.state,
		leptoskit_notifications::campaign::CampaignState::Launched
	);
	assert_eq!(saved.launched_by.as_deref(), Some("ada@example.com"));
	let launches = events_of(&notifications, draft.id)
		.await
		.into_iter()
		.filter(|event| {
			event.kind == leptoskit_notifications::campaign::CampaignEventKind::Launched
		})
		.count();
	assert_eq!(launches, 1);
	let progress = notifications
		.app()
		.call(leptoskit_notifications::SendStatus {
			idempotency_key: saved.send_key.unwrap(),
		})
		.await
		.unwrap();
	assert_eq!(progress.delivered, 2, "{progress:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_launch_is_refused_when_the_audience_grew_by_more_than_a_tenth() {
	let (notifications, world) = launching(NotificationRoles::default()).await;
	let mut ada = world.ada().await;
	// Four people are subscribed to `news.product`.
	let draft = whole_draft(
		&notifications,
		leptoskit_notifications::SendTarget::Topic("news.product".into()),
		None,
	)
	.await;
	notifications.authorizations.lock().unwrap().clear();

	let (status, body) = op(
		&world,
		&mut ada,
		"compose_launch",
		serde_json::json!({ "id": draft.id, "revision": draft.revision, "counted": 3 }),
	)
	.await;
	assert_eq!(status, StatusCode::CONFLICT, "{body}");
	assert!(body.contains("grew from 3 people to 4 people"), "{body}");
	assert!(body.contains("Review it again"), "{body}");
	assert!(
		!asked(&notifications).contains(&"launch_campaign".to_owned()),
		"{:?}",
		asked(&notifications)
	);
	assert_eq!(
		campaign(&notifications, draft.id).await.state,
		leptoskit_notifications::campaign::CampaignState::Draft
	);

	// The count the person confirmed is the count now: it goes.
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_launch",
		serde_json::json!({ "id": draft.id, "revision": draft.revision, "counted": 4 }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_that_has_passed_is_refused_before_launching() {
	let (notifications, world) = launching(NotificationRoles::default()).await;
	let mut ada = world.ada().await;
	let draft = whole_draft(
		&notifications,
		leptoskit_notifications::SendTarget::Recipients(vec![person("ada")]),
		Some(chrono::Utc::now() - chrono::Duration::hours(1)),
	)
	.await;
	notifications.authorizations.lock().unwrap().clear();

	// The review says so, and so does the launch, before the service is
	// asked to send it.
	for (name, arguments) in [
		("compose_check", serde_json::json!({ "id": draft.id })),
		(
			"compose_launch",
			serde_json::json!({ "id": draft.id, "revision": draft.revision, "counted": 1 }),
		),
	] {
		let (status, body) = op(&world, &mut ada, name, arguments).await;
		assert_eq!(status, StatusCode::BAD_REQUEST, "{name}: {body}");
		assert!(body.contains("has passed"), "{name}: {body}");
		assert!(body.contains("choose a new time"), "{name}: {body}");
	}

	assert!(
		!asked(&notifications)
			.iter()
			.any(|name| name == "launch_campaign" || name == "send"),
		"{:?}",
		asked(&notifications)
	);
	assert_eq!(
		campaign(&notifications, draft.id).await.state,
		leptoskit_notifications::campaign::CampaignState::Draft
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broadcast_needs_its_role_a_fresh_sign_in_and_the_count_typed() {
	use leptoskit_notifications::SendTarget;

	// By default nobody holds the broadcast role.
	let (notifications, world) = launching(NotificationRoles::default()).await;
	let mut ada = world.ada().await;
	let everyone = whole_draft(&notifications, SendTarget::Everyone, None).await;
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_check",
		serde_json::json!({ "id": everyone.id }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let checked: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert_eq!(checked["people"], 4, "{checked}");
	assert_eq!(checked["broadcast"], true, "{checked}");

	assert_eq!(checked["confirm"], "4", "{checked}");
	notifications.authorizations.lock().unwrap().clear();
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_launch",
		serde_json::json!({
			"id": everyone.id,
			"revision": everyone.revision,
			"counted": 4,
			"confirmation": "4",
		}),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
	assert!(
		body.contains("needs the notifications.broadcast role"),
		"{body}"
	);
	assert!(!asked(&notifications).contains(&"launch_campaign".to_owned()));

	// An audience over the threshold is a broadcast too.
	let (notifications, world) = launching(NotificationRoles::default().broadcast_over(3)).await;
	let mut ada = world.ada().await;
	let topic = whole_draft(
		&notifications,
		SendTarget::Topic("news.product".into()),
		None,
	)
	.await;
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_launch",
		serde_json::json!({ "id": topic.id, "revision": topic.revision, "counted": 4 }),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
	assert!(
		body.contains("needs the notifications.broadcast role"),
		"{body}"
	);

	// With the role, Ada must also have signed in at the main site within
	// five minutes: an hour ago sends her to sign in again, and back to
	// this draft.
	let (notifications, world) = launching(NotificationRoles::default().broadcast(["admin"])).await;
	let mut stale = ada_signed_in_there_ago(&world, 60).await;
	let everyone = whole_draft(&notifications, SendTarget::Everyone, None).await;
	let launch = |confirmation: &str| {
		serde_json::json!({
			"id": everyone.id,
			"revision": everyone.revision,
			"counted": 4,
			"confirmation": confirmation,
		})
	};
	notifications.authorizations.lock().unwrap().clear();
	let response = stale
		.post_json(&world.admin, ADMIN, &op_path("compose_launch"), launch("4"))
		.await;
	assert_eq!(response.status(), StatusCode::FORBIDDEN);
	assert_eq!(
		json_body(response).await,
		serde_json::json!({
			"error": "fresh_sign_in",
			"sign_in": world
				.handle
				.fresh_sign_in_path(&format!("{BASE}/notifications/campaigns/{}/edit", everyone.id))
				.unwrap(),
		})
	);

	assert!(!asked(&notifications).contains(&"launch_campaign".to_owned()));

	// Signed in just now, she has to type the count as the review showed it.
	let mut ada = world.ada().await;

	for typed in ["", "5", "four"] {
		let (status, body) = op(&world, &mut ada, "compose_launch", launch(typed)).await;
		assert_eq!(status, StatusCode::BAD_REQUEST, "{typed}: {body}");
		assert!(body.contains("type 4"), "{typed}: {body}");
	}

	assert!(!asked(&notifications).contains(&"launch_campaign".to_owned()));
	let (status, body) = op(&world, &mut ada, "compose_launch", launch("4")).await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let launched = events_of(&notifications, everyone.id)
		.await
		.into_iter()
		.find(|event| event.kind == leptoskit_notifications::campaign::CampaignEventKind::Launched)
		.unwrap();
	assert_eq!(launched.by, "ada@example.com");
	assert_eq!(
		launched.detail.as_deref(),
		Some("to everyone, as a broadcast")
	);
}

/// Everyone except some people is a broadcast whatever it counts: the
/// meter says so, the review asks for the count typed, and launching needs
/// the broadcast role, a fresh sign-in and the count, as everyone does. Its
/// row and results say who it left out.
#[tokio::test(flavor = "multi_thread")]
async fn everyone_except_is_a_broadcast_whatever_it_counts() {
	use leptoskit_notifications::SendTarget;

	// Of the four people the seed knows, only Edsger isn't on the pro plan.
	let except = SendTarget::EveryoneExcept("user.plan == 'pro'".into());
	let (notifications, world) = launching(NotificationRoles::default()).await;
	let mut ada = world.ada().await;
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_estimate",
		serde_json::json!({ "target": except, "category": "news" }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let reach: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert_eq!(reach["people"], "About 1 person", "{reach}");
	assert_eq!(
		reach["broadcast"],
		"Sending to everyone except some people needs the notifications.broadcast role, which \
		 your account doesn't have, whatever the count.",
		"{reach}"
	);

	let draft = whole_draft(&notifications, except.clone(), None).await;
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_check",
		serde_json::json!({ "id": draft.id }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let checked: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert_eq!(checked["people"], 1, "{checked}");
	assert_eq!(checked["broadcast"], true, "{checked}");
	assert_eq!(checked["confirm"], "1", "{checked}");

	notifications.authorizations.lock().unwrap().clear();
	let launch = |id: uuid::Uuid, revision: u32, confirmation: &str| {
		serde_json::json!({
			"id": id,
			"revision": revision,
			"counted": 1,
			"confirmation": confirmation,
		})
	};
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_launch",
		launch(draft.id, draft.revision, "1"),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
	assert!(
		body.contains(
			"Sending to everyone except some people needs the notifications.broadcast role"
		),
		"{body}"
	);
	assert!(!asked(&notifications).contains(&"launch_campaign".to_owned()));

	// With the role: an hour-old sign-in is sent to sign in again.
	let (notifications, world) = launching(NotificationRoles::default().broadcast(["admin"])).await;
	let draft = whole_draft(&notifications, except, None).await;
	let mut stale = ada_signed_in_there_ago(&world, 60).await;
	let response = stale
		.post_json(
			&world.admin,
			ADMIN,
			&op_path("compose_launch"),
			launch(draft.id, draft.revision, "1"),
		)
		.await;
	assert_eq!(response.status(), StatusCode::FORBIDDEN);
	assert_eq!(json_body(response).await["error"], "fresh_sign_in");

	// Signed in just now, the count must be typed.
	let mut ada = world.ada().await;
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_launch",
		launch(draft.id, draft.revision, ""),
	)
	.await;
	assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
	assert!(body.contains("type 1"), "{body}");
	assert!(!asked(&notifications).contains(&"launch_campaign".to_owned()));

	let (status, body) = op(
		&world,
		&mut ada,
		"compose_launch",
		launch(draft.id, draft.revision, "1"),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let launched = events_of(&notifications, draft.id)
		.await
		.into_iter()
		.find(|event| event.kind == leptoskit_notifications::campaign::CampaignEventKind::Launched)
		.unwrap();
	assert_eq!(
		launched.detail.as_deref(),
		Some("to everyone except user.plan == 'pro', as a broadcast")
	);

	// The list and the results say who it left out.
	let (status, html) = page(&world, &mut ada, &tab_path("sent")).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(html.contains("Everyone except pro plan"), "{html}");
	let results = format!("{BASE}/notifications/campaigns/{}", draft.id);
	let (status, html) = page(&world, &mut ada, &results).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(html.contains("Everyone except pro plan"), "{html}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scheduled_launch_is_cancelled_through_the_admin() {
	let (notifications, world) = launching(NotificationRoles::default()).await;
	let mut ada = world.ada().await;
	let draft = whole_draft(
		&notifications,
		leptoskit_notifications::SendTarget::Recipients(vec![person("ada")]),
		Some(chrono::Utc::now() + chrono::Duration::days(2)),
	)
	.await;
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_launch",
		serde_json::json!({ "id": draft.id, "revision": draft.revision, "counted": 1 }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let launched: serde_json::Value = serde_json::from_str(&body).unwrap();
	assert!(
		launched["words"]
			.as_str()
			.unwrap()
			.starts_with("Scheduled for "),
		"{launched}"
	);

	// Its results offer Cancel, which asks first.
	let results = format!("{BASE}/notifications/campaigns/{}", draft.id);
	let (status, html) = page(&world, &mut ada, &results).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(outline(&html).contains("cancel-send"), "{}", outline(&html));

	let (status, body) = op(
		&world,
		&mut ada,
		"compose_cancel",
		serde_json::json!({ "id": draft.id }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	assert_eq!(serde_json::from_str::<String>(&body).unwrap(), results);
	let saved = campaign(&notifications, draft.id).await;
	assert_eq!(
		saved.state,
		leptoskit_notifications::campaign::CampaignState::Cancelled
	);
	assert_eq!(saved.cancelled_by.as_deref(), Some("ada@example.com"));

	// Once cancelled, there's nothing left to cancel.
	let (_, html) = page(&world, &mut ada, &results).await;
	assert!(!outline(&html).contains("cancel-send"));
}

// ── Learn, the glossary, Audiences' shortcut, and A5's safeguards ──────
//
// The Notifications track's lessons tick themselves from what the service
// holds and what the admin did; the glossary has the words; a row of
// Audiences starts a draft already addressed; and the delivery card and
// the test send carry the safeguards A5 left.

fn learn_path() -> String {
	format!("{BASE}/learn")
}

/// The Notifications card on the Learn hub.
fn notifications_track(html: &str) -> String {
	subtree(&regions(&outline(html), &["main"]), "learn-notifications")
}

/// Notes `note` as used, as the page does when the person does it.
async fn use_note(world: &World, browser: &mut Browser, note: &str) {
	let response = browser
		.post_json(
			&world.admin,
			ADMIN,
			&format!("{BASE}/api/preferences"),
			serde_json::json!({ "kind": "use_note", "note": note }),
		)
		.await;
	assert!(response.status().is_success(), "{:?}", response.status());
}

/// Whether lesson `slug`'s row on the hub says it's done.
fn done(track: &str, slug: &str) -> bool {
	track
		.lines()
		.any(|line| line.contains(&format!("[lesson:{slug}]")) && line.contains(": done\""))
}

/// `track` with each `just now` or `3 min ago` written `<when>`, which a
/// slow run moves.
fn undated(track: &str) -> String {
	track
		.lines()
		.map(|line| {
			let cut = line.find(" just now\"").or_else(|| {
				let before = line.strip_suffix(" min ago\"")?;
				let digits = before.trim_end_matches(|c: char| c.is_ascii_digit());
				(digits.len() < before.len()).then_some(digits.len())
			});
			match cut {
				Some(at) => format!("{} <when>\"", &line[..at]),
				None => line.to_owned(),
			}
		})
		.collect::<Vec<_>>()
		.join("\n")
}

const NOTIFICATION_LESSONS: [&str; 6] = [
	"write-a-draft",
	"address-it",
	"read-the-workings",
	"test-on-your-device",
	"schedule-or-launch",
	"read-the-results",
];

#[tokio::test(flavor = "multi_thread")]
async fn the_notifications_track_ticks_itself_from_what_the_service_holds() {
	let (notifications, world) = launching(NotificationRoles::default()).await;
	let mut ada = world.ada().await;

	// Nothing done yet: every lesson is listed, to do.
	let (status, html) = page(&world, &mut ada, &learn_path()).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	let track = notifications_track(&html);

	for slug in NOTIFICATION_LESSONS {
		assert!(
			track.contains(&format!("[lesson:{slug}]")),
			"{slug}: {track}"
		);
		assert!(!done(&track, slug), "{slug}: {track}");
	}

	assert!(track.contains("0/6"), "{track}");

	// Ada writes a draft and addresses it to a topic.
	let (status, body) = op(&world, &mut ada, "compose_new", serde_json::json!({})).await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let id = edited(&serde_json::from_str::<String>(&body).unwrap());
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_save",
		serde_json::json!({
			"id": id,
			"revision": 1,
			"message": fields("Half price today"),
			"audience": { "topic": "news.product" },
		}),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let (_, html) = page(&world, &mut ada, &learn_path()).await;
	let track = notifications_track(&html);
	assert!(done(&track, "write-a-draft"), "{track}");

	assert!(done(&track, "address-it"), "{track}");
	assert!(track.contains("You wrote “Spring sale”"), "{track}");
	assert!(track.contains("news.product"), "{track}");
	assert!(!done(&track, "test-on-your-device"), "{track}");

	// The lesson on testing points at the test on her draft.
	let (status, html) = page(
		&world,
		&mut ada,
		&format!("{BASE}/learn/notifications/test-on-your-device"),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{html}");
	let lesson = regions(&outline(&html), &["main"]);
	assert!(lesson.contains("[points-at:composer-test]"), "{lesson}");
	assert!(
		lesson.contains(&format!("href={BASE}/notifications/campaigns/{id}/edit")),
		"{lesson}"
	);
	assert!(lesson.contains("Not yet."), "{lesson}");

	// She opens the Workings, tests it on her phone, sends it, and reads
	// its results.
	use_note(&world, &mut ada, "notification-workings").await;
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_test",
		serde_json::json!({ "id": id }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let (_, html) = page(&world, &mut ada, &learn_path()).await;
	let track = notifications_track(&html);
	assert!(done(&track, "read-the-workings"), "{track}");
	assert!(done(&track, "test-on-your-device"), "{track}");
	assert!(
		track.contains("You sent a test of “Spring sale” to your own devices"),
		"{track}"
	);

	assert!(!done(&track, "schedule-or-launch"), "{track}");

	let (status, body) = op(
		&world,
		&mut ada,
		"compose_check",
		serde_json::json!({ "id": id }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let checked: serde_json::Value = serde_json::from_str(&body).unwrap();
	let saved = campaign(&notifications, id).await;
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_launch",
		serde_json::json!({ "id": id, "revision": saved.revision, "counted": checked["people"] }),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	use_note(&world, &mut ada, "notification-results").await;

	let (_, html) = page(&world, &mut ada, &learn_path()).await;
	let track = notifications_track(&html);

	for slug in NOTIFICATION_LESSONS {
		assert!(done(&track, slug), "{slug}: {track}");
	}

	assert!(track.contains("You launched “Spring sale”"), "{track}");
	assert!(!html.contains(NOTIFICATIONS_TOKEN), "the token stays home");
	insta::assert_snapshot!("learn_notifications", undated(&track));

	// Every lesson's page says it holds, and points at its station.
	for slug in NOTIFICATION_LESSONS {
		let (status, html) = page(
			&world,
			&mut ada,
			&format!("{BASE}/learn/notifications/{slug}"),
		)
		.await;
		assert_eq!(status, StatusCode::OK, "{slug}: {html}");
		let lesson = regions(&outline(&html), &["main"]);
		assert!(lesson.contains("[points-at:"), "{slug}: {lesson}");
		assert!(!lesson.contains("Not yet."), "{slug}: {lesson}");
	}
}

#[tokio::test(flavor = "multi_thread")]
async fn the_lessons_point_at_the_composers_stations() {
	let (_notifications, world) = launching(NotificationRoles::default()).await;
	let mut ada = world.ada().await;

	for (slug, points_at) in [
		("write-a-draft", "write-notification"),
		("address-it", "workings-tab:notification:address"),
		("read-the-workings", "workings-tab:notification:write"),
		("test-on-your-device", "composer-test"),
		("schedule-or-launch", "review-send"),
		("read-the-results", "results-people"),
	] {
		let (status, html) = page(
			&world,
			&mut ada,
			&format!("{BASE}/learn/notifications/{slug}"),
		)
		.await;
		assert_eq!(status, StatusCode::OK, "{slug}: {html}");
		let lesson = regions(&outline(&html), &["main"]);
		assert!(
			lesson.contains(&format!("[points-at:{points_at}]")),
			"{slug}: {lesson}"
		);
	}

	let (status, _) = page(
		&world,
		&mut ada,
		&format!("{BASE}/learn/notifications/no-such-lesson"),
	)
	.await;
	assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_service_the_notifications_track_says_what_to_set() {
	let world = world().await;
	let mut ada = world.ada().await;

	let (status, html) = page(&world, &mut ada, &learn_path()).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	let track = notifications_track(&html);
	assert!(
		track.contains("LEPTOSKIT_SERVICE_NOTIFICATIONS_URL"),
		"{track}"
	);
	assert!(track.contains("[lesson:write-a-draft]"), "{track}");
	assert!(!done(&track, "write-a-draft"), "{track}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_that_doesnt_answer_leaves_the_track_unchecked_and_says_so() {
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let url = format!("http://{}", listener.local_addr().unwrap());
	drop(listener);
	let world = world_with_notifications(
		Some(leptoskit_admin::NotificationsService::new(
			&url,
			NOTIFICATIONS_TOKEN,
		)),
		None,
	)
	.await;
	let mut ada = world.ada().await;

	let (status, html) = page(&world, &mut ada, &learn_path()).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	let track = notifications_track(&html);
	assert!(track.contains("didn't answer"), "{track}");
	assert!(!done(&track, "write-a-draft"), "{track}");
	assert!(!html.contains(NOTIFICATIONS_TOKEN), "the token stays home");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_who_may_read_notifications_sees_the_track_and_isnt_asked_for_it() {
	let notifications = notifications_service().await;
	notifications.seed().await;
	let world = world_with_notifications(
		Some(notifications.connection(NOTIFICATIONS_TOKEN)),
		Some(NotificationRoles::default().read(["messaging"])),
	)
	.await;
	let mut ada = world.ada().await;

	let (status, html) = page(&world, &mut ada, &learn_path()).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(!html.contains("learn-notifications"), "{html}");
	assert!(!html.contains("lesson:write-a-draft"), "{html}");
	let (status, _) = page(
		&world,
		&mut ada,
		&format!("{BASE}/learn/notifications/write-a-draft"),
	)
	.await;
	assert_eq!(status, StatusCode::NOT_FOUND);
	assert!(
		notifications.rpc_calls().is_empty(),
		"the service was asked"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lesson_says_what_a_reader_without_the_role_needs() {
	let notifications = notifications_service().await;
	notifications.seed().await;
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

	let (_, html) = page(&world, &mut ada, &learn_path()).await;
	let track = notifications_track(&html);
	let row = |slug: &str| subtree(&track, &format!("lesson:{slug}"));
	assert!(
		row("write-a-draft").contains("Needs the role that writes notifications"),
		"{track}"
	);
	assert!(
		row("schedule-or-launch").contains("Needs the role that sends notifications"),
		"{track}"
	);
	assert!(!row("read-the-workings").contains("Needs"), "{track}");

	// Up next is never a lesson they can't do.
	let up_next = subtree(&regions(&outline(&html), &["main"]), "up-next");
	assert!(!up_next.contains("Write a draft"), "{up_next}");

	let (_, html) = page(
		&world,
		&mut ada,
		&format!("{BASE}/learn/notifications/schedule-or-launch"),
	)
	.await;
	let lesson = regions(&outline(&html), &["main"]);
	assert!(
		lesson.contains("Needs the role that sends notifications"),
		"{lesson}"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_glossary_explains_the_words_notifications_use() {
	let world = world().await;
	let mut ada = world.ada().await;

	let (status, html) = page(&world, &mut ada, &format!("{BASE}/learn/glossary")).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	let glossary = subtree(
		&regions(&outline(&html), &["main"]),
		"glossary-notifications",
	);
	for term in [
		"Topic",
		"Condition",
		"Registry",
		"Fanout",
		"Opt-out",
		"Provider acceptance",
		"Silent message",
	] {
		assert!(
			glossary.contains(&format!("\"{term}\"")),
			"{term}: {glossary}"
		);
	}
	insta::assert_snapshot!("glossary_notifications", glossary);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_of_audiences_starts_a_draft_already_addressed_to_it() {
	let (notifications, world, _) = seeded().await;
	let mut ada = world.ada().await;

	// Every topic and every value shown offers it.
	let path = format!("{BASE}/notifications/audiences");
	let (status, html) = page(&world, &mut ada, &path).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	let screen = regions(&outline(&html), &["main"]);
	assert!(screen.contains("[write-to:topic:news.product]"), "{screen}");
	assert!(screen.contains("[write-to:user.plan:pro]"), "{screen}");
	assert_eq!(
		screen.matches("[write-to:").count(),
		screen.matches("[topic-row]").count() + screen.matches("[value-row]").count(),
		"{screen}"
	);

	// Pressing one starts a draft as Ada, addressed to the row.
	for (audience, target) in [
		(
			serde_json::json!({ "topic": "news.product" }),
			leptoskit_notifications::SendTarget::Topic("news.product".into()),
		),
		(
			serde_json::json!({ "condition": "user.plan == 'pro'" }),
			leptoskit_notifications::SendTarget::Condition("user.plan == 'pro'".into()),
		),
	] {
		let (status, body) = op(
			&world,
			&mut ada,
			"compose_new",
			serde_json::json!({ "audience": audience }),
		)
		.await;
		assert_eq!(status, StatusCode::OK, "{body}");
		let made = campaign(
			&notifications,
			edited(&serde_json::from_str::<String>(&body).unwrap()),
		)
		.await;
		assert_eq!(made.draft.target, Some(target));
		assert_eq!(made.created_by, "ada@example.com");
	}

	// One that isn't an audience is refused with why, before the service
	// is asked to make anything.
	notifications.authorizations.lock().unwrap().clear();
	let (status, body) = op(
		&world,
		&mut ada,
		"compose_new",
		serde_json::json!({ "audience": { "condition": "user.plan ==" } }),
	)
	.await;
	assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
	assert!(body.contains("The audience isn't one"), "{body}");
	assert!(
		!asked(&notifications).contains(&"create_campaign".to_owned()),
		"{:?}",
		asked(&notifications)
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn who_may_only_read_audiences_isnt_offered_a_draft() {
	let notifications = notifications_service().await;
	notifications.seed().await;
	let world = world_with_notifications(
		Some(notifications.connection(NOTIFICATIONS_TOKEN)),
		Some(NotificationRoles::default().compose(["writer"])),
	)
	.await;
	let mut ada = world.ada().await;

	let (status, html) = page(&world, &mut ada, &format!("{BASE}/notifications/audiences")).await;
	assert_eq!(status, StatusCode::OK, "{html}");
	assert!(!html.contains("write-to:"), "{}", outline(&html));
	let (status, _) = op(
		&world,
		&mut ada,
		"compose_new",
		serde_json::json!({ "audience": { "topic": "news.product" } }),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN);
}

/// A draft made through the service, shown at `visible_at` and expiring
/// at `expires_at`.
async fn scheduled_draft(
	notifications: &NotificationsFixture,
	visible_at: chrono::DateTime<chrono::Utc>,
	expires_at: Option<chrono::DateTime<chrono::Utc>>,
) -> uuid::Uuid {
	notifications
		.app()
		.call(leptoskit_notifications::campaign::CreateCampaign {
			draft: leptoskit_notifications::campaign::CampaignDraft {
				name: "Spring sale".into(),
				spec: leptoskit_notifications::SendSpec {
					category: "news".into(),
					title: "Half price today".into(),
					body: "Everything in the shop.".into(),
					visible_at: Some(visible_at),
					expires_at,
					..leptoskit_notifications::SendSpec::default()
				},
				target: Some(leptoskit_notifications::SendTarget::Topic(
					"news.product".into(),
				)),
				note: None,
			},
			by: "grace@example.com".into(),
		})
		.await
		.unwrap()
		.id
}

#[tokio::test(flavor = "multi_thread")]
async fn the_delivery_card_warns_of_a_far_schedule_and_an_expiry_close_to_it() {
	let (notifications, world) = launching(NotificationRoles::default()).await;
	let mut ada = world.ada().await;
	let now = chrono::Utc::now();
	let cautions = |html: &str| {
		subtree(
			&subtree(&outline(html), "composer-delivery"),
			"delivery-caution",
		)
	};

	let far = scheduled_draft(&notifications, now + chrono::Duration::days(40), None).await;
	let (status, html) = page(
		&world,
		&mut ada,
		&format!("{BASE}/notifications/campaigns/{far}/edit"),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{html}");
	let said = cautions(&html);
	assert!(said.contains("more than 30 days ahead"), "{said}");
	assert!(!said.contains("expires"), "{said}");

	let soon = now + chrono::Duration::days(2);
	let close = scheduled_draft(
		&notifications,
		soon,
		Some(soon + chrono::Duration::minutes(30)),
	)
	.await;
	let (_, html) = page(
		&world,
		&mut ada,
		&format!("{BASE}/notifications/campaigns/{close}/edit"),
	)
	.await;
	let said = cautions(&html);
	assert!(
		said.contains("expires less than an hour after it shows"),
		"{said}"
	);
	assert!(!said.contains("30 days"), "{said}");

	let fine = scheduled_draft(&notifications, soon, Some(soon + chrono::Duration::days(1))).await;
	let (_, html) = page(
		&world,
		&mut ada,
		&format!("{BASE}/notifications/campaigns/{fine}/edit"),
	)
	.await;
	assert_eq!(cautions(&html), "", "nothing to warn of");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_sends_are_limited_per_admin() {
	let (notifications, world) = launching(NotificationRoles::default()).await;
	let mut ada = world.ada().await;
	let draft = whole_draft(
		&notifications,
		leptoskit_notifications::SendTarget::Topic("news.product".into()),
		None,
	)
	.await;
	let test = serde_json::json!({ "id": draft.id });

	for _ in 0..10 {
		let (status, body) = op(&world, &mut ada, "compose_test", test.clone()).await;
		assert_eq!(status, StatusCode::OK, "{body}");
	}

	notifications.authorizations.lock().unwrap().clear();
	let (status, body) = op(&world, &mut ada, "compose_test", test.clone()).await;
	assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
	assert!(body.contains("10 tests"), "{body}");
	assert_eq!(
		asked(&notifications),
		Vec::<String>::new(),
		"the service wasn't asked"
	);
	let tested = events_of(&notifications, draft.id)
		.await
		.into_iter()
		.filter(|event| event.kind == leptoskit_notifications::campaign::CampaignEventKind::Tested)
		.count();
	assert_eq!(tested, 10);

	// The limit is Ada's own: Grace, another admin, isn't held by it. The
	// admin can't tell who she is in the service, so she has nowhere to
	// test, which it says.
	let mut grace = Browser::default();
	world.notes_sign_in(&mut grace, "grace@example.com").await;
	world.promote("grace").await;
	world.continue_with_notes(&mut grace).await;
	let (status, body) = op(&world, &mut grace, "compose_test", test).await;
	assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
	assert!(body.contains("can't tell who you are"), "{body}");
}
