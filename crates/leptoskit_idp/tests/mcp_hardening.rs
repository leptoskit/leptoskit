//! End-to-end tests for MCP-ready OAuth 2.1 hardening in `leptoskit_idp`:
//! scope narrowing on consent, Gemini confidential non-rotating refresh tokens,
//! SEP-837 `application_type`, desktop redirect URI allowlists, pre-auth 64 KiB
//! body caps, per-IP OAuth rate limits with `trusted_proxy_hops`, unused DCR
//! client pruning, `[mcp]` config resource auto-registration, RFC 9728
//! `WWW-Authenticate` challenge formatting, and isolated `Delegation::grant_id`.

#![cfg(all(feature = "axum", feature = "sqlite"))]

mod support;

use std::path::Path;
use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use leptoskit_auth::Auth;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_config::LeptoskitConfig;
use leptoskit_idp::ClientAuth;
use leptoskit_idp::ClientRegistration;
use leptoskit_idp::ConsentRedirect;
use leptoskit_idp::Idp;
use leptoskit_idp::Registration;
use leptoskit_idp::TokenResponse;
use serde_json::json;
use support::*;

const GOOGLE_REDIRECT: &str = "https://oauth-redirect.googleusercontent.com/r/notes-project";

#[tokio::test]
async fn mcp_config_auto_registers_resource_and_formats_challenges() {
	let db = leptoskit_db::testing::sqlite().await;
	let auth = Auth::builder(&db, Keys::single("test", [1; 32]))
		.origin(ORIGIN)
		.mailer(Mailbox::new())
		.build()
		.unwrap();
	let config = LeptoskitConfig::from_toml(
		r#"
[auth.idp]
dynamic_registration = true
redirect_schemes = ["zed"]
trusted_proxy_hops = 2

[mcp]
path = "/mcp"
auth = "idp_and_pat"
"#,
		Path::new("notes"),
	)
	.unwrap();

	let idp = Idp::from_config(&db, &auth, &config)
		.unwrap()
		.scopes::<Scope>()
		.build()
		.unwrap();

	assert_eq!(idp.resources(), ["https://notes.example/mcp"]);
	assert_eq!(
		idp.www_authenticate_challenge("/mcp", Some("insufficient_scope"), Some("notes:write")),
		"Bearer error=\"insufficient_scope\", scope=\"notes:write\", \
		 resource_metadata=\"https://notes.example/.well-known/oauth-protected-resource/mcp\""
	);
	assert_eq!(
		idp.www_authenticate_challenge("/mcp", None, None),
		"Bearer resource_metadata=\"https://notes.example/.well-known/oauth-protected-resource/mcp\""
	);
}

#[tokio::test]
async fn consent_can_narrow_scopes_and_rejects_escalation() {
	let db = leptoskit_db::Db::connect("sqlite::memory:").await.unwrap();
	let app = app_with(db, |idp| idp.resource("/mcp")).await;
	let (client_id, secret) = app
		.register(ClientAuth::SecretBasic, &["notes:read", "notes:write"])
		.await;
	let secret = secret.unwrap();
	let cookie = app.sign_in("ada@example.com").await;

	// Client asks for read + write; user narrows to read-only.
	let url = App::authorize_url(
		&client_id,
		"notes:read notes:write",
		&[("resource", "https://notes.example/mcp")],
	);
	let to = location(&app.get(&url, Some(&cookie)).await);
	let handle = param(&to, "request").unwrap();

	// Empty subset is refused.
	let empty = app
		.post_json(
			"/oauth/consent",
			json!({ "request": handle, "approve": true, "scopes": [] }),
			Some(&cookie),
		)
		.await;
	assert_eq!(
		App::error(empty, StatusCode::BAD_REQUEST).await,
		"invalid_scope"
	);

	// Escalation outside requested scopes is refused.
	let escalated = app
		.post_json(
			"/oauth/consent",
			json!({ "request": handle, "approve": true, "scopes": ["notes:read", "openid"] }),
			Some(&cookie),
		)
		.await;
	assert_eq!(
		App::error(escalated, StatusCode::BAD_REQUEST).await,
		"invalid_scope"
	);

	// Narrowing to a valid subset succeeds and the issued token only carries that subset.
	let narrowed = app
		.post_json(
			"/oauth/consent",
			json!({ "request": handle, "approve": true, "scopes": ["notes:read"] }),
			Some(&cookie),
		)
		.await;
	assert_eq!(narrowed.status(), StatusCode::OK);
	let redirect = body::<ConsentRedirect>(narrowed).await.redirect_to;
	let code = param(&redirect, "code").unwrap();

	let tokens: TokenResponse = body(
		app.post_form(
			"/oauth/token",
			&[
				("grant_type", "authorization_code"),
				("code", &code),
				("redirect_uri", CALLBACK),
				("code_verifier", VERIFIER),
				("resource", "https://notes.example/mcp"),
			],
			Some(&basic(&client_id, &secret)),
		)
		.await,
	)
	.await;
	assert_eq!(tokens.scope, "notes:read");
	assert_eq!(claims(&tokens.access_token)["scope"], "notes:read");
}

