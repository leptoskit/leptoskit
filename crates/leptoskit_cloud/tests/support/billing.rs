//! Usage, the spend cap, and plans' limits, written once and run on SQLite
//! (`deployments.rs`) and Postgres (`postgres.rs`). Every price here is
//! made up for the tests; the crate holds none.

use leptoskit_cloud::pricing::Catalogue;
use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::Job;
use leptoskit_cloud::tables::StatusReport;
use leptoskit_cloud::tables::UsageTotal;
use serde_json::Value;
use serde_json::json;

use super::App;
use super::As;
use super::shipping::Shop;
use super::shipping::applied;
use super::shipping::built;

/// A catalogue for the tests: ten minor units a build minute, one for a
/// hundred seconds of the smallest size. Hobby is free, with two build
/// minutes, one project, no custom domains, and two organisations a person. Pro
/// includes twenty minor units of usage and caps what comes after at fifty.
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
				}
			],
			"meters": {
				"build_minutes_linux": { "minor": 10 },
				"compute_seconds_xs": { "minor": 1, "per": 100 }
			}
		}"#,
	)
	.expect("a catalogue")
}

/// [`catalogue`] with a second plan sold for money: `team` costs more,
/// includes the same twenty, and caps what comes after at five hundred.
pub fn catalogue_with_team() -> Catalogue {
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
				}
			],
			"meters": {
				"build_minutes_linux": { "minor": 10 },
				"compute_seconds_xs": { "minor": 1, "per": 100 }
			}
		}"#,
	)
	.expect("a catalogue")
}

/// An estimate prices a whole `[cloud]` table before anything is
/// deployed: on the organisation's plan or another, for members only.
pub async fn an_estimate_prices_a_table(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let estimate = |config: Value, plan: Value, caller| {
		app.call(
			"estimate",
			json!({ "organization": org, "config": config, "plan": plan }),
			caller,
		)
	};

	// An empty table is production alone, with the defaults.
	let free = estimate(json!({}), Value::Null, As::Session(&ana)).await;
	let free = free.expect(200).json();
	assert_eq!(
		(&free["plan"], &free["plan_price"], &free["currency"]),
		(&json!("hobby"), &json!(0), &json!("usd"))
	);
	let lines = free["lines"].as_array().expect("lines");
	assert!(
		lines
			.iter()
			.any(|line| line["meter"] == "build_minutes_linux"),
		"{free}"
	);
	assert!(
		free["assumptions"]
			.as_array()
			.is_some_and(|said| !said.is_empty()),
		"{free}"
	);
	// The same table on a plan that is paid for: the plan's price, and
	// usage beyond what it includes.
	let paid = estimate(json!({}), json!("pro"), As::Session(&ana)).await;
	let paid = paid.expect(200).json();

	assert_eq!(
		(&paid["plan"], &paid["plan_price"]),
		(&json!("pro"), &json!(2000))
	);
	let number = |value: &Value| value.as_u64().expect("a number");
	assert_eq!(
		number(&paid["total"]),
		2000 + number(&paid["usage"]).saturating_sub(number(&paid["included"]))
	);
	// More environments cost more.
	let two = json!({ "cloud": { "environments": { "staging": {} } } });
	let both = estimate(two, json!("pro"), As::Session(&ana)).await;
	let both = both.expect(200).json();
	assert!(number(&both["usage"]) > number(&paid["usage"]), "{both}");

	estimate(json!({}), json!("enterprise"), As::Session(&ana))
		.await
		.refused(404, "plan_not_found");
	let wrong = json!({ "cloud": { "environments": { "Not A Slug": {} } } });
	let refused = estimate(wrong, Value::Null, As::Session(&ana)).await;
	assert_eq!(refused.status, 400, "{}", refused.text);
	// A deploy token may ask; a stranger learns nothing of the organisation.
	let (token, _) = app.token(As::Session(&ana), &org, &["deploy"], None).await;
	estimate(json!({}), Value::Null, As::Bearer(&token))
		.await
		.expect(200);
	let mallory = app.sign_in("mallory@example.com").await;
	estimate(json!({}), Value::Null, As::Session(&mallory))
		.await
		.refused(404, "organization_not_found");

	estimate(json!({}), Value::Null, As::Nobody)
		.await
		.expect(401);
}

/// What `shop`'s organisation used this month and what it costs, as its
/// owner asks for it.
pub async fn usage(shop: &Shop<'_>) -> Value {
	shop.app
		.call("usage", json!({ "organization": shop.org }), shop.as_ana())
		.await
		.expect(200)
		.json()
}

