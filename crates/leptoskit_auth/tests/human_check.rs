//! The bot check: Cloudflare Turnstile against a stand-in for its
//! `siteverify`, guarding emailed codes and password sign-ins, before rate
//! limits count them, and over the routes.

#![cfg(all(
	feature = "sqlite",
	feature = "axum",
	feature = "turnstile",
	feature = "password"
))]

use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::routing::post;
use http_body_util::BodyExt;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::HumanAction;
use leptoskit_auth::HumanAttempt;
use leptoskit_auth::HumanChallenge;
use leptoskit_auth::HumanCheck;
use leptoskit_auth::Keys;
use leptoskit_auth::Limit;
use leptoskit_auth::Limits;
use leptoskit_auth::Mailbox;
use leptoskit_auth::PasswordOptions;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::Turnstile;
use serde_json::Value;
use serde_json::json;
use tower::ServiceExt;

const ADA: &str = "ada@example.com";
const HOST: &str = "notes.example";

/// What the stand-in `siteverify` was sent.
type Asked = Arc<Mutex<Vec<Value>>>;

/// A stand-in for Turnstile's `siteverify`, answering by token:
/// `good:<action>` passes for that action on [`HOST`], `elsewhere` was made
/// on another site, `spent` was used before, and `down` fails.
async fn siteverify() -> (String, Asked) {
	let asked = Asked::default();
	let kept = Arc::clone(&asked);
	let app = Router::new().route(
		"/siteverify",
		post(move |Json(body): Json<Value>| {
			let kept = Arc::clone(&kept);
			async move {
				kept.lock().unwrap().push(body.clone());
				let token = body["response"].as_str().unwrap_or_default().to_owned();

				if token == "down" {
					return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({})));
				}

				let answer = match token.split_once(':') {
					Some(("good", action)) => {
						json!({ "success": true, "action": action, "hostname": HOST })
					}
					_ if token == "elsewhere" => {
						json!({ "success": true, "action": "send_code", "hostname": "evil.example" })
					}

					_ => json!({ "success": false, "error-codes": ["timeout-or-duplicate"] }),
				};

				(StatusCode::OK, Json(answer))
			}
		}),
	);
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let address = listener.local_addr().unwrap();
	tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
	(format!("http://{address}/siteverify"), asked)
}

fn turnstile(url: &str) -> Turnstile {
	Turnstile::new("site-key", "secret-key")
		.endpoint(url)
		.hostname(HOST)
}

fn request(proof: Option<&str>) -> RequestInfo {
	RequestInfo {
		ip: Some("203.0.113.9".parse().unwrap()),
		human_proof: proof.map(str::to_owned),
		..RequestInfo::default()
	}
}

async fn auth(check: Turnstile, mailbox: &Mailbox) -> Auth {
	let db = leptoskit_db::testing::sqlite().await;
	let one = Limit::new(1, Duration::from_secs(600));
	Auth::builder(&db, Keys::single("test", [7; 32]))
		.mailer(mailbox.clone())
		.origin(format!("https://{HOST}"))
		.passwords(PasswordOptions::default())
		.limits(Limits {
			code_per_address: one,
			..Limits::default()
		})
		.human_check(check)
		.build()
		.unwrap()
}

#[tokio::test]
async fn turnstile_passes_only_good_tokens_for_the_action_and_site() {
	let (url, asked) = siteverify().await;
	let check = turnstile(&url);
	let attempt = async |proof: Option<&str>, request: &RequestInfo| {
		check
			.check(&HumanAttempt {
				action: HumanAction::SendCode,
				proof,
				request,
			})
			.await
	};

	assert_eq!(
		check.challenge(),
		HumanChallenge {
			kind: "turnstile".to_owned(),
			site_key: "site-key".to_owned(),
		}
	);

	attempt(Some("good:send_code"), &request(None))
		.await
		.unwrap();
	assert_eq!(
		asked.lock().unwrap().pop().unwrap(),
		json!({ "secret": "secret-key", "response": "good:send_code", "remoteip": "203.0.113.9" })
	);

	for refused in [
		None,
		Some("good:password_sign_in"),
		Some("elsewhere"),
		Some("spent"),
		Some("down"),
	] {
		assert!(
			matches!(
				attempt(refused, &request(None)).await,
				Err(AuthError::NotHuman)
			),
			"{refused:?}"
		);
	}

	// A native app can't run the widget: it's refused unless the app lets
	// native apps through.
	let phone = RequestInfo {
		native_app: true,
		..request(None)
	};
	assert!(matches!(
		attempt(None, &phone).await,
		Err(AuthError::NotHuman)
	));
	let lenient = check.clone().native_apps(true);
	lenient
		.check(&HumanAttempt {
			action: HumanAction::PasswordSignIn,
			proof: None,
			request: &phone,
		})
		.await
		.unwrap();

	// Unreachable, it refuses rather than let every bot through.
	let nowhere = Turnstile::new("site-key", "secret-key").endpoint("http://127.0.0.1:9/");
	assert!(matches!(
		nowhere
			.check(&HumanAttempt {
				action: HumanAction::SendCode,
				proof: Some("good:send_code"),
				request: &request(None),
			})
			.await,
		Err(AuthError::NotHuman)
	));
}

