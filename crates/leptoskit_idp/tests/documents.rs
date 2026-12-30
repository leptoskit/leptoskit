//! Apps that name themselves by the URL of their metadata document (Client
//! ID Metadata Documents), end to end on SQLite and Postgres: an MCP client
//! sends its document's URL as its `client_id`, and signs people in with
//! nobody registering it. The documents come from a stand-in for the web.
//! Without Postgres binaries the Postgres half is skipped, unless
//! `LEPTOSKIT_REQUIRE_POSTGRES` is set.

#![cfg(all(feature = "axum", feature = "postgres", feature = "sqlite"))]

mod support;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::http::StatusCode;
use leptoskit_db::Db;
use leptoskit_idp::AppInfo;
use leptoskit_idp::ClientDocuments;
use leptoskit_idp::ConsentRedirect;
use leptoskit_idp::ConsentRequest;
use leptoskit_idp::Fetched;
use leptoskit_idp::TokenResponse;
use postgres::PostgresCluster;
use serde_json::Value;
use serde_json::json;
use support::*;

/// The partner app's client ID: where its document is.
const PARTNER: &str = "https://partner.example/oauth/client.json";

/// The partner's document, as it publishes it.
fn document() -> Value {
	json!({
		"client_id": PARTNER,
		"client_name": "Partner",
		"client_uri": "https://partner.example",
		"redirect_uris": [CALLBACK],
		"grant_types": ["authorization_code", "refresh_token"],
		"response_types": ["code"],
		"token_endpoint_auth_method": "none",
	})
}

/// The web, as the provider sees it: what each URL answers, and how many
/// times it was asked.
#[derive(Clone, Default)]
struct Web {
	pages: Arc<Mutex<HashMap<String, Fetched>>>,
	fetches: Arc<AtomicUsize>,
}

impl Web {
	fn serve(&self, url: &str, page: Fetched) {
		self.pages.lock().unwrap().insert(url.to_owned(), page);
	}

	fn publish(&self, url: &str, document: &Value) {
		self.serve(url, Fetched::ok(document.to_string()));
	}

	fn fetches(&self) -> usize {
		self.fetches.load(Ordering::SeqCst)
	}

	/// Client documents from anywhere, fetched from this web.
	fn documents(&self) -> ClientDocuments {
		self.fetching(ClientDocuments::from_anywhere())
	}

	fn fetching(&self, documents: ClientDocuments) -> ClientDocuments {
		let web = self.clone();
		documents.fetch_with(move |url: String, limit: usize| {
			let web = web.clone();
			async move {
				web.fetches.fetch_add(1, Ordering::SeqCst);
				let mut page = web
					.pages
					.lock()
					.unwrap()
					.get(&url)
					.cloned()
					.ok_or_else(|| "nothing answers there".to_owned())?;
				page.body.truncate(limit + 1);
				Ok(page)
			}
		})
	}
}

/// The partner's `/oauth/authorize` address, sending people back to
/// `redirect_uri` instead of its usual callback.
fn returning_to(redirect_uri: &str) -> String {
	let encode =
		|uri: &str| url::form_urlencoded::byte_serialize(uri.as_bytes()).collect::<String>();
	App::authorize_url(PARTNER, "openid", &[]).replace(&encode(CALLBACK), &encode(redirect_uri))
}

/// Notes, taking apps by their documents from `web`.
async fn notes(db: Db, web: &Web) -> App {
	let documents = web.documents();
	app_with(db, |idp| idp.client_documents(documents)).await
}

impl App {
	/// Opens the consent screen for `client_id` as `cookie`'s person.
	async fn consent_for(&self, client_id: &str, cookie: &str) -> (String, ConsentRequest) {
		let to = location(
			&self
				.get(
					&Self::authorize_url(client_id, "openid notes:read", &[]),
					Some(cookie),
				)
				.await,
		);
		assert!(to.starts_with("/consent?"), "{to}");
		let request = param(&to, "request").unwrap();
		let shown = self
			.get(&format!("/oauth/consent?request={request}"), Some(cookie))
			.await;
		assert_eq!(shown.status(), StatusCode::OK);
		(request, body(shown).await)
	}

	/// Why `/oauth/authorize` refuses `client_id` outright, on its own page.
	async fn refusal(&self, client_id: &str, cookie: &str) -> String {
		let refused = self
			.get(
				&Self::authorize_url(client_id, "openid notes:read", &[]),
				Some(cookie),
			)
			.await;
		assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
		text(refused).await
	}
}