/// The revision `production` carries now: every write to the environment
/// bumps it.
async fn environment_revision(shop: &Shop<'_>) -> i64 {
	shop.app
		.call(
			"environments",
			json!({ "organization": shop.org, "project": "notes" }),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json()[0]["revision"]
		.as_i64()
		.expect("a revision")
}

/// Puts `shop`'s organisation on `plan` as a running subscription to it
/// would, without a provider: its billing account pays for `plan`, and the
/// organisation is on what that decides. The plan column alone is not
/// enough, since what is in force is worked out from grants and
/// subscriptions.
pub async fn put_on(shop: &Shop<'_>, plan: &str) {
	use leptoskit_cloud::billing::SubscriptionStatus;
	use leptoskit_cloud::tables::BillingAccount;
	use leptoskit_cloud::tables::NewBillingAccount;

	let system = shop.app.system();
	let id = super::org(&system, &shop.org).await.id;
	let active = Some(SubscriptionStatus::Active.code().to_owned());

	match BillingAccount::query()
		.filter(|account| account.organization_id.eq(id))
		.first(&system)
		.await
		.expect("the billing account")
	{
		Some(mut account) => {
			account.status = active;
			account.subscribed_plan = Some(plan.to_owned());
			account.save(&system).await.expect("pay for the plan");
		}
		None => {
			NewBillingAccount {
				organization_id: id,
				spend_cap: None,
				customer: None,
				subscription: None,
				status: active,
				period_end: None,
				cancel_at_period_end: None,
				provider: None,
				solana: None,
				subscribed_plan: Some(plan.to_owned()),
				reconcile_held: false,
				pending_export_periods: None,
			}
			.insert(&system)
			.await
			.expect("pay for the plan");
		}
	}

	super::set_plan(&system, id, plan).await;
}

/// Deploys `bytes` and has a build worker hold the build for `seconds`
/// before finishing it; the release is applied.
pub async fn ship_after(shop: &Shop<'_>, bytes: &[u8], seconds: i64) {
	let digest = shop.upload(bytes).await;
	shop.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await
		.expect(200);
	let job = shop.build.take().await;
	Job::update()
		.filter(|job| job.claimed_at.is_not_null())
		.set(
			|job| job.claimed_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::seconds(seconds)),
		)
		.run(&shop.app.system())
		.await
		.expect("age the claim");
	shop.build
		.finish(&job, built(&job, bytes, &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	shop.cluster.finish(&release, applied()).await.expect(200);
}

fn quantity(report: &Value, meter: &str) -> u64 {
	report["quantities"]
		.as_array()
		.expect("quantities")
		.iter()
		.find(|line| line["meter"] == meter)
		.map_or(0, |line| line["quantity"].as_u64().expect("a quantity"))
}

/// Has the cluster's worker report `replicas` ready replicas of the app,
/// `seconds` after its usage was last counted. The report names the app
/// twice, which counts it no more than the release may run.
async fn report(shop: &Shop<'_>, environment: &str, replicas: u32, seconds: i64) {
	StatusReport::update()
		.filter(|row| row.id.is_not_null())
		.set(
			|row| row.metered_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::seconds(seconds)),
		)
		.run(&shop.app.system())
		.await
		.expect("age the report");
	let observed = json!({
		"environment": {
			"organization": { "slug": shop.org, "id": uuid::Uuid::now_v7() },
			"project": { "slug": "notes", "id": uuid::Uuid::now_v7() },
			"environment": { "slug": "production", "id": environment },
		},
		"processes": [
			{
				"name": "app",
				"ready_replicas": replicas,
				"desired_replicas": replicas,
				"image": "registry.example.test/app@sha256:aa",
				"state": "Ready",
			},
			{
				"name": "app",
				"ready_replicas": replicas,
				"desired_replicas": replicas,
				"image": "registry.example.test/app@sha256:aa",
				"state": "Ready",
			},
			{
				"name": "not-in-the-release",
				"ready_replicas": 50,
				"desired_replicas": 50,
				"image": "registry.example.test/app@sha256:aa",
				"state": "Ready",
			},
		],
	});
	shop.cluster
		.call(
			"report_status",
			json!({ "environment": environment, "observed": observed, "logs": [] }),
		)
		.await
		.expect(200);
}

/// Build minutes and compute seconds are counted as they happen, priced
/// on the organisation's plan, and stop new deployments at the spend cap,
/// which a free plan keeps at zero and a paid plan's owners can move.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn usage_is_counted_priced_and_capped(app: &App) {
	let shop = Shop::open(app).await;
	let plans = app.call("plans", json!({}), shop.as_ana()).await;
	let plans = plans.expect(200).json();
	assert_eq!(plans["currency"], "usd");
	assert_eq!(plans["plans"][0]["id"], "hobby");
	// A free plan's cap is zero, whatever the catalogue says.
	assert_eq!(plans["plans"][0]["spend_cap"], 0);
	assert_eq!(plans["plans"][0]["limits"]["projects"], 1);
	assert_eq!(plans["plans"][1]["spend_cap"], 50);

	assert_eq!(
		plans["prices"][0],
		json!({ "meter": "compute_seconds_xs", "minor": 1, "per": 100 })
	);

	let empty = usage(&shop).await;
	assert_eq!(empty["plan"], "hobby");
	assert_eq!(empty["quantities"], json!([]));
	assert_eq!(empty["cost"]["kind"], "bill");
	assert_eq!(empty["cost"]["total"], 0);
	assert_eq!(empty["cost"]["cap_reached"], false);

	// Two builds: under a minute counts as one, and 61 seconds as two.
	ship_after(&shop, b"first", 5).await;
	let after_one = usage(&shop).await;
	assert_eq!(quantity(&after_one, "build_minutes_linux"), 1);
	assert_eq!(after_one["projects"][0]["slug"], "notes");
	assert_eq!(
		after_one["projects"][0]["quantities"],
		json!([{ "meter": "build_minutes_linux", "quantity": 1 }])
	);
	ship_after(&shop, b"second", 61).await;
	let after_two = usage(&shop).await;
	assert_eq!(quantity(&after_two, "build_minutes_linux"), 3);

	// Hobby includes two minutes; the third costs ten, past a cap of zero.
	let cost = &after_two["cost"];
	assert_eq!(cost["lines"][0]["allowance"], 2);
	assert_eq!(cost["lines"][0]["billable"], 1);
	assert_eq!(
		(&cost["usage"], &cost["over"], &cost["spend_cap"]),
		(&json!(10), &json!(10), &json!(0))
	);
	assert_eq!(cost["cap_reached"], true);
	let digest = shop.upload(b"third").await;
	let refused = shop
		.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await;
	refused.refused(403, "spend_cap_reached");

	// Nothing was made, and nothing that runs was touched.
	assert_eq!(
		shop.state("production", 2).await,
		json!({ "state": "live" })
	);
	shop.on("deployment", "production", 3).await.expect(404);
	// Nothing pays for more on a free plan.
	let cap = |cap: Value, caller| {
		app.call(
			"set_spend_cap",
			json!({ "organization": shop.org, "cap": cap }),
			caller,
		)
	};
	cap(json!(100), shop.as_ana())
		.await
		.refused(403, "payment_required");

	// On a paid plan the same usage is inside what the plan includes.
	put_on(&shop, "pro").await;
	let on_pro = usage(&shop).await;
	assert_eq!(on_pro["plan"], "pro");
	let cost = &on_pro["cost"];
	assert_eq!(
		(
			&cost["usage"],
			&cost["included"],
			&cost["over"],
			&cost["total"]
		),
		(&json!(30), &json!(20), &json!(10), &json!(2010))
	);
	assert_eq!(
		(
			&cost["spend_cap"],
			&cost["own_spend_cap"],
			&cost["cap_reached"]
		),
		(&json!(50), &json!(false), &json!(false))
	);
	ship_after(&shop, b"third", 1).await;

	// Compute: nothing for a first report, then ready replicas times the
	// seconds since the last one, for processes the release has.
	let environment = app
		.call(
			"environments",
			json!({ "organization": shop.org, "project": "notes" }),
			shop.as_ana(),
		)
		.await
		.json()[0]["id"]
		.as_str()
		.expect("an id")
		.to_owned();
	report(&shop, &environment, 1, 0).await;
	assert_eq!(quantity(&usage(&shop).await, "compute_seconds_xs"), 0);
	report(&shop, &environment, 1, 100).await;
	let counted = quantity(&usage(&shop).await, "compute_seconds_xs");
	assert!((100..=105).contains(&counted), "{counted}");
	// A worker that was away for a day is counted for five minutes, and
	// never for more replicas than the release may run.
	report(&shop, &environment, 40, 24 * 60 * 60).await;
	let capped = quantity(&usage(&shop).await, "compute_seconds_xs");

	assert_eq!(capped, counted + 300);

	// Four builds and a few minutes of compute: 40 + 4, 24 past what Pro
	// includes. The plan's cap of 50 isn't reached; one of 20 is.
	let before = usage(&shop).await;
	assert_eq!(before["cost"]["over"], 24, "{before}");
	let dev = app
		.join(shop.as_ana(), &shop.org, "dev@example.com", "developer")
		.await;
	let billing = app
		.join(shop.as_ana(), &shop.org, "books@example.com", "billing")
		.await;
	cap(json!(20), As::Session(&dev))
		.await
		.refused(403, "insufficient_role");
	app.call(
		"usage",
		json!({ "organization": shop.org }),
		As::Session(&dev),
	)
	.await
	.refused(403, "insufficient_role");
	// Nobody raises their own cap past the plan's: nothing invoices it.
	cap(json!(51), As::Session(&billing))
		.await
		.refused(403, "cap_above_plan");
	let set = cap(json!(20), As::Session(&billing)).await;

	assert_eq!(set.expect(200).json(), json!({ "cap": 20, "own": true }));
	let capped = usage(&shop).await;
	assert_eq!(capped["cost"]["own_spend_cap"], true);
	assert_eq!(capped["cost"]["cap_reached"], true);
	let digest = shop.upload(b"fourth").await;
	let refused = shop
		.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await;
	refused.refused(403, "spend_cap_reached");
	// It names where the cap is raised, in words a person can follow.
	assert!(
		refused.text.contains("the console's Billing"),
		"{}",
		refused.text
	);

	// The cap itself is for those who may see the bill.
	assert!(!refused.text.contains("minor units"), "{}", refused.text);
	// Back to the plan's own cap, and it deploys.
	let unset = cap(Value::Null, shop.as_ana()).await;
	assert_eq!(unset.expect(200).json(), json!({ "cap": 50, "own": false }));
	shop.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await
		.expect(200);
	let audited = AuditEvent::query()
		.filter(|event| event.action.eq("billing.set_spend_cap"))
		.all(&app.system())
		.await
		.expect("audit");
	assert_eq!(audited.len(), 2);

	// Another month is another count; a month is written one way.
	let past = app
		.call(
			"usage",
			json!({ "organization": shop.org, "period": "2020-01" }),
			shop.as_ana(),
		)
		.await;
	assert_eq!(past.expect(200).json()["quantities"], json!([]));
	app.call(
		"usage",
		json!({ "organization": shop.org, "period": "last month" }),
		shop.as_ana(),
	)
	.await
	.refused(400, "invalid_period");
	// Nobody outside sees any of it.
	let stranger = app.sign_in("mallory@example.com").await;
	let answer = app
		.call(
			"usage",
			json!({ "organization": shop.org }),
			As::Session(&stranger),
		)
		.await;
	assert_eq!(answer.status, 404, "{}", answer.text);
	// One row per project, month and meter, however many times it grew.
	let rows = UsageTotal::query().all(&app.system()).await.expect("usage");
	assert_eq!(rows.len(), 2, "{}", rows.len());
}

