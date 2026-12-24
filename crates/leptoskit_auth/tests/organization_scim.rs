//! Organizations' directory sync over SCIM 2.0, against both databases,
//! through the routes, with requests shaped as Okta's and Entra ID's are:
//! the token (owners only, a fresh sign-in, shown once, replaced at once),
//! provisioning people at the domains proven by DNS into new accounts or
//! the ones with their addresses, and turning them off, which disables the
//! accounts the organization manages and ends their sessions, or takes the
//! others out of it, never its last owner.

#![cfg(all(
	feature = "postgres",
	feature = "sqlite",
	feature = "axum",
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
use leptoskit_auth::DomainRecords;
use leptoskit_auth::Event;
use leptoskit_auth::EventKind;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::Organization;
use leptoskit_auth::OrganizationOptions;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::SignIn;
use leptoskit_auth::SignedIn;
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

async fn try_sign_in(app: &App, address: &str) -> leptoskit_auth::Result<SignIn> {
	app.auth.send_email_code(address, &request()).await?;
	let step = app
		.auth
		.verify_email_code(address, &code(&app.mailbox, address), &request())
		.await?;
	Ok(step.signed_in().expect("no second step"))
}

async fn sign_in(app: &App, address: &str) -> SignIn {
	try_sign_in(app, address).await.unwrap()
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

/// An identity provider calling the organization's SCIM endpoint.
struct Idp<'a> {
	app: &'a App,
	organization: Id<Organization>,
	/// The `Authorization` header it sends.
	authorization: String,
}

impl Idp<'_> {
	async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
		let (status, body, _) = self.send(method, path, body).await;
		(status, body)
	}

	/// Sends a request, and answers its status, its body, and its headers.
	async fn send(
		&self,
		method: &str,
		path: &str,
		body: Option<Value>,
	) -> (StatusCode, Value, axum::http::HeaderMap) {
		let request = Request::builder()
			.method(method)
			.uri(format!("/auth/scim/{}/v2{path}", self.organization))
			.header(header::AUTHORIZATION, &self.authorization)
			.header(header::CONTENT_TYPE, "application/scim+json; charset=utf-8")
			.header(header::USER_AGENT, "Okta SCIM Client 1.0.0")
			.body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
			.unwrap();
		let response = self.app.router.clone().oneshot(request).await.unwrap();
		let status = response.status();
		let headers = response.headers().clone();
		let bytes = response.into_body().collect().await.unwrap().to_bytes();
		let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);

		if !bytes.is_empty() {
			assert_eq!(
				headers[header::CONTENT_TYPE],
				"application/scim+json",
				"{body}"
			);
		}

		(status, body, headers)
	}

	/// `GET /Users` filtered by `filter`.
	async fn find(&self, filter: &str) -> Value {
		let query = url::form_urlencoded::Serializer::new(String::new())
			.append_pair("filter", filter)
			.append_pair("startIndex", "1")
			.append_pair("count", "100")
			.finish();
		let (status, body) = self.call("GET", &format!("/Users?{query}"), None).await;
		assert_eq!(status, StatusCode::OK, "{body}");
		body
	}

	/// `POST /Users`, which must make the user: its ID.
	async fn create(&self, user: Value) -> String {
		let (status, body, headers) = self.send("POST", "/Users", Some(user)).await;
		assert_eq!(status, StatusCode::CREATED, "{body}");
		let id = body["id"].as_str().unwrap().to_owned();
		assert_eq!(
			headers[header::LOCATION],
			format!("{ORIGIN}/auth/scim/{}/v2/Users/{id}", self.organization).as_str()
		);
		id
	}
}

/// A user as Okta sends it.
fn okta_user(address: &str, given: &str, family: &str) -> Value {
	json!({
		"schemas": ["urn:ietf:params:scim:schemas:core:2.0:User"],
		"userName": address,
		"name": { "givenName": given, "familyName": family },
		"emails": [{ "primary": true, "value": address, "type": "work" }],
		"displayName": format!("{given} {family}"),
		"locale": "en-US",
		"externalId": format!("00u{given}"),
		"groups": [],
		"password": "an Okta password sync, never kept",
		"active": true,
	})
}

/// Okta turning a user off, or back on.
fn okta_active(active: bool) -> Value {
	json!({
		"schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
		"Operations": [{ "op": "replace", "value": { "active": active } }],
	})
}

