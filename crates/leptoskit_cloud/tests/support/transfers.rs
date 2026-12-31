//! Moving a project to another organisation, run on SQLite (`control.rs`)
//! and Postgres (`postgres.rs`): what moves with it and what keeps running,
//! what stops, who may, and what refuses it.

use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::NotificationTenant;
use leptoskit_cloud::tables::UsageTotal;
use leptoskit_cloud_runtime::EnvironmentRef;
use serde_json::Value;
use serde_json::json;

use super::Answer;
use super::App;
use super::As;
use super::backups;
use super::databases::place;
use super::domains;
use super::notifications;
use super::shipping::Shop;
use super::shipping::applied;
use super::shipping::built;

/// Makes the organisation `slug`, owned by `owner`.
async fn organization(app: &App, owner: &str, slug: &str) {
	app.call(
		"create_organization",
		json!({ "slug": slug, "name": slug }),
		As::Session(owner),
	)
	.await
	.expect(200);
}

/// Transfers `project` from `from` to `to` as `caller`.
async fn transfer(app: &App, caller: As<'_>, from: &str, project: &str, to: &str) -> Answer {
	app.call(
		"transfer_project",
		json!({ "organization": from, "project": project, "to": to, "confirm": project }),
		caller,
	)
	.await
}

/// The projects of `organization` that `who` sees, by slug.
async fn projects(app: &App, who: As<'_>, organization: &str) -> Vec<String> {
	app.call("projects", json!({ "organization": organization }), who)
		.await
		.expect(200)
		.json()
		.as_array()
		.expect("projects")
		.iter()
		.map(|project| project["slug"].as_str().expect("a slug").to_owned())
		.collect()
}

/// The one environment the shop's cluster is told it runs.
async fn on_the_cluster(shop: &Shop<'_>) -> EnvironmentRef {
	let listed = shop
		.cluster
		.call("cluster_environments", json!({}))
		.await
		.expect(200)
		.json();
	assert_eq!(listed.as_array().expect("a list").len(), 1, "{listed}");
	serde_json::from_value(listed[0]["environment"].clone()).expect("an environment")
}

