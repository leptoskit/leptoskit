//! Roles on one project beside a role in its organisation, run on SQLite
//! (`control.rs`) and Postgres (`postgres.rs`): what a contributor sees and
//! may do, who gives and takes back a role, the projects an invitation
//! comes with, and what becomes of a role when its holder leaves or merges.

use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::InvitationProject;
use leptoskit_cloud::tables::ProjectAccess;
use serde_json::Value;
use serde_json::json;

use super::Answer;
use super::App;
use super::As;

/// Ana's team, Acme, with the projects `web` and `blog`: her session.
async fn acme(app: &App) -> String {
	let ana = app.sign_in("ana@example.com").await;
	team(app, &ana, "acme").await;
	ana
}

/// `owner`'s team `slug`, with the projects `web` and `blog`.
async fn team(app: &App, owner: &str, slug: &str) {
	app.call(
		"create_organization",
		json!({ "slug": slug, "name": slug }),
		As::Session(owner),
	)
	.await
	.expect(200);

	for project in ["web", "blog"] {
		app.project(As::Session(owner), slug, project).await;
	}
}

/// Calls `operation` on `acme`'s `project`, as the session `who`.
async fn on(app: &App, who: &str, operation: &str, project: &str, more: Value) -> Answer {
	let mut args = json!({ "organization": "acme", "project": project });
	args.as_object_mut()
		.expect("arguments")
		.extend(more.as_object().expect("arguments").clone());
	app.call(operation, args, As::Session(who)).await
}

/// Gives `person` `role` on `acme`'s `project`, as the session `who`.
async fn give(app: &App, who: &str, project: &str, person: &str, role: &str) -> Answer {
	on(
		app,
		who,
		"set_project_access",
		project,
		json!({ "person": person, "role": role }),
	)
	.await
}

/// The projects of `organization` that `who` sees, each `slug role`.
async fn projects(app: &App, who: As<'_>, organization: &str) -> Vec<String> {
	app.call("projects", json!({ "organization": organization }), who)
		.await
		.expect(200)
		.json()
		.as_array()
		.expect("projects")
		.iter()
		.map(|project| {
			format!(
				"{} {}",
				project["slug"].as_str().expect("a slug"),
				project["role"].as_str().expect("a role")
			)
		})
		.collect()
}

/// `people`, each `address organisation-role given role`, with `-` for no
/// role given.
fn listed(people: &Value) -> Vec<String> {
	people
		.as_array()
		.expect("people")
		.iter()
		.map(|person| {
			format!(
				"{} {} {} {}",
				person["email"].as_str().expect("an address"),
				person["organization_role"].as_str().expect("a role"),
				person["given"].as_str().unwrap_or("-"),
				person["role"].as_str().expect("a role")
			)
		})
		.collect()
}

/// The audit log of `acme`'s entries about roles on projects, oldest first.
async fn audited(app: &App) -> Vec<String> {
	let id = super::org(&app.system(), "acme").await.id;
	AuditEvent::query()
		.filter(|row| row.organization_id.eq(Some(id)))
		.order_by(|row| row.created_at.asc())
		.all(&app.system())
		.await
		.expect("the audit log")
		.into_iter()
		.filter(|event| event.action.starts_with("project_access."))
		.map(|event| {
			assert!(event.project_id.is_some(), "{event:?}");
			format!("{} {}", event.action, event.target.unwrap_or_default())
		})
		.collect()
}

