//! Plan grants, invites that carry a plan, and the trial a new personal
//! organisation starts with, run on SQLite (`control.rs`) and Postgres
//! (`postgres.rs`).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use leptoskit_cloud::billing::SubscriptionStatus;
use leptoskit_cloud::operator::CollectibleSolanaSubscription;
use leptoskit_cloud::pricing::Catalogue;
use leptoskit_cloud::server::ControlConfig;
use leptoskit_cloud::server::FakeSolanaRpc;
use leptoskit_cloud::server::PaymentsConfig;
use leptoskit_cloud::server::RpcAccount;
use leptoskit_cloud::server::SolanaRpc;
use leptoskit_cloud::server::Trial;
use leptoskit_cloud::server::solana_payments::Call;
use leptoskit_cloud::server::solana_payments::FinalizedTransaction;
use leptoskit_cloud::solana::SolanaAddress;
use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::BillingAccount;
use leptoskit_cloud::tables::CloudAdmission;
use leptoskit_cloud::tables::CloudInvite;
use leptoskit_cloud::tables::CloudInviteRedemption;
use leptoskit_cloud::tables::CollectionAttempt;
use leptoskit_cloud::tables::GrantMonth;
use leptoskit_cloud::tables::Placement;
use leptoskit_cloud::tables::PlanGrant;
use serde_json::Value;
use serde_json::json;

use super::App;
use super::As;
use super::billing::ship_after;
use super::shipping;
use super::shipping::Shop;
use super::subscriptions;
use super::subscriptions::SolanaTestCluster;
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
	ends_in(app, organization, chrono::TimeDelta::minutes(-1)).await;
}

/// Moves the grant of `organization` to end `from_now` from now.
async fn ends_in(app: &App, organization: &str, from_now: chrono::TimeDelta) {
	let id = super::org(&app.system(), organization).await.id;
	PlanGrant::update()
		.filter(|row| row.organization_id.eq(id))
		.set(|row| row.expires_at, Some(leptoskit_db::now() + from_now))
		.run(&app.system())
		.await
		.expect("move the grant's end");
}

/// The organisation `slug`.
async fn organization(app: &App, slug: &str) -> super::Org {
	super::org(&app.system(), slug).await
}

/// The billing account of the organisation `slug`.
async fn billing_account(app: &App, slug: &str) -> BillingAccount {
	let id = organization(app, slug).await.id;
	BillingAccount::query()
		.filter(|row| row.organization_id.eq(id))
		.one(&app.system())
		.await
		.expect("the billing account")
}

/// Moves every month the organisation `slug` held a grant in back a
/// century, so this month reads as a later one with no grant in it: what a
/// later month charges, without waiting for one. Its grant must have ended.
async fn grant_months_ago(app: &App, slug: &str) {
	let id = organization(app, slug).await.id;
	let months = GrantMonth::query()
		.filter(|row| row.organization_id.eq(id))
		.all(&app.system())
		.await
		.expect("the months with a grant in them");
	assert!(!months.is_empty(), "a month with a grant in it");

	for month in months {
		let year: u32 = month.month[..4].parse().expect("a year");
		let back = format!("{}{}", year - 100, &month.month[4..]);
		GrantMonth::update()
			.filter(|row| row.id.eq(month.id))
			.set(|row| row.month, back)
			.run(&app.system())
			.await
			.expect("move the month back");
	}
}

