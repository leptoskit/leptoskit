//! Invite-only launch mode scenarios, run on both SQLite (`control.rs`) and
//! Postgres (`postgres.rs`).

use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::CloudInvite;
use leptoskit_cloud::tables::Organization;
use leptoskit_db::Id;
use serde_json::json;
use uuid::Uuid;

use super::App;
use super::As;
use super::shipping;

/// When `invite_only` is enabled, uninvited accounts can sign in and check
/// `whoami` (seeing `admitted: false` without creating a personal
/// organisation), while every other cloud RPC is refused with
/// `invite_required`. Operators are always admitted.
pub async fn invite_only_gates_uninvited_accounts_and_admits_operators(app: &App) {
	let ops = shipping::operator(app).await;

	// Operators are admitted immediately without an invite code.
	let ops_who = app
		.call("whoami", json!({}), As::Session(&ops))
		.await
		.expect(200)
		.json();
	assert_eq!(ops_who["operator"], true, "{ops_who}");
	assert!(ops_who.get("admitted").is_none(), "{ops_who}");
	assert_eq!(
		ops_who["organizations"].as_array().map(Vec::len),
		Some(1),
		"{ops_who}"
	);
	app.call("organizations", json!({}), As::Session(&ops))
		.await
		.expect(200);
	app.call(
		"create_organization",
		json!({ "slug": "ops-team", "name": "Ops Team" }),
		As::Session(&ops),
	)
	.await
	.expect(200);

	// Uninvited accounts see `admitted: false`, get no personal org, and
	// are refused every other operation.
	let uninvited = app.sign_in("uninvited@example.com").await;
	let who = app
		.call("whoami", json!({}), As::Session(&uninvited))
		.await
		.expect(200)
		.json();
	assert_eq!(who["admitted"], false, "{who}");
	assert_eq!(who["organizations"], json!([]), "{who}");

	let personal_count = Organization::query()
		.filter(|row| row.personal_owner.is_not_null())
		.count(&app.system())
		.await
		.expect("count personal orgs");
	assert_eq!(
		personal_count, 1,
		"only the operator should have a personal org"
	);

	app.call("organizations", json!({}), As::Session(&uninvited))
		.await
		.refused(403, "invite_required");
	app.call(
		"create_organization",
		json!({ "slug": "blocked-team", "name": "Blocked" }),
		As::Session(&uninvited),
	)
	.await
	.refused(403, "invite_required");
	app.call("plans", json!({}), As::Session(&uninvited))
		.await
		.refused(403, "invite_required");
}

