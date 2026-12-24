//! Setup links, against both databases: an owner sends one to the
//! organization's IT admin, who signs in, opens it, and sets up only what it
//! covers without joining the organization, until they say they're done,
//! the owner ends it or makes another, or it expires.

#![cfg(all(
	feature = "postgres",
	feature = "sqlite",
	feature = "axum",
	feature = "oauth",
	feature = "scim"
))]

#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use http_body_util::BodyExt;
use leptoskit_auth::Account;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::CreateOrganization;
use leptoskit_auth::CreateSetupLink;
use leptoskit_auth::DomainRecords;
use leptoskit_auth::Event;
use leptoskit_auth::EventKind;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::Organization;
use leptoskit_auth::OrganizationOptions;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::SETUP_ROLE;
use leptoskit_auth::SetupParts;
use leptoskit_auth::SignIn;
use leptoskit_auth::SignedIn;
use leptoskit_auth::UpdateOrganization;
use leptoskit_db::Db;
use leptoskit_db::Id;
use postgres::PostgresCluster;
use serde_json::Value;
use serde_json::json;
use tower::ServiceExt;

const ORIGIN: &str = "https://notes.example";

/// `TXT` records by name.
#[derive(Clone, Default)]
struct Dns(Arc<Mutex<HashMap<String, Vec<String>>>>);

impl DomainRecords for Dns {
	fn txt(&self, name: &str) -> impl Future<Output = leptoskit_auth::Result<Vec<String>>> + Send {
		std::future::ready(Ok(self
			.0
			.lock()
			.unwrap()
			.get(name)
			.cloned()
			.unwrap_or_default()))
	}
}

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

struct App {
	auth: Auth,
	router: Router,
	mailbox: Mailbox,
	dns: Dns,
}

fn app(db: &Db) -> App {
	let mailbox = Mailbox::new();
	let dns = Dns::default();
	let auth = Auth::builder(db, Keys::single("test", [5; 32]))
		.app_name("Notes")
		.origin(ORIGIN)
		.mailer(mailbox.clone())
		.organizations(OrganizationOptions::default())
		.domain_records(dns.clone())
		.build()
		.unwrap();
	let router = Router::new().merge(auth.router()).layer(auth.layer());
	App {
		auth,
		router,
		mailbox,
		dns,
	}
}

fn request() -> RequestInfo {
	RequestInfo {
		ip: Some("203.0.113.9".parse().unwrap()),
		..RequestInfo::default()
	}
}

fn code(mailbox: &Mailbox, address: &str) -> String {
	let mail = mailbox.latest_to(address).unwrap();
	mail.subject.rsplit(' ').next().unwrap().to_owned()
}

async fn sign_in(app: &App, address: &str) -> SignIn {
	app.auth.send_email_code(address, &request()).await.unwrap();
	let step = app
		.auth
		.verify_email_code(address, &code(&app.mailbox, address), &request())
		.await
		.unwrap();
	step.signed_in().expect("no second step")
}

/// Acme, which `owner` makes, with `acme.com` proven by DNS.
async fn acme(app: &App, owner: &SignedIn) -> Id<Organization> {
	let acme = app
		.auth
		.create_organization(
			owner,
			&CreateOrganization {
				name: "Acme".into(),
				slug: None,
			},
			&request(),
		)
		.await
		.unwrap()
		.id;
	let domain = app
		.auth
		.add_organization_domain(owner, acme, "acme.com", &request())
		.await
		.unwrap();
	app.dns
		.0
		.lock()
		.unwrap()
		.entry(domain.record.name.clone())
		.or_default()
		.push(domain.record.value.clone());
	app.auth
		.check_domain_record(owner, acme, domain.id, &request())
		.await
		.unwrap();
	acme
}

const SSO_AND_DIRECTORY: SetupParts = SetupParts {
	domains: false,
	sso: true,
	directory: true,
};

const DOMAINS: SetupParts = SetupParts {
	domains: true,
	sso: false,
	directory: false,
};

/// The token in a setup link.
fn token_in(link: &str) -> String {
	let (_, token) = link.split_once("?setup=").expect("a setup link");
	token.to_owned()
}

