//! Hosted notifications, written once and run on SQLite (`deployments.rs`)
//! and Postgres (`postgres.rs`), as `databases.rs`'s scenarios are.

use leptoskit_cloud::tables::NotificationLease;
use leptoskit_cloud::tables::NotificationTenant;
use leptoskit_cloud::tables::SecretLease;
use leptoskit_cloud::tables::UsageTotal;
use serde_json::Value;
use serde_json::json;

use super::App;
use super::As;
use super::databases::place;
use super::databases::staging;
use super::shipping::Shop;
use super::shipping::Worker;
use super::shipping::applied;
use super::shipping::built;
use super::shipping::pair;
use super::shipping::register_cluster;

const HUB_HOST: &str = "hub.leptoskit-notifications.svc.cluster.local";

/// The app's `[services.notifications]`, as the CLI reports it.
pub fn with_notifications() -> Value {
	json!({
		"database": "sqlite",
		"services": {
			"notifications": {
				"public": true,
				"database": true,
				"forward_identity": true,
				"hosted": "notifications",
			},
		},
	})
}

/// Tells the control plane `cluster` has a Postgres server and a
/// notifications hub.
pub async fn with_hub(shop: &Shop<'_>, cluster: &str) {
	shop.app
		.call(
			"set_cluster_facts",
			json!({
				"name": cluster,
				"facts": {
					"runtime_class": "gvisor",
					"wakes_sleeping": true,
					"postgres": {
						"namespace": "leptoskit-postgres",
						"host": "postgres-rw.leptoskit-postgres.svc",
						"port": 5432,
						"tls": true,
					},
					"notifications": {
						"namespace": "leptoskit-notifications",
						"host": HUB_HOST,
						"port": 8080,
					},
				},
			}),
			shop.as_ops(),
		)
		.await
		.expect(200);
}

/// Pairs `cluster`'s notifications hub.
pub async fn hub<'a>(shop: &Shop<'a>, cluster: &str) -> Worker<'a> {
	pair(
		shop.app,
		&shop.ops,
		json!({ "role": "notifications", "cluster": cluster }),
		&format!("{cluster}-notifications"),
	)
	.await
}