async fn account_of(db: &Db, account: Id<Account>) -> Account {
	Account::get(&db.system("test: read an account"), account)
		.await
		.unwrap()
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

/// Disables `account` as an operator would, for a reason of their own.
/// The tables' own writes are the crate's, so the test writes SQL.
async fn disable_by_hand(db: &Db, account: Id<Account>) {
	use leptoskit_db::Connection;

	let system = db.system("test: disable an account");

	let (table, first, second) = match system.dialect() {
		leptoskit_db::Dialect::Postgres => ("auth.accounts", "$1", "$2"),
		leptoskit_db::Dialect::Sqlite => ("auth_accounts", "?1", "?2"),
	};

	system
		.execute(leptoskit_db::Statement {
			sql: format!(
				"UPDATE {table} SET disabled_at = {first}, disabled_reason = 'chargebacks' WHERE \
				 id = {second}"
			),
			args: vec![
				leptoskit_db::Value::Timestamp(leptoskit_db::now()),
				leptoskit_db::Value::Uuid(account.uuid()),
			],
		})
		.await
		.unwrap();
}

async fn role_of(
	app: &App,
	me: &SignedIn,
	organization: Id<Organization>,
	account: Id<Account>,
) -> Option<String> {
	app.auth
		.members(me, organization)
		.await
		.unwrap()
		.into_iter()
		.find(|member| member.account_id == account)
		.map(|member| member.role)
}

#[tokio::test]
async fn an_owner_makes_the_token_and_only_the_latest_one_works() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await.signed_in();
		let acme = acme(&app, &ada).await;
		let unset = app.auth.organization_directory(&ada, acme).await.unwrap();
		assert_eq!(unset.base_url, format!("{ORIGIN}/auth/scim/{acme}/v2"));
		assert_eq!(unset.domains, ["acme.com"]);
		assert_eq!(unset.directory, None);

		// It needs a fresh sign-in.
		let stale = SignedIn {
			authenticated_at: leptoskit_db::now() - chrono::TimeDelta::hours(2),
			..ada.clone()
		};
		assert!(matches!(
			app.auth
				.create_directory_token(&stale, acme, &request())
				.await,
			Err(AuthError::Reauthenticate)
		));

		let first = app
			.auth
			.create_directory_token(&ada, acme, &request())
			.await
			.unwrap();
		assert!(first.token.starts_with("lkscim_"));
		assert!(!format!("{first:?}").contains(&first.token));
		let directory = first.directory.directory.clone().unwrap();
		assert!(first.token.ends_with(&directory.token_hint));
		assert_eq!((directory.users, directory.active_users), (0, 0));
		assert_eq!(directory.last_used_at, None);

		let okta = Idp {
			app: &app,
			organization: acme,
			authorization: format!("Bearer {}", first.token),
		};
		let (status, config) = okta.call("GET", "/ServiceProviderConfig", None).await;
		assert_eq!(status, StatusCode::OK);
		assert_eq!(config["patch"]["supported"], true);
		let used = app.auth.organization_directory(&ada, acme).await.unwrap();
		assert!(used.directory.unwrap().last_used_at.is_some());

		// Okta may send the token without `Bearer`.
		let bare = Idp {
			authorization: first.token.clone(),
			..okta
		};
		assert_eq!(bare.call("GET", "/Users", None).await.0, StatusCode::OK);

		for authorization in [
			String::new(),
			"Bearer".to_owned(),
			"Bearer lkscim_wrong".to_owned(),
			format!("Basic {}", first.token),
			format!("Bearer {}x", first.token),
		] {
			let stranger = Idp {
				app: &app,
				organization: acme,
				authorization,
			};
			let (status, body) = stranger.call("GET", "/Users", None).await;
			assert_eq!(status, StatusCode::UNAUTHORIZED);
			assert_eq!(body["status"], "401");
			assert_eq!(
				body["schemas"],
				json!(["urn:ietf:params:scim:api:messages:2.0:Error"])
			);
		}

		// The token is only Acme's.
		let other = app
			.auth
			.create_organization(
				&ada,
				&CreateOrganization {
					name: "Other".into(),
					slug: None,
				},
				&request(),
			)
			.await
			.unwrap()
			.id;
		let elsewhere = Idp {
			app: &app,
			organization: other,
			authorization: format!("Bearer {}", first.token),
		};
		assert_eq!(
			elsewhere.call("GET", "/Users", None).await.0,
			StatusCode::UNAUTHORIZED
		);

		// A new token replaces the old at once.
		let second = app
			.auth
			.create_directory_token(&ada, acme, &request())
			.await
			.unwrap();
		assert_ne!(second.token, first.token);
		assert_eq!(
			second.directory.directory.as_ref().unwrap().id,
			directory.id
		);
		let okta = Idp {
			authorization: format!("Bearer {}", second.token),
			..bare
		};
		assert_eq!(
			bare.call("GET", "/Users", None).await.0,
			StatusCode::UNAUTHORIZED
		);
		assert_eq!(okta.call("GET", "/Users", None).await.0, StatusCode::OK);

		// Removing it stops it, and there's nothing left to remove.
		app.auth
			.remove_directory(&ada, acme, &request())
			.await
			.unwrap();
		assert_eq!(
			okta.call("GET", "/Users", None).await.0,
			StatusCode::UNAUTHORIZED
		);
		assert!(matches!(
			app.auth.remove_directory(&ada, acme, &request()).await,
			Err(AuthError::NotFound)
		));

		let events = kinds(&db, ada.account).await;
		assert_eq!(
			events
				.iter()
				.filter(|kind| **kind == EventKind::DirectoryTokenCreated)
				.count(),
			2
		);
		assert!(events.contains(&EventKind::DirectoryRemoved));
	}
}

