//! Auth's own organization routes on the cloud's organisations, run on
//! SQLite (`control.rs`) and Postgres (`postgres.rs`): the drop-in
//! organization pages, single sign-on, directories, and domains change
//! them there, and the cloud's rules hold as they do for its operations.

use leptoskit_auth::Invitation;
use leptoskit_auth::InvitationOutcome;
use leptoskit_cloud::tables::ApiToken;
use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::CloudAdmission;
use reqwest::Method;
use serde_json::Value;
use serde_json::json;

use super::Answer;
use super::App;
use super::As;

/// The `error` code of auth's answer.
fn code(answer: &Answer) -> String {
	answer.json()["error"]
		.as_str()
		.unwrap_or_default()
		.to_owned()
}

/// The audit log's actions for the organisation `slug`, oldest first, with
/// their targets.
async fn audited(app: &App, slug: &str) -> Vec<(String, String)> {
	let id = super::org(&app.system(), slug).await.id;
	AuditEvent::query()
		.filter(|row| row.organization_id.eq(Some(id)))
		.order_by(|row| row.created_at.asc())
		.all(&app.system())
		.await
		.expect("the audit log")
		.into_iter()
		.map(|event| (event.action, event.target.unwrap_or_default()))
		.collect()
}

/// The members of `org`, as the operation lists them.
async fn members(app: &App, owner: &str, org: &str) -> Value {
	app.call(
		"members",
		json!({ "organization": org }),
		As::Session(owner),
	)
	.await
	.expect(200)
	.json()
}

/// Only the operations make an organisation, only an owner renames one, to
/// a slug the console can route, and one goes only once its projects have.
pub async fn auths_routes_keep_the_clouds_rules_for_organisations(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let id = super::org(&app.system(), &org).await.id;
	let path = format!("/auth/organizations/{id}");

	// Making one through auth is the operations' to do.
	let made = app
		.post_json(
			"/auth/organizations",
			json!({ "name": "Side" }),
			As::Session(&ana),
		)
		.await;
	assert_eq!(made.status, 501, "{}", made.text);
	assert!(super::find_org(&app.system(), "side").await.is_none());

	renaming(app, &ana, &org, &path).await;
	deleting(app, &ana, &path).await;
}

/// Only an owner renames an organisation, to a slug the console can route,
/// and the log says so.
async fn renaming(app: &App, ana: &str, org: &str, path: &str) {
	// An admin may not rename it, as the operations' owners-only rule says.
	let bob = app
		.join(As::Session(ana), org, "bob@example.com", "admin")
		.await;
	let renamed = app
		.send_json(
			Method::PATCH,
			path,
			json!({ "name": "Bob's" }),
			As::Session(&bob),
		)
		.await;
	assert_eq!(renamed.status, 403, "{}", renamed.text);
	assert_eq!(code(&renamed), "organization_refused");
	assert!(renamed.text.contains("only an owner"), "{}", renamed.text);

	// The console's own words aren't slugs.
	let reserved = app
		.send_json(
			Method::PATCH,
			path,
			json!({ "slug": "operator" }),
			As::Session(ana),
		)
		.await;
	assert_eq!(code(&reserved), "organization_refused", "{}", reserved.text);
	assert_eq!(super::org(&app.system(), org).await.slug, org);

	// An owner renames it, and the log says so.
	app.send_json(
		Method::PATCH,
		path,
		json!({ "slug": "ana-labs", "name": "Ana Labs" }),
		As::Session(ana),
	)
	.await
	.expect(200);
	let renamed = super::org(&app.system(), "ana-labs").await;
	assert_eq!(renamed.name, "Ana Labs");
	assert_eq!(renamed.plan, "hobby");
	assert!(
		audited(app, "ana-labs")
			.await
			.iter()
			.any(|(action, target)| action == "organization.rename"
				&& target.contains("ana-labs (Ana Labs)")),
	);
}

/// Someone's own organisation goes only with their account, and another
/// only once its projects have.
async fn deleting(app: &App, ana: &str, path: &str) {
	let deleted = app
		.send_json(Method::DELETE, path, json!({}), As::Session(ana))
		.await;
	assert_eq!(code(&deleted), "organization_refused", "{}", deleted.text);
	assert!(deleted.text.contains("someone's own"), "{}", deleted.text);

	app.call(
		"create_organization",
		json!({ "slug": "acme", "name": "Acme" }),
		As::Session(ana),
	)
	.await
	.expect(200);
	app.project(As::Session(ana), "acme", "web").await;
	let acme = super::org(&app.system(), "acme").await.id;
	let deleted = app
		.send_json(
			Method::DELETE,
			&format!("/auth/organizations/{acme}"),
			json!({}),
			As::Session(ana),
		)
		.await;
	assert_eq!(code(&deleted), "organization_refused", "{}", deleted.text);
	assert!(
		deleted.text.contains("delete the project web"),
		"{}",
		deleted.text
	);
	assert!(super::find_org(&app.system(), "ana-labs").await.is_some());
	assert!(super::find_org(&app.system(), "acme").await.is_some());
}

