//! Third-party sign-in through the real routes, against a fake identity
//! provider served from memory: the generic OpenID Connect client, Google,
//! Apple, Microsoft, and GitHub; forged and replayed answers; which
//! addresses each vouches for; linking, unlinking, and merging accounts;
//! and fresh sign-ins, with `max_age` and `auth_time`.

#![cfg(all(
	feature = "postgres",
	feature = "sqlite",
	feature = "oauth",
	feature = "axum"
))]

#[path = "support/oidc.rs"]
mod oidc;
#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;
#[path = "support/totp.rs"]
mod totp;

use std::collections::HashMap;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::Response;
use http_body_util::BodyExt;
use leptoskit_auth::Account;
use leptoskit_auth::AddressRules;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::EmailAddress;
use leptoskit_auth::EmailTrust;
use leptoskit_auth::Factor;
use leptoskit_auth::Identity;
use leptoskit_auth::IdentityInfo;
use leptoskit_auth::Keys;
use leptoskit_auth::Limit;
use leptoskit_auth::Limits;
use leptoskit_auth::Mailbox;
use leptoskit_auth::MergeOffer;
use leptoskit_auth::Provider;
use leptoskit_auth::ProviderInfo;
use leptoskit_auth::ProviderOptions;
use leptoskit_auth::ProviderOutcome;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::SessionResponse;
use leptoskit_auth::SessionToken;
use leptoskit_db::Db;
use leptoskit_db::Id;
use oidc::FakeIdp;
use oidc::SECRET;
use oidc::Tamper;
use postgres::PostgresCluster;
use serde_json::Value;
use serde_json::json;
use tower::ServiceExt;

const ORIGIN: &str = "https://notes.example";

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
}

fn app(db: &Db) -> App {
	app_with(db, |provider| provider)
}

/// The app, with its GitHub and Microsoft providers changed by `adjust`.
fn app_with(db: &Db, adjust: fn(Provider) -> Provider) -> App {
	app_ruled(db, adjust, AddressRules::default())
}

/// The app, with `rules` for the addresses it takes.
fn app_ruled(db: &Db, adjust: fn(Provider) -> Provider, rules: AddressRules) -> App {
	let idp = FakeIdp::new();
	let (pem, public) = oidc::apple_key();
	idp.trust_apple_key(public);
	let mailbox = Mailbox::new();
	let auth = Auth::builder(db, Keys::single("test", [3; 32]))
		.app_name("Notes")
		.origin(ORIGIN)
		.mailer(mailbox.clone())
		.provider(
			Provider::oidc(
				"company",
				"Company SSO",
				oidc::ISSUER,
				"notes-client",
				Some(SECRET.into()),
			)
			.unwrap()
			// The company's own sign-in, whose checked addresses it believes.
			.email_trust(EmailTrust::Verified),
		)
		.provider(Provider::google("google-client", SECRET))
		.provider(adjust(Provider::github("github-client", SECRET)))
		.provider(adjust(Provider::microsoft(
			"microsoft-client",
			SECRET,
			"common",
		)))
		.provider(Provider::apple("com.notes.web", "TEAM1", "KEY1", &pem).unwrap())
		.provider_http(idp.clone())
		.addresses(rules)
		.build()
		.unwrap();
	let router = Router::new().merge(auth.router()).layer(auth.layer());
	App {
		auth,
		router,
		idp,
		mailbox,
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

	async fn post(&mut self, app: &App, path: &str, body: Value) -> Response {
		let request = Request::post(path)
			.header(header::ORIGIN, ORIGIN)
			.header(header::CONTENT_TYPE, "application/json");
		self.send(app, request, Body::from(body.to_string())).await
	}

	async fn get(&mut self, app: &App, path: &str) -> Response {
		self.send(app, Request::get(path), Body::empty()).await
	}

	/// Starts signing in (or connecting, with `link`) with `provider`, signs
	/// in there as `claims`, and follows the callback back. Returns where
	/// the browser lands.
	async fn through(&mut self, app: &App, provider: &str, link: bool, claims: Value) -> String {
		let path = if link {
			"/auth/oauth/link"
		} else {
			"/auth/oauth/start"
		};

		let started = self
			.post(
				app,
				path,
				json!({ "provider": provider, "redirect_to": "/home" }),
			)
			.await;
		assert_eq!(started.status(), StatusCode::OK, "{}", text(started).await);
		let url = json_body(started).await["url"].as_str().unwrap().to_owned();
		let query = app.idp.authorize(&url, claims);
		self.callback(app, provider, &query).await
	}

	/// The provider sends the browser back with `query`, by a top-level
	/// navigation.
	async fn callback(&mut self, app: &App, provider: &str, query: &[(String, String)]) -> String {
		let query = url::form_urlencoded::Serializer::new(String::new())
			.extend_pairs(query)
			.finish();
		let response = self
			.get(app, &format!("/auth/callback/{provider}?{query}"))
			.await;
		assert_eq!(response.status(), StatusCode::SEE_OTHER);
		response.headers()[header::LOCATION]
			.to_str()
			.unwrap()
			.to_owned()
	}

	fn signed_in(&self) -> bool {
		self.jar.contains_key("__Host-session")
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

fn person(sub: &str, email: &str, verified: bool) -> Value {
	json!({ "sub": sub, "email": email, "email_verified": verified, "name": "Ada Lovelace" })
}

/// `claims` from a Google Workspace account, whose address Google hosts.
fn workspace(mut claims: Value) -> Value {
	claims["hd"] = "example.com".into();
	claims
}

/// Adds `address` to the browser's account, with the code sent to it.
async fn confirm_address(app: &App, browser: &mut Browser, address: &str) {
	let sent = browser
		.post(app, "/auth/emails", json!({ "email": address }))
		.await;
	assert_eq!(
		sent.status(),
		StatusCode::NO_CONTENT,
		"{}",
		text(sent).await
	);
	let code = app
		.mailbox
		.latest_to(address)
		.unwrap()
		.subject
		.rsplit(' ')
		.next()
		.unwrap()
		.to_owned();
	let confirmed = browser
		.post(
			app,
			"/auth/emails/confirm",
			json!({ "email": address, "code": code }),
		)
		.await;
	assert_eq!(confirmed.status(), StatusCode::OK);
	assert_eq!(json_body(confirmed).await["outcome"], "added");
}

async fn account_of(browser: &mut Browser, app: &App) -> Id<Account> {
	let session: SessionResponse =
		serde_json::from_value(json_body(browser.get(app, "/auth/session").await).await).unwrap();
	session.session.unwrap().account_id
}

async fn email_sign_in(app: &App, browser: &mut Browser, address: &str) {
	browser
		.post(app, "/auth/email/send", json!({ "email": address }))
		.await;
	let code = app
		.mailbox
		.latest_to(address)
		.unwrap()
		.subject
		.rsplit(' ')
		.next()
		.unwrap()
		.to_owned();
	let response = browser
		.post(
			app,
			"/auth/email/verify",
			json!({ "email": address, "code": code }),
		)
		.await;
	assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_token_endpoint_that_refuses_or_omits_its_token_fails_the_sign_in() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let app = app(&db);

	app.idp.tamper(Tamper::TokenError);
	let mut browser = Browser::default();
	let location = browser
		.through(
			&app,
			"company",
			false,
			person("u-10", "eve@example.com", true),
		)
		.await;
	assert_eq!(
		outcome(&location),
		ProviderOutcome::Failed("provider".into())
	);

	app.idp.tamper(Tamper::NoAccessToken);
	let mut browser = Browser::default();
	let github = json!({
		"user": { "id": 9, "login": "eve" },
		"emails": [{ "email": "eve@example.com", "primary": true, "verified": true }],
	});
	let location = browser.through(&app, "github", false, github).await;
	assert_eq!(
		outcome(&location),
		ProviderOutcome::Failed("provider".into())
	);
}

#[tokio::test]
async fn returning_to_a_page_keeps_its_query_and_fragment() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let app = app(&db);
	let mut browser = Browser::default();
	let started = browser
		.post(
			&app,
			"/auth/oauth/start",
			json!({ "provider": "company", "redirect_to": "/home?tab=1#drafts" }),
		)
		.await;
	let url = json_body(started).await["url"].as_str().unwrap().to_owned();
	let back = app
		.idp
		.authorize(&url, person("u-7", "dee@example.com", true));
	let location = browser.callback(&app, "company", &back).await;

	assert_eq!(location, "/home?tab=1&auth=signed_in#drafts");
	assert!(browser.signed_in());
}

#[tokio::test]
async fn starting_a_provider_needs_an_origin_and_a_free_ceremony_slot() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();

	// Without an origin, the provider has nowhere to come back to.
	let originless = Auth::builder(&db, Keys::single("test", [3; 32]))
		.mailer(Mailbox::new())
		.provider(Provider::github("client", SECRET))
		.build()
		.unwrap();
	let refused = originless
		.start_provider("github", None, None, &RequestInfo::default())
		.await
		.unwrap_err();
	assert!(
		matches!(&refused, AuthError::Config(message) if message.contains("[auth] origin")),
		"{refused}"
	);

	// Each start stores a challenge, and one IP may only start so many.
	let limited = Auth::builder(&db, Keys::single("test", [3; 32]))
		.mailer(Mailbox::new())
		.origin(ORIGIN)
		.provider(Provider::github("client", SECRET))
		.limits(Limits {
			ceremony_per_ip: Limit::new(1, std::time::Duration::from_secs(60)),
			..Limits::default()
		})
		.build()
		.unwrap();
	let request = RequestInfo {
		ip: Some("203.0.113.9".parse().unwrap()),
		..RequestInfo::default()
	};
	limited
		.start_provider("github", None, None, &request)
		.await
		.unwrap();
	assert!(matches!(
		limited.start_provider("github", None, None, &request).await,
		Err(AuthError::RateLimited { .. })
	));
}

#[tokio::test]
async fn a_provider_answer_missing_its_code_or_refused_returns_an_error() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let app = app(&db);
	let mut browser = Browser::default();

	// No code, only the state the flow began with.
	let started = browser
		.post(&app, "/auth/oauth/start", json!({ "provider": "company" }))
		.await;
	let url = json_body(started).await["url"].as_str().unwrap().to_owned();
	let state = url::Url::parse(&url)
		.unwrap()
		.query_pairs()
		.find(|(name, _)| name == "state")
		.unwrap()
		.1
		.into_owned();
	let location = browser
		.callback(&app, "company", &[("state".to_owned(), state)])
		.await;
	assert_eq!(
		outcome(&location),
		ProviderOutcome::Failed("provider".into())
	);

	// A provider that fails with something else isn't a cancellation.
	let started = browser
		.post(&app, "/auth/oauth/start", json!({ "provider": "company" }))
		.await;
	let url = json_body(started).await["url"].as_str().unwrap().to_owned();
	let state = url::Url::parse(&url)
		.unwrap()
		.query_pairs()
		.find(|(name, _)| name == "state")
		.unwrap()
		.1
		.into_owned();
	let location = browser
		.callback(
			&app,
			"company",
			&[
				("state".to_owned(), state),
				("error".to_owned(), "server_error".to_owned()),
			],
		)
		.await;
	assert_eq!(
		outcome(&location),
		ProviderOutcome::Failed("provider".into())
	);
}

