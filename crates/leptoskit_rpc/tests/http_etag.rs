//! Cacheable `GET` RPC queries, weak content-derived `ETag`, `If-None-Match`
//! -> `304 Not Modified`, LKW binary wire `?w=` queries, and method gating
//! (`GET` allowed only on `Kind::Query`).

#![cfg(all(feature = "server", feature = "sqlite"))]

use axum::body::Body;
use axum::http::Method;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use base64::Engine as _;
use http_body_util::BodyExt as _;
use leptoskit_db::Id;
use leptoskit_db::table;
use leptoskit_rpc as rpc;
use leptoskit_rpc::server::Server;
use leptoskit_rpc::wire::TransportSet;
use serde_json::json;
use tower::ServiceExt as _;

#[table(name = "etag_notes")]
pub struct Note {
	pub id: Id<Self>,
	pub body: String,
}

#[rpc::query]
pub async fn etag_list_notes(
	cx: &rpc::QueryCx,
	prefix: Option<String>,
) -> rpc::Result<Vec<String>> {
	let rows = Note::query()
		.order_by(|note| note.id.asc())
		.all(cx.db())
		.await?;
	let prefix = prefix.unwrap_or_default();
	Ok(rows
		.into_iter()
		.map(|row| row.body)
		.filter(|body| body.starts_with(&prefix))
		.collect())
}

#[rpc::mutation]
pub async fn etag_add_note(cx: &rpc::MutationCx, body: String) -> rpc::Result<()> {
	NewNote { body }.insert(cx.tx()).await?;
	Ok(())
}

#[rpc::action]
pub async fn etag_ping_action(cx: &rpc::ActionCx) -> rpc::Result<String> {
	let _ = cx;
	Ok("pong".to_owned())
}

