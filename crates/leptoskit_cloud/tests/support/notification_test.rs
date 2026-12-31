//! `test_notification`: who it goes to, and which step it says failed.

use std::sync::Arc;
use std::sync::Mutex;

use leptoskit_auth::AccountOverview;
use leptoskit_auth::EmailInfo;
use leptoskit_auth::MfaStatus;
use leptoskit_cloud::server::AppAnswer;
use leptoskit_cloud::server::AppCall;
use leptoskit_cloud::server::AppDoor;
use leptoskit_cloud::server::AppFuture;
use leptoskit_cloud::server::AppRoutes;
use leptoskit_cloud::tables::AuditEvent;
use leptoskit_db::Id;
use leptoskit_db::Timestamp;
use serde_json::Value;
use serde_json::json;

use super::Answer;
use super::As;
use super::databases::place;
use super::notifications::ask;
use super::notifications::hub;
use super::notifications::ship;
use super::notifications::with_hub;
use super::notifications::with_notifications;
use super::shipping::Shop;

/// The app and its notifications service, as the control plane reaches
/// them: the accounts the app has, and what the service answers a test
/// send with.
#[derive(Clone, Debug, Default)]
struct Scripted {
	inner: Arc<Mutex<Script>>,
}

#[derive(Debug, Default)]
struct Script {
	/// Each account's main address, and whether it's confirmed.
	accounts: Vec<(Id<leptoskit_auth::Account>, &'static str, bool)>,
	/// What the app answers instead, for one without the platform's routes.
	app_instead: Option<(u16, Value)>,
	/// The service's status and body, or `None` for one that is down.
	service: Option<(u16, String)>,
	sends: Vec<Sent>,
}

#[derive(Clone, Debug)]
struct Sent {
	url: String,
	token: String,
	body: Value,
}

impl Scripted {
	fn set(&self, change: impl FnOnce(&mut Script)) {
		change(&mut self.inner.lock().unwrap());
	}

	fn sends(&self) -> Vec<Sent> {
		self.inner.lock().unwrap().sends.clone()
	}

	fn app(script: &Script, url: &reqwest::Url) -> (u16, Value) {
		if let Some(answer) = &script.app_instead {
			return answer.clone();
		}

		let path = url.path();

		if path == "/auth/operator/accounts" {
			let (_, wanted) = url.query_pairs().next().expect("a search");
			let found: Vec<Value> = script
				.accounts
				.iter()
				.filter(|(_, email, _)| email.contains(&*wanted))
				.map(|(id, email, _)| {
					json!({
						"id": id,
						"email": email,
						"created_at": leptoskit_db::now(),
						"disabled": false,
						"locked": false,
					})
				})
				.collect();
			return (200, json!(found));
		}

		let (id, email, confirmed) = script
			.accounts
			.iter()
			.find(|(id, ..)| path == format!("/auth/operator/accounts/{id}"))
			.expect("an account the app has");
		(
			200,
			serde_json::to_value(overview(*id, email, *confirmed)).unwrap(),
		)
	}
}

fn overview(id: Id<leptoskit_auth::Account>, email: &str, confirmed: bool) -> AccountOverview {
	let now: Timestamp = leptoskit_db::now();

	AccountOverview {
		id,
		created_at: now,
		disabled: None,
		locked_until: None,
		operator: false,
		emails: vec![EmailInfo {
			id: Id::new(),
			email: email.to_owned(),
			primary: true,
			verified_at: confirmed.then_some(now),
			created_at: now,
		}],
		mfa: MfaStatus::default(),
		passkeys: Vec::new(),
		identities: Vec::new(),
		wallets: Vec::new(),
		devices: Vec::new(),
		activity: Vec::new(),
		organizations: Vec::new(),
	}
}

impl AppRoutes for Scripted {
	fn send(&self, call: AppCall) -> AppFuture<'_> {
		Box::pin(async move {
			let mut script = self.inner.lock().unwrap();
			let url: reqwest::Url = call.url.parse().expect("an address");
			assert_eq!(url.scheme(), "https");

			if call.door == AppDoor::Operator {
				let (status, body) = Self::app(&script, &url);
				return Ok(AppAnswer {
					status,
					body: body.to_string().into_bytes(),
				});
			}

			script.sends.push(Sent {
				url: call.url,
				token: call.token,
				body: serde_json::from_slice(&call.body.expect("arguments")).unwrap(),
			});
			let (status, body) = script.service.clone().ok_or("it is down")?;
			Ok(AppAnswer {
				status,
				body: body.into_bytes(),
			})
		})
	}
}

