//! Organizations' single sign-on over OpenID Connect, against both
//! databases and a fake identity provider: setting it up (owners only, the
//! issuer read first, never an address off the public internet), the
//! sign-in screen finding it by a typed address at a domain proven by DNS,
//! signing people in and having them join, joining the account that has
//! the address, the account's own second step unless the connection trusts
//! the provider's, and the routes.

#![cfg(all(
	feature = "postgres",
	feature = "sqlite",
	feature = "axum",
	feature = "oauth",
	feature = "organizations"
))]

#[path = "support/oidc.rs"]
mod oidc;
#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;
#[path = "support/totp.rs"]
mod totp;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::Response;
use http_body_util::BodyExt;
use leptoskit_auth::Aal;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::CreateOrganization;
use leptoskit_auth::DomainRecords;
use leptoskit_auth::EmailAddress;
use leptoskit_auth::Event;
use leptoskit_auth::EventKind;
use leptoskit_auth::Factor;
use leptoskit_auth::Identity;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::OrganizationOptions;
use leptoskit_auth::ProviderOutcome;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::SaveSsoConnection;
use leptoskit_auth::SessionToken;
use leptoskit_auth::SignedIn;
use leptoskit_db::Db;
use leptoskit_db::Email;
use leptoskit_db::Id;
use oidc::FakeIdp;
use oidc::SECRET;
use postgres::PostgresCluster;
use serde_json::Value;
use serde_json::json;
use tower::ServiceExt;

const ORIGIN: &str = "https://notes.example";

/// `TXT` records by name.
#[derive(Clone, Default)]
struct Dns(Arc<Mutex<HashMap<String, Vec<String>>>>);

impl Dns {
	fn publish(&self, name: &str, value: &str) {
		self.0
			.lock()
			.unwrap()
			.entry(name.to_owned())
			.or_default()
			.push(value.to_owned());
	}
}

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
	idp: FakeIdp,
	mailbox: Mailbox,
	dns: Dns,
}