#[tokio::test]
async fn connecting_to_an_account_signed_out_mid_flow_is_refused() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let app = app(&db);
	let mut browser = Browser::default();
	email_sign_in(&app, &mut browser, "ada@example.com").await;
	let session = browser.jar["__Host-session"].clone();

	let started = browser
		.post(&app, "/auth/oauth/link", json!({ "provider": "company" }))
		.await;
	let url = json_body(started).await["url"].as_str().unwrap().to_owned();
	let back = app
		.idp
		.authorize(&url, person("u-8", "ada@example.com", true));
	app.auth
		.sign_out(&SessionToken::new(&session), &RequestInfo::default())
		.await
		.unwrap();
	let location = browser.callback(&app, "company", &back).await;

	assert_eq!(
		outcome(&location),
		ProviderOutcome::Failed("signed_out".into())
	);
}

#[tokio::test]
async fn an_openid_connect_provider_signs_people_up_then_in() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);
		let mut browser = Browser::default();

		let providers: Vec<ProviderInfo> =
			serde_json::from_value(json_body(browser.get(&app, "/auth/providers").await).await)
				.unwrap();
		assert_eq!(providers.len(), 5);
		assert!(providers.contains(&ProviderInfo {
			id: "company".into(),
			name: "Company SSO".into()
		}));

		// The authorization request carries PKCE, state, and a nonce.
		let started = browser
			.post(&app, "/auth/oauth/start", json!({ "provider": "company" }))
			.await;
		assert!(browser.jar.contains_key("__Host-provider"));
		let url = json_body(started).await["url"].as_str().unwrap().to_owned();
		assert!(url.starts_with("https://sso.example/authorize?"));
		let query: HashMap<String, String> = url::Url::parse(&url)
			.unwrap()
			.query_pairs()
			.into_owned()
			.collect();
		assert_eq!(
			query["redirect_uri"],
			"https://notes.example/auth/callback/company"
		);
		assert_eq!(query["scope"], "openid email profile");
		assert_eq!(query["state"].len(), 43);

		assert_eq!(query["code_challenge"].len(), 43);
		assert!(query.contains_key("nonce"));

		let back = app
			.idp
			.authorize(&url, person("u-1", "ada@example.com", true));
		let location = browser.callback(&app, "company", &back).await;
		assert_eq!(location, "/?auth=signed_in");
		assert!(browser.signed_in());
		assert!(
			!browser.jar.contains_key("__Host-provider"),
			"the binding goes"
		);
		let account = account_of(&mut browser, &app).await;

		// The vouched-for address is the account's, and the identity is
		// listed.
		let email = EmailAddress::query()
			.filter(|email| email.account_id.eq(account))
			.first(&db.system("test"))
			.await
			.unwrap()
			.unwrap();
		assert_eq!(email.address.as_str(), "ada@example.com");
		assert!(email.verified_at.is_some());
		let identities: Vec<IdentityInfo> =
			serde_json::from_value(json_body(browser.get(&app, "/auth/identities").await).await)
				.unwrap();
		assert_eq!(identities.len(), 1);
		assert_eq!(identities[0].provider_name, "Company SSO");
		assert_eq!(identities[0].name.as_deref(), Some("Ada Lovelace"));

		// The same subject signs in to the same account, whatever its email
		// now says; the key set was fetched once.
		let mut again = Browser::default();
		let location = again
			.through(
				&app,
				"company",
				false,
				person("u-1", "changed@example.com", false),
			)
			.await;
		assert_eq!(location, "/home?auth=signed_in");
		assert_eq!(account_of(&mut again, &app).await, account);
		let fetched = app
			.idp
			.requests()
			.iter()
			.filter(|request| request.ends_with("/jwks"))
			.count();
		assert_eq!(fetched, 1);
	}
}

