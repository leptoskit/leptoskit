//! Organizations, against both databases: making them and choosing the one
//! a session works in, inviting people by email and their joining with the
//! address invited, what each role may do, the last owner staying, and
//! deleting organizations and accounts; and over the routes.

#![cfg(all(
	feature = "postgres",
	feature = "sqlite",
	feature = "axum",
	feature = "organizations"
))]

#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;
#[path = "support/totp.rs"]
mod totp;

use std::collections::BTreeMap;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::header;
use chrono::TimeDelta;
use http_body_util::BodyExt;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthContext;
use leptoskit_auth::AuthError;
use leptoskit_auth::CreateOrganization;
use leptoskit_auth::Event;
use leptoskit_auth::EventKind;
use leptoskit_auth::InvitationOutcome;
use leptoskit_auth::InvitationRow;
use leptoskit_auth::InviteMember;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::Membership;
use leptoskit_auth::OnOrganization;
use leptoskit_auth::Organization;
use leptoskit_auth::OrganizationChange;
use leptoskit_auth::OrganizationNeed;
use leptoskit_auth::OrganizationOptions;
use leptoskit_auth::OrganizationPolicy;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::SignIn;
use leptoskit_auth::SignedIn;
use leptoskit_auth::Transport;
use leptoskit_auth::UpdateOrganization;
use leptoskit_db::Connection;
use leptoskit_db::Db;
use leptoskit_db::Dialect;
use leptoskit_db::Id;
use leptoskit_db::Statement;
use leptoskit_db::Value;
use leptoskit_db::policy;
use leptoskit_db::table;
use postgres::PostgresCluster;
use serde_json::Value as Json;
use serde_json::json;
use sha2::Digest as _;
use sha2::Sha256;
use tower::ServiceExt;

/// The app's own rows, which only their organization's members see.
#[table(name = "projects")]
#[policy(select, |project, cx| cx.signed_in(|me| cx.exists(Membership::query()
	.filter(|member| member.organization_id.eq(project.organization_id)
		& member.account_id.eq(me.account)))))]
pub struct Project {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	pub name: String,
}

/// Both databases, each with every table, including the pack's.
async fn databases(cluster: Option<&PostgresCluster>) -> Vec<Db> {
	let mut databases = vec![Db::connect("sqlite::memory:").await.unwrap()];

	if let Some(cluster) = cluster {
		databases.push(Db::connect(&cluster.database()).await.unwrap());
	}

	for db in &databases {
		leptoskit_db::testing::create_tables(db).await.unwrap();
	}

	databases
}

fn request() -> RequestInfo {
	RequestInfo {
		ip: Some("203.0.113.9".parse().unwrap()),
		user_agent: Some("Mozilla/5.0 (Macintosh; Intel Mac OS X 14.5) Firefox/131.0".into()),
		..RequestInfo::default()
	}
}

/// The app's options: a `billing` role of its own, and members who may
/// also read projects.
fn options() -> OrganizationOptions {
	OrganizationOptions {
		roles: BTreeMap::from([
			(
				"billing".to_owned(),
				vec!["billing:manage".to_owned(), "members:read".to_owned()],
			),
			("member".to_owned(), vec!["projects:read".to_owned()]),
		]),
		..OrganizationOptions::default()
	}
}

fn auth_with(db: &Db, mailbox: &Mailbox, options: OrganizationOptions) -> Auth {
	Auth::builder(db, Keys::single("test", [9; 32]))
		.app_name("Notes")
		.mailer(mailbox.clone())
		.origin("https://notes.example")
		.organizations(options)
		.build()
		.unwrap()
}

fn auth(db: &Db, mailbox: &Mailbox) -> Auth {
	auth_with(db, mailbox, options())
}

async fn try_sign_in(
	auth: &Auth,
	mailbox: &Mailbox,
	address: &str,
	request: &RequestInfo,
) -> leptoskit_auth::Result<SignIn> {
	auth.send_email_code(address, request).await?;
	let mail = mailbox.latest_to(address).unwrap();
	let code = mail.subject.rsplit(' ').next().unwrap().to_owned();
	let step = auth.verify_email_code(address, &code, request).await?;
	Ok(step.signed_in().expect("no second step"))
}

async fn sign_in(auth: &Auth, mailbox: &Mailbox, address: &str) -> SignedIn {
	try_sign_in(auth, mailbox, address, &request())
		.await
		.unwrap()
		.signed_in()
}

fn named(name: &str) -> CreateOrganization {
	CreateOrganization {
		name: name.to_owned(),
		slug: None,
	}
}

fn invite(email: &str, role: Option<&str>) -> InviteMember {
	InviteMember {
		email: email.to_owned(),
		role: role.map(str::to_owned),
	}
}

/// The token in the newest invitation emailed to `address`.
fn invitation_token(mailbox: &Mailbox, address: &str) -> String {
	let mail = mailbox.latest_to(address).unwrap();
	let (_, rest) = mail.text.split_once("invitation=").unwrap();
	rest.split_whitespace().next().unwrap().to_owned()
}

/// Changes one pack row as time passing would: `SET {assignments} WHERE
/// id = $2`.
async fn age(db: &Db, table: &str, assignments: &str, values: [Value; 2]) {
	let system = db.system("test: age a row");

	let (table, first, second) = match system.dialect() {
		Dialect::Postgres => (format!("auth.{table}"), "$1", "$2"),
		Dialect::Sqlite => (format!("auth_{table}"), "?1", "?2"),
	};

	let changed = system
		.execute(Statement {
			sql: format!(
				"UPDATE {table} SET {} WHERE id = {second}",
				assignments.replace("$1", first)
			),
			args: values.to_vec(),
		})
		.await
		.unwrap();
	assert_eq!(changed, 1);
}

fn refused<T: std::fmt::Debug>(result: leptoskit_auth::Result<T>) -> String {
	match result {
		Err(AuthError::OrganizationRefused(reason)) => reason.into_owned(),
		other => panic!("expected a refusal, got {other:?}"),
	}
}