/// A spend cap raised past the plan's own while metered billing was on
/// holds while it stays on, and stops once it is off: over the same
/// database, a control plane whose provider has no meter events enforces
/// the plan's own ceiling again, whatever a stored cap says. Nothing
/// migrates and nobody calls `set_spend_cap` in between.
pub async fn a_cap_raised_while_metered_billing_was_on_stops_when_metering_is_off(
	app: &App,
	till: &super::subscriptions::Till,
) {
	let shop = Shop::open(app).await;
	put_on(&shop, "pro").await;

	// With metered billing on, the organisation raises its own cap past
	// the plan's, and it holds.
	let raised = app
		.call(
			"set_spend_cap",
			json!({ "organization": shop.org, "cap": 5000 }),
			shop.as_ana(),
		)
		.await;
	assert_eq!(
		raised.expect(200).json(),
		json!({ "cap": 5000, "own": true })
	);
	// Ten build minutes: 100 minor units, 80 past what Pro includes, well
	// inside the raised cap, deployed without refusal.
	ship_after(&shop, b"metered", 600).await;
	let metered = usage(&shop).await;
	assert_eq!(
		(
			&metered["cost"]["spend_cap"],
			&metered["cost"]["own_spend_cap"],
			&metered["cost"]["cap_reached"]
		),
		(&json!(5000), &json!(true), &json!(false)),
		"{metered}"
	);

	// Metered billing is off: a second control plane over the same
	// database, with no meter events for the provider. The cap of 5000
	// stays stored, but it has no effect.
	let restarted =
		super::app_with(app.db.clone(), super::subscriptions::taking_payment(till)).await;
	let ana = restarted.sign_in("ana@example.com").await;
	// Still nobody raises their own cap past the plan's.
	restarted
		.call(
			"set_spend_cap",
			json!({ "organization": shop.org, "cap": 51 }),
			As::Session(&ana),
		)
		.await
		.refused(403, "cap_above_plan");
	// The same usage now sits at the plan's own ceiling.
	let after = restarted
		.call(
			"usage",
			json!({ "organization": shop.org }),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(
		(
			&after["cost"]["spend_cap"],
			&after["cost"]["own_spend_cap"],
			&after["cost"]["cap_reached"]
		),
		(&json!(50), &json!(false), &json!(true)),
		"{after}"
	);
	// And nothing new deploys past it.
	let digest = super::shipping::upload(
		&restarted,
		As::Session(&ana),
		&shop.org,
		"notes",
		b"past the plan",
	)
	.await;
	restarted
		.call(
			"deploy",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
				"source": { "kind": "upload", "archive": digest },
				"config": { "app": { "database": "sqlite" } },
				"host": "ana-laptop",
			}),
			As::Session(&ana),
		)
		.await
		.refused(403, "spend_cap_reached");
}

/// A plan's limits are counted when something is made: projects, and
/// custom domains over every environment.
pub async fn a_plans_limits_are_counted(app: &App) {
	let shop = Shop::open(app).await;
	let create = |slug: &str| {
		app.call(
			"create_project",
			json!({ "organization": shop.org, "slug": slug, "name": slug }),
			shop.as_ana(),
		)
	};
	let attach = |project: &str, hostname: &str| {
		app.call(
			"attach_domain",
			json!({
				"organization": shop.org,
				"project": project,
				"environment": "production",
				"hostname": hostname,
			}),
			shop.as_ana(),
		)
	};
	// Hobby: one person makes two organisations on it, their own included.
	let found = |slug: &str| {
		app.call(
			"create_organization",
			json!({ "slug": slug, "name": slug }),
			shop.as_ana(),
		)
	};
	found("ana-and-co").await.expect(200);
	found("ana-and-more").await.refused(403, "quota_exceeded");
	// Hobby: the one project `Shop` made, and no custom domain.
	create("second").await.refused(403, "quota_exceeded");
	let refused = attach("notes", "www.notes.example").await;

	refused.refused(403, "quota_exceeded");
	assert!(refused.text.contains("aren't part of"), "{}", refused.text);

	// Pro: any number of projects, and two domains between them.
	put_on(&shop, "pro").await;
	create("second").await.expect(200);
	attach("notes", "www.notes.example").await.expect(200);
	// Attaching one again is the same domain, not another.
	attach("notes", "www.notes.example").await.expect(200);
	attach("second", "www.second.example").await.expect(200);
	attach("second", "api.second.example")
		.await
		.refused(403, "quota_exceeded");
}