#[tokio::test]
async fn forged_replayed_and_misdirected_answers_are_refused() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let app = app(&db);

	for (tamper, code) in [
		(Tamper::ForeignKey, "provider"),
		(Tamper::Audience, "provider"),
		(Tamper::Nonce, "provider"),
		(Tamper::Expired, "provider"),
		(Tamper::Issuer, "provider"),
		(Tamper::Unsigned, "provider"),
	] {
		app.idp.tamper(tamper);
		let mut browser = Browser::default();
		let location = browser
			.through(
				&app,
				"company",
				false,
				person("u-2", "eve@example.com", true),
			)
			.await;
		assert_eq!(
			outcome(&location),
			ProviderOutcome::Failed(code.into()),
			"{tamper:?}"
		);
		assert!(!browser.signed_in(), "{tamper:?}");
	}

	app.idp.tamper(Tamper::Nothing);

	// A callback works once, and only in the browser that started it.
	let mut browser = Browser::default();
	let started = browser
		.post(&app, "/auth/oauth/start", json!({ "provider": "company" }))
		.await;
	let url = json_body(started).await["url"].as_str().unwrap().to_owned();
	let back = app
		.idp
		.authorize(&url, person("u-3", "bob@example.com", true));
	let mut attacker = Browser::default();
	let location = attacker.callback(&app, "company", &back).await;
	assert_eq!(
		outcome(&location),
		ProviderOutcome::Failed("sign_in_expired".into())
	);
	let mut other = Browser::default();

	other
		.post(&app, "/auth/oauth/start", json!({ "provider": "company" }))
		.await;
	let location = other.callback(&app, "company", &back).await;
	assert_eq!(
		outcome(&location),
		ProviderOutcome::Failed("sign_in_expired".into())
	);

	let location = browser.callback(&app, "company", &back).await;
	assert_eq!(outcome(&location), ProviderOutcome::SignedIn);
	browser
		.post(&app, "/auth/oauth/start", json!({ "provider": "company" }))
		.await;
	let location = browser.callback(&app, "company", &back).await;
	assert_eq!(
		outcome(&location),
		ProviderOutcome::Failed("sign_in_expired".into()),
		"the state was used"
	);

	// The provider's own refusal, and a flow for another provider.
	browser
		.post(&app, "/auth/oauth/start", json!({ "provider": "company" }))
		.await;
	let cancelled = vec![("error".to_owned(), "access_denied".to_owned())];
	let location = browser.callback(&app, "company", &cancelled).await;
	assert_eq!(
		outcome(&location),
		ProviderOutcome::Failed("cancelled".into())
	);
	let started = browser
		.post(&app, "/auth/oauth/start", json!({ "provider": "company" }))
		.await;
	let url = json_body(started).await["url"].as_str().unwrap().to_owned();
	let back = app
		.idp
		.authorize(&url, person("u-4", "x@example.com", true));
	let location = browser.callback(&app, "google", &back).await;

	assert_eq!(
		outcome(&location),
		ProviderOutcome::Failed("sign_in_expired".into())
	);

	// Starting: unknown providers, other sites, and native apps.
	for (body, status, code) in [
		(
			json!({ "provider": "myspace" }),
			StatusCode::NOT_FOUND,
			"unknown_provider",
		),
		(
			json!({ "provider": "company", "redirect_to": "//evil.example" }),
			StatusCode::BAD_REQUEST,
			"invalid_redirect",
		),
	] {
		let response = browser.post(&app, "/auth/oauth/start", body).await;
		assert_eq!(response.status(), status);
		assert_eq!(json_body(response).await["error"], code);
	}

	let native = app
		.router
		.clone()
		.oneshot(
			Request::post("/auth/oauth/start")
				.header(header::AUTHORIZATION, "Bearer nothing")
				.header(header::CONTENT_TYPE, "application/json")
				.body(Body::from(json!({ "provider": "company" }).to_string()))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(json_body(native).await["error"], "unsupported");
}

#[tokio::test]
async fn google_github_microsoft_and_apple_each_work_their_own_way() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let app = app(&db);

	// Google: OpenID Connect at Google's own URLs.
	let mut google = Browser::default();
	let location = google
		.through(
			&app,
			"google",
			false,
			person("g-1", "grace@example.com", true),
		)
		.await;
	assert_eq!(outcome(&location), ProviderOutcome::SignedIn);

	// GitHub: OAuth 2, then the primary address from its API. GitHub
	// checked it once but doesn't host it, so it isn't vouched for.
	let mut github = Browser::default();
	let claims = json!({
		"user": { "id": 42, "login": "linus", "name": null },
		"emails": [
			{ "email": "old@example.com", "primary": false, "verified": true },
			{ "email": "linus@example.com", "primary": true, "verified": true },
		],
	});
	let location = github.through(&app, "github", false, claims).await;
	assert_eq!(outcome(&location), ProviderOutcome::SignedIn);
	let account = account_of(&mut github, &app).await;
	let identity = Identity::query()
		.filter(|identity| identity.account_id.eq(account))
		.first(&db.system("test"))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(identity.subject, "42");
	assert_eq!(identity.name.as_deref(), Some("linus"));

	assert_eq!(identity.email.as_deref(), Some("linus@example.com"));
	assert!(!identity.email_verified);

	// Microsoft: the email claim is never vouched for, so it isn't stored
	// as the account's, and can't collide with anyone's.
	let mut microsoft = Browser::default();
	let claims = json!({
		"sub": "m-1",
		"tid": "72f988bf-86f1-41af-91ab-2d7cd011db47",
		"email": "grace@example.com",
		"email_verified": true,
	});
	let location = microsoft.through(&app, "microsoft", false, claims).await;
	assert_eq!(outcome(&location), ProviderOutcome::SignedIn);
	let account = account_of(&mut microsoft, &app).await;
	let emails = EmailAddress::query()
		.filter(|email| email.account_id.eq(account))
		.count(&db.system("test"))
		.await
		.unwrap();
	assert_eq!(emails, 0);

	// An account with no address still starts an authenticator: the app's
	// name labels it.
	let session = SessionToken::new(&microsoft.jar["__Host-session"]);
	let me = app.auth.resolve(&session).await.unwrap().unwrap();
	let setup = app.auth.begin_totp(&me).await.unwrap();
	assert!(setup.uri.starts_with("otpauth://totp/"));

	// Passkeys label themselves with the app's name when there's no address.
	#[cfg(feature = "passkey")]
	{
		let registration = app.auth.begin_passkey_registration(&me).await.unwrap();
		assert_eq!(
			serde_json::to_value(&registration).unwrap()["publicKey"]["rp"]["id"],
			"notes.example"
		);
	}

	// Apple posts its answer from its own site. That post only gets a page
	// that posts it again, from this site, where the binding cookie goes.
	let mut apple = Browser::default();
	let started = apple
		.post(
			&app,
			"/auth/oauth/start",
			json!({ "provider": "apple", "redirect_to": "/home" }),
		)
		.await;
	let url = json_body(started).await["url"].as_str().unwrap().to_owned();
	let mut back = app.idp.authorize(
		&url,
		json!({ "sub": "a-1", "email": "relay@privaterelay.appleid.com", "email_verified": "true" }),
	);
	back.push((
		"user".into(),
		r#"{"name":{"firstName":"Ada","lastName":"Lovelace"}}"#.into(),
	));
	let form = url::form_urlencoded::Serializer::new(String::new())
		.extend_pairs(&back)
		.finish();
	let cross_site = apple
		.send(
			&app,
			Request::post("/auth/callback/apple")
				.header(header::ORIGIN, "https://appleid.apple.com")
				.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded"),
			Body::from(form.clone()),
		)
		.await;
	assert_eq!(cross_site.status(), StatusCode::OK);

	let policy = cross_site.headers()[header::CONTENT_SECURITY_POLICY]
		.to_str()
		.unwrap()
		.to_owned();
	assert!(
		policy.starts_with("default-src 'none'; script-src 'sha256-"),
		"{policy}"
	);
	let page = text(cross_site).await;
	assert!(page.contains("action=\"/auth/callback/apple\""));
	assert!(page.contains("&quot;firstName&quot;"), "values are escaped");
	assert!(!apple.signed_in());

	let same_site = apple
		.send(
			&app,
			Request::post("/auth/callback/apple")
				.header(header::ORIGIN, ORIGIN)
				.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded"),
			Body::from(form),
		)
		.await;
	assert_eq!(same_site.status(), StatusCode::SEE_OTHER);
	assert!(apple.signed_in());
	let account = account_of(&mut apple, &app).await;
	let identity = Identity::query()
		.filter(|identity| identity.account_id.eq(account))
		.first(&db.system("test"))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(identity.name.as_deref(), Some("Ada Lovelace"));
	assert!(
		identity.email_verified,
		"Apple's \"true\" is a string, and it hosts its relay"
	);
}

