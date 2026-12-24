//! Address rules: an allow list, a block list, throwaway domains, and
//! `+tag` subaddresses, wherever an address enters, and over the routes.

#![cfg(all(feature = "sqlite", feature = "axum"))]

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use leptoskit_auth::AddressRules;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::SignedIn;
use serde_json::Value;
use tower::ServiceExt;

async fn auth(rules: AddressRules, mailbox: &Mailbox) -> Auth {
	let db = leptoskit_db::testing::sqlite().await;
	Auth::builder(&db, Keys::single("test", [5; 32]))
		.mailer(mailbox.clone())
		.origin("https://notes.example")
		.addresses(rules)
		.build()
		.unwrap()
}

fn code(mailbox: &Mailbox, address: &str) -> String {
	let mail = mailbox.latest_to(address).unwrap();
	mail.subject.rsplit(' ').next().unwrap().to_owned()
}

async fn sign_in(auth: &Auth, mailbox: &Mailbox, address: &str) -> SignedIn {
	let request = RequestInfo::default();
	auth.send_email_code(address, &request).await.unwrap();
	auth.verify_email_code(address, &code(mailbox, address), &request)
		.await
		.unwrap()
		.signed_in()
		.unwrap()
		.signed_in()
}

fn refusal(result: Result<(), AuthError>) -> String {
	match result {
		Err(AuthError::AddressNotAllowed(message)) => message.to_owned(),
		other => panic!("expected address_not_allowed, got {other:?}"),
	}
}

#[tokio::test]
async fn codes_go_only_to_addresses_the_rules_allow() {
	let mailbox = Mailbox::new();
	let rules = AddressRules {
		allow: vec!["example.com".into(), "*.example.org".into()],
		block: vec!["mallory@example.com".into()],
		block_disposable: true,
		block_subaddresses: true,
	};
	let auth = auth(rules, &mailbox).await;
	let request = RequestInfo::default();

	for allowed in ["ada@example.com", "grace@eu.example.org"] {
		auth.send_email_code(allowed, &request).await.unwrap();
		assert!(mailbox.latest_to(allowed).is_some(), "{allowed}");
	}

	for (refused, says) in [
		("eve@elsewhere.example", "can't be used here"),
		("mallory@example.com", "can't be used here"),
		("ada+trial@example.com", "without the part after the +"),
	] {
		let message = refusal(auth.send_email_code(refused, &request).await);
		assert!(message.contains(says), "{refused}: {message}");
		assert!(mailbox.latest_to(refused).is_none(), "{refused}");
	}

	// Throwaway domains are refused even when the allow list would let
	// them in.
	let mailbox = Mailbox::new();
	let auth = self::auth(
		AddressRules {
			allow: vec!["*.mailinator.com".into(), "example.com".into()],
			block_disposable: true,
			..AddressRules::default()
		},
		&mailbox,
	)
	.await;
	let message = refusal(
		auth.send_email_code("x@inbox.mailinator.com", &request)
			.await,
	);
	assert!(message.contains("throwaway"), "{message}");

	// Nor can a signed-in person add one.
	let me = sign_in(&auth, &mailbox, "ada@example.com").await;
	refusal(auth.add_email(&me, "ada@mailinator.com", &request).await);
}

#[tokio::test]
async fn the_routes_say_why_an_address_is_refused() {
	let mailbox = Mailbox::new();
	let auth = auth(
		AddressRules {
			block_disposable: true,
			..AddressRules::default()
		},
		&mailbox,
	)
	.await;
	let router = Router::new().merge(auth.router()).layer(auth.layer());
	let response = router
		.oneshot(
			Request::post("/auth/email/send")
				.header("origin", "https://notes.example")
				.header("content-type", "application/json")
				.body(Body::from(r#"{"email":"x@mailinator.com"}"#))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(response.status().as_u16(), 403);
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	let body: Value = serde_json::from_slice(&bytes).unwrap();
	assert_eq!(body["error"], "address_not_allowed");

	assert!(
		body["message"].as_str().unwrap().contains("throwaway"),
		"{body}"
	);
}
