//! Operators and organizations, against both databases: finding them,
//! seeing who's in them and how they sign in, and fixing what their owners
//! can't, with a fresh proof each time, the operator on the trail, and
//! never their own membership; and over the routes.

#![cfg(all(
	feature = "postgres",
	feature = "sqlite",
	feature = "axum",
	feature = "organizations"
))]

#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::header;
use chrono::TimeDelta;
use http_body_util::BodyExt;
use leptoskit_auth::Account;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::CreateOrganization;
use leptoskit_auth::CreateSetupLink;
use leptoskit_auth::EmailAddress;
use leptoskit_auth::Event;
use leptoskit_auth::EventKind;
use leptoskit_auth::InviteMember;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::OrganizationOptions;
use leptoskit_auth::OrganizationOverview;
use leptoskit_auth::OrganizationSummary;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::Roles;
use leptoskit_auth::SetupParts;
use leptoskit_auth::SignIn;
use leptoskit_auth::SignedIn;
use leptoskit_auth::Transport;
use leptoskit_db::Connection;
use leptoskit_db::Db;
use leptoskit_db::Dialect;
use leptoskit_db::Id;
use leptoskit_db::Statement;
use leptoskit_db::Value;
use postgres::PostgresCluster;
use serde_json::Value as Json;
use serde_json::json;
use tower::ServiceExt;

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

/// Operators are anyone whose address starts with `support`.
struct Staff;

impl Roles for Staff {
	async fn roles(db: &Db, account: Id<Account>) -> leptoskit_auth::Result<Vec<String>> {
		let emails = EmailAddress::query()
			.filter(|email| email.account_id.eq(account))
			.all(db)
			.await?;
		Ok(emails
			.iter()
			.filter(|email| email.address.as_str().starts_with("support"))
			.map(|_| "admin".to_owned())
			.collect())
	}
}

fn request() -> RequestInfo {
	RequestInfo {
		ip: Some("203.0.113.9".parse().unwrap()),
		..RequestInfo::default()
	}
}

fn auth(db: &Db, mailbox: &Mailbox) -> Auth {
	Auth::builder(db, Keys::single("test", [9; 32]))
		.app_name("Notes")
		.mailer(mailbox.clone())
		.origin("https://notes.example")
		.roles::<Staff>()
		.organizations(OrganizationOptions::default())
		.build()
		.unwrap()
}

fn code(mailbox: &Mailbox, address: &str) -> String {
	let mail = mailbox.latest_to(address).unwrap();
	mail.subject.rsplit(' ').next().unwrap().to_owned()
}

async fn sign_in_by(
	auth: &Auth,
	mailbox: &Mailbox,
	address: &str,
	request: &RequestInfo,
) -> SignIn {
	auth.send_email_code(address, request).await.unwrap();
	let step = auth
		.verify_email_code(address, &code(mailbox, address), request)
		.await
		.unwrap();
	step.signed_in().expect("no second step")
}

async fn sign_in(auth: &Auth, mailbox: &Mailbox, address: &str) -> SignedIn {
	sign_in_by(auth, mailbox, address, &request())
		.await
		.signed_in()
}

async fn organization(
	auth: &Auth,
	owner: &SignedIn,
	name: &str,
) -> Id<leptoskit_auth::Organization> {
	auth.create_organization(
		owner,
		&CreateOrganization {
			name: name.into(),
			slug: None,
		},
		&request(),
	)
	.await
	.unwrap()
	.id
}

/// `member` joins `organization` at `owner`'s invitation.
async fn join(
	auth: &Auth,
	owner: &SignedIn,
	member: &SignedIn,
	address: &str,
	organization: Id<leptoskit_auth::Organization>,
) {
	let invitation = auth
		.invite(
			owner,
			organization,
			&InviteMember {
				email: address.into(),
				role: None,
			},
			&request(),
		)
		.await
		.unwrap();
	auth.accept_invitation_by_id(member, invitation.id, &request())
		.await
		.unwrap();
}