/// A contributor sees the organisation, the projects they were given and
/// nothing else in it, and may do on each what their role there says.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_contributor_works_on_the_projects_they_are_given(app: &App) {
	let ana = acme(app).await;
	let cy = app
		.join(As::Session(&ana), "acme", "cy@example.com", "contributor")
		.await;
	let cy_id = app.account(As::Session(&cy)).await;

	// They're in it, and see no project, nor who else is.
	let whoami = app.call("whoami", json!({}), As::Session(&cy)).await;
	let whoami = whoami.expect(200).json();
	assert!(
		whoami["organizations"]
			.as_array()
			.expect("organisations")
			.iter()
			.any(|org| org["slug"] == "acme" && org["role"] == "contributor"),
		"{whoami}"
	);
	assert!(projects(app, As::Session(&cy), "acme").await.is_empty());
	app.call(
		"members",
		json!({ "organization": "acme" }),
		As::Session(&cy),
	)
	.await
	.refused(403, "insufficient_role");

	// A project they weren't given answers as one that isn't there.
	let hidden = on(app, &cy, "project", "web", json!({})).await;
	hidden.refused(404, "project_not_found");
	let missing = on(app, &cy, "project", "nope", json!({})).await;
	assert_eq!(hidden.text.replace("web", "nope"), missing.text);

	// Looking at one.
	let given = give(app, &ana, "web", &cy_id, "viewer").await;
	let given = given.expect(200).json();
	assert_eq!(
		listed(&json!([given])),
		["cy@example.com contributor viewer viewer"]
	);
	assert_eq!(
		projects(app, As::Session(&cy), "acme").await,
		["web viewer"]
	);
	let project = on(app, &cy, "project", "web", json!({})).await;
	assert_eq!(project.expect(200).json()["project"]["role"], "viewer");
	on(app, &cy, "project", "blog", json!({}))
		.await
		.refused(404, "project_not_found");
	let variable = json!({ "environment": "production", "name": "COLOUR", "value": "blue" });

	let refused = on(app, &cy, "set_variable", "web", variable.clone()).await;
	refused.refused(403, "insufficient_role");
	assert!(
		refused
			.text
			.contains("you're a viewer on this project, and only its admins and developers can"),
		"{}",
		refused.text
	);

	// Shipping it, by their address this time.
	give(app, &ana, "web", " CY@example.com ", "developer")
		.await
		.expect(200);
	assert_eq!(
		projects(app, As::Session(&cy), "acme").await,
		["web developer"]
	);
	on(app, &cy, "set_variable", "web", variable.clone())
		.await
		.expect(200);
	on(app, &cy, "set_variable", "blog", variable)
		.await
		.refused(404, "project_not_found");
	on(
		app,
		&cy,
		"delete_project",
		"web",
		json!({ "confirm": "web" }),
	)
	.await
	.refused(403, "insufficient_role");
	give(app, &cy, "web", &cy_id, "admin")
		.await
		.refused(403, "insufficient_role");
	app.call(
		"create_project",
		json!({ "organization": "acme", "slug": "mine", "name": "Mine" }),
		As::Session(&cy),
	)
	.await
	.refused(403, "insufficient_role");

	// Taking it back takes the project out of sight again.
	on(
		app,
		&ana,
		"remove_project_access",
		"web",
		json!({ "person": cy_id }),
	)
	.await
	.expect(200);
	assert!(projects(app, As::Session(&cy), "acme").await.is_empty());
	on(
		app,
		&cy,
		"variables",
		"web",
		json!({ "environment": "production" }),
	)
	.await
	.refused(404, "project_not_found");
	on(
		app,
		&ana,
		"remove_project_access",
		"web",
		json!({ "person": cy_id }),
	)
	.await
	.refused(404, "access_not_found");

	assert_eq!(
		audited(app).await,
		[
			format!("project_access.set {cy_id} as viewer"),
			format!("project_access.set {cy_id} viewer -> developer"),
			format!("project_access.remove {cy_id}"),
		]
	);
}