/// Operators issue single-use and cohort invite codes whose secret is never
/// persisted in any table (including `rpc.receipts` under `Idempotency-Key`);
/// redeeming admits the caller, creates their personal org, is idempotent on
/// retry, and enforces `max_uses`.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "end-to-end invite lifecycle scenario"
)]
pub async fn single_use_and_cohort_invites_with_secret_hygiene(app: &App) {
	let ops = shipping::operator(app).await;

	// Single-use invite issued with an Idempotency-Key: secret must never be
	// written to any database table, including rpc.receipts.
	let issued = app
		.call_with_key(
			"issue_cloud_invite",
			json!({ "note": "early access" }),
			As::Session(&ops),
			"issue-invite-idem-1",
		)
		.await
		.expect(200)
		.json();
	let code = issued["code"].as_str().expect("invite code").to_owned();
	assert!(code.starts_with("lki_"), "{code}");
	let (_, secret_part) = code
		.strip_prefix("lki_")
		.and_then(|rest| rest.split_once('_'))
		.expect("lki_<lookup>_<secret>");
	assert_eq!(secret_part.len(), 32, "{code}");
	assert_eq!(issued["invite"]["max_uses"], 1);
	assert_eq!(issued["invite"]["uses"], 0);
	assert_eq!(issued["invite"]["note"], "early access");
	assert_eq!(
		app.find_in_every_table(&code).await,
		Vec::<String>::new(),
		"full invite code must never be stored"
	);
	assert_eq!(
		app.find_in_every_table(secret_part).await,
		Vec::<String>::new(),
		"invite secret must never be stored"
	);

	// Alice redeems the single-use invite and becomes admitted.
	let alice = app.sign_in("alice@example.com").await;
	let redeemed = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": code }),
			As::Session(&alice),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(redeemed["personal"], true, "{redeemed}");
	assert_eq!(redeemed["role"], "owner", "{redeemed}");

	let alice_who = app
		.call("whoami", json!({}), As::Session(&alice))
		.await
		.expect(200)
		.json();
	assert!(alice_who.get("admitted").is_none(), "{alice_who}");
	assert_eq!(
		alice_who["organizations"].as_array().map(Vec::len),
		Some(1),
		"{alice_who}"
	);
	app.call("organizations", json!({}), As::Session(&alice))
		.await
		.expect(200);
	app.call(
		"create_organization",
		json!({ "slug": "alice-co", "name": "Alice Co" }),
		As::Session(&alice),
	)
	.await
	.expect(200);

	// Retrying the same code as Alice is idempotent even though uses ==
	// max_uses.
	let again = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": code }),
			As::Session(&alice),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(again["id"], redeemed["id"]);

	// Bob cannot reuse Alice's spent single-use invite.
	let bob = app.sign_in("bob@example.com").await;
	app.call(
		"redeem_cloud_invite",
		json!({ "code": code }),
		As::Session(&bob),
	)
	.await
	.refused(404, "invite_invalid");
	app.call("organizations", json!({}), As::Session(&bob))
		.await
		.refused(403, "invite_required");

	// Cohort invite with max_uses: 2 admits Bob and Carol, but refuses Dave.
	let cohort = app
		.call(
			"issue_cloud_invite",
			json!({ "note": "beta cohort", "max_uses": 2, "expires_in_days": 7 }),
			As::Session(&ops),
		)
		.await
		.expect(200)
		.json();
	let cohort_code = cohort["code"].as_str().expect("cohort code").to_owned();
	assert_eq!(cohort["invite"]["max_uses"], 2);
	assert!(cohort["invite"]["expires_at"].is_string());

	app.call(
		"redeem_cloud_invite",
		json!({ "code": cohort_code }),
		As::Session(&bob),
	)
	.await
	.expect(200);
	let carol = app.sign_in("carol@example.com").await;
	app.call(
		"redeem_cloud_invite",
		json!({ "code": cohort_code }),
		As::Session(&carol),
	)
	.await
	.expect(200);
	let dave = app.sign_in("dave@example.com").await;
	app.call(
		"redeem_cloud_invite",
		json!({ "code": cohort_code }),
		As::Session(&dave),
	)
	.await
	.refused(404, "invite_invalid");

	// Operator listing reflects use counts.
	let listed = app
		.call("cloud_invites", json!({}), As::Session(&ops))
		.await
		.expect(200)
		.json();
	let rows = listed.as_array().expect("invite list");
	assert_eq!(rows.len(), 2, "{listed}");
	let by_note = |note: &str| {
		rows.iter()
			.find(|row| row["note"] == note)
			.expect("invite by note")
	};
	assert_eq!(by_note("early access")["uses"], 1);
	assert_eq!(by_note("beta cohort")["uses"], 2);

	// Audit log recorded issue and redeem events without secrets.
	let actions: Vec<String> = AuditEvent::query()
		.all(&app.system())
		.await
		.expect("audit events")
		.into_iter()
		.map(|event| event.action)
		.collect();
	assert_eq!(
		actions
			.iter()
			.filter(|a| *a == "cloud_invite.issue")
			.count(),
		2
	);
	assert_eq!(
		actions
			.iter()
			.filter(|a| *a == "cloud_invite.redeem")
			.count(),
		3
	);
}