#[tokio::test]
async fn an_app_signs_in_by_the_url_of_its_document() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let web = Web::default();
		web.publish(PARTNER, &document());
		let app = notes(db, &web).await;

		let metadata = app
			.get("/.well-known/oauth-authorization-server", None)
			.await;
		let metadata: Value = body(metadata).await;
		assert_eq!(metadata["client_id_metadata_document_supported"], true);

		// The consent screen names the app as its document does, and the
		// host that vouches for it.
		let cookie = app.sign_in("ada@example.com").await;
		let (request, consent) = app.consent_for(PARTNER, &cookie).await;
		assert_eq!(
			consent.app,
			AppInfo {
				client_id: PARTNER.to_owned(),
				name: "Partner".to_owned(),
				site: Some("partner.example".to_owned()),
			}
		);
		assert_eq!(consent.redirect_host, "partner.example");
		assert!(!consent.returns_to_device);

		let decided = app
			.post_json(
				"/oauth/consent",
				json!({ "request": request, "approve": true }),
				Some(&cookie),
			)
			.await;
		let to = body::<ConsentRedirect>(decided).await.redirect_to;
		let code = param(&to, "code").unwrap();

		// It trades the code as a public app, with PKCE, and its tokens
		// name its URL.
		let tokens = app.exchange(PARTNER, None, &code, VERIFIER).await;
		assert_eq!(tokens.status(), StatusCode::OK);
		let tokens: TokenResponse = body(tokens).await;
		assert_eq!(claims(&tokens.access_token)["client_id"], PARTNER);
		assert_eq!(claims(tokens.id_token.as_deref().unwrap())["aud"], PARTNER);
		let me = app
			.with_bearer("POST", "/api/list_notes", &tokens.access_token)
			.await;
		assert_eq!(me.status(), StatusCode::OK);

		let refreshed = app
			.post_form(
				"/oauth/token",
				&[
					("grant_type", "refresh_token"),
					("refresh_token", tokens.refresh_token.as_deref().unwrap()),
					("client_id", PARTNER),
				],
				None,
			)
			.await;
		assert_eq!(refreshed.status(), StatusCode::OK);

		// The document was read once: the provider kept what it said.
		assert_eq!(web.fetches(), 1);

		// Once consented, the next sign-in needs no consent.
		assert!(app.code(PARTNER, "openid notes:read", &cookie).await.len() > 10);
		assert_eq!(web.fetches(), 1);
	}
}

#[tokio::test]
async fn a_document_is_fetched_again_once_its_stale() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let web = Web::default();
		web.serve(
			PARTNER,
			Fetched {
				max_age: Some(Duration::from_secs(600)),
				..Fetched::ok(document().to_string())
			},
		);
		let app = notes(db, &web).await;
		let cookie = app.sign_in("ada@example.com").await;
		app.code(PARTNER, "openid notes:read", &cookie).await;
		assert_eq!(web.fetches(), 1);

		// The app renames itself and stops asking for notes; nothing changes
		// until what the provider kept is stale.
		let mut renamed = document();
		renamed["client_name"] = json!("Partner Pro");
		renamed["scope"] = json!("openid profile notes:write");
		web.publish(PARTNER, &renamed);
		app.code(PARTNER, "openid notes:read", &cookie).await;
		assert_eq!(web.fetches(), 1);

		let past = leptoskit_db::now() - chrono::Duration::seconds(1);
		app.set_time(
			"clients",
			"document_refresh_at",
			past,
			&format!("client_id = '{PARTNER}'"),
		)
		.await;

		// Then the new name shows, and notes:read is no longer the app's
		// to ask for, nor in what Ada had granted it.
		let to = location(
			&app.get(
				&App::authorize_url(PARTNER, "openid notes:read", &[]),
				Some(&cookie),
			)
			.await,
		);
		assert_eq!(
			param(&to, "error").as_deref(),
			Some("invalid_scope"),
			"{to}"
		);
		assert_eq!(web.fetches(), 2);
		let (_, consent) = app
			.consent_for_scope(PARTNER, "openid notes:write", &cookie)
			.await;
		assert_eq!(consent.app.name, "Partner Pro");
		assert_eq!(web.fetches(), 2);
	}
}