#[tokio::test]
async fn address_rules_refuse_a_providers_sign_up() {
	let db = leptoskit_db::testing::sqlite().await;
	let rules = AddressRules {
		allow: vec!["example.com".into()],
		block_disposable: true,
		..AddressRules::default()
	};
	let app = app_ruled(&db, |provider| provider, rules);
	let refused = |location: &str| {
		assert_eq!(
			outcome(location),
			ProviderOutcome::Failed("address_not_allowed".into()),
			"{location}"
		);
	};

	let mut ada = Browser::default();
	let location = ada
		.through(
			&app,
			"company",
			false,
			person("u-1", "ada@example.com", true),
		)
		.await;
	assert_eq!(location, "/home?auth=signed_in");

	// Another domain, and an address the provider didn't vouch for, which
	// proves nothing about the domain.
	for claims in [
		person("u-2", "eve@elsewhere.example", true),
		person("u-3", "eve@example.com", false),
	] {
		let mut eve = Browser::default();
		refused(&eve.through(&app, "company", false, claims).await);
		assert!(!eve.signed_in());
	}

	// Without an allow list, only the address it vouched for is checked.
	let app = app_ruled(
		&db,
		|provider| provider,
		AddressRules {
			block: vec!["blocked.example".into()],
			..AddressRules::default()
		},
	);
	let mut eve = Browser::default();
	refused(
		&eve.through(
			&app,
			"company",
			false,
			person("u-4", "eve@blocked.example", true),
		)
		.await,
	);
	let mut grace = Browser::default();
	let location = grace
		.through(
			&app,
			"company",
			false,
			person("u-5", "grace@blocked.example", false),
		)
		.await;
	assert_eq!(
		location, "/home?auth=signed_in",
		"an unchecked address isn't kept"
	);
}

#[tokio::test]
async fn an_address_another_account_has_never_signs_in_to_it() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let app = app(&db);
	let mut owner = Browser::default();
	email_sign_in(&app, &mut owner, "ada@example.com").await;
	let owners = account_of(&mut owner, &app).await;

	let mut stranger = Browser::default();
	let location = stranger
		.through(
			&app,
			"google",
			false,
			workspace(person("g-ada", "ada@example.com", true)),
		)
		.await;
	assert_eq!(outcome(&location), ProviderOutcome::EmailInUse);
	assert!(!stranger.signed_in());
	assert_eq!(
		Account::query().count(&db.system("test")).await.unwrap(),
		1,
		"nothing is created until they choose"
	);

	// Choosing a separate account makes one, without the address.
	let response = stranger.post(&app, "/auth/oauth/continue", json!({})).await;
	assert_eq!(response.status(), StatusCode::OK);
	assert!(stranger.signed_in());
	let separate = account_of(&mut stranger, &app).await;
	assert_ne!(separate, owners);
	let emails = EmailAddress::query()
		.filter(|email| email.account_id.eq(separate))
		.count(&db.system("test"))
		.await
		.unwrap();
	assert_eq!(emails, 0);
	let again = stranger.post(&app, "/auth/oauth/continue", json!({})).await;

	assert_eq!(json_body(again).await["error"], "sign_in_expired");
}