#[tokio::test]
async fn codes_and_passwords_ask_before_rate_limits_count() {
	let (url, _) = siteverify().await;
	let mailbox = Mailbox::new();
	let auth = auth(turnstile(&url), &mailbox).await;

	assert_eq!(
		auth.human_challenge().map(|challenge| challenge.site_key),
		Some("site-key".to_owned())
	);

	// A bot's tries are refused before they count, so the person's one
	// try an address gets is still there.
	for proof in [None, Some("spent"), Some("good:password_sign_in")] {
		assert!(matches!(
			auth.send_email_code(ADA, &request(proof)).await,
			Err(AuthError::NotHuman)
		));
	}

	assert!(mailbox.latest_to(ADA).is_none());
	auth.send_email_code(ADA, &request(Some("good:send_code")))
		.await
		.unwrap();
	assert!(mailbox.latest_to(ADA).is_some());

	// A password is checked only after the bot check passes.
	assert!(matches!(
		auth.sign_in_with_password(ADA, "correct horse battery staple", &request(None))
			.await,
		Err(AuthError::NotHuman)
	));
	assert!(matches!(
		auth.sign_in_with_password(
			ADA,
			"correct horse battery staple",
			&request(Some("good:password_sign_in"))
		)
		.await,
		Err(AuthError::InvalidPassword)
	));
}

async fn call(router: &Router, method: &str, path: &str, headers: &[(&str, &str)]) -> (u16, Value) {
	let mut builder = Request::builder()
		.method(method)
		.uri(path)
		.header("origin", format!("https://{HOST}"))
		.header("content-type", "application/json");

	for (name, value) in headers {
		builder = builder.header(*name, *value);
	}

	let body = if method == "POST" {
		Body::from(json!({ "email": ADA }).to_string())
	} else {
		Body::empty()
	};

	let response = router
		.clone()
		.oneshot(builder.body(body).unwrap())
		.await
		.unwrap();
	let status = response.status().as_u16();
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	(
		status,
		serde_json::from_slice(&bytes).unwrap_or(Value::Null),
	)
}

#[tokio::test]
async fn the_routes_serve_the_challenge_and_read_the_proof() {
	let (url, _) = siteverify().await;
	let mailbox = Mailbox::new();
	let auth = auth(turnstile(&url).native_apps(true), &mailbox).await;
	let router = Router::new().merge(auth.router()).layer(auth.layer());

	assert_eq!(
		call(&router, "GET", "/auth/human-check", &[]).await,
		(200, json!({ "kind": "turnstile", "site_key": "site-key" }))
	);

	let (status, body) = call(&router, "POST", "/auth/email/send", &[]).await;
	assert_eq!((status, body["error"].as_str()), (403, Some("human_check")));

	let (status, _) = call(
		&router,
		"POST",
		"/auth/email/send",
		&[("leptoskit-human", "good:send_code")],
	)
	.await;
	assert_eq!(status, 204);

	// A native app says so, and this app lets them through.
	let mailbox = Mailbox::new();
	let auth = auth_without_limits(turnstile(&url).native_apps(true), &mailbox).await;
	let router = Router::new().merge(auth.router()).layer(auth.layer());
	let (status, _) = call(
		&router,
		"POST",
		"/auth/email/send",
		&[("leptoskit-client", "native")],
	)
	.await;
	assert_eq!(status, 204);

	// Without a bot check, there's nothing to serve.
	let db = leptoskit_db::testing::sqlite().await;
	let plain = Auth::builder(&db, Keys::single("test", [7; 32]))
		.mailer(Mailbox::new())
		.build()
		.unwrap();
	let router = Router::new().merge(plain.router()).layer(plain.layer());
	assert_eq!(call(&router, "GET", "/auth/human-check", &[]).await.0, 404);
}

async fn auth_without_limits(check: Turnstile, mailbox: &Mailbox) -> Auth {
	let db = leptoskit_db::testing::sqlite().await;
	Auth::builder(&db, Keys::single("test", [7; 32]))
		.mailer(mailbox.clone())
		.origin(format!("https://{HOST}"))
		.human_check(check)
		.build()
		.unwrap()
}