#[tokio::test]
async fn people_make_organizations_and_choose_the_one_they_work_in() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		assert!(auth.has_organizations());
		assert!(auth.organizations_of(ada.account).await.unwrap().is_empty());
		assert_eq!(auth.active_organization(&ada).await.unwrap(), None);

		// The slug comes from the name, or is chosen.
		let acme = auth
			.create_organization(&ada, &named("  Acme, Inc. "), &request())
			.await
			.unwrap();
		assert_eq!(
			(acme.name.as_str(), acme.slug.as_str()),
			("Acme, Inc.", "acme-inc")
		);
		assert_eq!((acme.role.as_str(), acme.members), ("owner", 1));
		assert!(acme.can("billing:manage") && acme.can("members:manage"));
		let again = auth
			.create_organization(&ada, &named("Acme Inc"), &request())
			.await
			.unwrap();
		assert_eq!(again.slug, "acme-inc-2");
		let chosen = CreateOrganization {
			name: "Labs".into(),
			slug: Some("acme-inc".into()),
		};
		assert!(matches!(
			auth.create_organization(&ada, &chosen, &request()).await,
			Err(AuthError::SlugTaken)
		));

		let bad = CreateOrganization {
			name: "Labs".into(),
			slug: Some("Not A Slug".into()),
		};
		refused(auth.create_organization(&ada, &bad, &request()).await);
		assert!(matches!(
			auth.create_organization(&ada, &named("   "), &request())
				.await,
			Err(AuthError::InvalidName)
		));

		// Making one works in it; choosing another, or none, too.
		let active = auth.active_organization(&ada).await.unwrap().unwrap();
		assert_eq!(active.id, again.id);
		let chosen = auth
			.choose_organization(&ada, Some(acme.id))
			.await
			.unwrap()
			.unwrap();
		assert_eq!((chosen.id, chosen.role.as_str()), (acme.id, "owner"));
		assert_eq!(
			auth.organizations_of(ada.account)
				.await
				.unwrap()
				.iter()
				.map(|organization| organization.slug.as_str())
				.collect::<Vec<_>>(),
			["acme-inc", "acme-inc-2"]
		);

		// A new sign-in starts where the last one was.
		let later = try_sign_in(&auth, &mailbox, "ada@example.com", &request())
			.await
			.unwrap();
		assert_eq!(later.session.organization_id, Some(acme.id));
		auth.choose_organization(&ada, None).await.unwrap();
		assert_eq!(auth.active_organization(&ada).await.unwrap(), None);

		// Someone outside sees nothing of it.
		let grace = sign_in(&auth, &mailbox, "grace@example.org").await;
		assert!(matches!(
			auth.organization(&grace, acme.id).await,
			Err(AuthError::NotFound)
		));
		assert!(matches!(
			auth.choose_organization(&grace, Some(acme.id)).await,
			Err(AuthError::NotFound)
		));

		// Owners change its name, slug and logo; the logo must be https,
		// and an empty one removes it.
		let edits = UpdateOrganization {
			name: Some("Acme".into()),
			slug: Some("acme".into()),
			image_url: Some("https://cdn.example/acme.png".into()),
		};
		let changed = auth
			.update_organization(&ada, acme.id, &edits)
			.await
			.unwrap();
		assert_eq!(
			(
				changed.name.as_str(),
				changed.slug.as_str(),
				changed.image_url.as_deref()
			),
			("Acme", "acme", Some("https://cdn.example/acme.png"))
		);
		let insecure = UpdateOrganization {
			image_url: Some("http://cdn.example/acme.png".into()),
			..UpdateOrganization::default()
		};
		refused(auth.update_organization(&ada, acme.id, &insecure).await);
		let removed = UpdateOrganization {
			image_url: Some(String::new()),
			..UpdateOrganization::default()
		};
		assert_eq!(
			auth.update_organization(&ada, acme.id, &removed)
				.await
				.unwrap()
				.image_url,
			None
		);
		let taken = UpdateOrganization {
			slug: Some("acme-inc-2".into()),
			..UpdateOrganization::default()
		};

		assert!(matches!(
			auth.update_organization(&ada, acme.id, &taken).await,
			Err(AuthError::SlugTaken)
		));

		// The trail says so.
		let kinds: Vec<EventKind> = Event::query()
			.filter(|event| event.account_id.eq(Some(ada.account)))
			.all(&db.system("test: events"))
			.await
			.unwrap()
			.into_iter()
			.map(|event| event.kind)
			.collect();
		assert_eq!(
			kinds
				.iter()
				.filter(|kind| **kind == EventKind::OrganizationCreated)
				.count(),
			2
		);
	}
}