#[tokio::test]
async fn only_those_who_may_set_up_sso_see_or_make_it() {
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

		// An admin manages members, but not the identity provider.
		assert!(matches!(
			app.auth.organization_directory(&bob, acme).await,
			Err(AuthError::OrganizationRefused(_))
		));
		assert!(matches!(
			app.auth
				.create_directory_token(&bob, acme, &request())
				.await,
			Err(AuthError::OrganizationRefused(_))
		));
		assert!(matches!(
			app.auth.remove_directory(&bob, acme, &request()).await,
			Err(AuthError::OrganizationRefused(_))
		));

		// Someone outside it can't tell it's there.
		let eve = sign_in(&app, "eve@example.com").await.signed_in();
		assert!(matches!(
			app.auth.organization_directory(&eve, acme).await,
			Err(AuthError::NotFound)
		));
	}
}

#[tokio::test]
async fn okta_provisions_people_and_turning_them_off_disables_their_accounts() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await.signed_in();
		let acme = acme(&app, &ada).await;
		let token = app
			.auth
			.create_directory_token(&ada, acme, &request())
			.await
			.unwrap()
			.token;
		let okta = Idp {
			app: &app,
			organization: acme,
			authorization: format!("Bearer {token}"),
		};

		// Okta looks for the user first, then makes it.
		let none = okta.find(r#"userName eq "bob@acme.com""#).await;
		assert_eq!(
			none,
			json!({
				"schemas": ["urn:ietf:params:scim:api:messages:2.0:ListResponse"],
				"totalResults": 0,
				"startIndex": 1,
				"itemsPerPage": 0,
				"Resources": [],
			})
		);
		let id = okta.create(okta_user("bob@acme.com", "Bob", "Baker")).await;
		let (status, bob_user) = okta.call("GET", &format!("/Users/{id}"), None).await;
		assert_eq!(status, StatusCode::OK);
		assert_eq!(bob_user["userName"], "bob@acme.com");
		assert_eq!(bob_user["active"], true);
		assert_eq!(bob_user["name"]["familyName"], "Baker");

		assert_eq!(bob_user["meta"]["resourceType"], "User");
		assert!(bob_user.get("password").is_none());
		assert_eq!(
			okta.find(r#"userName eq "BOB@acme.com""#).await["Resources"][0]["id"],
			id.as_str()
		);
		assert_eq!(
			okta.find(r#"externalId eq "00uBob""#).await["totalResults"],
			1
		);

		// Bob has an account with the address, and is in Acme.
		let bob = sign_in(&app, "bob@acme.com").await;
		let bob_id = bob.session.account_id;
		assert_eq!(
			role_of(&app, &ada, acme, bob_id).await.as_deref(),
			Some("member")
		);
		let events = kinds(&db, bob_id).await;
		assert!(events.contains(&EventKind::SignedUp));
		assert!(events.contains(&EventKind::OrganizationJoined));

		// Another user with the same name, whatever its case, is refused.
		let (status, duplicate) = okta
			.call(
				"POST",
				"/Users",
				Some(okta_user("Bob@Acme.com", "Robert", "Baker")),
			)
			.await;
		assert_eq!(status, StatusCode::CONFLICT);
		assert_eq!(duplicate["scimType"], "uniqueness");

		// Okta changes a user with PUT.
		let mut renamed = okta_user("bob@acme.com", "Robert", "Baker");
		renamed["id"] = json!(id);
		let (status, put) = okta
			.call("PUT", &format!("/Users/{id}"), Some(renamed))
			.await;
		assert_eq!(status, StatusCode::OK, "{put}");
		assert_eq!(put["name"]["givenName"], "Robert");
		assert_eq!(put["id"], id.as_str());

		// Turning Bob off disables his account, which Acme manages, and ends
		// his sessions; he stays a member, with his role.
		let (status, off) = okta
			.call("PATCH", &format!("/Users/{id}"), Some(okta_active(false)))
			.await;
		assert_eq!(status, StatusCode::OK, "{off}");
		assert_eq!(off["active"], false);
		assert_eq!(app.auth.resolve(&bob.token).await.unwrap(), None);
		assert!(matches!(
			try_sign_in(&app, "bob@acme.com").await,
			Err(AuthError::Disabled)
		));
		let account = account_of(&db, bob_id).await;
		assert!(account.disabled_at.is_some());
		assert_eq!(
			account.disabled_reason.as_deref(),
			Some("Deprovisioned by its organization's directory")
		);

		assert_eq!(
			role_of(&app, &ada, acme, bob_id).await.as_deref(),
			Some("member")
		);
		assert!(kinds(&db, bob_id).await.contains(&EventKind::Deprovisioned));
		assert_eq!(okta.find(r"active eq false").await["totalResults"], 1);

		// Turning him back on enables it.
		let (status, on) = okta
			.call("PATCH", &format!("/Users/{id}"), Some(okta_active(true)))
			.await;
		assert_eq!(status, StatusCode::OK, "{on}");
		assert_eq!(account_of(&db, bob_id).await.disabled_at, None);
		assert!(kinds(&db, bob_id).await.contains(&EventKind::Reprovisioned));
		sign_in(&app, "bob@acme.com").await;

		// An operator's disabling isn't the directory's to undo.
		disable_by_hand(&db, bob_id).await;
		okta.call("PATCH", &format!("/Users/{id}"), Some(okta_active(false)))
			.await;
		okta.call("PATCH", &format!("/Users/{id}"), Some(okta_active(true)))
			.await;
		let account = account_of(&db, bob_id).await;
		assert!(account.disabled_at.is_some());
		assert_eq!(account.disabled_reason.as_deref(), Some("chargebacks"));

		// Someone with no address at Acme's domains isn't provisioned.
		let (status, outside) = okta
			.call(
				"POST",
				"/Users",
				Some(okta_user("carol@example.com", "Carol", "Clark")),
			)
			.await;
		assert_eq!(status, StatusCode::BAD_REQUEST);
		assert_eq!(outside["scimType"], "invalidValue");
		assert!(
			outside["detail"]
				.as_str()
				.unwrap()
				.contains("verified by DNS")
		);
		assert_eq!(
			okta.find(r#"userName eq "carol@example.com""#).await["totalResults"],
			0
		);

		// A user made inactive is kept, and provisioned when it's turned on.
		let mut inactive = okta_user("dan@acme.com", "Dan", "Dale");
		inactive["active"] = json!(false);
		let dan = okta.create(inactive).await;
		let dan_id = sign_in(&app, "dan@acme.com").await.session.account_id;
		assert_eq!(role_of(&app, &ada, acme, dan_id).await, None);
		okta.call("PATCH", &format!("/Users/{dan}"), Some(okta_active(true)))
			.await;
		assert_eq!(
			role_of(&app, &ada, acme, dan_id).await.as_deref(),
			Some("member")
		);

		let listed = app.auth.organization_directory(&ada, acme).await.unwrap();
		let directory = listed.directory.unwrap();
		assert_eq!((directory.users, directory.active_users), (2, 2));
	}
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "Entra ID's connection test, then its whole cycle for one person"
)]
async fn entra_id_tests_the_connection_patches_and_deletes() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await.signed_in();
		let acme = acme(&app, &ada).await;
		let token = app
			.auth
			.create_directory_token(&ada, acme, &request())
			.await
			.unwrap()
			.token;
		let entra = Idp {
			app: &app,
			organization: acme,
			authorization: format!("Bearer {token}"),
		};

		// Test Connection asks for a user no one has.
		let probe = entra
			.find(r#"userName eq "c5f1b3a2-6b0e-4f5e-9a0e-2f6d2c5f1b3a""#)
			.await;
		assert_eq!(probe["totalResults"], 0);

		// Discovery.
		let (status, types) = entra.call("GET", "/ResourceTypes", None).await;
		assert_eq!(status, StatusCode::OK);
		assert_eq!(types["Resources"][0]["endpoint"], "/Users");
		let (status, schema) = entra
			.call(
				"GET",
				"/Schemas/urn:ietf:params:scim:schemas:core:2.0:User",
				None,
			)
			.await;
		assert_eq!(status, StatusCode::OK);
		assert_eq!(schema["name"], "User");

		// Entra ID's user, with the enterprise extension.
		let id = entra
			.create(json!({
				"schemas": [
					"urn:ietf:params:scim:schemas:core:2.0:User",
					"urn:ietf:params:scim:schemas:extension:enterprise:2.0:User",
				],
				"externalId": "8f3c1b2a-entra",
				"userName": "erin@acme.com",
				"active": true,
				"displayName": "Erin Evans",
				"emails": [{ "primary": true, "type": "work", "value": "erin@acme.com" }],
				"name": { "formatted": "Erin Evans", "familyName": "Evans", "givenName": "Erin" },
				"urn:ietf:params:scim:schemas:extension:enterprise:2.0:User": {
					"department": "Engines",
				},
			}))
			.await;
		let found = entra.find(r#"externalId eq "8f3c1b2a-entra""#).await;
		assert_eq!(found["Resources"][0]["id"], id.as_str());
		assert_eq!(
			found["Resources"][0]["schemas"],
			json!([
				"urn:ietf:params:scim:schemas:core:2.0:User",
				"urn:ietf:params:scim:schemas:extension:enterprise:2.0:User",
			])
		);
		let erin = sign_in(&app, "erin@acme.com").await;
		let erin_id = erin.session.account_id;

		// Entra ID's PATCH: capitalised ops, a filtered path, a string for
		// a boolean.
		let (status, patched) = entra
			.call(
				"PATCH",
				&format!("/Users/{id}"),
				Some(json!({
					"schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
					"Operations": [
						{ "op": "Replace", "path": "displayName", "value": "Erin Ellis" },
						{ "op": "Add", "path": "emails[type eq \"work\"].value", "value": "erin.ellis@acme.com" },
						{ "op": "Replace", "path": "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:department", "value": "Wings" },
						{ "op": "Add", "value": { "name.familyName": "Ellis" } },
					],
				})),
			)
			.await;
		assert_eq!(status, StatusCode::OK, "{patched}");
		assert_eq!(patched["displayName"], "Erin Ellis");
		assert_eq!(patched["emails"][0]["value"], "erin.ellis@acme.com");
		assert_eq!(patched["name"]["familyName"], "Ellis");
		assert_eq!(
			patched["urn:ietf:params:scim:schemas:extension:enterprise:2.0:User"]["department"],
			"Wings"
		);

		// A soft delete: `active` as "False". The user is still there.
		let (status, off) = entra
			.call(
				"PATCH",
				&format!("/Users/{id}"),
				Some(json!({
					"schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
					"Operations": [{ "op": "Replace", "path": "active", "value": "False" }],
				})),
			)
			.await;
		assert_eq!(status, StatusCode::OK, "{off}");
		assert_eq!(off["active"], false);
		assert_eq!(app.auth.resolve(&erin.token).await.unwrap(), None);
		let (status, kept) = entra.call("GET", &format!("/Users/{id}"), None).await;
		assert_eq!(status, StatusCode::OK);
		assert_eq!(kept["active"], false);

		// A bad operation changes nothing, and says why.
		let (status, refused) = entra
			.call(
				"PATCH",
				&format!("/Users/{id}"),
				Some(json!({
					"Operations": [
						{ "op": "Replace", "path": "displayName", "value": "Nobody" },
						{ "op": "Remove" },
					],
				})),
			)
			.await;
		assert_eq!(status, StatusCode::BAD_REQUEST);
		assert_eq!(refused["scimType"], "noTarget");
		assert_eq!(
			entra.call("GET", &format!("/Users/{id}"), None).await.1["displayName"],
			"Erin Ellis"
		);

		// The hard delete, 30 days on. The account stays disabled.
		let (status, deleted) = entra.call("DELETE", &format!("/Users/{id}"), None).await;
		assert_eq!(status, StatusCode::NO_CONTENT);
		assert_eq!(deleted, Value::Null);
		let (status, gone) = entra.call("GET", &format!("/Users/{id}"), None).await;
		assert_eq!(status, StatusCode::NOT_FOUND);
		assert_eq!(gone["status"], "404");
		assert_eq!(
			entra.call("DELETE", &format!("/Users/{id}"), None).await.0,
			StatusCode::NOT_FOUND
		);
		assert!(account_of(&db, erin_id).await.disabled_at.is_some());

		// Groups aren't synced: none listed, and pushing one says so.
		let (status, groups) = entra.call("GET", "/Groups", None).await;
		assert_eq!(status, StatusCode::OK);
		assert_eq!(groups["totalResults"], 0);
		let (status, pushed) = entra
			.call(
				"POST",
				"/Groups",
				Some(json!({ "displayName": "Engineering", "members": [] })),
			)
			.await;
		assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
		assert!(pushed["detail"].as_str().unwrap().contains("group"));

		// What isn't SCIM.
		assert_eq!(
			entra.call("GET", "/Users/not-an-id", None).await.0,
			StatusCode::NOT_FOUND
		);
		assert_eq!(
			entra.call("DELETE", "/Users", None).await.0,
			StatusCode::METHOD_NOT_ALLOWED
		);
		let (status, filter) = entra
			.call("GET", "/Users?filter=displayName%20co%20%22E%22", None)
			.await;
		assert_eq!(status, StatusCode::BAD_REQUEST);
		assert_eq!(filter["scimType"], "invalidFilter");
		let (status, body) = entra
			.call("POST", "/Users", Some(json!(["not", "a", "user"])))
			.await;
		assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
	}
}

#[tokio::test]
async fn pages_list_users_in_the_order_they_were_made() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await.signed_in();
		let acme = acme(&app, &ada).await;
		let token = app
			.auth
			.create_directory_token(&ada, acme, &request())
			.await
			.unwrap()
			.token;
		let okta = Idp {
			app: &app,
			organization: acme,
			authorization: format!("Bearer {token}"),
		};
		let mut made = Vec::new();

		for name in ["Ann", "Ben", "Cat", "Dov", "Eli"] {
			let address = format!("{}@acme.com", name.to_lowercase());
			made.push(okta.create(okta_user(&address, name, "Smith")).await);
		}

		let page = |start: u32, count: u32| {
			let okta = &okta;
			async move {
				let (status, body) = okta
					.call(
						"GET",
						&format!("/Users?startIndex={start}&count={count}"),
						None,
					)
					.await;
				assert_eq!(status, StatusCode::OK, "{body}");
				body
			}
		};
		let second = page(3, 2).await;
		assert_eq!(second["totalResults"], 5);
		assert_eq!(second["startIndex"], 3);
		assert_eq!(second["itemsPerPage"], 2);
		let ids: Vec<&str> = second["Resources"]
			.as_array()
			.unwrap()
			.iter()
			.map(|user| user["id"].as_str().unwrap())
			.collect();
		assert_eq!(ids, [made[2].as_str(), made[3].as_str()]);
		assert_eq!(page(5, 10).await["itemsPerPage"], 1);

		assert_eq!(page(9, 10).await["itemsPerPage"], 0);
		let counted = page(1, 0).await;
		assert_eq!(
			(
				counted["totalResults"].clone(),
				counted["itemsPerPage"].clone()
			),
			(json!(5), json!(0))
		);
		assert_eq!(
			okta.call("GET", "/Users?count=many", None).await.0,
			StatusCode::BAD_REQUEST
		);
	}
}