fn app(db: &Db) -> App {
	let idp = FakeIdp::new();
	let mailbox = Mailbox::new();
	let dns = Dns::default();
	let auth = Auth::builder(db, Keys::single("test", [5; 32]))
		.app_name("Notes")
		.origin(ORIGIN)
		.mailer(mailbox.clone())
		.organizations(OrganizationOptions::default())
		.domain_records(dns.clone())
		.provider_http(idp.clone())
		.build()
		.unwrap();
	let router = Router::new().merge(auth.router()).layer(auth.layer());
	App {
		auth,
		router,
		idp,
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

/// Signs in with a code emailed to `address`.
async fn sign_in(app: &App, address: &str) -> SignedIn {
	app.auth.send_email_code(address, &request()).await.unwrap();
	let mail = app.mailbox.latest_to(address).unwrap();
	let code = mail.subject.rsplit(' ').next().unwrap().to_owned();
	app.auth
		.verify_email_code(address, &code, &request())
		.await
		.unwrap()
		.signed_in()
		.expect("no second step")
		.signed_in()
}

/// Acme, which `owner` makes, with `acme.com` proven by DNS.
async fn acme(app: &App, owner: &SignedIn) -> Id<leptoskit_auth::Organization> {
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
	app.dns.publish(&domain.record.name, &domain.record.value);
	app.auth
		.check_domain_record(owner, acme, domain.id, &request())
		.await
		.unwrap();
	acme
}

/// The fake's issuer, with a client of its own.
fn okta() -> SaveSsoConnection {
	SaveSsoConnection {
		name: "Okta".into(),
		issuer: oidc::ISSUER.into(),
		client_id: "acme-client".into(),
		client_secret: Some(SECRET.into()),
		enabled: true,
		trust_idp_mfa: false,
	}
}

fn refused<T: std::fmt::Debug>(result: leptoskit_auth::Result<T>) -> &'static str {
	match result {
		Err(AuthError::OrganizationRefused(reason)) => reason,
		other => panic!("expected a refusal, got {other:?}"),
	}
}

/// A browser: a cookie jar, and requests from the app's own pages.
#[derive(Default)]
struct Browser {
	jar: HashMap<String, String>,
}

impl Browser {
	async fn send(
		&mut self,
		app: &App,
		request: axum::http::request::Builder,
		body: Body,
	) -> Response {
		let cookies = self
			.jar
			.iter()
			.map(|(name, value)| format!("{name}={value}"))
			.collect::<Vec<_>>()
			.join("; ");
		let mut request = request.header("user-agent", "Firefox/131.0");

		if !cookies.is_empty() {
			request = request.header(header::COOKIE, cookies);
		}

		let response = app
			.router
			.clone()
			.oneshot(request.body(body).unwrap())
			.await
			.unwrap();

		for value in response.headers().get_all(header::SET_COOKIE) {
			let value = value.to_str().unwrap();
			let (pair, attributes) = value.split_once(';').unwrap_or((value, ""));
			let (name, cookie) = pair.split_once('=').unwrap();

			if cookie.is_empty() || attributes.contains("Max-Age=0") {
				self.jar.remove(name);
			} else {
				self.jar.insert(name.to_owned(), cookie.to_owned());
			}
		}

		response
	}

	async fn call(&mut self, app: &App, method: &str, path: &str, body: Value) -> Response {
		let request = Request::builder()
			.method(method)
			.uri(path)
			.header(header::ORIGIN, ORIGIN)
			.header(header::CONTENT_TYPE, "application/json");
		self.send(app, request, Body::from(body.to_string())).await
	}

	async fn post(&mut self, app: &App, path: &str, body: Value) -> Response {
		self.call(app, "POST", path, body).await
	}

	/// Starts signing in with `provider`, signs in there as `claims`, and
	/// follows the callback back. Returns where the browser lands.
	async fn through(&mut self, app: &App, provider: &str, claims: Value) -> String {
		let started = self
			.post(
				app,
				"/auth/oauth/start",
				json!({ "provider": provider, "redirect_to": "/home" }),
			)
			.await;
		assert_eq!(started.status(), StatusCode::OK, "{}", text(started).await);
		let url = json_body(started).await["url"].as_str().unwrap().to_owned();
		let query = url::form_urlencoded::Serializer::new(String::new())
			.extend_pairs(app.idp.authorize(&url, claims))
			.finish();
		let response = self
			.send(
				app,
				Request::get(format!("/auth/callback/{provider}?{query}")),
				Body::empty(),
			)
			.await;
		assert_eq!(response.status(), StatusCode::SEE_OTHER);
		response.headers()[header::LOCATION]
			.to_str()
			.unwrap()
			.to_owned()
	}

	/// The session this browser holds.
	async fn me(&self, app: &App) -> SignedIn {
		let token = self.jar.get("__Host-session").expect("a session");
		app.auth
			.resolve(&SessionToken::new(token.as_str()))
			.await
			.unwrap()
			.expect("a live session")
	}
}

async fn json_body(response: Response) -> Value {
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

async fn text(response: Response) -> String {
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	String::from_utf8_lossy(&bytes).into_owned()
}

fn outcome(location: &str) -> ProviderOutcome {
	let query = location.split_once('?').map(|(_, query)| query).unwrap();
	ProviderOutcome::from_query(query).unwrap()
}

/// Has `account` name `address` without proving it, as an older version
/// could. The tables' own writes are the crate's, so the test writes SQL.
async fn unproven_claim(db: &Db, account: Id<leptoskit_auth::Account>, address: &str) {
	use leptoskit_db::Connection;

	let system = db.system("test: an unproven claim");
	let (table, values) = match system.dialect() {
		leptoskit_db::Dialect::Postgres => ("auth.emails", "$1, $2, $3, NULL, $4, $5"),
		leptoskit_db::Dialect::Sqlite => ("auth_emails", "?1, ?2, ?3, NULL, ?4, ?5"),
	};
	system
		.execute(leptoskit_db::Statement {
			sql: format!(
				"INSERT INTO {table} (id, account_id, address, verified_at, is_primary, \
				 created_at) VALUES ({values})"
			),
			args: vec![
				leptoskit_db::Value::Uuid(Id::<EmailAddress>::new().uuid()),
				leptoskit_db::Value::Uuid(account.uuid()),
				leptoskit_db::Value::Text(address.to_owned()),
				leptoskit_db::Value::Bool(false),
				leptoskit_db::Value::Timestamp(leptoskit_db::now()),
			],
		})
		.await
		.unwrap();
}

fn person(sub: &str, email: &str) -> Value {
	json!({ "sub": sub, "email": email, "email_verified": true, "name": "Someone" })
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "setting it up, finding it, and each way someone signs in, in order"
)]
async fn an_organizations_provider_signs_its_people_in_and_they_join() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await;
		let acme = acme(&app, &ada).await;
		// The redirect URI to register names the organization, so it's
		// there before anything is set up.
		let provider = format!("sso-{acme}");
		let unset = app.auth.organization_sso(&ada, acme).await.unwrap();
		assert_eq!(unset.connection, None);
		assert_eq!(
			unset.redirect_uri,
			format!("{ORIGIN}/auth/callback/{provider}")
		);
		assert_eq!(unset.domains, ["acme.com"]);
		assert_eq!(app.auth.sso_for_email("bob@acme.com").await.unwrap(), None);

		// What can't be an issuer: never this server's own network.
		for issuer in [
			"http://sso.example",
			"https://localhost:8443",
			"https://idp.localhost",
			"https://10.0.0.5",
			"https://169.254.169.254/latest",
			"https://[::1]",
			"https://user:pass@sso.example",
			"https://sso.example?tenant=acme",
			"not a url",
		] {
			let save = SaveSsoConnection {
				issuer: issuer.into(),
				..okta()
			};
			assert!(
				refused(
					app.auth
						.save_organization_sso(&ada, acme, &save, &request())
						.await
				)
				.contains("public internet"),
				"{issuer}"
			);
		}

		for (save, reason) in [
			(
				SaveSsoConnection {
					name: " ".into(),
					..okta()
				},
				"name the provider",
			),
			(
				SaveSsoConnection {
					client_id: String::new(),
					..okta()
				},
				"client ID",
			),
		] {
			assert!(
				refused(
					app.auth
						.save_organization_sso(&ada, acme, &save, &request())
						.await
				)
				.contains(reason)
			);
		}

		// An issuer with no discovery document fails at once.
		let unknown = SaveSsoConnection {
			issuer: "https://idp.example".into(),
			..okta()
		};
		assert!(matches!(
			app.auth
				.save_organization_sso(&ada, acme, &unknown, &request())
				.await,
			Err(AuthError::SsoIssuer(why)) if why.contains("discovery document")
		));

		// Setting it up needs a fresh sign-in.
		let stale = SignedIn {
			authenticated_at: leptoskit_db::now() - chrono::TimeDelta::hours(2),
			..ada.clone()
		};
		assert!(matches!(
			app.auth
				.save_organization_sso(&stale, acme, &okta(), &request())
				.await,
			Err(AuthError::Reauthenticate)
		));

		let saved = app
			.auth
			.save_organization_sso(&ada, acme, &okta(), &request())
			.await
			.unwrap();
		assert_eq!(saved.redirect_uri, unset.redirect_uri);
		let connection = saved.connection.clone().unwrap();
		assert_eq!(connection.name, "Okta");
		assert_eq!(connection.issuer, oidc::ISSUER);
		assert!(connection.has_secret);
		assert_eq!(app.auth.organization_sso(&ada, acme).await.unwrap(), saved);

		// Typing an address at the domain finds it; any other doesn't.
		let route = app
			.auth
			.sso_for_email("Carol@ACME.com")
			.await
			.unwrap()
			.unwrap();
		assert_eq!(route.provider, provider);
		assert_eq!(route.name, "Okta");
		assert_eq!(route.organization, "Acme");

		for other in ["carol@elsewhere.com", "carol@sub.acme.com", "nobody"] {
			assert_eq!(
				app.auth.sso_for_email(other).await.unwrap(),
				None,
				"{other}"
			);
		}

		// Carol is new: she signs up, joins as a member, and works there.
		let mut carol = Browser::default();
		let landed = carol
			.through(&app, &provider, person("okta-carol", "carol@acme.com"))
			.await;
		assert_eq!(outcome(&landed), ProviderOutcome::SignedIn, "{landed}");
		let carol_me = carol.me(&app).await;
		let working = app
			.auth
			.active_organization(&carol_me)
			.await
			.unwrap()
			.unwrap();
		assert_eq!(working.id, acme);
		assert_eq!(working.role, "member");

		// Ada already has the address, confirmed: the identity joins her
		// account, and she stays the owner.
		let mut laptop = Browser::default();
		let landed = laptop
			.through(&app, &provider, person("okta-ada", "ada@acme.com"))
			.await;
		assert_eq!(outcome(&landed), ProviderOutcome::SignedIn);
		let ada_there = laptop.me(&app).await;
		assert_eq!(ada_there.account, ada.account);
		let working = app
			.auth
			.active_organization(&ada_there)
			.await
			.unwrap()
			.unwrap();
		assert_eq!(working.role, "owner");

		// Another account named Dave's address without proving it: the
		// organization's provider, which controls the domain, wins.
		let mallory = sign_in(&app, "mallory@elsewhere.com").await;
		unproven_claim(&db, mallory.account, "dave@acme.com").await;
		let mut dave = Browser::default();
		let landed = dave
			.through(&app, &provider, person("okta-dave", "dave@acme.com"))
			.await;
		assert_eq!(outcome(&landed), ProviderOutcome::SignedIn);
		let dave_me = dave.me(&app).await;
		assert_ne!(dave_me.account, mallory.account);
		let claims = EmailAddress::query()
			.filter(|email| email.address.eq(Email::parse("dave@acme.com").unwrap()))
			.all(&db.system("test: read addresses"))
			.await
			.unwrap();
		assert_eq!(claims.len(), 1);
		assert_eq!(claims[0].account_id, dave_me.account);

		// Another client at the provider may give its people other
		// subjects, so the old identities go; Carol signs in again and joins
		// the same account, by her address.
		let identities = |db: &Db| {
			let provider = provider.clone();
			let system = db.system("test: read identities");
			async move {
				Identity::query()
					.filter(|identity| identity.provider.eq(provider.clone()))
					.count(&system)
					.await
					.unwrap()
			}
		};
		assert_eq!(identities(&db).await, 3);
		let moved = SaveSsoConnection {
			client_id: "acme-client-2".into(),
			client_secret: None,
			..okta()
		};
		app.auth
			.save_organization_sso(&ada, acme, &moved, &request())
			.await
			.unwrap();
		assert_eq!(identities(&db).await, 0);
		let mut again = Browser::default();
		let landed = again
			.through(&app, &provider, person("okta2-carol", "carol@acme.com"))
			.await;
		assert_eq!(outcome(&landed), ProviderOutcome::SignedIn);
		assert_eq!(again.me(&app).await.account, carol_me.account);
		assert_eq!(identities(&db).await, 1);

		// The provider can't vouch for anyone outside the organization's
		// domains.
		let mut eve = Browser::default();
		let landed = eve
			.through(&app, &provider, person("okta-eve", "eve@elsewhere.com"))
			.await;
		assert_eq!(
			outcome(&landed),
			ProviderOutcome::Failed("organization_refused".into())
		);
		assert!(!eve.jar.contains_key("__Host-session"));

		// Only owners set it up, unless the app says otherwise.
		app.auth
			.set_member_role(&ada, acme, carol_me.account, "admin", &request())
			.await
			.unwrap();
		assert!(matches!(
			app.auth.organization_sso(&carol_me, acme).await,
			Err(AuthError::OrganizationRefused(_))
		));
		assert!(matches!(
			app.auth
				.save_organization_sso(&carol_me, acme, &okta(), &request())
				.await,
			Err(AuthError::OrganizationRefused(_))
		));

		let kinds: Vec<EventKind> = Event::query()
			.filter(|event| event.account_id.eq(Some(ada.account)))
			.all(&db.system("test: read events"))
			.await
			.unwrap()
			.into_iter()
			.map(|event| event.kind)
			.collect();
		assert!(kinds.contains(&EventKind::SsoConnectionSaved));
		assert!(kinds.contains(&EventKind::IdentityLinked));
	}
}