/// The one Solana collection quoted for `organization`, as `ops` asks.
async fn quote(app: &App, ops: As<'_>, organization: &str) -> Value {
	let listed = app
		.call(
			"solana_collectible_subscriptions",
			json!({ "organization": organization }),
			ops,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(listed.as_array().map(Vec::len), Some(1), "{listed}");
	listed[0].clone()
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
	// Nothing is granted over a subscription that pays: not another plan,
	// not even the one it is on.
	for plan in ["staff", "team"] {
		let refused = grant(json!({ "organization": org, "plan": plan })).await;
		refused.refused(409, "subscribed");

		assert!(
			refused.message().contains("the Pro plan"),
			"{}",
			refused.text
		);
	}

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
	// On a grant, Ana starts paying for `pro` before it ends.
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "team", "days": 1 }),
		As::Session(&ops),
	)
	.await
	.expect(200);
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
	assert!(
		refused.message().contains("while the plan is granted"),
		"{}",
		refused.text
	);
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
/// organisation someone makes besides it starts where everyone starts, and
/// unpaid granted organisations (trials included) count toward the free
/// organisation limit until a subscription pays for them.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn the_trial_is_given_once(app: &App, till: &Till) {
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

	// `hobby` allows 2 unpaid organisations: Dan's personal org on the trial
	// counts as the first, and a second org starts on `hobby`.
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

	// A third unpaid organisation is refused even while the personal org is
	// still on the trial, so Dan cannot end up over the limit when it ends.
	app.call(
		"create_organization",
		json!({ "slug": "dans-third", "name": "Dan's third" }),
		As::Session(&dan),
	)
	.await
	.refused(403, "quota_exceeded");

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

	// An operator grant without a running subscription still counts as unpaid.
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "team", "days": 14 }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	app.call(
		"create_organization",
		json!({ "slug": "dans-third", "name": "Dan's third" }),
		As::Session(&dan),
	)
	.await
	.refused(403, "quota_exceeded");

	// Once a subscription pays for the personal organisation, it no longer
	// counts toward the unpaid limit.
	app.call(
		"checkout",
		json!({ "organization": org, "plan": "pro" }),
		As::Session(&dan),
	)
	.await
	.expect(200);
	provider_says(
		app,
		till,
		"evt_trial_sub",
		("sub_trial_1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;
	app.call(
		"create_organization",
		json!({ "slug": "dans-third", "name": "Dan's third" }),
		As::Session(&dan),
	)
	.await
	.expect(200);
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
/// organisation of whoever redeems it: in place of a trial or an expired
/// unswept grant, never over a live operator or invite grant or a running
/// subscription (which is refused as `plan_not_applied` without burning a
/// use).
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn an_invite_gives_its_plan_once_and_never_over_another(app: &App, till: &Till) {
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

	// Carol came in on a plain invite and has the `pro` trial: redeeming a
	// plan-carrying invite replaces her trial.
	let (plain, _) = issue(app, &ops, json!({ "max_uses": 5 })).await;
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
	let upgraded = subscription(app, &carols, As::Session(&carol)).await;
	assert_eq!(upgraded["plan"], "team", "{upgraded}");

	assert_eq!(upgraded["grant"]["trial"], false, "{upgraded}");
	assert_eq!(uses(app, &id).await, 2);

	// Now Carol holds a live non-trial invite grant: a second plan invite is
	// refused with `plan_not_applied`, naming her current plan, and burns no
	// use.
	let (second_code, second_invite) = issue(
		app,
		&ops,
		json!({ "plan": "pro", "plan_days": 60, "max_uses": 2 }),
	)
	.await;
	let second_id = second_invite["id"].as_str().expect("an id").to_owned();
	let refused_grant = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": second_code }),
			As::Session(&carol),
		)
		.await;
	refused_grant.refused(409, "plan_not_applied");
	assert!(
		refused_grant.message().contains("on the Team plan"),
		"{}",
		refused_grant.text
	);
	assert_eq!(uses(app, &second_id).await, 0);

	// Dave has a running subscription: an invite's plan is never applied over
	// it, refused as `plan_not_applied`, and consumes no use.
	let dave = app.sign_in("dave@example.com").await;
	let daves = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": plain }),
			As::Session(&dave),
		)
		.await
		.expect(200)
		.json();
	let daves = daves["slug"].as_str().expect("a slug").to_owned();
	app.call(
		"revoke_plan_grant",
		json!({ "organization": daves }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	app.call(
		"checkout",
		json!({ "organization": daves, "plan": "pro" }),
		As::Session(&dave),
	)
	.await
	.expect(200);
	provider_says(
		app,
		till,
		"evt_inv_sub",
		("sub_inv_1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;
	let refused_sub = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": code }),
			As::Session(&dave),
		)
		.await;
	refused_sub.refused(409, "plan_not_applied");

	assert!(
		refused_sub.message().contains("on the Pro plan"),
		"{}",
		refused_sub.text
	);
	assert_eq!(uses(app, &id).await, 2);

	// Erin has an expired operator grant that hasn't been swept yet: the
	// invite's plan replaces it cleanly.
	let erin = app.sign_in("erin@example.com").await;
	let erins = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": plain }),
			As::Session(&erin),
		)
		.await
		.expect(200)
		.json();
	let erins = erins["slug"].as_str().expect("a slug").to_owned();
	app.call(
		"grant_plan",
		json!({ "organization": erins, "plan": "pro", "days": 1 }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	ends_now(app, &erins).await;
	app.call(
		"redeem_cloud_invite",
		json!({ "code": code }),
		As::Session(&erin),
	)
	.await
	.expect(200);
	let replaced = subscription(app, &erins, As::Session(&erin)).await;
	assert_eq!(replaced["plan"], "team", "{replaced}");

	assert_eq!(replaced["grant"]["trial"], false, "{replaced}");
	assert_eq!(uses(app, &id).await, 3);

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

/// A personal owner a co-owner has removed, or demoted below owner, must not
/// reach their former organisation through `redeem_cloud_invite`: the
/// organisation's `personal_owner` marker outlives their membership, but the
/// redemption is refused, discloses nothing about the organisation, and
/// changes nothing on it. Its current owner still redeems.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_removed_or_demoted_personal_owner_cannot_redeem_an_invite(app: &App) {
	let ops = shipping::operator(app).await;
	let (plain, _) = issue(app, &ops, json!({ "max_uses": 5 })).await;
	let (plan_code, plan_invite) = issue(
		app,
		&ops,
		json!({ "plan": "hobby", "plan_days": 7, "max_uses": 5, "note": "plan invite" }),
	)
	.await;
	let plan_id = plan_invite["id"].as_str().expect("an id").to_owned();

	// Once removed, then once demoted: each way of losing the organisation
	// refuses redemption the same way.
	for (email, take_away, refused_with) in [
		(
			"removed-owner@example.com",
			None,
			"personal_organization_unavailable",
		),
		(
			"demoted-owner@example.com",
			Some("viewer"),
			"insufficient_role",
		),
	] {
		let alice = app.sign_in(email).await;
		let made = app
			.call(
				"redeem_cloud_invite",
				json!({ "code": plain }),
				As::Session(&alice),
			)
			.await
			.expect(200)
			.json();
		let org = made["slug"].as_str().expect("a slug").to_owned();
		assert_eq!(
			subscription(app, &org, As::Session(&alice)).await["grant"]["trial"],
			true,
			"{org} started its trial"
		);

		// A co-owner takes the organisation away: removed, or made a viewer.
		let bob = app
			.join(As::Session(&alice), &org, &format!("co-{email}"), "owner")
			.await;
		let alice_account = app.account(As::Session(&alice)).await;

		match take_away {
			None => {
				app.call(
					"remove_member",
					json!({ "organization": org, "account": alice_account }),
					As::Session(&bob),
				)
				.await
				.expect(200);
			}
			Some(role) => {
				app.call(
					"set_member_role",
					json!({ "organization": org, "account": alice_account, "role": role }),
					As::Session(&bob),
				)
				.await
				.expect(200);
			}
		}

		// Replaying her own invite is refused and names nothing of the
		// organisation it once made.
		let replay = app
			.call(
				"redeem_cloud_invite",
				json!({ "code": plain }),
				As::Session(&alice),
			)
			.await;
		replay.refused(403, refused_with);
		assert!(
			!replay.message().contains(org.as_str())
				&& !replay.message().to_lowercase().contains("hobby"),
			"the refusal disclosed the organisation: {}",
			replay.text
		);

		// A plan invite reaches nothing: the organisation's plan stands, and
		// no use of the code is burned.
		let before = subscription(app, &org, As::Session(&bob)).await;
		let refused_plan = app
			.call(
				"redeem_cloud_invite",
				json!({ "code": plan_code }),
				As::Session(&alice),
			)
			.await;
		refused_plan.refused(403, refused_with);
		assert!(
			!refused_plan.message().contains(org.as_str()),
			"the refusal disclosed the organisation: {}",
			refused_plan.text
		);
		let after = subscription(app, &org, As::Session(&bob)).await;
		assert_eq!(after["plan"], before["plan"], "{after}");
		assert_eq!(after["grant"], before["grant"], "{after}");
		assert_eq!(uses(app, &plan_id).await, 0, "no use was burned");
	}

	// The organisation's current owner redeems the plan invite as usual, and
	// it is applied to their organisation.
	let owner = app.sign_in("co-removed-owner@example.com").await;
	let given = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": plan_code }),
			As::Session(&owner),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(given["role"], "owner", "{given}");
	let org = given["slug"].as_str().expect("a slug").to_owned();
	let summary = subscription(app, &org, As::Session(&owner)).await;
	assert_eq!(summary["plan"], "hobby", "{summary}");
	assert_eq!(summary["grant"]["trial"], false, "{summary}");
	assert_eq!(uses(app, &plan_id).await, 1);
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

	let now = match db.dialect() {
		leptoskit_db::Dialect::Sqlite => "'2026-12-01T00:00:00.000Z'",
		leptoskit_db::Dialect::Postgres => "now()",
	};

	/// An organisation as the cloud kept them before they moved to auth's
	/// tables.
	struct Before {
		id: leptoskit_db::Id<leptoskit_auth::Organization>,
		slug: &'static str,
	}

	let mut organizations = Vec::new();

	for (slug, plan) in [
		("agreed", "scale"),
		("paying", "pro"),
		("starting", "hobby"),
		("lapsed", "pro"),
	] {
		let id = leptoskit_db::Id::new();
		system
			.run_script(&format!(
				"INSERT INTO \"organizations\" (\"id\", \"slug\", \"name\", \"plan\", \
				 \"created_by\", \"created_at\") VALUES ({}, '{slug}', '{slug}', '{plan}', {}, \
				 {now})",
				id_literal(db, id.uuid()),
				id_literal(db, uuid::Uuid::now_v7()),
			))
			.await
			.expect("an organisation");
		organizations.push(Before { id, slug });
	}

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

	let prior_invite_id = uuid::Uuid::now_v7();
	let prior_account_id = uuid::Uuid::now_v7();

	let hash_literal = match db.dialect() {
		leptoskit_db::Dialect::Sqlite => "x'0102030405060708090a0b0c0d0e0f10'",
		leptoskit_db::Dialect::Postgres => r"'\x0102030405060708090a0b0c0d0e0f10'::bytea",
	};

	system
		.run_script(&format!(
			"INSERT INTO \"cloud_invites\" (\"id\", \"prefix\", \"code_hash\", \"note\", \
			 \"max_uses\", \"uses\", \"issued_by\", \"created_at\") VALUES ({}, 'a1b2c3d4', \
			 {hash_literal}, 'legacy', 5, 1, {}, {now}); INSERT INTO \"cloud_grants\" (\"id\", \
			 \"account_id\", \"invite_id\", \"created_at\") VALUES ({}, {}, {}, {now})",
			id_literal(db, prior_invite_id),
			id_literal(db, uuid::Uuid::now_v7()),
			id_literal(db, uuid::Uuid::now_v7()),
			id_literal(db, prior_account_id),
			id_literal(db, prior_invite_id),
		))
		.await
		.expect("a prior invite and cloud grant");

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
			organization.slug.to_owned(),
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
	let account = BillingAccount::query()
		.filter(|row| row.organization_id.eq(paying))
		.one(&system)
		.await
		.expect("the paying account");
	assert_eq!(account.subscribed_plan.as_deref(), Some("pro"));

	let redemptions = CloudInviteRedemption::query()
		.all(&system)
		.await
		.expect("redemptions");
	assert_eq!(redemptions.len(), 1, "{redemptions:?}");
	assert_eq!(redemptions[0].invite_id.uuid(), prior_invite_id);
	assert_eq!(redemptions[0].account_id.uuid(), prior_account_id);
}

/// A catalogue with `pro` carrying a 2-minute Linux build allowance, `team`
/// carrying none, and `staff` priced by agreement (`monthly: None`).
pub fn metered_catalogue() -> Catalogue {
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
					"allowances": { "build_minutes_linux": 2 },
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
	.expect("a metered catalogue")
}

/// Control-plane config enabling metered Stripe exports (`pro` and `team`)
/// and Solana Subscriptions with metered overages over [`metered_catalogue`].
pub fn metered_granting_and_solana(
	till: &Till,
	solana: &SolanaTestCluster,
) -> impl FnOnce(&mut ControlConfig) + use<> {
	let till = till.clone();
	let solana_cfg = solana.config_with_overages(true);
	move |config| {
		config.catalogue = Some(metered_catalogue());
		config.payments = Some(PaymentsConfig {
			provider: Arc::new(till),
			webhook_secret: subscriptions::WEBHOOK_SECRET.to_owned(),
			livemode: false,
			prices: BTreeMap::from([
				("pro".to_owned(), subscriptions::PRO_PRICE.to_owned()),
				("team".to_owned(), subscriptions::TEAM_PRICE.to_owned()),
			]),
			meter_events: BTreeMap::from([(
				"build_minutes_linux".to_owned(),
				"lk_build_minutes_linux".to_owned(),
			)]),
			automatic_tax: false,
		});
		config.solana_payments = Some(solana_cfg);
	}
}

/// Control-plane config with scale limits on `hobby` (`xs`, 1 replica, sleep
/// required) and larger always-on workloads allowed on `pro`, plus `staff`.
pub fn granting_with_scale_limits(till: &Till) -> impl FnOnce(&mut ControlConfig) + use<> {
	let taking = subscriptions::taking_payment_with_scale_limits(till);
	move |config| {
		taking(config);
	}
}

/// No metered overage is charged for a month in which the organisation held
/// a grant at any moment: not for an abandoned checkout on a granted priced
/// plan, not once the grant has ended that month, on Stripe or on Solana.
/// The month after, overage on the plan the subscription pays for is
/// charged as before. A Solana subscription's base fee is collected under
/// the plan it pays for, whatever a grant puts the organisation on.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn metered_overage_skips_unpaid_grants_agreement_plans_and_expired_grants(
	app: &App,
	till: &Till,
	solana: &SolanaTestCluster,
) {
	let shop = Shop::open(app).await;
	let (org, ana, ops) = (shop.org.as_str(), shop.as_ana(), shop.as_ops());

	// 1. Abandoned checkout (Stripe customer, status = None) on a granted
	// priced plan (`team`, 0 allowance): nothing is exported to Stripe.
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "team", "days": 1 }),
		ops,
	)
	.await
	.expect(200);
	app.call(
		"checkout",
		json!({ "organization": org, "plan": "pro" }),
		ana,
	)
	.await
	.expect(200);
	// 2 build minutes = 20 minor units, within `team`'s 20 included usage so
	// the zero unbilled cap isn't reached, yet over `team`'s 0 minute
	// allowance.
	ship_after(&shop, b"abandoned-checkout", 120).await;
	shop.sweep().await;
	assert!(
		till.meter_events().is_empty(),
		"abandoned checkout must not export meter events: {:?}",
		till.meter_events()
	);

	// 2. Ana subscribes to `pro` (2-minute allowance) while her `team` grant
	// (0 allowance) expires. The month had a grant in it, so the sweep that
	// ends it exports nothing.
	provider_says(
		app,
		till,
		"evt_mo_1",
		("sub_mo_1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;
	ends_now(app, org).await;
	let swept = app.control.sweep().await.expect("sweep");
	assert_eq!(swept.plan_grants, 1, "{swept:?}");
	assert!(
		till.meter_events().is_empty(),
		"expired grant must settle before metered export: {:?}",
		till.meter_events()
	);
	assert_eq!(subscription(app, org, ana).await["plan"], "pro");

	// 3. Nothing is granted over the running subscription. What it uses
	// later this month isn't exported either: the month had a grant in it.
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "staff", "days": 1 }),
		ops,
	)
	.await
	.refused(409, "subscribed");
	ship_after(&shop, b"after-the-grant-stripe", 180).await;
	let swept = app.control.sweep().await.expect("sweep after the grant");
	assert_eq!(swept.meter_exports, 0, "{swept:?}");
	assert!(
		till.meter_events().is_empty(),
		"a month with a grant in it must not export meter events: {:?}",
		till.meter_events()
	);
	assert_eq!(subscription(app, org, ana).await["plan"], "pro");

	// The month after, `pro`'s overage is exported as it always was: 3
	// minutes (5 used - 2 `pro` allowance).
	grant_months_ago(app, org).await;
	let swept = app.control.sweep().await.expect("sweep the month after");
	assert_eq!(swept.meter_exports, 1, "{swept:?}");
	let events = till.meter_events();
	assert_eq!(events.len(), 1, "{events:?}");
	assert_eq!(events[0].value, 3, "{events:?}");

	// 4. An organisation on an agreement plan (`staff`) by grant starts a
	// Solana subscription to `pro`: its base fee is collected under `pro`,
	// the plan it pays for, and nothing for usage this month.
	let bob = app.sign_in("bob@example.com").await;
	let bob_org = app.personal(As::Session(&bob)).await;
	app.project(As::Session(&bob), &bob_org, "solapp").await;
	app.call(
		"grant_plan",
		json!({ "organization": bob_org, "plan": "staff" }),
		ops,
	)
	.await
	.expect(200);
	let subscriber = SolanaAddress::from_bytes([73; 32]);
	let subscriber_str = subscriber.to_string();
	solana.seed_subscription_with_pulled(subscriber, solana.amount * 2, 0, 0);
	app.call(
		"solana_subscription_verify",
		json!({
			"organization": bob_org,
			"plan": "pro",
			"subscriber": subscriber_str,
		}),
		As::Session(&bob),
	)
	.await
	.expect(200);

	let bob_digest =
		shipping::upload(app, As::Session(&bob), &bob_org, "solapp", b"solana-staff").await;
	app.call(
		"deploy",
		json!({
			"organization": bob_org,
			"project": "solapp",
			"environment": "production",
			"source": { "kind": "upload", "archive": bob_digest },
			"config": { "app": { "database": "sqlite" } },
			"host": "bob-laptop",
		}),
		As::Session(&bob),
	)
	.await
	.expect(200);
	let build = shop.build.take().await;
	// Backdate claim so it counts 5 build minutes (50 minor units).
	let build_id = leptoskit_db::Id::<leptoskit_cloud::tables::Job>::from_uuid(
		build["job"]
			.as_str()
			.expect("job id")
			.parse()
			.expect("uuid"),
	);
	leptoskit_cloud::tables::Job::update()
		.filter(|row| row.id.eq(build_id))
		.set(
			|row| row.claimed_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::seconds(300)),
		)
		.run(&app.system())
		.await
		.expect("backdate build");
	shop.build
		.finish(&build, shipping::built(&build, b"solana-staff", &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;

	shop.cluster
		.finish(&release, shipping::applied())
		.await
		.expect(200);

	let on_staff = quote(app, ops, &bob_org).await;
	assert_eq!(
		(
			&on_staff["plan_slug"],
			&on_staff["monthly_minor"],
			&on_staff["overage_amount_minor"],
			&on_staff["spend_cap_minor"],
		),
		(&json!("pro"), &json!(2000), &json!(0), &json!(50)),
		"{on_staff}"
	);

	// Quoted after the grant's date and before any sweep: the same.
	ends_now(app, &bob_org).await;
	let ended = quote(app, ops, &bob_org).await;
	assert_eq!(
		(
			&ended["plan_slug"],
			&ended["monthly_minor"],
			&ended["overage_amount_minor"],
			&ended["spend_cap_minor"],
		),
		(&json!("pro"), &json!(2000), &json!(0), &json!(50)),
		"{ended}"
	);

	// The month after, `pro`'s overage is collectible: 3 minutes past its
	// allowance at 10 each, less the 20 it includes.
	assert_eq!(app.control.sweep().await.expect("a sweep").plan_grants, 1);
	grant_months_ago(app, &bob_org).await;
	let after = quote(app, ops, &bob_org).await;
	assert_eq!(
		(&after["plan_slug"], &after["overage_amount_minor"]),
		(&json!("pro"), &json!(10)),
		"{after}"
	);
}

/// Redeeming the same multi-use plan invite again after its grant expires or
/// is revoked gives nothing and consumes no use — including for an
/// already-admitted person whose admission did not come from this invite.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_plan_invite_cannot_be_re_redeemed_after_expiry_or_revoke(app: &App) {
	let ops = shipping::operator(app).await;
	let (plain, _) = issue(app, &ops, json!({ "max_uses": 5 })).await;
	let (code, invite) = issue(
		app,
		&ops,
		json!({ "plan": "team", "plan_days": 30, "max_uses": 5, "note": "cohort" }),
	)
	.await;
	let id = invite["id"].as_str().expect("an id").to_owned();

	// Bob is already admitted (came in on a plain invite and had his trial
	// revoked), redeems `code`, his grant expires and is swept, and redeeming
	// the same invite again changes nothing and consumes no use.
	let bob = app.sign_in("bob@example.com").await;
	let bob_org = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": plain }),
			As::Session(&bob),
		)
		.await
		.expect(200)
		.json()["slug"]
		.as_str()
		.expect("slug")
		.to_owned();
	app.call(
		"revoke_plan_grant",
		json!({ "organization": bob_org }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	app.call(
		"redeem_cloud_invite",
		json!({ "code": code }),
		As::Session(&bob),
	)
	.await
	.expect(200);
	assert_eq!(
		subscription(app, &bob_org, As::Session(&bob)).await["plan"],
		"team"
	);
	assert_eq!(uses(app, &id).await, 1);

	ends_now(app, &bob_org).await;
	assert_eq!(app.control.sweep().await.expect("sweep").plan_grants, 1);
	assert_eq!(
		subscription(app, &bob_org, As::Session(&bob)).await["plan"],
		"hobby"
	);

	app.call(
		"redeem_cloud_invite",
		json!({ "code": code }),
		As::Session(&bob),
	)
	.await
	.expect(200);
	let bob_after = subscription(app, &bob_org, As::Session(&bob)).await;
	assert_eq!(bob_after["plan"], "hobby", "{bob_after}");
	assert!(bob_after.get("grant").is_none(), "{bob_after}");
	assert_eq!(uses(app, &id).await, 1);

	// Carol is already admitted too, redeems `code`, her grant is revoked,
	// and redeeming the same invite again gives nothing and consumes no use.
	let carol = app.sign_in("carol@example.com").await;
	let carol_org = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": plain }),
			As::Session(&carol),
		)
		.await
		.expect(200)
		.json()["slug"]
		.as_str()
		.expect("slug")
		.to_owned();
	app.call(
		"revoke_plan_grant",
		json!({ "organization": carol_org }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	app.call(
		"redeem_cloud_invite",
		json!({ "code": code }),
		As::Session(&carol),
	)
	.await
	.expect(200);
	assert_eq!(
		subscription(app, &carol_org, As::Session(&carol)).await["plan"],
		"team"
	);
	assert_eq!(uses(app, &id).await, 2);

	app.call(
		"revoke_plan_grant",
		json!({ "organization": carol_org }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	assert_eq!(
		subscription(app, &carol_org, As::Session(&carol)).await["plan"],
		"hobby"
	);

	app.call(
		"redeem_cloud_invite",
		json!({ "code": code }),
		As::Session(&carol),
	)
	.await
	.expect(200);
	let carol_after = subscription(app, &carol_org, As::Session(&carol)).await;
	assert_eq!(carol_after["plan"], "hobby", "{carol_after}");
	assert!(carol_after.get("grant").is_none(), "{carol_after}");
	assert_eq!(uses(app, &id).await, 2);

	// Bob can still redeem a different invite once his prior grant has ended.
	let (other_code, other_invite) = issue(
		app,
		&ops,
		json!({ "plan": "pro", "plan_days": 14, "max_uses": 2 }),
	)
	.await;
	let other_id = other_invite["id"].as_str().expect("id").to_owned();
	app.call(
		"redeem_cloud_invite",
		json!({ "code": other_code }),
		As::Session(&bob),
	)
	.await
	.expect(200);
	assert_eq!(
		subscription(app, &bob_org, As::Session(&bob)).await["plan"],
		"pro"
	);
	assert_eq!(uses(app, &other_id).await, 1);
}

/// On a cloud that is not invite-only, an already-usable account never
/// consumes a use when an invite neither admits them nor gives a plan.
pub async fn redeeming_without_admission_or_plan_consumes_no_use(app: &App) {
	let ops = shipping::operator(app).await;
	let alice = app.sign_in("alice@example.com").await;
	let org = app.personal(As::Session(&alice)).await;

	let (plain_code, plain_invite) = issue(app, &ops, json!({ "max_uses": 1 })).await;
	let plain_id = plain_invite["id"].as_str().expect("id").to_owned();
	app.call(
		"redeem_cloud_invite",
		json!({ "code": plain_code }),
		As::Session(&alice),
	)
	.await
	.expect(200);
	assert_eq!(
		uses(app, &plain_id).await,
		0,
		"plain invite must not consume a use on an open cloud"
	);

	// With a live operator grant, a plan invite refuses with `plan_not_applied`
	// and consumes no use.
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "staff" }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	let (team_code, team_invite) = issue(
		app,
		&ops,
		json!({ "plan": "team", "plan_days": 30, "max_uses": 2 }),
	)
	.await;
	let team_id = team_invite["id"].as_str().expect("id").to_owned();
	let refused = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": team_code }),
			As::Session(&alice),
		)
		.await;
	refused.refused(409, "plan_not_applied");
	assert!(
		refused.message().contains("on the Staff plan"),
		"{}",
		refused.text
	);
	assert_eq!(uses(app, &team_id).await, 0);
}

/// The organisations `plan_grants` lists for `ops`.
async fn listed(app: &App, ops: &str) -> Vec<String> {
	app.call("plan_grants", json!({}), As::Session(ops))
		.await
		.expect(200)
		.json()
		.as_array()
		.expect("grants")
		.iter()
		.map(|grant| {
			grant["organization"]
				.as_str()
				.expect("an organisation")
				.to_owned()
		})
		.collect()
}

/// An expired grant that has not been swept is not reported as live by
/// `subscription` nor listed by `plan_grants`, and `settle` deletes it and
/// writes `plan_grant.expire` so the sweeper and `settle` cannot disagree.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn an_expired_unswept_grant_is_not_reported_live_and_settle_clears_it(
	app: &App,
	till: &Till,
) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let ops = shipping::operator(app).await;

	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "team", "days": 1 }),
		As::Session(&ops),
	)
	.await
	.expect(200);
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
		"evt_exp_1",
		("sub_exp_1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;

	assert_eq!(listed(app, &ops).await, std::slice::from_ref(&org));

	// Expire without sweeping: `subscription` must not report the grant
	// live, and operators aren't shown it.
	ends_now(app, &org).await;
	let before_sweep = subscription(app, &org, As::Session(&ana)).await;
	assert!(
		before_sweep.get("grant").is_none(),
		"expired unswept grant must not be reported as live: {before_sweep}"
	);
	assert_eq!(listed(app, &ops).await, Vec::<String>::new());
	assert_eq!(
		before_sweep["plan"], "pro",
		"an expired unswept grant's plan is not the plan: {before_sweep}"
	);

	// A subscription webhook triggers `plans::settle` without sweeping: it
	// must delete the expired grant and write `plan_grant.expire`.
	provider_says(
		app,
		till,
		"evt_exp_2",
		("sub_exp_1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;
	assert_eq!(grants(app).await, 0, "settle must delete the expired grant");
	assert_eq!(
		audited(app, "plan_grant.expire").await,
		1,
		"settle must write the same plan_grant.expire audit entry as sweep"
	);
	let settled = subscription(app, &org, As::Session(&ana)).await;
	assert_eq!(settled["plan"], "pro", "{settled}");
	assert!(settled.get("grant").is_none(), "{settled}");

	// Sweeping afterwards finds nothing left and writes no duplicate audit.
	assert_eq!(app.control.sweep().await.expect("sweep").plan_grants, 0);
	assert_eq!(audited(app, "plan_grant.expire").await, 1);
}

/// A grant that begins, ends by date, and is revoked puts an oversized
/// environment to sleep when the grant ends and wakes it when a grant begins.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_grant_wakes_and_sleeps_an_oversized_environment(app: &App) {
	let shop = Shop::open(app).await;
	let (org, ana, ops) = (shop.org.as_str(), shop.as_ana(), shop.as_ops());

	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "pro", "days": 1 }),
		ops,
	)
	.await
	.expect(200);
	app.call(
		"update_environment",
		json!({
			"organization": org,
			"project": "notes",
			"environment": "production",
			"revision": 0,
			"scale": {
				"app": { "size": "m", "min": 2, "max": 4, "sleep": "never" },
				"services": {},
			},
		}),
		ana,
	)
	.await
	.expect(200);
	ship_after(&shop, b"oversized-grant", 30).await;

	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(placement.suspended_reason, None);

	// 1. Grant ends by date -> swept -> environment is put to sleep.
	ends_now(app, org).await;
	let swept = app.control.sweep().await.expect("sweep");
	assert_eq!(swept.plan_grants, 1, "{swept:?}");
	assert_eq!(subscription(app, org, ana).await["plan"], "hobby");

	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(
		placement.suspended_reason.as_deref(),
		Some("plan_limit_exceeded")
	);
	let suspend_job = shop.cluster.take().await;
	assert_eq!(suspend_job["input"]["kind"], "suspend_environment");
	assert_eq!(suspend_job["input"]["reason"], "plan_limit_exceeded");
	assert_eq!(suspend_job["input"]["mode"], "sleep");
	shop.cluster
		.finish(
			&suspend_job,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	// 2. A new grant queues a wake immediately. If it fails, the sweep
	// can still see the plan suspension and try again.
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "pro", "days": 30 }),
		ops,
	)
	.await
	.expect(200);
	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(
		placement.suspended_reason.as_deref(),
		Some("plan_limit_exceeded")
	);
	let resume_job = shop.cluster.take().await;
	assert_eq!(resume_job["input"]["kind"], "release");
	shop.cluster
		.finish(
			&resume_job,
			json!({
				"kind": "release", "result": "not_ready", "process": "app", "reason": "timeout"
			}),
		)
		.await
		.expect(200);
	assert_eq!(shop.sweep().await.resumed, 1);
	let retry = shop.cluster.take().await;

	assert_eq!(retry["input"], resume_job["input"]);
	shop.cluster
		.finish(&retry, shipping::applied())
		.await
		.expect(200);
	assert_eq!(self::placement(app).await.suspended_reason, None);

	// 3. Grant is revoked -> environment is put to sleep again.
	app.call("revoke_plan_grant", json!({ "organization": org }), ops)
		.await
		.expect(200);
	assert_eq!(subscription(app, org, ana).await["plan"], "hobby");
	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(
		placement.suspended_reason.as_deref(),
		Some("plan_limit_exceeded")
	);
	let suspend_again = shop.cluster.take().await;
	assert_eq!(suspend_again["input"]["kind"], "suspend_environment");
	assert_eq!(suspend_again["input"]["reason"], "plan_limit_exceeded");
	assert_eq!(suspend_again["input"]["mode"], "sleep");

	shop.cluster
		.finish(
			&suspend_again,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	// 4. A scale the plan allows starts it again, as the refusals say: the
	// scale edit's release lifts the plan limit.
	let revision = app
		.call(
			"environments",
			json!({ "organization": org, "project": "notes" }),
			ana,
		)
		.await
		.expect(200)
		.json()[0]["revision"]
		.as_i64()
		.expect("a revision");
	app.call(
		"update_environment",
		json!({
			"organization": org,
			"project": "notes",
			"environment": "production",
			"revision": revision,
			"scale": {
				"app": { "size": "xs", "min": 0, "max": 1, "sleep": "when-idle" },
				"services": {},
			},
		}),
		ana,
	)
	.await
	.expect(200);
	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(placement.suspended_reason, None);
	let scaled = shop.cluster.take().await;
	assert_eq!(scaled["input"]["kind"], "release");
	shop.cluster
		.finish(&scaled, shipping::applied())
		.await
		.expect(200);
	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");

	assert_eq!(placement.suspended_reason, None);
}

