//! Tokens for a named server (RFC 8707), end to end on SQLite and
//! Postgres: an app names the server it wants a token for, such as an MCP
//! server, and only that server takes the token. Also how an MCP client
//! finds the provider: the server's protected resource metadata (RFC 9728)
//! and the authorization server metadata (RFC 8414). Without Postgres
//! binaries the Postgres half is skipped, unless `LEPTOSKIT_REQUIRE_POSTGRES`
//! is set.

#![cfg(all(feature = "axum", feature = "postgres", feature = "sqlite"))]

mod support;

use axum::http::StatusCode;
use axum::http::header;
use axum::response::Response;
use leptoskit_auth::Auth;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_db::Db;
use leptoskit_idp::ClientAuth;
use leptoskit_idp::ConsentRedirect;
use leptoskit_idp::DeviceAuthorization;
use leptoskit_idp::GrantType;
use leptoskit_idp::Idp;
use leptoskit_idp::NewClientSpec;
use leptoskit_idp::PushedAuthorization;
use leptoskit_idp::TokenResponse;
use postgres::PostgresCluster;
use serde_json::Value;
use serde_json::json;
use support::*;

/// The MCP server the app serves beside its API.
const MCP: &str = "https://notes.example/mcp";

/// Another server of the app's, on an origin of its own.
const FILES: &str = "https://files.notes.example";

const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// Notes, issuing tokens for its MCP server and its file server too.
async fn notes(db: Db) -> App {
	app_with(db, |idp| idp.resource("/mcp").resource(FILES)).await
}

impl App {
	/// Where `/oauth/authorize` sends the browser back to the partner, once
	/// `cookie`'s person said yes, for a request with `extra` parameters.
	async fn answer(
		&self,
		client_id: &str,
		scope: &str,
		cookie: &str,
		extra: &[(&str, &str)],
	) -> String {
		let url = Self::authorize_url(client_id, scope, extra);
		let to = location(&self.get(&url, Some(cookie)).await);

		if !to.starts_with("/consent?") {
			return to;
		}

		let request = param(&to, "request").unwrap();
		let decided = self
			.post_json(
				"/oauth/consent",
				json!({ "request": request, "approve": true }),
				Some(cookie),
			)
			.await;
		body::<ConsentRedirect>(decided).await.redirect_to
	}

	/// Trades `code` at the token endpoint with `extra` parameters.
	async fn trade(
		&self,
		client_id: &str,
		secret: &str,
		code: &str,
		extra: &[(&str, &str)],
	) -> Response {
		let mut pairs = vec![
			("grant_type", "authorization_code"),
			("code", code),
			("redirect_uri", CALLBACK),
			("code_verifier", VERIFIER),
		];
		pairs.extend_from_slice(extra);
		self.post_form("/oauth/token", &pairs, Some(&basic(client_id, secret)))
			.await
	}

	/// Trades `refresh_token` with `extra` parameters.
	async fn refresh_with(
		&self,
		client_id: &str,
		secret: &str,
		refresh_token: &str,
		extra: &[(&str, &str)],
	) -> Response {
		let mut pairs = vec![
			("grant_type", "refresh_token"),
			("refresh_token", refresh_token),
		];
		pairs.extend_from_slice(extra);
		self.post_form("/oauth/token", &pairs, Some(&basic(client_id, secret)))
			.await
	}
}

/// The partner, confidential, reading notes for people.
async fn partner(app: &App) -> (String, String) {
	let (client_id, secret) = app
		.register(ClientAuth::SecretBasic, &["openid", "notes:read"])
		.await;
	(client_id, secret.unwrap())
}

#[tokio::test]
async fn mcp_clients_discover_the_provider_by_its_oauth_metadata() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = notes(db).await;
		let response = app
			.get("/.well-known/oauth-authorization-server", None)
			.await;
		assert_eq!(response.status(), StatusCode::OK);
		assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
		let metadata: Value = body(response).await;
		let openid: Value = body(app.get("/.well-known/openid-configuration", None).await).await;

		// One document, at both addresses, whose issuer is exactly the
		// origin the client discovered it from.
		assert_eq!(metadata, openid);
		assert_eq!(metadata["issuer"], ORIGIN);
		assert_eq!(
			metadata["code_challenge_methods_supported"],
			json!(["S256"])
		);
		assert_eq!(
			metadata["authorization_response_iss_parameter_supported"],
			true
		);
		// It lists the servers its tokens are for (RFC 9728 §4).
		assert_eq!(metadata["protected_resources"], json!([ORIGIN, MCP, FILES]));
	}
}