#[tokio::test]
async fn connecting_disconnecting_and_merging_accounts() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = app(&db);

		// Someone signed up with GitHub months ago.
		let mut old = Browser::default();
		let github = json!({
			"user": { "id": 7, "login": "ada-g", "name": "Ada" },
			"emails": [{ "email": "ada@work.example", "primary": true, "verified": true }],
		});
		old.through(&app, "github", false, github.clone()).await;
		let absorbed = account_of(&mut old, &app).await;
		// GitHub doesn't vouch for the address, so they confirmed it.
		confirm_address(&app, &mut old, "ada@work.example").await;

		// Today they sign up with email, and connect Google, then GitHub.
		let mut browser = Browser::default();
		email_sign_in(&app, &mut browser, "ada@example.com").await;
		let survivor = account_of(&mut browser, &app).await;
		let location = browser
			.through(&app, "google", true, person("g-1", "ada@gmail.com", true))
			.await;
		assert_eq!(location, "/home?auth=linked");
		assert!(
			app.mailbox
				.latest_to("ada@example.com")
				.unwrap()
				.subject
				.contains("Google was connected")
		);
		let location = browser
			.through(&app, "google", true, person("g-1", "ada@gmail.com", true))
			.await;
		assert_eq!(outcome(&location), ProviderOutcome::AlreadyLinked);

		let location = browser.through(&app, "github", true, github.clone()).await;
		assert_eq!(outcome(&location), ProviderOutcome::Merge);

		let offer: Option<MergeOffer> =
			serde_json::from_value(json_body(browser.get(&app, "/auth/merge").await).await)
				.unwrap();
		let offer = offer.unwrap();
		assert_eq!(offer.provider, "github");
		assert_eq!(offer.emails, ["ada@work.example"]);
		assert_eq!(offer.identities, ["GitHub"]);
		assert_eq!(offer.second_factor, [] as [Factor; 0]);

		// Not while the other account is disabled: merging it away would
		// shed the ban.
		app.auth
			.disable(absorbed, &RequestInfo::default())
			.await
			.unwrap();
		let refused = browser
			.post(
				&app,
				"/auth/merge",
				json!({ "mode": "move_login", "confirm": true }),
			)
			.await;
		assert_eq!(json_body(refused).await["error"], "disabled");
		app.auth.enable(absorbed).await.unwrap();

		// Not without an explicit go-ahead.
		let refused = browser
			.post(
				&app,
				"/auth/merge",
				json!({ "mode": "move_login", "confirm": false }),
			)
			.await;
		assert_eq!(json_body(refused).await["error"], "unsupported");

		let merged = browser
			.post(
				&app,
				"/auth/merge",
				json!({ "mode": "move_login", "confirm": true }),
			)
			.await;
		assert_eq!(merged.status(), StatusCode::NO_CONTENT);
		let identities: Vec<IdentityInfo> =
			serde_json::from_value(json_body(browser.get(&app, "/auth/identities").await).await)
				.unwrap();
		assert_eq!(identities.len(), 2);
		let system = db.system("test");
		assert!(Account::find(&system, absorbed).await.unwrap().is_none());
		assert_eq!(app.auth.resolve_merged(absorbed).await.unwrap(), survivor);

		assert_eq!(app.auth.resolve_merged(survivor).await.unwrap(), survivor);
		let moved = EmailAddress::query()
			.filter(|email| email.account_id.eq(survivor))
			.count(&system)
			.await
			.unwrap();
		assert_eq!(moved, 3, "email, gmail, and work addresses");
		assert!(!old.signed_in() || account_of_or_none(&mut old, &app).await.is_none());

		// GitHub now signs in here; the offer is gone.
		let mut later = Browser::default();
		later.through(&app, "github", false, github).await;
		assert_eq!(account_of(&mut later, &app).await, survivor);
		let none = json_body(browser.get(&app, "/auth/merge").await).await;
		assert_eq!(none, Value::Null);

		// Disconnecting keeps a way to sign in.
		let google = identities
			.iter()
			.find(|identity| identity.provider == "google")
			.unwrap();
		let response = browser
			.post(&app, "/auth/identities/unlink", json!({ "id": google.id }))
			.await;
		assert_eq!(response.status(), StatusCode::NO_CONTENT);
		let response = browser
			.post(&app, "/auth/identities/unlink", json!({ "id": google.id }))
			.await;
		assert_eq!(json_body(response).await["error"], "not_found");
	}
}

async fn account_of_or_none(browser: &mut Browser, app: &App) -> Option<Id<Account>> {
	let session: SessionResponse =
		serde_json::from_value(json_body(browser.get(app, "/auth/session").await).await).unwrap();
	session.session.map(|session| session.account_id)
}

#[tokio::test]
async fn the_last_way_to_sign_in_stays_and_merges_respect_two_step() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let app = app(&db);

	// An account with only Microsoft, whose address isn't kept, can't drop
	// it.
	let mut only = Browser::default();
	only.through(
		&app,
		"microsoft",
		false,
		json!({ "sub": "m-9", "tid": "72f988bf-86f1-41af-91ab-2d7cd011db47" }),
	)
	.await;
	let identities: Vec<IdentityInfo> =
		serde_json::from_value(json_body(only.get(&app, "/auth/identities").await).await).unwrap();
	let response = only
		.post(
			&app,
			"/auth/identities/unlink",
			json!({ "id": identities[0].id }),
		)
		.await;
	assert_eq!(json_body(response).await["error"], "last_sign_in_method");

	// The other account turns on an authenticator; merging it then needs a
	// code from it.
	let mut other = Browser::default();
	email_sign_in(&app, &mut other, "grace@example.com").await;
	let setup = json_body(other.post(&app, "/auth/totp", json!({})).await).await;
	let secret = setup["secret"].as_str().unwrap().to_owned();
	let confirmed = other
		.post(
			&app,
			"/auth/totp/confirm",
			json!({ "code": totp::totp(&secret, 0) }),
		)
		.await;
	assert_eq!(confirmed.status(), StatusCode::OK);
	let linked = other
		.through(
			&app,
			"google",
			true,
			person("g-grace", "grace@gmail.com", true),
		)
		.await;
	assert_eq!(outcome(&linked), ProviderOutcome::Linked);

	// Signing in with Google now asks for the second factor.
	let mut grace = Browser::default();
	let location = grace
		.through(
			&app,
			"google",
			false,
			person("g-grace", "grace@gmail.com", true),
		)
		.await;
	assert_eq!(
		outcome(&location),
		ProviderOutcome::SecondFactor(vec![Factor::Totp, Factor::RecoveryCode])
	);
	assert!(grace.jar.contains_key("__Host-second-factor"));
	assert!(!grace.signed_in());

	let mut ada = Browser::default();
	email_sign_in(&app, &mut ada, "ada@example.com").await;
	let location = ada
		.through(
			&app,
			"google",
			true,
			person("g-grace", "grace@gmail.com", true),
		)
		.await;
	assert_eq!(outcome(&location), ProviderOutcome::Merge);
	let offer = json_body(ada.get(&app, "/auth/merge").await).await;
	assert_eq!(offer["second_factor"], json!(["totp", "recovery_code"]));

	let without = ada
		.post(
			&app,
			"/auth/merge",
			json!({ "mode": "move_login", "confirm": true }),
		)
		.await;
	assert_eq!(json_body(without).await["error"], "step_up_required");
	let wrong = ada
		.post(
			&app,
			"/auth/merge",
			json!({ "mode": "move_login", "confirm": true, "code": "000000" }),
		)
		.await;
	assert_eq!(json_body(wrong).await["error"], "invalid_code");
	let right = ada
		.post(
			&app,
			"/auth/merge",
			json!({ "mode": "move_login", "confirm": true, "code": totp::totp(&secret, 1) }),
		)
		.await;
	assert_eq!(
		right.status(),
		StatusCode::NO_CONTENT,
		"{}",
		text(right).await
	);

	// Cancelling an offer that's gone is fine; an absorbed account has no
	// offer to make.
	let response = ada.post(&app, "/auth/merge/cancel", json!({})).await;
	assert_eq!(response.status(), StatusCode::NO_CONTENT);
}

/// How long the fresh sign-ins below accept since the person last
/// authenticated at the provider.
const FRESH: std::time::Duration = std::time::Duration::from_mins(5);