/// A project's admin says who works on it, on that project alone, and the
/// stronger of someone's two roles decides.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_projects_admin_says_who_works_on_it(app: &App) {
	let ana = acme(app).await;
	let cy = app
		.join(As::Session(&ana), "acme", "cy@example.com", "contributor")
		.await;
	let vi = app
		.join(As::Session(&ana), "acme", "vi@example.com", "viewer")
		.await;
	app.join(As::Session(&ana), "acme", "dev@example.com", "developer")
		.await;
	give(app, &ana, "web", "cy@example.com", "admin")
		.await
		.expect(200);

	// Cy, an admin of `web`, lets Vi ship it, and no other project.
	give(app, &cy, "web", "vi@example.com", "developer")
		.await
		.expect(200);
	give(app, &cy, "blog", "vi@example.com", "developer")
		.await
		.refused(404, "project_not_found");
	give(app, &vi, "web", "cy@example.com", "viewer")
		.await
		.refused(403, "insufficient_role");
	assert_eq!(
		projects(app, As::Session(&vi), "acme").await,
		["blog viewer", "web developer"]
	);

	// A role their role in the organisation gives them already is refused,
	// saying so, and one nobody has is too.
	let already = give(app, &ana, "web", "dev@example.com", "developer").await;
	already.refused(409, "already_reaches");
	assert!(
		already
			.text
			.contains("a developer in `acme` is already a developer on every project"),
		"{}",
		already.text
	);
	let less = give(app, &ana, "web", "dev@example.com", "viewer").await;
	less.refused(409, "already_reaches");
	assert!(
		less.text.contains("which is more than a viewer"),
		"{}",
		less.text
	);
	give(app, &ana, "web", "nobody@example.com", "viewer")
		.await
		.refused(404, "member_not_found");
	// Bob has an account, and isn't in Acme: the answer is the same.
	app.sign_in("bob@example.com").await;

	let outside = give(app, &ana, "web", "bob@example.com", "viewer").await;
	outside.refused(404, "member_not_found");
	give(app, &ana, "web", "not an address", "viewer")
		.await
		.refused(400, "invalid_email");

	// Everyone who sees `web`, the strongest first, with why.
	let people = on(app, &cy, "project_access", "web", json!({})).await;
	let people = people.expect(200).json();
	assert_eq!(
		listed(&people["people"]),
		[
			"ana@example.com owner - admin",
			"cy@example.com contributor admin admin",
			"dev@example.com developer - developer",
			"vi@example.com viewer developer developer",
		]
	);
	let blog = on(app, &ana, "project_access", "blog", json!({})).await;
	assert_eq!(
		listed(&blog.expect(200).json()["people"]),
		[
			"ana@example.com owner - admin",
			"dev@example.com developer - developer",
			"vi@example.com viewer - viewer",
		]
	);
	on(app, &vi, "project_access", "web", json!({}))
		.await
		.refused(403, "insufficient_role");

	// The whole organisation's, for who manages its members.
	let everything = json!({ "organization": "acme" });
	app.call("organization_access", everything.clone(), As::Session(&cy))
		.await
		.refused(403, "insufficient_role");
	let given = app
		.call("organization_access", everything, As::Session(&ana))
		.await
		.expect(200)
		.json();
	let given: Vec<String> = given
		.as_array()
		.expect("roles")
		.iter()
		.map(|given| {
			format!(
				"{} {} {}",
				given["project"].as_str().expect("a project"),
				given["role"].as_str().expect("a role"),
				given["email"].as_str().expect("an address")
			)
		})
		.collect();
	assert_eq!(
		given,
		["web admin cy@example.com", "web developer vi@example.com"]
	);

	// Vi made an admin keeps the role she was given, for when she isn't
	// one any more.
	let vi_id = app.account(As::Session(&vi)).await;
	for (role, seen) in [
		("admin", ["blog admin", "web admin"]),
		("viewer", ["blog viewer", "web developer"]),
	] {
		app.call(
			"set_member_role",
			json!({ "organization": "acme", "account": vi_id, "role": role }),
			As::Session(&ana),
		)
		.await
		.expect(200);
		assert_eq!(projects(app, As::Session(&vi), "acme").await, seen);
	}

	// Out of the organisation, she's out of its projects, and back in it
	// she starts again.
	app.call(
		"remove_member",
		json!({ "organization": "acme", "account": vi_id }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	app.join(As::Session(&ana), "acme", "vi@example.com", "contributor")
		.await;
	assert!(projects(app, As::Session(&vi), "acme").await.is_empty());

	// A project deleted takes the roles on it along.
	on(
		app,
		&cy,
		"delete_project",
		"web",
		json!({ "confirm": "web" }),
	)
	.await
	.expect(200);
	assert_eq!(
		ProjectAccess::query()
			.count(&app.system())
			.await
			.expect("roles"),
		0
	);
}

/// Invites `email` to `acme` as `role` with `projects`, as the session
/// `who`.
async fn invite(app: &App, who: &str, email: &str, role: &str, projects: Value) -> Answer {
	app.call(
		"invite_member",
		json!({ "organization": "acme", "email": email, "role": role, "projects": projects }),
		As::Session(who),
	)
	.await
}

/// Signs in as `email` and accepts the newest invitation mailed to them,
/// through the cloud's operation, or auth's join page as the console does:
/// their session.
async fn accept(app: &App, email: &str, through_auth: bool) -> String {
	let token = app.invitation_token(email);
	let session = app.sign_in(email).await;
	let args = json!({ "token": token });
	let accepted = if through_auth {
		app.post_json("/auth/invitations/accept", args, As::Session(&session))
			.await
	} else {
		app.call("accept_invitation", args, As::Session(&session))
			.await
	};

	accepted.expect(200);

	session
}

/// An invitation comes with roles on projects, which its holder has once
/// they accept it, however they do.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn an_invitation_brings_its_projects(app: &App) {
	let ana = acme(app).await;
	let web = json!([{ "project": "web", "role": "developer" }]);
	let both = json!([
		{ "project": "web", "role": "developer" },
		{ "project": "blog", "role": "viewer" },
	]);

	// Each is a project of the organisation's, once, with a role that the
	// invited role doesn't give already.
	invite(
		app,
		&ana,
		"cy@example.com",
		"contributor",
		json!([{ "project": "nope", "role": "viewer" }]),
	)
	.await
	.refused(404, "project_not_found");
	invite(
		app,
		&ana,
		"cy@example.com",
		"contributor",
		json!([{ "project": "web", "role": "viewer" }, { "project": "web", "role": "admin" }]),
	)
	.await
	.refused(400, "project_repeated");
	invite(app, &ana, "cy@example.com", "admin", web.clone())
		.await
		.refused(409, "already_reaches");
	let many: Vec<Value> = (0..=50)
		.map(|number| json!({ "project": format!("p{number}"), "role": "viewer" }))
		.collect();
	invite(app, &ana, "cy@example.com", "contributor", json!(many))
		.await
		.refused(400, "too_many_projects");

	// Accepted through the cloud's operation.
	let invited = invite(app, &ana, "cy@example.com", "contributor", both.clone()).await;
	assert_eq!(invited.expect(200).json()["projects"], both);
	let listed_with = app
		.call(
			"invitations",
			json!({ "organization": "acme" }),
			As::Session(&ana),
		)
		.await;
	assert_eq!(
		listed_with.expect(200).json()[0]["projects"],
		json!([
			{ "project": "blog", "role": "viewer" },
			{ "project": "web", "role": "developer" },
		])
	);
	let web_people = on(app, &ana, "project_access", "web", json!({})).await;
	let invited = &web_people.expect(200).json()["invited"];
	assert_eq!(invited[0]["email"], "cy@example.com", "{invited}");
	assert_eq!(invited[0]["role"], "developer", "{invited}");

	assert_eq!(invited[0]["organization_role"], "contributor", "{invited}");
	let cy = accept(app, "cy@example.com", false).await;
	assert_eq!(
		projects(app, As::Session(&cy), "acme").await,
		["blog viewer", "web developer"]
	);
	let web_people = on(app, &ana, "project_access", "web", json!({})).await;
	assert_eq!(web_people.expect(200).json()["invited"], json!([]));

	// Accepted on auth's join page, as the console's is.
	invite(app, &ana, "dee@example.com", "contributor", web.clone())
		.await
		.expect(200);
	let dee = accept(app, "dee@example.com", true).await;
	assert_eq!(
		projects(app, As::Session(&dee), "acme").await,
		["web developer"]
	);

	// Accepted by someone who is in it already, who keeps what's stronger.
	invite(
		app,
		&ana,
		"cy@example.com",
		"contributor",
		json!([{ "project": "web", "role": "viewer" }, { "project": "blog", "role": "admin" }]),
	)
	.await
	.expect(200);
	let cy = accept(app, "cy@example.com", false).await;
	assert_eq!(
		projects(app, As::Session(&cy), "acme").await,
		["blog admin", "web developer"]
	);

	// A project deleted before the invitation is accepted isn't in it.
	invite(app, &ana, "eve@example.com", "contributor", both)
		.await
		.expect(200);
	on(
		app,
		&ana,
		"delete_project",
		"web",
		json!({ "confirm": "web" }),
	)
	.await
	.expect(200);
	let eve = accept(app, "eve@example.com", false).await;
	assert_eq!(
		projects(app, As::Session(&eve), "acme").await,
		["blog viewer"]
	);
	assert!(
		InvitationProject::query()
			.all(&app.system())
			.await
			.expect("invited projects")
			.iter()
			.all(|row| row.role != leptoskit_cloud::access::ProjectRole::Developer)
	);
}