async fn authorize_google_client(app: &App, cookie: &str, client_id: &str) -> String {
	let auth_url = format!(
		"/oauth/authorize?response_type=code&client_id={client_id}&redirect_uri={}&scope=notes:read&\
		 code_challenge={}&code_challenge_method=S256",
		url::form_urlencoded::byte_serialize(GOOGLE_REDIRECT.as_bytes()).collect::<String>(),
		challenge(VERIFIER),
	);
	let consent_to = location(&app.get(&auth_url, Some(cookie)).await);
	let handle = param(&consent_to, "request").unwrap();
	let decided = app
		.post_json(
			"/oauth/consent",
			json!({ "request": handle, "approve": true }),
			Some(cookie),
		)
		.await;
	param(&body::<ConsentRedirect>(decided).await.redirect_to, "code").unwrap()
}

async fn register_dcr(app: &App, ip: &str, payload: serde_json::Value) -> axum::response::Response {
	app.send(
		Request::post("/oauth/register")
			.header(header::CONTENT_TYPE, "application/json")
			.header("x-forwarded-for", ip)
			.body(Body::from(payload.to_string()))
			.unwrap(),
	)
	.await
}

#[tokio::test]
async fn gemini_confidential_client_keeps_refresh_token() {
	let db = leptoskit_db::Db::connect("sqlite::memory:").await.unwrap();
	let app = app_with(db, |idp| {
		idp.dynamic_registration(Registration::default())
			.resource("/mcp")
	})
	.await;
	let cookie = app.sign_in("ada@example.com").await;

	let reg_resp = register_dcr(
		&app,
		"198.51.100.1",
		json!({
			"client_name": "Gemini",
			"application_type": "web",
			"token_endpoint_auth_method": "client_secret_post",
			"redirect_uris": [GOOGLE_REDIRECT],
			"scope": "notes:read"
		}),
	)
	.await;
	assert_eq!(reg_resp.status(), StatusCode::CREATED);
	let gemini: ClientRegistration = body(reg_resp).await;
	let gemini_secret = gemini.client_secret.clone().unwrap();
	let code = authorize_google_client(&app, &cookie, &gemini.client_id).await;

	let first: TokenResponse = body(
		app.post_form(
			"/oauth/token",
			&[
				("grant_type", "authorization_code"),
				("code", &code),
				("redirect_uri", GOOGLE_REDIRECT),
				("code_verifier", VERIFIER),
				("client_id", &gemini.client_id),
				("client_secret", &gemini_secret),
			],
			None,
		)
		.await,
	)
	.await;
	let refresh = first.refresh_token.unwrap();

	// Refreshing twice with the same refresh token succeeds and omits refresh_token.
	for _ in 0..2 {
		let refreshed: TokenResponse = body(
			app.post_form(
				"/oauth/token",
				&[
					("grant_type", "refresh_token"),
					("refresh_token", &refresh),
					("client_id", &gemini.client_id),
					("client_secret", &gemini_secret),
				],
				None,
			)
			.await,
		)
		.await;
		assert!(refreshed.refresh_token.is_none());
		assert_eq!(refreshed.scope, "notes:read");
	}
}

#[tokio::test]
async fn public_google_redirect_client_still_rotates_and_revokes_on_reuse() {
	let db = leptoskit_db::Db::connect("sqlite::memory:").await.unwrap();
	let app = app_with(db, |idp| {
		idp.dynamic_registration(Registration::default())
			.resource("/mcp")
	})
	.await;
	let cookie = app.sign_in("ada@example.com").await;

	let pub_resp = register_dcr(
		&app,
		"198.51.100.2",
		json!({
			"client_name": "Public Fake Gemini",
			"application_type": "native",
			"token_endpoint_auth_method": "none",
			"redirect_uris": [GOOGLE_REDIRECT],
			"scope": "notes:read"
		}),
	)
	.await;
	assert_eq!(pub_resp.status(), StatusCode::CREATED);
	let public: ClientRegistration = body(pub_resp).await;
	assert!(public.client_secret.is_none());
	let code = authorize_google_client(&app, &cookie, &public.client_id).await;

	let pub_first: TokenResponse = body(
		app.post_form(
			"/oauth/token",
			&[
				("grant_type", "authorization_code"),
				("code", &code),
				("redirect_uri", GOOGLE_REDIRECT),
				("code_verifier", VERIFIER),
				("client_id", &public.client_id),
			],
			None,
		)
		.await,
	)
	.await;
	let old_refresh = pub_first.refresh_token.unwrap();
	let rotated: TokenResponse = body(
		app.post_form(
			"/oauth/token",
			&[
				("grant_type", "refresh_token"),
				("refresh_token", &old_refresh),
				("client_id", &public.client_id),
			],
			None,
		)
		.await,
	)
	.await;
	assert!(rotated.refresh_token.is_some());

	// Reusing the rotated-out token fails with invalid_grant and revokes the family.
	let reused = app
		.post_form(
			"/oauth/token",
			&[
				("grant_type", "refresh_token"),
				("refresh_token", &old_refresh),
				("client_id", &public.client_id),
			],
			None,
		)
		.await;
	assert_eq!(
		App::error(reused, StatusCode::BAD_REQUEST).await,
		"invalid_grant"
	);
}