#[tokio::test]
async fn an_account_the_organization_doesnt_manage_leaves_it_instead() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await.signed_in();
		let acme = acme(&app, &ada).await;
		let token = app
			.auth
			.create_directory_token(&ada, acme, &request())
			.await
			.unwrap()
			.token;
		let okta = Idp {
			app: &app,
			organization: acme,
			authorization: format!("Bearer {token}"),
		};

		// Fay's mail goes to her own address; her Acme one is confirmed too.
		let fay = sign_in(&app, "fay@home.example").await;
		let fay_me = fay.signed_in();
		app.auth
			.add_email(&fay_me, "fay@acme.com", &request())
			.await
			.unwrap();
		app.auth
			.confirm_email(
				&fay_me,
				"fay@acme.com",
				&code(&app.mailbox, "fay@acme.com"),
				&request(),
			)
			.await
			.unwrap();
		let id = okta.create(okta_user("fay@acme.com", "Fay", "Ford")).await;
		assert_eq!(
			role_of(&app, &ada, acme, fay_me.account).await.as_deref(),
			Some("member")
		);

		// Turned off, she leaves Acme, and keeps her account.
		let (status, _) = okta
			.call("PATCH", &format!("/Users/{id}"), Some(okta_active(false)))
			.await;
		assert_eq!(status, StatusCode::OK);
		assert_eq!(role_of(&app, &ada, acme, fay_me.account).await, None);
		assert_eq!(account_of(&db, fay_me.account).await.disabled_at, None);
		assert!(app.auth.resolve(&fay.token).await.unwrap().is_some());

		// Turned back on, she rejoins with the default role.
		okta.call("PATCH", &format!("/Users/{id}"), Some(okta_active(true)))
			.await;
		assert_eq!(
			role_of(&app, &ada, acme, fay_me.account).await.as_deref(),
			Some("member")
		);

		// The last owner isn't turned off that way: Ada's mail goes home now.
		app.auth
			.add_email(&ada, "ada@home.example", &request())
			.await
			.unwrap();
		app.auth
			.confirm_email(
				&ada,
				"ada@home.example",
				&code(&app.mailbox, "ada@home.example"),
				&request(),
			)
			.await
			.unwrap();
		let home = app
			.auth
			.emails(ada.account)
			.await
			.unwrap()
			.into_iter()
			.find(|email| email.email == "ada@home.example")
			.unwrap();
		app.auth
			.make_email_primary(&ada, home.id, &request())
			.await
			.unwrap();
		let ada_user = okta
			.create(okta_user("ada@acme.com", "Ada", "Lovelace"))
			.await;
		let (status, refused) = okta
			.call(
				"PATCH",
				&format!("/Users/{ada_user}"),
				Some(okta_active(false)),
			)
			.await;
		assert_eq!(status, StatusCode::BAD_REQUEST);
		assert!(refused["detail"].as_str().unwrap().contains("owner"));

		assert_eq!(
			role_of(&app, &ada, acme, ada.account).await.as_deref(),
			Some("owner")
		);
		assert_eq!(
			okta.call("GET", &format!("/Users/{ada_user}"), None)
				.await
				.1["active"],
			true
		);
	}
}