/// A build attempt whose worker went quiet is counted up to the end of the
/// lease it held: a build that never ends isn't free.
pub async fn a_build_whose_lease_ran_out_is_counted(app: &App) {
	let shop = Shop::open(app).await;
	let digest = shop.upload(b"never ends").await;
	shop.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await
		.expect(200);
	let job = shop.build.take().await;
	Job::update()
		.filter(|job| job.claimed_at.is_not_null())
		.set(
			|job| job.claimed_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::seconds(9 * 60 + 30)),
		)
		.run(&shop.app.system())
		.await
		.expect("age the claim");
	assert_eq!(quantity(&usage(&shop).await, "build_minutes_linux"), 0);
	shop.lapse_leases().await;
	shop.sweep().await;

	// Nine and a half minutes, less the second the lease ended before now.
	assert_eq!(quantity(&usage(&shop).await, "build_minutes_linux"), 10);
	// Its late answer isn't counted again, and neither is another sweep.
	shop.build
		.finish(&job, built(&job, b"never ends", &[]))
		.await
		.refused(404, "job_not_held");
	shop.sweep().await;
	assert_eq!(quantity(&usage(&shop).await, "build_minutes_linux"), 10);
	// Ten minutes on a plan that includes two: the cap is reached.
	assert_eq!(usage(&shop).await["cost"]["cap_reached"], true);
}

async fn cursor_behind(app: &App) -> chrono::TimeDelta {
	let state = leptoskit_cloud::tables::OrgMeteringState::query()
		.filter(|row| row.id.is_not_null())
		.first(&app.system())
		.await
		.expect("the meter state")
		.expect("a meter state row");
	leptoskit_db::now()
		- state
			.object_storage_metered_at
			.expect("object storage cursor set")
}

async fn age_object_storage_cursor(app: &App, age: chrono::TimeDelta) {
	leptoskit_cloud::tables::OrgMeteringState::update()
		.filter(|row| row.id.is_not_null())
		.set(
			|row| row.object_storage_metered_at,
			Some(leptoskit_db::now() - age),
		)
		.run(&app.system())
		.await
		.expect("age the cursor");
}

async fn upload_sized_archive(shop: &Shop<'_>, payload: &[u8], size: i64) -> String {
	let digest = shop.upload(payload).await;
	leptoskit_cloud::tables::SourceArchive::update()
		.filter(|row| row.digest.eq(digest.clone()))
		.set(|row| row.size, size)
		.run(&shop.app.system())
		.await
		.expect("grow archive size");
	digest
}

async fn expire_archive(app: &App, digest: String) {
	leptoskit_cloud::tables::SourceArchive::update()
		.filter(|row| row.digest.eq(digest))
		.set(
			|row| row.expires_at,
			leptoskit_db::now() - chrono::TimeDelta::seconds(1),
		)
		.run(&app.system())
		.await
		.expect("expire the archive");
}

/// Sweeps that see no stored bytes still advance the organisation's
/// object-storage cursor, so bytes that reappear are billed only from the
/// moment they reappeared, not across the whole zero-byte gap.
pub async fn a_zero_byte_sweep_keeps_the_meter_moving(app: &App) {
	let shop = Shop::open(app).await;
	put_on(&shop, "pro").await;

	// Store 10 MB and sweep: the first pass sets the baseline cursor and
	// bills nothing.
	let digest = upload_sized_archive(&shop, b"reappearing-object-storage", 10_000_000).await;
	shop.sweep().await;
	assert_eq!(quantity(&usage(&shop).await, "object_storage_mb_months"), 0);

	// The archive expires, the sweeper deletes it, and nothing is stored
	// again for a long while.
	expire_archive(app, digest).await;
	let swept = shop.sweep().await;
	assert_eq!(swept.archives, 1);

	// Age the cursor as though the zero bytes had lasted ninety days, then
	// sweep again: the pass must advance the cursor, not freeze it.
	age_object_storage_cursor(app, chrono::TimeDelta::days(90)).await;
	shop.sweep().await;
	let behind = cursor_behind(app).await;
	assert!(
		behind < chrono::TimeDelta::seconds(60),
		"the zero-byte sweep left the cursor {behind:?} behind"
	);

	// The organisation stores bytes again: the next sweep bills only since
	// the last one, not since the last non-zero one.
	let digest = upload_sized_archive(&shop, b"returned-object-storage", 10_000_000).await;
	shop.sweep().await;
	assert_eq!(quantity(&usage(&shop).await, "object_storage_mb_months"), 0);

	// A sweep that comes sooner than the storage tick leaves the cursor
	// alone: the advance writes as rarely as the billed path does.
	expire_archive(app, digest).await;
	shop.sweep().await;
	age_object_storage_cursor(app, chrono::TimeDelta::seconds(30)).await;
	shop.sweep().await;
	let behind = cursor_behind(app).await;
	assert!(
		behind >= chrono::TimeDelta::seconds(20),
		"a sweep sooner than the tick moved the cursor to {behind:?} behind"
	);
}

/// A catalogue pricing every resource newly metered in status reports and
/// sweeps (database storage, egress, dedicated DB hours, object storage, and
/// custom hostnames).
pub fn full_catalogue() -> Catalogue {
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
					"id": "pro", "name": "Pro", "monthly": 2900, "included_usage": 1000,
					"limits": { "custom_domains": 5 },
					"spend_cap": 5000
				}
			],
			"meters": {
				"build_minutes_linux": { "minor": 10 },
				"compute_seconds_xs": { "minor": 1, "per": 100 },
				"database_hours_s": { "minor": 5 },
				"database_storage_mb_months": { "minor": 1, "per": 10 },
				"object_storage_mb_months": { "minor": 1, "per": 20 },
				"egress_mb": { "minor": 1, "per": 50 },
				"custom_hostname_months": { "minor": 50 }
			}
		}"#,
	)
	.expect("a full catalogue")
}