#[tokio::test]
async fn the_accounts_second_step_holds_unless_the_provider_did_one_and_it_is_trusted() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await;
		let acme = acme(&app, &ada).await;
		app.auth
			.save_organization_sso(&ada, acme, &okta(), &request())
			.await
			.unwrap();
		let provider = format!("sso-{acme}");

		// Carol signs up through it, then turns on an authenticator.
		let mut carol = Browser::default();
		carol
			.through(&app, &provider, person("okta-carol", "carol@acme.com"))
			.await;
		let setup = json_body(carol.post(&app, "/auth/totp", json!({})).await).await;
		let secret = setup["secret"].as_str().unwrap().to_owned();
		let confirmed = carol
			.post(
				&app,
				"/auth/totp/confirm",
				json!({ "code": totp::totp(&secret, 0) }),
			)
			.await;
		assert_eq!(confirmed.status(), StatusCode::OK);

		// On her laptop the provider says it asked for a second factor, but
		// the connection doesn't trust it yet: her own is asked for, and the
		// session works in Acme once it's done.
		let strong = || {
			let mut claims = person("okta-carol", "carol@acme.com");
			claims["amr"] = json!(["pwd", "mfa"]);
			claims
		};
		let mut laptop = Browser::default();
		let landed = laptop.through(&app, &provider, strong()).await;
		assert_eq!(
			outcome(&landed),
			ProviderOutcome::SecondFactor(vec![Factor::Totp, Factor::RecoveryCode])
		);
		let finished = laptop
			.post(
				&app,
				"/auth/second-factor",
				json!({ "code": totp::totp(&secret, 1) }),
			)
			.await;
		assert_eq!(
			finished.status(),
			StatusCode::OK,
			"{}",
			text(finished).await
		);
		let me = laptop.me(&app).await;
		assert_eq!(me.aal, Aal::Two);
		let working = app.auth.active_organization(&me).await.unwrap().unwrap();
		assert_eq!(working.id, acme);

		// Once Ada trusts the provider's, its word is the second step, and
		// the secret she didn't send again stays.
		let trusting = SaveSsoConnection {
			client_secret: None,
			trust_idp_mfa: true,
			..okta()
		};
		let saved = app
			.auth
			.save_organization_sso(&ada, acme, &trusting, &request())
			.await
			.unwrap();
		let connection = saved.connection.unwrap();
		assert!(connection.has_secret);
		assert!(connection.trust_idp_mfa);
		let mut phone = Browser::default();
		let landed = phone.through(&app, &provider, strong()).await;
		assert_eq!(outcome(&landed), ProviderOutcome::SignedIn);
		let me = phone.me(&app).await;
		assert_eq!(me.aal, Aal::Two);
		assert!(me.mfa_at.is_some());

		// A password alone, by its word, isn't two factors.
		let mut tablet = Browser::default();
		let mut weak = person("okta-carol", "carol@acme.com");
		weak["amr"] = json!(["pwd"]);
		let landed = tablet.through(&app, &provider, weak).await;
		assert!(matches!(outcome(&landed), ProviderOutcome::SecondFactor(_)));
	}
}