async fn app() -> (super::App, Scripted) {
	let scripted = Scripted::default();
	let apps = Arc::new(scripted.clone());
	let app = super::app_with(
		leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await,
		move |config| config.apps = Some(apps),
	)
	.await;
	(app, scripted)
}

async fn test(shop: &Shop<'_>, caller: As<'_>) -> Answer {
	shop.app
		.call("test_notification", place(shop, "production"), caller)
		.await
}

/// The step the owner's test failed at, and why.
async fn stopped(shop: &Shop<'_>) -> (String, String) {
	let answer = test(shop, shop.as_ana()).await.expect(200).json();
	let text = |field: &str| {
		answer["failed"][field]
			.as_str()
			.unwrap_or_default()
			.to_owned()
	};
	(text("step"), text("reason"))
}

/// Ships an app with notifications and has the hub serve it. Returns the
/// tenant's token.
async fn served(shop: &Shop<'_>, problems: Value) -> String {
	with_hub(shop, "eu-one").await;
	ship(shop, "production", b"first", with_notifications()).await;
	let hub = hub(shop, "eu-one").await;
	let tenant = ask(&hub, json!([])).await["changed"][0].clone();
	hub.call(
		"report_notifications",
		json!({
			"tenants": [{
				"tenant": tenant["tenant"],
				"version": tenant["version"],
				"state": "serving",
				"problems": problems,
			}],
		}),
	)
	.await
	.expect(200);
	tenant["secrets"]["token"]
		.as_str()
		.expect("a token")
		.to_owned()
}

/// The test goes to the caller's own account in the app and to nobody
/// else: not to an account that only contains or claims their address, not
/// for an API token, and not for someone who can't manage the app's users.
pub async fn a_test_goes_to_the_callers_own_account() {
	let (app, scripted) = app().await;
	let shop = Shop::open(&app).await;
	let token = served(&shop, json!([])).await;
	let (other, claimed, own) = (Id::new(), Id::new(), Id::new());
	scripted.set(|script| {
		script.accounts = vec![(other, "diana@example.com", true)];
		script.service = Some((
			200,
			json!([
				{ "endpoint": uuid::Uuid::nil(), "platform": "web_push", "state": "accepted", "reason": null },
			])
			.to_string(),
		));
	});

	let (step, reason) = stopped(&shop).await;
	assert_eq!(step, "account");
	assert!(reason.contains("ana@example.com"), "{reason}");
	scripted.set(|script| script.accounts.push((claimed, "ana@example.com", false)));
	assert_eq!(stopped(&shop).await.0, "account", "only claimed");
	assert!(scripted.sends().is_empty(), "nobody was sent anything");

	scripted.set(|script| {
		script.accounts.pop();
		script.accounts.push((own, "ana@example.com", true));
	});
	let answer = test(&shop, shop.as_ana()).await.expect(200).json();
	assert_eq!(
		answer,
		json!({ "devices": [{ "platform": "web_push", "accepted": true }] })
	);
	let sends = scripted.sends();
	assert_eq!(sends.len(), 1);
	assert!(
		sends[0]
			.url
			.ends_with("/_leptoskit/services/notifications/rpc/send_test"),
		"{}",
		sends[0].url
	);
	assert_eq!(sends[0].token, token, "signed as the app");
	assert_eq!(sends[0].body["person"], json!(own));

	// Neither a token nor a stranger sends one, and nobody is named.
	let (api, _) = app
		.token(
			shop.as_ana(),
			&shop.org,
			&["manage", "users", "deploy"],
			None,
		)
		.await;
	test(&shop, As::Bearer(&api))
		.await
		.refused(403, "person_required");
	let bo = app.sign_in("bo@example.com").await;
	assert_eq!(test(&shop, As::Session(&bo)).await.status, 404);
	assert_eq!(scripted.sends().len(), 1);

	let tests = AuditEvent::query()
		.all(&app.system())
		.await
		.unwrap()
		.into_iter()
		.filter(|event| event.action == "notifications.test")
		.count();
	assert_eq!(tests, 3, "each of Ana's");
}

