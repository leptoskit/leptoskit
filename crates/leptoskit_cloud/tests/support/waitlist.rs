//! The waitlist of an invite-only cloud, run on SQLite (`control.rs`) and
//! Postgres (`postgres.rs`): people without an invite join it, and an
//! operator lets them in, oldest first, with a plan or the trial.

use leptoskit_auth::Account;
use leptoskit_auth::Invitation;
use leptoskit_auth::InvitationOutcome;
use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::CloudAdmission;
use leptoskit_cloud::tables::NewCloudAdmission;
use leptoskit_db::Id;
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

/// How many admission mails `email` was sent.
fn admissions_mailed(app: &App, email: &str) -> usize {
	app.mailbox
		.messages()
		.iter()
		.filter(|mail| mail.to == email && mail.subject == "You're in: LeptosKit Cloud")
		.count()
}

/// How long admission mail is given to land before a test counts it. It is
/// sent once the admission has committed, so it can land after the call
/// answers: a mail that is never sent, or never sent twice, is only known
/// once this has passed.
const MAIL_SETTLE: std::time::Duration = std::time::Duration::from_millis(250);

/// Waits for `email`'s admission mail, giving up after five seconds, then
/// waits [`MAIL_SETTLE`] more and checks exactly one went.
async fn mailed_once(app: &App, email: &str) {
	let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);

	while admissions_mailed(app, email) == 0 && tokio::time::Instant::now() < deadline {
		tokio::time::sleep(std::time::Duration::from_millis(10)).await;
	}

	tokio::time::sleep(MAIL_SETTLE).await;
	assert_eq!(
		admissions_mailed(app, email),
		1,
		"admission mails to {email}"
	);
}