#[tokio::test]
async fn desktop_redirect_schemes_and_application_type_validation() {
	let db = leptoskit_db::Db::connect("sqlite::memory:").await.unwrap();
	let app = app_with(db, |idp| {
		idp.dynamic_registration(Registration::default())
			.allow_redirect_scheme("zed")
			.trusted_proxy_hops(1)
	})
	.await;

	let good = register_dcr(
		&app,
		"198.51.100.10",
		json!({
			"client_name": "Desktop IDE",
			"application_type": "native",
			"token_endpoint_auth_method": "none",
			"redirect_uris": [
				"cursor://anysphere.cursor-mcp/oauth/callback",
				"vscode://mcp/callback",
				"vscode-insiders://mcp/callback",
				"windsurf://mcp/callback",
				"zed://mcp/callback"
			],
			"scope": "notes:read"
		}),
	)
	.await;
	assert_eq!(good.status(), StatusCode::CREATED);

	for bad_uri in [
		"intent://evil/callback",
		"ms-settings:privacy",
		"myapp:/callback",
		"javascript:alert(1)",
	] {
		let resp = register_dcr(
			&app,
			"198.51.100.11",
			json!({
				"client_name": "Evil",
				"token_endpoint_auth_method": "none",
				"redirect_uris": [bad_uri],
				"scope": "notes:read"
			}),
		)
		.await;
		assert_eq!(
			App::error(resp, StatusCode::BAD_REQUEST).await,
			"invalid_redirect_uri",
			"{bad_uri}"
		);
	}

	let bad_type = register_dcr(
		&app,
		"198.51.100.12",
		json!({
			"client_name": "BadType",
			"application_type": "bot",
			"redirect_uris": [CALLBACK],
			"scope": "notes:read"
		}),
	)
	.await;
	assert_eq!(
		App::error(bad_type, StatusCode::BAD_REQUEST).await,
		"invalid_client_metadata"
	);
}

#[tokio::test]
async fn oauth_body_cap_and_unused_dcr_pruning_work() {
	let db = leptoskit_db::Db::connect("sqlite::memory:").await.unwrap();
	let app = app_with(db, |idp| {
		idp.dynamic_registration(Registration::default())
			.trusted_proxy_hops(1)
	})
	.await;

	let registered: ClientRegistration = body(
		register_dcr(
			&app,
			"198.51.100.20",
			json!({
				"client_name": "Ephemeral Client",
				"token_endpoint_auth_method": "none",
				"redirect_uris": [CALLBACK],
				"scope": "notes:read"
			}),
		)
		.await,
	)
	.await;

	// Oversized OAuth request bodies are rejected pre-auth with 413 Payload Too Large.
	let oversized = "x".repeat(70 * 1024);
	let too_big = app
		.send(
			Request::post("/oauth/token")
				.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
				.body(Body::from(oversized))
				.unwrap(),
		)
		.await;
	assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);

	// Keep the client younger than 24 hours but strictly older than the zero TTL.
	let one_hour_ago = leptoskit_db::now() - chrono::TimeDelta::hours(1);
	leptoskit_db::Update::<leptoskit_idp::Client>::new()
		.filter(|row| row.client_id.eq(registered.client_id.clone()))
		.set(|row| row.created_at, one_hour_ago)
		.run(&app.db.system("test: backdate the unused client"))
		.await
		.unwrap();

	// Unused DCR clients are pruned when older than the TTL, but fresh ones remain.
	assert_eq!(
		app.idp
			.prune_unused_dynamic_clients(Duration::from_hours(24))
			.await
			.unwrap(),
		0
	);
	assert_eq!(
		app.idp
			.prune_unused_dynamic_clients(Duration::ZERO)
			.await
			.unwrap(),
		1
	);
	assert!(
		!app.idp
			.clients()
			.await
			.unwrap()
			.iter()
			.any(|client| client.client_id == registered.client_id)
	);
}