/// Deploys `bytes` to production with a database and hosted notifications,
/// and applies it. Returns the release the cluster's worker was given.
async fn ship(shop: &Shop<'_>, bytes: &[u8]) -> Value {
	let digest = shop.upload(bytes).await;
	let mut app = notifications::with_notifications();
	app["database"] = json!("postgres");
	shop.deploy("production", &digest, app).await.expect(200);
	let job = shop.build.take().await;
	shop.build
		.finish(&job, built(&job, bytes, &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	shop.cluster.finish(&release, applied()).await.expect(200);

	release
}

/// The organisations `project` has usage in, by slug, each once.
async fn billed(app: &App, project: &Value) -> Vec<String> {
	let system = app.system();
	let project: uuid::Uuid = serde_json::from_value(project.clone()).expect("an ID");
	let mut slugs = Vec::new();

	for row in UsageTotal::query()
		.filter(|row| row.project_id.eq(leptoskit_db::Id::from_uuid(project)))
		.all(&system)
		.await
		.expect("usage")
	{
		let organization = super::org_by_id(&system, row.organization_id)
			.await
			.expect("the organisation");

		if !slugs.contains(&organization.slug) {
			slugs.push(organization.slug);
		}
	}

	slugs.sort();
	slugs
}

/// A project that runs, with a secret, a database, a backup of it, hosted
/// notifications and a domain, moves to a team's organisation: nothing is
/// asked of the cluster, everything opens where it is now, and the next
/// release runs in the same place with the same values. What let people and
/// programs in before doesn't any more.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_transferred_project_keeps_running(app: &App) {
	const SECRET: &str = "sk_live_moves_with_the_project";

	let mut shop = Shop::open(app).await;
	let ana = shop.ana.clone();
	let ana = As::Session(&ana);
	let personal = shop.org.clone();
	notifications::with_hub(&shop, "eu-one").await;

	let mut secret = place(&shop, "production");
	secret["name"] = json!("API_KEY");
	secret["value"] = json!(SECRET);
	app.call("set_secret", secret, ana).await.expect(200);
	domains::verified(&shop, "notes.example.org").await;
	let first = ship(&shop, b"first").await;
	assert_eq!(first["secrets"]["API_KEY"], SECRET);
	let backup = backups::back_up(&shop, "production", "before").await;
	let web_key = NotificationTenant::query()
		.one(&app.system())
		.await
		.expect("the tenant")
		.web_public_key;

	let secrets = app
		.call("secrets", place(&shop, "production"), ana)
		.await
		.expect(200)
		.json();
	let before = on_the_cluster(&shop).await;

	// Cy works on it alone, Dee is invited to, and a pipeline has a token
	// bound to it and another for everything.
	let cy = app
		.join(ana, &personal, "cy@example.com", "contributor")
		.await;
	app.call(
		"set_project_access",
		json!({
			"organization": personal,
			"project": "notes",
			"person": "cy@example.com",
			"role": "developer",
		}),
		ana,
	)
	.await
	.expect(200);
	assert_eq!(projects(app, As::Session(&cy), &personal).await, ["notes"]);
	app.call(
		"invite_member",
		json!({
			"organization": personal,
			"email": "dee@example.com",
			"role": "contributor",
			"projects": [{ "project": "notes", "role": "viewer" }],
		}),
		ana,
	)
	.await
	.expect(200);
	let (bound, _) = app.token(ana, &personal, &["read"], Some("notes")).await;
	let (unbound, _) = app.token(ana, &personal, &["read"], None).await;

	organization(app, &shop.ana, "acme").await;
	let moved = transfer(app, ana, &personal, "notes", "acme").await;
	let moved = moved.expect(200).json();
	assert_eq!(moved["organization"], "acme");
	assert_eq!(moved["project"]["slug"], "notes");
	assert_eq!(moved["project"]["role"], "admin");
	assert_eq!(moved["revoked_tokens"], 1);
	assert_eq!(moved["removed_roles"], 1);

	// It is Acme's, and not Ana's own any more.
	assert_eq!(projects(app, ana, "acme").await, ["notes"]);
	assert_eq!(projects(app, ana, &personal).await, Vec::<String>::new());
	app.call("database", place(&shop, "production"), ana)
		.await
		.refused(404, "project_not_found");
	"acme".clone_into(&mut shop.org);
	assert_eq!(
		shop.state("production", 1).await,
		json!({ "state": "live" })
	);
	assert_eq!(
		app.call("secrets", place(&shop, "production"), ana)
			.await
			.expect(200)
			.json(),
		secrets,
		"when each was set stays"
	);

	// The cluster has nothing to do: it finds the environment where it was,
	// under the new organisation's name.
	assert!(shop.cluster.claim().await.is_none());
	let after = on_the_cluster(&shop).await;
	assert_eq!(after.namespace(), before.namespace());
	assert_eq!(before.organization.slug, personal);
	assert_eq!(after.organization.slug, "acme");

	// The old ways in are closed.
	assert_eq!(
		projects(app, As::Session(&cy), &personal).await,
		Vec::<String>::new()
	);
	app.call(
		"projects",
		json!({ "organization": "acme" }),
		As::Session(&cy),
	)
	.await
	.refused(404, "organization_not_found");
	app.call(
		"projects",
		json!({ "organization": personal }),
		As::Bearer(&bound),
	)
	.await
	.expect(401);
	assert_eq!(
		projects(app, As::Bearer(&unbound), &personal).await,
		Vec::<String>::new()
	);
	let pending = app
		.call("invitations", json!({ "organization": personal }), ana)
		.await
		.expect(200)
		.json();
	assert_eq!(pending[0]["email"], "dee@example.com");
	assert!(pending[0]["projects"].is_null(), "{pending}");

	// A hub that asks afresh is given what it was: the values open where
	// they are now.
	let hub = notifications::hub(&shop, "eu-one").await;
	let given = notifications::ask(&hub, json!([])).await;
	let (token, address) = notifications::values_of(&first);
	assert_eq!(given["changed"][0]["secrets"]["token"], token.as_str());
	assert_eq!(
		given["changed"][0]["secrets"]["database_url"],
		address.as_str()
	);
	let web_push = &given["changed"][0]["secrets"]["web_push"];
	assert_eq!(web_push["public_key"], json!(web_key));
	assert_eq!(web_push["private_key"].as_str().map(str::len), Some(43));

	// The next release starts with the same values, in the same place, on
	// its domain, and is built from empty caches as Acme's.
	let digest = shop.upload(b"second").await;
	let mut config = notifications::with_notifications();
	config["database"] = json!("postgres");
	shop.deploy("production", &digest, config).await.expect(200);
	let job = shop.build.take().await;
	let acme = super::org(&app.system(), "acme").await;
	assert_eq!(
		job["input"]["tenant"]["organization"],
		json!(acme.id.uuid()),
		"{job}"
	);
	shop.build
		.finish(&job, built(&job, b"second", &[]))
		.await
		.expect(200);

	let second = shop.cluster.take().await;
	shop.cluster.finish(&second, applied()).await.expect(200);
	assert_eq!(second["secrets"], first["secrets"]);
	assert_eq!(second["input"]["database"], first["input"]["database"]);
	let released: EnvironmentRef =
		serde_json::from_value(second["input"]["spec"]["environment"].clone())
			.expect("an environment");
	assert_eq!(released.namespace(), before.namespace());
	assert_eq!(released.organization.slug, "acme");
	assert!(
		second["input"]["spec"]["routes"]
			.as_array()
			.expect("routes")
			.iter()
			.any(|route| route["hostname"] == "notes.example.org"),
		"{second}"
	);

	// What was used before the move stays Ana's own, and what is used from
	// then on is Acme's.
	let mut both = [personal.clone(), "acme".to_owned()];
	both.sort();
	assert_eq!(billed(app, &moved["project"]["id"]).await, both);

	// A backup from before is still there to put back.
	let restore = backups::restore_args(&shop, "production", &backup);
	app.call("restore_backup", restore, ana).await.expect(200);
	let job = shop.cluster.take().await;
	assert_eq!(job["input"]["backup"], backup);

	// Both organisations' logs say it moved, and nothing says the secret.
	let mut said: Vec<String> = AuditEvent::query()
		.filter(|event| event.action.eq("project.transfer"))
		.all(&app.system())
		.await
		.expect("events")
		.into_iter()
		.map(|event| event.target.expect("a target"))
		.collect();
	said.sort();
	assert_eq!(
		said,
		[
			format!("notes from {personal}/notes"),
			"notes to acme/notes; API tokens revoked: 1; roles on it removed: 1".to_owned(),
		]
	);
	assert_eq!(app.find_in_every_table(SECRET).await, Vec::<String>::new());
}

/// Who may move a project, and where to: the owners and admins of where it
/// is, as people, to somewhere they may make projects.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn only_who_runs_both_ends_transfers_a_project(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	let owner = As::Session(&ana);
	organization(app, &ana, "acme").await;
	organization(app, &ana, "labs").await;
	app.project(owner, "acme", "web").await;
	app.project(owner, "labs", "web").await;
	let bob = app.sign_in("bob@example.com").await;
	organization(app, &bob, "bobs").await;

	// It is typed back, goes somewhere else, and somewhere Ana is.
	app.call(
		"transfer_project",
		json!({ "organization": "acme", "project": "web", "to": "labs", "confirm": "acme" }),
		owner,
	)
	.await
	.refused(400, "confirmation_mismatch");
	transfer(app, owner, "acme", "web", "acme")
		.await
		.refused(400, "same_organization");
	transfer(app, owner, "acme", "web", "bobs")
		.await
		.refused(404, "organization_not_found");
	transfer(app, owner, "acme", "gone", "labs")
		.await
		.refused(404, "project_not_found");

	// Neither developing it nor being its admin is enough to give it away.
	let dev = app
		.join(owner, "acme", "dev@example.com", "developer")
		.await;
	organization(app, &dev, "devs").await;
	transfer(app, As::Session(&dev), "acme", "web", "devs")
		.await
		.refused(403, "insufficient_role");
	let cy = app
		.join(owner, "acme", "cy@example.com", "contributor")
		.await;
	organization(app, &cy, "cys").await;
	app.call(
		"set_project_access",
		json!({
			"organization": "acme",
			"project": "web",
			"person": "cy@example.com",
			"role": "admin",
		}),
		owner,
	)
	.await
	.expect(200);
	transfer(app, As::Session(&cy), "acme", "web", "cys")
		.await
		.refused(403, "insufficient_role");

	// Nor is a token, whatever its scopes.
	let (token, _) = app.token(owner, "acme", &["admin", "manage"], None).await;
	transfer(app, As::Bearer(&token), "acme", "web", "labs")
		.await
		.refused(403, "person_required");

	// An admin may, to where they may make projects.
	let lin = app.join(owner, "acme", "lin@example.com", "admin").await;
	app.join(owner, "labs", "lin@example.com", "viewer").await;
	transfer(app, As::Session(&lin), "acme", "web", "labs")
		.await
		.refused(403, "insufficient_role");

	// A slug that is taken there is said with the way on, and a new one is
	// held to the rules of any project's.
	let clash = transfer(app, owner, "acme", "web", "labs").await;
	clash.refused(409, "slug_taken");
	assert!(
		clash.text.contains(
			"lk cloud project transfer web --org acme --to labs --slug <slug> --confirm web"
		),
		"{}",
		clash.text
	);
	let renamed = |slug: &str| {
		app.call(
			"transfer_project",
			json!({
				"organization": "acme",
				"project": "web",
				"to": "labs",
				"slug": slug,
				"confirm": "web",
			}),
			owner,
		)
	};
	renamed("settings").await.refused(400, "invalid_slug");
	let moved = renamed("site").await.expect(200).json();
	assert_eq!(moved["project"]["slug"], "site");
	assert_eq!(projects(app, owner, "labs").await, ["site", "web"]);

	assert_eq!(projects(app, owner, "acme").await, Vec::<String>::new());

	// And back again, to the slug it had.
	app.call(
		"transfer_project",
		json!({
			"organization": "labs",
			"project": "site",
			"to": "acme",
			"slug": "web",
			"confirm": "site",
		}),
		owner,
	)
	.await
	.expect(200);
	assert_eq!(projects(app, owner, "acme").await, ["web"]);
}

