//! `Auth::from_config`: `[auth]` from `leptoskit.toml`, with its secrets
//! read from the environment, and email sent the way `[auth.mail]` says.
//!
//! One test, in its own process, because it sets environment variables.

#![cfg(all(
	feature = "axum",
	feature = "sqlite",
	feature = "smtp",
	feature = "webhook"
))]
#![allow(
	unsafe_code,
	reason = "tests set environment variables in their own process"
)]

use std::sync::Arc;
use std::sync::Mutex;

use axum::Router;
use axum::body::Body;
use axum::http::HeaderMap;
use axum::http::Request;
use axum::http::StatusCode;
use axum::routing::get;
use axum::routing::post;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::Hmac;
use hmac::Mac;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::Place;
use leptoskit_auth::RequestInfo;
use leptoskit_config::AuthConfig;
use leptoskit_config::AuthLocationHeaders;
use leptoskit_config::AuthMailConfig;
use leptoskit_config::LeptoskitConfig;
use serde_json::Value;
use sha2::Sha256;
use tower::ServiceExt;

const KEYS: &str = "test:BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";

fn config(auth: Option<AuthConfig>) -> LeptoskitConfig {
	let mut config = LeptoskitConfig::default();
	config.app.name = "notes".into();
	config.auth = auth;
	config
}

/// What a webhook receiver saw.
type Received = Arc<Mutex<Vec<(HeaderMap, String)>>>;

/// A webhook receiver on a free port, answering `status`.
async fn receiver(status: StatusCode) -> (String, Received) {
	let received = Received::default();
	let log = Arc::clone(&received);
	let app = Router::new().route(
		"/mail",
		post(move |headers: HeaderMap, body: String| {
			let log = Arc::clone(&log);
			async move {
				log.lock().unwrap().push((headers, body));
				status
			}
		}),
	);
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let address = listener.local_addr().unwrap();
	tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
	(format!("http://{address}/mail"), received)
}