#[tokio::test]
async fn a_token_for_the_mcp_server_works_there_and_nowhere_else() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = notes(db).await;
		let (client_id, secret) = partner(&app).await;
		let cookie = app.sign_in("ada@example.com").await;

		// The client names the MCP server, in any spelling of it.
		let to = app
			.answer(
				&client_id,
				"openid notes:read",
				&cookie,
				&[("resource", "HTTPS://Notes.Example:443/mcp/")],
			)
			.await;
		let code = param(&to, "code").unwrap();
		let tokens: TokenResponse = body(
			app.trade(&client_id, &secret, &code, &[("resource", MCP)])
				.await,
		)
		.await;
		let access = tokens.access_token;
		assert_eq!(claims(&access)["aud"], MCP);

		// The MCP server takes it; the app's own API and the file server
		// don't.
		let mcp = app.idp.verify_access_token_for(&access, MCP).await.unwrap();
		assert_eq!(mcp.map(|token| token.audience).as_deref(), Some(MCP));
		assert!(
			app.idp
				.verify_access_token(&access)
				.await
				.unwrap()
				.is_none()
		);
		assert!(
			app.idp
				.verify_access_token_for(&access, FILES)
				.await
				.unwrap()
				.is_none()
		);
		assert_eq!(
			app.with_bearer("POST", "/api/list_notes", &access)
				.await
				.status(),
			StatusCode::UNAUTHORIZED
		);

		// The provider's own endpoints read it, and say whom it's for.
		let seen = app.introspect(&client_id, &secret, &access).await;
		assert!(seen.active);
		assert_eq!(seen.aud.as_deref(), Some(MCP));
		assert_eq!(
			app.with_bearer("GET", "/oauth/userinfo", &access)
				.await
				.status(),
			StatusCode::OK
		);

		// Refreshed, it stays the MCP server's, and can't become another's.
		let refresh = tokens.refresh_token.unwrap();
		let elsewhere = app
			.refresh_with(&client_id, &secret, &refresh, &[("resource", FILES)])
			.await;
		assert_eq!(
			App::error(elsewhere, StatusCode::BAD_REQUEST).await,
			"invalid_target"
		);
		let refreshed: TokenResponse = body(
			app.refresh_with(&client_id, &secret, &refresh, &[("resource", MCP)])
				.await,
		)
		.await;
		assert_eq!(claims(&refreshed.access_token)["aud"], MCP);
		let refreshed: TokenResponse = body(
			app.refresh_with(&client_id, &secret, &refreshed.refresh_token.unwrap(), &[])
				.await,
		)
		.await;
		assert_eq!(claims(&refreshed.access_token)["aud"], MCP);

		// A code asked for one server can't be traded for another's tokens,
		// and refusing it doesn't use it up.
		let to = app
			.answer(&client_id, "openid", &cookie, &[("resource", MCP)])
			.await;
		let code = param(&to, "code").unwrap();
		let swapped = app
			.trade(&client_id, &secret, &code, &[("resource", FILES)])
			.await;
		assert_eq!(
			App::error(swapped, StatusCode::BAD_REQUEST).await,
			"invalid_target"
		);
		let traded: TokenResponse = body(app.trade(&client_id, &secret, &code, &[]).await).await;
		assert_eq!(claims(&traded.access_token)["aud"], MCP);

		// Without a resource, or naming the API itself, tokens are the API's,
		// as before.
		for extra in [&[][..], &[("resource", ORIGIN)][..]] {
			let to = app
				.answer(&client_id, "openid notes:read", &cookie, extra)
				.await;
			let code = param(&to, "code").unwrap();
			let tokens: TokenResponse =
				body(app.trade(&client_id, &secret, &code, extra).await).await;
			assert_eq!(claims(&tokens.access_token)["aud"], ORIGIN);
			assert_eq!(
				app.with_bearer("POST", "/api/list_notes", &tokens.access_token)
					.await
					.status(),
				StatusCode::OK
			);
			assert!(
				app.idp
					.verify_access_token_for(&tokens.access_token, MCP)
					.await
					.unwrap()
					.is_none()
			);
		}
	}
}