#[tokio::test]
async fn authorize_ip_rate_limit_honors_trusted_proxy_hops() {
	let db = leptoskit_db::Db::connect("sqlite::memory:").await.unwrap();
	let app = app_with(db, |idp| idp.trusted_proxy_hops(1)).await;

	// An attacker spoofing different left-side X-Forwarded-For entries behind
	// 1 trusted proxy still shares the rightmost IP bucket and hits 429 at 31.
	for attempt in 0..30 {
		let resp = app
			.send(
				Request::get("/oauth/authorize?client_id=missing")
					.header(
						"x-forwarded-for",
						format!("203.0.113.{attempt}, 198.51.100.77"),
					)
					.body(Body::empty())
					.unwrap(),
			)
			.await;
		assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "attempt {attempt}");
	}

	let throttled = app
		.send(
			Request::get("/oauth/authorize?client_id=missing")
				.header("x-forwarded-for", "203.0.113.250, 198.51.100.77")
				.body(Body::empty())
				.unwrap(),
		)
		.await;
	assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);

	// A different real client IP behind the same proxy is unaffected.
	let other = app
		.send(
			Request::get("/oauth/authorize?client_id=missing")
				.header("x-forwarded-for", "203.0.113.250, 198.51.100.88")
				.body(Body::empty())
				.unwrap(),
		)
		.await;
	assert_eq!(other.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn mcp_resource_populates_unique_grant_id_per_user() {
	let db = leptoskit_db::Db::connect("sqlite::memory:").await.unwrap();
	let app = app_with(db, |idp| idp.resource("/mcp")).await;
	let (client_id, secret) = app.register(ClientAuth::SecretBasic, &["notes:read"]).await;
	let secret = secret.unwrap();

	let ada = app.sign_in("ada@example.com").await;
	let bob = app.sign_in("bob@example.com").await;

	let token_for = |cookie: String| {
		let app_ref = &app;
		let client_id = client_id.clone();
		let secret = secret.clone();
		async move {
			let url = App::authorize_url(
				&client_id,
				"notes:read",
				&[("resource", "https://notes.example/mcp")],
			);
			let to = location(&app_ref.get(&url, Some(&cookie)).await);
			let handle = param(&to, "request").unwrap();
			let decided = app_ref
				.post_json(
					"/oauth/consent",
					json!({ "request": handle, "approve": true }),
					Some(&cookie),
				)
				.await;
			let code = param(&body::<ConsentRedirect>(decided).await.redirect_to, "code").unwrap();
			let tokens: TokenResponse = body(
				app_ref
					.post_form(
						"/oauth/token",
						&[
							("grant_type", "authorization_code"),
							("code", &code),
							("redirect_uri", CALLBACK),
							("code_verifier", VERIFIER),
							("resource", "https://notes.example/mcp"),
						],
						Some(&basic(&client_id, &secret)),
					)
					.await,
			)
			.await;
			tokens.access_token
		}
	};

	let ada_token = token_for(ada).await;
	let bob_token = token_for(bob).await;

	let ada_verified = app
		.idp
		.verify_access_token_for(&ada_token, "https://notes.example/mcp")
		.await
		.unwrap()
		.unwrap();
	let bob_verified = app
		.idp
		.verify_access_token_for(&bob_token, "https://notes.example/mcp")
		.await
		.unwrap()
		.unwrap();

	assert_ne!(ada_verified.family, bob_verified.family);
	// Calling the protected `/mcp` route runs as each user cleanly.
	let ada_resp = app.with_bearer("POST", "/mcp", &ada_token).await;
	let bob_resp = app.with_bearer("POST", "/mcp", &bob_token).await;
	assert_eq!(ada_resp.status(), StatusCode::OK);
	assert_eq!(bob_resp.status(), StatusCode::OK);
	assert_ne!(text(ada_resp).await, text(bob_resp).await);

	// Directly confirm IdpLayer populates Delegation::grant_id with the token family ID.
	let inspect_router = axum::Router::new()
		.route(
			"/mcp/grant",
			axum::routing::get(
				|axum::Extension(delegation): axum::Extension<leptoskit_auth::Delegation>| async move {
					delegation.grant_id.unwrap_or_default()
				},
			),
		)
		.layer(app.idp.layer());
	let ada_grant = tower::ServiceExt::oneshot(
		inspect_router.clone(),
		Request::get("/mcp/grant")
			.header(header::AUTHORIZATION, format!("Bearer {ada_token}"))
			.body(Body::empty())
			.unwrap(),
	)
	.await
	.unwrap();
	let bob_grant = tower::ServiceExt::oneshot(
		inspect_router,
		Request::get("/mcp/grant")
			.header(header::AUTHORIZATION, format!("Bearer {bob_token}"))
			.body(Body::empty())
			.unwrap(),
	)
	.await
	.unwrap();
	assert_eq!(text(ada_grant).await, ada_verified.family.to_string());
	assert_eq!(text(bob_grant).await, bob_verified.family.to_string());
}