#[tokio::test]
async fn people_make_as_many_as_the_app_lets_them() {
	let db = databases(None).await.remove(0);
	let mailbox = Mailbox::new();
	let few = auth_with(
		&db,
		&mailbox,
		OrganizationOptions {
			max_owned: 1,
			..OrganizationOptions::default()
		},
	);
	let ada = sign_in(&few, &mailbox, "ada@example.com").await;
	few.create_organization(&ada, &named("One"), &request())
		.await
		.unwrap();
	refused(
		few.create_organization(&ada, &named("Two"), &request())
			.await,
	);

	// Only the app's code makes them, when people may not.
	let app_made = auth_with(
		&db,
		&mailbox,
		OrganizationOptions {
			self_serve: false,
			..OrganizationOptions::default()
		},
	);
	assert!(matches!(
		app_made
			.create_organization(&ada, &named("Three"), &request())
			.await,
		Err(AuthError::Unsupported(_))
	));
	let made = app_made
		.create_organization_for(ada.account, &named("Three"), &request())
		.await
		.unwrap();
	assert_eq!(made.role, "owner");

	// Bad options don't build.
	for options in [
		OrganizationOptions {
			default_role: "owner".into(),
			..OrganizationOptions::default()
		},
		OrganizationOptions {
			default_role: "nobody".into(),
			..OrganizationOptions::default()
		},
		OrganizationOptions {
			invitation_page: "join".into(),
			..OrganizationOptions::default()
		},
		OrganizationOptions {
			roles: BTreeMap::from([("Billing".to_owned(), Vec::new())]),
			..OrganizationOptions::default()
		},
		OrganizationOptions {
			roles: BTreeMap::from([("billing".to_owned(), vec!["manage".to_owned()])]),
			..OrganizationOptions::default()
		},
	] {
		let built = Auth::builder(&db, Keys::single("test", [9; 32]))
			.mailer(mailbox.clone())
			.organizations(options.clone())
			.build();
		assert!(matches!(built, Err(AuthError::Config(_))), "{options:?}");
	}

	// Without organizations, there are none.
	let plain = Auth::builder(&db, Keys::single("test", [9; 32]))
		.mailer(mailbox.clone())
		.build()
		.unwrap();
	assert!(!plain.has_organizations());
	assert!(matches!(
		plain.organizations_of(ada.account).await,
		Err(AuthError::Unsupported(_))
	));
	assert_eq!(plain.active_organization(&ada).await.unwrap(), None);
	assert!(matches!(
		plain.organization_roles(),
		Err(AuthError::Unsupported(_))
	));
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "one invitation's whole life, on each database"
)]
async fn invited_people_join_with_the_address_invited() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let acme = auth
			.create_organization(&ada, &named("Acme"), &request())
			.await
			.unwrap();

		// The email says who invited them, to what, and links to the page.
		let sent = auth
			.invite(
				&ada,
				acme.id,
				&invite(" Grace@Example.org ", None),
				&request(),
			)
			.await
			.unwrap();
		assert_eq!(sent.email.as_str(), "grace@example.org");
		assert_eq!(sent.role, "member");
		assert_eq!(
			sent.invited_by.as_ref().map(|email| email.as_str()),
			Some("ada@example.com")
		);
		let mail = mailbox.latest_to("grace@example.org").unwrap();
		assert_eq!(mail.subject, "Join Acme on Notes");
		assert!(
			mail.text.contains("ada@example.com has invited you"),
			"{}",
			mail.text
		);
		assert!(mail.text.contains("https://notes.example/join?invitation="));

		assert!(mail.html.unwrap().contains("Join Acme"));
		let token = invitation_token(&mailbox, "grace@example.org");

		// Whoever holds the link sees what it's for.
		let pending = auth.invitation_for_link(&token).await.unwrap();
		assert_eq!(
			(pending.organization.as_str(), pending.role.as_str()),
			("Acme", "member")
		);
		assert!(matches!(
			auth.invitation_for_link("not-a-token").await,
			Err(AuthError::InvalidInvitation)
		));
		assert_eq!(auth.invitations(&ada, acme.id).await.unwrap().len(), 1);

		// Someone signed in with another address can't use it.
		let lin = sign_in(&auth, &mailbox, "lin@example.net").await;
		refused(auth.accept_invitation(&lin, &token, &request()).await);
		assert!(auth.my_invitations(&lin).await.unwrap().is_empty());

		// Grace signs in with the address, sees it waiting, and joins.
		let grace = sign_in(&auth, &mailbox, "grace@example.org").await;
		let mine = auth.my_invitations(&grace).await.unwrap();
		assert_eq!(mine.len(), 1);
		assert_eq!(mine[0].organization_id, acme.id);
		let joined = auth
			.accept_invitation(&grace, &token, &request())
			.await
			.unwrap();
		assert_eq!(
			(joined.id, joined.role.as_str(), joined.members),
			(acme.id, "member", 2)
		);
		assert_eq!(
			auth.active_organization(&grace).await.unwrap().unwrap().id,
			acme.id
		);
		assert!(matches!(
			auth.accept_invitation(&grace, &token, &request()).await,
			Err(AuthError::InvalidInvitation)
		));

		assert!(auth.invitations(&ada, acme.id).await.unwrap().is_empty());
		let members = auth.members(&ada, acme.id).await.unwrap();
		assert_eq!(
			members
				.iter()
				.map(|member| (
					member.email.as_ref().unwrap().as_str(),
					member.role.as_str(),
					member.you
				))
				.collect::<Vec<_>>(),
			[
				("ada@example.com", "owner", true),
				("grace@example.org", "member", false)
			]
		);

		// Inviting someone already there says so.
		refused(
			auth.invite(
				&ada,
				acme.id,
				&invite("grace@example.org", None),
				&request(),
			)
			.await,
		);

		// A second invitation replaces the first, whose link stops working.
		auth.invite(
			&ada,
			acme.id,
			&invite("lin@example.net", Some("billing")),
			&request(),
		)
		.await
		.unwrap();
		let first = invitation_token(&mailbox, "lin@example.net");
		let second = auth
			.invite(
				&ada,
				acme.id,
				&invite("lin@example.net", Some("billing")),
				&request(),
			)
			.await
			.unwrap();
		assert!(matches!(
			auth.invitation_for_link(&first).await,
			Err(AuthError::InvalidInvitation)
		));
		assert_eq!(auth.invitations(&ada, acme.id).await.unwrap().len(), 1);

		// Lin declines it from their list; its link stops working.
		let waiting = auth.my_invitations(&lin).await.unwrap();
		assert_eq!(waiting[0].id, second.id);
		let token = invitation_token(&mailbox, "lin@example.net");
		auth.decline_invitation(&lin, second.id).await.unwrap();
		assert!(matches!(
			auth.invitation_for_link(&token).await,
			Err(AuthError::InvalidInvitation)
		));

		// A revoked invitation, and an expired one, don't work either.
		let revoked = auth
			.invite(&ada, acme.id, &invite("lin@example.net", None), &request())
			.await
			.unwrap();
		auth.revoke_invitation(&ada, acme.id, revoked.id)
			.await
			.unwrap();
		assert!(matches!(
			auth.accept_invitation_by_id(&lin, revoked.id, &request())
				.await,
			Err(AuthError::InvalidInvitation)
		));
		assert!(matches!(
			auth.revoke_invitation(&ada, acme.id, revoked.id).await,
			Err(AuthError::NotFound)
		));
		let expired = auth
			.invite(&ada, acme.id, &invite("lin@example.net", None), &request())
			.await
			.unwrap();
		age(
			&db,
			"invitations",
			"expires_at = $1",
			[
				Value::Timestamp(leptoskit_db::now() - TimeDelta::minutes(1)),
				Value::Uuid(expired.id.uuid()),
			],
		)
		.await;
		assert!(auth.my_invitations(&lin).await.unwrap().is_empty());
		assert!(matches!(
			auth.accept_invitation_by_id(&lin, expired.id, &request())
				.await,
			Err(AuthError::InvalidInvitation)
		));

		// By its ID from their list, with the role it gave.
		let fresh = auth
			.invite(
				&ada,
				acme.id,
				&invite("lin@example.net", Some("billing")),
				&request(),
			)
			.await
			.unwrap();
		let joined = auth
			.accept_invitation_by_id(&lin, fresh.id, &request())
			.await
			.unwrap();
		assert_eq!(joined.role, "billing");
		assert!(joined.can("billing:manage") && !joined.can("members:manage"));

		// The app's rules let members see its rows, and no one else.
		NewProject {
			organization_id: acme.id,
			name: "Launch".into(),
		}
		.insert(&db.system("test: a project"))
		.await
		.unwrap();
		let seen = |person: Option<&SignedIn>| {
			let db = db.with_context(leptoskit_auth::context(person.cloned()));
			async move { Project::query().count(&db).await.unwrap() }
		};
		assert_eq!(seen(Some(&ada)).await, 1);
		assert_eq!(seen(Some(&grace)).await, 1);
		assert_eq!(seen(None).await, 0);
		let outsider = sign_in(&auth, &mailbox, "bo@example.com").await;
		assert_eq!(seen(Some(&outsider)).await, 0);
		assert!(
			Organization::query()
				.all(&db.with_context(leptoskit_auth::context(Some(outsider.clone()))))
				.await
				.unwrap()
				.is_empty()
		);

		assert_eq!(
			Membership::query()
				.count(&db.with_context(leptoskit_auth::context(Some(grace.clone()))))
				.await
				.unwrap(),
			1,
			"people see their own memberships"
		);

		// The trail names the organization on each side.
		let joined = Event::query()
			.filter(|event| {
				event.account_id.eq(Some(grace.account))
					& event.kind.eq(EventKind::OrganizationJoined)
			})
			.first(&db.system("test: events"))
			.await
			.unwrap()
			.unwrap();
		assert_eq!(joined.detail.as_deref(), Some("Acme"));
	}
}