/// Waits [`MAIL_SETTLE`], then checks no admission mail went to `email`.
async fn mailed_none(app: &App, email: &str) {
	tokio::time::sleep(MAIL_SETTLE).await;
	assert_eq!(
		admissions_mailed(app, email),
		0,
		"admission mails to {email}"
	);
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
	mailed_once(app, "frank@example.com").await;
	let mail = app.mailbox.latest_to("frank@example.com").expect("a mail");
	assert_eq!(mail.subject, "You're in: LeptosKit Cloud");
	assert!(mail.text.contains("Plan: Team, until"), "{}", mail.text);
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
	mailed_once(app, "dave@example.com").await;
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

/// Someone who joined and then came in a way that left their entry waiting,
/// here by being made an operator, is in already: letting them in from the
/// list marks the entry and changes nothing else. Their organisation keeps
/// the plan an operator granted it, and they are not mailed again.
pub async fn admitting_someone_already_in_changes_nothing(app: &App) {
	let ops = shipping::operator(app).await;
	let hugo = app.sign_in("hugo@example.com").await;
	app.call("join_waitlist", json!({}), As::Session(&hugo))
		.await
		.expect(200);
	leptoskit_cloud::server::grant_operator(&app.db, "hugo@example.com")
		.await
		.expect("an operator");
	let organization = app.personal(As::Session(&hugo)).await;
	app.call(
		"grant_plan",
		json!({ "organization": organization, "plan": "team", "days": 30 }),
		As::Session(&ops),
	)
	.await
	.expect(200);

	let entry = entry_of(app, &ops, "hugo@example.com").await;
	assert!(entry["admitted_at"].is_null(), "{entry}");
	let admitted = app
		.call(
			"admit_from_waitlist",
			json!({ "entry": entry["id"], "plan": "pro", "days": 14 }),
			As::Session(&ops),
		)
		.await
		.expect(200)
		.json();
	assert!(admitted["admitted_at"].is_string(), "{admitted}");
	assert!(admitted["admitted_by"].is_null(), "{admitted}");
	assert_eq!(admitted["skipped"]["reason"], "already_in", "{admitted}");

	let plan = personal_plan(app, As::Session(&hugo)).await;
	assert_eq!(plan["plan"], "team", "{plan}");
	assert_eq!(plan["grant"]["trial"], false, "{plan}");
	mailed_none(app, "hugo@example.com").await;
	assert_eq!(audited(app, "waitlist.admit").await, 1);
	assert_eq!(audited(app, "plan_grant.grant").await, 1);
	app.call(
		"admit_from_waitlist",
		json!({ "entry": entry["id"] }),
		As::Session(&ops),
	)
	.await
	.refused(409, "already_admitted");
}

/// Accepting an organisation's invitation while waiting lets the person in
/// and marks their entry with no operator.
pub async fn an_organisation_invitation_lets_a_waiting_person_in(app: &App) {
	let ops = shipping::operator(app).await;
	let team = app.personal(As::Session(&ops)).await;
	let iris = app.sign_in("iris@example.com").await;
	app.call("join_waitlist", json!({}), As::Session(&iris))
		.await
		.expect(200);
	let token = app
		.invite(As::Session(&ops), &team, "iris@example.com", "developer")
		.await;
	app.call(
		"accept_invitation",
		json!({ "token": token }),
		As::Session(&iris),
	)
	.await
	.expect(200);

	let entry = entry_of(app, &ops, "iris@example.com").await;
	assert!(entry["admitted_at"].is_string(), "{entry}");
	assert!(entry["admitted_by"].is_null(), "{entry}");
	let who = whoami(app, As::Session(&iris)).await;
	assert!(
		who.get("admitted").is_none() && who.get("waitlisted").is_none(),
		"{who}"
	);
	app.call("organizations", json!({}), As::Session(&iris))
		.await
		.expect(200);
	app.call(
		"admit_from_waitlist",
		json!({ "entry": entry["id"] }),
		As::Session(&ops),
	)
	.await
	.refused(409, "already_admitted");
}

/// Someone already in who asks to join is told so and never listed; an API
/// token can't join, because only a person waits.
pub async fn joining_answers_who_is_in_and_refuses_tokens(app: &App) {
	let ops = shipping::operator(app).await;
	let invite = app
		.call("issue_cloud_invite", json!({}), As::Session(&ops))
		.await
		.expect(200)
		.json();
	let jack = app.sign_in("jack@example.com").await;
	app.call(
		"redeem_cloud_invite",
		json!({ "code": invite["code"] }),
		As::Session(&jack),
	)
	.await
	.expect(200);

	for caller in [&jack, &ops] {
		let place = app
			.call("join_waitlist", json!({}), As::Session(caller))
			.await
			.expect(200)
			.json();
		assert_eq!(place, json!({ "admitted": true, "joined_at": null }));
	}

	assert_eq!(waitlist(app, &ops).await, Vec::<Value>::new());
	assert_eq!(audited(app, "waitlist.join").await, 0);

	let organization = app.personal(As::Session(&jack)).await;
	let (token, _) = app
		.token(As::Session(&jack), &organization, &["admin"], None)
		.await;
	app.call("join_waitlist", json!({}), As::Bearer(&token))
		.await
		.refused(403, "person_required");
}

/// Concurrent joins and admissions that race on a unique key retry against
/// what committed instead of answering a raw conflict: a double join
/// answers the person's place, and of several admissions of one entry, one
/// lets them in and mails them.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn concurrent_joins_and_admissions_retry_unique_races(app: &App) {
	let ops = shipping::operator(app).await;
	let postgres = app.system().dialect() == leptoskit_db::Dialect::Postgres;

	// On Postgres, hold an uncommitted entry for the same account while
	// `join_waitlist` reads none and blocks on its own insert.
	if postgres {
		let kim = app.sign_in("kim@example.com").await;
		let account = Id::<Account>::from_uuid(
			app.account(As::Session(&kim))
				.await
				.parse()
				.expect("an account"),
		);
		let blocker = app.system().begin().await.expect("begin the blocker");
		NewCloudAdmission {
			account_id: account,
			email: Some("kim@example.com".to_owned()),
			waitlist_joined_at: Some(leptoskit_db::now()),
			admitted_at: None,
			admitted_by: None,
		}
		.insert(&blocker)
		.await
		.expect("the blocker's entry");
		let join = app.call("join_waitlist", json!({}), As::Session(&kim));
		let commit = async {
			tokio::time::sleep(std::time::Duration::from_millis(80)).await;
			blocker.commit().await.expect("commit the blocker");
		};
		let (answer, ()) = tokio::join!(join, commit);

		let place = answer.expect(200).json();
		assert_eq!(place["admitted"], false, "{place}");
		let entry = entry_of(app, &ops, "kim@example.com").await;
		assert_eq!(place["joined_at"], entry["joined_at"], "{place}");

		// And hold an uncommitted admission for the same account while
		// `admit_from_waitlist` reads the waiting row and blocks on its own
		// save: once it retries, they are admitted already.
		let blocker = app.system().begin().await.expect("begin the blocker");
		CloudAdmission::update()
			.filter(|row| row.account_id.eq(account))
			.set(|row| row.admitted_at, Some(leptoskit_db::now()))
			.run(&blocker)
			.await
			.expect("the blocker's admission");
		let admit = app.call(
			"admit_from_waitlist",
			json!({ "entry": entry["id"], "plan": "team" }),
			As::Session(&ops),
		);
		let commit = async {
			tokio::time::sleep(std::time::Duration::from_millis(80)).await;
			blocker.commit().await.expect("commit the blocker");
		};
		let (answer, ()) = tokio::join!(admit, commit);
		answer.refused(409, "already_admitted");
		mailed_none(app, "kim@example.com").await;
	}

	// Several joins at once keep one place.
	let lena = app.sign_in("lena@example.com").await;
	let joins = (0..6).map(|_| app.call("join_waitlist", json!({}), As::Session(&lena)));
	let places: Vec<Value> = futures::future::join_all(joins)
		.await
		.iter()
		.map(|answer| answer.expect(200).json())
		.collect();
	assert!(places.iter().all(|place| place == &places[0]), "{places:?}");
	assert_eq!(places[0]["admitted"], false);
	let entry = entry_of(app, &ops, "lena@example.com").await;

	// Several admissions at once let them in once and mail them once.
	let admissions = (0..6).map(|_| {
		app.call(
			"admit_from_waitlist",
			json!({ "entry": entry["id"], "plan": "team" }),
			As::Session(&ops),
		)
	});
	let answers = futures::future::join_all(admissions).await;
	assert_eq!(
		answers.iter().filter(|answer| answer.status == 200).count(),
		1,
		"{answers:?}"
	);

	for answer in answers.iter().filter(|answer| answer.status != 200) {
		answer.refused(409, "already_admitted");
	}

	mailed_once(app, "lena@example.com").await;
	assert_eq!(personal_plan(app, As::Session(&lena)).await["plan"], "team");
}