/// An API token reaches the projects its maker does now, so one made by an
/// admin who is a contributor since works on what they're given alone.
pub async fn a_token_reaches_the_projects_its_maker_does(app: &App) {
	let ana = acme(app).await;
	let cy = app
		.join(As::Session(&ana), "acme", "cy@example.com", "admin")
		.await;
	let cy_id = app.account(As::Session(&cy)).await;
	let (token, _) = app
		.token(As::Session(&cy), "acme", &["read", "manage"], None)
		.await;
	assert_eq!(
		projects(app, As::Bearer(&token), "acme").await,
		["blog admin", "web admin"]
	);
	app.call(
		"set_member_role",
		json!({ "organization": "acme", "account": cy_id, "role": "contributor" }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	assert!(projects(app, As::Bearer(&token), "acme").await.is_empty());

	give(app, &ana, "web", &cy_id, "developer")
		.await
		.expect(200);
	assert_eq!(
		projects(app, As::Bearer(&token), "acme").await,
		["web developer"]
	);
	let set = |project: &str| {
		let args = json!({
			"organization": "acme",
			"project": project,
			"environment": "production",
			"name": "COLOUR",
			"value": "blue",
		});
		let token = token.clone();
		async move { app.call("set_variable", args, As::Bearer(&token)).await }
	};
	set("web").await.expect(200);
	set("blog").await.refused(404, "project_not_found");
}