/// Every way a test stops says which step it was and what to do.
pub async fn a_test_says_which_step_failed() {
	let (app, scripted) = app().await;
	let shop = Shop::open(&app).await;
	let own = Id::new();
	scripted.set(|script| script.accounts = vec![(own, "ana@example.com", true)]);

	let (step, reason) = stopped(&shop).await;
	assert_eq!(step, "service");
	assert!(reason.contains("[services.notifications]"), "{reason}");
	served(
		&shop,
		json!([{ "provider": "apns", "reason": "APNs needs a team ID" }]),
	)
	.await;

	// An app from before the platform's routes, then one with them.
	for (status, refusal) in [
		(404, json!("not found")),
		(401, json!({ "error": "signed_out", "message": "sign in" })),
	] {
		scripted.set(|script| script.app_instead = Some((status, refusal)));
		let (step, reason) = stopped(&shop).await;
		assert_eq!(step, "account");
		assert!(reason.contains("auth-platform"), "{reason}");
	}

	scripted.set(|script| script.app_instead = Some((500, json!({}))));
	let (step, reason) = stopped(&shop).await;
	assert_eq!(step, "account");
	assert!(reason.contains("didn't answer"), "{reason}");
	scripted.set(|script| script.app_instead = None);

	let outcome = |platform: &str, state: &str, reason: Value| json!({ "endpoint": uuid::Uuid::nil(), "platform": platform, "state": state, "reason": reason });

	for (service, expected, says) in [
		(None, "send", "didn't answer"),
		(
			Some((403, "ServerError|no".to_owned())),
			"send",
			"deploy again",
		),
		(Some((404, String::new())), "send", "public = true"),
		(Some((502, String::new())), "send", "502"),
		(Some((200, "<html>".to_owned())), "send", "can't read"),
		(
			Some((400, "Args|push is paused on this server".to_owned())),
			"provider",
			"push is paused on this server",
		),
		(
			Some((200, "[]".to_owned())),
			"device",
			"turn notifications on",
		),
	] {
		scripted.set(|script| script.service.clone_from(&service));
		let (step, reason) = stopped(&shop).await;
		assert_eq!(step, expected, "{service:?}");
		assert!(reason.contains(says), "{service:?}: {reason}");
	}

	scripted.set(|script| {
		script.service = Some((
			200,
			json!([
				outcome("apns", "rejected", json!("transport_unavailable")),
				outcome("fcm", "rejected", json!("transport_unavailable")),
				outcome("web_push", "skipped", json!("unregistered")),
				outcome("fcm", "rejected", json!("operator_configuration")),
				outcome("web_push", "rejected", json!("operator_configuration")),
				outcome("web_push", "rejected", Value::Null),
				outcome("web_push", "rejected", json!("oversized")),
			])
			.to_string(),
		));
	});
	let answer = test(&shop, shop.as_ana()).await.expect(200).json();
	assert_eq!(answer["failed"]["step"], "provider");
	let devices = answer["devices"].as_array().expect("devices");

	for (device, says) in devices.iter().zip([
		"APNs needs a team ID",
		"fcm isn't set up",
		"registration has ended",
		"the same Firebase project",
		"enrolled with an older one",
		"try again",
		"oversized",
	]) {
		assert_eq!(device["accepted"], false);
		let reason = device["reason"].as_str().expect("a reason");
		assert!(reason.contains(says), "{reason}");
	}
	assert_eq!(devices.len(), 7);
}