impl App {
	async fn consent_for_scope(
		&self,
		client_id: &str,
		scope: &str,
		cookie: &str,
	) -> (String, ConsentRequest) {
		let to = location(
			&self
				.get(&Self::authorize_url(client_id, scope, &[]), Some(cookie))
				.await,
		);
		assert!(to.starts_with("/consent?"), "{to}");
		let request = param(&to, "request").unwrap();
		let shown = self
			.get(&format!("/oauth/consent?request={request}"), Some(cookie))
			.await;
		(request, body(shown).await)
	}
}

#[tokio::test]
async fn a_document_that_cant_be_trusted_is_refused_without_redirecting() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let web = Web::default();
		let app = notes(db, &web).await;
		let cookie = app.sign_in("ada@example.com").await;
		let with = |changes: Value| {
			let mut document = document();

			for (field, value) in changes.as_object().unwrap() {
				document[field] = value.clone();
			}

			document
		};

		let cases: Vec<(Fetched, &str)> = vec![
			(
				Fetched {
					status: 404,
					..Fetched::ok("not here")
				},
				"answered 404, not 200",
			),
			(Fetched::ok("x".repeat(6 * 1024)), "is larger than 5 KB"),
			(Fetched::ok("<html>"), "isn't client metadata as JSON"),
			(
				Fetched::ok(
					with(json!({ "client_id": "https://partner.example/other.json" })).to_string(),
				),
				"must name its own URL as its client_id",
			),
			(
				Fetched::ok(with(json!({ "client_secret": "hunter2" })).to_string()),
				"can't hold a secret",
			),
			(
				Fetched::ok(
					with(json!({ "token_endpoint_auth_method": "client_secret_basic" }))
						.to_string(),
				),
				"which needs a secret",
			),
			(
				Fetched::ok(
					with(json!({ "grant_types": ["authorization_code", "client_credentials"] }))
						.to_string(),
				),
				"asks to act as itself",
			),
			(
				Fetched::ok(with(json!({ "redirect_uris": [] })).to_string()),
				"isn't usable: give the app at least one redirect URI",
			),
			(
				Fetched::ok(with(json!({ "scope": "calendar:read" })).to_string()),
				"none of which this app offers",
			),
			(
				Fetched::ok(with(json!({ "redirect_uris": ["javascript:alert(1)"] })).to_string()),
				"must be https",
			),
		];

		for (page, why) in cases {
			web.serve(PARTNER, page);
			let refusal = app.refusal(PARTNER, &cookie).await;
			assert!(refusal.contains(why), "{why}: {refusal}");
			assert!(refusal.contains(PARTNER), "{refusal}");
		}

		// A host that doesn't answer, too.
		let silent = "https://silent.example/client.json";
		assert!(
			app.refusal(silent, &cookie)
				.await
				.contains("couldn't be fetched: nothing answers there")
		);

		// A client ID that isn't written the one way is refused before
		// anything is fetched.
		let before = web.fetches();
		for odd in [
			"https://Partner.example/oauth/client.json",
			"https://partner.example:443/oauth/client.json",
			"https://partner.example/oauth/../oauth/client.json",
			"http://partner.example/oauth/client.json",
		] {
			let refusal = app.refusal(odd, &cookie).await;
			assert!(refusal.contains("the client_id"), "{odd}: {refusal}");
		}
		assert_eq!(web.fetches(), before);

		// Nothing was kept from any of it: a good document works at once.
		web.publish(PARTNER, &document());
		app.code(PARTNER, "openid notes:read", &cookie).await;

		// A redirect the document doesn't list is refused, on the page.
		let elsewhere = returning_to("https://evil.example/callback");
		let refused = app.get(&elsewhere, Some(&cookie)).await;
		assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
	}
}