/// Email-restricted invites require the matching verified email (without
/// burning uses on mismatch); expired and revoked invites are rejected.
pub async fn email_restricted_expired_and_revoked_invites(app: &App) {
	let ops = shipping::operator(app).await;

	// Email-restricted invite (mixed case input normalized to lowercase).
	let restricted = app
		.call(
			"issue_cloud_invite",
			json!({ "email": "VIP@Example.COM", "note": "vip" }),
			As::Session(&ops),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(restricted["invite"]["email"], "vip@example.com");
	let restricted_code = restricted["code"].as_str().expect("code").to_owned();

	let other = app.sign_in("other@example.com").await;
	app.call(
		"redeem_cloud_invite",
		json!({ "code": restricted_code }),
		As::Session(&other),
	)
	.await
	.refused(403, "wrong_email");
	app.call("organizations", json!({}), As::Session(&other))
		.await
		.refused(403, "invite_required");

	// The failed attempt did not consume a use; the matching email succeeds.
	let vip = app.sign_in("vip@example.com").await;
	app.call(
		"redeem_cloud_invite",
		json!({ "code": restricted_code }),
		As::Session(&vip),
	)
	.await
	.expect(200);
	app.call("organizations", json!({}), As::Session(&vip))
		.await
		.expect(200);

	// Expired invite is refused.
	let expiring = app
		.call(
			"issue_cloud_invite",
			json!({ "note": "expiring", "expires_in_days": 1 }),
			As::Session(&ops),
		)
		.await
		.expect(200)
		.json();
	let expiring_id =
		Uuid::parse_str(expiring["invite"]["id"].as_str().expect("id")).expect("uuid");
	let expiring_code = expiring["code"].as_str().expect("code").to_owned();
	CloudInvite::update()
		.filter(|row| row.id.eq(Id::<CloudInvite>::from_uuid(expiring_id)))
		.set(
			|row| row.expires_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::seconds(5)),
		)
		.run(&app.system())
		.await
		.expect("expire invite");

	let late = app.sign_in("late@example.com").await;
	app.call(
		"redeem_cloud_invite",
		json!({ "code": expiring_code }),
		As::Session(&late),
	)
	.await
	.refused(404, "invite_invalid");

	// Revoked invite is refused, and double-revoke returns invite_not_found.
	let revocable = app
		.call(
			"issue_cloud_invite",
			json!({ "note": "to revoke" }),
			As::Session(&ops),
		)
		.await
		.expect(200)
		.json();
	let revocable_id = revocable["invite"]["id"].as_str().expect("id").to_owned();
	let revocable_code = revocable["code"].as_str().expect("code").to_owned();

	let revoked = app
		.call(
			"revoke_cloud_invite",
			json!({ "invite": revocable_id }),
			As::Session(&ops),
		)
		.await
		.expect(200)
		.json();
	assert!(revoked["revoked_at"].is_string(), "{revoked}");
	app.call(
		"revoke_cloud_invite",
		json!({ "invite": revocable_id }),
		As::Session(&ops),
	)
	.await
	.refused(404, "invite_not_found");

	app.call(
		"redeem_cloud_invite",
		json!({ "code": revocable_code }),
		As::Session(&late),
	)
	.await
	.refused(404, "invite_invalid");

	let revoke_events = AuditEvent::query()
		.filter(|event| event.action.eq("cloud_invite.revoke"))
		.count(&app.system())
		.await
		.expect("audit count");
	assert_eq!(revoke_events, 1);
}

/// Accepting an organisation invitation automatically grants cloud access in
/// invite-only mode so team members invited into an existing org are admitted.
pub async fn org_invitation_auto_admits_in_invite_only_mode(app: &App) {
	let ops = shipping::operator(app).await;
	app.call(
		"create_organization",
		json!({ "slug": "acme-team", "name": "Acme Team" }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	let token = app
		.invite(
			As::Session(&ops),
			"acme-team",
			"teammate@example.com",
			"developer",
		)
		.await;

	let teammate = app.sign_in("teammate@example.com").await;
	let before = app
		.call("whoami", json!({}), As::Session(&teammate))
		.await
		.expect(200)
		.json();
	assert_eq!(before["admitted"], false, "{before}");
	app.call("organizations", json!({}), As::Session(&teammate))
		.await
		.refused(403, "invite_required");

	// Accepting the org invitation works for an uninvited person and grants
	// them a CloudGrant.
	let joined = app
		.call(
			"accept_invitation",
			json!({ "token": token }),
			As::Session(&teammate),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(joined["slug"], "acme-team", "{joined}");

	// Afterwards the teammate is admitted, sees both the team org and their
	// newly created personal org, and can create new organisations.
	let orgs = app
		.call("organizations", json!({}), As::Session(&teammate))
		.await
		.expect(200)
		.json();
	let slugs: Vec<&str> = orgs
		.as_array()
		.expect("orgs")
		.iter()
		.map(|org| org["slug"].as_str().expect("slug"))
		.collect();
	assert!(slugs.contains(&"acme-team"), "{orgs}");
	assert_eq!(slugs.len(), 2, "team org plus personal org: {orgs}");

	let after = app
		.call("whoami", json!({}), As::Session(&teammate))
		.await
		.expect(200)
		.json();
	assert!(after.get("admitted").is_none(), "{after}");
	app.call(
		"create_organization",
		json!({ "slug": "side-project", "name": "Side Project" }),
		As::Session(&teammate),
	)
	.await
	.expect(200);
}