/// Deploys `bytes` to `shop`'s production with `scale` as its
/// `leptoskit.toml` asks, and finishes its build; the release is left for
/// the caller to take.
async fn deploy_scaled(shop: &Shop<'_>, bytes: &[u8], scale: Value) -> Value {
	let digest = shop.upload(bytes).await;
	shop.app
		.call(
			"deploy",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
				"source": { "kind": "upload", "archive": digest },
				"config": {
					"app": { "database": "sqlite" },
					"cloud": { "environments": { "production": scale } },
				},
				"host": "ana-laptop",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200);
	let build = shop.build.take().await;
	shop.build
		.finish(&build, shipping::built(&build, bytes, &[]))
		.await
		.expect(200);
	shop.cluster.take().await
}

/// An environment stopped over its plan's limits starts again with a
/// deployment whose own scale fits the plan, as the refusals say: its
/// build lifts the stop as it finishes, and its release starts it.
pub async fn a_deploy_that_fits_starts_an_oversized_environment(app: &App) {
	let shop = Shop::open(app).await;
	let (org, ops) = (shop.org.as_str(), shop.as_ops());
	let placement = || async {
		Placement::query()
			.first(&app.system())
			.await
			.expect("placement")
			.expect("placement exists")
	};

	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "pro", "days": 1 }),
		ops,
	)
	.await
	.expect(200);
	// SQLite runs one replica, so the size is what Hobby doesn't allow.
	let oversized = json!({ "size": "m", "min": 1, "max": 1, "sleep": "never" });
	let release = deploy_scaled(&shop, b"oversized-config", oversized).await;
	shop.cluster
		.finish(&release, shipping::applied())
		.await
		.expect(200);

	// The grant ends: the sweep stops it over Hobby's limits.
	ends_now(app, org).await;
	app.control.sweep().await.expect("sweep");
	assert_eq!(
		placement().await.suspended_reason.as_deref(),
		Some("plan_limit_exceeded")
	);
	let suspend = shop.cluster.take().await;
	assert_eq!(suspend["input"]["kind"], "suspend_environment");
	shop.cluster
		.finish(
			&suspend,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	// A deployment whose scale Hobby allows ships, and starts it again.
	let fits = json!({ "size": "xs", "min": 0, "max": 1, "sleep": "when-idle" });
	let release = deploy_scaled(&shop, b"fits-config", fits).await;
	assert_eq!(release["input"]["kind"], "release");
	assert_eq!(placement().await.suspended_reason, None);
	shop.cluster
		.finish(&release, shipping::applied())
		.await
		.expect(200);
	assert_eq!(placement().await.suspended_reason, None);
}

