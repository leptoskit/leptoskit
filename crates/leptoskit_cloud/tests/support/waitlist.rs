//! The waitlist of an invite-only cloud, run on SQLite (`control.rs`) and
//! Postgres (`postgres.rs`): people without an invite join it, and an
//! operator lets them in, oldest first, with a plan or the trial.

use leptoskit_cloud::tables::AuditEvent;
use serde_json::Value;
use serde_json::json;

use super::App;
use super::As;
use super::shipping;

/// What `whoami` says to `caller`.
async fn whoami(app: &App, caller: As<'_>) -> Value {
	app.call("whoami", json!({}), caller)
		.await
		.expect(200)
		.json()
}

/// The operator's list.
async fn waitlist(app: &App, ops: &str) -> Vec<Value> {
	app.call("waitlist", json!({}), As::Session(ops))
		.await
		.expect(200)
		.json()
		.as_array()
		.expect("entries")
		.clone()
}

/// `email`'s entry in the operator's list.
async fn entry_of(app: &App, ops: &str, email: &str) -> Value {
	waitlist(app, ops)
		.await
		.into_iter()
		.find(|entry| entry["email"] == email)
		.expect("an entry")
}

/// What the billing page says about `caller`'s personal organisation.
async fn personal_plan(app: &App, caller: As<'_>) -> Value {
	let organization = app.personal(caller).await;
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

/// With invite-only mode off everyone who signs in is in, so there is no
/// waitlist to join.
pub async fn the_waitlist_is_closed_unless_invite_only(app: &App) {
	let alice = app.sign_in("alice@example.com").await;
	app.call("join_waitlist", json!({}), As::Session(&alice))
		.await
		.refused(409, "waitlist_closed");
	assert!(
		whoami(app, As::Session(&alice))
			.await
			.get("waitlisted")
			.is_none()
	);
}

/// On an invite-only cloud a person with a verified address joins once and
/// waits, still refused everything else; an operator lets them in oldest
/// first, with a plan or with the trial, and they get a mail.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn people_wait_until_an_operator_lets_them_in(app: &App) {
	let ops = shipping::operator(app).await;
	let operator = app.account(As::Session(&ops)).await;

	// Without a verified address there is nowhere to say they're in.
	// Only `leptoskit_auth` writes its tables, so the test unverifies the
	// address in SQL. Its tables are in a schema of their own on Postgres.
	let erin = app.sign_in("erin@example.com").await;
	let emails = match app.system().dialect() {
		leptoskit_db::Dialect::Sqlite => r#""auth_emails""#,
		leptoskit_db::Dialect::Postgres => r#""auth"."emails""#,
	};
	app.system()
		.run_script(&format!(
			r#"UPDATE {emails} SET "verified_at" = NULL WHERE "address" = 'erin@example.com'"#
		))
		.await
		.expect("unverified");
	app.call("join_waitlist", json!({}), As::Session(&erin))
		.await
		.refused(403, "email_required");

	let dave = app.sign_in("dave@example.com").await;
	assert!(
		whoami(app, As::Session(&dave))
			.await
			.get("waitlisted")
			.is_none()
	);
	let joined = app
		.call("join_waitlist", json!({}), As::Session(&dave))
		.await
		.expect(200)
		.json();
	assert_eq!(joined["admitted"], false, "{joined}");
	assert!(joined["joined_at"].is_string(), "{joined}");
	// Joining again keeps the place.
	let again = app
		.call("join_waitlist", json!({}), As::Session(&dave))
		.await
		.expect(200)
		.json();
	assert_eq!(again, joined);
	assert_eq!(audited(app, "waitlist.join").await, 1);
	let who = whoami(app, As::Session(&dave)).await;
	assert_eq!(
		(&who["admitted"], &who["waitlisted"]),
		(&json!(false), &json!(true)),
		"{who}"
	);
	// Waiting lets in nothing else.
	app.call("organizations", json!({}), As::Session(&dave))
		.await
		.refused(403, "invite_required");

	let frank = app.sign_in("frank@example.com").await;
	app.call("join_waitlist", json!({}), As::Session(&frank))
		.await
		.expect(200);

	// Only operators read the list or let anyone in.
	app.call("waitlist", json!({}), As::Session(&dave))
		.await
		.refused(403, "invite_required");
	let listed = waitlist(app, &ops).await;
	let emails: Vec<&str> = listed
		.iter()
		.map(|entry| entry["email"].as_str().expect("an email"))
		.collect();
	assert_eq!(emails, ["dave@example.com", "frank@example.com"]);
	assert!(listed.iter().all(|entry| entry["admitted_at"].is_null()));
	let daves = listed[0]["id"].as_str().expect("an id").to_owned();
	let franks = listed[1]["id"].as_str().expect("an id").to_owned();

	let admit = |args: Value| app.call("admit_from_waitlist", args, As::Session(&ops));
	admit(json!({ "entry": franks, "days": 14 }))
		.await
		.refused(400, "invalid_days");
	admit(json!({ "entry": franks, "plan": "gold" }))
		.await
		.refused(404, "plan_not_found");
	admit(json!({ "entry": "00000000-0000-0000-0000-000000000000" }))
		.await
		.refused(404, "entry_not_found");

	// Frank, out of turn, comes in on two weeks of `team`.
	let admitted = admit(json!({ "entry": franks, "plan": "team", "days": 14 }))
		.await
		.expect(200)
		.json();
	assert!(admitted["admitted_at"].is_string(), "{admitted}");
	assert_eq!(admitted["admitted_by"], operator.as_str(), "{admitted}");
	let mail = app.mailbox.latest_to("frank@example.com").expect("a mail");
	assert_eq!(mail.subject, "You're in: LeptosKit Cloud");
	assert!(mail.text.contains("team plan"), "{}", mail.text);
	let who = whoami(app, As::Session(&frank)).await;
	assert!(
		who.get("admitted").is_none() && who.get("waitlisted").is_none(),
		"{who}"
	);
	let franks_plan = personal_plan(app, As::Session(&frank)).await;
	assert_eq!(franks_plan["plan"], "team", "{franks_plan}");
	assert_eq!(franks_plan["grant"]["trial"], false, "{franks_plan}");
	assert!(
		franks_plan["grant"]["expires_at"].is_string(),
		"{franks_plan}"
	);
	admit(json!({ "entry": franks }))
		.await
		.refused(409, "already_admitted");

	// Dave comes in with nothing named, so on the trial.
	admit(json!({ "entry": daves })).await.expect(200);
	let daves_plan = personal_plan(app, As::Session(&dave)).await;
	assert_eq!(daves_plan["plan"], "pro", "{daves_plan}");
	assert_eq!(daves_plan["grant"]["trial"], true, "{daves_plan}");
	assert!(
		app.mailbox
			.latest_to("dave@example.com")
			.is_some_and(|mail| mail.subject == "You're in: LeptosKit Cloud")
	);
	// Joining once in is a plain yes, and keeps when they joined.
	let in_already = app
		.call("join_waitlist", json!({}), As::Session(&dave))
		.await
		.expect(200)
		.json();
	assert_eq!(in_already["admitted"], true, "{in_already}");
	assert_eq!(in_already["joined_at"], joined["joined_at"], "{in_already}");
	assert_eq!(audited(app, "waitlist.admit").await, 2);

	// The list keeps both, oldest first, marked.
	let listed = waitlist(app, &ops).await;
	assert_eq!(listed.len(), 2);
	assert_eq!(listed[0]["email"], "dave@example.com");
	assert!(
		listed
			.iter()
			.all(|entry| entry["admitted_by"] == operator.as_str())
	);
}

/// Someone who joined and then came in another way, by an invite, is
/// marked in with no operator, and can't be let in twice.
pub async fn an_invite_lets_a_waiting_person_in_too(app: &App) {
	let ops = shipping::operator(app).await;
	let gina = app.sign_in("gina@example.com").await;
	app.call("join_waitlist", json!({}), As::Session(&gina))
		.await
		.expect(200);
	let invite = app
		.call("issue_cloud_invite", json!({}), As::Session(&ops))
		.await
		.expect(200)
		.json();
	let code = invite["code"].as_str().expect("a code").to_owned();
	app.call(
		"redeem_cloud_invite",
		json!({ "code": code }),
		As::Session(&gina),
	)
	.await
	.expect(200);

	let entry = entry_of(app, &ops, "gina@example.com").await;
	assert!(entry["admitted_at"].is_string(), "{entry}");
	assert!(entry["admitted_by"].is_null(), "{entry}");
	app.call(
		"admit_from_waitlist",
		json!({ "entry": entry["id"] }),
		As::Session(&ops),
	)
	.await
	.refused(409, "already_admitted");
	assert!(
		whoami(app, As::Session(&gina))
			.await
			.get("waitlisted")
			.is_none()
	);
}