/// The app, with a route of its own that starts a fresh sign-in with the
/// company's single sign-on, and a second provider at the same issuer
/// trusted to date sessions by its `auth_time`.
fn fresh_app(db: &Db) -> App {
	let idp = FakeIdp::new();
	let mailbox = Mailbox::new();
	let auth = Auth::builder(db, Keys::single("test", [3; 32]))
		.app_name("Notes")
		.origin(ORIGIN)
		.mailer(mailbox.clone())
		.provider(
			Provider::oidc(
				"company",
				"Company SSO",
				oidc::ISSUER,
				"notes-client",
				Some(SECRET.into()),
			)
			.unwrap(),
		)
		.provider(
			Provider::oidc(
				"trusted",
				"Trusted SSO",
				oidc::ISSUER,
				"trusted-client",
				Some(SECRET.into()),
			)
			.unwrap()
			.trust_auth_time(true),
		)
		.provider(Provider::github("github-client", SECRET))
		.provider_http(idp.clone())
		.build()
		.unwrap();
	let fresh = auth.clone();
	let router = Router::new()
		.route(
			"/fresh",
			axum::routing::get(move |request: RequestInfo| {
				let auth = fresh.clone();
				async move {
					auth.provider_sign_in_redirect(
						"company",
						Some("/settings/danger"),
						ProviderOptions::fresh(FRESH),
						&request,
					)
					.await
				}
			}),
		)
		.merge(auth.router())
		.layer(auth.layer());
	App {
		auth,
		router,
		idp,
		mailbox,
	}
}

/// Seconds since the epoch, `seconds` from now.
fn epoch_in(seconds: i64) -> i64 {
	leptoskit_db::now().timestamp() + seconds
}

/// Someone at the provider, who last authenticated there at `auth_time`
/// (seconds since the epoch), or who the ID token doesn't say when, with
/// `None`.
fn signed_in_at(sub: &str, auth_time: Option<i64>) -> Value {
	let mut claims = person(sub, &format!("{sub}@example.com"), true);

	if let Some(auth_time) = auth_time {
		claims["auth_time"] = auth_time.into();
	}

	claims
}

/// Who the browser's session says is signed in, and when they proved it.
async fn session_of(browser: &Browser, app: &App) -> leptoskit_auth::SignedIn {
	let token = browser.jar.get("__Host-session").expect("a session");
	app.auth
		.resolve(&SessionToken::new(token.as_str()))
		.await
		.unwrap()
		.expect("a live session")
}

impl Browser {
	/// Starts a fresh sign-in at the app's own `/fresh`, which sends the
	/// browser straight to the provider. Returns the authorization page.
	async fn start_fresh(&mut self, app: &App) -> String {
		let response = self.get(app, "/fresh").await;
		assert_eq!(
			response.status(),
			StatusCode::SEE_OTHER,
			"{}",
			text(response).await
		);
		assert!(self.jar.contains_key("__Host-provider"), "the binding");
		response.headers()[header::LOCATION]
			.to_str()
			.unwrap()
			.to_owned()
	}
}

/// The authorization page without the parameters named, as a browser that
/// tampered with it would send it.
fn without(url: &str, names: &[&str]) -> String {
	let mut url = url::Url::parse(url).unwrap();
	let kept: Vec<(String, String)> = url
		.query_pairs()
		.into_owned()
		.filter(|(name, _)| !names.contains(&name.as_str()))
		.collect();
	url.query_pairs_mut().clear().extend_pairs(kept);
	url.into()
}

#[tokio::test]
async fn a_fresh_sign_in_asks_for_and_checks_a_recent_authentication() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = fresh_app(&db);

		// The authorization page asks to sign in again, within five minutes.
		let mut ada = Browser::default();
		let url = ada.start_fresh(&app).await;
		let query: HashMap<String, String> = url::Url::parse(&url)
			.unwrap()
			.query_pairs()
			.into_owned()
			.collect();
		assert_eq!(query.get("max_age").map(String::as_str), Some("300"));
		assert_eq!(query.get("prompt").map(String::as_str), Some("login"));

		// Authenticated there half a minute ago: signed in, and the session
		// says when.
		let auth_time = epoch_in(-30);
		let back = app
			.idp
			.authorize(&url, signed_in_at("u-1", Some(auth_time)));
		let location = ada.callback(&app, "company", &back).await;
		assert_eq!(location, "/settings/danger?auth=signed_in");
		let me = session_of(&ada, &app).await;
		assert_eq!(me.authenticated_at.timestamp(), auth_time);
		assert!(me.authenticated_within(FRESH));

		// Within the minute's clock skew past the five minutes: still fine.
		let mut skewed = Browser::default();
		let url = skewed.start_fresh(&app).await;
		let back = app
			.idp
			.authorize(&url, signed_in_at("u-1", Some(epoch_in(-330))));
		let location = skewed.callback(&app, "company", &back).await;
		assert_eq!(outcome(&location), ProviderOutcome::SignedIn);

		// An ID token that doesn't say when, says too long ago, or says
		// later than now is refused, and signs no one in.
		for auth_time in [None, Some(epoch_in(-3600)), Some(epoch_in(3600))] {
			let mut browser = Browser::default();
			let url = browser.start_fresh(&app).await;
			let back = app.idp.authorize(&url, signed_in_at("u-2", auth_time));
			let location = browser.callback(&app, "company", &back).await;
			assert_eq!(
				outcome(&location),
				ProviderOutcome::Failed("provider".into()),
				"{auth_time:?}"
			);
			assert!(!browser.signed_in(), "{auth_time:?}");
		}

		// A sign-in without a maximum age goes on as it always has, whatever
		// the provider says: the session is dated by when it started here.
		let mut grace = Browser::default();
		let location = grace
			.through(
				&app,
				"company",
				false,
				signed_in_at("u-3", Some(epoch_in(-3600))),
			)
			.await;
		assert_eq!(location, "/home?auth=signed_in");
		assert!(session_of(&grace, &app).await.authenticated_within(FRESH));
		let mut quiet = Browser::default();
		let location = quiet
			.through(&app, "company", false, signed_in_at("u-4", None))
			.await;
		assert_eq!(location, "/home?auth=signed_in");
	}
}

#[tokio::test]
async fn a_maximum_age_stripped_from_the_authorization_page_still_holds() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = fresh_app(&db);

		// The browser drops `max_age` and `prompt` on the way, and the
		// provider, not asked, reuses a sign-in from an hour ago, or says
		// nothing of when. The flow kept its maximum age on the server.
		for auth_time in [Some(epoch_in(-3600)), None] {
			let mut browser = Browser::default();
			let url = browser.start_fresh(&app).await;
			let tampered = without(&url, &["max_age", "prompt"]);
			assert!(!tampered.contains("max_age"), "{tampered}");
			let back = app.idp.authorize(&tampered, signed_in_at("u-1", auth_time));
			let location = browser.callback(&app, "company", &back).await;
			assert_eq!(
				outcome(&location),
				ProviderOutcome::Failed("provider".into()),
				"{auth_time:?}"
			);

			assert!(!browser.signed_in(), "{auth_time:?}");
		}

		// A larger `max_age` in its place changes nothing either.
		let mut browser = Browser::default();
		let url = browser.start_fresh(&app).await;
		let mut loosened = url::Url::parse(&without(&url, &["max_age"])).unwrap();
		loosened.query_pairs_mut().append_pair("max_age", "86400");
		let back = app.idp.authorize(
			loosened.as_str(),
			signed_in_at("u-1", Some(epoch_in(-3600))),
		);
		let location = browser.callback(&app, "company", &back).await;
		assert_eq!(
			outcome(&location),
			ProviderOutcome::Failed("provider".into())
		);
	}
}