#[tokio::test]
async fn roles_say_who_may_do_what_and_an_owner_stays() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let acme = auth
			.create_organization(&ada, &named("Acme"), &request())
			.await
			.unwrap();
		let mut people = Vec::new();

		for (address, role) in [
			("grace@example.org", "admin"),
			("lin@example.net", "member"),
			("bo@example.com", "billing"),
		] {
			auth.invite(&ada, acme.id, &invite(address, Some(role)), &request())
				.await
				.unwrap();
			let token = invitation_token(&mailbox, address);
			let person = sign_in(&auth, &mailbox, address).await;
			auth.accept_invitation(&person, &token, &request())
				.await
				.unwrap();
			people.push(person);
		}

		let [grace, lin, bo] = <[SignedIn; 3]>::try_from(people).unwrap();

		// What each may do, for the app's own checks too.
		assert!(
			auth.organization_allows(lin.account, acme.id, "projects:read")
				.await
				.unwrap()
		);
		assert!(
			!auth
				.organization_allows(lin.account, acme.id, "billing:manage")
				.await
				.unwrap()
		);
		assert!(
			auth.organization_allows(bo.account, acme.id, "billing:manage")
				.await
				.unwrap()
		);
		assert!(
			auth.organization_allows(ada.account, acme.id, "anything:at-all")
				.await
				.unwrap(),
			"an owner may do everything"
		);
		assert_eq!(
			auth.organization_role(grace.account, acme.id)
				.await
				.unwrap(),
			Some("admin".to_owned())
		);

		// A member sees who's there, but can't invite or change anyone.
		assert_eq!(auth.members(&lin, acme.id).await.unwrap().len(), 4);
		refused(
			auth.invite(&lin, acme.id, &invite("new@example.com", None), &request())
				.await,
		);
		refused(
			auth.set_member_role(&lin, acme.id, bo.account, "member", &request())
				.await,
		);
		refused(
			auth.update_organization(
				&lin,
				acme.id,
				&UpdateOrganization {
					name: Some("Mine now".into()),
					..UpdateOrganization::default()
				},
			)
			.await,
		);

		// An admin manages members, but not owners.
		let changed = auth
			.set_member_role(&grace, acme.id, lin.account, "billing", &request())
			.await
			.unwrap();
		assert_eq!(changed.role, "billing");
		refused(
			auth.set_member_role(&grace, acme.id, lin.account, "owner", &request())
				.await,
		);
		refused(
			auth.set_member_role(&grace, acme.id, ada.account, "member", &request())
				.await,
		);
		refused(
			auth.invite(
				&grace,
				acme.id,
				&invite("new@example.com", Some("owner")),
				&request(),
			)
			.await,
		);
		refused(
			auth.set_member_role(&grace, acme.id, lin.account, "nobody", &request())
				.await,
		);
		refused(
			auth.remove_member(&grace, acme.id, ada.account, &request())
				.await,
		);

		// The last owner can't step down or leave.
		refused(
			auth.set_member_role(&ada, acme.id, ada.account, "admin", &request())
				.await,
		);
		refused(auth.leave_organization(&ada, acme.id, &request()).await);

		// With another owner, they can.
		auth.set_member_role(&ada, acme.id, grace.account, "owner", &request())
			.await
			.unwrap();
		auth.set_member_role(&ada, acme.id, ada.account, "admin", &request())
			.await
			.unwrap();
		assert_eq!(
			auth.members(&grace, acme.id).await.unwrap()[0].account_id,
			grace.account,
			"owners come first"
		);

		// Removing someone stops their sessions working in it.
		assert_eq!(
			auth.active_organization(&bo).await.unwrap().unwrap().id,
			acme.id
		);
		auth.remove_member(&grace, acme.id, bo.account, &request())
			.await
			.unwrap();
		assert_eq!(auth.active_organization(&bo).await.unwrap(), None);
		assert!(matches!(
			auth.members(&bo, acme.id).await,
			Err(AuthError::NotFound)
		));

		// Leaving does too.
		auth.leave_organization(&lin, acme.id, &request())
			.await
			.unwrap();
		assert_eq!(auth.active_organization(&lin).await.unwrap(), None);
		assert_eq!(auth.organization(&ada, acme.id).await.unwrap().members, 2);
	}
}