#[tokio::test]
async fn a_server_the_provider_doesnt_know_is_refused() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = notes(db).await;
		let (client_id, secret) = partner(&app).await;
		let cookie = app.sign_in("ada@example.com").await;

		// Back at the app, as the protocol's own error.
		for resource in [
			"https://evil.example/mcp",
			"https://notes.example/mcp#fragment",
			"https://notes.example/mcp?tenant=a",
			"/mcp",
		] {
			let to = app
				.answer(&client_id, "openid", &cookie, &[("resource", resource)])
				.await;
			assert!(to.starts_with(CALLBACK), "{to}");
			assert_eq!(
				param(&to, "error").as_deref(),
				Some("invalid_target"),
				"{resource}"
			);
			assert_eq!(param(&to, "state").as_deref(), Some("af0ifjsldkj"));
		}

		// Pushed, it's refused before the browser goes anywhere.
		let challenge = challenge(VERIFIER);
		let pushed = app
			.post_form(
				"/oauth/par",
				&[
					("response_type", "code"),
					("redirect_uri", CALLBACK),
					("scope", "openid"),
					("code_challenge", challenge.as_str()),
					("code_challenge_method", "S256"),
					("resource", "https://evil.example"),
				],
				Some(&basic(&client_id, &secret)),
			)
			.await;
		assert_eq!(
			App::error(pushed, StatusCode::BAD_REQUEST).await,
			"invalid_target"
		);

		// A pushed request for a server it knows carries it to the token.
		let pushed = app
			.post_form(
				"/oauth/par",
				&[
					("response_type", "code"),
					("redirect_uri", CALLBACK),
					("scope", "openid"),
					("state", "af0ifjsldkj"),
					("code_challenge", challenge.as_str()),
					("code_challenge_method", "S256"),
					("resource", FILES),
				],
				Some(&basic(&client_id, &secret)),
			)
			.await;
		assert_eq!(pushed.status(), StatusCode::CREATED);
		let pushed: PushedAuthorization = body(pushed).await;
		let query = url::form_urlencoded::Serializer::new(String::new())
			.extend_pairs([
				("client_id", client_id.as_str()),
				("request_uri", pushed.request_uri.as_str()),
			])
			.finish();
		let to = location(
			&app.get(&format!("/oauth/authorize?{query}"), Some(&cookie))
				.await,
		);
		let to = if to.starts_with("/consent?") {
			let request = param(&to, "request").unwrap();
			let decided = app
				.post_json(
					"/oauth/consent",
					json!({ "request": request, "approve": true }),
					Some(&cookie),
				)
				.await;

			body::<ConsentRedirect>(decided).await.redirect_to
		} else {
			to
		};

		let code = param(&to, "code").unwrap();
		let tokens: TokenResponse = body(app.trade(&client_id, &secret, &code, &[]).await).await;
		assert_eq!(claims(&tokens.access_token)["aud"], FILES);
	}
}