/// An environment stopped with two processes over its plan's limits is
/// brought within them one process at a time, as the console's card offers
/// a command for each: an edit is held to the plan only for the process it
/// changes, the stop holds while one is still over, and the edit that
/// brings the last one within the plan starts it again.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn each_process_is_brought_within_the_plan_in_turn(app: &App) {
	let shop = Shop::open(app).await;
	let (org, ana, ops) = (shop.org.as_str(), shop.as_ana(), shop.as_ops());
	let placement = || async {
		Placement::query()
			.first(&app.system())
			.await
			.expect("placement")
			.expect("placement exists")
	};
	let scale = |app_size: &str, worker_size: &str| {
		let process = |size: &str| {
			if size == "xs" {
				json!({ "size": "xs", "min": 0, "max": 1, "sleep": "when-idle" })
			} else {
				json!({ "size": size, "min": 1, "max": 1, "sleep": "never" })
			}
		};
		json!({ "app": process(app_size), "services": { "worker": process(worker_size) } })
	};
	let update = |scale: Value| async move {
		let revision = app
			.call(
				"environments",
				json!({ "organization": org, "project": "notes" }),
				ana,
			)
			.await
			.expect(200)
			.json()[0]["revision"]
			.as_i64()
			.expect("a revision");
		app.call(
			"update_environment",
			json!({
				"organization": org,
				"project": "notes",
				"environment": "production",
				"revision": revision,
				"scale": scale,
			}),
			ana,
		)
		.await
	};

	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "pro", "days": 1 }),
		ops,
	)
	.await
	.expect(200);
	update(scale("m", "m")).await.expect(200);
	// An app with a `worker` service, so both are processes it runs.
	let digest = shop.upload(b"two-over").await;
	shop.deploy(
		"production",
		&digest,
		json!({ "database": "sqlite", "services": { "worker": {} } }),
	)
	.await
	.expect(200);
	let build = shop.build.take().await;
	let mut output = shipping::built(&build, b"two-over", &[]);
	output["processes"]
		.as_array_mut()
		.expect("processes")
		.push(json!({
			"name": "worker",
			"command": ["/app/server", "worker"],
			"port": 8081,
			"ready_path": "/readyz",
			"live_path": "/healthz",
		}));
	shop.build.finish(&build, output).await.expect(200);

	let release = shop.cluster.take().await;
	shop.cluster
		.finish(&release, shipping::applied())
		.await
		.expect(200);

	// The grant ends: the sweep stops it over Hobby's limits.
	ends_now(app, org).await;
	app.control.sweep().await.expect("sweep");
	assert_eq!(
		placement().await.suspended_reason.as_deref(),
		Some("plan_limit_exceeded")
	);
	let suspend = shop.cluster.take().await;
	assert_eq!(suspend["input"]["kind"], "suspend_environment");
	shop.cluster
		.finish(
			&suspend,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	// The app's command: kept, though the worker is still over, and the
	// environment stays stopped.
	update(scale("xs", "m")).await.expect(200);
	assert_eq!(
		placement().await.suspended_reason.as_deref(),
		Some("plan_limit_exceeded")
	);
	assert!(shop.cluster.claim().await.is_none());

	// A change that keeps the worker over is still refused.
	update(scale("xs", "l"))
		.await
		.refused(403, "quota_exceeded");

	// The worker's command: nothing is over now, and it starts again.
	update(scale("xs", "xs")).await.expect(200);
	assert_eq!(placement().await.suspended_reason, None);
	let release = shop.cluster.take().await;
	assert_eq!(release["input"]["kind"], "release");
	shop.cluster
		.finish(&release, shipping::applied())
		.await
		.expect(200);
	assert_eq!(placement().await.suspended_reason, None);
}