#[tokio::test]
async fn owners_delete_organizations_and_accounts_take_theirs_along() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let grace = sign_in(&auth, &mailbox, "grace@example.org").await;
		let acme = auth
			.create_organization(&ada, &named("Acme"), &request())
			.await
			.unwrap();
		auth.invite(
			&ada,
			acme.id,
			&invite("grace@example.org", Some("admin")),
			&request(),
		)
		.await
		.unwrap();
		auth.accept_invitation(
			&grace,
			&invitation_token(&mailbox, "grace@example.org"),
			&request(),
		)
		.await
		.unwrap();

		// Only an owner deletes one, and only after a recent sign-in.
		refused(auth.delete_organization(&grace, acme.id, &request()).await);
		let then = leptoskit_db::now() - TimeDelta::minutes(20);
		age(
			&db,
			"sessions",
			"authenticated_at = $1",
			[Value::Timestamp(then), Value::Uuid(ada.session.uuid())],
		)
		.await;
		let stale = SignedIn {
			authenticated_at: then,
			..ada.clone()
		};
		assert!(matches!(
			auth.delete_organization(&stale, acme.id, &request()).await,
			Err(AuthError::Reauthenticate | AuthError::StepUpRequired)
		));

		// An account that is an organization's only owner, with others in
		// it, can't be deleted; alone in one, it takes it along.
		let solo = auth
			.create_organization(&grace, &named("Grace's"), &request())
			.await
			.unwrap();
		let fresh = sign_in(&auth, &mailbox, "ada@example.com").await;
		let refused = auth.delete_own_account(&fresh, &request()).await;
		assert!(
			matches!(&refused, Err(AuthError::DeleteRefused(reason)) if reason.contains("Acme")),
			"{refused:?}"
		);
		auth.set_member_role(&stale, acme.id, grace.account, "owner", &request())
			.await
			.unwrap();
		auth.delete_own_account(&grace, &request()).await.unwrap();
		assert!(matches!(
			auth.organization(&ada, solo.id).await,
			Err(AuthError::NotFound)
		));
		let system = db.system("test: organizations");

		assert_eq!(
			Organization::query()
				.filter(|row| row.id.eq(solo.id))
				.count(&system)
				.await
				.unwrap(),
			0
		);
		assert_eq!(auth.organization(&ada, acme.id).await.unwrap().members, 1);

		// Deleting it takes its members and invitations along.
		let ada = fresh;
		auth.invite(&ada, acme.id, &invite("lin@example.net", None), &request())
			.await
			.unwrap();
		auth.delete_organization(&ada, acme.id, &request())
			.await
			.unwrap();
		assert!(auth.organizations_of(ada.account).await.unwrap().is_empty());
		assert_eq!(auth.active_organization(&ada).await.unwrap(), None);
		assert_eq!(
			leptoskit_auth::Invitation::query()
				.count(&system)
				.await
				.unwrap(),
			0
		);
	}
}

/// What the app's hook heard, in order, across this file's one test that
/// registers it.
static HEARD: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The app's hook: it hears every change, keeps the slug `admin` for its
/// own pages, and keeps an organization with projects from being deleted.
struct Workspaces;

impl OnOrganization for Workspaces {
	async fn on_organization(
		tx: &leptoskit_db::Tx,
		organization: Id<Organization>,
		actor: Option<Id<leptoskit_auth::Account>>,
		change: OrganizationChange<'_>,
	) -> leptoskit_auth::Result<()> {
		let heard = match change {
			OrganizationChange::Create { .. } => "create".to_owned(),
			OrganizationChange::Update { name, slug, .. } => {
				if slug == "admin" {
					return Err(AuthError::organization_refused(format!(
						"`{slug}` is this app's own page"
					)));
				}

				format!("update {name} {slug}")
			}
			OrganizationChange::Delete => {
				let projects = Project::query()
					.filter(|project| project.organization_id.eq(organization))
					.count(tx)
					.await?;

				if projects > 0 {
					return Err(AuthError::organization_refused("delete its projects first"));
				}

				"delete".to_owned()
			}

			OrganizationChange::Invite { email, role } => format!("invite {email} {role}"),
			OrganizationChange::Join { role, how, .. } => format!("join {role} {how:?}"),
			OrganizationChange::Accept {
				account,
				membership,
				..
			} => {
				// The membership is there, to point at.
				let theirs = Membership::query()
					.filter(|row| row.id.eq(membership) & row.account_id.eq(account))
					.count(tx)
					.await?;
				format!("accept {theirs}")
			}
			OrganizationChange::Role { from, to, .. } => format!("role {from} {to}"),
			OrganizationChange::Leave { role, how, .. } => format!("leave {role} {how:?}"),
			_ => "something new".to_owned(),
		};
		let by = if actor.is_some() {
			"person"
		} else {
			"provider"
		};

		HEARD.lock().unwrap().push(format!("{heard} by {by}"));
		Ok(())
	}
}

