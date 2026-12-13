//! Sign-in over HTTP: the session layer, the `/auth` routes, cookies and
//! bearer tokens, and the same-site check on everything that changes state.

#![cfg(all(feature = "axum", feature = "sqlite"))]

#[cfg(feature = "passkey")]
#[path = "support/passkey.rs"]
mod passkey;
#[path = "support/totp.rs"]
mod totp;

use std::net::SocketAddr;

use axum::Extension;
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use http_body_util::BodyExt;
use leptoskit_auth::Account;
use leptoskit_auth::Activity;
use leptoskit_auth::Auth;
use leptoskit_auth::Device;
use leptoskit_auth::DeviceKind;
use leptoskit_auth::EdgeHeaders;
use leptoskit_auth::EmailAddress;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Event;
use leptoskit_auth::EventKind;
use leptoskit_auth::Factor;
use leptoskit_auth::Keys;
use leptoskit_auth::Limit;
use leptoskit_auth::Limits;
use leptoskit_auth::Mailbox;
use leptoskit_auth::MfaStatus;
use leptoskit_auth::Place;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::Session;
use leptoskit_auth::SessionResponse;
use leptoskit_auth::SignedIn;
use leptoskit_auth::SignedInResponse;
use leptoskit_auth::Tokens;
use leptoskit_auth::TotpConfirmedResponse;
use leptoskit_auth::TotpSetup;
use leptoskit_auth::VerifyResponse;
use leptoskit_db::Db;
use serde_json::Value;
use serde_json::json;
use totp::totp;
use tower::ServiceExt;

const ORIGIN: &str = "https://notes.example";

/// Adds headers to a request.
type Configure = fn(axum::http::request::Builder) -> axum::http::request::Builder;

struct App {
	router: Router,
	mailbox: Mailbox,
	db: Db,
}

async fn app(
	configure: impl FnOnce(leptoskit_auth::AuthBuilder) -> leptoskit_auth::AuthBuilder,
) -> App {
	let db = leptoskit_db::testing::sqlite().await;
	let mailbox = Mailbox::new();
	let auth = configure(
		Auth::builder(&db, Keys::single("test", [3; 32]))
			.mailer(mailbox.clone())
			.origin(ORIGIN),
	)
	.build()
	.unwrap();
	let router = Router::new()
		.route(
			"/me",
			get(|me: SignedIn| async move { me.account.to_string() }),
		)
		.route(
			"/visible-sessions",
			get(|Extension(db): Extension<Db>| async move {
				Session::query().count(&db).await.unwrap().to_string()
			}),
		)
		.route("/change", post(|| async { "changed" }))
		.route(
			"/where",
			get(|request: RequestInfo| async move { format!("{:?}", request.ip) }),
		)
		.merge(auth.router())
		.layer(auth.layer());

	App {
		router,
		mailbox,
		db,
	}
}

/// A request as a browser on this site sends it, with a JSON body or none.
fn browser(method: &str, path: &str, json: bool) -> axum::http::request::Builder {
	let builder = Request::builder()
		.method(method)
		.uri(path)
		.header(header::ORIGIN, ORIGIN);

	if json {
		builder.header(header::CONTENT_TYPE, "application/json")
	} else {
		builder
	}
}

fn with_body(builder: axum::http::request::Builder, body: Option<Value>) -> Request<Body> {
	builder
		.body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
		.unwrap()
}

impl App {
	async fn send(&self, request: Request<Body>) -> Response {
		self.router.clone().oneshot(request).await.unwrap()
	}

	async fn call(
		&self,
		method: &str,
		path: &str,
		body: Option<Value>,
		cookie: Option<&str>,
	) -> Response {
		let mut builder = browser(method, path, body.is_some());

		if let Some(cookie) = cookie {
			builder = builder.header(header::COOKIE, cookie);
		}

		self.send(with_body(builder, body)).await
	}

	/// Signs in with an emailed code, returning the cookie to send back.
	async fn sign_in(&self, address: &str) -> String {
		let sent = self
			.call(
				"POST",
				"/auth/email/send",
				Some(json!({ "email": address })),
				None,
			)
			.await;
		assert_eq!(sent.status(), StatusCode::NO_CONTENT);
		let verified = self
			.call(
				"POST",
				"/auth/email/verify",
				Some(json!({ "email": address, "code": self.code(address) })),
				None,
			)
			.await;
		assert_eq!(verified.status(), StatusCode::OK);
		let cookie = verified.headers()[header::SET_COOKIE]
			.to_str()
			.unwrap()
			.to_owned();
		cookie.split(';').next().unwrap().to_owned()
	}

	/// Signs in the way native apps and extensions do, returning the bearer
	/// token.
	async fn sign_in_bearer(&self, address: &str) -> String {
		self.call(
			"POST",
			"/auth/email/send",
			Some(json!({ "email": address })),
			None,
		)
		.await;
		let verified = self
			.call(
				"POST",
				"/auth/email/verify",
				Some(
					json!({ "email": address, "code": self.code(address), "transport": "bearer" }),
				),
				None,
			)
			.await;
		assert_eq!(verified.status(), StatusCode::OK);
		let signed_in: SignedInResponse = body(verified).await;
		signed_in.tokens.unwrap().access_token
	}

	fn code(&self, address: &str) -> String {
		let mail = self.mailbox.latest_to(address).unwrap();
		mail.subject.rsplit(' ').next().unwrap().to_owned()
	}
}

async fn body<T: serde::de::DeserializeOwned>(response: Response) -> T {
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	serde_json::from_slice(&bytes).unwrap()
}