/// Concurrent check-then-insert mutations on unique keys retry against the
/// committed state instead of surfacing a raw `409 Conflict`, while real
/// conflicts such as `slug_taken` are preserved.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn concurrent_grant_and_invite_mutations_retry_unique_races(app: &App) {
	let ops = shipping::operator(app).await;

	// 1. `plans::put`: concurrent `grant_plan` calls on an org with no grant
	// all succeed without a raw unique-violation 409.
	let (plain, _) = issue(app, &ops, json!({ "max_uses": 10 })).await;
	let ana = app.sign_in("ana@example.com").await;
	let ana_org = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": plain }),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json()["slug"]
		.as_str()
		.expect("slug")
		.to_owned();
	app.call(
		"revoke_plan_grant",
		json!({ "organization": ana_org }),
		As::Session(&ops),
	)
	.await
	.expect(200);

	// 1. `plans::put`: on Postgres, force a deterministic check-then-insert
	// unique-key collision by holding an uncommitted `plan_grants` insert
	// while `grant_plan` reads `None` and blocks on its own insert.
	if app.system().dialect() == leptoskit_db::Dialect::Postgres {
		let org_id = super::org(&app.system(), &ana_org).await.id;
		let blocker = app.system().begin().await.expect("begin blocker");
		leptoskit_cloud::tables::NewPlanGrant {
			organization_id: org_id,
			plan: "pro".to_owned(),
			expires_at: None,
			trial: false,
			note: "raced".to_owned(),
			granted_by: None,
			invite_id: None,
		}
		.insert(&blocker)
		.await
		.expect("blocker insert");

		let grant_call = app.call(
			"grant_plan",
			json!({ "organization": ana_org, "plan": "team", "days": 30 }),
			As::Session(&ops),
		);
		let commit_blocker = async {
			tokio::time::sleep(std::time::Duration::from_millis(80)).await;
			blocker.commit().await.expect("commit blocker");
		};
		let (answer, ()) = tokio::join!(grant_call, commit_blocker);
		answer.expect(200);
		assert_eq!(
			subscription(app, &ana_org, As::Session(&ana)).await["plan"],
			"team"
		);
		app.call(
			"revoke_plan_grant",
			json!({ "organization": ana_org }),
			As::Session(&ops),
		)
		.await
		.expect(200);
	}

	for round in 0..4 {
		let grant_races = (0..6).map(|_| {
			app.call(
				"grant_plan",
				json!({ "organization": ana_org, "plan": "team", "days": 30 }),
				As::Session(&ops),
			)
		});

		for answer in futures::future::join_all(grant_races).await {
			answer.expect(200);
		}

		if round < 3 {
			app.call(
				"revoke_plan_grant",
				json!({ "organization": ana_org }),
				As::Session(&ops),
			)
			.await
			.expect(200);
		}
	}

	assert_eq!(
		subscription(app, &ana_org, As::Session(&ana)).await["plan"],
		"team"
	);

	// 2. `redeem_cloud_invite` (`cloud_grants`, `ensure_in_tx`, redemptions):
	// concurrent redemptions by the same uninvited person all succeed and
	// consume one use.
	let (code, invite) = issue(
		app,
		&ops,
		json!({ "plan": "team", "plan_days": 30, "max_uses": 10 }),
	)
	.await;
	let invite_id = invite["id"].as_str().expect("id").to_owned();
	let bob = app.sign_in("bob@example.com").await;
	let bob_races = (0..8).map(|_| {
		app.call(
			"redeem_cloud_invite",
			json!({ "code": code }),
			As::Session(&bob),
		)
	});
	let mut bob_slugs = Vec::new();

	for answer in futures::future::join_all(bob_races).await {
		let json = answer.expect(200).json();
		bob_slugs.push(json["slug"].as_str().expect("slug").to_owned());
	}

	assert!(bob_slugs.iter().all(|slug| slug == &bob_slugs[0]));
	assert_eq!(uses(app, &invite_id).await, 1);
	let bob_account = leptoskit_db::Id::from_uuid(
		app.account(As::Session(&bob))
			.await
			.parse()
			.expect("account uuid"),
	);
	assert_eq!(
		CloudAdmission::query()
			.filter(|row| row.account_id.eq(bob_account) & row.admitted_at.is_not_null())
			.count(&app.system())
			.await
			.expect("admissions"),
		1
	);

	// 3. `personal::ensure_in_tx` slug collision across two distinct people
	// sharing an email local part: both succeed with distinct slugs.
	let sam1 = app.sign_in("sam@one.example.com").await;
	let sam2 = app.sign_in("sam@two.example.com").await;
	let (r1, r2) = tokio::join!(
		app.call(
			"redeem_cloud_invite",
			json!({ "code": code }),
			As::Session(&sam1)
		),
		app.call(
			"redeem_cloud_invite",
			json!({ "code": code }),
			As::Session(&sam2)
		),
	);
	let slug1 = r1.expect(200).json()["slug"]
		.as_str()
		.expect("slug")
		.to_owned();
	let slug2 = r2.expect(200).json()["slug"]
		.as_str()
		.expect("slug")
		.to_owned();
	assert_ne!(slug1, slug2);
	assert_eq!(uses(app, &invite_id).await, 3);

	// 4. Concurrent redemptions by an already-admitted person on `hobby`
	// racing on the redemptions table & `plans::put`: all succeed and
	// consume one use. On Postgres, also force deterministic unique-key
	// collisions on `organizations(slug)`, `cloud_admissions(account_id)`, and
	// `cloud_invite_redemptions(invite_id, account_id)`.
	if app.system().dialect() == leptoskit_db::Dialect::Postgres {
		// Deterministic `personal::ensure_in_tx` slug collision.
		let zoe = app.sign_in("zoe@example.com").await;
		let squatter = app.account_id("squatter@example.com").await;
		let blocker = app.system().begin().await.expect("begin slug blocker");
		super::make_org(&blocker, "zoe", "hobby", squatter).await;
		let redeem_zoe = app.call(
			"redeem_cloud_invite",
			json!({ "code": plain }),
			As::Session(&zoe),
		);
		let commit_slug = async {
			tokio::time::sleep(std::time::Duration::from_millis(80)).await;
			blocker.commit().await.expect("commit slug blocker");
		};
		let (zoe_answer, ()) = tokio::join!(redeem_zoe, commit_slug);

		let zoe_slug = zoe_answer.expect(200).json()["slug"]
			.as_str()
			.expect("slug")
			.to_owned();
		assert_eq!(zoe_slug, "zoe-2", "retry must advance past raced slug");

		// Deterministic `cloud_admissions(account_id)` collision in
		// `redeem_cloud_invite`.
		let uma = app.sign_in("uma@example.com").await;
		let uma_id: leptoskit_db::Id<leptoskit_auth::Account> = leptoskit_db::Id::from_uuid(
			app.account(As::Session(&uma))
				.await
				.parse()
				.expect("uma uuid"),
		);
		let blocker = app.system().begin().await.expect("begin admission blocker");
		leptoskit_cloud::tables::NewCloudAdmission {
			account_id: uma_id,
			email: None,
			waitlist_joined_at: None,
			admitted_at: Some(leptoskit_db::now()),
			admitted_by: None,
		}
		.insert(&blocker)
		.await
		.expect("insert cloud_admission blocker");
		let redeem_uma = app.call(
			"redeem_cloud_invite",
			json!({ "code": plain }),
			As::Session(&uma),
		);
		let commit_grant = async {
			tokio::time::sleep(std::time::Duration::from_millis(80)).await;
			blocker.commit().await.expect("commit grant blocker");
		};
		let (uma_answer, ()) = tokio::join!(redeem_uma, commit_grant);
		uma_answer.expect(200);

		// Deterministic `cloud_invite_redemptions(invite_id, account_id)`
		// collision.
		let leo = app.sign_in("leo@example.com").await;
		let leo_id: leptoskit_db::Id<leptoskit_auth::Account> = leptoskit_db::Id::from_uuid(
			app.account(As::Session(&leo))
				.await
				.parse()
				.expect("leo uuid"),
		);
		let leo_org = app
			.call(
				"redeem_cloud_invite",
				json!({ "code": plain }),
				As::Session(&leo),
			)
			.await
			.expect(200)
			.json()["slug"]
			.as_str()
			.expect("slug")
			.to_owned();
		app.call(
			"revoke_plan_grant",
			json!({ "organization": leo_org }),
			As::Session(&ops),
		)
		.await
		.expect(200);
		let code_id =
			leptoskit_db::Id::<CloudInvite>::from_uuid(invite_id.parse().expect("invite uuid"));
		let uses_before = uses(app, &invite_id).await;
		let blocker = app
			.system()
			.begin()
			.await
			.expect("begin redemption blocker");

		leptoskit_cloud::tables::NewCloudInviteRedemption {
			invite_id: code_id,
			account_id: leo_id,
		}
		.insert(&blocker)
		.await
		.expect("insert redemption blocker");
		let redeem_leo = app.call(
			"redeem_cloud_invite",
			json!({ "code": code }),
			As::Session(&leo),
		);
		let commit_redemption = async {
			tokio::time::sleep(std::time::Duration::from_millis(80)).await;
			blocker.commit().await.expect("commit redemption blocker");
		};
		let (leo_answer, ()) = tokio::join!(redeem_leo, commit_redemption);
		leo_answer.expect(200);
		assert_eq!(uses(app, &invite_id).await, uses_before);
	}

	let carol = app.sign_in("carol@example.com").await;
	let carol_org = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": plain }),
			As::Session(&carol),
		)
		.await
		.expect(200)
		.json()["slug"]
		.as_str()
		.expect("slug")
		.to_owned();
	app.call(
		"revoke_plan_grant",
		json!({ "organization": carol_org }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	let carol_races = (0..4).map(|_| {
		app.call(
			"redeem_cloud_invite",
			json!({ "code": code }),
			As::Session(&carol),
		)
	});

	for answer in futures::future::join_all(carol_races).await {
		answer.expect(200);
	}

	assert_eq!(uses(app, &invite_id).await, 4);

	// 5. Real conflicts such as `slug_taken` are not swallowed.
	let (a, b) = tokio::join!(
		app.call(
			"create_organization",
			json!({ "slug": "shared-slug", "name": "One" }),
			As::Session(&ops)
		),
		app.call(
			"create_organization",
			json!({ "slug": "shared-slug", "name": "Two" }),
			As::Session(&ana)
		),
	);
	let statuses = [a.status, b.status];
	assert!(statuses.contains(&200), "{statuses:?}");
	let loser = if a.status == 200 { b } else { a };
	loser.refused(409, "slug_taken");
}

/// [`granting`] with a sweeper that handles one row of a kind per batch.
pub fn granting_a_row_a_batch(till: &Till) -> impl FnOnce(&mut ControlConfig) + use<> {
	let granting = granting(till);
	move |config| {
		granting(config);
		config.shipping.sweep_batch = 1;
	}
}

/// [`metered_granting_and_solana`] over a catalogue where `team`, the
/// trial's plan, allows sixty Linux build minutes and `pro`, sold on both
/// rails, ten; every new personal organisation starts on a thirty-day
/// `team` trial.
pub fn metered_trial_and_solana(
	till: &Till,
	solana: &SolanaTestCluster,
) -> impl FnOnce(&mut ControlConfig) + use<> {
	let metered = metered_granting_and_solana(till, solana);
	move |config| {
		metered(config);
		config.catalogue = Some(
			leptoskit_cloud::server::catalogue_from_json(
				r#"{
					"currency": "usd",
					"plans": [
						{ "id": "hobby", "name": "Hobby", "monthly": 0 },
						{
							"id": "pro", "name": "Pro", "monthly": 2000, "included_usage": 20,
							"allowances": { "build_minutes_linux": 10 },
							"spend_cap": 50
						},
						{
							"id": "team", "name": "Team", "monthly": 5000, "included_usage": 20,
							"allowances": { "build_minutes_linux": 60 },
							"spend_cap": 500
						}
					],
					"meters": {
						"build_minutes_linux": { "minor": 10 },
						"compute_seconds_xs": { "minor": 0 }
					}
				}"#,
			)
			.expect("a trial catalogue"),
		);
		config.trial = Some(Trial {
			plan: "team".to_owned(),
			days: 30,
		});
	}
}