#[tokio::test]
async fn an_organizations_policy_asks_for_a_second_step_or_a_recent_sign_in() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let acme = auth
			.create_organization(&ada, &named("Acme"), &request())
			.await
			.unwrap();
		auth.invite(
			&ada,
			acme.id,
			&invite("grace@example.org", Some("admin")),
			&request(),
		)
		.await
		.unwrap();
		let token = invitation_token(&mailbox, "grace@example.org");
		let grace = sign_in(&auth, &mailbox, "grace@example.org").await;

		auth.accept_invitation(&grace, &token, &request())
			.await
			.unwrap();
		let second_step = OrganizationPolicy {
			require_second_step: true,
			..OrganizationPolicy::default()
		};

		// Nothing is asked until an owner asks, and only owners may: the
		// policy is single sign-on's to set.
		assert_eq!(
			auth.organization_policy(&ada, acme.id).await.unwrap(),
			OrganizationPolicy::default()
		);
		refused(auth.organization_policy(&grace, acme.id).await);
		refused(
			auth.set_organization_policy(&grace, acme.id, &second_step, &request())
				.await,
		);

		// A policy that would shut out the owner setting it is refused,
		// saying what to do first; so are hours out of range.
		let why = refused(
			auth.set_organization_policy(&ada, acme.id, &second_step, &request())
				.await,
		);
		assert!(why.contains("two-step verification first"), "{why}");

		for hours in [0, 721] {
			let wrong = OrganizationPolicy {
				session_hours: Some(hours),
				..OrganizationPolicy::default()
			};
			let why = refused(
				auth.set_organization_policy(&ada, acme.id, &wrong, &request())
					.await,
			);
			assert!(why.contains("1 hour to 720 hours"), "{why}");
		}

		let setup = auth.begin_totp(&ada).await.unwrap();
		let ada_stepped = auth
			.confirm_totp(&ada, &totp::totp(&setup.secret, 0), &request())
			.await
			.unwrap()
			.sign_in
			.signed_in();
		auth.set_organization_policy(&ada_stepped, acme.id, &second_step, &request())
			.await
			.unwrap();

		// Grace stays a member, but her session can't work in Acme or
		// manage it until she uses a second step, which she has yet to set
		// up.
		let needed = OrganizationNeed::SecondStep { enrolled: false };
		assert_eq!(
			auth.organization_needs(&grace, acme.id).await.unwrap(),
			Some(needed.clone())
		);
		assert_eq!(
			auth.organization(&grace, acme.id).await.unwrap().needs,
			Some(needed.clone())
		);
		assert_eq!(auth.active_organization(&grace).await.unwrap(), None);
		assert!(matches!(
			auth.choose_organization(&grace, Some(acme.id)).await,
			Err(AuthError::OrganizationPolicy(need)) if need == needed
		));
		assert!(matches!(
			auth.invite(
				&grace,
				acme.id,
				&invite("bob@example.net", None),
				&request()
			)
			.await,
			Err(AuthError::OrganizationPolicy(_))
		));
		let setup = auth.begin_totp(&grace).await.unwrap();
		let grace_stepped = auth
			.confirm_totp(&grace, &totp::totp(&setup.secret, 0), &request())
			.await
			.unwrap()
			.sign_in
			.signed_in();

		assert_eq!(
			auth.organization_needs(&grace, acme.id).await.unwrap(),
			Some(OrganizationNeed::SecondStep { enrolled: true })
		);
		assert_eq!(
			auth.choose_organization(&grace_stepped, Some(acme.id))
				.await
				.unwrap()
				.map(|active| active.id),
			Some(acme.id)
		);
		assert!(auth.members(&grace_stepped, acme.id).await.is_ok());

		// Asking for a sign-in within eight hours stops older sessions, and
		// her own organization list says why.
		let recent = OrganizationPolicy {
			session_hours: Some(8),
			..second_step.clone()
		};
		assert_eq!(
			auth.set_organization_policy(&ada_stepped, acme.id, &recent, &request())
				.await
				.unwrap(),
			recent
		);
		let yesterday = SignedIn {
			authenticated_at: leptoskit_db::now() - TimeDelta::hours(9),
			..grace_stepped.clone()
		};
		assert_eq!(
			auth.my_organizations(&yesterday).await.unwrap()[0].needs,
			Some(OrganizationNeed::SignInAgain { hours: 8 })
		);
		assert_eq!(auth.active_organization(&yesterday).await.unwrap(), None);
		assert!(
			auth.active_organization(&grace_stepped)
				.await
				.unwrap()
				.is_some()
		);

		// Anyone may still leave.
		auth.leave_organization(&yesterday, acme.id, &request())
			.await
			.unwrap();
		assert!(
			auth.organizations_of(grace.account)
				.await
				.unwrap()
				.is_empty()
		);
	}
}

#[tokio::test]
async fn the_apps_hook_hears_each_change_and_may_refuse() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		HEARD.lock().unwrap().clear();
		let mailbox = Mailbox::new();
		let auth = Auth::builder(&db, Keys::single("test", [9; 32]))
			.app_name("Notes")
			.mailer(mailbox.clone())
			.origin("https://notes.example")
			.organizations(options())
			.on_organization::<Workspaces>()
			.build()
			.unwrap();
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let bob = sign_in(&auth, &mailbox, "bob@example.com").await;
		let acme = auth
			.create_organization(&ada, &named("Acme"), &request())
			.await
			.unwrap();

		// A refusal says the app's reason and changes nothing.
		let admin = UpdateOrganization {
			slug: Some("admin".to_owned()),
			..UpdateOrganization::default()
		};
		assert_eq!(
			refused(auth.update_organization(&ada, acme.id, &admin).await),
			"`admin` is this app's own page"
		);
		assert_eq!(auth.organization(&ada, acme.id).await.unwrap().slug, "acme");
		let renamed = UpdateOrganization {
			name: Some("Acme Labs".to_owned()),
			..UpdateOrganization::default()
		};
		auth.update_organization(&ada, acme.id, &renamed)
			.await
			.unwrap();

		auth.invite(&ada, acme.id, &invite("bob@example.com", None), &request())
			.await
			.unwrap();
		auth.accept_invitation(
			&bob,
			&invitation_token(&mailbox, "bob@example.com"),
			&request(),
		)
		.await
		.unwrap();
		auth.set_member_role(&ada, acme.id, bob.account, "billing", &request())
			.await
			.unwrap();
		auth.remove_member(&ada, acme.id, bob.account, &request())
			.await
			.unwrap();

		// Its projects keep it, until they go.
		let system = db.system("test: the app's projects");
		NewProject {
			organization_id: acme.id,
			name: "Roadrunner".to_owned(),
		}
		.insert(&system)
		.await
		.unwrap();
		assert_eq!(
			refused(auth.delete_organization(&ada, acme.id, &request()).await),
			"delete its projects first"
		);
		assert_eq!(auth.organization(&ada, acme.id).await.unwrap().members, 1);
		Project::query()
			.filter(|project| project.organization_id.eq(acme.id))
			.delete(&system)
			.await
			.unwrap();
		auth.delete_organization(&ada, acme.id, &request())
			.await
			.unwrap();

		// An account alone in its organization takes it along, telling the
		// hook; a membership the account's deletion ends doesn't.
		let solo = auth
			.create_organization(&bob, &named("Bob's"), &request())
			.await
			.unwrap();
		auth.delete_own_account(&bob, &request()).await.unwrap();
		assert_eq!(
			Organization::query()
				.filter(|row| row.id.eq(solo.id))
				.count(&system)
				.await
				.unwrap(),
			0
		);

		assert_eq!(
			*HEARD.lock().unwrap(),
			[
				"create by person",
				"update Acme Labs acme by person",
				"invite bob@example.com member by person",
				"join member Invitation { invited_by: Some(ADA) } by person",
				"accept 1 by person",
				"role member billing by person",
				"leave billing Removed by person",
				"delete by person",
				"create by person",
				"delete by person",
			]
			.map(|line| line.replace("ADA", &format!("{:?}", ada.account)))
		);
	}
}

