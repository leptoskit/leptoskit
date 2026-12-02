//! Plan grants, invites that carry a plan, and the trial a new personal
//! organisation starts with, run on SQLite (`control.rs`) and Postgres
//! (`postgres.rs`).

use leptoskit_cloud::billing::SubscriptionStatus;
use leptoskit_cloud::pricing::Catalogue;
use leptoskit_cloud::server::ControlConfig;
use leptoskit_cloud::server::Trial;
use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::CloudInvite;
use leptoskit_cloud::tables::Organization;
use leptoskit_cloud::tables::PlanGrant;
use serde_json::Value;
use serde_json::json;

use super::App;
use super::As;
use super::billing::ship_after;
use super::shipping;
use super::shipping::Shop;
use super::subscriptions;
use super::subscriptions::Till;

/// The tests' catalogue with `team` sold beside `pro`, and `staff`, a plan
/// priced by agreement: no monthly price, no spend cap, no limits.
pub fn catalogue() -> Catalogue {
	leptoskit_cloud::server::catalogue_from_json(
		r#"{
			"currency": "usd",
			"plans": [
				{
					"id": "hobby", "name": "Hobby", "monthly": 0,
					"allowances": { "build_minutes_linux": 2 },
					"limits": { "organizations": 2, "projects": 1, "custom_domains": 0 }
				},
				{
					"id": "pro", "name": "Pro", "monthly": 2000, "included_usage": 20,
					"limits": { "custom_domains": 2 },
					"spend_cap": 50
				},
				{
					"id": "team", "name": "Team", "monthly": 5000, "included_usage": 20,
					"limits": { "custom_domains": 2 },
					"spend_cap": 500
				},
				{ "id": "staff", "name": "Staff" }
			],
			"meters": {
				"build_minutes_linux": { "minor": 10 },
				"compute_seconds_xs": { "minor": 1, "per": 100 }
			}
		}"#,
	)
	.expect("a catalogue")
}

/// A control plane that sells `pro` and `team` through `till`, with
/// [`catalogue`].
pub fn granting(till: &Till) -> impl FnOnce(&mut ControlConfig) + use<> {
	let taking = subscriptions::taking_payment_for_two_plans(till);
	move |config| {
		taking(config);
		config.catalogue = Some(catalogue());
	}
}

/// [`granting`] with a thirty-day trial of `pro` for every new personal
/// organisation.
pub fn trialling(till: &Till) -> impl FnOnce(&mut ControlConfig) + use<> {
	let granting = granting(till);
	move |config| {
		granting(config);
		config.trial = Some(Trial {
			plan: "pro".to_owned(),
			days: 30,
		});
	}
}

/// [`trialling`] on an invite-only cloud.
pub fn trialling_by_invite(till: &Till) -> impl FnOnce(&mut ControlConfig) + use<> {
	let trialling = trialling(till);
	move |config| {
		trialling(config);
		config.invite_only = true;
	}
}

/// What the billing page says about `organization`, as `caller` asks.
async fn subscription(app: &App, organization: &str, caller: As<'_>) -> Value {
	app.call(
		"subscription",
		json!({ "organization": organization }),
		caller,
	)
	.await
	.expect(200)
	.json()
}

/// How many audit entries `action` has.
async fn audited(app: &App, action: &str) -> usize {
	AuditEvent::query()
		.filter(|event| event.action.eq(action))
		.count(&app.system())
		.await
		.expect("audit")
		.try_into()
		.expect("a count")
}

/// How many plan grants there are.
async fn grants(app: &App) -> usize {
	PlanGrant::query()
		.count(&app.system())
		.await
		.expect("grants")
		.try_into()
		.expect("a count")
}

/// Has the provider say that `id`, of `customer`, is `status` on `price`,
/// and sends the event about it.
async fn provider_says(
	app: &App,
	till: &Till,
	event: &str,
	(id, customer): (&str, &str),
	status: SubscriptionStatus,
	price: &str,
) {
	till.subscribe(id, customer, status, price);
	assert_eq!(
		subscriptions::send(
			app,
			event,
			"customer.subscription.updated",
			json!({ "id": id })
		)
		.await,
		200,
		"the event about {id} is dealt with"
	);
}

/// Moves the grant of `organization` to have ended a minute ago.
async fn ends_now(app: &App, organization: &str) {
	let slug = organization.to_owned();
	let id = Organization::query()
		.filter(|row| row.slug.eq(slug.as_str()))
		.one(&app.system())
		.await
		.expect("the organisation")
		.id;
	PlanGrant::update()
		.filter(|row| row.organization_id.eq(id))
		.set(
			|row| row.expires_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::minutes(1)),
		)
		.run(&app.system())
		.await
		.expect("end the grant");
}