/// Deploys `bytes` with `app` to `environment`, builds it, and applies its
/// release. Returns the release the cluster's worker was given.
pub async fn ship(shop: &Shop<'_>, environment: &str, bytes: &[u8], app: Value) -> Value {
	let digest = shop.upload(bytes).await;
	shop.deploy(environment, &digest, app).await.expect(200);
	let job = shop.build.take().await;
	shop.build
		.finish(&job, built(&job, bytes, &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	shop.cluster.finish(&release, applied()).await.expect(200);
	release
}

async fn summary(shop: &Shop<'_>, environment: &str) -> Value {
	shop.app
		.call("notifications", place(shop, environment), shop.as_ana())
		.await
		.expect(200)
		.json()
}

async fn set(shop: &Shop<'_>, operation: &str, name: &str, value: &str) {
	let mut args = place(shop, "production");
	args["name"] = json!(name);
	args["value"] = json!(value);
	shop.app
		.call(operation, args, shop.as_ana())
		.await
		.expect(200);
}

/// What the hub is told, holding `known`.
pub async fn ask(hub: &Worker<'_>, known: Value) -> Value {
	hub.call("notification_tenants", json!({ "known": known }))
		.await
		.expect(200)
		.json()
}

/// An app that declares `[services.notifications]` becomes a tenant of its
/// cluster's hub: no process of its own, a database on the cluster's
/// Postgres, a token the app and the hub share, and the push settings
/// given to the hub alone. The hub's word and its pushes are kept.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn an_app_with_notifications_is_served_by_the_hub(app: &App) {
	let shop = Shop::open(app).await;
	let digest = shop.upload(b"first").await;

	// The cluster has no hub yet.
	shop.deploy("production", &digest, with_notifications())
		.await
		.refused(400, "notifications_unavailable");
	assert_eq!(summary(&shop, "production").await, Value::Null);
	with_hub(&shop, "eu-one").await;

	// The push settings are the environment's, under the service's own
	// names, which the reserved prefix lets through and nothing else.
	set(
		&shop,
		"set_secret",
		"LEPTOSKIT_NOTIFICATIONS_APNS_KEY_P8",
		"-----BEGIN PRIVATE KEY-----apns",
	)
	.await;
	set(
		&shop,
		"set_variable",
		"LEPTOSKIT_NOTIFICATIONS_APNS_KEY_ID",
		"KEY123",
	)
	.await;
	let mut reserved = place(&shop, "production");
	reserved["name"] = json!("LEPTOSKIT_NOTIFICATIONS_DATABASE_URL");
	reserved["value"] = json!("postgres://elsewhere");
	app.call("set_secret", reserved.clone(), shop.as_ana())
		.await
		.refused(400, "invalid_name");
	// Which hosts it may send to is the operator's to widen, not a tenant's.
	reserved["name"] = json!("LEPTOSKIT_NOTIFICATIONS_WEB_PUSH_EXTRA_HOSTS");
	app.call("set_secret", reserved.clone(), shop.as_ana())
		.await
		.refused(400, "invalid_name");

	// A private key is a secret, never a variable anyone viewing can read.
	reserved["name"] = json!("LEPTOSKIT_NOTIFICATIONS_APNS_KEY_P8");
	app.call("set_variable", reserved, shop.as_ana())
		.await
		.refused(400, "invalid_name");

	let release = ship(&shop, "production", b"first", with_notifications()).await;
	let made = summary(&shop, "production").await;
	let tenant = made["tenant"].as_str().expect("a tenant").to_owned();
	let database = made["database"].as_str().expect("a database").to_owned();
	assert!(
		database.starts_with("ntf_") && database.len() == 36,
		"{database}"
	);
	// Web push needs no setting: the cloud made its key.
	assert_eq!(made["providers"], json!(["apns", "web_push"]));
	assert_eq!(made["managed_web_push"], true);
	assert_eq!(made["problems"], json!([]));
	assert_eq!(
		made["settings"],
		json!([
			"LEPTOSKIT_NOTIFICATIONS_APNS_KEY_ID",
			"LEPTOSKIT_NOTIFICATIONS_APNS_KEY_P8"
		])
	);
	// Applied, and the hub hasn't said it serves it yet.
	assert_eq!(made["state"], json!({ "state": "waiting" }));

	// The release makes the database, runs no process for the service,
	// bridges to the hub, and gives the app its address and token.
	let input = &release["input"];
	assert_eq!(
		input["notifications"],
		json!({ "name": database, "role": database, "size": "shared", "backups": "daily" })
	);
	let spec = &input["spec"];
	assert_eq!(spec["processes"].as_array().map(Vec::len), Some(1));
	assert_eq!(
		spec["platform"],
		json!([{
			"name": "notifications",
			"namespace": "leptoskit-notifications",
			"host": HUB_HOST,
			"port": 8080,
		}])
	);
	assert!(
		spec["routes"]
			.as_array()
			.expect("routes")
			.iter()
			.any(|route| {
				route["process"] == "notifications"
					&& route["path_prefix"] == "/_leptoskit/services/notifications/"
			}),
		"{spec}"
	);
	let process = &spec["processes"][0];
	let url = format!("http://{HUB_HOST}:8080/t/{}", tenant.replace('-', ""));

	assert_eq!(
		process["env"]["LEPTOSKIT_SERVICE_NOTIFICATIONS_URL"],
		url.as_str()
	);
	assert_eq!(
		process["env"]["LEPTOSKIT_SERVICE_NOTIFICATIONS_IDENTITY"],
		"forward"
	);
	// The settings are the hub's, never the app's.
	assert_eq!(
		process["secret_env"],
		json!({ "LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN": "LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN" })
	);
	assert!(
		process["env"]
			.get("LEPTOSKIT_NOTIFICATIONS_APNS_KEY_ID")
			.is_none(),
		"{process}"
	);
	let secrets = release["secrets"].as_object().expect("secrets");
	let mut names: Vec<&String> = secrets.keys().collect();
	names.sort_unstable();
	assert_eq!(
		names,
		[
			"LEPTOSKIT_NOTIFICATIONS_DATABASE_URL",
			"LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN"
		]
	);

	let token = secrets["LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN"]
		.as_str()
		.expect("a token")
		.to_owned();
	assert_eq!(token.len(), 64, "{token}");
	let address = secrets["LEPTOSKIT_NOTIFICATIONS_DATABASE_URL"]
		.as_str()
		.expect("an address")
		.to_owned();
	assert!(
		address.starts_with(&format!("postgres://{database}:")),
		"{address}"
	);
	let system = app.system();
	let leases = SecretLease::query().all(&system).await.expect("leases");
	assert_eq!(leases.len(), 2, "{leases:?}");

	// Only a notifications worker asks for tenants.
	shop.cluster
		.call("notification_tenants", json!({}))
		.await
		.refused(403, "notifications_worker_required");
	app.call("notification_tenants", json!({}), shop.as_ana())
		.await
		.refused(403, "worker_required");

	// The hub takes no jobs; it asks, and is given the tenant whole.
	let hub = hub(&shop, "eu-one").await;
	hub.call("claim", json!({ "wait_seconds": 0 }))
		.await
		.refused(403, "notifications_worker_takes_no_jobs");
	let answer = ask(&hub, json!([])).await;
	assert_eq!(answer["removed"], json!([]));
	assert_eq!(answer["more"], false);
	let given = &answer["changed"][0];
	assert_eq!(given["tenant"], tenant.as_str());
	assert_eq!(given["environment"]["environment"]["slug"], "production");

	let hostnames = given["hostnames"].as_array().expect("hostnames");
	assert_eq!(hostnames.len(), 1, "{given}");
	assert_eq!(
		given["origin"],
		format!("https://{}", hostnames[0].as_str().expect("a hostname"))
	);
	assert_eq!(given["usage_cursor"], Value::Null);
	assert_eq!(given["secrets"]["token"], token.as_str());
	assert_eq!(given["secrets"]["database_url"], address.as_str());
	assert_eq!(
		given["secrets"]["settings"],
		json!({
			"LEPTOSKIT_NOTIFICATIONS_APNS_KEY_ID": "KEY123",
			"LEPTOSKIT_NOTIFICATIONS_APNS_KEY_P8": "-----BEGIN PRIVATE KEY-----apns",
		})
	);
	let web_push = given["secrets"]["web_push"].clone();
	let (web_private, web_public) = web_push_of(given);
	assert_eq!((web_private.len(), web_public.len()), (43, 87));
	let version = given["version"].as_i64().expect("a version");

	let given_leases = NotificationLease::query()
		.all(&system)
		.await
		.expect("leases");
	assert_eq!(given_leases.len(), 1, "{given_leases:?}");
	assert_eq!(given_leases[0].version, version);
	assert_eq!(given_leases[0].names.0.len(), 5);
	assert!(
		given_leases[0]
			.names
			.0
			.contains(&"WEB_PUSH_KEY (managed)".to_owned()),
		"{given_leases:?}"
	);

	// Holding it, the hub is told nothing new.
	let known = json!([{ "tenant": tenant, "version": version }]);
	let again = ask(&hub, known.clone()).await;
	assert_eq!(again["changed"], json!([]));
	assert_eq!(again["removed"], json!([]));

	// It says it serves it, and counts its pushes once.
	let reported = hub
		.call(
			"report_notifications",
			json!({
				"tenants": [{
					"tenant": tenant,
					"version": version,
					"state": "serving",
					"problems": [{
						"provider": "apns",
						"reason": format!("apns is half configured; {token} {web_private}"),
					}],
				}],
				"usage": [{ "tenant": tenant, "after": null, "until": "c1", "pushes": 5 }],
			}),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(reported["tenants"], 1);
	assert_eq!(reported["cursors"][tenant.as_str()], "c1");
	let replayed = hub
		.call(
			"report_notifications",
			json!({ "usage": [{ "tenant": tenant, "after": null, "until": "c1", "pushes": 5 }] }),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(replayed["cursors"][tenant.as_str()], "c1");
	let served = summary(&shop, "production").await;
	assert_eq!(served["state"], json!({ "state": "serving" }));
	assert_eq!(served["project_pushes_this_month"], 5);

	// A provider it is served without is named, and no value with it.
	let problem = &served["problems"][0];
	assert_eq!(problem["provider"], "apns");
	let reason = problem["reason"].as_str().expect("a reason");
	assert!(reason.starts_with("apns is half configured"), "{reason}");
	assert!(!reason.contains(&token), "{reason}");
	assert!(!reason.contains(&web_private), "{reason}");

	let pushes = UsageTotal::query()
		.filter(|row| row.meter.eq("notification_pushes"))
		.all(&system)
		.await
		.expect("usage");
	assert_eq!(pushes.len(), 1, "{pushes:?}");
	assert_eq!(pushes[0].quantity, 5);

	// A setting changed is a new version, given again without a deploy.
	set(
		&shop,
		"set_variable",
		"LEPTOSKIT_NOTIFICATIONS_APNS_KEY_ID",
		"KEY456",
	)
	.await;
	let waiting = summary(&shop, "production").await;
	assert_eq!(waiting["state"], json!({ "state": "waiting" }));
	assert_eq!(
		waiting["problems"],
		json!([]),
		"what the hub said of the version before is stale"
	);
	let reloaded = ask(&hub, known).await;
	let given = &reloaded["changed"][0];
	assert!(given["version"].as_i64() > Some(version), "{given}");
	assert_eq!(
		given["secrets"]["settings"]["LEPTOSKIT_NOTIFICATIONS_APNS_KEY_ID"],
		"KEY456"
	);
	assert_eq!(given["usage_cursor"], "c1");
	assert_eq!(given["secrets"]["web_push"], web_push, "the key stays");

	// A report about an older version is stale.
	let stale = hub
		.call(
			"report_notifications",
			json!({
				"tenants": [{ "tenant": tenant, "version": version, "state": "failed", "reason": "old" }],
			}),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(stale["tenants"], 0);

	// The service's own words can quote a value: what people read hides
	// every one of the tenant's.
	let current = given["version"].clone();
	hub.call(
		"report_notifications",
		json!({
			"tenants": [{
				"tenant": tenant,
				"version": current,
				"state": "failed",
				"reason": format!(
					"apns: bad key -----BEGIN PRIVATE KEY-----apns\u{1b}[31m; token {token}; {address}"
				),
			}],
		}),
	)
	.await
	.expect(200);
	let failed = summary(&shop, "production").await["state"].clone();
	assert_eq!(failed["state"], "failed", "{failed}");
	let reason = failed["reason"].as_str().expect("a reason");
	assert!(reason.starts_with("apns: bad key"), "{reason}");
	assert!(!reason.contains("BEGIN PRIVATE KEY"), "{reason}");
	assert!(!reason.contains(&token), "{reason}");

	let password = address
		.split_once(':')
		.and_then(|(_, rest)| rest.split_once(':'))
		.and_then(|(_, rest)| rest.split_once('@'))
		.map(|(password, _)| password.to_owned())
		.expect("a password");
	assert!(!reason.contains(&password), "{reason}");
	assert!(!reason.contains('\u{1b}'), "{reason}");

	// No answer but the hub's and the release's holds a value, and no table
	// holds one unsealed.
	for answer in [
		app.call("notifications", place(&shop, "production"), shop.as_ana())
			.await,
		app.call("secrets", place(&shop, "production"), shop.as_ana())
			.await,
		app.call("jobs", json!({ "state": "done" }), shop.as_ops())
			.await,
	] {
		let text = &answer.expect(200).text;
		assert!(!text.contains(&token), "{text}");
		assert!(!text.contains("BEGIN PRIVATE KEY"), "{text}");
		assert!(!text.contains(&web_private), "{text}");
	}

	assert_eq!(
		app.find_in_every_table(&web_private).await,
		Vec::<String>::new()
	);
	assert_eq!(app.find_in_every_table(&token).await, Vec::<String>::new());
	assert_eq!(
		app.find_in_every_table("BEGIN PRIVATE KEY").await,
		Vec::<String>::new()
	);

	// Someone else's organisation sees none of it.
	let mallory = app.sign_in("mallory@example.com").await;
	app.call(
		"notifications",
		place(&shop, "production"),
		As::Session(&mallory),
	)
	.await
	.expect(404);
}

/// The web push key pair a hub was given for a tenant: private, public.
fn web_push_of(given: &Value) -> (String, String) {
	let half = |name: &str| {
		given["secrets"]["web_push"][name]
			.as_str()
			.expect("half a key pair")
			.to_owned()
	};
	(half("private_key"), half("public_key"))
}

/// A tenant's web push key is made once and kept: deploying again, or
/// replacing its other values, never changes it, as browsers are subscribed
/// with it. One from before keys were made here gets one when it next
/// deploys.
pub async fn a_tenants_web_push_key_is_made_once(app: &App) {
	let shop = Shop::open(app).await;
	with_hub(&shop, "eu-one").await;
	ship(&shop, "production", b"first", with_notifications()).await;
	let revoked = hub(&shop, "eu-one").await;
	let first = web_push_of(&ask(&revoked, json!([])).await["changed"][0]);

	app.call(
		"revoke_worker",
		json!({ "worker": revoked.id }),
		shop.as_ops(),
	)
	.await
	.expect(200);
	ship(&shop, "production", b"second", with_notifications()).await;
	let hub = hub(&shop, "eu-one").await;
	let given = ask(&hub, json!([])).await["changed"][0].clone();
	assert_eq!(web_push_of(&given), first);

	// As a tenant from before: no key, so none is given or named.
	let system = app.system();
	let mut row = NotificationTenant::query()
		.one(&system)
		.await
		.expect("the tenant");
	row.web_key_version = None;
	row.web_public_key = None;
	row.sealed_web_key = None;
	row.save(&system).await.expect("saved");
	let before = ask(&hub, json!([])).await["changed"][0].clone();
	assert_eq!(before["secrets"].get("web_push"), None);
	let told = summary(&shop, "production").await;
	assert_eq!(told["managed_web_push"], false);
	assert_eq!(told["providers"], json!([]));

	ship(&shop, "production", b"third", with_notifications()).await;
	let known = json!([{ "tenant": before["tenant"], "version": before["version"] }]);
	let after = ask(&hub, known).await["changed"][0].clone();
	assert_ne!(web_push_of(&after), first, "a new key: the old one is gone");
}

/// A tenant that sets either half of a web push key pair is given no other.
/// A contact of its own leaves it the key it was given.
pub async fn a_tenants_own_web_push_key_is_the_only_one(app: &App) {
	let shop = Shop::open(app).await;
	with_hub(&shop, "eu-one").await;
	ship(&shop, "production", b"first", with_notifications()).await;
	let hub = hub(&shop, "eu-one").await;
	let first = web_push_of(&ask(&hub, json!([])).await["changed"][0]);

	set(
		&shop,
		"set_variable",
		"LEPTOSKIT_NOTIFICATIONS_WEB_PUSH_VAPID_SUBJECT",
		"mailto:push@example.com",
	)
	.await;
	let given = ask(&hub, json!([])).await["changed"][0].clone();
	assert_eq!(web_push_of(&given), first);

	set(
		&shop,
		"set_variable",
		"LEPTOSKIT_NOTIFICATIONS_WEB_PUSH_VAPID_PUBLIC_KEY",
		"BTheirOwn",
	)
	.await;
	let given = ask(&hub, json!([])).await["changed"][0].clone();
	assert_eq!(given["secrets"].get("web_push"), None);
	let told = summary(&shop, "production").await;
	assert_eq!(told["managed_web_push"], false);
	assert_eq!(told["providers"], json!(["web_push"]));
}

/// The Apple team the keys below are said to belong to.
const TEAM: &str = "ABCDE12345";

const APNS_KEY: &str = "LEPTOSKIT_NOTIFICATIONS_APNS_KEY_P8";
const APNS_KEY_ID: &str = "LEPTOSKIT_NOTIFICATIONS_APNS_KEY_ID";
const APNS_TEAM_ID: &str = "LEPTOSKIT_NOTIFICATIONS_APNS_TEAM_ID";
const APNS_TOPIC: &str = "LEPTOSKIT_NOTIFICATIONS_APNS_TOPIC";

/// A key in the shape of Apple's `.p8` file, made from `seed`: it signs
/// nothing anywhere.
pub fn apple_key(seed: u8) -> String {
	use p256::pkcs8::EncodePrivateKey as _;

	p256::SecretKey::from_slice(&[seed; 32])
		.expect("a key")
		.to_pkcs8_pem(p256::pkcs8::LineEnding::LF)
		.expect("a PEM file")
		.to_string()
}

/// Gives `organization` an Apple push key as `caller`.
async fn set_apple_key(
	app: &App,
	caller: As<'_>,
	organization: &str,
	team: &str,
	key: &str,
) -> super::Answer {
	app.call(
		"set_apple_push_key",
		json!({
			"organization": organization,
			"team_id": team,
			"key_id": "KEY1234567",
			"key": key,
		}),
		caller,
	)
	.await
}

/// The settings the hub is given for the only tenant it has, asked as a hub
/// that holds nothing.
async fn settings(hub: &Worker<'_>) -> Value {
	ask(hub, json!([])).await["changed"][0]["secrets"]["settings"].clone()
}

/// An organisation's Apple push key is given to the hub with the settings
/// of that organisation's own environments, and with nobody else's: not
/// when another organisation names the same team, and not when a project
/// that had it moves to one.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn an_organizations_apple_key_pushes_to_its_own_apps_only(app: &App) {
	let shop = Shop::open(app).await;
	with_hub(&shop, "eu-one").await;
	ship(&shop, "production", b"first", with_notifications()).await;
	let hub = hub(&shop, "eu-one").await;
	set(&shop, "set_variable", APNS_TEAM_ID, TEAM).await;

	// Kept in a store that took its line breaks.
	let key = apple_key(1);
	let set_key = set_apple_key(app, shop.as_ana(), &shop.org, TEAM, &key.replace('\n', " ")).await;
	assert!(!set_key.text.contains("PRIVATE"), "{}", set_key.text);
	set_key.expect(200);

	// An environment that names no app isn't pushed to at all.
	assert_eq!(settings(&hub).await.get(APNS_KEY), None);

	set(&shop, "set_variable", APNS_TOPIC, "com.example.notes").await;
	let given = ask(&hub, json!([])).await["changed"][0].clone();
	assert_eq!(
		given["secrets"]["settings"],
		json!({
			APNS_KEY: key,
			APNS_KEY_ID: "KEY1234567",
			APNS_TEAM_ID: TEAM,
			APNS_TOPIC: "com.example.notes",
		})
	);
	let leases = NotificationLease::query()
		.all(&app.system())
		.await
		.expect("leases");
	assert!(
		leases.iter().any(|lease| lease
			.names
			.0
			.contains(&"APPLE_PUSH_KEY (organisation)".to_owned())),
		"where the key went is recorded"
	);

	let told = summary(&shop, "production").await;
	assert_eq!(told["shared_apple_team"], TEAM);
	assert_eq!(told["providers"], json!(["apns", "web_push"]));
	assert!(!told.to_string().contains("PRIVATE"), "{told}");

	// The hub asks again only for what changed, and a new key is a change.
	let held = json!([{ "tenant": given["tenant"], "version": given["version"] }]);
	assert_eq!(ask(&hub, held.clone()).await["changed"], json!([]));
	set_apple_key(app, shop.as_ana(), &shop.org, TEAM, &apple_key(2))
		.await
		.expect(200);
	let renewed = ask(&hub, held).await["changed"][0].clone();
	assert_eq!(renewed["secrets"]["settings"][APNS_KEY], apple_key(2));

	// Bob is in no organisation that has it, so to him there is none to see,
	// replace or remove. His own organisation's key is another.
	let bob = app.sign_in("bob@example.com").await;
	app.call(
		"create_organization",
		json!({ "slug": "bobs", "name": "Bob's" }),
		As::Session(&bob),
	)
	.await
	.expect(200);
	let acme = json!({ "organization": shop.org });

	for operation in ["apple_push_key", "remove_apple_push_key"] {
		app.call(operation, acme.clone(), As::Session(&bob))
			.await
			.refused(404, "organization_not_found");
	}

	set_apple_key(app, As::Session(&bob), &shop.org, TEAM, &apple_key(3))
		.await
		.refused(404, "organization_not_found");
	set_apple_key(app, As::Session(&bob), "bobs", TEAM, &apple_key(3))
		.await
		.expect(200);
	assert_eq!(settings(&hub).await[APNS_KEY], apple_key(2));

	// Ana's other organisation has no key. The project that moves there
	// leaves the old one's behind, though it still names the same team.
	app.call(
		"create_organization",
		json!({ "slug": "labs", "name": "Labs" }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	let project = place(&shop, "production")["project"].clone();
	let before = ask(&hub, json!([])).await["changed"][0].clone();
	app.call(
		"transfer_project",
		json!({ "organization": shop.org, "project": project, "to": "labs", "confirm": project }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	let moved = ask(
		&hub,
		json!([{ "tenant": before["tenant"], "version": before["version"] }]),
	)
	.await["changed"][0]
		.clone();
	assert_eq!(
		moved["secrets"]["settings"],
		json!({ APNS_TEAM_ID: TEAM, APNS_TOPIC: "com.example.notes" }),
		"the hub is told at once, and holds the old organisation's key no more"
	);

	set_apple_key(app, shop.as_ana(), "labs", TEAM, &apple_key(4))
		.await
		.expect(200);
	assert_eq!(settings(&hub).await[APNS_KEY], apple_key(4));

	// Taken away, it is gone from the hub too.
	let remove = || {
		app.call(
			"remove_apple_push_key",
			json!({ "organization": "labs" }),
			shop.as_ana(),
		)
	};
	assert_eq!(remove().await.expect(200).json(), true);
	assert_eq!(settings(&hub).await.get(APNS_KEY), None);
	assert_eq!(remove().await.expect(200).json(), false);
}

/// An environment that sets either half of a key of its own, or names
/// another Apple team, is given its organisation's in no part.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn an_app_with_an_apple_key_or_team_of_its_own_gets_no_other(app: &App) {
	let shop = Shop::open(app).await;
	with_hub(&shop, "eu-one").await;
	ship(&shop, "production", b"first", with_notifications()).await;
	let hub = hub(&shop, "eu-one").await;
	set(&shop, "set_variable", APNS_TOPIC, "com.example.notes").await;
	set_apple_key(app, shop.as_ana(), &shop.org, TEAM, &apple_key(1))
		.await
		.expect(200);
	assert_eq!(settings(&hub).await[APNS_KEY], apple_key(1));

	// Another team's app.
	set(&shop, "set_variable", APNS_TEAM_ID, "ZZZZZ99999").await;
	assert_eq!(
		settings(&hub).await,
		json!({ APNS_TOPIC: "com.example.notes", APNS_TEAM_ID: "ZZZZZ99999" })
	);
	assert_eq!(
		summary(&shop, "production").await.get("shared_apple_team"),
		None
	);

	// Its own key, whole or half set: a missing half is for the hub to say.
	set(&shop, "set_variable", APNS_TEAM_ID, TEAM).await;
	set(&shop, "set_variable", APNS_KEY_ID, "OWN1234567").await;
	assert_eq!(settings(&hub).await.get(APNS_KEY), None);
	set(&shop, "set_secret", APNS_KEY, "their own").await;
	let given = settings(&hub).await;
	assert_eq!(given[APNS_KEY], "their own");
	assert_eq!(given[APNS_KEY_ID], "OWN1234567");
	assert_eq!(
		summary(&shop, "production").await.get("shared_apple_team"),
		None
	);

	for (team, key, code) in [
		("short", apple_key(1), "invalid_team_id"),
		(TEAM, "not a key".to_owned(), "invalid_key"),
	] {
		set_apple_key(app, shop.as_ana(), &shop.org, team, &key)
			.await
			.refused(400, code);
	}
}

/// A release without the service stops the hub serving the tenant, and
/// keeps its database; a release with it again serves the same tenant. A
/// deleted environment's tenant goes, and its database with the removal.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_tenant_lives_with_its_releases_and_its_environment(app: &App) {
	let shop = Shop::open(app).await;
	with_hub(&shop, "eu-one").await;
	staging(&shop).await;
	let hub = hub(&shop, "eu-one").await;

	let first = ship(&shop, "staging", b"with", with_notifications()).await;
	let database = first["input"]["notifications"]["name"].clone();
	let given = ask(&hub, json!([])).await;
	let tenant = given["changed"][0]["tenant"].clone();
	let known = json!([{ "tenant": tenant, "version": given["changed"][0]["version"] }]);

	// Without the service, the hub stops; the inbox is kept.
	let without = ship(
		&shop,
		"staging",
		b"without",
		json!({ "database": "sqlite" }),
	)
	.await;
	assert_eq!(without["input"].get("notifications"), None);
	assert_eq!(without["input"]["spec"].get("platform"), None);
	assert_eq!(
		summary(&shop, "staging").await["state"],
		json!({ "state": "unused" })
	);
	let stopped = ask(&hub, known).await;
	assert_eq!(stopped["changed"], json!([]));
	assert_eq!(stopped["removed"], json!([tenant]));

	// With it again, the same tenant and database.
	let again = ship(&shop, "staging", b"again", with_notifications()).await;
	assert_eq!(again["input"]["notifications"]["name"], database);
	let back = ask(&hub, json!([])).await;
	assert_eq!(back["changed"][0]["tenant"], tenant);

	// The cluster can't forget its hub while it has tenants.
	app.call(
		"set_cluster_facts",
		json!({ "name": "eu-one", "facts": { "wakes_sleeping": true } }),
		shop.as_ops(),
	)
	.await
	.refused(409, "cluster_has_notifications");

	let mut delete = place(&shop, "staging");
	delete["confirm"] = json!("staging");
	app.call("delete_environment", delete, shop.as_ana())
		.await
		.expect(200);
	let gone = ask(&hub, json!([{ "tenant": tenant, "version": 1 }])).await;
	assert_eq!(gone["removed"], json!([tenant]));
	let destroy = shop.cluster.take().await;
	assert_eq!(destroy["input"]["notifications"], database);
	shop.cluster
		.finish(
			&destroy,
			json!({ "kind": "destroy_environment", "result": "destroyed" }),
		)
		.await
		.expect(200);

	let rows = NotificationTenant::query()
		.all(&app.system())
		.await
		.expect("tenants");
	assert_eq!(rows.len(), 0, "{}", rows.len());
	app.call(
		"set_cluster_facts",
		json!({ "name": "eu-one", "facts": { "wakes_sleeping": true } }),
		shop.as_ops(),
	)
	.await
	.expect(200);
}

/// A hub serves its own cluster's tenants and no other's: another
/// cluster's hub is given none of them, and its reports about them are
/// kept by nobody.
pub async fn a_hub_serves_only_its_own_cluster(app: &App) {
	let shop = Shop::open(app).await;
	with_hub(&shop, "eu-one").await;
	ship(&shop, "production", b"first", with_notifications()).await;
	let tenant = summary(&shop, "production").await["tenant"].clone();

	register_cluster(app, &shop.ops, "eu-two").await;
	let other = hub(&shop, "eu-two").await;
	let answer = ask(&other, json!([{ "tenant": tenant, "version": 1 }])).await;
	assert_eq!(answer["changed"], json!([]));
	// It is told to drop what it says it holds and isn't its own.
	assert_eq!(answer["removed"], json!([tenant]));
	let reported = other
		.call(
			"report_notifications",
			json!({
				"tenants": [{ "tenant": tenant, "version": 1, "state": "serving" }],
				"usage": [{ "tenant": tenant, "after": null, "until": "x", "pushes": 1000 }],
			}),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(reported, json!({ "tenants": 0, "cursors": {} }));
	assert_eq!(
		summary(&shop, "production").await["project_pushes_this_month"],
		0
	);

	let leases = NotificationLease::query()
		.all(&app.system())
		.await
		.expect("leases");
	assert_eq!(leases.len(), 0, "{leases:?}");

	// Reports are bounded.
	let hub = hub(&shop, "eu-one").await;
	hub.call(
		"report_notifications",
		json!({ "usage": [{ "tenant": tenant, "after": "a", "until": "a", "pushes": 1 }] }),
	)
	.await
	.refused(400, "invalid_cursor");
	hub.call(
		"report_notifications",
		json!({ "usage": [{ "tenant": tenant, "after": null, "until": "b", "pushes": 100_000_001 }] }),
	)
	.await
	.refused(400, "too_many_pushes");
}

/// The token and database address a release was given.
pub fn values_of(release: &Value) -> (String, String) {
	let secrets = &release["secrets"];
	(
		secrets["LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN"]
			.as_str()
			.expect("a token")
			.to_owned(),
		secrets["LEPTOSKIT_NOTIFICATIONS_DATABASE_URL"]
			.as_str()
			.expect("an address")
			.to_owned(),
	)
}

/// What a worker reports of a release whose app never became ready.
fn did_not_start() -> Value {
	json!({
		"kind": "release",
		"result": "not_ready",
		"process": "app",
		"reason": "it didn't start",
	})
}

/// Revoking a worker that was given a cluster's tenants' values gives each
/// new ones to move to. The hub takes the old and the new until a release
/// that leased the new is applied; a release that fails tells it to open
/// the database again, as it may have the new password already.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn revoking_a_worker_gives_its_tenants_new_values(app: &App) {
	let shop = Shop::open(app).await;
	with_hub(&shop, "eu-one").await;
	let first = ship(&shop, "production", b"first", with_notifications()).await;
	let (token, address) = values_of(&first);
	let revoked = hub(&shop, "eu-one").await;
	let given = ask(&revoked, json!([])).await;
	let tenant = given["changed"][0]["tenant"].clone();
	assert_eq!(given["changed"][0]["secrets"].get("next"), None);

	assert_eq!(summary(&shop, "production").await["rotating"], false);

	// Revoking a build worker gives nobody new values.
	let builds = pair(
		app,
		&shop.ops,
		json!({ "role": "build" }),
		"another-build-worker",
	)
	.await;
	app.call(
		"revoke_worker",
		json!({ "worker": builds.id }),
		shop.as_ops(),
	)
	.await
	.expect(200);
	assert_eq!(summary(&shop, "production").await["rotating"], false);

	// Revoking the hub does: the new hub is given both.
	app.call(
		"revoke_worker",
		json!({ "worker": revoked.id }),
		shop.as_ops(),
	)
	.await
	.expect(200);
	assert_eq!(summary(&shop, "production").await["rotating"], true);
	let told = leptoskit_cloud::tables::AuditEvent::query()
		.filter(|event| event.action.eq("notifications.rotate"))
		.all(&app.system())
		.await
		.expect("events");
	assert_eq!(told.len(), 1, "the tenant's owners are told");
	let hub = hub(&shop, "eu-one").await;
	let given = ask(&hub, json!([])).await;
	let secrets = &given["changed"][0]["secrets"];
	assert_eq!(secrets["token"], token.as_str());

	assert_eq!(secrets["database_url"], address.as_str());
	let next_token = secrets["next"]["token"]
		.as_str()
		.expect("a token")
		.to_owned();
	let next_address = secrets["next"]["database_url"]
		.as_str()
		.expect("an address")
		.to_owned();
	assert_eq!(next_token.len(), 64);
	assert_ne!(next_token, token);
	assert_ne!(next_address, address);
	let database = first["input"]["notifications"]["name"]
		.as_str()
		.expect("a name");
	assert!(
		next_address.starts_with(&format!("postgres://{database}:")),
		"{next_address}"
	);

	let leases = NotificationLease::query()
		.all(&app.system())
		.await
		.expect("leases");
	assert!(
		leases
			.last()
			.expect("a lease")
			.names
			.0
			.iter()
			.any(|name| name.ends_with("(next)")),
		"{leases:?}"
	);
	let known = json!([{ "tenant": tenant, "version": given["changed"][0]["version"] }]);

	// The next release is given the new values; it fails, and the hub is
	// told to open the tenant again.
	let digest = shop.upload(b"failing").await;
	shop.deploy("production", &digest, with_notifications())
		.await
		.expect(200);
	let job = shop.build.take().await;
	shop.build
		.finish(&job, built(&job, b"failing", &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	assert_eq!(
		values_of(&release),
		(next_token.clone(), next_address.clone())
	);
	shop.cluster
		.finish(&release, did_not_start())
		.await
		.expect(200);
	assert_eq!(summary(&shop, "production").await["rotating"], true);

	let reopened = ask(&hub, known).await;
	assert_eq!(
		reopened["changed"][0]["secrets"]["next"]["token"],
		next_token.as_str()
	);

	// The one that puts the live version back is given them too, and here
	// it fails as well.
	let restore = shop.cluster.take().await;
	assert_eq!(
		values_of(&restore),
		(next_token.clone(), next_address.clone())
	);
	shop.cluster
		.finish(&restore, did_not_start())
		.await
		.expect(200);

	// One that is applied finishes it: the new values are the tenant's
	// alone, given to the hub and to every release after.
	let applied_release = ship(&shop, "production", b"second", with_notifications()).await;
	assert_eq!(
		values_of(&applied_release),
		(next_token.clone(), next_address.clone())
	);
	assert_eq!(summary(&shop, "production").await["rotating"], false);
	let moved = ask(&hub, json!([])).await;
	let secrets = &moved["changed"][0]["secrets"];
	assert_eq!(secrets["token"], next_token.as_str());
	assert_eq!(secrets["database_url"], next_address.as_str());
	assert_eq!(secrets.get("next"), None);

	let third = ship(&shop, "production", b"third", with_notifications()).await;
	assert_eq!(values_of(&third), (next_token.clone(), next_address));

	// Revoking the cluster's own worker, which leased them to every
	// release, gives new ones again.
	app.call(
		"revoke_worker",
		json!({ "worker": shop.cluster.id }),
		shop.as_ops(),
	)
	.await
	.expect(200);
	assert_eq!(summary(&shop, "production").await["rotating"], true);
	let again = ask(&hub, json!([])).await;
	let next = &again["changed"][0]["secrets"]["next"];
	assert_ne!(next["token"], next_token.as_str());
	assert_ne!(next["token"], Value::Null);
}

/// [`super::billing::catalogue`], with hosted pushes priced at ten minor
/// units a thousand and ten of them included in Hobby, which costs nothing.
pub fn catalogue() -> leptoskit_cloud::pricing::Catalogue {
	leptoskit_cloud::server::catalogue_from_json(
		r#"{
			"currency": "usd",
			"plans": [
				{
					"id": "hobby", "name": "Hobby", "monthly": 0,
					"allowances": { "build_minutes_linux": 1000, "notification_pushes": 10 }
				},
				{
					"id": "pro", "name": "Pro", "monthly": 2000, "included_usage": 20,
					"allowances": { "notification_pushes": 10 },
					"spend_cap": 50
				}
			],
			"meters": {
				"build_minutes_linux": { "minor": 10 },
				"compute_seconds_xs": { "minor": 0 },
				"notification_pushes": { "minor": 10, "per": 1000 }
			}
		}"#,
	)
	.expect("a catalogue")
}

/// On a plan that costs nothing, an organisation's pushes stop once they
/// reach the plan's allowance: every answer names its tenants as paused
/// until it is on a paid plan. What the hub sent before it heard is free up
/// to the allowance again, so it doesn't reach the free plan's cap; past
/// that it is priced and does. Run with [`catalogue`].
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_free_plan_stops_pushing_at_its_allowance(app: &App) {
	let shop = Shop::open(app).await;
	with_hub(&shop, "eu-one").await;
	ship(&shop, "production", b"first", with_notifications()).await;
	let made = summary(&shop, "production").await;
	let tenant = made["tenant"].as_str().expect("a tenant").to_owned();
	assert_eq!(made["pushes_paused"], false);

	let hub = hub(&shop, "eu-one").await;
	let answer = ask(&hub, json!([])).await;
	assert_eq!(answer["paused"], json!([]));
	let version = answer["changed"][0]["version"].clone();
	let known = json!([{ "tenant": tenant, "version": version }]);
	let report = |after: Value, until: &str, pushes: u64| {
		hub.call(
			"report_notifications",
			json!({
				"usage": [{ "tenant": tenant, "after": after, "until": until, "pushes": pushes }],
			}),
		)
	};

	// Under the allowance, it pushes.
	report(Value::Null, "c1", 9).await.expect(200);
	assert_eq!(ask(&hub, known.clone()).await["paused"], json!([]));
	assert_eq!(summary(&shop, "production").await["pushes_paused"], false);

	// At it, every answer names the tenant, with nothing else changed.
	report(json!("c1"), "c2", 1).await.expect(200);
	let stopped = ask(&hub, known.clone()).await;
	assert_eq!(stopped["paused"], json!([tenant]));
	assert_eq!(stopped["changed"], json!([]));
	assert_eq!(ask(&hub, known.clone()).await["paused"], json!([tenant]));
	assert_eq!(summary(&shop, "production").await["pushes_paused"], true);

	// What the hub sent before it heard is counted, and free up to the
	// allowance again: the free plan's cap isn't reached, and deploys go
	// on.
	report(json!("c2"), "c3", 10).await.expect(200);
	assert_eq!(
		summary(&shop, "production").await["project_pushes_this_month"],
		20
	);
	let cost = super::billing::usage(&shop).await["cost"].clone();
	assert_eq!(
		(&cost["usage"], &cost["cap_reached"], &cost["unpriced"]),
		(&json!(0), &json!(false), &json!([])),
		"{cost}"
	);
	assert_eq!(
		pushes_line(&cost),
		json!({ "meter": "notification_pushes", "quantity": 10, "allowance": 10, "billable": 0, "amount": 0 })
	);
	ship(&shop, "production", b"second", with_notifications()).await;

	// Past twice the allowance, as from a hub that doesn't stop, what is
	// past it is priced, and the free plan's cap is reached.
	report(json!("c3"), "c4", 500).await.expect(200);
	let cost = super::billing::usage(&shop).await["cost"].clone();
	assert_eq!(cost["cap_reached"], true, "{cost}");
	assert_eq!(
		pushes_line(&cost),
		json!({ "meter": "notification_pushes", "quantity": 510, "allowance": 10, "billable": 500, "amount": 5 })
	);

	// A paid plan pays for every push past its allowance, and starts them
	// again.
	super::billing::put_on(&shop, "pro").await;
	let answer = ask(&hub, json!([])).await;
	assert_eq!(answer["paused"], json!([]));
	assert_eq!(summary(&shop, "production").await["pushes_paused"], false);
	let cost = super::billing::usage(&shop).await["cost"].clone();
	assert_eq!(
		pushes_line(&cost),
		json!({ "meter": "notification_pushes", "quantity": 520, "allowance": 10, "billable": 510, "amount": 5 })
	);
}

/// On a priced plan held by grant with nothing paying for it, pushes stop
/// at the plan's allowance as they do on a free plan. Pushed far past what
/// the plan includes, the environment is suspended for its spend cap of
/// zero while its tenant stays paused. Run with [`catalogue`].
pub async fn an_unpaid_grant_stops_pushing_at_its_allowance(app: &App) {
	let shop = Shop::open(app).await;
	with_hub(&shop, "eu-one").await;
	ship(&shop, "production", b"first", with_notifications()).await;
	let tenant = summary(&shop, "production").await["tenant"]
		.as_str()
		.expect("a tenant")
		.to_owned();
	shop.app
		.call(
			"grant_plan",
			json!({ "organization": shop.org, "plan": "pro" }),
			shop.as_ops(),
		)
		.await
		.expect(200);

	let hub = hub(&shop, "eu-one").await;
	let answer = ask(&hub, json!([])).await;
	assert_eq!(answer["paused"], json!([]));
	let version = answer["changed"][0]["version"].clone();
	let known = json!([{ "tenant": tenant, "version": version }]);
	let report = |after: Value, until: &str, pushes: u64| {
		hub.call(
			"report_notifications",
			json!({
				"usage": [{ "tenant": tenant, "after": after, "until": until, "pushes": pushes }],
			}),
		)
	};

	// At `pro`'s allowance, with nothing paying, it stops.
	report(Value::Null, "c1", 10).await.expect(200);
	assert_eq!(ask(&hub, known.clone()).await["paused"], json!([tenant]));
	assert_eq!(summary(&shop, "production").await["pushes_paused"], true);

	// Far past it, as from a hub that doesn't stop: priced past what `pro`
	// includes, so the cap of zero is reached and the sweeper suspends the
	// environment. The tenant stays paused.
	report(json!("c1"), "c2", 5_000).await.expect(200);
	let cost = super::billing::usage(&shop).await["cost"].clone();
	assert_eq!(
		(&cost["spend_cap"], &cost["cap_reached"]),
		(&json!(0), &json!(true)),
		"{cost}"
	);
	shop.sweep().await;
	let placement = leptoskit_cloud::tables::Placement::query()
		.first(&shop.app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(
		placement.suspended_reason.as_deref(),
		Some("spend_cap_reached")
	);
	assert_eq!(ask(&hub, known.clone()).await["paused"], json!([tenant]));
	assert_eq!(summary(&shop, "production").await["pushes_paused"], true);
}

/// [`catalogue`] with `pro` including no hosted pushes.
pub fn catalogue_with_no_pushes_in_pro() -> leptoskit_cloud::pricing::Catalogue {
	leptoskit_cloud::server::catalogue_from_json(
		r#"{
			"currency": "usd",
			"plans": [
				{
					"id": "hobby", "name": "Hobby", "monthly": 0,
					"allowances": { "build_minutes_linux": 1000, "notification_pushes": 10 }
				},
				{
					"id": "pro", "name": "Pro", "monthly": 2000, "included_usage": 20,
					"allowances": { "notification_pushes": 0 },
					"spend_cap": 50
				}
			],
			"meters": {
				"build_minutes_linux": { "minor": 10 },
				"compute_seconds_xs": { "minor": 0 },
				"notification_pushes": { "minor": 10, "per": 1000 }
			}
		}"#,
	)
	.expect("a catalogue")
}

/// [`catalogue`] that prices `hobby` alone: nothing else has a price.
pub fn catalogue_with_hobby_alone() -> leptoskit_cloud::pricing::Catalogue {
	leptoskit_cloud::server::catalogue_from_json(
		r#"{
			"currency": "usd",
			"plans": [
				{
					"id": "hobby", "name": "Hobby", "monthly": 0,
					"allowances": { "build_minutes_linux": 1000, "notification_pushes": 10 }
				}
			],
			"meters": {
				"build_minutes_linux": { "minor": 10 },
				"compute_seconds_xs": { "minor": 0 },
				"notification_pushes": { "minor": 10, "per": 1000 }
			}
		}"#,
	)
	.expect("a catalogue")
}

/// On a plan that includes no pushes, held by grant with nothing paying
/// for it, pushes are stopped from the first moment of every month, before
/// anything is pushed that month. Back on a plan that includes some, they
/// start again. Run with [`catalogue_with_no_pushes_in_pro`].
pub async fn a_plan_that_includes_no_pushes_stops_them_from_the_start_of_the_month(app: &App) {
	let shop = Shop::open(app).await;
	with_hub(&shop, "eu-one").await;
	ship(&shop, "production", b"first", with_notifications()).await;
	let tenant = summary(&shop, "production").await["tenant"]
		.as_str()
		.expect("a tenant")
		.to_owned();
	let hub = hub(&shop, "eu-one").await;
	let answer = ask(&hub, json!([])).await;
	assert_eq!(answer["paused"], json!([]));
	let version = answer["changed"][0]["version"].clone();

	let known = json!([{ "tenant": tenant, "version": version }]);
	hub.call(
		"report_notifications",
		json!({
			"usage": [{ "tenant": tenant, "after": Value::Null, "until": "c1", "pushes": 3 }],
		}),
	)
	.await
	.expect(200);
	assert_eq!(ask(&hub, known.clone()).await["paused"], json!([]));

	shop.app
		.call(
			"grant_plan",
			json!({ "organization": shop.org, "plan": "pro" }),
			shop.as_ops(),
		)
		.await
		.expect(200);
	assert_eq!(ask(&hub, known.clone()).await["paused"], json!([tenant]));

	// The month turns: nothing is counted in the new one yet.
	let last_month = {
		use chrono::Datelike as _;

		let first = leptoskit_db::now()
			.date_naive()
			.with_day(1)
			.expect("the first of the month");
		(first - chrono::TimeDelta::days(1))
			.format("%Y-%m")
			.to_string()
	};
	UsageTotal::update()
		.filter(|row| row.meter.eq("notification_pushes"))
		.set(|row| row.period, last_month)
		.run(&shop.app.system())
		.await
		.expect("the month turns");
	assert_eq!(ask(&hub, known.clone()).await["paused"], json!([tenant]));
	assert_eq!(summary(&shop, "production").await["pushes_paused"], true);

	// Back on `hobby`, which includes ten, they start again.
	shop.app
		.call(
			"revoke_plan_grant",
			json!({ "organization": shop.org }),
			shop.as_ops(),
		)
		.await
		.expect(200);
	assert_eq!(ask(&hub, known.clone()).await["paused"], json!([]));
	assert_eq!(summary(&shop, "production").await["pushes_paused"], false);
}

/// An organisation whose pushes reached its plan's allowance, and that then
/// moves to a plan the catalogue doesn't have, stays stopped: nothing prices
/// what its pushes would cost, and every other gate refuses it. Run with
/// [`catalogue_with_hobby_alone`].
pub async fn a_plan_the_catalogue_dropped_stops_pushes(app: &App) {
	let shop = Shop::open(app).await;
	with_hub(&shop, "eu-one").await;
	ship(&shop, "production", b"first", with_notifications()).await;
	let tenant = summary(&shop, "production").await["tenant"]
		.as_str()
		.expect("a tenant")
		.to_owned();
	let hub = hub(&shop, "eu-one").await;
	let answer = ask(&hub, json!([])).await;
	let version = answer["changed"][0]["version"].clone();
	let known = json!([{ "tenant": tenant, "version": version }]);

	// At the free plan's allowance, its pushes stop.
	hub.call(
		"report_notifications",
		json!({
			"usage": [{ "tenant": tenant, "after": Value::Null, "until": "c1", "pushes": 10 }],
		}),
	)
	.await
	.expect(200);
	assert_eq!(ask(&hub, known.clone()).await["paused"], json!([tenant]));
	assert_eq!(summary(&shop, "production").await["pushes_paused"], true);

	// On a plan the catalogue doesn't list, they stay stopped: the missing
	// price doesn't free them.
	super::billing::put_on(&shop, "pro").await;
	assert_eq!(ask(&hub, known.clone()).await["paused"], json!([tenant]));
	assert_eq!(summary(&shop, "production").await["pushes_paused"], true);

	// Back on a plan the catalogue has, the allowance decides as before.
	super::billing::put_on(&shop, "hobby").await;
	assert_eq!(ask(&hub, known.clone()).await["paused"], json!([tenant]));
}

/// The bill's line for hosted pushes.
fn pushes_line(cost: &Value) -> Value {
	cost["lines"]
		.as_array()
		.and_then(|lines| {
			lines
				.iter()
				.find(|line| line["meter"] == "notification_pushes")
		})
		.cloned()
		.unwrap_or_else(|| panic!("no line for pushes: {cost}"))
}

/// `notification_tenants` with `shard_index` / `shard_count` deterministically
/// partitions a cluster's tenants across N shards with zero overlap and full
/// coverage, drops tenants that move to another shard on resharding, and
/// rejects malformed shard parameters.
pub async fn sharded_notification_tenants_partitions_cluster_without_overlap(app: &App) {
	use std::collections::BTreeSet;

	let shop = Shop::open(app).await;
	with_hub(&shop, "eu-one").await;
	let hub = hub(&shop, "eu-one").await;

	let env_names = ["production", "env-1", "env-2", "env-3", "env-4", "env-5"];

	for &name in &env_names[1..] {
		app.call(
			"create_environment",
			json!({
				"organization": shop.org,
				"project": "notes",
				"name": name,
				"kind": "staging",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200);
	}

	for &name in &env_names {
		ship(
			&shop,
			name,
			format!("notif-{name}").as_bytes(),
			with_notifications(),
		)
		.await;
	}

	// Malformed shard parameters are rejected cleanly.
	for bad in [
		json!({ "known": [], "shard_index": 0 }),
		json!({ "known": [], "shard_count": 3 }),
		json!({ "known": [], "shard_index": 0, "shard_count": 0 }),
		json!({ "known": [], "shard_index": 3, "shard_count": 3 }),
	] {
		hub.call("notification_tenants", bad)
			.await
			.refused(400, "invalid_shard");
	}

	// Unsharded call sees all 6 tenants.
	let unsharded = ask(&hub, json!([])).await;
	let all_tenants: BTreeSet<String> = unsharded["changed"]
		.as_array()
		.expect("changed")
		.iter()
		.map(|t| t["tenant"].as_str().expect("id").to_owned())
		.collect();
	assert_eq!(all_tenants.len(), 6);

	// 3 shards partition all 6 tenants with zero overlap and 100% coverage.
	let mut seen = BTreeSet::new();
	let mut by_shard: Vec<Vec<(String, i64)>> = Vec::new();

	for shard_index in 0_u32..3 {
		let answer = hub
			.call(
				"notification_tenants",
				json!({ "known": [], "shard_index": shard_index, "shard_count": 3 }),
			)
			.await
			.expect(200)
			.json();
		let mut own = Vec::new();

		for tenant in answer["changed"].as_array().expect("changed") {
			let env_id = uuid::Uuid::parse_str(
				tenant["environment"]["environment"]["id"]
					.as_str()
					.expect("env id"),
			)
			.expect("uuid");
			assert_eq!(
				leptoskit_cloud::notifications::shard_for_environment(env_id, 3),
				shard_index
			);

			let tenant_id = tenant["tenant"].as_str().expect("tenant").to_owned();
			assert!(
				seen.insert(tenant_id.clone()),
				"tenant {tenant_id} appeared in multiple shards"
			);
			own.push((tenant_id, tenant["version"].as_i64().expect("version")));
		}

		by_shard.push(own);
	}

	assert_eq!(seen, all_tenants);

	// Resharding: if a shard reports a tenant owned by another shard as
	// `known`, the control plane instructs it to remove that tenant.
	if let Some((foreign_tenant, version)) = by_shard
		.iter()
		.enumerate()
		.find_map(|(idx, list)| list.first().map(|(t, v)| (idx, t.clone(), *v)))
		.map(|(owner_idx, t, v)| {
			let _ = owner_idx;
			(t, v)
		}) {
		let owner = by_shard
			.iter()
			.position(|list| list.iter().any(|(t, _)| t == &foreign_tenant))
			.expect("owner");
		let other_shard = ((owner + 1) % 3) as u32;
		let resharded = hub
			.call(
				"notification_tenants",
				json!({
					"known": [{ "tenant": foreign_tenant, "version": version }],
					"shard_index": other_shard,
					"shard_count": 3,
				}),
			)
			.await
			.expect(200)
			.json();
		assert!(
			resharded["removed"]
				.as_array()
				.expect("removed")
				.iter()
				.any(|id| id == &json!(foreign_tenant)),
			"foreign tenant should be dropped on reshard: {resharded}"
		);
	}
}