#[tokio::test]
async fn the_apps_own_code_changes_organizations_in_its_transaction() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = Auth::builder(&db, Keys::single("test", [9; 32]))
			.app_name("Notes")
			.mailer(mailbox.clone())
			.origin("https://notes.example")
			.organizations(options())
			.on_organization::<Counted>()
			.build()
			.unwrap();
		let told = TOLD.load(Ordering::SeqCst);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let bob = sign_in(&auth, &mailbox, "bob@example.com").await;

		// The tables' rules let a request write none of it, so the app's
		// code acts as the system for this part of the request.
		let request = db.with_context(leptoskit_db::Context::new().with(ada.clone()));
		let tx = request.begin().await.unwrap();
		let refused = leptoskit_auth::organization_rows(&tx)
			.create("acme", "Acme", ada.account)
			.await;
		assert!(
			matches!(&refused, Err(AuthError::Db(error)) if error.is_forbidden()),
			"{refused:?}"
		);
		tx.rollback().await.unwrap();

		let tx = request.begin().await.unwrap();
		let system = tx.system("the app's own teams").unwrap();
		let rows = leptoskit_auth::organization_rows(&system);
		let acme = rows.create("acme", "Acme", ada.account).await.unwrap();
		let membership = rows
			.add_member(acme.id, bob.account, "billing")
			.await
			.unwrap();
		rows.set_role(membership.id, "member").await.unwrap();
		rows.rename(acme.id, "acme-labs", "Acme Labs")
			.await
			.unwrap();

		// An invitation the app keeps, with its own token and email, opens
		// on auth's link page too.
		let token = "an-invitation-token-the-app-made";
		let lin = leptoskit_db::Email::parse("lin@example.net").unwrap();
		let invitation = rows
			.invite(InvitationRow {
				organization: acme.id,
				email: &lin,
				role: "member",
				token_hash: &Sha256::digest(token.as_bytes()),
				expires_at: leptoskit_db::now() + TimeDelta::days(7),
				invited_by: Some(ada.account),
			})
			.await
			.unwrap();
		tx.commit().await.unwrap();

		let shown = auth.organization(&ada, acme.id).await.unwrap();
		assert_eq!((shown.slug.as_str(), shown.members), ("acme-labs", 2));
		let members = auth.members(&ada, acme.id).await.unwrap();
		assert!(
			members
				.iter()
				.any(|member| member.account_id == bob.account && member.role == "member")
		);
		let link = auth.invitation_for_link(token).await.unwrap();
		assert_eq!(
			(link.id, link.organization.as_str()),
			(invitation.id, "Acme Labs")
		);

		let system = db.system("the app's own teams");
		let rows = leptoskit_auth::organization_rows(&system);
		assert!(matches!(
			rows.create("acme-labs", "Another", bob.account).await,
			Err(AuthError::SlugTaken)
		));

		// Taking someone out stops their session working in it; closing an
		// invitation stops its link.
		auth.choose_organization(&bob, Some(acme.id)).await.unwrap();
		rows.remove_member(&membership).await.unwrap();
		assert_eq!(auth.active_organization(&bob).await.unwrap(), None);
		assert!(
			rows.close_invitation(invitation.id, InvitationOutcome::Revoked)
				.await
				.unwrap()
		);
		assert!(matches!(
			auth.invitation_for_link(token).await,
			Err(AuthError::InvalidInvitation)
		));
		rows.delete(acme.id).await.unwrap();
		assert!(auth.organizations_of(ada.account).await.unwrap().is_empty());

		// None of it went through the hook: the app keeps its own records.
		assert_eq!(TOLD.load(Ordering::SeqCst), told);
	}
}

/// How often [`Counted`] was told of a change.
static TOLD: AtomicUsize = AtomicUsize::new(0);

/// A hook that counts what it's told.
struct Counted;

impl OnOrganization for Counted {
	fn on_organization(
		_: &leptoskit_db::Tx,
		_: Id<Organization>,
		_: Option<Id<leptoskit_auth::Account>>,
		_: OrganizationChange<'_>,
	) -> impl Future<Output = leptoskit_auth::Result<()>> + Send {
		TOLD.fetch_add(1, Ordering::SeqCst);
		std::future::ready(Ok(()))
	}
}