/// An operator grants a plan, and the subscription's events don't move the
/// organisation off it: the subscription only says what it pays for, which
/// the organisation is on again once the grant is revoked. Revoking
/// nothing, and granting what the catalogue doesn't have, are refused.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_grant_outlasts_the_subscriptions_events(app: &App, till: &Till) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let ops = shipping::operator(app).await;
	let grant = |args: Value| app.call("grant_plan", args, As::Session(&ops));

	grant(json!({ "organization": org, "plan": "gold" }))
		.await
		.refused(404, "plan_not_found");
	grant(json!({ "organization": org, "plan": "team", "days": 0 }))
		.await
		.refused(400, "invalid_days");
	grant(json!({ "organization": org, "plan": "team", "days": 3_651 }))
		.await
		.refused(400, "invalid_days");
	grant(json!({ "organization": "nobody-here", "plan": "team" }))
		.await
		.refused(404, "organization_not_found");
	app.call(
		"revoke_plan_grant",
		json!({ "organization": org }),
		As::Session(&ops),
	)
	.await
	.refused(404, "grant_not_found");
	// Only an operator grants.
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "team" }),
		As::Session(&ana),
	)
	.await
	.expect(403);

	let granted = grant(json!({
		"organization": org, "plan": "team", "days": 30, "note": "design partner"
	}))
	.await
	.expect(200)
	.json();
	assert_eq!(
		(&granted["plan"], &granted["trial"], &granted["note"]),
		(&json!("team"), &json!(false), &json!("design partner")),
		"{granted}"
	);
	let summary = subscription(app, &org, As::Session(&ana)).await;
	assert_eq!(summary["plan"], "team", "{summary}");
	assert_eq!(summary["grant"]["plan"], "team", "{summary}");
	assert_eq!(summary["grant"]["unbilled"], true, "{summary}");
	assert!(summary["grant"]["expires_at"].is_string(), "{summary}");

	// Ana subscribes to `pro` while on the grant: still `team`, and now
	// something pays.
	app.call(
		"checkout",
		json!({ "organization": org, "plan": "pro" }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	provider_says(
		app,
		till,
		"evt_g1",
		("sub_g1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;
	let paying = subscription(app, &org, As::Session(&ana)).await;
	assert_eq!(
		(&paying["plan"], &paying["status"]),
		(&json!("team"), &json!("active")),
		"{paying}"
	);
	assert_eq!(paying["grant"]["unbilled"], false, "{paying}");
	// A change of the subscription's plan doesn't move it either.
	provider_says(
		app,
		till,
		"evt_g2",
		("sub_g1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::TEAM_PRICE,
	)
	.await;
	provider_says(
		app,
		till,
		"evt_g3",
		("sub_g1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;
	assert_eq!(
		subscription(app, &org, As::Session(&ana)).await["plan"],
		"team"
	);
	assert_eq!(audited(app, "billing.plan_changed").await, 0);

	// The listing shows it.
	let listed = app
		.call("plan_grants", json!({}), As::Session(&ops))
		.await
		.expect(200)
		.json();
	assert_eq!(listed.as_array().map(Vec::len), Some(1), "{listed}");
	assert_eq!(listed[0]["organization"], org, "{listed}");

	// Revoked, the organisation is on what its subscription pays for.
	app.call(
		"revoke_plan_grant",
		json!({ "organization": org }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	let revoked = subscription(app, &org, As::Session(&ana)).await;
	assert_eq!(revoked["plan"], "pro", "{revoked}");
	assert!(revoked.get("grant").is_none(), "{revoked}");
	assert_eq!(
		(
			audited(app, "plan_grant.grant").await,
			audited(app, "plan_grant.revoke").await
		),
		(1, 1)
	);
	assert_eq!(grants(app).await, 0);
}

/// A grant that ends on its date puts the organisation on what its
/// subscription pays for, or, with none, where everyone starts. Nothing
/// is deleted: its projects are still there.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_grant_that_ends_falls_back(app: &App, till: &Till) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	app.project(As::Session(&ana), &org, "notes").await;
	let ops = shipping::operator(app).await;
	app.call(
		"checkout",
		json!({ "organization": org, "plan": "pro" }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	provider_says(
		app,
		till,
		"evt_e1",
		("sub_e1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "team", "days": 1 }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	assert_eq!(
		subscription(app, &org, As::Session(&ana)).await["plan"],
		"team"
	);

	// Not yet: the sweep leaves a grant with time left.
	assert_eq!(app.control.sweep().await.expect("a sweep").plan_grants, 0);
	ends_now(app, &org).await;
	assert_eq!(app.control.sweep().await.expect("a sweep").plan_grants, 1);
	let ended = subscription(app, &org, As::Session(&ana)).await;
	assert_eq!(
		(&ended["plan"], &ended["status"]),
		(&json!("pro"), &json!("active")),
		"{ended}"
	);
	assert!(ended.get("grant").is_none(), "{ended}");
	assert_eq!(audited(app, "plan_grant.expire").await, 1);

	// Another grant ends after the subscription is over: back where
	// everyone starts, with the project kept.
	provider_says(
		app,
		till,
		"evt_e2",
		("sub_e1", "cus_1"),
		SubscriptionStatus::Canceled,
		subscriptions::PRO_PRICE,
	)
	.await;
	assert_eq!(
		subscription(app, &org, As::Session(&ana)).await["plan"],
		"hobby"
	);
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "team", "days": 1 }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	ends_now(app, &org).await;
	assert_eq!(app.control.sweep().await.expect("a sweep").plan_grants, 1);
	assert_eq!(
		subscription(app, &org, As::Session(&ana)).await["plan"],
		"hobby"
	);
	let projects = app
		.call(
			"projects",
			json!({ "organization": org }),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(projects.as_array().map(Vec::len), Some(1), "{projects}");
}

/// An organisation on a priced plan by grant, with nothing paying, stops at
/// what the plan includes, as a free plan does, and can't raise its cap;
/// once a subscription pays, the plan's own cap is in force. A plan priced
/// by agreement isn't stopped.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn granted_usage_stops_at_what_the_plan_includes(app: &App, till: &Till) {
	let shop = Shop::open(app).await;
	app.call(
		"grant_plan",
		json!({ "organization": shop.org, "plan": "pro", "days": 30 }),
		shop.as_ops(),
	)
	.await
	.expect(200);

	// Three build minutes at ten each: past the twenty `pro` includes.
	ship_after(&shop, b"first", 5).await;
	ship_after(&shop, b"second", 61).await;
	let used = super::billing::usage(&shop).await;
	let cost = &used["cost"];
	assert_eq!(used["plan"], "pro", "{used}");
	assert_eq!(
		(&cost["over"], &cost["spend_cap"], &cost["cap_reached"]),
		(&json!(10), &json!(0), &json!(true)),
		"{cost}"
	);
	let digest = shop.upload(b"third").await;
	let refused = shop
		.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await;
	refused.refused(403, "spend_cap_reached");
	assert!(refused.message().contains("by grant"), "{}", refused.text);
	app.call(
		"set_spend_cap",
		json!({ "organization": shop.org, "cap": 100 }),
		shop.as_ana(),
	)
	.await
	.refused(403, "payment_required");

	// A subscription pays: `pro`'s own cap of fifty is in force.
	app.call(
		"checkout",
		json!({ "organization": shop.org, "plan": "pro" }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	provider_says(
		app,
		till,
		"evt_u1",
		("sub_u1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;
	let paid = super::billing::usage(&shop).await;
	assert_eq!(
		(&paid["cost"]["spend_cap"], &paid["cost"]["cap_reached"]),
		(&json!(50), &json!(false)),
		"{paid}"
	);
	provider_says(
		app,
		till,
		"evt_u2",
		("sub_u1", "cus_1"),
		SubscriptionStatus::Canceled,
		subscriptions::PRO_PRICE,
	)
	.await;
	assert_eq!(
		super::billing::usage(&shop).await["cost"]["cap_reached"],
		true
	);

	// By agreement, the catalogue's own terms: no cap.
	app.call(
		"grant_plan",
		json!({ "organization": shop.org, "plan": "staff" }),
		shop.as_ops(),
	)
	.await
	.expect(200);
	let staff = super::billing::usage(&shop).await;
	assert_eq!(staff["plan"], "staff", "{staff}");
	assert_eq!(staff["cost"]["cap_reached"], false, "{staff}");
	let summary = subscription(app, &shop.org, shop.as_ana()).await;
	assert_eq!(
		summary["grant"],
		json!({ "plan": "staff", "expires_at": null, "trial": false, "unbilled": false }),
		"{summary}"
	);
	shop.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await
		.expect(200);
}

/// Every new personal organisation starts on the trial, once per person:
/// however many first requests race, and not again once it is revoked. An
/// organisation someone makes besides it starts where everyone starts.
pub async fn the_trial_is_given_once(app: &App) {
	let dan = app.sign_in("dan@example.com").await;
	let calls = (0..4).map(|_| app.call("whoami", json!({}), As::Session(&dan)));
	for answer in futures::future::join_all(calls).await {
		answer.expect(200);
	}
	let org = app.personal(As::Session(&dan)).await;
	let summary = subscription(app, &org, As::Session(&dan)).await;
	assert_eq!(summary["plan"], "pro", "{summary}");
	assert_eq!(summary["grant"]["trial"], true, "{summary}");
	assert_eq!(summary["grant"]["unbilled"], true, "{summary}");
	assert_eq!(
		(grants(app).await, audited(app, "plan_grant.trial").await),
		(1, 1)
	);

	let team = app
		.call(
			"create_organization",
			json!({ "slug": "dans-team", "name": "Dan's team" }),
			As::Session(&dan),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(team["plan"], "hobby", "{team}");

	let ops = shipping::operator(app).await;
	app.call(
		"revoke_plan_grant",
		json!({ "organization": org }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	app.call("whoami", json!({}), As::Session(&dan))
		.await
		.expect(200);
	assert_eq!(
		subscription(app, &org, As::Session(&dan)).await["plan"],
		"hobby"
	);
	// The operator's own personal organisation had its trial too.
	assert_eq!(audited(app, "plan_grant.trial").await, 2);
	assert_eq!(grants(app).await, 1);
}

/// Issues an invite as `ops` with `args`, and returns its code.
async fn issue(app: &App, ops: &str, args: Value) -> (String, Value) {
	let issued = app
		.call("issue_cloud_invite", args, As::Session(ops))
		.await
		.expect(200)
		.json();
	(
		issued["code"].as_str().expect("a code").to_owned(),
		issued["invite"].clone(),
	)
}

/// How many times the invite `id` was used.
async fn uses(app: &App, id: &str) -> i64 {
	let id = leptoskit_db::Id::<CloudInvite>::from_uuid(id.parse().expect("a uuid"));
	CloudInvite::query()
		.filter(|row| row.id.eq(id))
		.one(&app.system())
		.await
		.expect("the invite")
		.uses
}

/// An invite that carries a plan gives it, for its days, to the
/// organisation of whoever redeems it, in place of the trial; again is
/// the same. Someone whose organisation already has a grant keeps theirs,
/// and the invite isn't used up on them.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn an_invite_gives_its_plan_once_and_never_over_another(app: &App) {
	let ops = shipping::operator(app).await;
	let issue_with = |args: Value| app.call("issue_cloud_invite", args, As::Session(&ops));
	issue_with(json!({ "plan": "gold" }))
		.await
		.refused(404, "plan_not_found");
	issue_with(json!({ "plan_days": 30 }))
		.await
		.refused(400, "invalid_days");
	issue_with(json!({ "plan": "team", "plan_days": 0 }))
		.await
		.refused(400, "invalid_days");

	let (code, invite) = issue(
		app,
		&ops,
		json!({ "plan": "team", "plan_days": 30, "max_uses": 5, "note": "launch week" }),
	)
	.await;
	assert_eq!(
		(&invite["plan"], &invite["plan_days"]),
		(&json!("team"), &json!(30)),
		"{invite}"
	);
	let id = invite["id"].as_str().expect("an id").to_owned();

	// Bob is new: his organisation starts on `team`, and no trial.
	let bob = app.sign_in("bob@example.com").await;
	let redeemed = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": code }),
			As::Session(&bob),
		)
		.await
		.expect(200)
		.json();
	let org = redeemed["slug"].as_str().expect("a slug").to_owned();
	let summary = subscription(app, &org, As::Session(&bob)).await;
	assert_eq!(summary["plan"], "team", "{summary}");
	assert_eq!(summary["grant"]["trial"], false, "{summary}");
	assert!(summary["grant"]["expires_at"].is_string(), "{summary}");
	assert_eq!(uses(app, &id).await, 1);
	// Again changes nothing.
	app.call(
		"redeem_cloud_invite",
		json!({ "code": code }),
		As::Session(&bob),
	)
	.await
	.expect(200);
	assert_eq!(uses(app, &id).await, 1);
	let listed = app
		.call("plan_grants", json!({}), As::Session(&ops))
		.await
		.expect(200)
		.json();
	let bobs = listed
		.as_array()
		.expect("grants")
		.iter()
		.find(|grant| grant["organization"] == org.as_str())
		.expect("bob's grant")
		.clone();
	assert_eq!(bobs["invite"], id.as_str(), "{bobs}");

	// Carol came in on a plain invite and has the trial: she keeps it.
	let (plain, _) = issue(app, &ops, json!({})).await;
	let carol = app.sign_in("carol@example.com").await;
	let carols = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": plain }),
			As::Session(&carol),
		)
		.await
		.expect(200)
		.json();
	let carols = carols["slug"].as_str().expect("a slug").to_owned();
	assert_eq!(
		subscription(app, &carols, As::Session(&carol)).await["grant"]["trial"],
		true
	);
	app.call(
		"redeem_cloud_invite",
		json!({ "code": code }),
		As::Session(&carol),
	)
	.await
	.expect(200);
	let kept = subscription(app, &carols, As::Session(&carol)).await;
	assert_eq!(kept["plan"], "pro", "{kept}");
	assert_eq!(kept["grant"]["trial"], true, "{kept}");
	assert_eq!(uses(app, &id).await, 1);

	let redeems = AuditEvent::query()
		.filter(|event| event.action.eq("cloud_invite.redeem"))
		.all(&app.system())
		.await
		.expect("audit");
	assert!(
		redeems.iter().any(|event| {
			event
				.target
				.as_deref()
				.is_some_and(|t| t.ends_with("granting team"))
		}),
		"{redeems:?}"
	);
	// No code in the audit log.
	assert_eq!(app.find_in_every_table(&code).await, Vec::<String>::new());
}

/// `id` as a literal of `db`'s dialect.
fn id_literal(db: &leptoskit_db::Db, id: uuid::Uuid) -> String {
	match db.dialect() {
		leptoskit_db::Dialect::Sqlite => format!("x'{}'", id.simple()),
		leptoskit_db::Dialect::Postgres => format!("'{id}'"),
	}
}

/// The `plan_grants` migration keeps every plan as it was: an organisation
/// on a plan no running subscription explains keeps it as a grant with no
/// end, and a running subscription pays for the plan its organisation is
/// on. `db` is empty; `migrations` are the dialect's.
pub async fn the_migration_keeps_every_plan(
	db: &leptoskit_db::Db,
	migrations: &[leptoskit_db::Migration],
) {
	let index = migrations
		.iter()
		.position(|migration| migration.name.ends_with("_plan_grants"))
		.expect("the plan_grants migration");
	db.migrate(&migrations[..index])
		.await
		.expect("the migrations before it apply");
	let system = db.system("migration test");
	let mut organizations = Vec::new();

	for (slug, plan) in [
		("agreed", "scale"),
		("paying", "pro"),
		("starting", "hobby"),
		("lapsed", "pro"),
	] {
		let organization = leptoskit_cloud::tables::NewOrganization {
			slug: slug.to_owned(),
			name: slug.to_owned(),
			plan: plan.to_owned(),
			personal_owner: None,
			created_by: leptoskit_db::Id::new(),
		}
		.insert(&system)
		.await
		.expect("an organisation");
		organizations.push(organization);
	}

	let now = match db.dialect() {
		leptoskit_db::Dialect::Sqlite => "'2026-12-01T00:00:00.000Z'",
		leptoskit_db::Dialect::Postgres => "now()",
	};

	for (organization, status) in [
		(&organizations[1], "active"),
		(&organizations[3], "canceled"),
	] {
		system
			.run_script(&format!(
				"INSERT INTO \"billing_accounts\" (\"id\", \"organization_id\", \"status\", \
				 \"created_at\", \"updated_at\") VALUES ({}, {}, '{status}', {now}, {now})",
				id_literal(db, uuid::Uuid::now_v7()),
				id_literal(db, organization.id.uuid()),
			))
			.await
			.expect("a billing account");
	}

	db.migrate(migrations).await.expect("plan_grants applies");
	let mut kept: Vec<(String, String, bool)> = Vec::new();

	for grant in PlanGrant::query().all(&system).await.expect("grants") {
		let organization = organizations
			.iter()
			.find(|organization| organization.id == grant.organization_id)
			.expect("an organisation's grant");
		assert_eq!(
			(grant.expires_at, grant.trial, grant.note.as_str()),
			(None, false, "kept from before plan grants")
		);
		kept.push((
			organization.slug.clone(),
			grant.plan,
			grant.granted_by.is_none(),
		));
	}

	kept.sort();
	assert_eq!(
		kept,
		[
			("agreed".to_owned(), "scale".to_owned(), true),
			("lapsed".to_owned(), "pro".to_owned(), true),
		]
	);
	let paying = organizations[1].id;
	let account = leptoskit_cloud::tables::BillingAccount::query()
		.filter(|row| row.organization_id.eq(paying))
		.one(&system)
		.await
		.expect("the paying account");
	assert_eq!(account.subscribed_plan.as_deref(), Some("pro"));
}