#[tokio::test]
#[allow(
	clippy::too_many_lines,
	reason = "the one test in this process walks every way [auth] is configured"
)]
async fn auth_is_configured_from_leptoskit_toml() {
	let db = leptoskit_db::testing::sqlite().await;
	let request = RequestInfo::default();

	let missing = Auth::from_config(&db, &config(None)).unwrap_err();
	assert!(missing.to_string().contains("add an [auth] table"));

	let no_keys = Auth::from_config(
		&db,
		&config(Some(AuthConfig {
			keys_env: "LEPTOSKIT_AUTH_CONFIG_TEST_MISSING".into(),
			..AuthConfig::default()
		})),
	)
	.unwrap_err();
	assert!(
		no_keys
			.to_string()
			.contains("set LEPTOSKIT_AUTH_CONFIG_TEST_MISSING")
	);

	// A variable that is set, but isn't a key, names the variable and says
	// it's invalid.
	unsafe {
		std::env::set_var("LEPTOSKIT_AUTH_CONFIG_TEST_BAD_KEYS", "not a key");
	}
	let invalid = Auth::from_config(
		&db,
		&config(Some(AuthConfig {
			keys_env: "LEPTOSKIT_AUTH_CONFIG_TEST_BAD_KEYS".into(),
			..AuthConfig::default()
		})),
	)
	.unwrap_err();
	assert!(invalid.to_string().contains("is invalid"), "{invalid}");

	// SAFETY: this test is alone in its process, and nothing else reads the
	// environment while it runs.
	unsafe {
		std::env::set_var("LEPTOSKIT_AUTH_CONFIG_TEST_KEYS", KEYS);
		std::env::set_var("LEPTOSKIT_AUTH_CONFIG_TEST_SECRET", "whsec_c2VjcmV0");
		std::env::set_var("LEPTOSKIT_AUTH_CONFIG_TEST_SMTP", "smtp://127.0.0.1:1");
	}
	let auth_config = AuthConfig {
		keys_env: "LEPTOSKIT_AUTH_CONFIG_TEST_KEYS".into(),
		origin: Some("https://notes.example".into()),
		client_ip_header: Some("fly-client-ip".into()),
		location_headers: Some(AuthLocationHeaders::Vercel),
		..AuthConfig::default()
	};

	// Without a mailer, development keeps email in the mailbox.
	let auth = Auth::from_config(&db, &config(Some(auth_config.clone())))
		.unwrap()
		.build()
		.unwrap();
	assert_eq!(auth.app_name(), "notes");
	auth.send_email_code("ada@example.com", &request)
		.await
		.unwrap();
	let page = auth
		.router::<()>()
		.layer(auth.layer())
		.oneshot(
			Request::builder()
				.uri("/_leptoskit/mail")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(page.status(), StatusCode::OK);

	// The edge named says roughly where each request came from.
	let place = Router::new()
		.route(
			"/where",
			get(|request: RequestInfo| async move { format!("{:?}", request.place) }),
		)
		.layer(auth.layer())
		.oneshot(
			Request::builder()
				.uri("/where")
				.header("x-vercel-ip-city", "S%C3%A3o%20Paulo")
				.header("x-vercel-ip-country", "BR")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	let place = axum::body::to_bytes(place.into_body(), usize::MAX)
		.await
		.unwrap();
	assert_eq!(
		String::from_utf8_lossy(&place),
		format!("{:?}", Place::new(Some("S\u{e3}o Paulo"), Some("BR")))
	);

	// A webhook gets each email, signed.
	let (url, received) = receiver(StatusCode::NO_CONTENT).await;
	unsafe {
		std::env::set_var("LEPTOSKIT_AUTH_CONFIG_TEST_WEBHOOK", &url);
	}
	let webhook = AuthConfig {
		app_name: Some("Notes".into()),
		mail: AuthMailConfig {
			from: Some("Notes <hi@notes.example>".into()),
			webhook_url_env: Some("LEPTOSKIT_AUTH_CONFIG_TEST_WEBHOOK".into()),
			webhook_secret_env: Some("LEPTOSKIT_AUTH_CONFIG_TEST_SECRET".into()),
			..AuthMailConfig::default()
		},
		..auth_config.clone()
	};
	let auth = Auth::from_config(&db, &config(Some(webhook)))
		.unwrap()
		.build()
		.unwrap();
	auth.send_email_code("bob@example.com", &request)
		.await
		.unwrap();

	let (headers, body) = received.lock().unwrap().remove(0);
	let json: Value = serde_json::from_str(&body).unwrap();
	assert_eq!(json["type"], "email");
	assert_eq!(json["to"], "bob@example.com");
	assert_eq!(json["from"], "Notes <hi@notes.example>");
	assert!(
		json["subject"]
			.as_str()
			.unwrap()
			.starts_with("Your Notes sign-in code")
	);
	assert!(
		json["text"]
			.as_str()
			.unwrap()
			.contains("Enter this code to sign in to Notes")
	);
	assert!(json["html"].as_str().unwrap().starts_with("<!DOCTYPE html"));

	let header = |name: &str| headers[name].to_str().unwrap().to_owned();
	let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(b"secret").unwrap();

	mac.update(
		format!(
			"{}.{}.{body}",
			header("webhook-id"),
			header("webhook-timestamp")
		)
		.as_bytes(),
	);
	assert_eq!(
		header("webhook-signature"),
		format!("v1,{}", STANDARD.encode(mac.finalize().into_bytes()))
	);
	assert!(header("webhook-id").starts_with("msg_"));

	// A receiver that refuses is a failure to send.
	let (url, _) = receiver(StatusCode::SERVICE_UNAVAILABLE).await;
	unsafe {
		std::env::set_var("LEPTOSKIT_AUTH_CONFIG_TEST_WEBHOOK", &url);
	}
	let refusing = AuthConfig {
		mail: AuthMailConfig {
			webhook_url_env: Some("LEPTOSKIT_AUTH_CONFIG_TEST_WEBHOOK".into()),
			webhook_secret_env: Some("LEPTOSKIT_AUTH_CONFIG_TEST_SECRET".into()),
			..AuthMailConfig::default()
		},
		..auth_config.clone()
	};
	let auth = Auth::from_config(&db, &config(Some(refusing.clone())))
		.unwrap()
		.build()
		.unwrap();
	let failed = auth
		.send_email_code("eve@example.com", &request)
		.await
		.unwrap_err();
	assert!(
		matches!(&failed, AuthError::Mail(error) if error.to_string() == "the webhook answered 503 Service Unavailable"),
		"{failed}"
	);

	// One that can't be reached at all is too.
	unsafe {
		std::env::set_var(
			"LEPTOSKIT_AUTH_CONFIG_TEST_WEBHOOK",
			"http://127.0.0.1:9/mail",
		);
	}
	let auth = Auth::from_config(&db, &config(Some(refusing)))
		.unwrap()
		.build()
		.unwrap();
	let failed = auth
		.send_email_code("eve@example.com", &request)
		.await
		.unwrap_err();
	assert!(
		matches!(&failed, AuthError::Mail(error) if error.to_string().contains("the webhook failed")),
		"{failed}"
	);

	// Address rules.
	let ruled = AuthConfig {
		addresses: leptoskit_config::AuthAddressesConfig {
			block_disposable: true,
			..leptoskit_config::AuthAddressesConfig::default()
		},
		..auth_config.clone()
	};
	let auth = Auth::from_config(&db, &config(Some(ruled)))
		.unwrap()
		.build()
		.unwrap();
	assert!(matches!(
		auth.send_email_code("x@mailinator.com", &request).await,
		Err(AuthError::AddressNotAllowed(_))
	));

	// A bot check: Turnstile, with its secret from the environment and
	// its host from the origin.
	#[cfg(feature = "turnstile")]
	{
		use leptoskit_config::AuthHumanCheckConfig;
		use leptoskit_config::AuthHumanCheckKind;

		let turnstile = AuthConfig {
			human_check: Some(AuthHumanCheckConfig {
				kind: AuthHumanCheckKind::Turnstile,
				site_key: "0x4AAAAAAAsitekey".into(),
				secret_env: "LEPTOSKIT_AUTH_CONFIG_TEST_TURNSTILE".into(),
				native_apps: false,
			}),
			..auth_config.clone()
		};
		let missing = Auth::from_config(&db, &config(Some(turnstile.clone()))).unwrap_err();
		assert!(
			missing
				.to_string()
				.contains("LEPTOSKIT_AUTH_CONFIG_TEST_TURNSTILE"),
			"{missing}"
		);
		unsafe {
			std::env::set_var("LEPTOSKIT_AUTH_CONFIG_TEST_TURNSTILE", "secret");
		}
		let auth = Auth::from_config(&db, &config(Some(turnstile)))
			.unwrap()
			.build()
			.unwrap();
		assert_eq!(
			auth.human_challenge().map(|challenge| challenge.site_key),
			Some("0x4AAAAAAAsitekey".to_owned())
		);
		assert!(matches!(
			auth.send_email_code("ada@example.com", &request).await,
			Err(AuthError::NotHuman)
		));
	}

	// Organizations, with the app's own roles; without the feature,
	// asking for them says what to turn on.
	let organized = AuthConfig {
		organizations: Some(leptoskit_config::AuthOrganizationsConfig {
			roles: [("billing".to_owned(), vec!["billing:manage".to_owned()])].into(),
			..leptoskit_config::AuthOrganizationsConfig::default()
		}),
		..auth_config.clone()
	};

	#[cfg(feature = "organizations")]
	{
		let auth = Auth::from_config(&db, &config(Some(organized)))
			.unwrap()
			.build()
			.unwrap();
		assert!(auth.has_organizations());
	}

	#[cfg(not(feature = "organizations"))]
	{
		let error = Auth::from_config(&db, &config(Some(organized))).unwrap_err();
		assert!(
			error.to_string().contains("`organizations` feature"),
			"{error}"
		);
	}

	// SMTP is configured the same way.
	let smtp = AuthConfig {
		mail: AuthMailConfig {
			from: Some("Notes <hi@notes.example>".into()),
			smtp_url_env: Some("LEPTOSKIT_AUTH_CONFIG_TEST_SMTP".into()),
			..AuthMailConfig::default()
		},
		..auth_config
	};
	let auth = Auth::from_config(&db, &config(Some(smtp)))
		.unwrap()
		.build()
		.unwrap();
	let unreachable = auth
		.send_email_code("ada@example.com", &request)
		.await
		.unwrap_err();
	assert!(matches!(unreachable, AuthError::Mail(_)), "{unreachable}");
}