#[tokio::test]
async fn turned_off_or_taken_away_it_signs_no_one_in() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await;
		let acme = acme(&app, &ada).await;
		app.auth
			.save_organization_sso(&ada, acme, &okta(), &request())
			.await
			.unwrap();
		let provider = format!("sso-{acme}");

		// It signs people in; it doesn't connect to an account.
		let mut browser = Browser::default();
		browser
			.through(&app, &provider, person("okta-bob", "bob@acme.com"))
			.await;
		let linking = browser
			.post(
				&app,
				"/auth/oauth/link",
				json!({ "provider": provider, "redirect_to": "/home" }),
			)
			.await;
		assert_eq!(linking.status(), StatusCode::NOT_IMPLEMENTED);

		// Off, the sign-in screen doesn't find it, and its flow can't start.
		let off = SaveSsoConnection {
			enabled: false,
			client_secret: None,
			..okta()
		};
		app.auth
			.save_organization_sso(&ada, acme, &off, &request())
			.await
			.unwrap();
		assert_eq!(app.auth.sso_for_email("bob@acme.com").await.unwrap(), None);
		let started = Browser::default()
			.post(
				&app,
				"/auth/oauth/start",
				json!({ "provider": provider, "redirect_to": "/home" }),
			)
			.await;
		assert_eq!(started.status(), StatusCode::NOT_FOUND);

		// Nor can an ID that isn't a connection's, or one the app named.
		for id in [
			"sso-nope",
			"sso-",
			"sso-00000000-0000-0000-0000-000000000000",
		] {
			let started = Browser::default()
				.post(
					&app,
					"/auth/oauth/start",
					json!({ "provider": id, "redirect_to": "/home" }),
				)
				.await;
			assert_eq!(started.status(), StatusCode::NOT_FOUND, "{id}");
		}

		app.auth
			.remove_organization_sso(&ada, acme, &request())
			.await
			.unwrap();
		assert_eq!(
			app.auth
				.organization_sso(&ada, acme)
				.await
				.unwrap()
				.connection,
			None
		);
		let left = Identity::query()
			.filter(|identity| identity.provider.eq(provider.clone()))
			.count(&db.system("test: read identities"))
			.await
			.unwrap();
		assert_eq!(left, 0, "its identities go with it");
		assert!(matches!(
			app.auth
				.remove_organization_sso(&ada, acme, &request())
				.await,
			Err(AuthError::NotFound)
		));
	}
}