/// Metered Stripe exports beside Solana Subscriptions that don't meter
/// overage, over [`metered_catalogue`].
pub fn metered_stripe_and_fixed_solana(
	till: &Till,
	solana: &SolanaTestCluster,
) -> impl FnOnce(&mut ControlConfig) + use<> {
	let metered = metered_granting_and_solana(till, solana);
	let fixed = solana.config_with_overages(false);
	move |config| {
		metered(config);
		config.solana_payments = Some(fixed);
	}
}

/// Has `organization`'s Solana subscriber `byte` subscribe to `pro`, as
/// `person`.
async fn subscribe_on_solana(
	app: &App,
	solana: &SolanaTestCluster,
	person: &str,
	organization: &str,
	byte: u8,
) {
	let subscriber = SolanaAddress::from_bytes([byte; 32]);
	solana.seed_subscription_with_pulled(subscriber, solana.amount * 2, 0, 0);
	app.call(
		"solana_subscription_verify",
		json!({
			"organization": organization,
			"plan": "pro",
			"subscriber": subscriber.to_string(),
		}),
		As::Session(person),
	)
	.await
	.expect(200);
}

/// Records `minutes` of Linux builds this month on a new project of
/// `organization`, made by `person`.
async fn built_this_month(app: &App, person: &str, organization: &str, minutes: i64) {
	app.project(As::Session(person), organization, "notes")
		.await;
	let organization_id = self::organization(app, organization).await.id;
	let project = leptoskit_cloud::tables::Project::query()
		.filter(|row| row.organization_id.eq(organization_id) & row.slug.eq("notes"))
		.one(&app.system())
		.await
		.expect("the project");
	leptoskit_cloud::tables::NewUsageTotal {
		organization_id,
		project_id: project.id,
		period: leptoskit_db::now().format("%Y-%m").to_string(),
		meter: "build_minutes_linux".to_owned(),
		quantity: minutes,
	}
	.insert(&app.system())
	.await
	.expect("this month's builds");
}