/// The latest event of `kind`.
async fn latest(db: &Db, kind: EventKind) -> Event {
	Event::query()
		.filter(|event| event.kind.eq(kind))
		.all(&db.system("test: read events"))
		.await
		.unwrap()
		.into_iter()
		.max_by_key(|event| event.id)
		.unwrap()
}

/// `me`, as if they signed in twenty minutes ago.
async fn stale(db: &Db, me: &SignedIn) -> SignedIn {
	let then = leptoskit_db::now() - TimeDelta::minutes(20);
	let system = db.system("test: age a session");

	let (table, first, second) = match system.dialect() {
		Dialect::Postgres => ("auth.sessions", "$1", "$2"),
		Dialect::Sqlite => ("auth_sessions", "?1", "?2"),
	};

	system
		.execute(Statement {
			sql: format!("UPDATE {table} SET authenticated_at = {first} WHERE id = {second}"),
			args: vec![Value::Timestamp(then), Value::Uuid(me.session.uuid())],
		})
		.await
		.unwrap();
	SignedIn {
		authenticated_at: then,
		..me.clone()
	}
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "an operator's whole look at organizations"
)]
async fn operators_find_organizations_and_fix_what_owners_cant() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let grace = sign_in(&auth, &mailbox, "grace@example.org").await;
		let support = sign_in(&auth, &mailbox, "support@notes.example").await;
		let acme = organization(&auth, &ada, "Acme").await;
		join(&auth, &ada, &grace, "grace@example.org", acme).await;

		let initech = organization(&auth, &grace, "Initech").await;
		join(&auth, &grace, &support, "support@notes.example", initech).await;
		auth.invite(
			&ada,
			acme,
			&InviteMember {
				email: "lin@example.net".into(),
				role: Some("admin".into()),
			},
			&request(),
		)
		.await
		.unwrap();
		let operator = auth.operator(&support).await.unwrap();

		// Newest first, by part of a name or slug, or by ID, a page at a
		// time.
		let newest = operator.search_organizations("", None).await.unwrap();
		assert_eq!(
			newest
				.iter()
				.map(|found| (found.id, found.members))
				.collect::<Vec<_>>(),
			[(initech, 2), (acme, 2)]
		);
		let next = operator
			.search_organizations("", Some(initech))
			.await
			.unwrap();
		assert_eq!(next.len(), 1);
		assert_eq!(next[0].name, "Acme");

		for query in ["ACM", "acme", &acme.to_string()] {
			let found = operator.search_organizations(query, None).await.unwrap();
			assert_eq!(
				found.iter().map(|found| found.id).collect::<Vec<_>>(),
				[acme],
				"{query}"
			);
		}

		assert!(
			operator
				.search_organizations("100%", None)
				.await
				.unwrap()
				.is_empty()
		);

		// Inside one: who's in it, who's invited, and how it signs in.
		let overview = operator.organization_overview(acme).await.unwrap();
		assert_eq!(
			overview
				.members
				.iter()
				.map(|member| (member.account_id, member.role.as_str(), member.you))
				.collect::<Vec<_>>(),
			[
				(ada.account, "owner", false),
				(grace.account, "member", false)
			]
		);
		assert_eq!(overview.invitations.len(), 1);
		assert_eq!(overview.invitations[0].role, "admin");
		assert!(overview.domains.is_empty());
		assert!(!overview.policy.require_sso);
		assert!(overview.sso.is_none() && overview.directory.is_none());
		assert!(overview.setup_link.is_none());

		assert_eq!(
			overview.offers,
			SetupParts {
				domains: true,
				sso: cfg!(feature = "oauth"),
				directory: cfg!(feature = "scim"),
			}
		);
		assert!(
			operator
				.organization_overview(initech)
				.await
				.unwrap()
				.members
				.iter()
				.any(|member| member.you)
		);
		assert!(matches!(
			operator.organization_overview(Id::new()).await,
			Err(AuthError::NotFound)
		));

		// An account's overview names its organizations.
		let account = operator.overview(grace.account).await.unwrap();
		assert_eq!(
			account
				.organizations
				.iter()
				.map(|joined| (joined.name.as_str(), joined.role.as_str()))
				.collect::<Vec<_>>(),
			[("Acme", "member"), ("Initech", "owner")]
		);

		// Ada left the company: Grace takes over, and the trail names the
		// operator.
		let made = operator
			.set_member_role(acme, grace.account, "owner", &request())
			.await
			.unwrap();
		assert_eq!(made.role, "owner");
		let changed = latest(&db, EventKind::OrganizationRoleChanged).await;
		assert_eq!(
			(changed.account_id, changed.actor_id),
			(Some(grace.account), Some(support.account))
		);
		assert_eq!(changed.detail.as_deref(), Some("Acme: owner"));
		operator
			.remove_member(acme, ada.account, &request())
			.await
			.unwrap();
		let removed = latest(&db, EventKind::OrganizationRemoved).await;
		assert_eq!(
			(removed.account_id, removed.actor_id),
			(Some(ada.account), Some(support.account))
		);

		assert_eq!(
			auth.organization_role(ada.account, acme).await.unwrap(),
			None
		);

		// The last owner stays one, roles are the app's, and operators keep
		// out of their own memberships.
		assert!(matches!(
			operator
				.set_member_role(acme, grace.account, "member", &request())
				.await,
			Err(AuthError::OrganizationRefused(_))
		));
		assert!(matches!(
			operator
				.remove_member(acme, grace.account, &request())
				.await,
			Err(AuthError::OrganizationRefused(_))
		));
		assert!(matches!(
			operator
				.set_member_role(initech, grace.account, "wizard", &request())
				.await,
			Err(AuthError::OrganizationRefused(_))
		));
		assert!(matches!(
			operator
				.set_member_role(initech, support.account, "owner", &request())
				.await,
			Err(AuthError::OperatorRefused(_))
		));
		assert!(matches!(
			operator.remove_member(acme, ada.account, &request()).await,
			Err(AuthError::NotFound)
		));

		// A setup link for its IT admin names the app, not the operator.
		let made = operator
			.create_setup_link(
				acme,
				&CreateSetupLink {
					parts: SetupParts {
						domains: true,
						sso: false,
						directory: false,
					},
					email: Some("it@acme.example".into()),
				},
				&request(),
			)
			.await
			.unwrap();
		assert!(made.emailed && made.link.contains("?setup=lksetup_"));
		assert_eq!(made.setup.created_by, None);
		let mail = mailbox.latest_to("it@acme.example").unwrap();
		assert!(!mail.text.contains("support@"));
		let created = latest(&db, EventKind::SetupLinkCreated).await;
		assert_eq!(
			(created.account_id, created.actor_id),
			(Some(support.account), Some(support.account))
		);
		let overview = operator.organization_overview(acme).await.unwrap();

		assert_eq!(overview.setup_link.map(|link| link.id), Some(made.setup.id));
		operator.revoke_setup_link(acme, &request()).await.unwrap();
		assert!(
			operator
				.organization_overview(acme)
				.await
				.unwrap()
				.setup_link
				.is_none()
		);
		assert!(matches!(
			operator.revoke_setup_link(acme, &request()).await,
			Err(AuthError::NotFound)
		));

		// Changes need a fresh proof; looking doesn't.
		let late = auth.operator(&stale(&db, &support).await).await.unwrap();
		late.organization_overview(acme).await.unwrap();
		assert!(matches!(
			late.delete_organization(acme, &request()).await,
			Err(AuthError::Reauthenticate)
		));

		// And deleting one takes its memberships with it.
		operator
			.delete_organization(acme, &request())
			.await
			.unwrap();
		assert!(
			operator
				.search_organizations("acme", None)
				.await
				.unwrap()
				.is_empty()
		);
		assert_eq!(
			auth.organization_role(grace.account, acme).await.unwrap(),
			None
		);
		let deleted = latest(&db, EventKind::OrganizationDeleted).await;
		assert_eq!(deleted.actor_id, Some(support.account));
		assert_eq!(deleted.detail.as_deref(), Some("Acme"));
		assert!(matches!(
			operator.delete_organization(acme, &request()).await,
			Err(AuthError::NotFound)
		));
	}
}

