//! The `operate` scope: only the site's own first-party apps may ask for
//! it, and an access token with it reaches the `/auth/operator` routes for
//! the operator it was issued to, as the admin's Users area calls them.

#![cfg(all(feature = "axum", feature = "postgres", feature = "sqlite"))]
// `#[server]` functions are async by contract, awaited or not.
#![allow(clippy::unused_async)]

mod support;

use axum::Router;
use axum::http::StatusCode;
use leptoskit_auth::Account;
use leptoskit_auth::Auth;
use leptoskit_auth::EmailAddress;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::Roles;
use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_idp::ClientAuth;
use leptoskit_idp::GrantType;
use leptoskit_idp::Idp;
use leptoskit_idp::NewClientSpec;
use leptoskit_idp::TokenResponse;
use support::*;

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

/// The notes app, whose `Roles` hook makes operators.
async fn app_with_operators(db: Db) -> App {
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let mailbox = Mailbox::new();
	let auth = Auth::builder(&db, Keys::single("test", [5; 32]))
		.app_name("Notes")
		.origin(ORIGIN)
		.mailer(mailbox.clone())
		.on_sign_up::<User>()
		.roles::<Staff>()
		.build()
		.unwrap();
	let idp = Idp::builder(&db, &auth)
		.sign_in_page("/sign-in")
		.consent_page("/consent")
		.build()
		.unwrap();
	let router = Router::new()
		.merge(auth.router())
		.merge(idp.router())
		.layer(auth.layer())
		.layer(idp.layer());

	App {
		router,
		mailbox,
		idp,
		db,
	}
}

async fn access_token(app: &App, client_id: &str, scope: &str, cookie: &str) -> String {
	let code = app.code(client_id, scope, cookie).await;
	let tokens: TokenResponse = body(app.exchange(client_id, None, &code, VERIFIER).await).await;
	tokens.access_token
}

#[tokio::test]
async fn the_admins_token_reaches_the_operator_routes_with_operate() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	let app = app_with_operators(db).await;
	let ada_cookie = app.sign_in("ada@example.com").await;
	let cookie = app.sign_in("support@notes.example").await;

	// The admin, registered as the site's own app.
	let (admin, _) = app
		.register_spec(NewClientSpec {
			first_party: true,
			..spec(ClientAuth::None, &["openid", "operate"])
		})
		.await;
	let token = access_token(&app, &admin, "openid operate", &cookie).await;

	let listed = app
		.with_bearer("GET", "/auth/operator/accounts?q=ada", &token)
		.await;
	assert_eq!(listed.status(), StatusCode::OK);
	let found: Vec<leptoskit_auth::AccountSummary> = body(listed).await;
	assert_eq!(found.len(), 1);
	let unlock = format!("/auth/operator/accounts/{}/unlock", found[0].id);
	assert_eq!(
		app.with_bearer("POST", &unlock, &token).await.status(),
		StatusCode::NO_CONTENT,
		"a sign-in this recent may change accounts"
	);

	// Without the scope, the routes refuse the token.
	let plain = access_token(&app, &admin, "openid", &cookie).await;
	let refused = app
		.with_bearer("GET", "/auth/operator/accounts", &plain)
		.await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	let challenge = refused.headers()["www-authenticate"].to_str().unwrap();
	assert!(challenge.contains("insufficient_scope"), "{challenge}");
	assert!(challenge.contains("scope=\"operate\""), "{challenge}");

	// With it, someone who isn't an operator is still refused.
	let ada = access_token(&app, &admin, "openid operate", &ada_cookie).await;
	assert_eq!(
		app.with_bearer("GET", "/auth/operator/accounts", &ada)
			.await
			.status(),
		StatusCode::FORBIDDEN
	);

	// Another site's app may not ask for it.
	let (partner, _) = app
		.register_spec(spec(ClientAuth::None, &["openid", "operate"]))
		.await;
	let response = app
		.get(
			&App::authorize_url(&partner, "openid operate", &[]),
			Some(&cookie),
		)
		.await;
	let to = location(&response);
	assert!(to.starts_with(CALLBACK), "{to}");
	assert_eq!(param(&to, "error").as_deref(), Some("invalid_scope"));
}

#[tokio::test]
async fn operate_is_offered_only_when_someone_can_be_an_operator() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	let with = app_with_operators(db).await;
	let discovery: serde_json::Value =
		body(with.get("/.well-known/openid-configuration", None).await).await;
	let offered = |document: &serde_json::Value| {
		document["scopes_supported"]
			.as_array()
			.unwrap()
			.iter()
			.any(|scope| scope == "operate")
	};
	assert!(offered(&discovery));

	let db = Db::connect("sqlite::memory:").await.unwrap();
	let without = app(db).await;
	let discovery: serde_json::Value =
		body(without.get("/.well-known/openid-configuration", None).await).await;
	assert!(!offered(&discovery));
}

#[tokio::test]
async fn a_server_cant_operate_as_itself() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	let app = app_with_operators(db).await;
	let (worker, secret) = app
		.register_spec(NewClientSpec {
			first_party: true,
			redirect_uris: Vec::new(),
			grant_types: vec![GrantType::ClientCredentials],
			..spec(ClientAuth::SecretBasic, &["operate"])
		})
		.await;
	let refused = app
		.post_form(
			"/oauth/token",
			&[("grant_type", "client_credentials"), ("scope", "operate")],
			Some(&basic(&worker, &secret.unwrap())),
		)
		.await;
	assert_eq!(
		App::error(refused, StatusCode::BAD_REQUEST).await,
		"invalid_scope",
		"operating is something a person does"
	);
}
