//! "Sign in with Notes" from another leptoskit app that names Notes by its
//! issuer alone, end to end on SQLite and Postgres. Docs signs in with
//! `Provider::leptoskit`, so nothing is registered at Notes: Docs names
//! itself by the URL of the metadata document it serves, and Notes reads
//! that document from Docs' real routes. Docs' requests to Notes are
//! answered by Notes' real routes too. Without Postgres binaries the
//! Postgres half is skipped, unless `LEPTOSKIT_REQUIRE_POSTGRES` is set.

#![cfg(all(feature = "axum", feature = "postgres", feature = "sqlite"))]

mod support;

use std::sync::Arc;
use std::sync::OnceLock;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::Response;
use http_body_util::BodyExt;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::Identity;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::Provider;
use leptoskit_auth::ProviderFuture;
use leptoskit_auth::ProviderHttp;
use leptoskit_auth::ProviderRequest;
use leptoskit_auth::ProviderResponse;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::SessionResponse;
use leptoskit_db::Db;
use leptoskit_idp::AppInfo;
use leptoskit_idp::ClientDocuments;
use leptoskit_idp::ConsentRedirect;
use leptoskit_idp::ConsentRequest;
use leptoskit_idp::Fetched;
use postgres::PostgresCluster;
use serde_json::Value;
use serde_json::json;
use support::*;
use tower::ServiceExt;

/// The app that signs in with Notes.
const DOCS: &str = "https://docs.example";
/// Where Docs' metadata document is: its client ID at Notes.
const DOCUMENT: &str = "https://docs.example/auth/client/notes";

/// Answers requests for `origin` from `router`, as the network would.
async fn answer(router: Router, origin: &str, request: Request<Body>) -> Result<Response, String> {
	let uri = request.uri();
	let asked = format!(
		"{}://{}",
		uri.scheme_str().unwrap_or_default(),
		uri.authority().map(ToString::to_string).unwrap_or_default()
	);

	if asked != origin {
		return Err(format!("{asked} isn't {origin}"));
	}

	let path = uri
		.path_and_query()
		.map_or("/", |path| path.as_str())
		.to_owned();
	let (mut parts, body) = request.into_parts();
	parts.uri = path.parse().unwrap();
	Ok(router
		.oneshot(Request::from_parts(parts, body))
		.await
		.unwrap())
}

/// Notes' real routes, answering Docs' requests to it.
struct NotesSite(Router);

impl ProviderHttp for NotesSite {
	fn send(&self, request: ProviderRequest) -> ProviderFuture<'_> {
		let router = self.0.clone();
		Box::pin(async move {
			let mut builder = Request::builder().method(request.method).uri(&request.url);

			for (name, value) in &request.headers {
				builder = builder.header(name.as_str(), value.as_str());
			}

			let request = builder
				.body(Body::from(request.body.unwrap_or_default()))
				.unwrap();
			let response = answer(router, ORIGIN, request).await?;
			let status = response.status().as_u16();
			let body = response.into_body().collect().await.unwrap().to_bytes();
			Ok(ProviderResponse {
				status,
				body: body.to_vec(),
			})
		})
	}
}

/// Docs: signs in with Notes by its issuer alone.
struct Docs {
	router: Router,
	auth: Auth,
	db: Db,
}

/// Notes, reading app documents from `docs` once it's there, and Docs,
/// signing in with Notes.
async fn sites(notes_db: Db, docs_db: Db, documents: bool) -> (App, Docs) {
	let docs_routes: Arc<OnceLock<Router>> = Arc::default();
	let web = docs_routes.clone();
	let fetch = move |url: String, limit: usize| {
		let web = web.clone();
		async move {
			let router = web.get().cloned().ok_or("Docs isn't up yet")?;
			let response = answer(
				router,
				DOCS,
				Request::get(&url).body(Body::empty()).unwrap(),
			)
			.await?;
			let status = response.status().as_u16();
			let max_age = response
				.headers()
				.get(header::CACHE_CONTROL)
				.and_then(|value| value.to_str().ok())
				.and_then(|value| value.strip_prefix("public, max-age="))
				.and_then(|seconds| seconds.parse().ok())
				.map(std::time::Duration::from_secs);
			let mut body = response
				.into_body()
				.collect()
				.await
				.unwrap()
				.to_bytes()
				.to_vec();
			body.truncate(limit + 1);
			Ok::<_, String>(Fetched {
				status,
				max_age,
				body,
			})
		}
	};
	let notes = app_with(notes_db, |idp| {
		if documents {
			idp.client_documents(ClientDocuments::from_anywhere().fetch_with(fetch))
		} else {
			idp
		}
	})
	.await;

	leptoskit_db::testing::create_tables(&docs_db)
		.await
		.unwrap();
	let auth = Auth::builder(&docs_db, Keys::single("docs", [7; 32]))
		.app_name("Docs")
		.origin(DOCS)
		.mailer(Mailbox::new())
		.provider(Provider::leptoskit("notes", "Notes", ORIGIN).unwrap())
		.provider_http(NotesSite(notes.router.clone()))
		.build()
		.unwrap();
	let router = Router::new().merge(auth.router()).layer(auth.layer());
	docs_routes.set(router.clone()).unwrap();

	(
		notes,
		Docs {
			router,
			auth,
			db: docs_db,
		},
	)
}