/// Database storage, egress bytes, dedicated Postgres hours, object storage,
/// and verified custom hostnames are all metered accurately with sub-unit
/// carries and idempotent sweeps.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn all_resources_are_metered_across_reports_and_sweeps(app: &App) {
	use leptoskit_cloud::pricing::SECONDS_PER_MONTH;
	use leptoskit_cloud::tables::Domain;
	use leptoskit_cloud::tables::OrgMeteringState;
	use leptoskit_cloud::tables::SourceArchive;

	let shop = Shop::open(app).await;
	put_on(&shop, "pro").await;

	// Enable dedicated Postgres support on the test cluster.
	app.call(
		"set_cluster_facts",
		json!({
			"name": "eu-one",
			"facts": {
				"runtime_class": "gvisor",
				"wakes_sleeping": true,
				"postgres": {
					"namespace": "leptoskit-postgres",
					"host": "db.internal",
					"port": 5432,
					"tls": true,
					"dedicated_supported": true,
					"dedicated_storage_class": "hcloud-volumes",
				},
			},
		}),
		shop.as_ops(),
	)
	.await
	.expect(200);

	// Ship a deployment using dedicated Postgres size "s".
	let digest = shop.upload(b"dedicated-metered-app").await;
	app.call(
		"deploy",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": "production",
			"source": { "kind": "upload", "archive": digest },
			"config": {
				"app": { "database": "postgres" },
				"cloud": { "database": { "size": "s" } },
			},
			"host": "ana-laptop",
		}),
		shop.as_ana(),
	)
	.await
	.expect(200);
	let job = shop.build.take().await;
	shop.build
		.finish(&job, built(&job, b"dedicated-metered-app", &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	shop.cluster.finish(&release, applied()).await.expect(200);

	let environment = app
		.call(
			"environments",
			json!({ "organization": shop.org, "project": "notes" }),
			shop.as_ana(),
		)
		.await
		.json()[0]["id"]
		.as_str()
		.expect("an id")
		.to_owned();

	// Attach two custom domains; mark the first verified.
	for host in ["www.notes.example", "api.notes.example"] {
		app.call(
			"attach_domain",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
				"hostname": host,
			}),
			shop.as_ana(),
		)
		.await
		.expect(200);
	}

	Domain::update()
		.filter(|row| row.hostname.eq("www.notes.example"))
		.set(|row| row.verified_at, Some(leptoskit_db::now()))
		.set(|row| row.claim, Some("www.notes.example".to_owned()))
		.run(&app.system())
		.await
		.expect("verify first domain");

	// First sweep establishes the object-storage baseline timestamp and records
	// the verified custom-hostname high-water mark (1).
	shop.sweep().await;
	assert_eq!(quantity(&usage(&shop).await, "custom_hostname_months"), 1);
	assert_eq!(quantity(&usage(&shop).await, "object_storage_mb_months"), 0);
	// Repeating the sweep immediately is idempotent.
	shop.sweep().await;
	assert_eq!(quantity(&usage(&shop).await, "custom_hostname_months"), 1);

	// Verifying the second domain raises the high-water mark to 2.
	Domain::update()
		.filter(|row| row.hostname.eq("api.notes.example"))
		.set(|row| row.verified_at, Some(leptoskit_db::now()))
		.set(|row| row.claim, Some("api.notes.example".to_owned()))
		.run(&app.system())
		.await
		.expect("verify second domain");
	shop.sweep().await;
	assert_eq!(quantity(&usage(&shop).await, "custom_hostname_months"), 2);

	// Grow the stored archive size to 10 MB and age OrgMeteringState by 1 month
	// to verify object storage proration + minimum tick throttle.
	SourceArchive::update()
		.filter(|row| row.id.is_not_null())
		.set(|row| row.size, 10_000_000_i64)
		.run(&app.system())
		.await
		.expect("grow archive size");
	OrgMeteringState::update()
		.filter(|row| row.id.is_not_null())
		.set(
			|row| row.object_storage_metered_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::seconds(SECONDS_PER_MONTH.cast_signed())),
		)
		.run(&app.system())
		.await
		.expect("age meter state");
	shop.sweep().await;
	let storage_mb_months = quantity(&usage(&shop).await, "object_storage_mb_months");
	assert!(
		storage_mb_months >= 10,
		"expected >= 10 MB-months, got {storage_mb_months}"
	);
	// Immediate second sweep is throttled (< 60s) and does not double count.
	shop.sweep().await;
	assert_eq!(
		quantity(&usage(&shop).await, "object_storage_mb_months"),
		storage_mb_months
	);

	// Report 1 (baseline): egress is metered immediately with sub-MB carry,
	// while time-based meters establish the baseline timestamp.
	let make_observed = |db_bytes: u64, egress_bytes: u64| {
		json!({
			"environment": {
				"organization": { "slug": shop.org, "id": uuid::Uuid::now_v7() },
				"project": { "slug": "notes", "id": uuid::Uuid::now_v7() },
				"environment": { "slug": "production", "id": environment },
			},
			"processes": [{
				"name": "app",
				"ready_replicas": 1,
				"desired_replicas": 1,
				"image": "registry.example.test/app@sha256:aa",
				"state": "Ready",
			}],
			"database_bytes": db_bytes,
			"egress_bytes": egress_bytes,
		})
	};
	shop.cluster
		.call(
			"report_status",
			json!({
				"environment": environment,
				"observed": make_observed(100_000_000_000, 2_500_000),
				"logs": [],
			}),
		)
		.await
		.expect(200);
	let after_r1 = usage(&shop).await;
	assert_eq!(quantity(&after_r1, "egress_mb"), 2);
	assert_eq!(quantity(&after_r1, "database_storage_mb_months"), 0);
	assert_eq!(quantity(&after_r1, "database_hours_s"), 0);

	// Age StatusReport by 300s (MAX_SAMPLE) and pre-seed db_hours_carry to
	// 3400s so 3400 + 300 = 3700s -> 1 whole hour + 100s carry.
	StatusReport::update()
		.filter(|row| row.id.is_not_null())
		.set(
			|row| row.metered_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::seconds(300)),
		)
		.set(|row| row.db_hours_carry, Some(3_400))
		.run(&app.system())
		.await
		.expect("age status report and seed carry");

	// Report 2: 1.5 MB + 0.5 MB carry = +2 MB egress (total 4 MB),
	// 100 GB * 300s / 2_628_000s = 11 MB-months of DB storage,
	// and 1 hour of dedicated Postgres size S.
	shop.cluster
		.call(
			"report_status",
			json!({
				"environment": environment,
				"observed": make_observed(100_000_000_000, 1_500_000),
				"logs": [],
			}),
		)
		.await
		.expect(200);
	let after_r2 = usage(&shop).await;
	assert_eq!(quantity(&after_r2, "egress_mb"), 4);
	assert_eq!(quantity(&after_r2, "database_storage_mb_months"), 11);
	assert_eq!(quantity(&after_r2, "database_hours_s"), 1);
	let status_row = StatusReport::query()
		.first(&app.system())
		.await
		.expect("status row")
		.expect("status row present");
	assert_eq!(status_row.egress_carry, None);
	assert_eq!(status_row.db_hours_carry, Some(100));

	assert!(status_row.db_storage_carry.unwrap_or(0) > 0);
}