/// Accepting one invitation several times at once lets the person in once:
/// an acceptance that loses the race on their membership retries against
/// what committed, and answers as accepting again does.
pub async fn concurrent_acceptances_of_an_invitation_answer_alike(app: &App) {
	let ops = shipping::operator(app).await;
	let team = app.personal(As::Session(&ops)).await;

	// On Postgres, hold an uncommitted acceptance by the same person while
	// `accept_invitation` reads none and blocks on its own membership.
	if app.system().dialect() == leptoskit_db::Dialect::Postgres {
		let mia = app.sign_in("mia@example.com").await;
		let account = Id::<Account>::from_uuid(
			app.account(As::Session(&mia))
				.await
				.parse()
				.expect("an account"),
		);
		let token = app
			.invite(As::Session(&ops), &team, "mia@example.com", "developer")
			.await;
		let mia_address = leptoskit_db::Email::parse("mia@example.com").expect("an address");
		let invitation = Invitation::query()
			.filter(|row| row.email.eq(mia_address.clone()))
			.one(&app.system())
			.await
			.expect("the invitation");
		let blocker = app.system().begin().await.expect("begin the blocker");
		let rows = leptoskit_auth::organization_rows(&blocker);

		rows.add_member(invitation.organization_id, account, &invitation.role)
			.await
			.expect("the blocker's membership");
		rows.close_invitation(invitation.id, InvitationOutcome::Accepted)
			.await
			.expect("the blocker's acceptance");
		let accept = app.call(
			"accept_invitation",
			json!({ "token": token }),
			As::Session(&mia),
		);
		let commit = async {
			tokio::time::sleep(std::time::Duration::from_millis(80)).await;
			blocker.commit().await.expect("commit the blocker");
		};
		let (answer, ()) = tokio::join!(accept, commit);
		let accepted = answer.expect(200).json();
		let again = app
			.call(
				"accept_invitation",
				json!({ "token": token }),
				As::Session(&mia),
			)
			.await
			.expect(200)
			.json();
		assert_eq!(accepted, again);
	}

	// Several acceptances at once answer alike, and one of them accepts.
	let noor = app.sign_in("noor@example.com").await;
	let token = app
		.invite(As::Session(&ops), &team, "noor@example.com", "developer")
		.await;
	let acceptances = (0..6).map(|_| {
		app.call(
			"accept_invitation",
			json!({ "token": token }),
			As::Session(&noor),
		)
	});
	let answers: Vec<Value> = futures::future::join_all(acceptances)
		.await
		.iter()
		.map(|answer| answer.expect(200).json())
		.collect();
	assert!(
		answers.iter().all(|answer| answer == &answers[0]),
		"{answers:?}"
	);
	assert_eq!(audited(app, "invitation.accept").await, 1);
}