#[tokio::test]
async fn only_the_hosts_it_names_and_only_when_on() {
	let cluster = PostgresCluster::start();

	let web = Web::default();
	web.publish(PARTNER, &document());
	let other = "https://other.example/client.json";
	let mut theirs = document();
	theirs["client_id"] = json!(other);
	web.publish(other, &theirs);

	for db in databases(cluster.as_ref()).await {
		let documents = web.fetching(ClientDocuments::from_hosts(["*.example", "claude.ai"]));
		let app = app_with(db, |idp| idp.client_documents(documents)).await;
		let cookie = app.sign_in("ada@example.com").await;
		app.code(PARTNER, "openid", &cookie).await;
	}

	for db in databases(cluster.as_ref()).await {
		let documents = web.fetching(ClientDocuments::from_hosts(["partner.example"]));
		let app = app_with(db, |idp| idp.client_documents(documents)).await;
		let cookie = app.sign_in("ada@example.com").await;
		app.code(PARTNER, "openid", &cookie).await;
		assert!(
			app.refusal(other, &cookie)
				.await
				.contains("apps from other.example can't sign in here")
		);
	}

	// Without client documents, a URL is just a client ID nobody registered.
	for db in databases(cluster.as_ref()).await {
		let app = app(db).await;
		let cookie = app.sign_in("ada@example.com").await;
		assert!(
			app.refusal(PARTNER, &cookie)
				.await
				.contains("no app is registered with that client_id")
		);
	}
}

#[tokio::test]
async fn an_app_on_the_persons_own_device_is_flagged() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let web = Web::default();
		let local = "http://127.0.0.1/callback";
		let mut desktop = document();
		desktop["redirect_uris"] = json!([local]);
		web.publish(PARTNER, &desktop);
		let app = notes(db, &web).await;
		let cookie = app.sign_in("ada@example.com").await;

		let to = location(
			&app.get(
				&returning_to("http://127.0.0.1:49152/callback"),
				Some(&cookie),
			)
			.await,
		);
		let request = param(&to, "request").unwrap();
		let consent: ConsentRequest = body(
			app.get(&format!("/oauth/consent?request={request}"), Some(&cookie))
				.await,
		)
		.await;
		assert_eq!(consent.redirect_host, "127.0.0.1");
		assert!(consent.returns_to_device);
	}
}

#[tokio::test]
async fn an_app_proves_itself_with_the_keys_its_document_names() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let key = p256::ecdsa::SigningKey::from_slice(&[7; 32]).unwrap();
		let point = key.verifying_key().to_sec1_point(false);
		let coordinate = |range: std::ops::Range<usize>| {
			use base64::Engine;
			base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&point.as_bytes()[range])
		};
		let keys = "https://partner.example/oauth/jwks.json";
		let web = Web::default();
		web.publish(
			keys,
			&json!({ "keys": [
				{ "kty": "EC", "crv": "P-256", "kid": "partner-1", "x": coordinate(1..33), "y": coordinate(33..65) },
			] }),
		);
		let mut signed = document();

		signed["token_endpoint_auth_method"] = json!("private_key_jwt");
		signed["jwks_uri"] = json!(keys);
		web.publish(PARTNER, &signed);
		let app = notes(db, &web).await;
		let cookie = app.sign_in("ada@example.com").await;
		let code = app.code(PARTNER, "openid notes:read", &cookie).await;
		assert_eq!(web.fetches(), 2, "the document, then its keys");

		let now = leptoskit_db::now().timestamp();
		let assertion = es256_jwt(
			&key,
			Some("partner-1"),
			&json!({
				"iss": PARTNER,
				"sub": PARTNER,
				"aud": format!("{ORIGIN}/oauth/token"),
				"jti": "one",
				"exp": now + 60,
				"iat": now,
			}),
		);
		let trade = |assertion: Option<String>| {
			let app = &app;
			let code = code.clone();
			async move {
				let mut pairs = vec![
					("grant_type", "authorization_code".to_owned()),
					("code", code),
					("redirect_uri", CALLBACK.to_owned()),
					("code_verifier", VERIFIER.to_owned()),
				];

				match assertion {
					Some(assertion) => {
						pairs.push((
							"client_assertion_type",
							"urn:ietf:params:oauth:client-assertion-type:jwt-bearer".to_owned(),
						));
						pairs.push(("client_assertion", assertion));
					}
					None => pairs.push(("client_id", PARTNER.to_owned())),
				}

				let pairs: Vec<(&str, &str)> = pairs
					.iter()
					.map(|(name, value)| (*name, value.as_str()))
					.collect();
				app.post_form("/oauth/token", &pairs, None).await
			}
		};

		// Without its key it's refused; with it, it gets tokens.
		assert_eq!(
			App::error(trade(None).await, StatusCode::UNAUTHORIZED).await,
			"invalid_client"
		);
		assert_eq!(trade(Some(assertion)).await.status(), StatusCode::OK);
	}
}