/// A browser's cookies for Docs.
#[derive(Default)]
struct Jar(Vec<(String, String)>);

impl Jar {
	fn keep(&mut self, response: &Response) {
		for value in response.headers().get_all(header::SET_COOKIE) {
			let value = value.to_str().unwrap();
			let pair = value.split(';').next().unwrap();
			let (name, cookie) = pair.split_once('=').unwrap();
			self.0.retain(|(kept, _)| kept != name);

			if !cookie.is_empty() && !value.contains("Max-Age=0") {
				self.0.push((name.to_owned(), cookie.to_owned()));
			}
		}
	}

	fn header(&self) -> String {
		self.0
			.iter()
			.map(|(name, value)| format!("{name}={value}"))
			.collect::<Vec<_>>()
			.join("; ")
	}
}

impl Docs {
	async fn send(
		&self,
		jar: &mut Jar,
		request: axum::http::request::Builder,
		body: Body,
	) -> Response {
		let request = request.header(header::COOKIE, jar.header());
		let response = self
			.router
			.clone()
			.oneshot(request.body(body).unwrap())
			.await
			.unwrap();
		jar.keep(&response);
		response
	}

	/// Starts signing in with Notes, returning where Notes' authorization
	/// page is, as a path there.
	async fn start(&self, jar: &mut Jar) -> String {
		let started = self
			.send(
				jar,
				Request::post("/auth/oauth/start")
					.header(header::ORIGIN, DOCS)
					.header(header::CONTENT_TYPE, "application/json"),
				Body::from(json!({ "provider": "notes" }).to_string()),
			)
			.await;
		assert_eq!(started.status(), StatusCode::OK);
		let url = body::<Value>(started).await["url"]
			.as_str()
			.unwrap()
			.to_owned();
		assert!(
			url.starts_with(&format!("{ORIGIN}/oauth/authorize?")),
			"{url}"
		);
		url.trim_start_matches(ORIGIN).to_owned()
	}

	/// Comes back from Notes to `url`, returning where Docs sends the
	/// browser next.
	async fn come_back(&self, jar: &mut Jar, url: &str) -> String {
		assert!(
			url.starts_with(&format!("{DOCS}/auth/callback/notes?")),
			"{url}"
		);
		let back = self
			.send(
				jar,
				Request::get(url.trim_start_matches(DOCS)),
				Body::empty(),
			)
			.await;
		location(&back)
	}

	async fn session(&self, jar: &mut Jar) -> SessionResponse {
		let session = self
			.send(jar, Request::get("/auth/session"), Body::empty())
			.await;
		body(session).await
	}
}

