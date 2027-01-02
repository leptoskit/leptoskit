//! Managed analytics, written once and run on SQLite (`deployments.rs`) and
//! Postgres (`postgres.rs`), as `notifications.rs`'s scenarios are.

use leptoskit_cloud::tables::AnalyticsLease;
use leptoskit_cloud::tables::AnalyticsTenant;
use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::SecretLease;
use leptoskit_cloud::tables::UsageTotal;
use serde_json::Value;
use serde_json::json;

use super::App;
use super::As;
use super::billing;
use super::databases::place;
use super::databases::staging;
use super::domains;
use super::shipping::Shop;
use super::shipping::Worker;
use super::shipping::applied;
use super::shipping::built;
use super::shipping::pair;
use super::shipping::register_cluster;

/// An app whose `[services.analytics]` its cluster serves.
fn with_analytics() -> Value {
	json!({
		"database": "sqlite",
		"services": {
			"analytics": {
				"public": true,
				"database": true,
				"forward_identity": true,
				"hosted": "analytics",
			},
		},
	})
}

fn without_analytics() -> Value {
	json!({ "database": "sqlite" })
}

/// A cluster's facts with a Postgres server and an analytics collector.
fn facts() -> Value {
	json!({
		"runtime_class": "gvisor",
		"wakes_sleeping": true,
		"postgres": {
			"namespace": "leptoskit-postgres",
			"host": "postgres-rw.leptoskit-postgres.svc",
			"port": 5432,
			"tls": true,
		},
		"analytics": {
			"namespace": "leptoskit-analytics",
			"host": "collector.leptoskit-analytics.svc.cluster.local",
			"port": 8080,
		},
	})
}

async fn set_facts(shop: &Shop<'_>, cluster: &str, facts: Value) -> super::Answer {
	shop.app
		.call(
			"set_cluster_facts",
			json!({ "name": cluster, "facts": facts }),
			shop.as_ops(),
		)
		.await
}

/// A shop whose cluster has a collector.
async fn open(app: &App) -> Shop<'_> {
	let shop = Shop::open(app).await;
	set_facts(&shop, "eu-one", facts()).await.expect(200);
	shop
}

/// Pairs `cluster`'s analytics collector.
async fn collector<'a>(shop: &Shop<'a>, cluster: &str) -> Worker<'a> {
	pair(
		shop.app,
		&shop.ops,
		json!({ "role": "analytics", "cluster": cluster }),
		&format!("{cluster}-analytics"),
	)
	.await
}

/// Deploys `bytes` with `app` to `environment` and builds it. Returns the
/// release the cluster's worker was given.
async fn release(shop: &Shop<'_>, environment: &str, bytes: &[u8], app: Value) -> Value {
	let digest = shop.upload(bytes).await;
	shop.deploy(environment, &digest, app).await.expect(200);
	let job = shop.build.take().await;
	shop.build
		.finish(&job, built(&job, bytes, &[]))
		.await
		.expect(200);
	shop.cluster.take().await
}