async fn kinds(db: &Db, account: Id<Account>) -> Vec<EventKind> {
	Event::query()
		.filter(|event| event.account_id.eq(Some(account)))
		.all(&db.system("test: read events"))
		.await
		.unwrap()
		.into_iter()
		.map(|event| event.kind)
		.collect()
}

/// Ends every setup link's time, as a week passing would. The tables'
/// own writes are the crate's, so the test writes SQL.
async fn expire_links(db: &Db) {
	use leptoskit_db::Connection;

	let system = db.system("test: expire setup links");

	let (table, first) = match system.dialect() {
		leptoskit_db::Dialect::Postgres => ("auth.setup_links", "$1"),
		leptoskit_db::Dialect::Sqlite => ("auth_setup_links", "?1"),
	};

	system
		.execute(leptoskit_db::Statement {
			sql: format!("UPDATE {table} SET expires_at = {first}"),
			args: vec![leptoskit_db::Value::Timestamp(
				leptoskit_db::now() - chrono::TimeDelta::minutes(1),
			)],
		})
		.await
		.unwrap();
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "one IT admin's setup, start to finish"
)]
async fn the_it_admin_sets_up_only_what_the_link_covers_without_joining() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await.signed_in();
		let acme = acme(&app, &ada).await;
		assert_eq!(app.auth.setup_link(&ada, acme).await.unwrap(), None);

		let made = app
			.auth
			.create_setup_link(
				&ada,
				acme,
				&CreateSetupLink {
					email: Some(" Bob@Contractor.example ".into()),
					parts: SSO_AND_DIRECTORY,
				},
				&request(),
			)
			.await
			.unwrap();
		assert!(made.emailed);
		assert!(
			made.link
				.starts_with(&format!("{ORIGIN}/setup?setup=lksetup_"))
		);
		assert_eq!(
			made.setup
				.email
				.as_ref()
				.map(ToString::to_string)
				.as_deref(),
			Some("bob@contractor.example")
		);
		assert_eq!(made.setup.parts, SSO_AND_DIRECTORY);
		assert_eq!(made.setup.claimed_by, None);
		assert_eq!(
			made.setup
				.created_by
				.as_ref()
				.map(ToString::to_string)
				.as_deref(),
			Some("ada@acme.com")
		);
		assert!(!format!("{made:?}").contains("lksetup_"), "{made:?}");

		let token = token_in(&made.link);
		assert!(made.link.ends_with(&made.setup.token_hint));

		// The email says what it's for, and carries the link.
		let mail = app.mailbox.latest_to("bob@contractor.example").unwrap();
		assert_eq!(mail.subject, "Set up Acme on Notes");
		assert!(
			mail.text.contains(
				"ada@acme.com has asked you to set up single sign-on and directory sync for \
				 Acme on Notes."
			),
			"{}",
			mail.text
		);
		assert!(mail.text.contains(&made.link));

		// Whoever has the link sees what it asks, signed out.
		let asked = app.auth.setup_invitation(None, &token).await.unwrap();
		assert_eq!(asked.organization_id, acme);
		assert_eq!(asked.organization, "Acme");
		assert_eq!(asked.parts, SSO_AND_DIRECTORY);
		assert!(!asked.claimed && !asked.yours);
		assert_eq!(asked.access, None);

		// Only someone with the address it went to may open it.
		let eve = sign_in(&app, "eve@example.com").await.signed_in();
		assert!(matches!(
			app.auth.claim_setup_link(&eve, &token, &request()).await,
			Err(AuthError::OrganizationRefused(_))
		));

		let bob = sign_in(&app, "bob@contractor.example").await.signed_in();
		let access = app
			.auth
			.claim_setup_link(&bob, &token, &request())
			.await
			.unwrap();
		assert_eq!(access.organization.id, acme);
		assert_eq!(access.organization.role, SETUP_ROLE);
		assert_eq!(access.organization.permissions, ["sso:manage"]);
		assert_eq!(access.parts, SSO_AND_DIRECTORY);
		// Opening it again is fine.
		app.auth
			.claim_setup_link(&bob, &token, &request())
			.await
			.unwrap();
		let asked = app.auth.setup_invitation(Some(&bob), &token).await.unwrap();

		assert!(asked.claimed && asked.yours);
		assert_eq!(asked.access, Some(access.organization.clone()));
		// Someone else sees it's taken, and nothing of what it sets up.
		let asked = app.auth.setup_invitation(Some(&eve), &token).await.unwrap();
		assert!(asked.claimed && !asked.yours);
		assert_eq!(asked.access, None);
		assert_eq!(
			app.auth
				.setup_link(&ada, acme)
				.await
				.unwrap()
				.unwrap()
				.claimed_by
				.map(|address| address.to_string())
				.as_deref(),
			Some("bob@contractor.example")
		);

		// Bob sets up the directory and single sign-on.
		let sync = app.auth.organization_directory(&bob, acme).await.unwrap();
		assert_eq!(sync.domains, ["acme.com"]);
		app.auth
			.create_directory_token(&bob, acme, &request())
			.await
			.unwrap();
		let sso = app.auth.organization_sso(&bob, acme).await.unwrap();
		assert_eq!(sso.connection, None);
		assert!(
			matches!(
				app.auth
					.test_organization_sso(&bob, acme, None, &request())
					.await,
				Err(AuthError::NotFound)
			),
			"he may test it, once there's a connection"
		);

		// Nothing else: not the domains, which it doesn't cover, nor
		// anything a member does, nor the link itself.
		assert!(matches!(
			app.auth.organization_domains(&bob, acme).await,
			Err(AuthError::OrganizationRefused(_))
		));
		assert!(matches!(
			app.auth.members(&bob, acme).await,
			Err(AuthError::NotFound)
		));
		assert!(matches!(
			app.auth
				.update_organization(
					&bob,
					acme,
					&UpdateOrganization {
						name: Some("Bob's".into()),
						..UpdateOrganization::default()
					},
				)
				.await,
			Err(AuthError::NotFound)
		));
		assert!(matches!(
			app.auth.setup_link(&bob, acme).await,
			Err(AuthError::NotFound)
		));
		// Nor is he a member, whom the app's own checks would let in.
		assert!(
			app.auth
				.organizations_of(bob.account)
				.await
				.unwrap()
				.is_empty()
		);
		assert_eq!(
			app.auth.organization_role(bob.account, acme).await.unwrap(),
			None
		);

		// Done, the link ends, and so does what it let him do.
		app.auth.finish_setup(&bob, acme, &request()).await.unwrap();
		assert!(matches!(
			app.auth.organization_directory(&bob, acme).await,
			Err(AuthError::NotFound)
		));
		assert_eq!(app.auth.setup_link(&ada, acme).await.unwrap(), None);
		assert!(matches!(
			app.auth.setup_invitation(None, &token).await,
			Err(AuthError::NotFound)
		));
		assert!(matches!(
			app.auth.finish_setup(&bob, acme, &request()).await,
			Err(AuthError::NotFound)
		));

		assert!(
			kinds(&db, ada.account)
				.await
				.contains(&EventKind::SetupLinkCreated)
		);
		let bobs = kinds(&db, bob.account).await;
		for kind in [
			EventKind::SetupLinkClaimed,
			EventKind::DirectoryTokenCreated,
			EventKind::SetupFinished,
		] {
			assert!(bobs.contains(&kind), "{kind:?} in {bobs:?}");
		}
	}
}