#[tokio::test]
async fn another_app_signs_in_with_nothing_but_the_issuer() {
	let cluster = PostgresCluster::start();

	for notes_db in databases(cluster.as_ref()).await {
		let docs_db = Db::connect("sqlite::memory:").await.unwrap();
		let (notes, docs) = sites(notes_db, docs_db, true).await;

		// Docs describes itself where its client ID says, for an hour.
		let mut jar = Jar::default();
		let served = docs
			.send(&mut jar, Request::get("/auth/client/notes"), Body::empty())
			.await;
		assert_eq!(served.status(), StatusCode::OK);
		assert_eq!(
			served.headers()[header::CACHE_CONTROL],
			"public, max-age=3600"
		);
		assert_eq!(
			body::<Value>(served).await,
			json!({
				"client_id": DOCUMENT,
				"client_name": "Docs",
				"client_uri": DOCS,
				"redirect_uris": [format!("{DOCS}/auth/callback/notes")],
				"grant_types": ["authorization_code"],
				"response_types": ["code"],
				"token_endpoint_auth_method": "none",
				"scope": "openid email profile",
			})
		);
		let unknown = docs
			.send(&mut jar, Request::get("/auth/client/github"), Body::empty())
			.await;
		assert_eq!(unknown.status(), StatusCode::NOT_FOUND);

		// Ada, signed in at Notes, starts signing in to Docs with it. Notes
		// reads Docs' document and asks her once, naming Docs and its host.
		let cookie = notes.sign_in("ada@example.com").await;
		let authorize = docs.start(&mut jar).await;
		assert_eq!(param(&authorize, "client_id").as_deref(), Some(DOCUMENT));
		let to = location(&notes.get(&authorize, Some(&cookie)).await);
		assert!(to.starts_with("/consent?"), "{to}");
		let request = param(&to, "request").unwrap();
		let shown = notes
			.get(&format!("/oauth/consent?request={request}"), Some(&cookie))
			.await;
		let consent: ConsentRequest = body(shown).await;

		assert_eq!(
			consent.app,
			AppInfo {
				client_id: DOCUMENT.to_owned(),
				name: "Docs".to_owned(),
				site: Some("docs.example".to_owned()),
			}
		);
		assert!(!consent.returns_to_device);

		let decided = notes
			.post_json(
				"/oauth/consent",
				json!({ "request": request, "approve": true }),
				Some(&cookie),
			)
			.await;
		let back = body::<ConsentRedirect>(decided).await.redirect_to;

		// Docs trades the code as a public app, checks Notes' ID token, and
		// signs Ada in.
		let landed = docs.come_back(&mut jar, &back).await;
		assert_eq!(
			param(&landed, "auth").as_deref(),
			Some("signed_in"),
			"{landed}"
		);
		let session = docs.session(&mut jar).await;
		assert!(session.session.is_some(), "Ada is signed in to Docs");
		let system = docs.db.system("test: identity");
		let identity = Identity::query().first(&system).await.unwrap().unwrap();
		assert_eq!(identity.provider, "notes");

		// The next time, Notes remembers her answer and sends her straight
		// back, and she's the same person at Docs.
		let mut again = Jar::default();
		let authorize = docs.start(&mut again).await;
		let back = location(&notes.get(&authorize, Some(&cookie)).await);
		let landed = docs.come_back(&mut again, &back).await;
		assert_eq!(
			param(&landed, "auth").as_deref(),
			Some("signed_in"),
			"{landed}"
		);
		assert_eq!(
			docs.session(&mut again).await.session.unwrap().account_id,
			session.session.unwrap().account_id
		);
		assert_eq!(Identity::query().count(&system).await.unwrap(), 1);
	}
}

#[tokio::test]
async fn a_provider_that_reads_no_documents_is_named_before_anyone_leaves() {
	let notes_db = Db::connect("sqlite::memory:").await.unwrap();
	let docs_db = Db::connect("sqlite::memory:").await.unwrap();
	let (_notes, docs) = sites(notes_db, docs_db, false).await;

	let refused = docs
		.auth
		.start_provider("notes", None, None, &RequestInfo::default())
		.await;
	let Err(AuthError::Provider(why)) = refused else {
		panic!("Notes doesn't read app documents: {refused:?}");
	};
	assert!(
		why.contains(
			"https://notes.example doesn't let apps sign in by the URL of their metadata document"
		),
		"{why}"
	);
	assert!(why.contains("`client_documents`"), "{why}");
}

#[tokio::test]
async fn this_app_must_be_reachable_where_its_document_is() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	let build = |origin: Option<&str>, issuer: &str| {
		let mut builder = Auth::builder(&db, Keys::single("docs", [7; 32]))
			.mailer(Mailbox::new())
			.provider(Provider::leptoskit("notes", "Notes", issuer).unwrap());

		if let Some(origin) = origin {
			builder = builder.origin(origin);
		}

		builder.build().map(|_| ())
	};

	let Err(AuthError::Config(why)) = build(None, ORIGIN) else {
		panic!("no origin, no document");
	};
	assert!(why.contains("needs `[auth] origin`"), "{why}");

	let Err(AuthError::Config(why)) = build(Some("http://localhost:3001"), ORIGIN) else {
		panic!("Notes can't fetch from this machine");
	};
	assert!(why.contains("fetches only over https"), "{why}");

	// Both on this machine, as in development, is fine.
	build(Some("http://localhost:3001"), "http://localhost:3000").unwrap();
	build(Some(DOCS), ORIGIN).unwrap();
}