/// Reaching the monthly spend cap automatically queues a `SuspendEnvironment`
/// (`Sleep`) job during `sweep()` while preserving data and domains; raising
/// the cap or upgrading automatically queues a resume `Release` job.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn spend_cap_automatically_sleeps_and_resumes_environments(app: &App) {
	use leptoskit_cloud::tables::Placement;

	let shop = Shop::open(app).await;

	// Two builds stay within Hobby's 2-minute allowance -> sweep keeps running.
	ship_after(&shop, b"one", 5).await;
	ship_after(&shop, b"two", 5).await;
	shop.sweep().await;
	assert!(
		shop.cluster.claim().await.is_none(),
		"under cap should not queue suspend"
	);
	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(placement.suspended_reason, None);

	// Third build exceeds Hobby's allowance and spend cap (0).
	ship_after(&shop, b"three", 5).await;
	assert_eq!(usage(&shop).await["cost"]["cap_reached"], true);

	// Sweep enforces the cap by marking the placement suspended and queuing a
	// Sleep SuspendEnvironment job.
	shop.sweep().await;
	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(
		placement.suspended_reason.as_deref(),
		Some("spend_cap_reached")
	);

	let suspend_job = shop.cluster.take().await;
	assert_eq!(suspend_job["input"]["kind"], "suspend_environment");
	assert_eq!(suspend_job["input"]["reason"], "spend_cap_reached");
	assert_eq!(suspend_job["input"]["mode"], "sleep");
	shop.cluster
		.finish(
			&suspend_job,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	// Repeating sweep while still suspended does not queue duplicates.
	shop.sweep().await;
	assert!(shop.cluster.claim().await.is_none());

	// Live deployment is still preserved (only scaled to 0).
	assert_eq!(
		shop.state("production", 3).await,
		json!({ "state": "live" })
	);

	// Moving to Pro brings usage back under cap. The sweep queues a resume,
	// and only its application clears the suspension.
	put_on(&shop, "pro").await;
	assert_eq!(usage(&shop).await["cost"]["cap_reached"], false);
	shop.sweep().await;

	let resume_job = shop.cluster.take().await;
	assert_eq!(resume_job["input"]["kind"], "release");
	shop.cluster
		.finish(&resume_job, applied())
		.await
		.expect(200);

	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(placement.suspended_reason, None);
	assert_eq!(
		shop.state("production", 3).await,
		json!({ "state": "live" })
	);

	// Lowering Pro's own spend cap below current overage (10) sleeps again, and
	// restoring the plan cap auto-resumes again.
	app.call(
		"set_spend_cap",
		json!({ "organization": shop.org, "cap": 5 }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	shop.sweep().await;
	let suspend_again = shop.cluster.take().await;
	assert_eq!(suspend_again["input"]["kind"], "suspend_environment");
	shop.cluster
		.finish(
			&suspend_again,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	app.call(
		"set_spend_cap",
		json!({ "organization": shop.org, "cap": Value::Null }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	shop.sweep().await;
	let resume_again = shop.cluster.take().await;
	assert_eq!(resume_again["input"]["kind"], "release");
	shop.cluster
		.finish(&resume_again, applied())
		.await
		.expect(200);

	// Audit trail recorded both suspend and resume system events.
	let suspends = AuditEvent::query()
		.filter(|row| row.action.eq("environment.suspend"))
		.all(&app.system())
		.await
		.expect("suspend audits");
	let resumes = AuditEvent::query()
		.filter(|row| row.action.eq("environment.resume"))
		.all(&app.system())
		.await
		.expect("resume audits");
	assert_eq!(suspends.len(), 2);
	assert_eq!(resumes.len(), 2);
}

/// Only a known failure permits a retry, and each attempt needs fresh
/// permission from billing. Persistent failures must not flood the queue.
#[expect(
	clippy::cognitive_complexity,
	reason = "one end-to-end scenario following a suspended deployment through successive sweeps"
)]
pub async fn a_failed_resume_retries_only_when_eligible(app: &App) {
	use leptoskit_cloud::tables::Placement;

	let shop = Shop::open(app).await;
	ship_after(&shop, b"over the allowance", 121).await;
	assert_eq!(shop.sweep().await.suspended, 1);
	let sleep = shop.cluster.take().await;
	assert_eq!(sleep["input"]["reason"], "spend_cap_reached");
	shop.cluster
		.finish(
			&sleep,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	put_on(&shop, "pro").await;
	assert_eq!(shop.sweep().await.resumed, 1);
	assert_eq!(shop.sweep().await.resumed, 0, "already queued");
	let first = shop.cluster.take().await;
	assert_eq!(first["input"]["migration"]["kind"], "none");
	assert_eq!(shop.sweep().await.resumed, 0, "already leased");
	shop.lapse_leases().await;
	let swept = shop.sweep().await;

	assert_eq!(swept.unknown, 1);
	assert_eq!(swept.resumed, 0, "unknown outcome");

	let failed = json!({
		"kind": "release", "result": "not_ready", "process": "app", "reason": "timeout"
	});
	shop.cluster
		.finish(&first, failed.clone())
		.await
		.expect(200);
	assert_eq!(shop.state("production", 1).await["state"], "live");
	let mut placement = Placement::query()
		.one(&app.system())
		.await
		.expect("placement");
	assert_eq!(
		placement.suspended_reason.as_deref(),
		Some("spend_cap_reached")
	);

	put_on(&shop, "hobby").await;
	assert_eq!(shop.sweep().await.resumed, 0, "back over cap");
	assert!(shop.cluster.claim().await.is_none());
	put_on(&shop, "pro").await;
	placement.schema_uncertain = true;
	placement
		.save(&app.system())
		.await
		.expect("uncertain schema");
	assert_eq!(shop.sweep().await.resumed, 0, "unsafe to replay");
	placement.schema_uncertain = false;

	placement.save(&app.system()).await.expect("settle schema");
	assert_eq!(shop.sweep().await.resumed, 1);
	let retry = shop.cluster.take().await;
	assert_ne!(retry["job"], first["job"]);
	assert_eq!(retry["input"], first["input"]);
	shop.cluster.finish(&retry, failed).await.expect(200);
	assert_eq!(shop.sweep().await.resumed, 0, "repeated failure backs off");
	assert!(shop.cluster.claim().await.is_none());

	let old = leptoskit_db::now() - chrono::TimeDelta::hours(1);
	let retry_id: leptoskit_db::Id<Job> =
		serde_json::from_value(retry["job"].clone()).expect("job ID");
	Job::update()
		.filter(|job| job.id.eq(retry_id))
		.set(|job| job.updated_at, old)
		.run(&app.system())
		.await
		.expect("let the retry delay elapse");
	assert_eq!(shop.sweep().await.resumed, 1);
	let resumed = shop.cluster.take().await;
	shop.cluster.finish(&resumed, applied()).await.expect(200);
	let placement = Placement::query()
		.one(&app.system())
		.await
		.expect("placement");

	assert_eq!(placement.suspended_reason, None);
	assert_eq!(shop.state("production", 1).await["state"], "live");
	assert_eq!(shop.sweep().await.resumed, 0);
	assert!(shop.cluster.claim().await.is_none());
}

/// A scale edit cannot wake an environment the spend cap put to sleep: while
/// it is suspended the edit is refused and queues nothing, the suspension
/// keeps its reason, and the sweep's resume — which re-checks the limits —
/// is what wakes it once the cap no longer holds.
#[expect(
	clippy::cognitive_complexity,
	reason = "one end-to-end billing scenario: suspend, refuse, then resume"
)]
pub async fn a_scale_edit_cannot_wake_a_spend_cap_suspended_environment(app: &App) {
	use leptoskit_cloud::tables::Placement;

	let shop = Shop::open(app).await;

	// Two builds stay within Hobby's two build-minute allowance, and
	// production is made always-on at size `m`, so a smaller size remains to
	// edit to once the cap suspends it.
	ship_after(&shop, b"one", 5).await;
	ship_after(&shop, b"two", 5).await;
	app.call(
		"update_environment",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": "production",
			"revision": environment_revision(&shop).await,
			"scale": {
				"app": { "size": "m", "min": 1, "max": 1, "sleep": "never" },
				"services": {},
			},
		}),
		shop.as_ana(),
	)
	.await
	.expect(200);
	let scaling = shop.cluster.take().await;
	assert_eq!(scaling["input"]["kind"], "release");
	shop.cluster.finish(&scaling, applied()).await.expect(200);

	// The third build passes the allowance and the zero cap, and the sweep
	// puts production to sleep.
	ship_after(&shop, b"three", 5).await;
	assert_eq!(usage(&shop).await["cost"]["cap_reached"], true);
	shop.sweep().await;
	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(
		placement.suspended_reason.as_deref(),
		Some("spend_cap_reached")
	);
	let suspend_job = shop.cluster.take().await;
	assert_eq!(suspend_job["input"]["kind"], "suspend_environment");
	shop.cluster
		.finish(
			&suspend_job,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	// A wake is refused while the cap stands, and queues nothing.
	app.call(
		"wake_environment",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": "production",
		}),
		shop.as_ana(),
	)
	.await
	.refused(409, "spend_cap_reached");
	assert!(shop.cluster.claim().await.is_none());

	// Scaling down while suspended is refused outright: nothing is queued,
	// the stored scale keeps the size the environment ran at, and the
	// suspension keeps its reason.
	app.call(
		"update_environment",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": "production",
			"revision": environment_revision(&shop).await,
			"scale": {
				"app": { "size": "s", "min": 1, "max": 1, "sleep": "never" },
				"services": {},
			},
		}),
		shop.as_ana(),
	)
	.await
	.refused(409, "spend_cap_reached");
	assert!(
		shop.cluster.claim().await.is_none(),
		"a suspended environment takes no scale release"
	);
	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(
		placement.suspended_reason.as_deref(),
		Some("spend_cap_reached")
	);
	assert_eq!(
		shop.app
			.call(
				"environments",
				json!({ "organization": shop.org, "project": "notes" }),
				shop.as_ana(),
			)
			.await
			.expect(200)
			.json()[0]["scale"]["app"]["size"],
		"m"
	);

	// Moving to `pro` brings the usage back under its cap, and the sweep's
	// resume — the path that re-checks the limits before queueing — wakes
	// the environment with a resume release, and the suspension is gone.
	put_on(&shop, "pro").await;
	shop.sweep().await;
	let resume = shop.cluster.take().await;
	assert_eq!(resume["input"]["kind"], "release");
	shop.cluster.finish(&resume, applied()).await.expect(200);
	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(placement.suspended_reason, None);
}