#[tokio::test]
async fn a_link_without_an_address_is_the_first_openers_until_it_ends() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await.signed_in();
		let acme = acme(&app, &ada).await;
		let sent = app.mailbox.messages().len();
		let made = app
			.auth
			.create_setup_link(
				&ada,
				acme,
				&CreateSetupLink {
					email: None,
					parts: DOMAINS,
				},
				&request(),
			)
			.await
			.unwrap();
		assert!(!made.emailed);
		assert_eq!(app.mailbox.messages().len(), sent, "only shown");

		let token = token_in(&made.link);

		let grace = sign_in(&app, "grace@it.example").await.signed_in();
		let access = app
			.auth
			.claim_setup_link(&grace, &token, &request())
			.await
			.unwrap();
		assert_eq!(access.organization.permissions, ["domains:manage"]);

		// The first to open it has it.
		let eve = sign_in(&app, "eve@example.com").await.signed_in();
		assert!(matches!(
			app.auth.claim_setup_link(&eve, &token, &request()).await,
			Err(AuthError::OrganizationRefused(_))
		));

		// Grace adds and proves domains, but doesn't remove them, nor
		// choose how people there join: those are the owners'.
		let added = app
			.auth
			.add_organization_domain(&grace, acme, "acme.dev", &request())
			.await
			.unwrap();
		assert_eq!(
			app.auth
				.organization_domains(&grace, acme)
				.await
				.unwrap()
				.len(),
			2
		);
		assert!(matches!(
			app.auth
				.remove_organization_domain(&grace, acme, added.id, &request())
				.await,
			Err(AuthError::NotFound)
		));
		assert!(matches!(
			app.auth.organization_sso(&grace, acme).await,
			Err(AuthError::OrganizationRefused(_))
		));
		assert!(matches!(
			app.auth
				.test_organization_sso(&grace, acme, None, &request())
				.await,
			Err(AuthError::OrganizationRefused(_))
		));

		// Another link ends hers at once.
		let again = app
			.auth
			.create_setup_link(
				&ada,
				acme,
				&CreateSetupLink {
					email: None,
					parts: DOMAINS,
				},
				&request(),
			)
			.await
			.unwrap();
		assert!(matches!(
			app.auth.organization_domains(&grace, acme).await,
			Err(AuthError::NotFound)
		));
		assert!(matches!(
			app.auth.setup_invitation(None, &token).await,
			Err(AuthError::NotFound)
		));

		// An owner ends the new one before anyone opens it.
		app.auth
			.revoke_setup_link(&ada, acme, &request())
			.await
			.unwrap();
		assert!(matches!(
			app.auth
				.claim_setup_link(&grace, &token_in(&again.link), &request())
				.await,
			Err(AuthError::NotFound)
		));
		assert!(matches!(
			app.auth.revoke_setup_link(&ada, acme, &request()).await,
			Err(AuthError::NotFound)
		));
		assert!(
			kinds(&db, ada.account)
				.await
				.contains(&EventKind::SetupLinkRevoked)
		);

		// A week on, an opened link stops working.
		let third = app
			.auth
			.create_setup_link(
				&ada,
				acme,
				&CreateSetupLink {
					email: None,
					parts: DOMAINS,
				},
				&request(),
			)
			.await
			.unwrap();
		app.auth
			.claim_setup_link(&grace, &token_in(&third.link), &request())
			.await
			.unwrap();
		expire_links(&db).await;
		assert!(matches!(
			app.auth.organization_domains(&grace, acme).await,
			Err(AuthError::NotFound)
		));
		assert_eq!(app.auth.setup_link(&ada, acme).await.unwrap(), None);
	}
}