#[tokio::test]
async fn get_query_returns_weak_etag_cache_headers_and_304_on_match() {
	let db = leptoskit_db::testing::sqlite().await;
	NewNote {
		body: "alpha".into(),
	}
	.insert(&db)
	.await
	.unwrap();

	let app = Server::new(db.clone()).router::<()>();

	// 1. Initial GET with empty args returns 200 + weak ETag + private no-cache + Vary.
	let response = app
		.clone()
		.oneshot(
			Request::builder()
				.method(Method::GET)
				.uri("/rpc/etag_list_notes")
				.header(header::ACCEPT, "application/json")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(response.status(), StatusCode::OK);
	let etag = response
		.headers()
		.get(header::ETAG)
		.expect("GET query must emit ETag")
		.to_str()
		.unwrap()
		.to_owned();
	assert!(etag.starts_with("W/\""), "expected weak ETag, got {etag}");
	assert_eq!(
		response
			.headers()
			.get(header::CACHE_CONTROL)
			.unwrap()
			.to_str()
			.unwrap(),
		"private, no-cache"
	);
	let vary = response
		.headers()
		.get(header::VARY)
		.unwrap()
		.to_str()
		.unwrap();
	assert!(vary.contains("accept") && vary.contains("authorization") && vary.contains("cookie"));
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	assert_eq!(
		serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
		json!(["alpha"])
	);

	// 2. Conditional GET with matching If-None-Match returns 304 and empty body.
	let not_modified = app
		.clone()
		.oneshot(
			Request::builder()
				.method(Method::GET)
				.uri("/rpc/etag_list_notes")
				.header(header::ACCEPT, "application/json")
				.header(header::IF_NONE_MATCH, &etag)
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(not_modified.status(), StatusCode::NOT_MODIFIED);
	assert_eq!(
		not_modified
			.headers()
			.get(header::ETAG)
			.unwrap()
			.to_str()
			.unwrap(),
		etag
	);
	assert!(
		not_modified
			.into_body()
			.collect()
			.await
			.unwrap()
			.to_bytes()
			.is_empty()
	);

	// 3. After a DB write, the old ETag no longer matches -> 200 OK with new ETag.
	NewNote {
		body: "beta".into(),
	}
	.insert(&db)
	.await
	.unwrap();
	let updated = app
		.clone()
		.oneshot(
			Request::builder()
				.method(Method::GET)
				.uri("/rpc/etag_list_notes")
				.header(header::ACCEPT, "application/json")
				.header(header::IF_NONE_MATCH, &etag)
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(updated.status(), StatusCode::OK);
	let new_etag = updated
		.headers()
		.get(header::ETAG)
		.unwrap()
		.to_str()
		.unwrap()
		.to_owned();
	assert_ne!(new_etag, etag);
	let bytes = updated.into_body().collect().await.unwrap().to_bytes();
	assert_eq!(
		serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
		json!(["alpha", "beta"])
	);

	// 4. GET with `?input=<percent-encoded-json>` passes arguments cleanly.
	let filtered = app
		.clone()
		.oneshot(
			Request::builder()
				.method(Method::GET)
				.uri("/rpc/etag_list_notes?input=%7B%22prefix%22%3A%22be%22%7D")
				.header(header::ACCEPT, "application/json")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(filtered.status(), StatusCode::OK);
	let bytes = filtered.into_body().collect().await.unwrap().to_bytes();
	assert_eq!(
		serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
		json!(["beta"])
	);
}

#[tokio::test]
async fn get_query_supports_lkw_wire_with_distinct_etag() {
	let db = leptoskit_db::testing::sqlite().await;
	NewNote {
		body: "wire-note".into(),
	}
	.insert(&db)
	.await
	.unwrap();

	let app = Server::new(db)
		.transports(TransportSet {
			json: true,
			wire: true,
		})
		.router::<()>();

	let json_resp = app
		.clone()
		.oneshot(
			Request::builder()
				.method(Method::GET)
				.uri("/rpc/etag_list_notes")
				.header(header::ACCEPT, "application/json")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	let json_etag = json_resp
		.headers()
		.get(header::ETAG)
		.unwrap()
		.to_str()
		.unwrap()
		.to_owned();

	let args = EtagListNotes {
		prefix: Some("wire".into()),
	};
	let wire_bytes = leptoskit_wire::to_bytes(&args).unwrap();
	let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&wire_bytes);
	let uri = format!("/rpc/etag_list_notes?w={encoded}");

	let wire_resp = app
		.clone()
		.oneshot(
			Request::builder()
				.method(Method::GET)
				.uri(&uri)
				.header(header::ACCEPT, rpc::wire::WIRE_CONTENT_TYPE)
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(wire_resp.status(), StatusCode::OK);
	assert_eq!(
		wire_resp
			.headers()
			.get(header::CONTENT_TYPE)
			.unwrap()
			.to_str()
			.unwrap(),
		rpc::wire::WIRE_CONTENT_TYPE
	);
	let wire_etag = wire_resp
		.headers()
		.get(header::ETAG)
		.unwrap()
		.to_str()
		.unwrap()
		.to_owned();
	assert_ne!(
		wire_etag, json_etag,
		"JSON and LKW Wire ETags must not collide"
	);
	let body = wire_resp.into_body().collect().await.unwrap().to_bytes();
	let decoded: Vec<String> = leptoskit_wire::from_bytes(&body).unwrap();
	assert_eq!(decoded, vec!["wire-note".to_owned()]);

	// Conditional wire GET hits 304.
	let cached = app
		.oneshot(
			Request::builder()
				.method(Method::GET)
				.uri(&uri)
				.header(header::ACCEPT, rpc::wire::WIRE_CONTENT_TYPE)
				.header(header::IF_NONE_MATCH, &wire_etag)
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(cached.status(), StatusCode::NOT_MODIFIED);
}

#[tokio::test]
async fn get_is_rejected_with_405_for_mutations_and_actions() {
	let db = leptoskit_db::testing::sqlite().await;
	let app = Server::new(db).router::<()>();

	for path in ["/rpc/etag_add_note", "/rpc/etag_ping_action"] {
		let response = app
			.clone()
			.oneshot(
				Request::builder()
					.method(Method::GET)
					.uri(path)
					.body(Body::empty())
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(
			response.status(),
			StatusCode::METHOD_NOT_ALLOWED,
			"{path} must stay POST-only"
		);
	}
}
