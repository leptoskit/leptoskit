//! Deleting an account, run on SQLite (`control.rs`) and Postgres
//! (`postgres.rs`): the person's own organisations go with them, they
//! leave the ones others stay in, and when something has to happen first,
//! nothing goes and they're told all of it at once.

use leptoskit_auth::Invitation;
use leptoskit_auth::InvitationOutcome;
use leptoskit_auth::Membership;
use leptoskit_auth::Organization;
use leptoskit_cloud::billing::SubscriptionStatus;
use leptoskit_cloud::tables::ApiToken;
use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::BillingAccount;
use leptoskit_cloud::tables::NewBillingAccount;
use leptoskit_db::Db;
use serde_json::json;

use super::Answer;
use super::App;
use super::As;

/// Deletes the account `cookie` is signed in to, as its Security page does.
async fn delete(app: &App, cookie: &str) -> Answer {
	app.post_json("/auth/account/delete", json!({}), As::Session(cookie))
		.await
}

async fn organization(db: &Db, slug: &str) -> Option<Organization> {
	Organization::query()
		.filter(|row| row.slug.eq(slug))
		.first(db)
		.await
		.expect("organisations")
}

/// The audit log's actions for `slug`'s organisation, oldest first.
async fn audited(db: &Db, organization: &Organization) -> Vec<String> {
	let id = organization.id;
	AuditEvent::query()
		.filter(|row| row.organization_id.eq(Some(id)))
		.order_by(|row| row.created_at.asc())
		.all(db)
		.await
		.expect("the audit log")
		.into_iter()
		.map(|event| event.action)
		.collect()
}

/// Gives `slug` a subscription that will charge again.
async fn subscribe(db: &Db, slug: &str) {
	let organization = organization(db, slug).await.expect("the organisation");
	let id = organization.id;
	let active = Some(SubscriptionStatus::Active.code().to_owned());
	let existing = BillingAccount::query()
		.filter(|row| row.organization_id.eq(id))
		.first(db)
		.await
		.expect("the bill");

	if let Some(mut bill) = existing {
		bill.subscription = Some(format!("sub_{slug}"));
		bill.status = active;
		bill.cancel_at_period_end = Some(false);
		bill.save(db).await.expect("subscribed");
		return;
	}

	NewBillingAccount {
		organization_id: id,
		spend_cap: None,
		customer: Some(format!("cus_{slug}")),
		subscription: Some(format!("sub_{slug}")),
		status: active,
		period_end: None,
		cancel_at_period_end: Some(false),
		provider: Some("stripe".to_owned()),
		solana_subscriber: None,
		solana_plan_pda: None,
		solana_delegation_pda: None,
		solana_authority_pda: None,
		solana_mint: None,
		solana_tx_signature: None,
		subscribed_plan: Some("pro".to_owned()),
	}
	.insert(db)
	.await
	.expect("subscribed");
}

/// Ana, in her own organisation and an admin of Bob's, where she made a
/// token and invited Pat.
struct Ana {
	cookie: String,
	account: String,
	own: String,
	bob: String,
	bobs: String,
	token: String,
}

async fn ana_in_bobs_organization(app: &App) -> Ana {
	let cookie = app.sign_in("ana@example.com").await;
	let own = app.personal(As::Session(&cookie)).await;
	let account = app.account(As::Session(&cookie)).await;
	let bob = app.sign_in("bob@example.com").await;
	let bobs = app.personal(As::Session(&bob)).await;
	app.invite(As::Session(&bob), &bobs, "ana@example.com", "admin")
		.await;
	let invitation = app.invitation_token("ana@example.com");
	app.call(
		"accept_invitation",
		json!({ "token": invitation }),
		As::Session(&cookie),
	)
	.await
	.expect(200);
	let (token, _) = app
		.token(As::Session(&cookie), &bobs, &["read"], None)
		.await;
	app.invite(As::Session(&cookie), &bobs, "pat@example.com", "viewer")
		.await;

	Ana {
		cookie,
		account,
		own,
		bob,
		bobs,
		token,
	}
}

/// `organization` is gone, with its memberships, and the log says why.
async fn went(db: &Db, organization: &Organization) {
	let id = organization.id;
	assert!(organization_by_id(db, organization).await.is_none());
	let memberships = Membership::query()
		.filter(|row| row.organization_id.eq(id))
		.all(db)
		.await
		.expect("memberships");
	assert!(memberships.is_empty());
	assert_eq!(
		audited(db, organization).await.last().map(String::as_str),
		Some("organization.delete")
	);
}

async fn organization_by_id(db: &Db, organization: &Organization) -> Option<Organization> {
	let id = organization.id;
	Organization::query()
		.filter(|row| row.id.eq(id))
		.first(db)
		.await
		.expect("organisations")
}