async fn text(response: Response) -> String {
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn a_browser_signs_in_with_a_host_only_cookie_and_signs_out() {
	let app = app(|builder| builder).await;

	app.call(
		"POST",
		"/auth/email/send",
		Some(json!({ "email": "ada@example.com" })),
		None,
	)
	.await;
	let verified = app
		.call(
			"POST",
			"/auth/email/verify",
			Some(json!({ "email": "ada@example.com", "code": app.code("ada@example.com") })),
			None,
		)
		.await;
	assert_eq!(verified.status(), StatusCode::OK);
	let set_cookie = verified.headers()[header::SET_COOKIE]
		.to_str()
		.unwrap()
		.to_owned();
	assert!(set_cookie.starts_with("__Host-session="));
	assert!(set_cookie.ends_with("; Path=/; HttpOnly; SameSite=Lax; Max-Age=7776000; Secure"));
	let signed_in: SignedInResponse = body(verified).await;
	assert!(signed_in.signed_up);

	assert_eq!(signed_in.tokens, None);

	let cookie = set_cookie.split(';').next().unwrap();
	let current: SessionResponse =
		body(app.call("GET", "/auth/session", None, Some(cookie)).await).await;
	assert_eq!(current.session.unwrap().id, signed_in.session.id);
	let me = app.call("GET", "/me", None, Some(cookie)).await;
	assert_eq!(text(me).await, signed_in.session.account_id.to_string());

	let signed_out = app.call("POST", "/auth/sign-out", None, Some(cookie)).await;
	assert_eq!(signed_out.status(), StatusCode::NO_CONTENT);
	assert!(
		signed_out.headers()[header::SET_COOKIE]
			.to_str()
			.unwrap()
			.starts_with("__Host-session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")
	);
	let current: SessionResponse =
		body(app.call("GET", "/auth/session", None, Some(cookie)).await).await;
	assert_eq!(current.session, None);

	let refused = app.call("GET", "/me", None, Some(cookie)).await;
	assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
	let error: ErrorResponse = body(refused).await;
	assert_eq!(error.error, "signed_out");
}

/// A request as a native app sends it: no `Origin`, no cookie, and the
/// access token, if it has one, as a bearer token.
fn native(method: &str, path: &str, access: Option<&str>, body: Option<Value>) -> Request<Body> {
	let mut builder = Request::builder()
		.method(method)
		.uri(path)
		.header(header::USER_AGENT, "Notes/1.0 (iPhone; iOS 18.0)");

	if let Some(access) = access {
		builder = builder.header(header::AUTHORIZATION, format!("Bearer {access}"));
	}

	if body.is_some() {
		builder = builder.header(header::CONTENT_TYPE, "application/json");
	}

	with_body(builder, body)
}

impl App {
	/// Signs a native app in, returning its tokens.
	async fn sign_in_native(&self, address: &str) -> Tokens {
		self.sign_in_native_with(address, |builder| builder).await
	}

	/// Signs a native app in with requests `configure` adds headers to,
	/// returning its tokens.
	async fn sign_in_native_with(
		&self,
		address: &str,
		configure: impl Fn(axum::http::request::Builder) -> axum::http::request::Builder,
	) -> Tokens {
		let call = |path: &str, body: Value| {
			let (parts, body) = native("POST", path, None, Some(body)).into_parts();
			let mut builder = Request::builder().method(parts.method).uri(parts.uri);

			for (name, value) in &parts.headers {
				builder = builder.header(name, value);
			}

			configure(builder).body(body).unwrap()
		};
		let sent = self
			.send(call("/auth/email/send", json!({ "email": address })))
			.await;
		assert_eq!(sent.status(), StatusCode::NO_CONTENT);
		let verified = self
			.send(call(
				"/auth/email/verify",
				json!({
					"email": address,
					"code": self.code(address),
					"transport": "bearer",
					"device_name": "Ada's iPhone",
				}),
			))
			.await;
		assert_eq!(verified.status(), StatusCode::OK);
		assert!(verified.headers().get(header::SET_COOKIE).is_none());
		let signed_in: SignedInResponse = body(verified).await;
		signed_in.tokens.unwrap()
	}

	async fn refresh(&self, refresh_token: &str) -> Response {
		self.send(native(
			"POST",
			"/auth/refresh",
			None,
			Some(json!({ "refresh_token": refresh_token })),
		))
		.await
	}

	async fn me(&self, access: &str) -> StatusCode {
		self.send(native("GET", "/me", Some(access), None))
			.await
			.status()
	}
}

#[tokio::test]
async fn a_native_app_signs_in_with_tokens_and_refreshes_them() {
	let app = app(|builder| builder).await;
	let first = app.sign_in_native("ada@example.com").await;
	assert!((890..=900).contains(&first.expires_in));
	assert_ne!(first.access_token, first.refresh_token);
	assert!(!format!("{first:?}").contains(&first.refresh_token));
	assert_eq!(app.me(&first.access_token).await, StatusCode::OK);
	assert_eq!(app.me("made-up").await, StatusCode::UNAUTHORIZED);

	let devices: Vec<Device> = body(
		app.send(native(
			"GET",
			"/auth/sessions",
			Some(&first.access_token),
			None,
		))
		.await,
	)
	.await;
	assert_eq!(devices.len(), 1);
	assert!(devices[0].current);
	assert_eq!(devices[0].session.device, "Ada's iPhone");

	// Trading the refresh token retires the old access token.
	let second: Tokens = body(app.refresh(&first.refresh_token).await).await;
	assert_eq!(app.me(&second.access_token).await, StatusCode::OK);
	assert_eq!(app.me(&first.access_token).await, StatusCode::UNAUTHORIZED);

	// The response was lost, so the app tries its old refresh token again.
	// Within the grace it still works, once, and the pair it never got stops.
	// (Whoever used that pair's refresh token would end the session: only
	// a copy of the old token could have overtaken it.)
	let retried: Tokens = body(app.refresh(&first.refresh_token).await).await;
	assert_eq!(app.me(&second.access_token).await, StatusCode::UNAUTHORIZED);
	let again = app.refresh(&first.refresh_token).await;
	assert_eq!(again.status(), StatusCode::UNAUTHORIZED);
	let third: Tokens = body(app.refresh(&retried.refresh_token).await).await;
	assert_eq!(app.me(&third.access_token).await, StatusCode::OK);

	// Signing out with the access token ends the session and its refresh
	// token.
	let signed_out = app
		.send(native(
			"POST",
			"/auth/sign-out",
			Some(&third.access_token),
			None,
		))
		.await;
	assert_eq!(signed_out.status(), StatusCode::NO_CONTENT);
	assert_eq!(app.me(&third.access_token).await, StatusCode::UNAUTHORIZED);
	let error: ErrorResponse = body(app.refresh(&third.refresh_token).await).await;
	assert_eq!(error.error, "signed_out");
}

#[tokio::test]
async fn a_browser_and_a_native_app_see_each_other_as_devices() {
	let app = app(|builder| builder).await;
	let laptop = app.sign_in("ada@example.com").await;
	let phone = app.sign_in_native("ada@example.com").await;

	let devices: Vec<Device> =
		body(app.call("GET", "/auth/sessions", None, Some(&laptop)).await).await;
	let mut seen: Vec<_> = devices
		.iter()
		.map(|device| (device.session.device.as_str(), device.current))
		.collect();
	seen.sort_unstable();
	assert_eq!(seen, [("Ada's iPhone", false), ("Unknown device", true)]);
	let listed = devices.iter().find(|device| !device.current).unwrap();
	// An app's session says it's an app, not which browser it is.
	assert_eq!(listed.kind, DeviceKind::App);
	assert_eq!(listed.os.as_deref(), Some("iOS"));

	assert_eq!(listed.browser, None);
	let phone_id = listed.session.id;

	// The laptop ends the phone's session; its refresh token dies with it.
	let revoked = app
		.call(
			"POST",
			"/auth/sessions/revoke",
			Some(json!({ "id": phone_id })),
			Some(&laptop),
		)
		.await;
	assert_eq!(revoked.status(), StatusCode::NO_CONTENT);
	assert_eq!(app.me(&phone.access_token).await, StatusCode::UNAUTHORIZED);
	let refused = app.refresh(&phone.refresh_token).await;
	assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
}
#[tokio::test]
async fn changes_from_other_sites_are_refused() {
	let app = app(|builder| builder).await;
	let cookie = app.sign_in("ada@example.com").await;
	let post = |configure: Configure| {
		with_body(
			configure(Request::builder().method("POST").uri("/change")),
			None,
		)
	};

	let cases: [(Configure, StatusCode); 6] = [
		(
			|request| request.header(header::ORIGIN, ORIGIN),
			StatusCode::OK,
		),
		(
			|request| request.header(header::ORIGIN, "https://evil.example"),
			StatusCode::FORBIDDEN,
		),
		(
			|request| request.header(header::ORIGIN, "null"),
			StatusCode::FORBIDDEN,
		),
		(
			|request| request.header("sec-fetch-site", "same-origin"),
			StatusCode::OK,
		),
		(
			|request| request.header("sec-fetch-site", "cross-site"),
			StatusCode::FORBIDDEN,
		),
		(|request| request, StatusCode::OK),
	];

	for (configure, status) in cases {
		assert_eq!(app.send(post(configure)).await.status(), status);
	}

	// A cookie with neither header could be a forged form post.
	let forged = Request::builder()
		.method("POST")
		.uri("/change")
		.header(header::COOKIE, &cookie)
		.body(Body::empty())
		.unwrap();
	let refused = app.send(forged).await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	let error: ErrorResponse = body(refused).await;
	assert_eq!(error.error, "forbidden");

	// A bearer token without the cookie can't be forged by another site, so
	// an extension's own origin may send one.
	let token = app.sign_in_bearer("ada@example.com").await;
	let extension = Request::builder()
		.method("POST")
		.uri("/change")
		.header(
			header::ORIGIN,
			"chrome-extension://abcdefghijklmnopabcdefghijklmnop",
		)
		.header(header::AUTHORIZATION, format!("Bearer {token}"))
		.body(Body::empty())
		.unwrap();
	assert_eq!(app.send(extension).await.status(), StatusCode::OK);
	// With the cookie as well, the cookie's rules apply.
	let both = Request::builder()
		.method("POST")
		.uri("/change")
		.header(header::ORIGIN, "https://evil.example")
		.header(header::AUTHORIZATION, format!("Bearer {token}"))
		.header(header::COOKIE, &cookie)
		.body(Body::empty())
		.unwrap();
	assert_eq!(app.send(both).await.status(), StatusCode::FORBIDDEN);

	// Another origin can sign in for a bearer token, but not for a cookie,
	// which would sign this browser in to someone else's account.
	let from = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";
	let sent = app
		.send(with_body(
			Request::builder()
				.method("POST")
				.uri("/auth/email/send")
				.header(header::ORIGIN, from)
				.header(header::CONTENT_TYPE, "application/json"),
			Some(json!({ "email": "grace@example.com" })),
		))
		.await;
	assert_eq!(sent.status(), StatusCode::NO_CONTENT);
	let verify = |transport: &str| {
		with_body(
			Request::builder()
				.method("POST")
				.uri("/auth/email/verify")
				.header(header::ORIGIN, from)
				.header(header::CONTENT_TYPE, "application/json"),
			Some(
				json!({ "email": "grace@example.com", "code": app.code("grace@example.com"), "transport": transport }),
			),
		)
	};
	let refused = app.send(verify("cookie")).await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	assert!(!refused.headers().contains_key(header::SET_COOKIE));
	let signed_in = app.send(verify("bearer")).await;

	assert_eq!(signed_in.status(), StatusCode::OK);
	let signed_in: SignedInResponse = body(signed_in).await;
	assert!(signed_in.tokens.is_some());
	// Other routes are still refused from another origin, cookie or not.
	let other = Request::builder()
		.method("POST")
		.uri("/auth/sign-out")
		.header(header::ORIGIN, from)
		.body(Body::empty())
		.unwrap();
	assert_eq!(app.send(other).await.status(), StatusCode::FORBIDDEN);

	// Reads are never refused.
	let read = Request::builder()
		.uri("/me")
		.header(header::ORIGIN, "https://evil.example")
		.header(header::COOKIE, &cookie)
		.body(Body::empty())
		.unwrap();
	assert_eq!(app.send(read).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn without_an_origin_requests_must_come_from_the_host() {
	let db = leptoskit_db::testing::sqlite().await;
	let auth = Auth::builder(&db, Keys::single("test", [3; 32]))
		.mailer(Mailbox::new())
		.build()
		.unwrap();
	let router = Router::new()
		.route("/change", post(|| async { "changed" }))
		.layer(auth.layer());
	let post = |origin: &str| {
		Request::builder()
			.method("POST")
			.uri("/change")
			.header(header::HOST, "notes.example")
			.header(header::ORIGIN, origin)
			.body(Body::empty())
			.unwrap()
	};

	let same = router
		.clone()
		.oneshot(post("https://notes.example"))
		.await
		.unwrap();
	assert_eq!(same.status(), StatusCode::OK);
	let other = router.oneshot(post("https://evil.example")).await.unwrap();
	assert_eq!(other.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn failures_say_what_went_wrong_without_saying_too_much() {
	let app = app(|builder| {
		builder.limits(Limits {
			code_per_address: Limit::new(1, std::time::Duration::from_secs(60)),
			..Limits::default()
		})
	})
	.await;

	let invalid = app
		.call(
			"POST",
			"/auth/email/send",
			Some(json!({ "email": "nope" })),
			None,
		)
		.await;
	assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
	let error: ErrorResponse = body(invalid).await;
	assert_eq!(error.error, "invalid_email");

	app.call(
		"POST",
		"/auth/email/send",
		Some(json!({ "email": "ada@example.com" })),
		None,
	)
	.await;
	let limited = app
		.call(
			"POST",
			"/auth/email/send",
			Some(json!({ "email": "ada@example.com" })),
			None,
		)
		.await;
	assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
	let retry_after: u64 = limited.headers()[header::RETRY_AFTER]
		.to_str()
		.unwrap()
		.parse()
		.unwrap();
	let error: ErrorResponse = body(limited).await;
	assert_eq!(error.error, "rate_limited");
	assert_eq!(error.retry_after, Some(retry_after));
	assert!((1..=60).contains(&retry_after));

	let wrong = app
		.call(
			"POST",
			"/auth/email/verify",
			Some(json!({ "email": "ada@example.com", "code": "AAAA-AAAA" })),
			None,
		)
		.await;
	assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
	let error: ErrorResponse = body(wrong).await;
	assert_eq!(error.error, "invalid_code");
}

#[tokio::test]
async fn people_list_and_end_their_own_sessions() {
	let app = app(|builder| builder).await;
	let laptop = app.sign_in("ada@example.com").await;
	let phone = app.sign_in("ada@example.com").await;
	app.sign_in("bob@example.com").await;

	let listed: Vec<Device> =
		body(app.call("GET", "/auth/sessions", None, Some(&laptop)).await).await;
	assert_eq!(listed.len(), 2);
	// The laptop asked, so it's the current one.
	assert_eq!(listed.iter().filter(|device| device.current).count(), 1);
	let visible = app
		.call("GET", "/visible-sessions", None, Some(&laptop))
		.await;
	assert_eq!(text(visible).await, "2");
	let anonymous = app.call("GET", "/visible-sessions", None, None).await;
	assert_eq!(text(anonymous).await, "0");

	let current: SessionResponse =
		body(app.call("GET", "/auth/session", None, Some(&phone)).await).await;
	let phone_id = current.session.unwrap().id;
	let revoked = app
		.call(
			"POST",
			"/auth/sessions/revoke",
			Some(json!({ "id": phone_id })),
			Some(&laptop),
		)
		.await;
	assert_eq!(revoked.status(), StatusCode::NO_CONTENT);
	let again = app
		.call(
			"POST",
			"/auth/sessions/revoke",
			Some(json!({ "id": phone_id })),
			Some(&laptop),
		)
		.await;
	assert_eq!(again.status(), StatusCode::NOT_FOUND);
	assert_eq!(
		app.call("GET", "/me", None, Some(&phone)).await.status(),
		StatusCode::UNAUTHORIZED
	);

	let tablet = app.sign_in("ada@example.com").await;
	let others = app
		.call("POST", "/auth/sessions/revoke-others", None, Some(&laptop))
		.await;
	assert_eq!(others.status(), StatusCode::NO_CONTENT);
	assert_eq!(
		app.call("GET", "/me", None, Some(&tablet)).await.status(),
		StatusCode::UNAUTHORIZED
	);
	assert_eq!(
		app.call("GET", "/me", None, Some(&laptop)).await.status(),
		StatusCode::OK
	);

	let signed_out = app.call("GET", "/auth/sessions", None, None).await;
	assert_eq!(signed_out.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn signing_out_everywhere_ends_every_session() {
	let app = app(|builder| builder).await;
	let laptop = app.sign_in("ada@example.com").await;
	let phone = app.sign_in("ada@example.com").await;
	let bob = app.sign_in("bob@example.com").await;

	let everywhere = app
		.call("POST", "/auth/sessions/revoke-all", None, Some(&laptop))
		.await;
	assert_eq!(everywhere.status(), StatusCode::NO_CONTENT);
	assert!(
		everywhere.headers()[header::SET_COOKIE]
			.to_str()
			.unwrap()
			.contains("Max-Age=0")
	);

	for (cookie, status) in [
		(&laptop, StatusCode::UNAUTHORIZED),
		(&phone, StatusCode::UNAUTHORIZED),
		(&bob, StatusCode::OK),
	] {
		assert_eq!(
			app.call("GET", "/me", None, Some(cookie)).await.status(),
			status
		);
	}

	let again = app
		.call("POST", "/auth/sessions/revoke-all", None, Some(&laptop))
		.await;
	assert_eq!(again.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_server_without_passwords_or_wallets_says_so_and_has_none_of_their_routes() {
	let app = app(|builder| builder.sign_in_methods(["email"])).await;

	let passwords: Value = body(app.call("GET", "/auth/password/config", None, None).await).await;
	assert_eq!(passwords["enabled"], false);
	let wallets: Value = body(app.call("GET", "/auth/wallets/config", None, None).await).await;
	assert_eq!(
		(&wallets["enabled"], &wallets["sign_in"]),
		(&json!(false), &json!(false))
	);

	for (method, path) in [
		("POST", "/auth/password/sign-in"),
		("POST", "/auth/password"),
		("GET", "/auth/wallets"),
		("POST", "/auth/wallets/sign-in/options"),
		("GET", "/auth/passkeys"),
	] {
		let body = (method == "POST").then(|| json!({}));
		assert_eq!(
			app.call(method, path, body, None).await.status(),
			StatusCode::NOT_FOUND,
			"{method} {path}"
		);
	}
}

#[tokio::test]
async fn development_has_a_mailbox_and_signs_in_without_codes() {
	let app = app(|builder| builder.dev_mailbox().dev_sign_in()).await;

	let empty = text(app.call("GET", "/_leptoskit/mail", None, None).await).await;
	assert!(empty.contains("No email yet"));

	let signed_in = app
		.call(
			"POST",
			"/auth/dev/sign-in",
			Some(json!({ "email": "ada@example.com" })),
			None,
		)
		.await;
	assert_eq!(signed_in.status(), StatusCode::OK);
	assert!(signed_in.headers().contains_key(header::SET_COOKIE));
	let signed_in: SignedInResponse = body(signed_in).await;
	assert!(signed_in.signed_up);

	app.call(
		"POST",
		"/auth/email/send",
		Some(json!({ "email": "<b>@example.com" })),
		None,
	)
	.await;
	app.call(
		"POST",
		"/auth/email/send",
		Some(json!({ "email": "bob@example.com" })),
		None,
	)
	.await;
	let page = text(app.call("GET", "/_leptoskit/mail", None, None).await).await;
	assert!(page.contains("bob@example.com"));
	assert!(page.contains("Your code to sign in"));
	assert!(page.find("bob@example.com") < page.find("&lt;b&gt;@example.com"));
	assert!(!page.contains("<b>"));
	// The test's own mailbox isn't the one the server sends to.
	assert_eq!(app.mailbox.messages(), [] as [leptoskit_auth::Mail; 0]);

	let production = self::app(|builder| builder).await;
	assert_eq!(
		production
			.call("GET", "/_leptoskit/mail", None, None)
			.await
			.status(),
		StatusCode::NOT_FOUND
	);
	assert_eq!(
		production
			.call(
				"POST",
				"/auth/dev/sign-in",
				Some(json!({ "email": "ada@example.com" })),
				None
			)
			.await
			.status(),
		StatusCode::NOT_FOUND
	);

	// Calling it directly says development sign-in is off, rather than
	// signing anyone in.
	let db = leptoskit_db::testing::sqlite().await;
	let plain = Auth::builder(&db, Keys::single("test", [3; 32]))
		.mailer(Mailbox::new())
		.build()
		.unwrap();
	let refused = plain
		.dev_sign_in("ada@example.com", &RequestInfo::default())
		.await
		.unwrap_err();
	assert!(
		matches!(&refused, leptoskit_auth::AuthError::Config(message) if message.contains("dev sign-in is off")),
		"{refused}"
	);
}

#[tokio::test]
async fn plain_http_development_uses_a_plain_cookie() {
	let db = leptoskit_db::testing::sqlite().await;
	let auth = Auth::builder(&db, Keys::single("test", [3; 32]))
		.dev_mailbox()
		.dev_sign_in()
		.origin("http://localhost:3000/")
		.build()
		.unwrap();
	let router = auth.router::<()>().layer(auth.layer());
	let response = router
		.oneshot(
			Request::builder()
				.method("POST")
				.uri("/auth/dev/sign-in")
				.header(header::ORIGIN, "http://localhost:3000")
				.header(header::CONTENT_TYPE, "application/json")
				.body(Body::from(
					json!({ "email": "ada@example.com" }).to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
	assert!(cookie.starts_with("session="));
	assert!(!cookie.contains("Secure"));
}

#[tokio::test]
async fn the_client_address_comes_from_the_peer_or_a_trusted_header() {
	let app = app(|builder| builder).await;
	let peer: SocketAddr = "198.51.100.7:4000".parse().unwrap();
	let mut request = Request::builder()
		.uri("/where")
		.body(Body::empty())
		.unwrap();
	request.extensions_mut().insert(ConnectInfo(peer));
	assert_eq!(text(app.send(request).await).await, "Some(198.51.100.7)");

	let proxied = self::app(|builder| builder.client_ip_header("Fly-Client-IP")).await;
	let request = Request::builder()
		.method("POST")
		.uri("/auth/email/send")
		.header(header::ORIGIN, ORIGIN)
		.header("fly-client-ip", "203.0.113.5, 10.0.0.1")
		.header(header::USER_AGENT, "Firefox/131.0")
		.header(header::CONTENT_TYPE, "application/json")
		.body(Body::from(
			json!({ "email": "ada@example.com" }).to_string(),
		))
		.unwrap();
	assert_eq!(proxied.send(request).await.status(), StatusCode::NO_CONTENT);
	let events = Event::query()
		.all(&proxied.db.system("test"))
		.await
		.unwrap();
	assert_eq!(events[0].ip.as_deref(), Some("203.0.113.5"));
	assert_eq!(events[0].user_agent.as_deref(), Some("Firefox/131.0"));

	// A request the proxy's header is missing from, or one whose header
	// isn't an address, is taken to come from its connection.
	for sent in [None, Some("not an address")] {
		let mut request = Request::builder().uri("/where");

		if let Some(sent) = sent {
			request = request.header("fly-client-ip", sent);
		}

		let mut request = request.body(Body::empty()).unwrap();
		request.extensions_mut().insert(ConnectInfo(peer));
		assert_eq!(
			text(proxied.send(request).await).await,
			"Some(198.51.100.7)",
			"{sent:?}"
		);
	}
}

/// A request from a browser at `ip`, with the edge's word on where that is.
fn located(
	method: &str,
	path: &str,
	ip: &str,
	place: Option<(&str, &str)>,
	cookie: Option<&str>,
	body: Option<Value>,
) -> Request<Body> {
	let mut builder = browser(method, path, body.is_some())
		.header(header::USER_AGENT, CHROME_ON_MAC)
		.header("cf-connecting-ip", ip);

	if let Some((city, country)) = place {
		builder = builder
			.header("cf-ipcity", city)
			.header("cf-ipcountry", country);
	}

	if let Some(cookie) = cookie {
		builder = builder.header(header::COOKIE, cookie);
	}

	with_body(builder, body)
}

const CHROME_ON_MAC: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 \
                             (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[tokio::test]
async fn devices_say_which_browser_and_roughly_where() {
	let app = app(|builder| {
		builder
			.client_ip_header("CF-Connecting-IP")
			.locate(EdgeHeaders::cloudflare())
	})
	.await;
	let lagos = Some(("Lagos", "NG"));
	let sent = app
		.send(located(
			"POST",
			"/auth/email/send",
			"203.0.113.9",
			lagos,
			None,
			Some(json!({ "email": "ada@example.com" })),
		))
		.await;
	assert_eq!(sent.status(), StatusCode::NO_CONTENT);
	let verified = app
		.send(located(
			"POST",
			"/auth/email/verify",
			"203.0.113.9",
			lagos,
			None,
			Some(json!({ "email": "ada@example.com", "code": app.code("ada@example.com") })),
		))
		.await;
	let cookie = session_cookie(&verified);
	let devices = async |ip: &str, place: Option<(&str, &str)>| -> Device {
		let listed: Vec<Device> = body(
			app.send(located(
				"GET",
				"/auth/sessions",
				ip,
				place,
				Some(&cookie),
				None,
			))
			.await,
		)
		.await;
		assert_eq!(listed.len(), 1);
		listed.into_iter().next().unwrap()
	};

	let laptop = devices("203.0.113.9", lagos).await;
	assert_eq!(laptop.session.device, "Chrome on macOS");
	assert_eq!(laptop.browser.as_deref(), Some("Chrome"));
	assert_eq!(laptop.browser_version.as_deref(), Some("131.0.0.0"));
	assert_eq!(laptop.os.as_deref(), Some("macOS"));
	assert_eq!(laptop.kind, DeviceKind::Desktop);
	assert_eq!(laptop.ip_address.as_deref(), Some("203.0.113.9"));
	assert_eq!(
		laptop.place,
		Place::new(Some("Lagos"), Some("NG")),
		"the edge says where"
	);

	// Within the minute, a new address isn't noted yet.
	let zurich = Some(("Z\u{fc}rich", "CH"));
	let soon = devices("198.51.100.4", zurich).await;
	assert_eq!(soon.ip_address.as_deref(), Some("203.0.113.9"));

	// Once it's been a minute, the next request notes where it came from.
	let a_while_ago = async || {
		use leptoskit_db::Connection;

		// Only the sqlite tests run here.
		app.db
			.system("test: age a session")
			.execute(leptoskit_db::Statement {
				sql: "UPDATE auth_sessions SET last_seen_at = ?1".into(),
				args: vec![leptoskit_db::Value::Timestamp(
					leptoskit_db::now() - chrono::TimeDelta::minutes(2),
				)],
			})
			.await
			.unwrap();
	};
	a_while_ago().await;
	let moved = devices("198.51.100.4", zurich).await;
	assert_eq!(moved.ip_address.as_deref(), Some("198.51.100.4"));
	assert_eq!(moved.place, Place::new(Some("Z\u{fc}rich"), Some("CH")));

	// A browser that has updated shows its new version.
	a_while_ago().await;
	let mut updated = located(
		"GET",
		"/auth/sessions",
		"198.51.100.4",
		zurich,
		Some(&cookie),
		None,
	);
	updated.headers_mut().insert(
		header::USER_AGENT,
		CHROME_ON_MAC.replace("131.0", "132.0").parse().unwrap(),
	);
	let listed: Vec<Device> = body(app.send(updated).await).await;
	assert_eq!(listed[0].browser_version.as_deref(), Some("132.0.0.0"));
	assert_eq!(listed[0].place, moved.place, "the same address stays put");

	// An address the edge can't place clears the old place, so a city never
	// names an address it wasn't seen at.
	a_while_ago().await;
	let unplaced = devices("192.0.2.44", None).await;
	assert_eq!(unplaced.ip_address.as_deref(), Some("192.0.2.44"));
	assert_eq!(unplaced.place, None);
}

#[tokio::test]
async fn a_sign_in_from_a_new_device_on_a_new_network_is_emailed() {
	let app = app(|builder| {
		builder
			.dev_sign_in()
			.client_ip_header("CF-Connecting-IP")
			.locate(EdgeHeaders::cloudflare())
	})
	.await;
	// Signs Ada in from `ip`, in `place`, with the device cookie `device`
	// if the browser has one, and returns the device cookie it keeps.
	let sign_in = async |ip: &str, place: Option<(&str, &str)>, device: Option<&str>| {
		let cookie = device.map(|key| format!("__Host-device={key}"));
		let response = app
			.send(located(
				"POST",
				"/auth/dev/sign-in",
				ip,
				place,
				cookie.as_deref(),
				Some(json!({ "email": "ada@example.com" })),
			))
			.await;
		assert_eq!(response.status(), StatusCode::OK);
		set_cookies(&response)
			.into_iter()
			.find_map(|cookie| {
				let (pair, attributes) = cookie.split_once(';')?;
				let key = pair.strip_prefix("__Host-device=")?;
				assert!(attributes.contains("Max-Age=34560000"), "{attributes}");
				Some(key.to_owned())
			})
			.expect("a device cookie")
	};
	let notices = || {
		app.mailbox
			.messages()
			.into_iter()
			.filter(|mail| mail.subject.contains("New sign-in"))
			.collect::<Vec<_>>()
	};

	// The account's first sign-in is nobody's news.
	let laptop = sign_in("203.0.113.9", Some(("Lagos", "NG")), None).await;
	assert!(notices().is_empty());

	// The same browser keeps its key, wherever it goes.
	let again = sign_in("198.51.100.4", Some(("Z\u{fc}rich", "CH")), Some(&laptop)).await;
	assert_eq!(again, laptop);
	assert!(notices().is_empty());

	// A new browser, on a network or in a city the account has used, is
	// likely a new laptop at home or at work.
	let home = sign_in("203.0.113.77", None, None).await;
	assert_ne!(home, laptop, "a new browser gets its own key");
	sign_in("192.0.2.5", Some(("Z\u{fc}rich", "CH")), None).await;
	assert!(notices().is_empty());

	// A new browser on a new network is worth an email.
	sign_in("100.64.9.9", Some(("Paris", "FR")), None).await;
	let notices = notices();
	assert_eq!(notices.len(), 1);
	assert_eq!(notices[0].to, "ada@example.com");
	assert!(
		notices[0]
			.subject
			.ends_with("New sign-in from Chrome 131 on macOS"),
		"{}",
		notices[0].subject
	);
	assert!(
		notices[0].text.contains("near Paris, FR (100.64.9.9)"),
		"{}",
		notices[0].text
	);

	// An app can turn the email off.
	let quiet = self::app(|builder| {
		builder
			.dev_sign_in()
			.client_ip_header("CF-Connecting-IP")
			.new_sign_in_notices(false)
	})
	.await;

	for ip in ["203.0.113.9", "100.64.9.9"] {
		let response = quiet
			.send(located(
				"POST",
				"/auth/dev/sign-in",
				ip,
				None,
				None,
				Some(json!({ "email": "ada@example.com" })),
			))
			.await;
		assert_eq!(response.status(), StatusCode::OK);
	}

	assert!(quiet.mailbox.messages().is_empty());
}

#[tokio::test]
async fn a_native_app_is_known_by_its_name_and_agent() {
	let app = app(|builder| builder.client_ip_header("CF-Connecting-IP")).await;
	let from = |ip: &'static str| {
		move |builder: axum::http::request::Builder| builder.header("cf-connecting-ip", ip)
	};
	app.sign_in_native_with("ada@example.com", from("203.0.113.9"))
		.await;
	// The same app somewhere new.
	app.sign_in_native_with("ada@example.com", from("198.51.100.4"))
		.await;
	let notices = || {
		app.mailbox
			.messages()
			.into_iter()
			.filter(|mail| mail.subject.contains("New sign-in"))
			.count()
	};
	assert_eq!(notices(), 0);

	// A browser on yet another network is new.
	let sent = app
		.send(located(
			"POST",
			"/auth/email/send",
			"100.64.9.9",
			None,
			None,
			Some(json!({ "email": "ada@example.com" })),
		))
		.await;
	assert_eq!(sent.status(), StatusCode::NO_CONTENT);
	let verified = app
		.send(located(
			"POST",
			"/auth/email/verify",
			"100.64.9.9",
			None,
			None,
			Some(json!({ "email": "ada@example.com", "code": app.code("ada@example.com") })),
		))
		.await;
	assert_eq!(verified.status(), StatusCode::OK);
	assert_eq!(notices(), 1);
}

/// Every `Set-Cookie` a response sends, as `name=value`.
fn set_cookies(response: &Response) -> Vec<String> {
	response
		.headers()
		.get_all(header::SET_COOKIE)
		.iter()
		.map(|value| value.to_str().unwrap().to_owned())
		.collect()
}

fn session_cookie(response: &Response) -> String {
	set_cookies(response)
		.into_iter()
		.find(|cookie| cookie.starts_with("__Host-session="))
		.expect("a session cookie")
		.split(';')
		.next()
		.unwrap()
		.to_owned()
}

#[tokio::test]
async fn a_browser_turns_on_an_authenticator_and_needs_it_to_sign_in() {
	let app = app(|builder| builder).await;
	let cookie = app.sign_in("ada@example.com").await;
	let codes = browser_turns_on(&app, &cookie).await;
	let laptop = browser_second_step(&app, &codes).await;

	// The fresh session may make new codes and turn the authenticator off.
	let status: MfaStatus = body(app.call("GET", "/auth/mfa", None, Some(&laptop)).await).await;
	assert_eq!(
		status,
		MfaStatus {
			passkeys: 0,
			required: false,
			totp: true,
			recovery_codes: 9,
			password: false,
			default_factor: Some(Factor::Totp),
		}
	);
	let fresh = app
		.call("POST", "/auth/recovery-codes", None, Some(&laptop))
		.await;
	assert_eq!(fresh.status(), StatusCode::OK);
	let stepped_up = app
		.call(
			"POST",
			"/auth/step-up",
			Some(json!({ "code": codes[1] })),
			Some(&laptop),
		)
		.await;
	let stepped_up: ErrorResponse = body(stepped_up).await;
	assert_eq!(
		stepped_up.error, "invalid_code",
		"the old codes were replaced"
	);
	let off = app
		.call("POST", "/auth/totp/disable", None, Some(&laptop))
		.await;

	assert_eq!(off.status(), StatusCode::NO_CONTENT);
	let again: ErrorResponse = body(
		app.call("POST", "/auth/totp/disable", None, Some(&laptop))
			.await,
	)
	.await;
	assert_eq!(again.error, "not_enrolled");
}

/// Turns an authenticator on in the browser signed in with `cookie`, and
/// returns the recovery codes.
async fn browser_turns_on(app: &App, cookie: &str) -> Vec<String> {
	let cookie = cookie.to_owned();

	let status: MfaStatus = body(app.call("GET", "/auth/mfa", None, Some(&cookie)).await).await;
	assert_eq!(status, MfaStatus::default());
	// Without an authenticator there's nothing to back up, and an aal1
	// session hasn't stepped up.
	let refused = app
		.call("POST", "/auth/recovery-codes", None, Some(&cookie))
		.await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	let refused: ErrorResponse = body(refused).await;
	assert_eq!(refused.error, "step_up_required");

	let setup: TotpSetup = body(app.call("POST", "/auth/totp", None, Some(&cookie)).await).await;
	let wrong = app
		.call(
			"POST",
			"/auth/totp/confirm",
			Some(json!({ "code": "000000" })),
			Some(&cookie),
		)
		.await;
	assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
	let confirmed = app
		.call(
			"POST",
			"/auth/totp/confirm",
			Some(json!({ "code": totp(&setup.secret, 0) })),
			Some(&cookie),
		)
		.await;
	assert_eq!(confirmed.status(), StatusCode::OK);
	let elevated = session_cookie(&confirmed);
	assert_ne!(elevated, cookie, "the token rotates");
	let confirmed: TotpConfirmedResponse = body(confirmed).await;

	assert_eq!(confirmed.tokens, None);
	let codes = confirmed.recovery_codes.unwrap().codes;
	assert_eq!(codes.len(), 10);
	let stale: SessionResponse =
		body(app.call("GET", "/auth/session", None, Some(&cookie)).await).await;
	assert_eq!(stale.session, None);

	codes
}

/// Signs in again: the emailed code stops at the second step, which a
/// recovery code finishes. Returns the new session's cookie.
async fn browser_second_step(app: &App, codes: &[String]) -> String {
	// Signing in again stops at the second step, whose token stays in a
	// cookie the page's scripts can't read.
	app.call(
		"POST",
		"/auth/email/send",
		Some(json!({ "email": "ada@example.com" })),
		None,
	)
	.await;
	let verified = app
		.call(
			"POST",
			"/auth/email/verify",
			Some(json!({ "email": "ada@example.com", "code": app.code("ada@example.com") })),
			None,
		)
		.await;
	assert_eq!(verified.status(), StatusCode::OK);
	let pending = set_cookies(&verified);
	assert_eq!(pending.len(), 1, "{pending:?}");
	assert!(pending[0].starts_with("__Host-second-factor="));
	assert!(pending[0].contains("; Path=/; HttpOnly; SameSite=Lax; Max-Age="));
	assert!(pending[0].ends_with("; Secure"));

	let pending = pending[0].split(';').next().unwrap().to_owned();
	let VerifyResponse::SecondFactor(step) = body(verified).await else {
		panic!("the account has a second factor");
	};
	assert_eq!(
		step.second_factor.factors,
		[Factor::Totp, Factor::RecoveryCode]
	);
	assert_eq!(
		step.second_factor.token, None,
		"a browser's is in the cookie"
	);

	// A wrong code keeps the step's cookie for another try.
	let wrong = app
		.call(
			"POST",
			"/auth/second-factor",
			Some(json!({ "code": "000000" })),
			Some(&pending),
		)
		.await;
	assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
	assert_eq!(set_cookies(&wrong), [] as [String; 0]);
	let signed_in = app
		.call(
			"POST",
			"/auth/second-factor",
			Some(json!({ "code": codes[0] })),
			Some(&pending),
		)
		.await;
	assert_eq!(signed_in.status(), StatusCode::OK);
	let cookies = set_cookies(&signed_in);
	assert!(
		cookies.iter().any(|cookie| {
			cookie.starts_with("__Host-second-factor=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")
		}),
		"{cookies:?}"
	);
	let laptop = session_cookie(&signed_in);

	let signed_in: SignedInResponse = body(signed_in).await;
	assert!(signed_in.session.mfa_at.is_some());

	// The used step is gone, and so is its cookie.
	let again = app
		.call(
			"POST",
			"/auth/second-factor",
			Some(json!({ "code": codes[1] })),
			Some(&pending),
		)
		.await;
	let again: ErrorResponse = body(again).await;
	assert_eq!(again.error, "sign_in_expired");
	let missing = app
		.call(
			"POST",
			"/auth/second-factor",
			Some(json!({ "code": codes[1] })),
			None,
		)
		.await;
	assert_eq!(missing.status(), StatusCode::BAD_REQUEST);

	laptop
}

#[tokio::test]
async fn a_native_app_carries_the_second_step_and_steps_up_with_tokens() {
	let app = app(|builder| builder).await;
	let cookie = app.sign_in("ada@example.com").await;
	let setup: TotpSetup = body(app.call("POST", "/auth/totp", None, Some(&cookie)).await).await;
	let confirmed: TotpConfirmedResponse = body(
		app.call(
			"POST",
			"/auth/totp/confirm",
			Some(json!({ "code": totp(&setup.secret, 0) })),
			Some(&cookie),
		)
		.await,
	)
	.await;
	let codes = confirmed.recovery_codes.unwrap().codes;

	let native = |path: &str, body: Value, bearer: Option<&str>| {
		let mut builder = Request::builder()
			.method("POST")
			.uri(path)
			.header(header::CONTENT_TYPE, "application/json");

		if let Some(token) = bearer {
			builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
		}

		with_body(builder, Some(body))
	};
	app.send(native(
		"/auth/email/send",
		json!({ "email": "ada@example.com" }),
		None,
	))
	.await;
	let verified = app
		.send(native(
			"/auth/email/verify",
			json!({
				"email": "ada@example.com",
				"code": app.code("ada@example.com"),
				"transport": "bearer",
			}),
			None,
		))
		.await;
	assert!(set_cookies(&verified).is_empty(), "a native app has no jar");
	let VerifyResponse::SecondFactor(step) = body(verified).await else {
		panic!("the account has a second factor");
	};
	let token = step
		.second_factor
		.token
		.clone()
		.expect("a native app holds the token");
	assert!(!format!("{:?}", step.second_factor).contains(&token));

	let signed_in = app
		.send(native(
			"/auth/second-factor",
			json!({
				"code": codes[0],
				"token": token,
				"transport": "bearer",
				"device_name": "Ada's phone",
			}),
			None,
		))
		.await;
	assert_eq!(signed_in.status(), StatusCode::OK);
	assert_eq!(set_cookies(&signed_in), [] as [String; 0]);
	let signed_in: SignedInResponse = body(signed_in).await;
	assert_eq!(signed_in.session.device, "Ada's phone");
	let tokens = signed_in.tokens.expect("tokens");

	let stepped_up = app
		.send(native(
			"/auth/step-up",
			json!({ "code": codes[1] }),
			Some(&tokens.access_token),
		))
		.await;
	assert_eq!(stepped_up.status(), StatusCode::OK);
	let stepped_up: SignedInResponse = body(stepped_up).await;
	let rotated = stepped_up.tokens.expect("new tokens");
	assert_ne!(rotated.access_token, tokens.access_token);
	assert_ne!(rotated.refresh_token, tokens.refresh_token);
	let stale = app
		.send(native(
			"/auth/totp/disable",
			json!({}),
			Some(&tokens.access_token),
		))
		.await;
	assert_eq!(stale.status(), StatusCode::UNAUTHORIZED);

	let off = app
		.send(native(
			"/auth/totp/disable",
			json!({}),
			Some(&rotated.access_token),
		))
		.await;
	assert_eq!(off.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_session_that_must_set_up_two_step_reaches_only_that() {
	let app = app(|builder| builder.mfa(leptoskit_auth::MfaPolicy::required())).await;
	let cookie = app.sign_in("ada@example.com").await;

	// The app sees no one, and says why.
	let me = app.call("GET", "/me", None, Some(&cookie)).await;
	assert_eq!(me.status(), StatusCode::FORBIDDEN);
	assert_eq!(body::<ErrorResponse>(me).await.error, "mfa_required");
	let visible = app
		.call("GET", "/visible-sessions", None, Some(&cookie))
		.await;
	assert_eq!(text(visible).await, "0", "policies see no one");
	let devices = app.call("GET", "/auth/sessions", None, Some(&cookie)).await;
	assert_eq!(body::<ErrorResponse>(devices).await.error, "mfa_required");

	// It is still the person's session, and may set a factor up.
	let session: SessionResponse =
		body(app.call("GET", "/auth/session", None, Some(&cookie)).await).await;
	assert!(session.session.is_some());
	let status: MfaStatus = body(app.call("GET", "/auth/mfa", None, Some(&cookie)).await).await;
	assert!(status.required);
	assert!(!status.enrolled());
	let setup: TotpSetup = body(app.call("POST", "/auth/totp", None, Some(&cookie)).await).await;
	let confirmed = app
		.call(
			"POST",
			"/auth/totp/confirm",
			Some(json!({ "code": totp(&setup.secret, 0) })),
			Some(&cookie),
		)
		.await;

	assert_eq!(confirmed.status(), StatusCode::OK);
	let cookie = session_cookie(&confirmed);
	let me = app.call("GET", "/me", None, Some(&cookie)).await;
	assert_eq!(me.status(), StatusCode::OK);
}

/// Adds a passkey on `device` for the browser with `cookie`, and returns
/// the new cookie and the account's passkeys.
#[cfg(feature = "passkey")]
async fn register(
	app: &App,
	cookie: &str,
	device: &mut passkey::SoftPasskey,
) -> (String, Vec<leptoskit_auth::PasskeyInfo>) {
	let options = app
		.call("POST", "/auth/passkey/register/options", None, Some(cookie))
		.await;
	assert_eq!(options.status(), StatusCode::OK);
	let options: leptoskit_auth::CreationChallengeResponse = body(options).await;
	let added = app
		.call(
			"POST",
			"/auth/passkey/register",
			Some(json!({ "credential": device.register(&options), "name": "Laptop" })),
			Some(cookie),
		)
		.await;
	assert_eq!(added.status(), StatusCode::OK);
	let cookie = session_cookie(&added);
	let added: leptoskit_auth::PasskeyAddedResponse = body(added).await;
	assert_eq!(added.passkey.name, "Laptop");

	assert!(
		added.tokens.is_none(),
		"a browser's session stays in its cookie"
	);
	let listed: Vec<leptoskit_auth::PasskeyInfo> =
		body(app.call("GET", "/auth/passkeys", None, Some(&cookie)).await).await;
	assert_eq!(listed.len(), 1);
	(cookie, listed)
}

#[cfg(feature = "passkey")]
#[tokio::test]
async fn a_browser_signs_in_with_a_passkey_through_its_cookie() {
	let app = app(|builder| builder).await;
	let cookie = app.sign_in("ada@example.com").await;
	let mut device = passkey::SoftPasskey::new(ORIGIN);

	let (cookie, _) = register(&app, &cookie, &mut device).await;

	// What the browser's passkey manager hears: the passkeys there are, and
	// the name they show.
	let signals = app
		.call("GET", "/auth/passkeys/signals", None, Some(&cookie))
		.await;
	assert_eq!(signals.status(), StatusCode::OK);
	let signals: leptoskit_auth::PasskeySignals = body(signals).await;
	assert_eq!(signals.rp_id, "notes.example");
	assert_eq!(signals.credential_ids.len(), 1);
	assert_eq!(signals.name, "ada@example.com");
	assert_eq!(
		app.call("GET", "/auth/passkeys/signals", None, None)
			.await
			.status(),
		StatusCode::UNAUTHORIZED
	);

	// A passkey no account has is worth saying so about.
	let mut stranger = passkey::SoftPasskey::new(ORIGIN);
	let options: leptoskit_auth::CreationChallengeResponse = body(
		app.call(
			"POST",
			"/auth/passkey/register/options",
			None,
			Some(&cookie),
		)
		.await,
	)
	.await;
	stranger.register(&options);
	let started = app
		.call(
			"POST",
			"/auth/passkey/sign-in/options",
			Some(json!({})),
			None,
		)
		.await;
	let ceremony = set_cookies(&started)[0]
		.split(';')
		.next()
		.unwrap()
		.to_owned();
	let started: leptoskit_auth::PasskeyOptions = body(started).await;
	let unknown = app
		.call(
			"POST",
			"/auth/passkey/sign-in",
			Some(json!({ "credential": stranger.sign(&started.options) })),
			Some(&ceremony),
		)
		.await;
	assert_eq!(unknown.status(), StatusCode::NOT_FOUND);

	assert_eq!(
		body::<ErrorResponse>(unknown).await.error,
		"unknown_passkey"
	);

	// Signing in: the ceremony's token goes in an `HttpOnly` cookie, never
	// the body, and goes once it's used.
	let started = app
		.call(
			"POST",
			"/auth/passkey/sign-in/options",
			Some(json!({})),
			None,
		)
		.await;
	let set = set_cookies(&started);
	assert!(set[0].starts_with("__Host-passkey="), "{set:?}");
	assert!(set[0].contains("HttpOnly"));
	let ceremony = set[0].split(';').next().unwrap().to_owned();
	let started: leptoskit_auth::PasskeyOptions = body(started).await;
	assert!(started.token.is_none());
	let signed_in = app
		.call(
			"POST",
			"/auth/passkey/sign-in",
			Some(json!({ "credential": device.sign(&started.options) })),
			Some(&ceremony),
		)
		.await;

	assert_eq!(signed_in.status(), StatusCode::OK);
	let set = set_cookies(&signed_in);
	assert!(
		set.iter()
			.any(|cookie| cookie.starts_with("__Host-session="))
	);
	assert!(
		set.iter()
			.any(|cookie| cookie.starts_with("__Host-passkey=;"))
	);

	// Without the cookie there's nothing to finish.
	let started: leptoskit_auth::PasskeyOptions = body(
		app.call(
			"POST",
			"/auth/passkey/sign-in/options",
			Some(json!({})),
			None,
		)
		.await,
	)
	.await;
	let refused = app
		.call(
			"POST",
			"/auth/passkey/sign-in",
			Some(json!({ "credential": device.sign(&started.options) })),
			None,
		)
		.await;
	assert_eq!(body::<ErrorResponse>(refused).await.error, "passkey_failed");
}

#[cfg(feature = "passkey")]
#[tokio::test]
async fn passkeys_answer_the_second_step_step_up_and_management_over_http() {
	let app = app(|builder| builder).await;
	let cookie = app.sign_in("ada@example.com").await;
	let mut device = passkey::SoftPasskey::new(ORIGIN);
	let (_, listed) = register(&app, &cookie, &mut device).await;

	// A native app gets its ceremony token in the body.
	let native = app
		.send(with_body(
			Request::post("/auth/passkey/sign-in/options")
				.header(header::CONTENT_TYPE, "application/json"),
			Some(json!({ "transport": "bearer" })),
		))
		.await;
	assert_eq!(set_cookies(&native), [] as [String; 0]);
	let native: leptoskit_auth::PasskeyOptions = body(native).await;
	let signed_in = app
		.send(with_body(
			Request::post("/auth/passkey/sign-in").header(header::CONTENT_TYPE, "application/json"),
			Some(json!({
				"credential": device.sign(&native.options),
				"token": native.token,
				"transport": "bearer",
				"device_name": "Ada's phone",
			})),
		))
		.await;
	let signed_in: SignedInResponse = body(signed_in).await;
	assert!(signed_in.tokens.is_some());
	assert_eq!(signed_in.session.device, "Ada's phone");

	// The second step through the browser's cookie.
	let emailed = app
		.call(
			"POST",
			"/auth/email/send",
			Some(json!({ "email": "ada@example.com" })),
			None,
		)
		.await;
	assert_eq!(emailed.status(), StatusCode::NO_CONTENT);
	let verified = app
		.call(
			"POST",
			"/auth/email/verify",
			Some(json!({ "email": "ada@example.com", "code": app.code("ada@example.com") })),
			None,
		)
		.await;
	let step = set_cookies(&verified)[0]
		.split(';')
		.next()
		.unwrap()
		.to_owned();
	let options: leptoskit_auth::PasskeyOptions = body(
		app.call(
			"POST",
			"/auth/passkey/second-factor/options",
			Some(json!({})),
			Some(&step),
		)
		.await,
	)
	.await;
	let finished = app
		.call(
			"POST",
			"/auth/passkey/second-factor",
			Some(json!({ "credential": device.sign(&options.options) })),
			Some(&step),
		)
		.await;
	assert_eq!(finished.status(), StatusCode::OK);
	let cookie = session_cookie(&finished);

	// Step-up, renaming, and removing.
	let options: leptoskit_auth::PasskeyOptions = body(
		app.call("POST", "/auth/passkey/step-up/options", None, Some(&cookie))
			.await,
	)
	.await;
	let stepped = app
		.call(
			"POST",
			"/auth/passkey/step-up",
			Some(json!({ "credential": device.sign(&options.options) })),
			Some(&cookie),
		)
		.await;
	assert_eq!(stepped.status(), StatusCode::OK);
	let cookie = session_cookie(&stepped);
	let renamed = app
		.call(
			"POST",
			"/auth/passkeys/rename",
			Some(json!({ "id": listed[0].id, "name": "Phone" })),
			Some(&cookie),
		)
		.await;
	assert_eq!(renamed.status(), StatusCode::NO_CONTENT);
	let removed = app
		.call(
			"POST",
			"/auth/passkeys/remove",
			Some(json!({ "id": listed[0].id })),
			Some(&cookie),
		)
		.await;
	assert_eq!(removed.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn plain_http_names_its_cookies_without_the_host_prefix() {
	let db = leptoskit_db::testing::sqlite().await;
	let mailbox = Mailbox::new();
	let auth = Auth::builder(&db, Keys::single("test", [3; 32]))
		.mailer(mailbox.clone())
		.origin("http://localhost:3000")
		.build()
		.unwrap();
	let router = auth.router::<()>().layer(auth.layer());
	let call = |path: &str, body: Option<Value>, cookie: Option<String>| {
		let mut builder = Request::builder()
			.method("POST")
			.uri(path)
			.header(header::ORIGIN, "http://localhost:3000")
			.header(header::CONTENT_TYPE, "application/json");

		if let Some(cookie) = &cookie {
			builder = builder.header(header::COOKIE, cookie.clone());
		}

		let request = builder
			.body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
			.unwrap();
		let router = router.clone();
		async move { router.oneshot(request).await.unwrap() }
	};

	let sent = call(
		"/auth/email/send",
		Some(json!({ "email": "ada@example.com" })),
		None,
	)
	.await;
	assert_eq!(sent.status(), StatusCode::NO_CONTENT);
	let mail = mailbox.latest_to("ada@example.com").unwrap();
	let code = mail.subject.rsplit(' ').next().unwrap().to_owned();
	let verified = call(
		"/auth/email/verify",
		Some(json!({ "email": "ada@example.com", "code": code })),
		None,
	)
	.await;
	let cookies = set_cookies(&verified);
	assert!(cookies[0].starts_with("session="), "{cookies:?}");
	let cookie = cookies[0].split(';').next().unwrap().to_owned();

	// Turning on an authenticator, then signing in again, names the second
	// step's cookie without the host prefix too.
	let setup: TotpSetup = body(call("/auth/totp", None, Some(cookie.clone())).await).await;
	let confirmed = call(
		"/auth/totp/confirm",
		Some(json!({ "code": totp(&setup.secret, 0) })),
		Some(cookie),
	)
	.await;
	assert_eq!(confirmed.status(), StatusCode::OK);
	let sent = call(
		"/auth/email/send",
		Some(json!({ "email": "ada@example.com" })),
		None,
	)
	.await;
	assert_eq!(sent.status(), StatusCode::NO_CONTENT);
	let mail = mailbox.latest_to("ada@example.com").unwrap();
	let code = mail.subject.rsplit(' ').next().unwrap().to_owned();
	let verified = call(
		"/auth/email/verify",
		Some(json!({ "email": "ada@example.com", "code": code })),
		None,
	)
	.await;

	let pending = set_cookies(&verified);
	assert!(pending[0].starts_with("second-factor="), "{pending:?}");

	#[cfg(feature = "passkey")]
	{
		let started = call("/auth/passkey/sign-in/options", Some(json!({})), None).await;
		assert_eq!(started.status(), StatusCode::OK);
		let cookies = set_cookies(&started);
		assert!(cookies[0].starts_with("passkey="), "{cookies:?}");
	}
}

#[cfg(feature = "oauth")]
#[tokio::test]
async fn plain_http_names_the_provider_cookie_without_the_prefix() {
	let db = leptoskit_db::testing::sqlite().await;
	let auth = Auth::builder(&db, Keys::single("test", [3; 32]))
		.mailer(Mailbox::new())
		.origin("http://localhost:3000")
		.provider(leptoskit_auth::Provider::github("client", "secret"))
		.build()
		.unwrap();
	let router = auth.router::<()>().layer(auth.layer());
	let response = router
		.oneshot(
			Request::post("/auth/oauth/start")
				.header(header::ORIGIN, "http://localhost:3000")
				.header(header::CONTENT_TYPE, "application/json")
				.body(Body::from(json!({ "provider": "github" }).to_string()))
				.unwrap(),
		)
		.await
		.unwrap();

	assert_eq!(response.status(), StatusCode::OK);
	let cookies = set_cookies(&response);
	assert!(cookies[0].starts_with("provider="), "{cookies:?}");
}

#[cfg(feature = "oauth")]
#[tokio::test]
async fn a_provider_start_carries_the_apps_prompt() {
	let db = leptoskit_db::testing::sqlite().await;
	let auth = Auth::builder(&db, Keys::single("test", [3; 32]))
		.mailer(Mailbox::new())
		.origin("http://localhost:3000")
		.provider(leptoskit_auth::Provider::github("client", "secret"))
		.build()
		.unwrap();
	let router = auth.router::<()>().layer(auth.layer());
	let start = |body: Value| {
		let router = router.clone();
		async move {
			let response = router
				.oneshot(
					Request::post("/auth/oauth/start")
						.header(header::ORIGIN, "http://localhost:3000")
						.header(header::CONTENT_TYPE, "application/json")
						.body(Body::from(body.to_string()))
						.unwrap(),
				)
				.await
				.unwrap();
			assert_eq!(response.status(), StatusCode::OK);
			let bytes = response.into_body().collect().await.unwrap().to_bytes();
			let redirect: Value = serde_json::from_slice(&bytes).unwrap();
			let url = url::Url::parse(redirect["url"].as_str().unwrap()).unwrap();
			url.query_pairs()
				.filter(|(key, _)| key == "prompt")
				.map(|(_, value)| value.into_owned())
				.collect::<Vec<_>>()
		}
	};

	assert_eq!(
		start(json!({ "provider": "github", "prompt": "login" })).await,
		["login"]
	);
	assert_eq!(
		start(json!({ "provider": "github" })).await,
		Vec::<String>::new()
	);
}

#[cfg(feature = "solana")]
#[tokio::test]
async fn plain_http_names_the_wallet_cookie_without_the_prefix() {
	let db = leptoskit_db::testing::sqlite().await;
	let auth = Auth::builder(&db, Keys::single("test", [3; 32]))
		.mailer(Mailbox::new())
		.origin("http://localhost:3000")
		.solana(leptoskit_auth::SolanaOptions {
			sign_in: true,
			..leptoskit_auth::SolanaOptions::default()
		})
		.build()
		.unwrap();
	let router = auth.router::<()>().layer(auth.layer());
	let response = router
		.oneshot(
			Request::post("/auth/wallets/sign-in/options")
				.header(header::ORIGIN, "http://localhost:3000")
				.header(header::CONTENT_TYPE, "application/json")
				.body(Body::from("{}"))
				.unwrap(),
		)
		.await
		.unwrap();

	assert_eq!(response.status(), StatusCode::OK);
	let cookies = set_cookies(&response);
	assert!(cookies[0].starts_with("wallet="), "{cookies:?}");
}

#[tokio::test]
async fn a_delegated_request_is_the_granting_persons_from_any_site() {
	let db = leptoskit_db::testing::sqlite().await;
	let auth = Auth::builder(&db, Keys::single("test", [3; 32]))
		.mailer(Mailbox::new())
		.origin(ORIGIN)
		.build()
		.unwrap();
	let me = SignedIn {
		account: leptoskit_db::Id::new(),
		session: leptoskit_db::Id::new(),
		aal: leptoskit_auth::Aal::One,
		authenticated_at: leptoskit_db::now(),
		mfa_at: None,
	};
	let delegation = leptoskit_auth::Delegation {
		signed_in: Some(me.clone()),
		client_id: "partner".into(),
		scopes: vec!["posts:read".into()],
		grant_id: Some("family-1".into()),
	};
	let router = Router::new()
		.route(
			"/me",
			post(
				|me: SignedIn,
				 request: RequestInfo,
				 Extension(current): Extension<leptoskit_auth::CurrentSession>,
				 Extension(db): Extension<Db>| {
					async move {
						let delegation = current.delegation.unwrap();
						assert!(db.context().is_some());
						assert_eq!(request.transport, leptoskit_auth::Transport::Bearer);
						format!("{} {}", me.account, delegation.client_id)
					}
				},
			),
		)
		.layer(auth.layer())
		.layer(axum::middleware::map_request(
			move |mut request: Request<Body>| {
				let delegation = delegation.clone();
				async move {
					request.extensions_mut().insert(delegation);
					request
				}
			},
		));
	let response = router
		.oneshot(
			Request::post("/me")
				.header(header::ORIGIN, "https://partner.example")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();

	assert_eq!(response.status(), StatusCode::OK);
	assert_eq!(text(response).await, format!("{} partner", me.account));

	// An app acting as itself signs no one in: the route that needs a
	// person refuses it, and one that doesn't sees the app.
	let machine = leptoskit_auth::Delegation {
		signed_in: None,
		client_id: "worker".into(),
		scopes: vec!["posts:read".into()],
		grant_id: None,
	};
	let router = Router::new()
		.route(
			"/me",
			post(|me: SignedIn| async move { me.account.to_string() }),
		)
		.route(
			"/app",
			post(
				|me: Option<SignedIn>,
				 Extension(current): Extension<leptoskit_auth::CurrentSession>| {
					async move {
						assert!(me.is_none());
						current.delegation.unwrap().client_id
					}
				},
			),
		)
		.layer(auth.layer())
		.layer(axum::middleware::map_request(
			move |mut request: Request<Body>| {
				let machine = machine.clone();
				async move {
					request.extensions_mut().insert(machine);
					request
				}
			},
		));
	let post_to = |path: &'static str| {
		Request::post(path)
			.header(header::ORIGIN, "https://partner.example")
			.body(Body::empty())
			.unwrap()
	};
	let refused = router.clone().oneshot(post_to("/me")).await.unwrap();
	assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
	let app = router.oneshot(post_to("/app")).await.unwrap();
	assert_eq!(app.status(), StatusCode::OK);
	assert_eq!(text(app).await, "worker");
}

/// Puts every session's sign-in, and any step-up, `minutes` in the past.
async fn age_sign_ins(db: &Db, minutes: i64) {
	use leptoskit_db::Connection;

	db.system("test: age sign-ins")
		.execute(leptoskit_db::Statement {
			sql: "UPDATE auth_sessions SET authenticated_at = ?1, mfa_at = CASE WHEN mfa_at IS \
			      NULL THEN NULL ELSE ?1 END"
				.into(),
			args: vec![leptoskit_db::Value::Timestamp(
				leptoskit_db::now() - chrono::TimeDelta::minutes(minutes),
			)],
		})
		.await
		.unwrap();
}

/// Keeps the account of `keep@example.com`, as an app keeps the last owner
/// of a team until someone else owns it.
struct KeepOne;

impl leptoskit_auth::OnDeleteAccount for KeepOne {
	async fn on_delete_account(
		tx: &leptoskit_db::Tx,
		account: leptoskit_db::Id<Account>,
	) -> leptoskit_auth::Result<()> {
		let address = EmailAddress::query()
			.filter(|email| email.account_id.eq(account))
			.first(tx)
			.await?
			.map(|email| email.address.to_string());

		if address.as_deref() == Some("keep@example.com") {
			return Err(leptoskit_auth::AuthError::delete_refused(
				"hand your teams to someone else first",
			));
		}

		Ok(())
	}
}

#[tokio::test]
async fn people_delete_their_own_account_once_they_prove_its_them() {
	let app = app(leptoskit_auth::AuthBuilder::on_delete_account::<KeepOne>).await;
	let delete = async |cookie: &str| {
		app.call("POST", "/auth/account/delete", None, Some(cookie))
			.await
	};
	let laptop = app.sign_in("ada@example.com").await;
	let phone = app.sign_in("ada@example.com").await;
	let bob = app.sign_in("bob@example.com").await;

	// A sign-in from an hour ago isn't proof enough.
	age_sign_ins(&app.db, 60).await;
	let stale = delete(&laptop).await;
	assert_eq!(stale.status(), StatusCode::FORBIDDEN);
	let stale: ErrorResponse = body(stale).await;
	assert_eq!(stale.error, "reauthenticate");

	// One from just now is.
	let fresh = app.sign_in("ada@example.com").await;
	let deleted = delete(&fresh).await;
	assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
	assert!(
		set_cookies(&deleted)
			.iter()
			.any(|cookie| cookie.starts_with("__Host-session=;") && cookie.contains("Max-Age=0")),
		"{:?}",
		set_cookies(&deleted)
	);
	for (cookie, status) in [
		(&laptop, StatusCode::UNAUTHORIZED),
		(&phone, StatusCode::UNAUTHORIZED),
		(&fresh, StatusCode::UNAUTHORIZED),
		(&bob, StatusCode::OK),
	] {
		assert_eq!(
			app.call("GET", "/me", None, Some(cookie)).await.status(),
			status
		);
	}

	// Its methods and history went with it; one entry says it went.
	let system = app.db.system("test");
	assert_eq!(Account::query().count(&system).await.unwrap(), 1);
	assert_eq!(EmailAddress::query().count(&system).await.unwrap(), 1);
	let deleted = Event::query()
		.filter(|event| event.kind.eq(EventKind::AccountDeleted))
		.all(&system)
		.await
		.unwrap();
	assert_eq!(deleted.len(), 1);
	assert_eq!(deleted[0].account_id, None);
	assert_eq!(
		Event::query()
			.filter(|event| event.kind.eq(EventKind::SignedIn))
			.count(&system)
			.await
			.unwrap(),
		1,
		"only Bob's sign-in is left"
	);
	let goodbye = app.mailbox.latest_to("ada@example.com").unwrap();

	assert!(
		goodbye.subject.ends_with("Your account was deleted"),
		"{}",
		goodbye.subject
	);

	// The app can say no, and nothing goes.
	let keep = app.sign_in("keep@example.com").await;
	let refused = delete(&keep).await;
	assert_eq!(refused.status(), StatusCode::CONFLICT);
	let refused: ErrorResponse = body(refused).await;
	assert_eq!(refused.error, "delete_refused");
	assert_eq!(refused.message, "hand your teams to someone else first");
	assert_eq!(
		app.call("GET", "/me", None, Some(&keep)).await.status(),
		StatusCode::OK
	);

	// Signing up again starts afresh.
	let again = app.sign_in("ada@example.com").await;
	let history: Vec<Activity> =
		body(app.call("GET", "/auth/activity", None, Some(&again)).await).await;
	let kinds = history.iter().map(|entry| entry.kind).collect::<Vec<_>>();
	assert_eq!(kinds, [EventKind::SignedIn, EventKind::SignedUp]);
}

#[tokio::test]
async fn an_account_with_a_second_factor_steps_up_to_delete_itself() {
	let app = app(|builder| builder).await;
	let cookie = app.sign_in("ada@example.com").await;
	let codes = browser_turns_on(&app, &cookie).await;
	let laptop = browser_second_step(&app, &codes).await;

	// Signing in with two steps a while ago isn't enough.
	age_sign_ins(&app.db, 60).await;
	let refused = app
		.call("POST", "/auth/account/delete", None, Some(&laptop))
		.await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	let refused: ErrorResponse = body(refused).await;
	assert_eq!(refused.error, "step_up_required");

	let stepped_up = app
		.call(
			"POST",
			"/auth/step-up",
			Some(json!({ "code": codes[2] })),
			Some(&laptop),
		)
		.await;
	assert_eq!(stepped_up.status(), StatusCode::OK);
	let laptop = session_cookie(&stepped_up);
	let deleted = app
		.call("POST", "/auth/account/delete", None, Some(&laptop))
		.await;
	assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
	assert_eq!(
		Account::query()
			.count(&app.db.system("test"))
			.await
			.unwrap(),
		0
	);
}

#[tokio::test]
async fn an_app_can_keep_people_from_deleting_their_own_account() {
	let app = app(|builder| builder.account_deletion(false)).await;
	let cookie = app.sign_in("ada@example.com").await;
	let refused = app
		.call("POST", "/auth/account/delete", None, Some(&cookie))
		.await;
	assert_eq!(refused.status(), StatusCode::NOT_IMPLEMENTED);
	let refused: ErrorResponse = body(refused).await;
	assert_eq!(refused.error, "unsupported");
	assert_eq!(
		app.call("GET", "/me", None, Some(&cookie)).await.status(),
		StatusCode::OK
	);

	// Nobody signed in deletes nothing.
	let anonymous = app.call("POST", "/auth/account/delete", None, None).await;
	assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn recent_activity_says_what_happened_and_from_where() {
	let app = app(|builder| {
		builder
			.dev_sign_in()
			.client_ip_header("CF-Connecting-IP")
			.locate(EdgeHeaders::cloudflare())
	})
	.await;
	let sign_in = async |ip: &str, place: Option<(&str, &str)>| {
		let response = app
			.send(located(
				"POST",
				"/auth/dev/sign-in",
				ip,
				place,
				None,
				Some(json!({ "email": "ada@example.com" })),
			))
			.await;
		assert_eq!(response.status(), StatusCode::OK);
		session_cookie(&response)
	};
	let activity = async |cookie: &str, query: &str| -> Vec<Activity> {
		let response = app
			.call("GET", &format!("/auth/activity{query}"), None, Some(cookie))
			.await;
		assert_eq!(response.status(), StatusCode::OK);
		body(response).await
	};

	let laptop = sign_in("203.0.113.9", Some(("Lagos", "NG"))).await;
	sign_in("198.51.100.4", None).await;
	let bob = app.sign_in("bob@example.com").await;

	// Newest first: two sign-ins, and the sign-up that came with the first.
	let listed = activity(&laptop, "").await;
	let kinds = listed.iter().map(|entry| entry.kind).collect::<Vec<_>>();
	assert_eq!(
		kinds,
		[
			EventKind::SignedIn,
			EventKind::SignedIn,
			EventKind::SignedUp
		]
	);
	assert_eq!(listed[0].ip_address.as_deref(), Some("198.51.100.4"));
	assert_eq!(listed[0].place, None);
	let first = &listed[1];
	assert_eq!(first.browser.as_deref(), Some("Chrome"));
	assert_eq!(first.browser_version.as_deref(), Some("131.0.0.0"));

	assert_eq!(first.os.as_deref(), Some("macOS"));
	assert_eq!(first.ip_address.as_deref(), Some("203.0.113.9"));
	assert_eq!(first.place, Place::new(Some("Lagos"), Some("NG")));
	assert!(listed[0].at >= first.at);

	// Each person sees only their own.
	let bobs = activity(&bob, "").await;
	assert_eq!(bobs.len(), 2);
	let response = app
		.call(
			"GET",
			&format!("/auth/activity?before={}", listed[0].id),
			None,
			Some(&bob),
		)
		.await;
	assert_eq!(response.status(), StatusCode::NOT_FOUND);
	assert_eq!(
		app.call("GET", "/auth/activity", None, None).await.status(),
		StatusCode::UNAUTHORIZED
	);

	// Fifty at a time, then the ones before the last.
	let me: leptoskit_db::Id<Account> = text(app.call("GET", "/me", None, Some(&laptop)).await)
		.await
		.parse()
		.unwrap();
	let system = app.db.system("test");

	for _ in 0..55 {
		use leptoskit_db::Connection;

		// The tables' own writes are the crate's, so the test writes SQL.
		system
			.execute(leptoskit_db::Statement {
				sql: "INSERT INTO auth_events (id, account_id, kind, created_at) VALUES (?1, ?2, \
				      'code_sent', ?3)"
					.into(),
				args: vec![
					leptoskit_db::Value::Uuid(leptoskit_db::Id::<Event>::new().uuid()),
					leptoskit_db::Value::Uuid(me.uuid()),
					leptoskit_db::Value::Timestamp(leptoskit_db::now()),
				],
			})
			.await
			.unwrap();
	}

	let page = activity(&laptop, "").await;
	assert_eq!(page.len(), 50);
	assert!(page.iter().all(|entry| entry.kind == EventKind::CodeSent));
	let rest = activity(&laptop, &format!("?before={}", page[49].id)).await;
	let kinds = rest.iter().map(|entry| entry.kind).collect::<Vec<_>>();
	assert_eq!(kinds.len(), 8);
	assert_eq!(
		kinds[5..],
		[
			EventKind::SignedIn,
			EventKind::SignedIn,
			EventKind::SignedUp
		]
	);

	assert!(page.iter().chain(&rest).all(|entry| {
		page.iter()
			.chain(&rest)
			.filter(|other| other.id == entry.id)
			.count() == 1
	}));
}

#[cfg(feature = "rpc")]
#[tokio::test]
async fn delegated_rpc_callers_do_not_collide_on_nil_session() {
	use leptoskit_rpc::Identify;

	let db = leptoskit_db::testing::sqlite().await;
	let auth = Auth::builder(&db, Keys::single("test", [9; 32]))
		.origin(ORIGIN)
		.mailer(Mailbox::new())
		.build()
		.unwrap();

	let nil_session = leptoskit_db::Id::parse("00000000-0000-0000-0000-000000000000").unwrap();
	let ada = SignedIn {
		account: leptoskit_db::Id::new(),
		session: nil_session,
		aal: leptoskit_auth::Aal::One,
		authenticated_at: leptoskit_db::now(),
		mfa_at: None,
	};
	let bob = SignedIn {
		account: leptoskit_db::Id::new(),
		session: nil_session,
		aal: leptoskit_auth::Aal::One,
		authenticated_at: leptoskit_db::now(),
		mfa_at: None,
	};

	let caller_for = |signed_in: Option<SignedIn>, client_id: &str, grant_id: Option<&str>| {
		let auth = auth.clone();
		let delegation = leptoskit_auth::Delegation {
			signed_in,
			client_id: client_id.to_owned(),
			scopes: vec!["notes:read".to_owned()],
			grant_id: grant_id.map(str::to_owned),
		};
		async move {
			let identify_auth = auth.clone();
			let router = Router::new()
				.route(
					"/mcp",
					post(move |request: Request<Body>| {
						let identify_auth = identify_auth.clone();
						async move {
							let (parts, _) = request.into_parts();
							let identity = identify_auth.identify(&parts).await.unwrap();
							identity.caller.unwrap_or_default()
						}
					}),
				)
				.layer(auth.layer())
				.layer(axum::middleware::map_request(
					move |mut request: Request<Body>| {
						let delegation = delegation.clone();
						async move {
							request.extensions_mut().insert(delegation);
							request
						}
					},
				));
			let response = router
				.oneshot(Request::post("/mcp").body(Body::empty()).unwrap())
				.await
				.unwrap();
			assert_eq!(response.status(), StatusCode::OK);
			text(response).await
		}
	};

	let ada_caller = caller_for(Some(ada.clone()), "claude", Some("fam-ada")).await;
	let bob_caller = caller_for(Some(bob.clone()), "claude", Some("fam-bob")).await;
	assert_eq!(ada_caller, "delegation:fam-ada");
	assert_eq!(bob_caller, "delegation:fam-bob");
	assert_ne!(ada_caller, bob_caller);

	// Without grant_id, separate users still never collide on Uuid::nil().
	let ada_fallback = caller_for(Some(ada), "claude", None).await;
	let bob_fallback = caller_for(Some(bob), "claude", None).await;
	assert_ne!(ada_fallback, bob_fallback);
	assert_ne!(ada_fallback, nil_session.to_string());

	// Machine-to-machine tokens get an isolated client caller.
	let machine_caller = caller_for(None, "worker-1", None).await;
	assert_eq!(machine_caller, "client:worker-1");
}