#[tokio::test]
async fn a_provider_trusted_for_auth_time_dates_its_sessions_by_it() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = fresh_app(&db);

		// Signed in there two hours ago: the session says so, so it isn't
		// fresh, though it started just now.
		let auth_time = epoch_in(-2 * 3600);
		let mut ada = Browser::default();
		let location = ada
			.through(&app, "trusted", false, signed_in_at("u-1", Some(auth_time)))
			.await;
		assert_eq!(location, "/home?auth=signed_in");
		let me = session_of(&ada, &app).await;
		assert_eq!(me.authenticated_at.timestamp(), auth_time);
		assert!(!me.authenticated_within(FRESH));
		assert!(me.authenticated_within(std::time::Duration::from_hours(3)));

		// Without an `auth_time`, or with one in the future, it can't date
		// the session, so it doesn't start one.
		for auth_time in [None, Some(epoch_in(3600))] {
			let mut browser = Browser::default();
			let location = browser
				.through(&app, "trusted", false, signed_in_at("u-2", auth_time))
				.await;
			assert_eq!(
				outcome(&location),
				ProviderOutcome::Failed("provider".into()),
				"{auth_time:?}"
			);
			assert!(!browser.signed_in(), "{auth_time:?}");
		}
	}
}

#[tokio::test]
async fn a_maximum_age_needs_a_provider_that_issues_id_tokens() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let app = fresh_app(&db);
	let request = RequestInfo::default();

	let refused = app
		.auth
		.start_provider_with(
			"github",
			None,
			Some("/home"),
			ProviderOptions::fresh(FRESH),
			&request,
		)
		.await
		.unwrap_err();
	assert!(matches!(refused, AuthError::Unsupported(_)), "{refused}");

	// Asking only for the prompt is fine with any provider.
	app.auth
		.start_provider_with(
			"github",
			None,
			Some("/home"),
			ProviderOptions::new().prompt(leptoskit_auth::Prompt::Login),
			&request,
		)
		.await
		.unwrap();
}

#[tokio::test]
async fn a_second_factor_keeps_when_the_person_signed_in_at_the_provider() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = fresh_app(&db);

		// Ada signs up with the provider trusted for `auth_time`, having
		// signed in there just now, and turns on an authenticator.
		let mut ada = Browser::default();
		let location = ada
			.through(
				&app,
				"trusted",
				false,
				signed_in_at("u-1", Some(epoch_in(-10))),
			)
			.await;
		assert_eq!(location, "/home?auth=signed_in");
		let setup = json_body(ada.post(&app, "/auth/totp", json!({})).await).await;
		let secret = setup["secret"].as_str().unwrap().to_owned();
		let confirmed = ada
			.post(
				&app,
				"/auth/totp/confirm",
				json!({ "code": totp::totp(&secret, 0) }),
			)
			.await;
		assert_eq!(confirmed.status(), StatusCode::OK);

		// On her laptop the provider answers with a sign-in from two hours
		// ago. Her code finishes signing in, but the session still says when
		// she last authenticated there, so it isn't fresh.
		let auth_time = epoch_in(-2 * 3600);
		let mut laptop = Browser::default();
		let location = laptop
			.through(&app, "trusted", false, signed_in_at("u-1", Some(auth_time)))
			.await;
		assert_eq!(
			outcome(&location),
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
		let me = session_of(&laptop, &app).await;
		assert!(me.mfa_at.is_some());

		assert_eq!(me.authenticated_at.timestamp(), auth_time);
		assert!(!me.authenticated_within(FRESH));
	}
}

impl Browser {
	/// Starts signing in with `provider`, coming back to `redirect_to`.
	async fn start_for(&mut self, app: &App, provider: &str, redirect_to: &str) -> Response {
		self.post(
			app,
			"/auth/oauth/start",
			json!({ "provider": provider, "redirect_to": redirect_to }),
		)
		.await
	}
}

/// The values of `name` in `url`'s query.
fn query_values(url: &str, name: &str) -> Vec<String> {
	url::Url::parse(url)
		.unwrap()
		.query_pairs()
		.filter(|(key, _)| key == name)
		.map(|(_, value)| value.into_owned())
		.collect()
}

#[tokio::test]
async fn signing_in_for_an_app_that_asked_for_a_fresh_sign_in_is_fresh_at_the_provider() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = fresh_app(&db);
		// Where `/oauth/authorize` sends someone it asks to sign in again:
		// back to the same request, with the `max_age` it now holds them to
		// and the time a sign-in must come after.
		let back_to = "/oauth/authorize?client_id=cli&request_uri=urn%3Aietf%3Aparams%3Aoauth%\
		               3Arequest_uri%3Aabc&max_age=120&login_after=sealed";

		// The provider is asked to sign them in again, within two minutes.
		let mut ada = Browser::default();
		let started = ada.start_for(&app, "company", back_to).await;
		assert_eq!(started.status(), StatusCode::OK);
		let url = json_body(started).await["url"].as_str().unwrap().to_owned();
		assert_eq!(query_values(&url, "prompt"), ["login"]);
		assert_eq!(query_values(&url, "max_age"), ["120"]);

		// Its answer must say so: an hour-old sign-in there signs no one in.
		let back = app
			.idp
			.authorize(&url, signed_in_at("u-1", Some(epoch_in(-3600))));
		let location = ada.callback(&app, "company", &back).await;
		assert_eq!(
			outcome(&location),
			ProviderOutcome::Failed("provider".into())
		);
		assert!(!ada.signed_in());

		// Signed in there again just now: back to the request, with a
		// session dated by it.
		let started = ada.start_for(&app, "company", back_to).await;
		let url = json_body(started).await["url"].as_str().unwrap().to_owned();
		let auth_time = epoch_in(-5);
		let back = app
			.idp
			.authorize(&url, signed_in_at("u-1", Some(auth_time)));
		let location = ada.callback(&app, "company", &back).await;
		assert_eq!(location, format!("{back_to}&auth=signed_in"));
		assert_eq!(
			session_of(&ada, &app).await.authenticated_at.timestamp(),
			auth_time
		);

		// A provider that can't say when someone signed in can't be used for
		// it, and starts nothing.
		let mut grace = Browser::default();
		let refused = grace.start_for(&app, "github", back_to).await;
		assert_eq!(refused.status(), StatusCode::NOT_IMPLEMENTED);
		assert!(!grace.jar.contains_key("__Host-provider"));

		// A `max_age` alone, with no new sign-in asked for, is checked but
		// not prompted for.
		let mut alan = Browser::default();
		let started = alan
			.start_for(
				&app,
				"company",
				"/oauth/authorize?client_id=cli&max_age=600",
			)
			.await;
		let url = json_body(started).await["url"].as_str().unwrap().to_owned();
		assert_eq!(query_values(&url, "max_age"), ["600"]);
		assert!(query_values(&url, "prompt").is_empty(), "{url}");
		let back = app
			.idp
			.authorize(&url, signed_in_at("u-2", Some(epoch_in(-3600))));
		let location = alan.callback(&app, "company", &back).await;
		assert_eq!(
			outcome(&location),
			ProviderOutcome::Failed("provider".into())
		);

		// The sign-in page, coming back to finish a second step before going
		// on to the request, asks the same.
		let through_sign_in = format!(
			"/sign-in?return_to={}",
			url::form_urlencoded::byte_serialize(back_to.as_bytes()).collect::<String>()
		);
		let mut ada = Browser::default();
		let started = ada.start_for(&app, "company", &through_sign_in).await;
		let url = json_body(started).await["url"].as_str().unwrap().to_owned();
		assert_eq!(query_values(&url, "prompt"), ["login"]);
		assert_eq!(query_values(&url, "max_age"), ["120"]);

		// Anywhere else, or a request that asked for neither, signs in as
		// it always has.
		for elsewhere in [
			"/home?max_age=5&login_after=sealed",
			"/oauth/authorize/x?max_age=5",
			"/oauth/authorize?client_id=cli",
			"/sign-in?return_to=%2Fhome%3Fmax_age%3D5%26login_after%3Dsealed",
			"/sign-in?max_age=5&login_after=sealed",
		] {
			let mut browser = Browser::default();
			let started = browser.start_for(&app, "company", elsewhere).await;
			assert_eq!(started.status(), StatusCode::OK, "{elsewhere}");
			let url = json_body(started).await["url"].as_str().unwrap().to_owned();
			assert!(query_values(&url, "max_age").is_empty(), "{elsewhere}");
			assert!(query_values(&url, "prompt").is_empty(), "{elsewhere}");
			let started = browser.start_for(&app, "github", elsewhere).await;
			assert_eq!(started.status(), StatusCode::OK, "{elsewhere}");
		}
	}
}