/// A project waits for what is under way in it: a build, a release, and
/// anything else a worker was given or is about to be.
pub async fn a_transfer_waits_for_what_is_under_way(app: &App) {
	let shop = Shop::open(app).await;
	organization(app, &shop.ana, "acme").await;
	let digest = shop.upload(b"first").await;
	shop.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await
		.expect(200);
	let refused = || async {
		transfer(app, shop.as_ana(), &shop.org, "notes", "acme")
			.await
			.refused(409, "deployment_in_flight");
	};
	refused().await;
	let job = shop.build.take().await;
	refused().await;

	shop.build
		.finish(&job, built(&job, b"first", &[]))
		.await
		.expect(200);
	refused().await;
	let release = shop.cluster.take().await;
	refused().await;
	shop.cluster.finish(&release, applied()).await.expect(200);

	// Live: it may go, and a rollback finds what it was built from.
	shop.ship("production", b"second", &[]).await;
	transfer(app, shop.as_ana(), &shop.org, "notes", "acme")
		.await
		.expect(200);
	let mut args = json!({
		"organization": "acme",
		"project": "notes",
		"environment": "production",
	});
	args["to"] = json!(1);
	app.call("rollback", args, shop.as_ana()).await.expect(200);
	let rolled = shop.cluster.take().await;
	assert_eq!(
		rolled["input"]["spec"]["processes"][0]["image"],
		release["input"]["spec"]["processes"][0]["image"]
	);
}