#[tokio::test]
async fn devices_and_apps_acting_as_themselves_name_a_server_too() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let app = notes(db).await;

		// An app acting as itself gets a token for the server it names.
		let (worker, secret) = app
			.register_spec(NewClientSpec {
				name: "Nightly export".into(),
				redirect_uris: Vec::new(),
				grant_types: vec![GrantType::ClientCredentials],
				..spec(ClientAuth::SecretBasic, &["notes:read"])
			})
			.await;
		let secret = secret.unwrap();
		let machine = async |resource: &str| {
			app.post_form(
				"/oauth/token",
				&[("grant_type", "client_credentials"), ("resource", resource)],
				Some(&basic(&worker, &secret)),
			)
			.await
		};
		let tokens: TokenResponse = body(machine(FILES).await).await;
		assert_eq!(claims(&tokens.access_token)["aud"], FILES);
		assert_eq!(
			App::error(
				machine("https://evil.example").await,
				StatusCode::BAD_REQUEST
			)
			.await,
			"invalid_target"
		);

		// A CLI asks for the MCP server when it starts, and gets its tokens.
		let (cli, _) = app
			.register_spec(NewClientSpec {
				name: "Notes CLI".into(),
				redirect_uris: Vec::new(),
				grant_types: vec![GrantType::DeviceCode],
				..spec(ClientAuth::None, &["openid", "notes:read"])
			})
			.await;
		let start = async |resource: &str| {
			app.post_form(
				"/oauth/device_authorization",
				&[
					("client_id", cli.as_str()),
					("scope", "openid notes:read"),
					("resource", resource),
				],
				None,
			)
			.await
		};
		assert_eq!(
			App::error(start("https://evil.example").await, StatusCode::BAD_REQUEST).await,
			"invalid_target"
		);
		let device: DeviceAuthorization = body(start(MCP).await).await;
		let cookie = app.sign_in("ada@example.com").await;
		let approved = app
			.post_json(
				"/oauth/device",
				json!({ "user_code": device.user_code, "approve": true }),
				Some(&cookie),
			)
			.await;
		assert_eq!(approved.status(), StatusCode::NO_CONTENT);
		let poll = async |resource: Option<&str>| {
			let mut pairs = vec![
				("grant_type", DEVICE_GRANT),
				("device_code", device.device_code.as_str()),
				("client_id", cli.as_str()),
			];
			pairs.extend(resource.map(|resource| ("resource", resource)));
			app.post_form("/oauth/token", &pairs, None).await
		};

		assert_eq!(
			App::error(poll(Some(FILES)).await, StatusCode::BAD_REQUEST).await,
			"invalid_target"
		);
		let tokens: TokenResponse = body(poll(None).await).await;
		assert_eq!(claims(&tokens.access_token)["aud"], MCP);
	}
}

#[tokio::test]
async fn resources_are_paths_here_or_https_urls() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let auth = Auth::builder(&db, Keys::single("test", [5; 32]))
		.origin(ORIGIN)
		.mailer(Mailbox::new())
		.build()
		.unwrap();

	for refused in [
		"mcp",
		"http://notes.example/mcp",
		"https://notes.example/mcp#top",
		"https://notes.example/mcp?tenant=a",
		"ftp://notes.example/mcp",
	] {
		let error = Idp::builder(&db, &auth)
			.resource(refused)
			.build()
			.unwrap_err()
			.to_string();
		assert!(error.contains(&format!("`{refused}`")), "{error}");
	}

	// Each is kept once, canonical, and the audience isn't one of them.
	let idp = Idp::builder(&db, &auth)
		.resource("/mcp")
		.resource("https://notes.example/mcp/")
		.resource("https://notes.example/")
		.resource("http://localhost:3000/mcp")
		.build()
		.unwrap();
	assert_eq!(idp.resources(), [MCP, "http://localhost:3000/mcp"]);
}

/// What a refusal's `WWW-Authenticate` says.
fn challenge_of(response: &Response) -> String {
	response.headers()[header::WWW_AUTHENTICATE]
		.to_str()
		.unwrap()
		.to_owned()
}