#[tokio::test]
async fn trusting_auth_time_needs_a_provider_that_issues_id_tokens() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	let build = |provider: Provider| {
		Auth::builder(&db, Keys::single("test", [3; 32]))
			.app_name("Notes")
			.origin(ORIGIN)
			.mailer(Mailbox::new())
			.provider(provider)
			.build()
	};

	match build(Provider::github("github-client", SECRET).trust_auth_time(true)) {
		Err(AuthError::Config(message)) => {
			assert!(message.contains("github"), "{message}");
		}
		Err(error) => panic!("{error}"),
		Ok(_) => panic!("GitHub has no ID tokens to read `auth_time` from"),
	}

	assert!(build(Provider::github("github-client", SECRET)).is_ok());
	assert!(build(Provider::google("google-client", SECRET).trust_auth_time(true)).is_ok());
}

/// The addresses `account` has confirmed.
async fn addresses(db: &Db, account: Id<Account>) -> Vec<String> {
	EmailAddress::query()
		.filter(|email| email.account_id.eq(account) & email.verified_at.is_not_null())
		.all(&db.system("test"))
		.await
		.unwrap()
		.into_iter()
		.map(|email| email.address.to_string())
		.collect()
}

/// Signs `claims` up with `provider`, and says which addresses the new
/// account got.
async fn signs_up_with(app: &App, db: &Db, provider: &str, claims: Value) -> Vec<String> {
	let mut browser = Browser::default();
	let location = browser.through(app, provider, false, claims).await;
	assert_eq!(outcome(&location), ProviderOutcome::SignedIn, "{provider}");
	addresses(db, account_of(&mut browser, app).await).await
}

#[tokio::test]
async fn google_vouches_only_for_the_addresses_it_hosts() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let app = app(&db);

	// A Gmail address, which Google checked.
	assert_eq!(
		signs_up_with(&app, &db, "google", person("g-1", "ada@gmail.com", true)).await,
		["ada@gmail.com"]
	);
	assert_eq!(
		signs_up_with(
			&app,
			&db,
			"google",
			person("g-2", "bo@GoogleMail.com", true)
		)
		.await,
		["bo@googlemail.com"]
	);
	// Not one it says it didn't check.
	assert!(
		signs_up_with(&app, &db, "google", person("g-3", "cy@gmail.com", false))
			.await
			.is_empty()
	);
	// A Google Workspace account's, which names its domain in `hd`.
	assert_eq!(
		signs_up_with(
			&app,
			&db,
			"google",
			workspace(person("g-4", "dee@example.com", true))
		)
		.await,
		["dee@example.com"]
	);

	// Another address, which Google checked once, when the account was
	// made, waits on the connected account until a code confirms it.
	let mut browser = Browser::default();
	let location = browser
		.through(
			&app,
			"google",
			false,
			person("g-5", "eve@example.com", true),
		)
		.await;
	assert_eq!(outcome(&location), ProviderOutcome::SignedIn);
	let account = account_of(&mut browser, &app).await;
	assert!(addresses(&db, account).await.is_empty());
	let identities = identities_of(&app, &mut browser).await;
	assert_eq!(identities[0].email.as_deref(), Some("eve@example.com"));
	assert!(!identities[0].email_confirmed);

	confirm_address(&app, &mut browser, "eve@example.com").await;
	assert_eq!(addresses(&db, account).await, ["eve@example.com"]);
	assert!(identities_of(&app, &mut browser).await[0].email_confirmed);
}

async fn identities_of(app: &App, browser: &mut Browser) -> Vec<IdentityInfo> {
	serde_json::from_value(json_body(browser.get(app, "/auth/identities").await).await).unwrap()
}

#[tokio::test]
async fn other_providers_vouch_only_when_the_app_believes_them() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let app = app_with(&db, |provider| provider.email_trust(EmailTrust::Verified));
	let github = |id: u64, address: &str| {
		json!({
			"user": { "id": id, "login": "linus", "name": null },
			"emails": [{ "email": address, "primary": true, "verified": true }],
		})
	};

	// GitHub's `verified` flag, believed.
	assert_eq!(
		signs_up_with(&app, &db, "github", github(1, "linus@example.com")).await,
		["linus@example.com"]
	);

	// Microsoft's tokens have no `email_verified`: `xms_edov` is what says
	// the address's domain is the tenant's own.
	let microsoft = |sub: &str, address: &str| {
		json!({
			"sub": sub,
			"tid": "72f988bf-86f1-41af-91ab-2d7cd011db47",
			"email": address,
			"email_verified": true,
		})
	};
	assert!(
		signs_up_with(
			&app,
			&db,
			"microsoft",
			microsoft("m-1", "grace@example.com")
		)
		.await
		.is_empty()
	);
	let mut owned = microsoft("m-2", "hopper@example.com");
	owned["xms_edov"] = true.into();
	assert_eq!(
		signs_up_with(&app, &db, "microsoft", owned).await,
		["hopper@example.com"]
	);

	// Only Google and Apple host the addresses they vouch for.
	let build = |provider: Provider| {
		Auth::builder(&db, Keys::single("test", [3; 32]))
			.app_name("Notes")
			.origin(ORIGIN)
			.mailer(Mailbox::new())
			.provider(provider)
			.build()
	};

	match build(Provider::github("github-client", SECRET).email_trust(EmailTrust::Authoritative)) {
		Err(AuthError::Config(message)) => {
			assert!(message.contains("github"), "{message}");
		}
		Err(error) => panic!("{error}"),
		Ok(_) => panic!("GitHub hosts no addresses"),
	}

	assert!(
		build(Provider::google("google-client", SECRET).email_trust(EmailTrust::Never)).is_ok()
	);
}