#[tokio::test]
async fn only_those_who_may_set_up_sso_make_links() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await.signed_in();
		let acme = acme(&app, &ada).await;
		let bob = sign_in(&app, "bob@acme.com").await.signed_in();
		let invitation = app
			.auth
			.invite(
				&ada,
				acme,
				&leptoskit_auth::InviteMember {
					email: "bob@acme.com".into(),
					role: Some("admin".into()),
				},
				&request(),
			)
			.await
			.unwrap();
		app.auth
			.accept_invitation_by_id(&bob, invitation.id, &request())
			.await
			.unwrap();
		let link = CreateSetupLink {
			email: None,
			parts: DOMAINS,
		};

		// An admin manages domains, but doesn't hand them to someone else.
		assert!(matches!(
			app.auth.setup_link(&bob, acme).await,
			Err(AuthError::OrganizationRefused(_))
		));
		assert!(matches!(
			app.auth
				.create_setup_link(&bob, acme, &link, &request())
				.await,
			Err(AuthError::OrganizationRefused(_))
		));
		assert!(matches!(
			app.auth.revoke_setup_link(&bob, acme, &request()).await,
			Err(AuthError::OrganizationRefused(_))
		));

		// A link sets up something, at a real address.
		assert!(matches!(
			app.auth
				.create_setup_link(
					&ada,
					acme,
					&CreateSetupLink {
						email: None,
						parts: SetupParts::default(),
					},
					&request(),
				)
				.await,
			Err(AuthError::OrganizationRefused(_))
		));
		assert!(matches!(
			app.auth
				.create_setup_link(
					&ada,
					acme,
					&CreateSetupLink {
						email: Some("not an address".into()),
						parts: DOMAINS,
					},
					&request(),
				)
				.await,
			Err(AuthError::InvalidEmail)
		));

		// A token that isn't one finds nothing.
		for token in ["", "lksetup_nothing", "lkscim_whatever"] {
			assert!(matches!(
				app.auth.setup_invitation(None, token).await,
				Err(AuthError::NotFound)
			));
		}

		// Someone outside it can't tell it's there.
		let eve = sign_in(&app, "eve@example.com").await.signed_in();
		assert!(matches!(
			app.auth.setup_link(&eve, acme).await,
			Err(AuthError::NotFound)
		));
	}
}