async fn call(
	router: &Router,
	method: &str,
	path: &str,
	access: &str,
	body: Option<Json>,
) -> (u16, Json) {
	let mut builder = Request::builder()
		.method(method)
		.uri(path)
		.header(header::AUTHORIZATION, format!("Bearer {access}"));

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
async fn the_routes_serve_operators_organizations() {
	let db = leptoskit_db::testing::sqlite().await;
	let mailbox = Mailbox::new();
	let auth = auth(&db, &mailbox);
	let bearer = RequestInfo {
		transport: Transport::Bearer,
		..request()
	};
	let ada = sign_in_by(&auth, &mailbox, "ada@example.com", &bearer).await;
	let grace = sign_in(&auth, &mailbox, "grace@example.org").await;
	let acme = organization(&auth, &ada.signed_in(), "Acme").await;
	join(&auth, &ada.signed_in(), &grace, "grace@example.org", acme).await;

	let support = sign_in_by(&auth, &mailbox, "support@notes.example", &bearer).await;
	let access = support.tokens().unwrap().access_token;
	let router = Router::new().merge(auth.router()).layer(auth.layer());

	let (status, refused) = call(
		&router,
		"GET",
		"/auth/operator/organizations",
		&ada.tokens().unwrap().access_token,
		None,
	)
	.await;
	assert_eq!(
		(status, refused["error"].as_str()),
		(403, Some("not_allowed"))
	);

	let (status, found) = call(
		&router,
		"GET",
		"/auth/operator/organizations?q=acm",
		&access,
		None,
	)
	.await;
	assert_eq!(status, 200);
	let found: Vec<OrganizationSummary> = serde_json::from_value(found).unwrap();
	assert_eq!(found[0].id, acme);

	let base = format!("/auth/operator/organizations/{acme}");
	let (status, overview) = call(&router, "GET", &base, &access, None).await;
	assert_eq!(status, 200);
	let overview: OrganizationOverview = serde_json::from_value(overview).unwrap();
	assert_eq!(overview.members.len(), 2);

	let grace_id = grace.account;
	let (status, member) = call(
		&router,
		"POST",
		&format!("{base}/members/{grace_id}/role"),
		&access,
		Some(json!({ "role": "owner" })),
	)
	.await;
	assert_eq!((status, member["role"].as_str()), (200, Some("owner")));

	let (status, made) = call(
		&router,
		"POST",
		&format!("{base}/setup-link"),
		&access,
		Some(json!({ "parts": { "domains": true } })),
	)
	.await;
	assert_eq!(status, 200, "{made}");
	assert_eq!(made["emailed"], json!(false));

	for (path, expected) in [
		(format!("{base}/setup-link/revoke"), 204),
		(
			format!("{base}/members/{}/remove", ada.session.account_id),
			204,
		),
		(format!("{base}/delete"), 204),
		(format!("{base}/delete"), 404),
	] {
		assert_eq!(
			call(&router, "POST", &path, &access, None).await.0,
			expected,
			"{path}"
		);
	}
}

#[tokio::test]
async fn without_organizations_they_are_unsupported() {
	let db = leptoskit_db::testing::sqlite().await;
	let mailbox = Mailbox::new();
	let auth = Auth::builder(&db, Keys::single("test", [9; 32]))
		.mailer(mailbox.clone())
		.origin("https://notes.example")
		.roles::<Staff>()
		.build()
		.unwrap();
	let support = sign_in(&auth, &mailbox, "support@notes.example").await;
	let operator = auth.operator(&support).await.unwrap();

	assert!(matches!(
		operator.search_organizations("", None).await,
		Err(AuthError::Unsupported(_))
	));
	assert!(
		operator
			.overview(support.account)
			.await
			.unwrap()
			.organizations
			.is_empty()
	);
}