/// Ana left Bob's organisation: he's its only member, and her token and
/// her invitation there stopped.
async fn left(app: &App, db: &Db, ana: &Ana) {
	let bobs = organization(db, &ana.bobs).await.expect("bob's stays");
	let members = app
		.call(
			"members",
			json!({ "organization": ana.bobs }),
			As::Session(&ana.bob),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(members.as_array().map(Vec::len), Some(1), "{members}");
	assert_eq!(
		audited(db, &bobs).await.last().map(String::as_str),
		Some("member.leave")
	);
	let id = bobs.id;
	let tokens = ApiToken::query()
		.filter(|row| row.organization_id.eq(id))
		.all(db)
		.await
		.expect("tokens");
	assert!(tokens.iter().all(|token| token.revoked_at.is_some()));
	assert_eq!(
		app.call("whoami", json!({}), As::Bearer(&ana.token))
			.await
			.status,
		401
	);
	let pat = leptoskit_db::Email::parse("pat@example.com").expect("an address");
	let to_pat = Invitation::query()
		.filter(|row| row.organization_id.eq(id) & row.email.eq(pat.clone()))
		.one(db)
		.await
		.expect("her invitation");
	assert_eq!(
		to_pat.outcome,
		Some(InvitationOutcome::Revoked),
		"her invitation stopped"
	);
}

/// Ana's own organisation goes with her account; she leaves Bob's, and the
/// token she made and the invitation she sent there stop. Bob's stays his.
pub async fn deleting_an_account_takes_its_own_organization_and_leaves_others(app: &App) {
	let db = app.system();
	let ana = ana_in_bobs_organization(app).await;
	let own = organization(&db, &ana.own).await.expect("ana's");

	delete(app, &ana.cookie).await.expect(204);

	went(&db, &own).await;
	left(app, &db, &ana).await;
	// She's signed out everywhere, and her address can start again.
	assert_eq!(
		app.call("whoami", json!({}), As::Session(&ana.cookie))
			.await
			.status,
		401
	);
	let again = app.sign_in("ana@example.com").await;
	assert_ne!(app.account(As::Session(&again)).await, ana.account);
}

/// When Ana is the only owner of a team others are in, her own
/// organisation still runs projects and a subscription, and she's this
/// cloud's only operator, deleting her account refuses with all of it,
/// and nothing goes. Once each is dealt with, it works.
pub async fn an_account_that_must_hand_things_over_first_says_what(app: &App) {
	let db = app.system();
	let ana = app.sign_in("ana@example.com").await;
	let own = app.personal(As::Session(&ana)).await;
	let bob = everything_to_hand_over(app, &ana, &own).await;

	let refused = delete(app, &ana).await;
	refused.expect(409);
	assert_eq!(
		refused.json()["message"],
		format!(
			"before your account can go, delete the projects shop and web in {own}, cancel \
			 {own}'s subscription on its Billing page, make someone else an owner of acme and \
			 make someone else an operator of this cloud"
		)
	);
	// Nothing went.
	app.call("whoami", json!({}), As::Session(&ana))
		.await
		.expect(200);
	assert!(organization(&db, &own).await.is_some());
	assert!(organization(&db, "acme").await.is_some());

	hand_everything_over(app, &ana, &own, &bob).await;
	delete(app, &ana).await.expect(204);
	assert!(organization(&db, &own).await.is_none());
	assert!(organization(&db, "acme").await.is_some());
	assert_eq!(
		leptoskit_cloud::server::operators(&app.db)
			.await
			.expect("operators"),
		["bob@example.com"]
	);
}

/// Gives Ana a team, Acme, that Bob is in and she alone owns, two projects
/// and a subscription in her own organisation, and the operator's role.
/// Returns Bob's account.
async fn everything_to_hand_over(app: &App, ana: &str, own: &str) -> String {
	app.call(
		"create_organization",
		json!({ "slug": "acme", "name": "Acme" }),
		As::Session(ana),
	)
	.await
	.expect(200);
	let bob = app
		.join(As::Session(ana), "acme", "bob@example.com", "admin")
		.await;
	app.project(As::Session(ana), own, "web").await;
	app.project(As::Session(ana), own, "shop").await;
	subscribe(&app.system(), own).await;
	leptoskit_cloud::server::grant_operator(&app.db, "ana@example.com")
		.await
		.expect("an operator");
	app.account(As::Session(&bob)).await
}

/// Deletes Ana's projects, cancels her subscription, makes Bob an owner of
/// Acme and an operator.
async fn hand_everything_over(app: &App, ana: &str, own: &str, bob: &str) {
	let db = app.system();

	for project in ["web", "shop"] {
		app.call(
			"delete_project",
			json!({ "organization": own, "project": project, "confirm": project }),
			As::Session(ana),
		)
		.await
		.expect(200);
	}

	let id = organization(&db, own).await.expect("hers").id;
	BillingAccount::update()
		.filter(|row| row.organization_id.eq(id))
		.set(|row| row.cancel_at_period_end, Some(true))
		.run(&db)
		.await
		.expect("cancelled");
	app.call(
		"set_member_role",
		json!({ "organization": "acme", "account": bob, "role": "owner" }),
		As::Session(ana),
	)
	.await
	.expect(200);
	leptoskit_cloud::server::grant_operator(&app.db, "bob@example.com")
		.await
		.expect("an operator");
}