/// A project goes only where the plan allows it as it is, so moving it
/// never stops what it runs, and each refusal says what doesn't fit. On a
/// cloud where Hobby allows one small project that sleeps, and Pro more.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_transfer_fits_the_plan_it_goes_to(app: &App) {
	let shop = Shop::open(app).await;
	let (ana, ops) = (shop.as_ana(), shop.as_ops());
	let grant = |organization: &str| {
		app.call(
			"grant_plan",
			json!({ "organization": organization, "plan": "pro", "days": 30 }),
			ops,
		)
	};
	grant(&shop.org).await.expect(200);
	organization(app, &shop.ana, "acme").await;
	domains::verified(&shop, "notes.example.org").await;
	let scale = |revision: Value, app_scale: Value| {
		app.call(
			"update_environment",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
				"revision": revision,
				"scale": { "app": app_scale, "services": {} },
			}),
			ana,
		)
	};
	let big = scale(
		json!(0),
		json!({ "size": "m", "min": 2, "max": 4, "sleep": "never" }),
	)
	.await
	.expect(200)
	.json();

	shop.ship("production", b"big", &[]).await;

	let personal = shop.org.as_str();
	let refused = |why: &'static str| async move {
		let answer = transfer(app, ana, personal, "notes", "acme").await;
		answer.refused(403, "quota_exceeded");
		assert!(answer.text.contains(why), "{}", answer.text);
	};
	refused("lk cloud env update production").await;

	// Brought within Hobby, its domain is one too many.
	let environments = app
		.call(
			"environments",
			json!({ "organization": shop.org, "project": "notes" }),
			ana,
		)
		.await
		.expect(200)
		.json();
	assert_ne!(environments[0]["revision"], big["id"]);
	scale(
		environments[0]["revision"].clone(),
		json!({ "size": "xs", "min": 0, "max": 1, "sleep": "when-idle" }),
	)
	.await
	.expect(200);

	if let Some(release) = shop.cluster.claim().await {
		shop.cluster.finish(&release, applied()).await.expect(200);
	}

	refused("`notes` has 1 custom domain, and the Hobby plan of `acme` allows none").await;

	// And Acme with a project of its own has no room for another.
	app.project(ana, "acme", "web").await;
	refused("project").await;

	// On Pro it all fits, and the sweep that holds everyone to their plan
	// finds nothing to stop. (This cloud has no price for a domain, which
	// stops whoever has one on a granted plan, wherever it is.)
	grant("acme").await.expect(200);
	transfer(app, ana, &shop.org, "notes", "acme")
		.await
		.expect(200);
	app.call(
		"detach_domain",
		json!({
			"organization": "acme",
			"project": "notes",
			"environment": "production",
			"hostname": "notes.example.org",
		}),
		ana,
	)
	.await
	.expect(200);

	if let Some(release) = shop.cluster.claim().await {
		shop.cluster.finish(&release, applied()).await.expect(200);
	}

	let swept = shop.sweep().await;
	assert_eq!(swept.plan_grants, 0, "{swept:?}");
	let asked = shop.cluster.claim().await;
	assert!(asked.is_none(), "nothing was stopped: {asked:?}");
}