/// [`release`], applied.
async fn ship(shop: &Shop<'_>, environment: &str, bytes: &[u8], app: Value) -> Value {
	let release = release(shop, environment, bytes, app).await;
	shop.cluster.finish(&release, applied()).await.expect(200);
	release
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

async fn summary(shop: &Shop<'_>, environment: &str) -> Value {
	shop.app
		.call("analytics", place(shop, environment), shop.as_ana())
		.await
		.expect(200)
		.json()
}

/// What the collector is told, holding `known`.
async fn ask(collector: &Worker<'_>, known: Value) -> Value {
	collector
		.call("analytics_tenants", json!({ "known": known }))
		.await
		.expect(200)
		.json()
}

/// What a collector that was given `tenant` says it holds.
fn holding(tenant: &Value) -> Value {
	json!([{ "tenant": tenant["tenant"], "version": tenant["version"] }])
}

/// The one tenant that changed for a collector holding `known`.
async fn changed(collector: &Worker<'_>, known: Value) -> Value {
	let answer = ask(collector, known).await;
	assert_eq!(
		answer["changed"].as_array().map(Vec::len),
		Some(1),
		"{answer}"
	);
	answer["changed"][0].clone()
}

async fn report(collector: &Worker<'_>, body: Value) -> Value {
	collector
		.call("report_analytics", body)
		.await
		.expect(200)
		.json()
}

/// Changes what the project's owner allows, from the revision it has now.
async fn allow(shop: &Shop<'_>, change: Value) -> Value {
	let project = shop
		.app
		.call(
			"project",
			json!({ "organization": shop.org, "project": "notes" }),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json();
	shop.app
		.call(
			"set_project_collection",
			json!({
				"organization": shop.org,
				"project": "notes",
				"project_id": project["project"]["id"],
				"revision": project["collection"]["revision"],
				"change": change,
				"confirm": "notes",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json()
}

/// The token and database address a release was given.
fn values_of(release: &Value) -> (String, String) {
	let secrets = &release["secrets"];
	(
		secrets["LEPTOSKIT_SERVICE_ANALYTICS_TOKEN"]
			.as_str()
			.expect("a token")
			.to_owned(),
		secrets["LEPTOSKIT_ANALYTICS_DATABASE_URL"]
			.as_str()
			.expect("an address")
			.to_owned(),
	)
}

/// The password in a database's address.
fn password_of(address: &str) -> String {
	address
		.strip_prefix("postgres://")
		.and_then(|rest| rest.split_once(':'))
		.and_then(|(_, rest)| rest.split_once('@'))
		.map(|(password, _)| password.to_owned())
		.expect("a password")
}

async fn tenants(app: &App) -> Vec<AnalyticsTenant> {
	AnalyticsTenant::query()
		.all(&app.system())
		.await
		.expect("tenants")
}

/// An app with managed analytics becomes a tenant of its cluster's collector:
/// no process of its own, a database named by its environment, and a token the
/// app and the collector share. Nothing is collected until the owner says so.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn an_app_with_analytics_is_served_by_the_collector(app: &App) {
	let shop = Shop::open(app).await;
	let digest = shop.upload(b"first").await;

	// The cluster has no collector yet.
	shop.deploy("production", &digest, with_analytics())
		.await
		.refused(400, "analytics_unavailable");
	assert_eq!(summary(&shop, "production").await, Value::Null);

	for (field, value) in [
		("namespace", json!("Not A Label")),
		("host", json!("collector")),
		("port", json!(0)),
	] {
		let mut wrong = facts();
		wrong["analytics"][field] = value;
		set_facts(&shop, "eu-one", wrong)
			.await
			.refused(400, "invalid_facts");
	}

	set_facts(&shop, "eu-one", facts()).await.expect(200);
	let release = release(&shop, "production", b"first", with_analytics()).await;
	let made = summary(&shop, "production").await;
	let tenant = made["tenant"].as_str().expect("a tenant").to_owned();
	let environment = release["input"]["spec"]["environment"]["environment"]["id"]
		.as_str()
		.expect("an environment");
	let database = format!("ana_{}", environment.replace('-', ""));
	assert_eq!(made["database"], database.as_str());
	assert_eq!(made["state"], "provisioning");
	assert_eq!(made["events"], 0);

	// It runs no process for the service, and leases exactly its two values.
	let spec = &release["input"]["spec"];
	assert_eq!(spec["processes"].as_array().map(Vec::len), Some(1));
	let secrets = release["secrets"].as_object().expect("secrets");
	assert_eq!(secrets.len(), 2, "{:?}", secrets.keys());
	let (token, address) = values_of(&release);
	let password = password_of(&address);
	assert_eq!(token.len(), 64, "{token}");
	assert!(
		address.starts_with(&format!("postgres://{database}:"))
			&& address.contains(&format!("/{database}")),
		"{address}"
	);
	let system = app.system();
	let leases = SecretLease::query().all(&system).await.expect("leases");
	assert_eq!(leases.len(), 2, "{leases:?}");

	// Only an analytics worker asks for tenants, and it takes no jobs.
	for operation in ["analytics_tenants", "report_analytics"] {
		shop.cluster
			.call(operation, json!({}))
			.await
			.refused(403, "analytics_worker_required");
		app.call(operation, json!({}), shop.as_ana())
			.await
			.refused(403, "worker_required");
	}

	for pairing in [
		json!({ "role": "analytics" }),
		json!({ "role": "analytics", "cluster": "eu-one", "organization": shop.org }),
		json!({ "role": "analytics", "cluster": "eu-one", "uses": 2 }),
	] {
		app.call("issue_pairing", pairing, shop.as_ops())
			.await
			.refused(400, "invalid_pairing");
	}

	let collector = collector(&shop, "eu-one").await;
	collector
		.call("claim", json!({ "wait_seconds": 0 }))
		.await
		.refused(403, "analytics_worker_takes_no_jobs");
	collector
		.call("notification_tenants", json!({}))
		.await
		.refused(403, "notifications_worker_required");

	// Its database may not exist before the release is applied.
	assert_eq!(ask(&collector, json!([])).await["changed"], json!([]));
	shop.cluster.finish(&release, applied()).await.expect(200);
	assert_eq!(summary(&shop, "production").await["state"], "waiting");

	let given = changed(&collector, json!([])).await;
	assert_eq!(given["tenant"], tenant.as_str());
	assert_eq!(given["database"], database.as_str());
	assert_eq!(given["duty"], "collect");
	assert_eq!(given["environment"]["environment"]["slug"], "production");
	assert_eq!(given["hostnames"].as_array().map(Vec::len), Some(1));
	assert_eq!(given["usage_cursor"], Value::Null);
	assert_eq!(
		given["secrets"],
		json!({ "database_url": address, "token": token })
	);
	assert_eq!(given["policy"]["analytics"], false);
	assert_eq!(given["policy"]["crashes"], false);
	assert_eq!(given["policy"]["pending"], true);
	assert_eq!(given["policy"]["revision"], 0);

	let recorded = AnalyticsLease::query().all(&system).await.expect("leases");
	assert_eq!(recorded.len(), 1, "{recorded:?}");
	assert_eq!(Some(recorded[0].version), given["version"].as_i64());
	assert_eq!(
		recorded[0].names.0,
		[
			"LEPTOSKIT_ANALYTICS_DATABASE_URL",
			"LEPTOSKIT_SERVICE_ANALYTICS_TOKEN"
		]
	);

	// Holding it, the collector is told nothing new.
	let again = ask(&collector, holding(&given)).await;
	assert_eq!(
		again,
		json!({ "changed": [], "removed": [], "more": false })
	);

	let kept = report(
		&collector,
		json!({ "tenants": [{
			"tenant": tenant, "version": given["version"], "state": "serving",
		}] }),
	)
	.await;
	assert_eq!(kept["tenants"], 1);
	assert_eq!(summary(&shop, "production").await["state"], "active");

	// The collector's own words can quote a value: what people read hides
	// every one.
	report(
		&collector,
		json!({ "tenants": [{
			"tenant": tenant,
			"version": given["version"],
			"state": "failed",
			"reason": format!("can't open {address}\u{1b}[31m with {token}"),
		}] }),
	)
	.await;
	let failed = summary(&shop, "production").await;
	assert_eq!(failed["state"], "failed", "{failed}");
	let reason = failed["reason"].as_str().expect("a reason");
	assert!(reason.starts_with("can't open"), "{reason}");

	for hidden in [token.as_str(), password.as_str(), "\u{1b}"] {
		assert!(!reason.contains(hidden), "{reason}");
	}

	// No table holds a value unsealed, and no answer but the collector's and
	// the release's says one.
	for value in [&token, &password] {
		assert_eq!(app.find_in_every_table(value).await, Vec::<String>::new());
		let jobs = app
			.call("jobs", json!({ "state": "done" }), shop.as_ops())
			.await;
		assert!(!jobs.expect(200).text.contains(value), "{}", jobs.text);
	}

	// Someone else's organisation sees none of it.
	let mallory = app.sign_in("mallory@example.com").await;
	app.call(
		"analytics",
		place(&shop, "production"),
		As::Session(&mallory),
	)
	.await
	.expect(404);
}

/// The owner's choices and the environment's verified hostnames reach the
/// collector without a deployment, each as a new version, and what it said
/// of an older one is stale.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_collector_is_told_what_it_may_collect_and_where(app: &App) {
	let shop = open(app).await;
	ship(&shop, "production", b"first", with_analytics()).await;
	let collector = collector(&shop, "eu-one").await;
	let first = changed(&collector, json!([])).await;
	let version = |tenant: &Value| tenant["version"].as_i64().expect("a version");

	let saved = allow(
		&shop,
		json!({ "analytics": true, "crashes": true, "retention_days": 30 }),
	)
	.await;
	assert_eq!(saved["revision"], 1);
	let allowed = changed(&collector, holding(&first)).await;
	assert!(version(&allowed) > version(&first), "{allowed}");
	assert_eq!(
		allowed["policy"],
		json!({
			"project": first["policy"]["project"],
			"owner": first["policy"]["owner"],
			"analytics": true,
			"crashes": true,
			"pending": false,
			"retention_days": 30,
			"revision": 1,
		})
	);
	let stale = report(
		&collector,
		json!({ "tenants": [{
			"tenant": first["tenant"], "version": first["version"], "state": "serving",
		}] }),
	)
	.await;
	assert_eq!(stale["tenants"], 0);
	assert_eq!(summary(&shop, "production").await["state"], "waiting");

	// Saving what it already is tells the collector nothing.
	allow(&shop, json!({ "retention_days": 30 })).await;
	assert_eq!(
		ask(&collector, holding(&allowed)).await["changed"],
		json!([])
	);

	// A hostname counts from when it is proved, and until it is detached.
	domains::verified(&shop, "notes.example.org").await;
	let wider = changed(&collector, holding(&allowed)).await;
	assert_eq!(wider["hostnames"][0], first["hostnames"][0]);
	assert_eq!(wider["hostnames"][1], "notes.example.org");
	assert_eq!(wider["origin"], Value::Null, "several may connect");
	let mut detach = place(&shop, "production");
	detach["hostname"] = json!("notes.example.org");
	app.call("detach_domain", detach, shop.as_ana())
		.await
		.expect(200);
	let narrower = changed(&collector, holding(&wider)).await;
	assert_eq!(narrower["hostnames"], first["hostnames"]);
	assert_eq!(narrower["origin"], first["origin"]);

	// Turned off, the collector is told that too.
	allow(&shop, json!({ "analytics": false, "crashes": false })).await;
	let off = changed(&collector, holding(&narrower)).await;
	assert_eq!(off["policy"]["analytics"], false);
	assert_eq!(off["policy"]["crashes"], false);
	assert_eq!(off["policy"]["retention_days"], 30);
}

/// A tenant stays assigned when its live release drops the service, so what it
/// stored still expires; it takes nothing meanwhile. Deleting the environment
/// ends it, and the removal job names its database.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn an_analytics_tenant_outlives_the_releases_that_use_it(app: &App) {
	let shop = open(app).await;
	staging(&shop).await;
	allow(&shop, json!({ "analytics": true, "crashes": true })).await;
	let collector = collector(&shop, "eu-one").await;
	ship(&shop, "staging", b"with", with_analytics()).await;
	let given = changed(&collector, json!([])).await;
	assert_eq!(given["policy"]["analytics"], true);

	ship(&shop, "staging", b"without", without_analytics()).await;
	assert_eq!(summary(&shop, "staging").await["state"], "retaining");
	let kept = changed(&collector, holding(&given)).await;
	assert_eq!(kept["tenant"], given["tenant"]);
	assert_eq!(kept["duty"], "retain");
	assert_eq!(kept["hostnames"], json!([]));
	assert_eq!(kept["origin"], Value::Null);
	assert_eq!(kept["policy"]["analytics"], false);
	assert_eq!(kept["policy"]["crashes"], false);
	assert_eq!(
		kept["policy"]["retention_days"],
		given["policy"]["retention_days"]
	);
	assert_eq!(kept["secrets"], given["secrets"]);

	// Served or not, its sweep can fail, and people are told.
	report(
		&collector,
		json!({ "tenants": [{
			"tenant": kept["tenant"], "version": kept["version"], "state": "failed",
			"reason": "the sweep failed",
		}] }),
	)
	.await;
	assert_eq!(summary(&shop, "staging").await["state"], "failed");

	// With the service again, it is the same tenant.
	ship(&shop, "staging", b"again", with_analytics()).await;
	let back = changed(&collector, holding(&kept)).await;
	assert_eq!(back["tenant"], given["tenant"]);
	assert_eq!(back["duty"], "collect");
	assert_eq!(back["policy"]["analytics"], true);

	// The cluster can't forget its collector or its server meanwhile.
	let mut without = facts();
	without["analytics"] = Value::Null;
	set_facts(&shop, "eu-one", without)
		.await
		.refused(409, "cluster_has_analytics");
	let mut without = facts();
	without["postgres"] = Value::Null;
	set_facts(&shop, "eu-one", without)
		.await
		.refused(409, "cluster_has_databases");

	let mut delete = place(&shop, "staging");
	delete["confirm"] = json!("staging");
	app.call("delete_environment", delete, shop.as_ana())
		.await
		.expect(200);
	let gone = ask(&collector, holding(&back)).await;
	assert_eq!(gone["changed"], json!([]));
	assert_eq!(gone["removed"], json!([given["tenant"]]));
	let destroy = shop.cluster.take().await;
	assert_eq!(destroy["input"]["kind"], "destroy_environment");
	assert_eq!(destroy["input"]["analytics"], given["database"]);
	shop.cluster
		.finish(
			&destroy,
			json!({ "kind": "destroy_environment", "result": "destroyed" }),
		)
		.await
		.expect(200);

	assert_eq!(tenants(app).await.len(), 0);
	set_facts(&shop, "eu-one", json!({ "wakes_sleeping": true }))
		.await
		.expect(200);
}

/// A rollback to, and a rescale of, a release that uses analytics keep its
/// tenant and its values, and a rollback to one without leaves it retained.
pub async fn a_rolled_back_or_rescaled_release_keeps_its_analytics(app: &App) {
	let shop = open(app).await;
	let collector = collector(&shop, "eu-one").await;
	ship(&shop, "production", b"plain", without_analytics()).await;
	assert_eq!(summary(&shop, "production").await, Value::Null);
	let with = ship(&shop, "production", b"with", with_analytics()).await;
	let back_to = async |number: u64| {
		let mut rollback = place(&shop, "production");
		rollback["to"] = json!(number);
		app.call("rollback", rollback, shop.as_ana())
			.await
			.expect(200);
		let release = shop.cluster.take().await;
		shop.cluster.finish(&release, applied()).await.expect(200);
		release
	};

	let plain = back_to(1).await;
	assert_eq!(
		plain["secrets"]["LEPTOSKIT_SERVICE_ANALYTICS_TOKEN"],
		Value::Null
	);
	assert_eq!(summary(&shop, "production").await["state"], "retaining");
	let again = back_to(2).await;
	assert_eq!(values_of(&again), values_of(&with));
	let given = changed(&collector, json!([])).await;
	assert_eq!(given["duty"], "collect");

	let environments = app
		.call(
			"environments",
			json!({ "organization": shop.org, "project": "notes" }),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json();
	let mut scale = place(&shop, "production");
	scale["revision"] = environments[0]["revision"].clone();
	scale["scale"] = json!({
		"app": { "size": "m", "min": 1, "max": 1, "sleep": "never" },
		"services": {},
	});
	app.call("update_environment", scale, shop.as_ana())
		.await
		.expect(200);
	let scaled = shop.cluster.take().await;
	assert_eq!(values_of(&scaled), values_of(&with));
	shop.cluster.finish(&scaled, applied()).await.expect(200);
	assert_eq!(
		ask(&collector, holding(&given)).await["changed"],
		json!([]),
		"nothing the collector is given changed"
	);
}

/// A collector serves its own cluster's tenants and no other's: another
/// cluster's is given none of them, and nobody keeps what it says of them.
pub async fn a_collector_serves_only_its_own_cluster(app: &App) {
	let shop = open(app).await;
	ship(&shop, "production", b"first", with_analytics()).await;
	let tenant = summary(&shop, "production").await["tenant"].clone();

	register_cluster(app, &shop.ops, "eu-two").await;
	let other = collector(&shop, "eu-two").await;
	let answer = ask(&other, json!([{ "tenant": tenant, "version": 1 }])).await;
	assert_eq!(answer["changed"], json!([]));
	assert_eq!(answer["removed"], json!([tenant]));
	let version = tenants(app).await[0].version;
	let kept = report(
		&other,
		json!({
			"tenants": [{
				"tenant": tenant, "version": version, "state": "failed", "reason": "not mine",
			}],
			"usage": [{ "tenant": tenant, "after": null, "until": "x", "events": 1000 }],
		}),
	)
	.await;
	assert_eq!(kept, json!({ "tenants": 0, "cursors": {} }));
	let after = summary(&shop, "production").await;
	assert_eq!(after["events"], 0);
	assert_eq!(after["state"], "waiting");

	let leases = AnalyticsLease::query()
		.all(&app.system())
		.await
		.expect("leases");
	assert_eq!(leases.len(), 0, "{leases:?}");

	// A revoked collector is told nothing at all.
	app.call(
		"revoke_worker",
		json!({ "worker": other.id }),
		shop.as_ops(),
	)
	.await
	.expect(200);
	let refused = other.call("analytics_tenants", json!({})).await;
	assert!(
		(401..=403).contains(&refused.status),
		"{} {}",
		refused.status,
		refused.text
	);
	assert_eq!(
		summary(&shop, "production").await["rotating"],
		false,
		"it was given none of this cluster's values"
	);
}

/// Revoking a worker that was given tenants' values gives each new ones. The
/// collector takes both until a release that leased the new ones is applied; a
/// release that fails tells it to open the database again.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn revoking_a_worker_gives_its_analytics_tenants_new_values(app: &App) {
	let shop = open(app).await;
	let first = ship(&shop, "production", b"first", with_analytics()).await;
	let (token, address) = values_of(&first);
	let revoked = collector(&shop, "eu-one").await;
	let before = changed(&revoked, json!([])).await;
	let revoke = async |worker: &str| {
		app.call("revoke_worker", json!({ "worker": worker }), shop.as_ops())
			.await
			.expect(200);
	};

	revoke(&revoked.id).await;
	assert_eq!(summary(&shop, "production").await["rotating"], true);
	let told = AuditEvent::query()
		.filter(|event| event.action.eq("analytics.rotate"))
		.all(&app.system())
		.await
		.expect("events");
	assert_eq!(told.len(), 1, "the tenant's owners are told");

	let collector = collector(&shop, "eu-one").await;
	let both = changed(&collector, holding(&before)).await;
	assert_eq!(both["secrets"]["token"], token.as_str());
	assert_eq!(both["secrets"]["database_url"], address.as_str());
	let next = (
		both["secrets"]["next"]["token"]
			.as_str()
			.expect("a token")
			.to_owned(),
		both["secrets"]["next"]["database_url"]
			.as_str()
			.expect("an address")
			.to_owned(),
	);
	assert_ne!(next.0, token);
	assert_ne!(password_of(&next.1), password_of(&address));

	// What is replacing them is hidden in the collector's words too.
	report(
		&collector,
		json!({ "tenants": [{
			"tenant": both["tenant"], "version": both["version"], "state": "failed",
			"reason": format!("tried {} and {}", next.0, next.1),
		}] }),
	)
	.await;
	let reason = summary(&shop, "production").await["reason"].to_string();
	assert!(!reason.contains(&next.0), "{reason}");
	assert!(!reason.contains(&password_of(&next.1)), "{reason}");

	// A release with them fails, and so does putting the live one back: the
	// database may take only the new password now.
	let failing = release(&shop, "production", b"failing", with_analytics()).await;
	assert_eq!(values_of(&failing), next);
	shop.cluster
		.finish(&failing, did_not_start())
		.await
		.expect(200);
	let restore = shop.cluster.take().await;
	assert_eq!(values_of(&restore), next);
	shop.cluster
		.finish(&restore, did_not_start())
		.await
		.expect(200);
	assert_eq!(summary(&shop, "production").await["rotating"], true);
	let reopened = changed(&collector, holding(&both)).await;
	assert_eq!(reopened["secrets"], both["secrets"]);

	// One that is applied finishes it.
	let second = ship(&shop, "production", b"second", with_analytics()).await;
	assert_eq!(values_of(&second), next);
	assert_eq!(summary(&shop, "production").await["rotating"], false);
	let moved = changed(&collector, holding(&reopened)).await;
	assert_eq!(
		moved["secrets"],
		json!({ "token": next.0, "database_url": next.1 })
	);

	// The cluster's own worker leased them to every release, so revoking it
	// does the same; a build worker never had any.
	revoke(&shop.build.id).await;
	assert_eq!(summary(&shop, "production").await["rotating"], false);
	revoke(&shop.cluster.id).await;
	let again = changed(&collector, holding(&moved)).await;
	assert_ne!(again["secrets"]["next"]["token"], next.0.as_str());
	assert!(again["secrets"]["next"]["token"].is_string(), "{again}");
}

/// A tenant's sealed value copied to another tenant opens nowhere: the
/// collector drops the one it can't be given any more, and is given the rest.
pub async fn a_copied_analytics_value_opens_nowhere_else(app: &App) {
	let shop = open(app).await;
	staging(&shop).await;
	ship(&shop, "production", b"first", with_analytics()).await;
	ship(&shop, "staging", b"second", with_analytics()).await;
	let collector = collector(&shop, "eu-one").await;
	let held: Vec<Value> = ask(&collector, json!([])).await["changed"]
		.as_array()
		.expect("tenants")
		.iter()
		.map(|given| json!({ "tenant": given["tenant"], "version": given["version"] }))
		.collect();
	assert_eq!(held.len(), 2);

	let production = summary(&shop, "production").await["tenant"].clone();
	let copied = summary(&shop, "staging").await["tenant"].clone();
	let system = app.system();
	let mut rows = tenants(app).await;
	let from = rows
		.iter()
		.find(|row| json!(row.id.uuid()) == production)
		.expect("production's tenant")
		.sealed_token
		.clone();
	let row = rows
		.iter_mut()
		.find(|row| json!(row.id.uuid()) == copied)
		.expect("staging's tenant");
	row.sealed_token = from;
	row.version += 1;
	row.save(&system).await.expect("copy the token");

	let answer = ask(&collector, json!(held)).await;
	assert_eq!(answer["changed"], json!([]));
	assert_eq!(answer["removed"], json!([copied]));
	let failed = summary(&shop, "staging").await;
	assert_eq!(failed["state"], "failed");
	assert!(
		failed["reason"]
			.as_str()
			.is_some_and(|reason| reason.contains("the vault couldn't open")),
		"{failed}"
	);
	assert_eq!(summary(&shop, "production").await["state"], "waiting");
}

/// A project that moves takes its tenant with it: the same database, token and
/// password, sealed for the new owner, who hasn't allowed any collection yet.
/// A rotation under way moves too.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn analytics_move_with_their_project(app: &App) {
	let mut shop = open(app).await;
	allow(&shop, json!({ "analytics": true, "crashes": true })).await;
	ship(&shop, "production", b"first", with_analytics()).await;
	let revoked = collector(&shop, "eu-one").await;
	app.call(
		"revoke_worker",
		json!({ "worker": revoked.id }),
		shop.as_ops(),
	)
	.await
	.expect(200);
	let collector = collector(&shop, "eu-one").await;
	let before = changed(&collector, json!([])).await;
	assert_eq!(before["policy"]["analytics"], true);
	assert!(before["secrets"]["next"].is_object(), "{before}");
	let sealed = tenants(app).await.remove(0);

	app.call(
		"create_organization",
		json!({ "slug": "acme", "name": "Acme" }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	app.call(
		"transfer_project",
		json!({ "organization": shop.org, "project": "notes", "to": "acme", "confirm": "notes" }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	"acme".clone_into(&mut shop.org);

	let acme = super::org(&app.system(), "acme").await.id;
	let moved = tenants(app).await.remove(0);
	assert_eq!(moved.organization_id, acme);
	assert_ne!(moved.sealed_token, sealed.sealed_token);
	assert_ne!(moved.sealed_password, sealed.sealed_password);

	let after = changed(&collector, holding(&before)).await;
	assert_eq!(after["tenant"], before["tenant"]);
	assert_eq!(after["database"], before["database"]);
	assert_eq!(after["secrets"], before["secrets"]);
	assert_eq!(
		after["environment"]["environment"]["id"],
		before["environment"]["environment"]["id"]
	);
	assert_eq!(after["policy"]["owner"], json!(acme.uuid()));
	assert_eq!(after["policy"]["project"], before["policy"]["project"]);
	assert_eq!(after["policy"]["analytics"], false);
	assert_eq!(after["policy"]["crashes"], false);
	assert!(
		after["policy"]["revision"].as_i64() > before["policy"]["revision"].as_i64(),
		"{after}"
	);

	// Its next release there finishes the rotation.
	let second = ship(&shop, "production", b"second", with_analytics()).await;
	assert_eq!(values_of(&second).0, before["secrets"]["next"]["token"]);
	assert_eq!(summary(&shop, "production").await["rotating"], false);
}

/// Deleting a project deletes each of its environments, and each removal names
/// that environment's analytics database.
pub async fn a_deleted_project_names_its_analytics_databases(app: &App) {
	let shop = open(app).await;
	staging(&shop).await;
	ship(&shop, "production", b"first", with_analytics()).await;
	ship(&shop, "staging", b"second", with_analytics()).await;
	let mut named: Vec<String> = tenants(app)
		.await
		.into_iter()
		.map(|row| row.database)
		.collect();
	named.sort();
	assert_eq!(named.len(), 2);

	app.call(
		"delete_project",
		json!({ "organization": shop.org, "project": "notes", "confirm": "notes" }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	let mut removed = Vec::new();

	while let Some(destroy) = shop.cluster.claim().await {
		removed.push(
			destroy["input"]["analytics"]
				.as_str()
				.expect("a database")
				.to_owned(),
		);
		shop.cluster
			.finish(
				&destroy,
				json!({ "kind": "destroy_environment", "result": "destroyed" }),
			)
			.await
			.expect(200);
	}

	removed.sort();
	assert_eq!(removed, named);
}

/// A tenant's events are counted once, from where the last count kept ended,
/// and are nobody's bill: no meter, no cost, and no cap.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn counted_analytics_are_never_billed(app: &App) {
	let shop = open(app).await;
	ship(&shop, "production", b"first", with_analytics()).await;
	let collector = collector(&shop, "eu-one").await;
	let given = changed(&collector, json!([])).await;
	let tenant = given["tenant"].as_str().expect("a tenant").to_owned();
	let metered = async || {
		UsageTotal::query()
			.all(&app.system())
			.await
			.expect("usage")
			.into_iter()
			.map(|row| (row.meter, row.quantity))
			.collect::<Vec<_>>()
	};
	let meters = metered().await;
	let bill = billing::usage(&shop).await;

	let count = async |after: Value, until: &str, events: u64| {
		let kept = report(
			&collector,
			json!({ "usage": [{
				"tenant": tenant, "after": after, "until": until, "events": events,
			}] }),
		)
		.await;
		(
			kept["cursors"][tenant.as_str()].clone(),
			summary(&shop, "production").await["events"].clone(),
		)
	};
	assert_eq!(count(Value::Null, "a", 50).await, (json!("a"), json!(50)));
	// Repeated, and from somewhere that isn't where the last one ended.
	assert_eq!(count(Value::Null, "a", 50).await, (json!("a"), json!(50)));
	assert_eq!(count(json!("z"), "b", 90).await, (json!("a"), json!(50)));
	// A whole count, so it never goes down.
	assert_eq!(count(json!("a"), "b", 10).await, (json!("a"), json!(50)));
	assert_eq!(
		count(json!("a"), "b", 2_000_000_000).await,
		(json!("b"), json!(2_000_000_000_u64))
	);

	// Counting changes nothing the collector serves, and a collector that asks
	// afresh goes on from there.
	assert_eq!(ask(&collector, holding(&given)).await["changed"], json!([]));
	assert_eq!(
		changed(&collector, json!([])).await["usage_cursor"],
		json!("b")
	);

	for (usage, refusal) in [
		(
			json!({ "tenant": tenant, "after": "b", "until": "b", "events": 1 }),
			"invalid_cursor",
		),
		(
			json!({ "tenant": tenant, "after": "b", "until": "c", "events": u64::MAX }),
			"too_many_events",
		),
	] {
		collector
			.call("report_analytics", json!({ "usage": [usage] }))
			.await
			.refused(400, refusal);
	}

	// Two billion events later: the same meters, the same cost, and under the
	// same cap the next deployment goes ahead.
	assert_eq!(metered().await, meters);
	let after = billing::usage(&shop).await;
	assert_eq!(after["quantities"], bill["quantities"]);
	assert_eq!(after["cost"], bill["cost"]);
	assert_eq!(after["cost"]["cap_reached"], false);
	shop.sweep().await;
	assert_eq!(shop.cluster.claim().await, None, "nothing is suspended");
	ship(&shop, "production", b"second", with_analytics()).await;
}