/// Sleeping environments idle for `hibernation_after_days` are queued for
/// `SuspendEnvironment` (`Hibernate`), skipped by `cluster_environments`, left
/// untouched by `enforce_limits`, and woken cleanly via `wake_environment`
/// (which refuses billing-suspended or over-cap orgs).
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "end-to-end hibernation, safety checks, and wake scenario"
)]
pub async fn idle_hibernation_hibernates_old_sleeping_environments_and_wakes_cleanly(app: &App) {
	use leptoskit_cloud::tables::Deployment;
	use leptoskit_cloud::tables::Environment;
	use leptoskit_cloud::tables::Placement;

	let shop = Shop::open(app).await;
	// Enable wake-from-zero so sleeping environments plan `sleep: true, min:
	// 0`.
	app.call(
		"set_cluster_facts",
		json!({
			"name": "eu-one",
			"facts": { "runtime_class": "gvisor", "wakes_sleeping": true },
		}),
		shop.as_ops(),
	)
	.await
	.expect(200);

	// Upgrade to Pro so we can test both sleeping and always-on environments.
	put_on(&shop, "pro").await;

	for name in ["staging", "always-on"] {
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

	// Ship all three environments: `production` & `staging` sleep at 0
	// replicas, `always-on` runs with `min = 1, sleep = never`.
	let sleep_env = json!({ "size": "xs", "min": 0, "max": 1, "sleep": "when-idle" });
	let awake_env = json!({ "size": "xs", "min": 1, "max": 1, "sleep": "never" });
	for (env_name, env_cfg) in [
		("production", &sleep_env),
		("staging", &sleep_env),
		("always-on", &awake_env),
	] {
		let digest = shop.upload(format!("app-{env_name}").as_bytes()).await;
		app.call(
			"deploy",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": env_name,
				"source": { "kind": "upload", "archive": digest },
				"config": {
					"cloud": { "environments": { env_name: env_cfg } },
					"app": {},
				},
				"host": "ana-laptop",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200);
		let build = shop.build.take().await;
		shop.build
			.finish(&build, built(&build, b"img", &[]))
			.await
			.expect(200);
		let release = shop.cluster.take().await;
		shop.cluster.finish(&release, applied()).await.expect(200);
	}

	// Backdate all placements and deployments by 20 days (past the 14-day
	// hibernation threshold).
	let old = (leptoskit_db::now() - chrono::TimeDelta::days(20)).to_rfc3339();
	app.system()
		.run_script(&format!(
			"UPDATE \"environment_placements\" SET \"updated_at\" = '{old}';UPDATE \
			 \"deployments\" SET \"updated_at\" = '{old}';"
		))
		.await
		.expect("backdate placements and deployments");

	// Send fresh heartbeats: `production` has 0 replicas (sleeping — should
	// STILL hibernate despite fresh heartbeat!), while `staging` has 1 ready
	// replica (active — MUST NOT hibernate!).
	let listed = shop
		.cluster
		.call("cluster_environments", json!({}))
		.await
		.expect(200)
		.json();
	let by_slug = |slug: &str| {
		listed
			.as_array()
			.expect("array")
			.iter()
			.find(|entry| entry["environment"]["environment"]["slug"] == slug)
			.expect("env listed")["environment"]
			.clone()
	};
	let prod_ref = by_slug("production");
	let staging_ref = by_slug("staging");
	shop.cluster
		.call(
			"report_status_batch",
			json!({
				"items": [
					{
						"environment": prod_ref["environment"]["id"],
						"observed": {
							"environment": prod_ref,
							"processes": [{
								"name": "app",
								"ready_replicas": 0,
								"desired_replicas": 0,
								"image": "registry.example.test/app@sha256:aa",
								"state": "Sleeping",
							}],
						},
					},
					{
						"environment": staging_ref["environment"]["id"],
						"observed": {
							"environment": staging_ref,
							"processes": [{
								"name": "app",
								"ready_replicas": 1,
								"desired_replicas": 1,
								"image": "registry.example.test/app@sha256:bb",
								"state": "Ready",
							}],
						},
					},
				]
			}),
		)
		.await
		.expect(200);

	// Sweep hibernates ONLY `production` (not `staging` which is active, and
	// not `always-on` which has `min = 1, sleep = never`).
	let swept = shop.sweep().await;
	assert_eq!(swept.hibernated, 1, "{swept:?}");

	let suspend_job = shop.cluster.take().await;
	assert_eq!(suspend_job["input"]["kind"], "suspend_environment");
	assert_eq!(suspend_job["input"]["reason"], "idle_hibernation");
	assert_eq!(suspend_job["input"]["mode"], "hibernate");
	assert_eq!(
		suspend_job["input"]["environment"]["environment"]["slug"],
		"production"
	);
	shop.cluster
		.finish(
			&suspend_job,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);
	assert!(
		shop.cluster.claim().await.is_none(),
		"only production should have been hibernated"
	);

	// Verify Placement, live Deployment, and audit event are preserved, while
	// `cluster_environments` skips the hibernated environment.
	let envs = Environment::query()
		.all(&app.system())
		.await
		.expect("environments");
	let prod_env_id = envs
		.iter()
		.find(|row| row.name == "production")
		.expect("production")
		.id;
	let prod_placement = Placement::query()
		.filter(|row| row.environment_id.eq(prod_env_id))
		.one(&app.system())
		.await
		.expect("placement preserved");
	assert_eq!(
		prod_placement.suspended_reason.as_deref(),
		Some("idle_hibernation")
	);
	assert!(
		Deployment::query()
			.filter(|row| row.live_environment.eq(Some(prod_env_id)))
			.first(&app.system())
			.await
			.expect("live query")
			.is_some(),
		"live deployment stays intact during hibernation"
	);

	let listed_after = shop
		.cluster
		.call("cluster_environments", json!({}))
		.await
		.expect(200)
		.json();
	let slugs_after: Vec<&str> = listed_after
		.as_array()
		.expect("array")
		.iter()
		.map(|entry| {
			entry["environment"]["environment"]["slug"]
				.as_str()
				.expect("slug")
		})
		.collect();
	assert!(!slugs_after.contains(&"production"), "{slugs_after:?}");
	assert!(slugs_after.contains(&"staging"), "{slugs_after:?}");
	assert!(slugs_after.contains(&"always-on"), "{slugs_after:?}");

	// Repeating sweep neither re-hibernates nor auto-resumes `production`.
	let swept_again = shop.sweep().await;
	assert_eq!(swept_again.hibernated, 0);
	assert_eq!(swept_again.resumed, 0);
	assert!(shop.cluster.claim().await.is_none());

	// If the organisation reaches its spend cap (over=30 >= cap=0 on Pro),
	// `wake_environment` refuses while keeping the environment hibernated.
	let mut usage_rows = UsageTotal::query()
		.filter(|row| row.meter.eq("build_minutes_linux"))
		.all(&app.system())
		.await
		.expect("usage rows");
	assert!(
		!usage_rows.is_empty(),
		"builds recorded build_minutes_linux"
	);
	usage_rows[0].quantity = 5;
	usage_rows[0]
		.save(&app.system())
		.await
		.expect("set 5 build minutes");
	app.call(
		"set_spend_cap",
		json!({ "organization": shop.org, "cap": 0 }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	app.call(
		"wake_environment",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": "production",
		}),
		shop.as_ana(),
	)
	.await
	.refused(403, "spend_cap_reached");

	// Restoring the spend cap lets `wake_environment` queue a resume Release.
	app.call(
		"set_spend_cap",
		json!({ "organization": shop.org, "cap": Value::Null }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	let woken = app
		.call(
			"wake_environment",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(
		woken,
		json!({ "queued": true, "environment": "production" })
	);

	let resume_job = shop.cluster.take().await;
	assert_eq!(resume_job["input"]["kind"], "release");
	assert_eq!(resume_job["input"]["migration"]["kind"], "none");
	shop.cluster
		.finish(&resume_job, applied())
		.await
		.expect(200);

	// Calling `wake_environment` on an already-awake environment succeeds
	// idempotently with `queued: false` and queues no job.
	let already_awake = app
		.call(
			"wake_environment",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(
		already_awake,
		json!({ "queued": false, "environment": "production" })
	);
	assert!(shop.cluster.claim().await.is_none());

	// Audit log recorded both `environment.hibernate` and `environment.wake`.
	let hibernates = AuditEvent::query()
		.filter(|row| row.action.eq("environment.hibernate"))
		.all(&app.system())
		.await
		.expect("hibernate audits");
	let wakes = AuditEvent::query()
		.filter(|row| row.action.eq("environment.wake"))
		.all(&app.system())
		.await
		.expect("wake audits");
	assert_eq!(hibernates.len(), 1);
	assert_eq!(wakes.len(), 1);
}