/// A grant past its date decides nothing from the moment it ends, before
/// the sweeper has ended it: `subscription` and `usage` answer the plan
/// the organisation falls back to, and a deploy that plan doesn't allow is
/// refused. The refusal keeps nothing, so the sweeper still ends the grant,
/// once.
pub async fn an_ended_grant_decides_nothing_before_it_is_swept(app: &App) {
	let shop = Shop::open(app).await;
	let (org, ana, ops) = (shop.org.as_str(), shop.as_ana(), shop.as_ops());
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "pro", "days": 1 }),
		ops,
	)
	.await
	.expect(200);
	// An always-on `m` replica: more than `hobby` allows.
	let deploy_oversized = |digest: String| {
		app.call(
			"deploy",
			json!({
				"organization": org,
				"project": "notes",
				"environment": "production",
				"source": { "kind": "upload", "archive": digest },
				"config": {
					"cloud": { "environments": { "production": {
						"size": "m", "min": 1, "max": 1, "sleep": "never"
					} } },
					"app": { "database": "sqlite" },
				},
				"host": "ana-laptop",
			}),
			ana,
		)
	};
	deploy_oversized(shop.upload(b"oversized").await)
		.await
		.expect(200);
	let build = shop.build.take().await;
	shop.build
		.finish(&build, shipping::built(&build, b"oversized", &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;

	shop.cluster
		.finish(&release, shipping::applied())
		.await
		.expect(200);

	ends_now(app, org).await;
	let summary = subscription(app, org, ana).await;
	assert_eq!(summary["plan"], "hobby", "{summary}");
	assert!(summary.get("grant").is_none(), "{summary}");
	assert_eq!(super::billing::usage(&shop).await["plan"], "hobby");
	let refused = deploy_oversized(shop.upload(b"oversized-again").await).await;
	refused.refused(403, "quota_exceeded");
	assert!(
		refused.message().contains("the Hobby plan"),
		"{}",
		refused.text
	);

	assert_eq!(grants(app).await, 1, "a refused deploy keeps nothing");
	assert_eq!(app.control.sweep().await.expect("a sweep").plan_grants, 1);
	assert_eq!(audited(app, "plan_grant.expire").await, 1);
}

/// A backlog of grants past their date bigger than a sweep's batch is ended
/// by one sweep, before metered export and enforcement read a plan. Run
/// with [`granting_a_row_a_batch`].
pub async fn a_backlog_of_ended_grants_is_ended_in_one_sweep(app: &App) {
	let ops = shipping::operator(app).await;
	let mut organizations = Vec::new();

	for email in ["ana@example.com", "bob@example.com", "cy@example.com"] {
		let person = app.sign_in(email).await;
		let org = app.personal(As::Session(&person)).await;
		app.call(
			"grant_plan",
			json!({ "organization": org, "plan": "team", "days": 1 }),
			As::Session(&ops),
		)
		.await
		.expect(200);
		ends_now(app, &org).await;
		organizations.push(org);
	}

	let swept = app.control.sweep().await.expect("a sweep");
	assert_eq!(swept.plan_grants, 3, "{swept:?}");
	assert_eq!(grants(app).await, 0);
	assert_eq!(audited(app, "plan_grant.expire").await, 3);

	for org in &organizations {
		assert_eq!(organization(app, org).await.plan, "hobby", "{org}");
	}
}

/// Usage inside a trial's allowance is never charged once a subscription
/// starts: fifty build minutes inside the `team` trial's sixty, a `pro`
/// subscription that includes ten started the same month, the trial ending
/// that month, and nothing used since. Neither Stripe nor Solana charges
/// any of it. Run with [`metered_trial_and_solana`].
pub async fn usage_on_a_trial_is_not_charged_once_a_subscription_starts(
	app: &App,
	till: &Till,
	solana: &SolanaTestCluster,
) {
	let ops = shipping::operator(app).await;

	// On Stripe.
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let trial = subscription(app, &org, As::Session(&ana)).await;
	assert_eq!(trial["grant"]["trial"], true, "{trial}");
	built_this_month(app, &ana, &org, 50).await;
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
		"evt_tr_1",
		("sub_tr_1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;
	ends_now(app, &org).await;

	// On Solana.
	let bob = app.sign_in("bob@example.com").await;
	let bob_org = app.personal(As::Session(&bob)).await;
	built_this_month(app, &bob, &bob_org, 50).await;
	subscribe_on_solana(app, solana, &bob, &bob_org, 81).await;
	ends_now(app, &bob_org).await;

	let swept = app.control.sweep().await.expect("a sweep");
	assert_eq!(swept.plan_grants, 2, "{swept:?}");
	assert_eq!(swept.meter_exports, 0, "{swept:?}");
	assert!(
		till.meter_events().is_empty(),
		"a trial's usage must not reach Stripe: {:?}",
		till.meter_events()
	);
	assert_eq!(
		subscription(app, &org, As::Session(&ana)).await["plan"],
		"pro"
	);
	let quoted = quote(app, As::Session(&ops), &bob_org).await;
	assert_eq!(
		(&quoted["plan_slug"], &quoted["overage_amount_minor"]),
		(&json!("pro"), &json!(0)),
		"a trial's usage must not be collectible on Solana: {quoted}"
	);
}

/// A spend cap raised past the plan's own while Stripe meters usage comes
/// down to the plan's cap when the organisation moves to a Solana
/// subscription that doesn't meter it, though a grant keeps it on the same
/// plan throughout. Run with [`metered_stripe_and_fixed_solana`].
pub async fn a_cap_raised_under_metered_stripe_comes_down_on_fixed_solana(
	app: &App,
	till: &Till,
	solana: &SolanaTestCluster,
) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let ops = shipping::operator(app).await;
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "pro" }),
		As::Session(&ops),
	)
	.await
	.expect(200);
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
		"evt_cap_1",
		("sub_cap_1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;
	app.call(
		"set_spend_cap",
		json!({ "organization": org, "cap": 500 }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	assert_eq!(billing_account(app, &org).await.spend_cap, Some(500));

	provider_says(
		app,
		till,
		"evt_cap_2",
		("sub_cap_1", "cus_1"),
		SubscriptionStatus::Canceled,
		subscriptions::PRO_PRICE,
	)
	.await;

	subscribe_on_solana(app, solana, &ana, &org, 91).await;
	assert_eq!(
		subscription(app, &org, As::Session(&ana)).await["plan"],
		"pro"
	);
	assert_eq!(
		billing_account(app, &org).await.spend_cap,
		Some(50),
		"a cap above the plan's own doesn't carry over to a subscription that doesn't meter usage"
	);
}

/// An organisation a subscription pays for never counts toward the free
/// organisation limit, even while it holds a grant of the plan everyone
/// starts on.
pub async fn a_paying_organization_never_counts_as_free(app: &App, till: &Till) {
	let dan = app.sign_in("dan@example.com").await;
	let org = app.personal(As::Session(&dan)).await;
	let ops = shipping::operator(app).await;
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "hobby", "days": 30 }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	app.call(
		"checkout",
		json!({ "organization": org, "plan": "pro" }),
		As::Session(&dan),
	)
	.await
	.expect(200);
	provider_says(
		app,
		till,
		"evt_free_1",
		("sub_free_1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;
	assert_eq!(
		subscription(app, &org, As::Session(&dan)).await["plan"],
		"hobby"
	);

	// `hobby` allows two unpaid organisations, and the personal one is paid.
	let create = |slug: &'static str| {
		app.call(
			"create_organization",
			json!({ "slug": slug, "name": slug }),
			As::Session(&dan),
		)
	};
	create("dans-team").await.expect(200);
	create("dans-third").await.expect(200);
	create("dans-fourth").await.refused(403, "quota_exceeded");
}

/// Granting a plan in place of a grant past its date that the sweeper
/// hasn't ended ends it as the sweeper would, with one `plan_grant.expire`
/// entry, and leaves the sweeper nothing to end.
pub async fn replacing_an_ended_grant_records_its_expiry_once(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let ops = shipping::operator(app).await;
	let grant = |plan: &str, days: u32| {
		app.call(
			"grant_plan",
			json!({ "organization": org, "plan": plan, "days": days }),
			As::Session(&ops),
		)
	};
	grant("team", 1).await.expect(200);
	ends_now(app, &org).await;
	grant("pro", 30).await.expect(200);

	assert_eq!(audited(app, "plan_grant.expire").await, 1);
	assert_eq!(grants(app).await, 1);
	let summary = subscription(app, &org, As::Session(&ana)).await;
	assert_eq!(
		(&summary["plan"], &summary["grant"]["plan"]),
		(&json!("pro"), &json!("pro")),
		"{summary}"
	);
	assert_eq!(app.control.sweep().await.expect("a sweep").plan_grants, 0);
	assert_eq!(audited(app, "plan_grant.expire").await, 1);
}

/// A Solana subscription whose recorded `subscribed_plan` was cleared is
/// restored by the sweeper from the on-chain delegation's plan. Run with
/// [`metered_granting_and_solana`].
pub async fn the_sweeper_puts_right_a_plan_an_earlier_release_wrote(
	app: &App,
	_till: &Till,
	solana: &SolanaTestCluster,
) {
	// A Solana subscription whose plan was never recorded, its organisation
	// since settled where everyone starts.
	let cy = app.sign_in("cy@example.com").await;
	let cy_org = app.personal(As::Session(&cy)).await;
	subscribe_on_solana(app, solana, &cy, &cy_org, 99).await;
	let changed = audited(app, "billing.solana_plan_changed").await;
	let mut unrecorded = billing_account(app, &cy_org).await;
	unrecorded.subscribed_plan = None;
	unrecorded
		.save(&app.system())
		.await
		.expect("an unrecorded plan");
	let cy_id = organization(app, &cy_org).await.id;

	super::set_plan(&app.system(), cy_id, "hobby").await;

	app.control.sweep().await.expect("a sweep");

	assert_eq!(
		billing_account(app, &cy_org)
			.await
			.subscribed_plan
			.as_deref(),
		Some("pro"),
		"{cy_org}"
	);
	assert_eq!(organization(app, &cy_org).await.plan, "pro", "{cy_org}");
	assert_eq!(
		audited(app, "billing.solana_plan_changed").await,
		changed + 1
	);
}

/// The months the organisation `slug` is recorded as holding a grant in,
/// in order.
async fn months_of(app: &App, slug: &str) -> Vec<String> {
	let id = organization(app, slug).await.id;
	let mut months: Vec<String> = GrantMonth::query()
		.filter(|row| row.organization_id.eq(id))
		.all(&app.system())
		.await
		.expect("the months with a grant in them")
		.into_iter()
		.map(|row| row.month)
		.collect();
	months.sort();
	months
}

/// The month before the one that is running, as `YYYY-MM`.
fn last_month() -> String {
	use chrono::Datelike as _;

	let now = leptoskit_db::now();
	let first = now
		.date_naive()
		.with_day(1)
		.expect("the first of the month");
	(first - chrono::TimeDelta::days(1))
		.format("%Y-%m")
		.to_string()
}

/// Every sweep records the month that is running for every live grant,
/// once however often it sweeps, so a grant put in an earlier month is
/// recorded for this one too. When the grant ends, every month it was held
/// in is recorded, and the records stay.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn the_months_a_grant_is_held_in_are_recorded(app: &App) {
	let ops = shipping::operator(app).await;
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let this_month = leptoskit_db::now().format("%Y-%m").to_string();

	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "team", "days": 30 }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	assert_eq!(
		months_of(app, &org).await,
		std::slice::from_ref(&this_month)
	);

	// A grant put last month, with only last month written.
	let id = organization(app, &org).await.id;
	let began = {
		use chrono::Datelike as _;

		let now = leptoskit_db::now();
		now.with_day(1).expect("the first of the month") - chrono::TimeDelta::days(1)
	};
	PlanGrant::update()
		.filter(|row| row.organization_id.eq(id))
		.set(|row| row.created_at, began)
		.run(&app.system())
		.await
		.expect("a grant put last month");
	GrantMonth::update()
		.filter(|row| row.organization_id.eq(id))
		.set(|row| row.month, last_month())
		.run(&app.system())
		.await
		.expect("only last month written");

	app.control.sweep().await.expect("a sweep");
	assert_eq!(
		months_of(app, &org).await,
		[last_month(), this_month.clone()]
	);
	app.control.sweep().await.expect("another sweep");
	assert_eq!(
		months_of(app, &org).await,
		[last_month(), this_month.clone()]
	);

	// Without either row, ending it records both.
	for row in GrantMonth::query()
		.filter(|row| row.organization_id.eq(id))
		.all(&app.system())
		.await
		.expect("the months")
	{
		row.destroy(&app.system()).await.expect("forget a month");
	}
	app.call(
		"revoke_plan_grant",
		json!({ "organization": org }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	assert_eq!(grants(app).await, 0);
	assert_eq!(
		months_of(app, &org).await,
		[last_month(), this_month.clone()]
	);
	app.control.sweep().await.expect("a sweep after it ended");
	assert_eq!(months_of(app, &org).await, [last_month(), this_month]);
}

/// The placement of the one environment there is.
async fn placement(app: &App) -> Placement {
	Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists")
}

/// Enforcement decides again, in the transaction that queues a sleep or a
/// wake, by the plan in force then. A sleep decided once a grant ended is
/// not queued while a grant lives, and a wake decided while a grant lived
/// is not queued once it has ended: an environment over what the plan it
/// falls back to allows stays asleep. Run with
/// [`granting_with_scale_limits`].
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn enforcement_decides_again_when_it_queues(app: &App) {
	let shop = Shop::open(app).await;
	let (org, ana, ops) = (shop.org.as_str(), shop.as_ana(), shop.as_ops());
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "pro", "days": 1 }),
		ops,
	)
	.await
	.expect(200);
	app.call(
		"update_environment",
		json!({
			"organization": org,
			"project": "notes",
			"environment": "production",
			"revision": 0,
			"scale": {
				"app": { "size": "m", "min": 2, "max": 4, "sleep": "never" },
				"services": {},
			},
		}),
		ana,
	)
	.await
	.expect(200);
	ship_after(&shop, b"decided-again", 30).await;
	let id = placement(app).await.id.uuid();

	// The grant lives: nothing is put to sleep.
	assert!(!app.control.suspend_placement(id).await.expect("a sleep"));
	assert_eq!(placement(app).await.suspended_reason, None);
	assert!(shop.cluster.claim().await.is_none());

	// It ended: the environment is over `hobby`'s limits and sleeps.
	ends_now(app, org).await;
	assert!(app.control.suspend_placement(id).await.expect("a sleep"));
	assert_eq!(
		placement(app).await.suspended_reason.as_deref(),
		Some("plan_limit_exceeded")
	);
	let sleep = shop.cluster.take().await;
	assert_eq!(sleep["input"]["kind"], "suspend_environment");
	shop.cluster
		.finish(
			&sleep,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	// A wake decided while the grant lived, its step run once it has
	// ended, before any sweep: nothing wakes.
	assert!(!app.control.resume_placement(id).await.expect("a wake"));
	assert_eq!(
		placement(app).await.suspended_reason.as_deref(),
		Some("plan_limit_exceeded")
	);
	assert!(shop.cluster.claim().await.is_none());

	// With a grant live again, the same step wakes it.
	ends_in(app, org, chrono::TimeDelta::days(1)).await;
	assert!(app.control.resume_placement(id).await.expect("a wake"));
	let wake = shop.cluster.take().await;
	assert_eq!(wake["input"]["kind"], "release");
	shop.cluster
		.finish(&wake, shipping::applied())
		.await
		.expect(200);
	assert_eq!(placement(app).await.suspended_reason, None);
}

/// A control plane that starts asks the provider about every running Stripe
/// subscription, once, before its first metered export. A change of plan
/// whose event never came, with the organisation settled on the plan it
/// was paying for, is caught at start: the organisation is settled on the
/// plan it pays for now, and the export that follows charges that plan's
/// overage. Run with [`metered_granting_and_solana`].
pub async fn a_control_plane_asks_about_every_subscription_before_it_exports(
	app: &App,
	till: &Till,
	solana: &SolanaTestCluster,
) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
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
		"evt_start_1",
		("sub_start_1", "cus_1"),
		SubscriptionStatus::Active,
		subscriptions::PRO_PRICE,
	)
	.await;
	// The change to `team` whose event never came: what the subscription
	// pays for and the organisation's plan agree, on `pro`.
	till.subscribe(
		"sub_start_1",
		"cus_1",
		SubscriptionStatus::Active,
		subscriptions::TEAM_PRICE,
	);
	built_this_month(app, &ana, &org, 5).await;
	assert_eq!(
		billing_account(app, &org).await.subscribed_plan.as_deref(),
		Some("pro")
	);
	assert_eq!(organization(app, &org).await.plan, "pro");

	// A new release starts on the same database, and sweeps.
	let started = super::app_with(app.db.clone(), metered_granting_and_solana(till, solana)).await;
	started.control.sweep().await.expect("a sweep");

	assert_eq!(
		billing_account(app, &org).await.subscribed_plan.as_deref(),
		Some("team")
	);
	assert_eq!(organization(app, &org).await.plan, "team");
	// `team` includes no build minutes: all five are charged, never the
	// three past `pro`'s two.
	let events = till.meter_events();
	assert!(!events.is_empty(), "an export");

	for event in &events {
		assert!(event.identifier.ends_with(":5"), "{events:?}");
		assert_eq!(event.value, 5, "{events:?}");
	}
}

/// What the usage report says about `organization`, as `person` asks:
/// its plan, the plan's charge, the total, and usage beyond the plan.
async fn charged(app: &App, person: &str, organization: &str) -> Value {
	let report = app
		.call(
			"usage",
			json!({ "organization": organization }),
			As::Session(person),
		)
		.await
		.expect(200)
		.json();
	let cost = &report["cost"];
	json!([
		report["plan"],
		cost["plan_price"],
		cost["total"],
		cost["over"]
	])
}

/// Has `person` check out `plan` for `organization`, and the provider say
/// `id`, of `customer`, is active on `price`, as the event `event`.
async fn subscribes(
	app: &App,
	till: &Till,
	(person, organization): (&str, &str),
	plan: &str,
	event: &str,
	ids: (&str, &str),
	price: &str,
) {
	app.call(
		"checkout",
		json!({ "organization": organization, "plan": plan }),
		As::Session(person),
	)
	.await
	.expect(200);
	provider_says(app, till, event, ids, SubscriptionStatus::Active, price).await;
}