async fn call(
	router: &Router,
	method: &str,
	path: &str,
	access: Option<&str>,
	body: Option<Json>,
) -> (u16, Json) {
	let mut builder = Request::builder().method(method).uri(path);

	if let Some(access) = access {
		builder = builder.header(header::AUTHORIZATION, format!("Bearer {access}"));
	}

	if body.is_some() {
		builder = builder.header(header::CONTENT_TYPE, "application/json");
	}

	let request = builder
		.body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
		.unwrap();
	let response = router.clone().oneshot(request).await.unwrap();
	let status = response.status().as_u16();
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	(status, serde_json::from_slice(&bytes).unwrap_or(Json::Null))
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "every route, in the order a person uses them"
)]
async fn the_routes_serve_organizations() {
	let db = leptoskit_db::testing::sqlite().await;
	let mailbox = Mailbox::new();
	let auth = auth(&db, &mailbox);
	let bearer = RequestInfo {
		transport: Transport::Bearer,
		..request()
	};
	let ada = try_sign_in(&auth, &mailbox, "ada@example.com", &bearer)
		.await
		.unwrap();
	let access = ada.tokens().unwrap().access_token;
	let grace = try_sign_in(&auth, &mailbox, "grace@example.org", &bearer)
		.await
		.unwrap();
	let grace_access = grace.tokens().unwrap().access_token;

	let router = Router::new().merge(auth.router()).layer(auth.layer());

	assert_eq!(
		call(&router, "GET", "/auth/organizations", None, None)
			.await
			.0,
		401
	);
	let (status, created) = call(
		&router,
		"POST",
		"/auth/organizations",
		Some(&access),
		Some(json!({ "name": "Acme" })),
	)
	.await;
	assert_eq!(status, 201, "{created}");
	assert_eq!(created["slug"], "acme");
	let id = created["id"].as_str().unwrap().to_owned();
	let (status, clash) = call(
		&router,
		"POST",
		"/auth/organizations",
		Some(&access),
		Some(json!({ "name": "Other", "slug": "acme" })),
	)
	.await;
	assert_eq!((status, clash["error"].as_str()), (409, Some("slug_taken")));

	// Its owner reads and sets its policy; a sign-in an hour long is
	// asked of everyone from then on.
	let policy = format!("/auth/organizations/{id}/policy");
	let (status, read) = call(&router, "GET", &policy, Some(&access), None).await;
	assert_eq!(status, 200, "{read}");
	assert_eq!(
		read,
		json!({ "require_sso": false, "require_second_step": false, "session_hours": null })
	);
	let (status, set) = call(
		&router,
		"POST",
		&policy,
		Some(&access),
		Some(json!({ "session_hours": 1 })),
	)
	.await;
	assert_eq!((status, &set["session_hours"]), (200, &json!(1)), "{set}");
	let (status, outside) = call(&router, "GET", &policy, Some(&grace_access), None).await;
	assert_eq!(
		(status, outside["error"].as_str()),
		(404, Some("not_found"))
	);

	// The roles to choose from: the built-in ones, then the app's.
	let (status, roles) = call(
		&router,
		"GET",
		"/auth/organizations/roles",
		Some(&access),
		None,
	)
	.await;
	assert_eq!(status, 200, "{roles}");
	let names: Vec<&str> = roles
		.as_array()
		.unwrap()
		.iter()
		.map(|role| role["name"].as_str().unwrap())
		.collect();
	assert_eq!(names, ["owner", "admin", "member", "billing"]);
	assert_eq!(
		roles[2]["permissions"],
		json!(["members:read", "projects:read"])
	);
	assert_eq!(
		roles[3]["permissions"],
		json!(["billing:manage", "members:read"])
	);
	assert_eq!(roles[2]["default"], true, "invitations make members");
	assert_eq!(roles[1]["default"], false);

	// The session says which one it works in.
	let (_, session) = call(&router, "GET", "/auth/session", Some(&access), None).await;
	assert_eq!(session["organization"]["id"], id.as_str());
	assert_eq!(session["organization"]["role"], "owner");
	let (status, _) = call(
		&router,
		"POST",
		"/auth/session/organization",
		Some(&access),
		Some(json!({ "organization_id": null })),
	)
	.await;
	assert_eq!(status, 200);
	let (_, session) = call(&router, "GET", "/auth/session", Some(&access), None).await;
	assert_eq!(session["organization"], Json::Null);

	// Inviting, and joining.
	let (status, invited) = call(
		&router,
		"POST",
		&format!("/auth/organizations/{id}/invitations"),
		Some(&access),
		Some(json!({ "email": "grace@example.org" })),
	)
	.await;
	assert_eq!(status, 201, "{invited}");
	let token = invitation_token(&mailbox, "grace@example.org");
	let (status, link) = call(
		&router,
		"POST",
		"/auth/invitations/link",
		None,
		Some(json!({ "token": token })),
	)
	.await;
	assert_eq!((status, link["organization"].as_str()), (200, Some("Acme")));
	let (_, waiting) = call(
		&router,
		"GET",
		"/auth/invitations",
		Some(&grace_access),
		None,
	)
	.await;
	assert_eq!(waiting.as_array().unwrap().len(), 1);
	let (status, joined) = call(
		&router,
		"POST",
		"/auth/invitations/accept",
		Some(&grace_access),
		Some(json!({ "token": token })),
	)
	.await;

	assert_eq!((status, joined["role"].as_str()), (200, Some("member")));
	let (status, members) = call(
		&router,
		"GET",
		&format!("/auth/organizations/{id}/members"),
		Some(&grace_access),
		None,
	)
	.await;
	assert_eq!((status, members.as_array().unwrap().len()), (200, 2));

	// A member's role refuses what it may not do.
	let (status, refused) = call(
		&router,
		"PATCH",
		&format!("/auth/organizations/{id}"),
		Some(&grace_access),
		Some(json!({ "name": "Mine" })),
	)
	.await;
	assert_eq!(
		(status, refused["error"].as_str()),
		(403, Some("organization_refused"))
	);
	let grace_id = grace.session.account_id;
	let (status, changed) = call(
		&router,
		"PATCH",
		&format!("/auth/organizations/{id}/members/{grace_id}"),
		Some(&access),
		Some(json!({ "role": "admin" })),
	)
	.await;
	assert_eq!((status, changed["role"].as_str()), (200, Some("admin")));
	let (status, _) = call(
		&router,
		"POST",
		&format!("/auth/organizations/{id}/leave"),
		Some(&grace_access),
		None,
	)
	.await;
	assert_eq!(status, 204);
	let (status, gone) = call(
		&router,
		"GET",
		&format!("/auth/organizations/{id}"),
		Some(&grace_access),
		None,
	)
	.await;

	assert_eq!((status, gone["error"].as_str()), (404, Some("not_found")));
	let (status, bad) = call(
		&router,
		"POST",
		"/auth/invitations/accept",
		Some(&grace_access),
		Some(json!({ "token": token })),
	)
	.await;
	assert_eq!(
		(status, bad["error"].as_str()),
		(404, Some("invalid_invitation"))
	);

	// Without organizations, there are no routes, and sessions say none.
	let plain = Auth::builder(&db, Keys::single("test", [9; 32]))
		.mailer(mailbox.clone())
		.build()
		.unwrap();
	let router = Router::new().merge(plain.router()).layer(plain.layer());
	assert_eq!(
		call(&router, "GET", "/auth/organizations", Some(&access), None)
			.await
			.0,
		404
	);
	let (_, session) = call(&router, "GET", "/auth/session", Some(&access), None).await;
	assert_eq!(session["organization"], Json::Null);
}