#[tokio::test]
async fn the_routes_set_it_up_and_find_it() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await;
		let acme = acme(&app, &ada).await;

		// Ada, in her browser.
		let mut browser = Browser::default();
		app.auth
			.send_email_code("ada@acme.com", &request())
			.await
			.unwrap();
		let code = app
			.mailbox
			.latest_to("ada@acme.com")
			.unwrap()
			.subject
			.rsplit(' ')
			.next()
			.unwrap()
			.to_owned();
		let verified = browser
			.post(
				&app,
				"/auth/email/verify",
				json!({ "email": "ada@acme.com", "code": code }),
			)
			.await;
		assert_eq!(verified.status(), StatusCode::OK);
		let path = format!("/auth/organizations/{acme}/sso");

		let none = browser.call(&app, "GET", &path, json!(null)).await;
		assert_eq!(none.status(), StatusCode::OK);
		let none = json_body(none).await;
		assert_eq!(none["connection"], Value::Null);
		assert_eq!(
			none["redirect_uri"],
			format!("{ORIGIN}/auth/callback/sso-{acme}")
		);

		let wrong = browser
			.post(
				&app,
				&path,
				json!({ "name": "Okta", "issuer": "https://idp.example", "client_id": "acme-client" }),
			)
			.await;
		assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
		assert_eq!(json_body(wrong).await["error"], "sso_issuer");

		let saved = browser
			.post(
				&app,
				&path,
				json!({
					"name": "Okta",
					"issuer": oidc::ISSUER,
					"client_id": "acme-client",
					"client_secret": SECRET,
					"enabled": true,
				}),
			)
			.await;
		assert_eq!(saved.status(), StatusCode::OK, "{}", text(saved).await);
		let saved = json_body(saved).await;
		assert_eq!(saved["connection"]["has_secret"], true);
		assert!(saved["connection"].get("client_secret").is_none());

		let found = browser
			.post(&app, "/auth/sso/lookup", json!({ "email": "bob@acme.com" }))
			.await;
		assert_eq!(found.status(), StatusCode::OK);
		let found = json_body(found).await;
		assert_eq!(found["provider"], format!("sso-{acme}"));
		assert_eq!(found["organization"], "Acme");

		// Signed out, too: it's what the sign-in screen asks.
		let found = Browser::default()
			.post(
				&app,
				"/auth/sso/lookup",
				json!({ "email": "bob@other.com" }),
			)
			.await;
		assert_eq!(found.status(), StatusCode::OK);
		assert_eq!(json_body(found).await, Value::Null);

		let removed = browser.call(&app, "DELETE", &path, json!(null)).await;
		assert_eq!(removed.status(), StatusCode::NO_CONTENT);
		let signed_out = Browser::default()
			.call(&app, "GET", &path, json!(null))
			.await;
		assert_eq!(signed_out.status(), StatusCode::UNAUTHORIZED);
	}
}
