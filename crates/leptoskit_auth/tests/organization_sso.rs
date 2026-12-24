//! Organizations' single sign-on over OpenID Connect, against both
//! databases and a fake identity provider: setting it up (owners only, the
//! issuer read first, never an address off the public internet), the
//! sign-in screen finding it by a typed address at a domain proven by DNS,
//! signing people in and having them join, joining the account that has
//! the address, the account's own second step unless the connection trusts
//! the provider's, and the routes. Then the same over SAML, with feature
//! `saml`: its metadata both ways, the signed response posted back, used
//! once, and switching protocols.

#![cfg(all(
	feature = "postgres",
	feature = "sqlite",
	feature = "axum",
	feature = "oauth",
	feature = "organizations"
))]

#[cfg(feature = "saml")]
#[path = "support/keycloak.rs"]
mod keycloak;
#[path = "support/oidc.rs"]
mod oidc;
#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;
#[cfg(feature = "saml")]
#[path = "support/saml.rs"]
mod saml_idp;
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
use leptoskit_auth::OrganizationNeed;
use leptoskit_auth::OrganizationOptions;
use leptoskit_auth::OrganizationPolicy;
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
		..SaveSsoConnection::default()
	}
}

fn refused<T: std::fmt::Debug>(result: leptoskit_auth::Result<T>) -> String {
	match result {
		Err(AuthError::OrganizationRefused(reason)) => reason.into_owned(),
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

	/// Signs in as `address` with a code emailed there.
	async fn sign_in(&mut self, app: &App, address: &str) {
		app.auth.send_email_code(address, &request()).await.unwrap();
		let code = app
			.mailbox
			.latest_to(address)
			.unwrap()
			.subject
			.rsplit(' ')
			.next()
			.unwrap()
			.to_owned();
		let verified = self
			.post(
				app,
				"/auth/email/verify",
				json!({ "email": address, "code": code }),
			)
			.await;
		assert_eq!(verified.status(), StatusCode::OK);
	}

	/// Starts a test of `organization`'s single sign-on from `page`, and
	/// has the identity provider answer it as `answer` says, given the
	/// URL it was sent to. Returns where the browser lands.
	async fn test_sso(
		&mut self,
		app: &App,
		organization: Id<leptoskit_auth::Organization>,
		page: &str,
		answer: impl FnOnce(&str) -> Vec<(String, String)>,
	) -> String {
		let started = self
			.post(
				app,
				&format!("/auth/organizations/{organization}/sso/test"),
				json!({ "redirect_to": page }),
			)
			.await;
		assert_eq!(started.status(), StatusCode::OK, "{}", text(started).await);
		let url = json_body(started).await["url"].as_str().unwrap().to_owned();
		let query = url::form_urlencoded::Serializer::new(String::new())
			.extend_pairs(answer(&url))
			.finish();
		let response = self
			.send(
				app,
				Request::get(format!("/auth/callback/sso-{organization}?{query}")),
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

/// How the last test of `organization`'s single sign-on went, as `me`
/// sees it.
async fn last_test(
	app: &App,
	me: &SignedIn,
	organization: Id<leptoskit_auth::Organization>,
) -> Option<leptoskit_auth::SsoTestInfo> {
	app.auth
		.organization_sso(me, organization)
		.await
		.unwrap()
		.connection
		.unwrap()
		.last_test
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
#[expect(
	clippy::too_many_lines,
	reason = "one story: each way a test ends, and what it leaves"
)]
async fn a_test_sign_in_says_how_it_went_and_signs_no_one_in() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let ada = sign_in(&app, "ada@acme.com").await;
		let acme = acme(&app, &ada).await;
		let off = SaveSsoConnection {
			enabled: false,
			..okta()
		};
		app.auth
			.save_organization_sso(&ada, acme, &off, &request())
			.await
			.unwrap();
		let last_test = || last_test(&app, &ada, acme);
		assert_eq!(last_test().await, None, "never tested");

		// Off, it's tested all the same: Bob signs in at the provider, and
		// Ada's browser comes back to the page it started on, hers still.
		let mut browser = Browser::default();
		browser.sign_in(&app, "ada@acme.com").await;
		let session = browser.jar["__Host-session"].clone();
		let mut bob = person("okta-bob", "bob@acme.com");
		bob["groups"] = json!(["Engineering"]);
		let landed = browser
			.test_sso(&app, acme, "/setup?setup=lksetup_x", |url| {
				app.idp.authorize(url, bob)
			})
			.await;
		assert_eq!(landed, "/setup?setup=lksetup_x&auth=sso_tested");
		assert_eq!(outcome(&landed), ProviderOutcome::SsoTested);

		assert_eq!(browser.jar["__Host-session"], session);
		assert!(!browser.jar.contains_key("__Host-provider"));
		let test = last_test().await.expect("a test");
		assert_eq!(test.error, None);
		assert_eq!(test.email, Some(Email::parse("bob@acme.com").unwrap()));
		assert!(test.domain_verified);
		assert_eq!(test.subject.as_deref(), Some("okta-bob"));
		assert!(!test.mfa);

		assert_eq!(
			test.claims,
			["email", "email_verified", "groups", "name"],
			"what the provider sent, not the protocol's own claims"
		);

		// No one signed in, nor was anyone made.
		let system = db.system("test: read what a test left");
		let identities = Identity::query()
			.filter(|identity| identity.provider.eq(format!("sso-{acme}")))
			.count(&system)
			.await
			.unwrap();
		assert_eq!(identities, 0);
		let bobs = EmailAddress::query()
			.filter(|email| email.address.eq(Email::parse("bob@acme.com").unwrap()))
			.count(&system)
			.await
			.unwrap();
		assert_eq!(bobs, 0);
		let tests = Event::query()
			.filter(|event| {
				event.account_id.eq(Some(ada.account)) & event.kind.eq(EventKind::SsoTested)
			})
			.count(&system)
			.await
			.unwrap();
		assert_eq!(tests, 1);

		// An address elsewhere, by a provider that asked for a second
		// factor: it worked, but that address can't sign in through it.
		let landed = browser
			.test_sso(&app, acme, "/org", |url| {
				let mut claims = person("okta-eve", "eve@other.com");
				claims["amr"] = json!(["pwd", "mfa"]);
				app.idp.authorize(url, claims)
			})
			.await;
		assert_eq!(outcome(&landed), ProviderOutcome::SsoTested);
		let test = last_test().await.unwrap();
		assert_eq!(test.error, None);
		assert!(!test.domain_verified);
		assert!(test.mfa);

		// No address: what to send.
		browser
			.test_sso(&app, acme, "/org", |url| {
				app.idp.authorize(url, json!({ "sub": "okta-nobody" }))
			})
			.await;
		let test = last_test().await.unwrap();
		assert!(test.error.unwrap().contains("`email` claim"));
		assert_eq!(test.email, None);
		assert_eq!(test.subject.as_deref(), Some("okta-nobody"));

		// The provider refused, and said why.
		browser
			.test_sso(&app, acme, "/org", |url| {
				let state = url::Url::parse(url)
					.unwrap()
					.query_pairs()
					.find(|(name, _)| name == "state")
					.unwrap()
					.1
					.into_owned();
				vec![
					("error".to_owned(), "access_denied".to_owned()),
					("state".to_owned(), state),
				]
			})
			.await;
		let test = last_test().await.unwrap();
		assert!(test.error.unwrap().contains("access_denied"));
		assert_eq!(test.subject, None);

		// Its token endpoint turned the app away.
		app.idp.tamper(oidc::Tamper::TokenError);
		browser
			.test_sso(&app, acme, "/org", |url| {
				app.idp.authorize(url, person("okta-bob", "bob@acme.com"))
			})
			.await;
		app.idp.tamper(oidc::Tamper::Nothing);
		let test = last_test().await.unwrap();
		assert!(test.error.unwrap().contains("invalid_client"));

		// Renaming it keeps the test; another client forgets it.
		browser
			.test_sso(&app, acme, "/org", |url| {
				app.idp.authorize(url, person("okta-bob", "bob@acme.com"))
			})
			.await;
		let renamed = SaveSsoConnection {
			name: "Okta Workforce".into(),
			client_secret: None,
			..off.clone()
		};
		app.auth
			.save_organization_sso(&ada, acme, &renamed, &request())
			.await
			.unwrap();
		assert!(last_test().await.is_some_and(|test| test.error.is_none()));
		let other = SaveSsoConnection {
			client_id: "acme-other".into(),
			..renamed
		};
		app.auth
			.save_organization_sso(&ada, acme, &other, &request())
			.await
			.unwrap();
		assert_eq!(last_test().await, None);

		// Only those who may set it up test it, and only in a browser.
		let bea = sign_in(&app, "bea@acme.com").await;
		let refused = app
			.auth
			.test_organization_sso(&bea, acme, None, &request())
			.await;
		assert!(refused.is_err());
		let native = RequestInfo {
			transport: leptoskit_auth::Transport::Bearer,
			..request()
		};
		let refused = app
			.auth
			.test_organization_sso(&ada, acme, None, &native)
			.await;
		assert!(matches!(refused, Err(AuthError::Unsupported(_))));

		// A test's flow signs no one in, even when the callback is sent
		// to sign-in's own path for it.
		let started = browser
			.post(
				&app,
				&format!("/auth/organizations/{acme}/sso/test"),
				json!({ "redirect_to": "/org" }),
			)
			.await;
		let url = json_body(started).await["url"].as_str().unwrap().to_owned();
		let answer = app.idp.authorize(&url, person("okta-bob", "bob@acme.com"));
		let finished = app
			.auth
			.finish_native_provider(
				&leptoskit_auth::FinishProvider {
					provider: format!("sso-{acme}"),
					token: browser.jar["__Host-provider"].clone(),
					code: answer
						.iter()
						.find(|(name, _)| name == "code")
						.map(|(_, code)| code.clone()),
					state: answer
						.iter()
						.find(|(name, _)| name == "state")
						.map(|(_, state)| state.clone()),
					..leptoskit_auth::FinishProvider::default()
				},
				&request(),
			)
			.await;
		assert!(matches!(finished, Err(AuthError::SignInExpired)));
	}
}

#[tokio::test]
async fn an_organization_may_ask_its_members_to_sign_in_through_it() {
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
		let asking = OrganizationPolicy {
			require_sso: true,
			..OrganizationPolicy::default()
		};

		// Carol signs in through it before it's asked for, and once with a
		// code.
		let mut okta_browser = Browser::default();
		okta_browser
			.through(&app, &provider, person("okta-carol", "carol@acme.com"))
			.await;
		let through_okta = okta_browser.me(&app).await;
		let mut code_browser = Browser::default();
		code_browser.sign_in(&app, "carol@acme.com").await;
		let by_code = code_browser.me(&app).await;
		assert_eq!(
			app.auth.organization_needs(&by_code, acme).await.unwrap(),
			None
		);

		// Ada, an owner, may come in another way, but only with a second
		// step, so she sets one up before asking.
		let why = refused(
			app.auth
				.set_organization_policy(&ada, acme, &asking, &request())
				.await,
		);
		assert!(why.contains("two-step verification first"), "{why}");
		let setup = app.auth.begin_totp(&ada).await.unwrap();
		let stepped = app
			.auth
			.confirm_totp(&ada, &totp::totp(&setup.secret, 0), &request())
			.await
			.unwrap()
			.sign_in
			.signed_in();
		let set = app
			.auth
			.set_organization_policy(&stepped, acme, &asking, &request())
			.await
			.unwrap();
		assert_eq!(set, asking);
		assert_eq!(
			app.auth.organization_policy(&stepped, acme).await.unwrap(),
			asking
		);

		// Signed in through it, Carol works in Acme; with a code she's still
		// a member, told how to come in, and refused until she does.
		assert_eq!(
			app.auth
				.active_organization(&through_okta)
				.await
				.unwrap()
				.map(|active| active.id),
			Some(acme)
		);
		let needed = OrganizationNeed::SingleSignOn {
			provider: provider.clone(),
			name: "Okta".into(),
		};
		let listed = app.auth.my_organizations(&by_code).await.unwrap();
		assert_eq!(listed[0].needs, Some(needed.clone()));
		assert_eq!(app.auth.active_organization(&by_code).await.unwrap(), None);
		assert!(matches!(
			app.auth.choose_organization(&by_code, Some(acme)).await,
			Err(AuthError::OrganizationPolicy(need)) if need == needed
		));
		assert!(matches!(
			app.auth.members(&by_code, acme).await,
			Err(AuthError::OrganizationPolicy(_))
		));
		let chose = code_browser
			.post(
				&app,
				"/auth/session/organization",
				json!({ "organization_id": acme }),
			)
			.await;

		assert_eq!(chose.status(), StatusCode::FORBIDDEN);
		let body = json_body(chose).await;
		assert_eq!(body["error"], "organization_policy");
		assert_eq!(
			body["message"],
			"this organization asks you to sign in with Okta"
		);
		let list = json_body(
			code_browser
				.call(&app, "GET", "/auth/organizations", json!(null))
				.await,
		)
		.await;
		assert_eq!(
			list[0]["needs"],
			json!({ "kind": "single_sign_on", "provider": provider, "name": "Okta" })
		);

		// The sign-in screen offers only it for an address there.
		let route = app
			.auth
			.sso_for_email("carol@acme.com")
			.await
			.unwrap()
			.unwrap();
		assert!(route.required);

		// Ada's session from before her second step can't come in; the one
		// after it can, without the identity provider.
		assert_eq!(
			app.auth.organization_needs(&ada, acme).await.unwrap(),
			Some(OrganizationNeed::SecondStep { enrolled: true })
		);
		assert_eq!(
			app.auth.organization_needs(&stepped, acme).await.unwrap(),
			None
		);

		// While it's off, nothing is asked of anyone.
		let off = SaveSsoConnection {
			enabled: false,
			client_secret: None,
			..okta()
		};
		app.auth
			.save_organization_sso(&stepped, acme, &off, &request())
			.await
			.unwrap();
		assert_eq!(
			app.auth.organization_needs(&by_code, acme).await.unwrap(),
			None
		);
		assert!(
			app.auth
				.sso_for_email("ada@acme.com")
				.await
				.unwrap()
				.is_none()
		);

		// Asking for it needs it on, and the change is in the trail.
		let why = refused(
			app.auth
				.set_organization_policy(&stepped, acme, &asking, &request())
				.await,
		);
		assert!(why.contains("turn on single sign-on"), "{why}");
		let changed = Event::query()
			.filter(|event| {
				event.account_id.eq(Some(ada.account))
					& event.kind.eq(EventKind::OrganizationPolicyChanged)
			})
			.count(&db.system("test: events"))
			.await
			.unwrap();
		assert_eq!(changed, 1);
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

/// Organizations' single sign-on over SAML.
#[cfg(feature = "saml")]
mod saml {
	use base64::Engine as _;
	use base64::engine::general_purpose::STANDARD;
	use leptoskit_auth::ProviderFuture;
	use leptoskit_auth::ProviderHttp;
	use leptoskit_auth::ProviderRequest;
	use leptoskit_auth::ProviderResponse;
	use leptoskit_auth::SamlBinding;
	use leptoskit_auth::SsoProtocol;

	use super::*;
	use crate::saml_idp;

	const ENTITY: &str = "http://www.okta.com/exk1";
	const SSO_URL: &str = "https://acme.okta.com/app/acme/exk1/sso/saml";
	const METADATA_URL: &str = "https://acme.okta.com/app/exk1/sso/saml/metadata";

	/// The identity provider's metadata, as Okta gives it.
	fn metadata() -> String {
		let certificate: String = saml_idp::CERTIFICATE
			.lines()
			.filter(|line| !line.starts_with("-----"))
			.collect();
		format!(
			"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
			 <md:EntityDescriptor xmlns:md=\"urn:oasis:names:tc:SAML:2.0:metadata\" \
			 entityID=\"{ENTITY}\"><md:IDPSSODescriptor WantAuthnRequestsSigned=\"false\" \
			 protocolSupportEnumeration=\"urn:oasis:names:tc:SAML:2.0:protocol\">\
			 <md:KeyDescriptor use=\"signing\">\
			 <ds:KeyInfo xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\"><ds:X509Data>\
			 <ds:X509Certificate>{certificate}</ds:X509Certificate></ds:X509Data></ds:KeyInfo>\
			 </md:KeyDescriptor>\
			 <md:SingleSignOnService Binding=\"urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect\" \
			 Location=\"{SSO_URL}\"/></md:IDPSSODescriptor></md:EntityDescriptor>"
		)
	}

	/// The network: the OpenID Connect fake, and the metadata at its URL.
	#[derive(Clone)]
	struct Network {
		oidc: FakeIdp,
	}

	impl ProviderHttp for Network {
		fn send(&self, request: ProviderRequest) -> ProviderFuture<'_> {
			if request.url == METADATA_URL {
				return Box::pin(std::future::ready(Ok(ProviderResponse {
					status: 200,
					body: metadata().into_bytes(),
				})));
			}

			self.oidc.send(request)
		}
	}

	fn saml_app(db: &Db) -> App {
		let idp = FakeIdp::new();
		let mailbox = Mailbox::new();
		let dns = Dns::default();
		let auth = Auth::builder(db, Keys::single("test", [5; 32]))
			.app_name("Notes")
			.origin(ORIGIN)
			.mailer(mailbox.clone())
			.organizations(OrganizationOptions::default())
			.domain_records(dns.clone())
			.provider_http(Network { oidc: idp.clone() })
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

	fn okta_saml() -> SaveSsoConnection {
		SaveSsoConnection {
			name: "Okta".into(),
			protocol: SsoProtocol::Saml,
			metadata: Some(metadata()),
			enabled: true,
			..SaveSsoConnection::default()
		}
	}

	/// What a sign-in started for: the request's ID and the relay state.
	struct Started {
		request_id: String,
		relay_state: String,
	}

	/// Reads DEFLATE's stored blocks, which the app sends its requests in.
	fn inflate_stored(mut bytes: &[u8]) -> Vec<u8> {
		let mut out = Vec::new();

		loop {
			let last = bytes[0] & 1 == 1;
			assert_eq!(bytes[0] & 0b110, 0, "a stored block");
			let length = usize::from(u16::from_le_bytes([bytes[1], bytes[2]]));
			out.extend_from_slice(&bytes[5..5 + length]);
			bytes = &bytes[5 + length..];

			if last {
				return out;
			}
		}
	}

	/// The sign-in request the browser is sent to the identity provider
	/// with, at `url`, for `provider`.
	fn sent(url: &str, provider: &str) -> Started {
		assert!(url.starts_with(&format!("{SSO_URL}?SAMLRequest=")), "{url}");
		let url = url::Url::parse(url).unwrap();
		let pairs: HashMap<_, _> = url.query_pairs().into_owned().collect();
		let request = inflate_stored(&STANDARD.decode(&pairs["SAMLRequest"]).unwrap());
		let request = String::from_utf8(request).unwrap();
		let document = roxmltree::Document::parse(&request).unwrap();
		let root = document.root_element();
		assert_eq!(root.tag_name().name(), "AuthnRequest");
		assert_eq!(root.attribute("Destination"), Some(SSO_URL));

		assert_eq!(
			root.attribute("AssertionConsumerServiceURL"),
			Some(format!("{ORIGIN}/auth/callback/{provider}").as_str())
		);
		Started {
			request_id: root.attribute("ID").unwrap().to_owned(),
			relay_state: pairs["RelayState"].clone(),
		}
	}

	/// The value of the attribute `name` in `html`'s first element that has
	/// `marker` before it, unescaped.
	fn attribute(html: &str, marker: &str, name: &str) -> String {
		let (_, after) = html
			.split_once(marker)
			.unwrap_or_else(|| panic!("{marker} in {html}"));
		let (_, value) = after
			.split_once(&format!("{name}=\""))
			.unwrap_or_else(|| panic!("{name} in {after}"));
		value
			.split_once('"')
			.unwrap()
			.0
			.replace("&quot;", "\"")
			.replace("&amp;", "&")
	}

	impl Browser {
		/// Starts signing in with `provider`, and reads the request the
		/// browser is sent to the identity provider with: in the query, or
		/// by way of the app's page that posts it.
		async fn start_saml(&mut self, app: &App, provider: &str) -> Started {
			let started = self
				.post(
					app,
					"/auth/oauth/start",
					json!({ "provider": provider, "redirect_to": "/home" }),
				)
				.await;
			assert_eq!(started.status(), StatusCode::OK, "{}", text(started).await);
			let url = json_body(started).await["url"].as_str().unwrap().to_owned();

			if url.starts_with(&format!("{ORIGIN}/auth/sso/request?")) {
				self.posted(app, &url, provider).await
			} else {
				sent(&url, provider)
			}
		}

		/// Opens the app's page at `url` that posts a sign-in request to the
		/// identity provider, for `provider`, and reads what it posts.
		async fn posted(&mut self, app: &App, url: &str, provider: &str) -> Started {
			let path = url.strip_prefix(ORIGIN).unwrap();
			let page = self.send(app, Request::get(path), Body::empty()).await;
			assert_eq!(page.status(), StatusCode::OK);
			let policy = page.headers()[header::CONTENT_SECURITY_POLICY]
				.to_str()
				.unwrap()
				.to_owned();
			assert!(
				policy.starts_with("default-src 'none'; script-src 'sha256-"),
				"{policy}"
			);
			// The identity provider may send the browser on to another site
			// of its own.
			assert!(!policy.contains("form-action"), "{policy}");
			assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
			assert_eq!(page.headers()[header::REFERRER_POLICY], "no-referrer");

			let html = text(page).await;
			assert_eq!(attribute(&html, "<form", "action"), SSO_URL);
			let request = STANDARD
				.decode(attribute(&html, "name=SAMLRequest", "value"))
				.unwrap();
			let request = String::from_utf8(request).unwrap();
			let document = roxmltree::Document::parse(&request).unwrap();
			let root = document.root_element();
			assert_eq!(root.tag_name().name(), "AuthnRequest");
			assert_eq!(root.attribute("Destination"), Some(SSO_URL));

			assert_eq!(
				root.attribute("AssertionConsumerServiceURL"),
				Some(format!("{ORIGIN}/auth/callback/{provider}").as_str())
			);
			Started {
				request_id: root.attribute("ID").unwrap().to_owned(),
				relay_state: attribute(&html, "name=RelayState", "value"),
			}
		}

		/// Tests `organization`'s SAML connection from `/org`, with `change`
		/// made to the identity provider's response first. Returns where the
		/// browser lands.
		async fn test_saml(
			&mut self,
			app: &App,
			organization: Id<leptoskit_auth::Organization>,
			change: impl FnOnce(&mut saml_idp::Response),
		) -> String {
			let started = self
				.post(
					app,
					&format!("/auth/organizations/{organization}/sso/test"),
					json!({ "redirect_to": "/org" }),
				)
				.await;
			assert_eq!(started.status(), StatusCode::OK, "{}", text(started).await);
			let url = json_body(started).await["url"].as_str().unwrap().to_owned();
			let provider = format!("sso-{organization}");
			let started = sent(&url, &provider);
			let mut response = saml_idp::Response::new(
				ENTITY,
				&format!("{ORIGIN}/auth/callback/{provider}"),
				&format!("{ORIGIN}/auth/sso/{organization}/metadata"),
				&started.request_id,
				leptoskit_db::now(),
			);
			change(&mut response);
			let landed = self
				.post_back(
					app,
					&provider,
					&response.encoded(),
					&started.relay_state,
					true,
				)
				.await;
			assert_eq!(landed.status(), StatusCode::SEE_OTHER);
			landed.headers()[header::LOCATION]
				.to_str()
				.unwrap()
				.to_owned()
		}

		/// Posts `response` back to the app, as the identity provider has
		/// the browser do, from the app's own page when `same_site`.
		async fn post_back(
			&mut self,
			app: &App,
			provider: &str,
			response: &str,
			relay_state: &str,
			same_site: bool,
		) -> Response {
			let form = url::form_urlencoded::Serializer::new(String::new())
				.append_pair("SAMLResponse", response)
				.append_pair("RelayState", relay_state)
				.finish();
			let mut request = Request::post(format!("/auth/callback/{provider}"))
				.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");

			if same_site {
				request = request
					.header(header::ORIGIN, ORIGIN)
					.header("sec-fetch-site", "same-origin");
			} else {
				request = request
					.header(header::ORIGIN, "https://acme.okta.com")
					.header("sec-fetch-site", "cross-site");
			}

			self.send(app, request, Body::from(form)).await
		}

		/// Signs in through the SAML identity provider as `name_id`, with
		/// `change` made to the response first. Returns where the browser
		/// lands.
		async fn through_saml(
			&mut self,
			app: &App,
			provider: &str,
			audience: &str,
			change: impl FnOnce(&mut saml_idp::Response),
		) -> String {
			let started = self.start_saml(app, provider).await;
			let acs = format!("{ORIGIN}/auth/callback/{provider}");
			let mut response = saml_idp::Response::new(
				ENTITY,
				&acs,
				audience,
				&started.request_id,
				leptoskit_db::now(),
			);
			change(&mut response);
			let landed = self
				.post_back(
					app,
					provider,
					&response.encoded(),
					&started.relay_state,
					true,
				)
				.await;
			assert_eq!(landed.status(), StatusCode::SEE_OTHER);
			landed.headers()[header::LOCATION]
				.to_str()
				.unwrap()
				.to_owned()
		}
	}

	fn person(name_id: &str, email: &str) -> impl FnOnce(&mut saml_idp::Response) {
		let name_id = name_id.to_owned();
		let email = email.to_owned();
		move |response| {
			response.name_id_format = saml_idp::PERSISTENT.into();
			response.name_id = name_id;
			response.attributes = vec![("email".into(), vec![email])];
		}
	}

	#[tokio::test]
	#[expect(
		clippy::too_many_lines,
		reason = "setting it up, then each way a response is posted back, in order"
	)]
	async fn a_saml_identity_provider_signs_its_people_in() {
		let cluster = PostgresCluster::start();

		for db in databases(cluster.as_ref()).await {
			let app = saml_app(&db);
			let ada = sign_in(&app, "ada@acme.com").await;
			let acme = acme(&app, &ada).await;
			let provider = format!("sso-{acme}");
			let audience = format!("{ORIGIN}/auth/sso/{acme}/metadata");

			// What to tell the identity provider is there before anything is
			// set up.
			let unset = app.auth.organization_sso(&ada, acme).await.unwrap();
			let app_side = unset.saml.unwrap();
			assert_eq!(app_side.entity_id, audience);
			assert_eq!(app_side.metadata_url, audience);
			assert_eq!(app_side.acs_url, unset.redirect_uri);

			// What can't be set up.
			for (save, reason) in [
				(
					SaveSsoConnection {
						metadata: None,
						..okta_saml()
					},
					"entity ID",
				),
				(
					SaveSsoConnection {
						issuer: ENTITY.into(),
						metadata: None,
						certificates: Some(saml_idp::CERTIFICATE.into()),
						..okta_saml()
					},
					"single sign-on URL",
				),
				(
					SaveSsoConnection {
						sso_url: Some("http://acme.okta.com/sso".into()),
						..okta_saml()
					},
					"https URL",
				),
				(
					SaveSsoConnection {
						issuer: "short".into(),
						..okta_saml()
					},
					"entity ID must be",
				),
			] {
				let reason_given = refused(
					app.auth
						.save_organization_sso(&ada, acme, &save, &request())
						.await,
				);
				assert!(reason_given.contains(reason), "{reason_given}");
			}

			let not_a_certificate = SaveSsoConnection {
				certificates: Some(
					"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----".into(),
				),
				..okta_saml()
			};
			assert!(matches!(
				app.auth
					.save_organization_sso(&ada, acme, &not_a_certificate, &request())
					.await,
				Err(AuthError::SsoIssuer(why)) if why.contains("certificate")
			));

			// Set up from the metadata Okta publishes, read from its URL.
			let saved = app
				.auth
				.save_organization_sso(
					&ada,
					acme,
					&SaveSsoConnection {
						metadata: Some(METADATA_URL.into()),
						..okta_saml()
					},
					&request(),
				)
				.await
				.unwrap();
			let connection = saved.connection.unwrap();
			assert_eq!(connection.protocol, SsoProtocol::Saml);
			assert_eq!(connection.issuer, ENTITY);
			assert_eq!(connection.sso_url.as_deref(), Some(SSO_URL));
			assert_eq!(connection.client_id, None);
			assert!(!connection.has_secret);
			assert_eq!(connection.certificates.len(), 1);

			assert_eq!(connection.certificates[0].subject, "CN=idp.example RSA");
			assert!(
				!connection.certificates[0].expired && !connection.certificates[0].expires_soon,
				"the test certificate lasts ten years"
			);

			// Bob is new: he signs up through it and joins.
			let mut bob = Browser::default();
			let landed = bob
				.through_saml(&app, &provider, &audience, person("00ubob", "bob@acme.com"))
				.await;
			assert_eq!(outcome(&landed), ProviderOutcome::SignedIn, "{landed}");
			assert!(landed.starts_with("/home?"), "{landed}");
			let bob_me = bob.me(&app).await;
			let working = app
				.auth
				.active_organization(&bob_me)
				.await
				.unwrap()
				.unwrap();
			assert_eq!(working.id, acme);
			assert_eq!(working.role, "member");

			// Again, on another device: the same account, by the name.
			let mut phone = Browser::default();
			phone
				.through_saml(&app, &provider, &audience, person("00ubob", "bob@acme.com"))
				.await;
			assert_eq!(phone.me(&app).await.account, bob_me.account);

			// Posted from the identity provider's site, the browser gets a
			// page that posts it again from this one, where its cookie goes.
			let mut carol = Browser::default();
			let started = carol.start_saml(&app, &provider).await;
			let acs = format!("{ORIGIN}/auth/callback/{provider}");
			let mut response = saml_idp::Response::new(
				ENTITY,
				&acs,
				&audience,
				&started.request_id,
				leptoskit_db::now(),
			);
			person("00ucarol", "carol@acme.com")(&mut response);
			let encoded = response.encoded();
			let page = carol
				.post_back(&app, &provider, &encoded, &started.relay_state, false)
				.await;
			assert_eq!(page.status(), StatusCode::OK);

			let page = text(page).await;
			assert!(page.contains("name=SAMLResponse"), "{page}");
			assert!(
				page.contains(&format!("value=\"{}\"", started.relay_state)),
				"{page}"
			);
			let landed = carol
				.post_back(&app, &provider, &encoded, &started.relay_state, true)
				.await;
			assert_eq!(landed.status(), StatusCode::SEE_OTHER);
			let location = landed.headers()[header::LOCATION].to_str().unwrap();
			assert_eq!(outcome(location), ProviderOutcome::SignedIn);

			// Used once: posting it again finds no sign-in to finish.
			let again = carol
				.post_back(&app, &provider, &encoded, &started.relay_state, true)
				.await;
			let location = again.headers()[header::LOCATION].to_str().unwrap();
			assert_eq!(
				outcome(location),
				ProviderOutcome::Failed("sign_in_expired".into())
			);

			// A response to another sign-in, or for another app, is refused,
			// and the flow is used up.
			for change in [
				Box::new(|response: &mut saml_idp::Response| {
					response.in_response_to = Some("_another".into());
				}) as Box<dyn FnOnce(&mut saml_idp::Response)>,
				Box::new(|response: &mut saml_idp::Response| {
					response.audience = "https://other.example/metadata".into();
				}),
				Box::new(|response: &mut saml_idp::Response| {
					response.sign_assertion = false;
				}),
			] {
				let mut dave = Browser::default();
				let landed = dave.through_saml(&app, &provider, &audience, change).await;
				assert!(
					matches!(outcome(&landed), ProviderOutcome::Failed(ref why) if why == "provider"),
					"{landed}"
				);
				assert!(!dave.jar.contains_key("__Host-session"));
			}

			// An address outside the organization's domains is refused.
			let mut eve = Browser::default();
			let landed = eve
				.through_saml(
					&app,
					&provider,
					&audience,
					person("00ueve", "eve@other.com"),
				)
				.await;
			assert!(
				matches!(outcome(&landed), ProviderOutcome::Failed(_)),
				"{landed}"
			);
			assert!(!eve.jar.contains_key("__Host-session"));

			// Trusted, its word that it asked for a second factor is the
			// session's second step.
			app.auth
				.save_organization_sso(
					&ada,
					acme,
					&SaveSsoConnection {
						trust_idp_mfa: true,
						..okta_saml()
					},
					&request(),
				)
				.await
				.unwrap();
			let mut laptop = Browser::default();
			laptop
				.through_saml(&app, &provider, &audience, |response| {
					person("00ubob", "bob@acme.com")(response);
					response.authn_context = saml_idp::MFA.into();
				})
				.await;
			let me = laptop.me(&app).await;
			assert_eq!(me.account, bob_me.account);
			assert_eq!(me.aal, Aal::Two);
		}
	}

	#[tokio::test]
	async fn switching_protocols_forgets_the_old_identities() {
		let cluster = PostgresCluster::start();

		for db in databases(cluster.as_ref()).await {
			let app = saml_app(&db);
			let ada = sign_in(&app, "ada@acme.com").await;
			let acme = acme(&app, &ada).await;
			let provider = format!("sso-{acme}");
			let audience = format!("{ORIGIN}/auth/sso/{acme}/metadata");
			app.auth
				.save_organization_sso(&ada, acme, &okta(), &request())
				.await
				.unwrap();
			let mut bob = Browser::default();

			bob.through(&app, &provider, super::person("okta-bob", "bob@acme.com"))
				.await;
			let bob_me = bob.me(&app).await;
			let identities = || {
				let provider = provider.clone();
				let system = db.system("test: read identities");
				async move {
					Identity::query()
						.filter(|identity| identity.provider.eq(provider.clone()))
						.all(&system)
						.await
						.unwrap()
				}
			};
			assert_eq!(identities().await.len(), 1);

			// Toggling it, as the screen does, keeps the protocol and what
			// it was given.
			let saved = app
				.auth
				.save_organization_sso(&ada, acme, &okta_saml(), &request())
				.await
				.unwrap();
			assert!(identities().await.is_empty());
			let connection = saved.connection.unwrap();
			let off = SaveSsoConnection {
				name: connection.name.clone(),
				protocol: connection.protocol,
				issuer: connection.issuer.clone(),
				enabled: false,
				..SaveSsoConnection::default()
			};
			let toggled = app
				.auth
				.save_organization_sso(&ada, acme, &off, &request())
				.await
				.unwrap()
				.connection
				.unwrap();
			assert_eq!(toggled.sso_url.as_deref(), Some(SSO_URL));
			assert_eq!(toggled.certificates, connection.certificates);
			assert!(!toggled.enabled);

			app.auth
				.save_organization_sso(&ada, acme, &okta_saml(), &request())
				.await
				.unwrap();

			// Bob signs in over SAML and joins the same account, by his
			// address.
			let mut laptop = Browser::default();
			laptop
				.through_saml(&app, &provider, &audience, person("00ubob", "bob@acme.com"))
				.await;
			assert_eq!(laptop.me(&app).await.account, bob_me.account);
			let now = identities().await;
			assert_eq!(now.len(), 1);
			assert_eq!(now[0].subject, "00ubob");
		}
	}

	#[tokio::test]
	async fn a_saml_connection_is_tested_before_its_turned_on() {
		let cluster = PostgresCluster::start();

		for db in databases(cluster.as_ref()).await {
			let app = saml_app(&db);
			let ada = sign_in(&app, "ada@acme.com").await;
			let acme = acme(&app, &ada).await;
			let off = SaveSsoConnection {
				enabled: false,
				..okta_saml()
			};
			app.auth
				.save_organization_sso(&ada, acme, &off, &request())
				.await
				.unwrap();
			let mut browser = Browser::default();
			browser.sign_in(&app, "ada@acme.com").await;

			// Its response checks out: the attributes it sent, and the
			// second factor its authentication context names.
			let landed = browser
				.test_saml(&app, acme, |response| {
					person("00ubob", "bob@acme.com")(response);
					response.authn_context = saml_idp::MFA.into();
					response
						.attributes
						.push(("firstName".into(), vec!["Bob".into()]));
				})
				.await;
			assert_eq!(landed, "/org?auth=sso_tested");
			let test = last_test(&app, &ada, acme).await.unwrap();
			assert_eq!(test.error, None);
			assert_eq!(test.email, Some(Email::parse("bob@acme.com").unwrap()));
			assert!(test.domain_verified);
			assert_eq!(test.subject.as_deref(), Some("00ubob"));
			assert!(test.mfa);

			assert_eq!(test.claims, ["email", "firstName"]);

			// No address: where to send one.
			browser
				.test_saml(&app, acme, |response| {
					person("00ubob", "bob@acme.com")(response);
					response.attributes.clear();
				})
				.await;
			let test = last_test(&app, &ada, acme).await.unwrap();
			assert!(test.error.unwrap().contains("emailAddress format"));

			// Signed for another app: what didn't check out.
			browser
				.test_saml(&app, acme, |response| {
					person("00ubob", "bob@acme.com")(response);
					response.audience = "https://other.example/metadata".into();
				})
				.await;
			let test = last_test(&app, &ada, acme).await.unwrap();
			let error = test.error.unwrap();
			assert!(error.contains("didn't check out"), "{error}");
			assert_eq!(test.email, None);

			// It's still off, and no one signed in through it.
			let sso = app.auth.organization_sso(&ada, acme).await.unwrap();
			assert!(!sso.connection.unwrap().enabled);
			let identities = Identity::query()
				.filter(|identity| identity.provider.eq(format!("sso-{acme}")))
				.count(&db.system("test: read identities"))
				.await
				.unwrap();
			assert_eq!(identities, 0);
		}
	}

	#[tokio::test]
	async fn the_apps_metadata_is_served() {
		let db = Db::connect("sqlite::memory:").await.unwrap();
		leptoskit_db::testing::create_tables(&db).await.unwrap();
		let app = saml_app(&db);
		let ada = sign_in(&app, "ada@acme.com").await;
		let acme = acme(&app, &ada).await;

		let served = Browser::default()
			.send(
				&app,
				Request::get(format!("/auth/sso/{acme}/metadata")),
				Body::empty(),
			)
			.await;
		assert_eq!(served.status(), StatusCode::OK);
		assert_eq!(
			served.headers()[header::CONTENT_TYPE],
			"application/samlmetadata+xml"
		);
		let metadata = text(served).await;
		let document = roxmltree::Document::parse(&metadata).unwrap();
		assert_eq!(
			document.root_element().attribute("entityID"),
			Some(format!("{ORIGIN}/auth/sso/{acme}/metadata").as_str())
		);
		assert!(metadata.contains(&format!("Location=\"{ORIGIN}/auth/callback/sso-{acme}\"")));
	}

	#[tokio::test]
	async fn an_identity_provider_that_takes_requests_only_by_post_gets_them_posted() {
		let cluster = PostgresCluster::start();

		for db in databases(cluster.as_ref()).await {
			let app = saml_app(&db);
			let ada = sign_in(&app, "ada@acme.com").await;
			let acme = acme(&app, &ada).await;
			let provider = format!("sso-{acme}");
			let audience = format!("{ORIGIN}/auth/sso/{acme}/metadata");

			// Its metadata offers HTTP POST alone, as Google Workspace's
			// does.
			let post_only = SaveSsoConnection {
				metadata: Some(metadata().replace("bindings:HTTP-Redirect", "bindings:HTTP-POST")),
				..okta_saml()
			};
			let saved = app
				.auth
				.save_organization_sso(&ada, acme, &post_only, &request())
				.await
				.unwrap();
			assert_eq!(saved.connection.unwrap().sso_binding, SamlBinding::Post);

			// The browser goes to a page of the app's own, which posts the
			// request there, and Bob signs in as ever.
			let mut bob = Browser::default();
			let landed = bob
				.through_saml(&app, &provider, &audience, person("00ubob", "bob@acme.com"))
				.await;
			assert_eq!(outcome(&landed), ProviderOutcome::SignedIn, "{landed}");
			bob.me(&app).await;

			// The page posts only what the app sealed, while its sign-in
			// lasts: changed or made up, it posts nothing.
			let started = Browser::default()
				.post(
					&app,
					"/auth/oauth/start",
					json!({ "provider": provider, "redirect_to": "/home" }),
				)
				.await;
			let url = json_body(started).await["url"].as_str().unwrap().to_owned();
			let sealed = url.split_once("?r=").unwrap().1.to_owned();
			let middle = sealed.len() / 2;
			let changed = format!(
				"{}{}{}",
				&sealed[..middle],
				if &sealed[middle..=middle] == "A" {
					'B'
				} else {
					'A'
				},
				&sealed[middle + 1..]
			);

			for query in [
				format!("r={changed}"),
				"r=bm90LXNlYWxlZA".to_owned(),
				"r=".to_owned(),
				String::new(),
				format!("r={}", "A".repeat(9000)),
			] {
				let page = Browser::default()
					.send(
						&app,
						Request::get(format!("/auth/sso/request?{query}")),
						Body::empty(),
					)
					.await;
				assert_eq!(page.status(), StatusCode::BAD_REQUEST, "{query}");
				let html = text(page).await;
				assert!(html.contains("This sign-in has expired"), "{html}");
				assert!(!html.contains("<form"), "{html}");
			}

			// Chosen by hand, the binding goes as chosen, and the same SSO
			// URL typed in again keeps it.
			let by_hand = SaveSsoConnection {
				issuer: ENTITY.into(),
				metadata: None,
				sso_url: Some(SSO_URL.into()),
				..okta_saml()
			};
			let kept = app
				.auth
				.save_organization_sso(&ada, acme, &by_hand, &request())
				.await
				.unwrap();
			assert_eq!(kept.connection.unwrap().sso_binding, SamlBinding::Post);
			let redirect = SaveSsoConnection {
				sso_binding: Some(SamlBinding::Redirect),
				..by_hand
			};
			let switched = app
				.auth
				.save_organization_sso(&ada, acme, &redirect, &request())
				.await
				.unwrap();
			assert_eq!(
				switched.connection.unwrap().sso_binding,
				SamlBinding::Redirect
			);
			let mut carol = Browser::default();
			let landed = carol
				.through_saml(
					&app,
					&provider,
					&audience,
					person("00ucarol", "carol@acme.com"),
				)
				.await;

			assert_eq!(outcome(&landed), ProviderOutcome::SignedIn, "{landed}");
		}
	}

	#[tokio::test]
	async fn a_native_app_signs_in_through_saml() {
		let cluster = PostgresCluster::start();

		for db in databases(cluster.as_ref()).await {
			let app = saml_app(&db);
			let ada = sign_in(&app, "ada@acme.com").await;
			let acme = acme(&app, &ada).await;
			let provider = format!("sso-{acme}");
			let audience = format!("{ORIGIN}/auth/sso/{acme}/metadata");
			let acs = format!("{ORIGIN}/auth/callback/{provider}");
			let return_to = format!("{ORIGIN}/auth/native/return");

			app.auth
				.save_organization_sso(&ada, acme, &okta_saml(), &request())
				.await
				.unwrap();

			let start = || async {
				let started = app
					.auth
					.start_native_provider(
						&provider,
						None,
						None,
						&leptoskit_auth::NativeStart::Browser {
							return_to: return_to.clone(),
						},
						&request(),
					)
					.await
					.unwrap();
				let url = url::Url::parse(&started.url).unwrap();
				let pairs: HashMap<_, _> = url.query_pairs().into_owned().collect();
				let request = inflate_stored(&STANDARD.decode(&pairs["SAMLRequest"]).unwrap());
				let request = String::from_utf8(request).unwrap();
				let document = roxmltree::Document::parse(&request).unwrap();
				let request_id = document.root_element().attribute("ID").unwrap().to_owned();
				(started.binding, request_id, pairs["RelayState"].clone())
			};
			let auth = &app.auth;
			let finish = |binding: &SessionToken, state: &str| {
				let finish = leptoskit_auth::FinishProvider {
					provider: provider.clone(),
					token: binding.expose().to_owned(),
					state: Some(state.to_owned()),
					..leptoskit_auth::FinishProvider::default()
				};
				async move { auth.finish_native_provider(&finish, &request()).await }
			};
			let bob = |request_id: &str| {
				let mut response = saml_idp::Response::new(
					ENTITY,
					&acs,
					&audience,
					request_id,
					leptoskit_db::now(),
				);
				person("00ubob", "bob@acme.com")(&mut response);
				response
			};

			// The identity provider posts to the app's ACS from its own
			// site, and the system browser goes on to the app with the
			// state alone: the response is kept for the app.
			let (binding, request_id, relay_state) = start().await;
			let response = bob(&request_id).encoded();
			let posted = Browser::default()
				.post_back(&app, &provider, &response, &relay_state, false)
				.await;
			assert_eq!(posted.status(), StatusCode::SEE_OTHER);
			let location = posted.headers()[header::LOCATION]
				.to_str()
				.unwrap()
				.to_owned();
			let returned = url::Url::parse(&location).unwrap();
			assert!(location.starts_with(&return_to), "{location}");
			let pairs: Vec<_> = returned.query_pairs().into_owned().collect();

			assert_eq!(pairs, [("state".to_owned(), relay_state.clone())]);

			// Someone else's response posted after it changes nothing: the
			// first stays.
			let mut eve = bob(&request_id);
			person("00ueve", "eve@acme.com")(&mut eve);
			Browser::default()
				.post_back(&app, &provider, &eve.encoded(), &relay_state, false)
				.await;

			// The state alone, without the binding only the app holds,
			// finishes nothing.
			let stranger = SessionToken::new("a binding the app never had");
			assert!(matches!(
				finish(&stranger, &relay_state).await,
				Err(AuthError::SignInExpired)
			));

			let finished = finish(&binding, &relay_state).await.unwrap();
			let leptoskit_auth::ProviderResult::SignedIn(signed_in) = finished else {
				panic!("{finished:?}");
			};
			assert!(signed_in.signed_up, "Bob is new");
			let emails = app
				.auth
				.emails(signed_in.signed_in().account)
				.await
				.unwrap();
			assert_eq!(emails[0].email, "bob@acme.com");

			// It's used up.
			assert!(matches!(
				finish(&binding, &relay_state).await,
				Err(AuthError::SignInExpired)
			));

			// A browser can't finish a native app's flow with its own post.
			let (_, request_id, relay_state) = start().await;
			let mut browser = Browser::default();
			let landed = browser
				.post_back(
					&app,
					&provider,
					&bob(&request_id).encoded(),
					&relay_state,
					true,
				)
				.await;
			assert!(
				landed.headers()[header::LOCATION]
					.to_str()
					.unwrap()
					.starts_with(&return_to),
				"it goes on to the app"
			);

			// A response that doesn't check out is refused when the app
			// finishes, with why.
			let (binding, request_id, relay_state) = start().await;
			let mut late = bob(&request_id);
			late.audience = "https://another.example/metadata".into();
			Browser::default()
				.post_back(&app, &provider, &late.encoded(), &relay_state, false)
				.await;
			assert!(matches!(
				finish(&binding, &relay_state).await,
				Err(AuthError::Provider(why)) if why.contains("another app")
			));

			// And without a response posted, there's nothing to finish
			// with.
			let (binding, _, relay_state) = start().await;
			assert!(matches!(
				finish(&binding, &relay_state).await,
				Err(AuthError::Provider(why)) if why.contains("no SAML response")
			));

			// Sign in with Apple on the device isn't SAML.
			assert!(
				app.auth
					.start_native_provider(
						&provider,
						None,
						None,
						&leptoskit_auth::NativeStart::AppleId,
						&request(),
					)
					.await
					.is_err()
			);
		}
	}

	/// Carol's password at Keycloak.
	const PASSWORD: &str = "a long password for carol";

	impl Browser {
		/// Where the app sends the browser with its request, at `url`, as
		/// Keycloak's driver takes it: straight there, or by way of the
		/// app's page that posts it.
		async fn keycloak_request(&mut self, app: &App, url: &str) -> keycloak::Sent {
			let Some(path) = url.strip_prefix(&format!("{ORIGIN}/auth/sso/request?")) else {
				return keycloak::Sent::Redirect(url.to_owned());
			};
			let page = self
				.send(
					app,
					Request::get(format!("/auth/sso/request?{path}")),
					Body::empty(),
				)
				.await;
			assert_eq!(page.status(), StatusCode::OK);
			let html = text(page).await;
			keycloak::Sent::Post {
				action: attribute(&html, "<form", "action"),
				fields: vec![
					(
						"SAMLRequest".into(),
						attribute(&html, "name=SAMLRequest", "value"),
					),
					(
						"RelayState".into(),
						attribute(&html, "name=RelayState", "value"),
					),
				],
			}
		}

		/// Signs Carol in through Keycloak, with `provider`, and returns her
		/// session.
		async fn through_keycloak(
			&mut self,
			app: &App,
			keycloak: &keycloak::Keycloak,
			provider: &str,
		) -> SignedIn {
			let started = self
				.post(
					app,
					"/auth/oauth/start",
					json!({ "provider": provider, "redirect_to": "/home" }),
				)
				.await;
			assert_eq!(started.status(), StatusCode::OK, "{}", text(started).await);
			let url = json_body(started).await["url"].as_str().unwrap().to_owned();
			let sent = self.keycloak_request(app, &url).await;
			let posted = keycloak.sign_in(sent, "carol", PASSWORD).await;
			assert_eq!(posted.action, format!("{ORIGIN}/auth/callback/{provider}"));
			let landed = self
				.post_back(
					app,
					provider,
					&posted.saml_response,
					&posted.relay_state,
					true,
				)
				.await;
			assert_eq!(landed.status(), StatusCode::SEE_OTHER);
			let location = landed.headers()[header::LOCATION].to_str().unwrap();
			assert_eq!(
				outcome(location),
				ProviderOutcome::SignedIn,
				"{location}: {}",
				posted.saml_response
			);
			self.me(app).await
		}
	}

	/// Signs in through a running Keycloak, when `LEPTOSKIT_KEYCLOAK_URL`
	/// names one and `LEPTOSKIT_KEYCLOAK_CA` is the PEM file of the CA its
	/// certificate is from, as the `saml interop` workflow sets them.
	/// Without them, it does nothing.
	#[tokio::test]
	async fn keycloak_signs_its_people_in() {
		let (Ok(url), Ok(ca)) = (
			std::env::var("LEPTOSKIT_KEYCLOAK_URL"),
			std::env::var("LEPTOSKIT_KEYCLOAK_CA"),
		) else {
			eprintln!(
				"no Keycloak to sign in through: LEPTOSKIT_KEYCLOAK_URL and LEPTOSKIT_KEYCLOAK_CA \
				 aren't set"
			);

			return;
		};
		let keycloak = keycloak::Keycloak::new(&url, &ca);
		let db = databases(None).await.remove(0);
		let app = saml_app(&db);
		let ada = sign_in(&app, "ada@acme.com").await;
		let acme = acme(&app, &ada).await;
		let provider = format!("sso-{acme}");

		let entity_id = format!("{ORIGIN}/auth/sso/{acme}/metadata");
		let acs = format!("{ORIGIN}/auth/callback/{provider}");
		keycloak
			.realm_with("carol", "carol@acme.com", PASSWORD)
			.await;

		// Keycloak signs the response, and names Carol by her address.
		keycloak
			.client(
				&entity_id,
				&acs,
				&keycloak::ClientOptions {
					sign_response: true,
					sign_assertion: false,
					persistent: false,
				},
			)
			.await;
		let metadata = keycloak.metadata().await;
		let save = |enabled: bool, binding: Option<SamlBinding>| SaveSsoConnection {
			name: "Keycloak".into(),
			protocol: SsoProtocol::Saml,
			metadata: Some(metadata.clone()),
			sso_binding: binding,
			enabled,
			..SaveSsoConnection::default()
		};

		// Its metadata says the realm wants signed requests, as it says of
		// every realm; this client doesn't.
		assert!(
			metadata.contains("WantAuthnRequestsSigned=\"true\""),
			"{metadata}"
		);
		let connection = app
			.auth
			.save_organization_sso(&ada, acme, &save(false, None), &request())
			.await
			.unwrap()
			.connection
			.unwrap();
		assert_eq!(connection.issuer, keycloak.issuer());
		assert_eq!(
			connection.sso_url,
			Some(format!("{}/protocol/saml", keycloak.issuer()))
		);
		assert_eq!(connection.sso_binding, SamlBinding::Redirect);

		// Ada tests it before turning it on, signing in at Keycloak as
		// Carol.
		let mut browser = Browser::default();
		browser.sign_in(&app, "ada@acme.com").await;
		let started = browser
			.post(
				&app,
				&format!("/auth/organizations/{acme}/sso/test"),
				json!({ "redirect_to": "/org" }),
			)
			.await;
		assert_eq!(started.status(), StatusCode::OK, "{}", text(started).await);
		let url = json_body(started).await["url"].as_str().unwrap().to_owned();
		let sent = browser.keycloak_request(&app, &url).await;
		let posted = keycloak.sign_in(sent, "carol", PASSWORD).await;
		assert_eq!(posted.action, acs);

		// For the record, what Keycloak sent.
		eprintln!(
			"{}",
			String::from_utf8_lossy(&STANDARD.decode(&posted.saml_response).unwrap())
		);
		let landed = browser
			.post_back(
				&app,
				&provider,
				&posted.saml_response,
				&posted.relay_state,
				true,
			)
			.await;
		assert_eq!(landed.status(), StatusCode::SEE_OTHER);
		assert_eq!(landed.headers()[header::LOCATION], "/org?auth=sso_tested");
		let test = last_test(&app, &ada, acme).await.unwrap();
		assert_eq!(test.error, None, "{:?}", posted.saml_response);
		assert_eq!(test.email, Some(Email::parse("carol@acme.com").unwrap()));
		assert_eq!(test.subject.as_deref(), Some("carol@acme.com"));

		assert!(test.domain_verified);

		// On, Carol signs in, and joins Acme.
		app.auth
			.save_organization_sso(&ada, acme, &save(true, None), &request())
			.await
			.unwrap();
		let carol = Browser::default()
			.through_keycloak(&app, &keycloak, &provider)
			.await;
		let emails = app.auth.emails(carol.account).await.unwrap();
		assert_eq!(emails[0].email, "carol@acme.com");
		let working = app.auth.active_organization(&carol).await.unwrap().unwrap();
		assert_eq!(working.id, acme);

		// Keycloak signs only the assertion, and names her by a persistent
		// ID with her address an attribute; the request goes by HTTP POST.
		keycloak
			.client(
				&entity_id,
				&acs,
				&keycloak::ClientOptions {
					sign_response: false,
					sign_assertion: true,
					persistent: true,
				},
			)
			.await;
		let connection = app
			.auth
			.save_organization_sso(&ada, acme, &save(true, Some(SamlBinding::Post)), &request())
			.await
			.unwrap()
			.connection
			.unwrap();
		assert_eq!(connection.sso_binding, SamlBinding::Post);
		let again = Browser::default()
			.through_keycloak(&app, &keycloak, &provider)
			.await;
		assert_eq!(again.account, carol.account);
	}
}