/// For [`the_usage_report_charges_only_what_is_paid`]: an ordinary
/// subscriber (without metered billing enabled) and an ordinary `hobby`
/// organisation keep cap usage in `over` without billing unbillable overage in
/// `total`.
async fn ordinary_ones_are_reported_as_before(app: &App, till: &Till) {
	// Bob pays for `pro`, with no grant and no Stripe metered billing
	// configured: `pro`'s price is charged, cap usage `over` is 10, and
	// `total` is `pro`'s price alone.
	let bob = app.sign_in("bob@example.com").await;
	let bob_org = app.personal(As::Session(&bob)).await;
	subscribes(
		app,
		till,
		(&bob, &bob_org),
		"pro",
		"evt_charged_3",
		("sub_paying", "cus_2"),
		subscriptions::PRO_PRICE,
	)
	.await;
	built_this_month(app, &bob, &bob_org, 3).await;
	assert_eq!(
		charged(app, &bob, &bob_org).await,
		json!(["pro", 2000, 2000, 10])
	);

	// Cy is on `hobby`: free, with two minutes allowed, so cap usage `over` is
	// 10 while `total` stays 0 because `hobby` never bills overage.
	let cy = app.sign_in("cy@example.com").await;
	let cy_org = app.personal(As::Session(&cy)).await;
	built_this_month(app, &cy, &cy_org, 3).await;
	assert_eq!(charged(app, &cy, &cy_org).await, json!(["hobby", 0, 0, 10]));
}

/// The usage report's plan charge is the one in force, and `total` reflects
/// what is actually billed rather than adding unbillable overage: on a granted
/// priced plan nothing pays for, the plan and total cost nothing; on a plan
/// granted by agreement, it has no price; with a subscription beside a grant of
/// another plan, the subscribed plan's price is charged (R1) while R2 waives
/// new overage. Cap usage stays in `over` throughout.
pub async fn the_usage_report_charges_only_what_is_paid(app: &App, till: &Till) {
	let ops = shipping::operator(app).await;
	let grant = async |organization: &str, plan: &str| {
		app.call(
			"grant_plan",
			json!({ "organization": organization, "plan": plan }),
			As::Session(&ops),
		)
		.await
		.expect(200);
	};

	// Ana is granted `pro`, and nothing pays. Three Linux build minutes at
	// ten each: thirty, ten past the twenty `pro` includes (`over = 10`),
	// while nothing is billed (`total = 0`).
	let ana = app.sign_in("ana@example.com").await;
	let ana_org = app.personal(As::Session(&ana)).await;
	grant(&ana_org, "pro").await;
	built_this_month(app, &ana, &ana_org, 3).await;
	assert_eq!(charged(app, &ana, &ana_org).await, json!(["pro", 0, 0, 10]));

	// Ana subscribes to `team` while the grant of `pro` lasts: `team`'s
	// price is charged (R1) and new overage is waived in the grant month (R2).
	let charged_ids = ("sub_charged", "cus_1");
	subscribes(
		app,
		till,
		(&ana, &ana_org),
		"team",
		"evt_charged_1",
		charged_ids,
		subscriptions::TEAM_PRICE,
	)
	.await;
	assert_eq!(
		charged(app, &ana, &ana_org).await,
		json!(["pro", 5000, 5000, 10])
	);

	// The subscription ends, and Ana is granted `staff`, priced by
	// agreement: no plan price, `over = 30` as cap usage, `total = 0`.
	provider_says(
		app,
		till,
		"evt_charged_2",
		charged_ids,
		SubscriptionStatus::Canceled,
		subscriptions::TEAM_PRICE,
	)
	.await;
	grant(&ana_org, "staff").await;
	assert_eq!(
		charged(app, &ana, &ana_org).await,
		json!(["staff", null, 0, 30])
	);

	ordinary_ones_are_reported_as_before(app, till).await;
}

/// [`SolanaTestCluster`]'s cluster, holding the next check of a blockhash
/// once [`HeldRpc::hold`] is called until [`HeldRpc::release`]: a
/// reservation waiting on the chain while something else happens.
#[derive(Debug)]
pub struct HeldRpc {
	cluster: Arc<FakeSolanaRpc>,
	holding: AtomicBool,
	reached: tokio::sync::Notify,
	released: tokio::sync::Notify,
}

impl HeldRpc {
	pub fn new(solana: &SolanaTestCluster) -> Arc<Self> {
		Arc::new(Self {
			cluster: Arc::clone(&solana.rpc),
			holding: AtomicBool::new(false),
			reached: tokio::sync::Notify::new(),
			released: tokio::sync::Notify::new(),
		})
	}

	/// Holds the next check of a blockhash.
	fn hold(&self) {
		self.holding.store(true, Ordering::SeqCst);
	}

	/// Once a check is held.
	async fn reached(&self) {
		self.reached.notified().await;
	}

	/// Lets the held check go on.
	fn release(&self) {
		self.released.notify_one();
	}
}

impl SolanaRpc for HeldRpc {
	fn finalized_blockhash<'a>(&'a self, hash: &'a str, min_slot: u64) -> Call<'a, (bool, u64)> {
		Box::pin(async move {
			if self.holding.swap(false, Ordering::SeqCst) {
				self.reached.notify_one();
				self.released.notified().await;
			}

			self.cluster.finalized_blockhash(hash, min_slot).await
		})
	}

	fn signature_absent_since<'a>(
		&'a self,
		signature: &'a str,
		first_slot: u64,
		expired_slot: u64,
	) -> Call<'a, bool> {
		self.cluster
			.signature_absent_since(signature, first_slot, expired_slot)
	}

	fn get_finalized_transaction<'a>(
		&'a self,
		signature: &'a str,
	) -> Call<'a, Option<FinalizedTransaction>> {
		self.cluster.get_finalized_transaction(signature)
	}

	fn get_account<'a>(&'a self, address: &'a SolanaAddress) -> Call<'a, Option<RpcAccount>> {
		self.cluster.get_account(address)
	}

	fn get_multiple_accounts<'a>(
		&'a self,
		addresses: &'a [SolanaAddress],
	) -> Call<'a, Vec<Option<RpcAccount>>> {
		self.cluster.get_multiple_accounts(addresses)
	}

	fn get_latest_blockhash(&self) -> Call<'_, String> {
		self.cluster.get_latest_blockhash()
	}

	fn send_transaction<'a>(&'a self, tx_base64: &'a str) -> Call<'a, String> {
		self.cluster.send_transaction(tx_base64)
	}
}

/// [`metered_granting_and_solana`], reaching the Solana cluster through
/// `held`.
pub fn metered_granting_and_held_solana(
	till: &Till,
	solana: &SolanaTestCluster,
	held: &Arc<HeldRpc>,
) -> impl FnOnce(&mut ControlConfig) + use<> {
	let metered = metered_granting_and_solana(till, solana);
	let held = Arc::clone(held);
	move |config| {
		metered(config);

		if let Some(solana) = config.solana_payments.as_mut() {
			solana.rpc = held;
		}
	}
}

/// A Solana collection reserved from a quote with overage in it. While the
/// reservation waits on the chain, the delegation lapses, a sync records
/// it, and an operator grants the organisation a plan: the month now has a
/// grant in it, so no overage is owed for it (R2). The reservation is
/// refused as a stale quote is, and nothing is reserved. Run with
/// [`metered_granting_and_held_solana`].
pub async fn a_grant_put_while_a_reservation_waits_makes_its_quote_stale(
	app: &App,
	solana: &SolanaTestCluster,
	held: &HeldRpc,
) {
	let ops = shipping::operator(app).await;
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	subscribe_on_solana(app, solana, &ana, &org, 81).await;
	// Five Linux build minutes, three past the two `pro` allows: thirty,
	// ten past the twenty it includes.
	built_this_month(app, &ana, &org, 5).await;
	let quoted = quote(app, As::Session(&ops), &org).await;
	assert_eq!(quoted["overage_amount_minor"], 10, "{quoted}");
	let fingerprint = serde_json::from_value::<CollectibleSolanaSubscription>(quoted.clone())
		.expect("a quote")
		.fingerprint()
		.expect("its fingerprint");

	let reservation = json!({
		"organization_id": quoted["organization_id"],
		"quote_fingerprint": fingerprint,
		"attempt": {
			"billing_period": quoted["billing_period"],
			"tx_signature": leptoskit_db::base58::encode(&[82; 64]),
			"blockhash": SolanaAddress::from_bytes([7; 32]).to_string(),
			"amount_atomic": quoted["total_due_atomic"],
			"overage_minor": quoted["overage_amount_minor"],
		},
	});

	held.hold();
	let (reserved, ()) = tokio::join!(
		app.call("reserve_solana_collection", reservation, As::Session(&ops)),
		async {
			tokio::time::timeout(std::time::Duration::from_secs(60), held.reached())
				.await
				.expect("the reservation waits on the chain");
			// The delegation lapsed, and a sync recorded it: nothing pays.
			let id = organization(app, &org).await.id;
			BillingAccount::update()
				.filter(|row| row.organization_id.eq(id))
				.set(
					|row| row.status,
					Some(SubscriptionStatus::Canceled.code().to_owned()),
				)
				.run(&app.system())
				.await
				.expect("the lapse recorded");
			app.call(
				"grant_plan",
				json!({ "organization": org, "plan": "staff" }),
				As::Session(&ops),
			)
			.await
			.expect(200);
			held.release();
		},
	);
	reserved.refused(409, "stale_collection_quote");
	assert_eq!(
		CollectionAttempt::query()
			.count(&app.system())
			.await
			.expect("reservations"),
		0
	);
}

/// Every sweep records the month that is running for each live grant made
/// by the time it read: one whose row was made after that, as a grant put
/// just after midnight is to a sweep that read the time just before, isn't
/// counted for that month. Once made by then, it is.
pub async fn a_sweep_records_only_grants_made_by_the_time_it_read(app: &App) {
	let ops = shipping::operator(app).await;
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let this_month = leptoskit_db::now().format("%Y-%m").to_string();
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "team", "days": 30 }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	let id = organization(app, &org).await.id;
	GrantMonth::query()
		.filter(|row| row.organization_id.eq(id))
		.delete(&app.system())
		.await
		.expect("the put's month forgotten");
	let made = async |at: leptoskit_db::Timestamp| {
		PlanGrant::update()
			.filter(|row| row.organization_id.eq(id))
			.set(|row| row.created_at, at)
			.run(&app.system())
			.await
			.expect("when the grant was made");
	};

	made(leptoskit_db::now() + chrono::TimeDelta::hours(1)).await;
	app.control.sweep().await.expect("a sweep");
	assert_eq!(months_of(app, &org).await, Vec::<String>::new());

	made(leptoskit_db::now() - chrono::TimeDelta::minutes(1)).await;
	app.control.sweep().await.expect("a sweep");
	assert_eq!(months_of(app, &org).await, [this_month]);
}