/// The cloud's invitations work on auth's join page, which lets the person
/// into the cloud as the operation does; someone removed through auth takes
/// the API tokens they made and the invitations they sent with them; and
/// each change is in the log.
pub async fn auths_member_changes_follow_the_clouds_rules(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let id = super::org(&app.system(), &org).await.id;
	joining(app, &ana, &org).await;
	let bob = app
		.join(As::Session(&ana), &org, "bob@example.com", "admin")
		.await;
	let bob_id = app.account(As::Session(&bob)).await;
	let (token, _) = app.token(As::Session(&bob), &org, &["read"], None).await;
	demoting(app, &ana, &org, &bob, &bob_id).await;

	// Ana removes Bob through auth: his token stops.
	app.send_json(
		Method::DELETE,
		&format!("/auth/organizations/{id}/members/{bob_id}"),
		json!({}),
		As::Session(&ana),
	)
	.await
	.expect(204);
	assert_eq!(
		app.call("whoami", json!({}), As::Bearer(&token))
			.await
			.status,
		401
	);
	let tokens = ApiToken::query()
		.filter(|row| row.organization_id.eq(id))
		.all(&app.system())
		.await
		.expect("tokens");
	assert!(tokens.iter().all(|token| token.revoked_at.is_some()));

	let actions: Vec<String> = audited(app, &org)
		.await
		.into_iter()
		.map(|(action, _)| action)
		.collect();
	for action in [
		"member.join",
		"member.invite",
		"member.role",
		"invitation.revoke",
		"member.remove",
	] {
		assert!(
			actions.iter().any(|done| done == action),
			"{action}: {actions:?}"
		);
	}
}

/// Dee accepts the cloud's invitation on auth's join page, and is in: a
/// developer, and let into the cloud.
async fn joining(app: &App, ana: &str, org: &str) {
	let invitation = app
		.invite(As::Session(ana), org, "dee@example.com", "developer")
		.await;
	let dee = app.sign_in("dee@example.com").await;
	let dee_id = leptoskit_db::Id::from_uuid(
		app.account(As::Session(&dee))
			.await
			.parse()
			.expect("an account"),
	);
	app.post_json(
		"/auth/invitations/accept",
		json!({ "token": invitation }),
		As::Session(&dee),
	)
	.await
	.expect(200);
	let members = members(app, ana, org).await;
	assert!(
		members
			.as_array()
			.expect("members")
			.iter()
			.any(|member| member["account"] == dee_id.to_string() && member["role"] == "developer"),
		"{members}"
	);
	assert_eq!(
		CloudAdmission::query()
			.filter(|row| row.account_id.eq(dee_id) & row.admitted_at.is_not_null())
			.count(&app.system())
			.await
			.expect("admissions"),
		1
	);
}

/// Bob invites Cy as a developer through auth, as the drop-in Members page
/// does; then Ana makes Bob a viewer, who couldn't send it, so it stops.
async fn demoting(app: &App, ana: &str, org: &str, bob: &str, bob_id: &str) {
	let id = super::org(&app.system(), org).await.id;
	let invited = app
		.post_json(
			&format!("/auth/organizations/{id}/invitations"),
			json!({ "email": "cy@example.com", "role": "developer" }),
			As::Session(bob),
		)
		.await;
	assert_eq!(invited.status, 201, "{}", invited.text);

	app.send_json(
		Method::PATCH,
		&format!("/auth/organizations/{id}/members/{bob_id}"),
		json!({ "role": "member" }),
		As::Session(ana),
	)
	.await
	.expect(200);
	let cy = leptoskit_db::Email::parse("cy@example.com").expect("an address");
	let to_cy = Invitation::query()
		.filter(|row| row.email.eq(cy.clone()))
		.one(&app.system())
		.await
		.expect("the invitation");
	assert_eq!(to_cy.outcome, Some(InvitationOutcome::Revoked));
	let members = members(app, ana, org).await;
	let bobs = members
		.as_array()
		.expect("members")
		.iter()
		.find(|member| member["account"] == bob_id)
		.expect("bob");
	assert_eq!(bobs["role"], "viewer", "{members}");
}

/// An organisation's sign-in policy holds for the cloud's own operations: a
/// web session that didn't sign in as it asks is refused, saying what it
/// asks, while an API token made before acts as it did.
pub async fn a_sign_in_policy_holds_for_the_clouds_operations(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let id = super::org(&app.system(), &org).await.id;
	let (token, _) = app.token(As::Session(&ana), &org, &["read"], None).await;
	let projects = |caller| app.call("projects", json!({ "organization": org }), caller);
	projects(As::Session(&ana)).await.expect(200);

	// Asking for a second step: her session signed in with an emailed code.
	let changed = super::set_in_auth(
		&app.system(),
		"organizations",
		"require_second_step",
		leptoskit_db::Value::Bool(true),
		&[("id", leptoskit_db::Value::Uuid(id.uuid()))],
	)
	.await;
	assert_eq!(changed, 1);

	let refused = projects(As::Session(&ana)).await;
	refused.expect(403);
	assert!(
		refused.text.contains("organization_policy"),
		"{}",
		refused.text
	);
	assert!(
		refused.text.contains("two-step verification"),
		"{}",
		refused.text
	);
	projects(As::Bearer(&token)).await.expect(200);

	// Leaving the policy as it was lets her in again.
	super::set_in_auth(
		&app.system(),
		"organizations",
		"require_second_step",
		leptoskit_db::Value::Bool(false),
		&[("id", leptoskit_db::Value::Uuid(id.uuid()))],
	)
	.await;
	projects(As::Session(&ana)).await.expect(200);
}