#[tokio::test]
async fn the_routes_set_it_up() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await;
		let acme = acme(&app, &ada.signed_in()).await;
		let call = |method: &str, path: String| {
			let request = Request::builder()
				.method(method)
				.uri(path)
				.header(header::ORIGIN, ORIGIN)
				.header(
					header::COOKIE,
					format!("__Host-session={}", ada.token.expose()),
				)
				.body(Body::empty())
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
		let path = format!("/auth/organizations/{acme}/directory");

		let (status, unset) = call("GET", path.clone()).await;
		assert_eq!(status, StatusCode::OK);
		assert_eq!(unset["base_url"], format!("{ORIGIN}/auth/scim/{acme}/v2"));
		assert_eq!(unset["directory"], Value::Null);

		let (status, made) = call("POST", format!("{path}/token")).await;
		assert_eq!(status, StatusCode::OK, "{made}");
		let token = made["token"].as_str().unwrap();
		assert!(token.starts_with("lkscim_"));
		assert_eq!(made["directory"]["directory"]["users"], 0);

		let okta = Idp {
			app: &app,
			organization: acme,
			authorization: format!("Bearer {token}"),
		};
		assert_eq!(okta.call("GET", "/Users", None).await.0, StatusCode::OK);

		let (status, _) = call("DELETE", path.clone()).await;
		assert_eq!(status, StatusCode::NO_CONTENT);
		assert_eq!(
			okta.call("GET", "/Users", None).await.0,
			StatusCode::UNAUTHORIZED
		);
		let (status, _) = call("DELETE", path).await;
		assert_eq!(status, StatusCode::NOT_FOUND);
	}
}