#[tokio::test]
async fn the_mcp_server_is_guarded_and_tells_clients_where_to_sign_in() {
	let cluster = PostgresCluster::start();
	let mcp_metadata = format!("{ORIGIN}/.well-known/oauth-protected-resource/mcp");

	for db in databases(cluster.as_ref()).await {
		let app = notes(db).await;

		// Without a token, the MCP server says where its metadata is, and a
		// page on another site may read that.
		let refused = app.post_json("/mcp", json!({}), None).await;
		assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
		assert_eq!(
			challenge_of(&refused),
			format!("Bearer resource_metadata=\"{mcp_metadata}\"")
		);
		assert_eq!(refused.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
		assert_eq!(
			refused.headers()[header::ACCESS_CONTROL_EXPOSE_HEADERS],
			"WWW-Authenticate"
		);

		// The metadata names the provider, which the client then discovers
		// at its RFC 8414 address.
		let response = app
			.get("/.well-known/oauth-protected-resource/mcp", None)
			.await;
		assert_eq!(response.status(), StatusCode::OK);
		assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
		let metadata: Value = body(response).await;
		assert_eq!(
			metadata,
			json!({
				"resource": MCP,
				"authorization_servers": [ORIGIN],
				"bearer_methods_supported": ["header"],
				"resource_name": "Notes",
				"scopes_supported": ["notes:read", "notes:write"],
			})
		);
		assert_eq!(
			metadata,
			app.idp
				.protected_resource_metadata("https://notes.example/mcp/")
				.unwrap()
		);

		// The API has its own at the root; the file server, on another
		// origin, serves its own, which the provider can write for it.
		let api: Value = body(app.get("/.well-known/oauth-protected-resource", None).await).await;
		assert_eq!(api["resource"], ORIGIN);
		for path in [
			"/.well-known/oauth-protected-resource/files",
			"/.well-known/oauth-protected-resource/elsewhere",
			"/.well-known/oauth-protected-resource/mcp/tools",
		] {
			assert_eq!(
				app.get(path, None).await.status(),
				StatusCode::NOT_FOUND,
				"{path}"
			);
		}
		assert_eq!(
			app.idp.protected_resource_metadata(FILES).unwrap()["resource"],
			FILES
		);
		assert!(
			app.idp
				.protected_resource_metadata("https://evil.example")
				.is_none()
		);

		// Ada signs in through the client, which names the MCP server.
		let (client_id, secret) = partner(&app).await;
		let cookie = app.sign_in("ada@example.com").await;
		let to = app
			.answer(
				&client_id,
				"openid notes:read",
				&cookie,
				&[("resource", MCP)],
			)
			.await;
		let code = param(&to, "code").unwrap();
		let mcp: TokenResponse = body(app.trade(&client_id, &secret, &code, &[]).await).await;

		// Its token reaches the MCP server as Ada, and every path under it.
		let called = app.with_bearer("POST", "/mcp", &mcp.access_token).await;
		assert_eq!(called.status(), StatusCode::OK);
		assert!(text(called).await.ends_with("sees 1"));
		let audience = app
			.with_bearer("GET", "/mcp/token", &mcp.access_token)
			.await;
		assert_eq!(text(audience).await, MCP);

		// A token for the API isn't one for the MCP server, nor is Ada's own
		// session; and the MCP server's token isn't one for the API.
		let to = app
			.answer(&client_id, "openid notes:read", &cookie, &[])
			.await;
		let code = param(&to, "code").unwrap();
		let api: TokenResponse = body(app.trade(&client_id, &secret, &code, &[]).await).await;
		let wrong = app.with_bearer("POST", "/mcp", &api.access_token).await;
		assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
		assert_eq!(
			challenge_of(&wrong),
			format!("Bearer error=\"invalid_token\", resource_metadata=\"{mcp_metadata}\"")
		);
		let session = app.post_json("/mcp", json!({}), Some(&cookie)).await;
		assert_eq!(session.status(), StatusCode::UNAUTHORIZED);

		let wrong = app
			.with_bearer("POST", "/api/list_notes", &mcp.access_token)
			.await;
		assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
		assert_eq!(
			challenge_of(&wrong),
			format!("Bearer error=\"invalid_token\", resource_metadata=\"{API_METADATA}\"")
		);

		// Only the path and what's under it are the MCP server's.
		let beside = app.post_json("/mcpx", json!({}), None).await;
		assert_eq!(beside.status(), StatusCode::NOT_FOUND);
	}
}

#[tokio::test]
async fn a_resource_on_this_site_needs_a_path() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let auth = Auth::builder(&db, Keys::single("test", [5; 32]))
		.origin(ORIGIN)
		.mailer(Mailbox::new())
		.build()
		.unwrap();
	let error = Idp::builder(&db, &auth)
		.audience("https://api.notes.example")
		.resource("/")
		.build()
		.unwrap_err()
		.to_string();
	assert!(error.contains("whole site"), "{error}");
}