#[tokio::test]
async fn the_routes_take_the_token_in_the_body() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await;
		let acme = acme(&app, &ada.signed_in()).await;
		let bob = sign_in(&app, "bob@contractor.example").await;
		let call = |method: &str, path: String, session: Option<&SignIn>, body: Option<Value>| {
			let mut request = Request::builder()
				.method(method)
				.uri(path)
				.header(header::ORIGIN, ORIGIN)
				.header(header::CONTENT_TYPE, "application/json");

			if let Some(session) = session {
				request = request.header(
					header::COOKIE,
					format!("__Host-session={}", session.token.expose()),
				);
			}

			let request = request
				.body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
				.unwrap();
			let router = app.router.clone();
			async move {
				let response = router.oneshot(request).await.unwrap();
				let status = response.status();
				let bytes = response.into_body().collect().await.unwrap().to_bytes();
				(
					status,
					serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
				)
			}
		};
		let path = format!("/auth/organizations/{acme}/setup-link");

		let (status, none) = call("GET", path.clone(), Some(&ada), None).await;
		assert_eq!(status, StatusCode::OK);
		assert_eq!(none, Value::Null);

		let (status, made) = call(
			"POST",
			path.clone(),
			Some(&ada),
			Some(json!({
				"email": "bob@contractor.example",
				"parts": { "sso": true, "directory": true },
			})),
		)
		.await;
		assert_eq!(status, StatusCode::OK, "{made}");
		assert_eq!(made["emailed"], true);
		let token = token_in(made["link"].as_str().unwrap());

		let (status, asked) = call(
			"POST",
			"/auth/setup/lookup".into(),
			None,
			Some(json!({ "token": token })),
		)
		.await;
		assert_eq!(status, StatusCode::OK, "{asked}");
		assert_eq!(asked["organization"], "Acme");
		assert_eq!(asked["claimed"], false);

		let (status, _) = call(
			"POST",
			"/auth/setup/claim".into(),
			None,
			Some(json!({ "token": token })),
		)
		.await;
		assert_eq!(
			status,
			StatusCode::UNAUTHORIZED,
			"it needs someone signed in"
		);

		let (status, access) = call(
			"POST",
			"/auth/setup/claim".into(),
			Some(&bob),
			Some(json!({ "token": token })),
		)
		.await;
		assert_eq!(status, StatusCode::OK, "{access}");
		assert_eq!(access["organization"]["role"], "setup");

		let (status, directory) = call(
			"GET",
			format!("/auth/organizations/{acme}/directory"),
			Some(&bob),
			None,
		)
		.await;
		assert_eq!(status, StatusCode::OK, "{directory}");

		let (status, shown) = call("GET", path.clone(), Some(&ada), None).await;
		assert_eq!(status, StatusCode::OK);
		assert_eq!(shown["claimed_by"], "bob@contractor.example");

		let (status, _) = call(
			"POST",
			format!("/auth/organizations/{acme}/setup/finish"),
			Some(&bob),
			None,
		)
		.await;
		assert_eq!(status, StatusCode::NO_CONTENT);

		let (status, _) = call("DELETE", path, Some(&ada), None).await;
		assert_eq!(status, StatusCode::NOT_FOUND);
	}
}
