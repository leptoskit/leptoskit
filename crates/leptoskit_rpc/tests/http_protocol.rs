//! Backward compatibility and dispatch boundaries for one-shot HTTP operations.
#![cfg(feature = "sqlite")]

use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use axum::Extension;
use axum::Router;
use axum::body::Body;
use axum::response::Response;
use axum::routing::post;
use http::Request;
use http::StatusCode;
use http_body_util::BodyExt as _;
use leptoskit_rpc as rpc;
use rpc::ProtocolSupport;
use rpc::client;
use rpc::client::ClientConfig;
use rpc::protocol;
use rpc::server::Server;
use tower::ServiceExt as _;

#[test]
fn protocol_original_configuration_still_compiles() {
	let configure: fn(ClientConfig) = client::configure;
	configure(ClientConfig {
		origin: None,
		credentials: None,
		offline_queue: false,
		offline_store: None,
		service_credentials: std::collections::BTreeMap::new(),
		rpc_path: "/rpc".to_owned(),
		live_path: "/live".to_owned(),
		transport: rpc::Transport::Json,
	});
}

#[rpc::query]
async fn greeting(_cx: &rpc::QueryCx) -> rpc::Result<String> {
	Ok("hello".into())
}

static WRITES: AtomicUsize = AtomicUsize::new(0);

#[rpc::mutation]
async fn write_once(_cx: &rpc::MutationCx) -> rpc::Result<()> {
	WRITES.fetch_add(1, Ordering::SeqCst);
	Err(rpc::Error::server("write failed"))
}

async fn post_to(app: &Router, path: &str, generations: &[&str]) -> Response {
	let mut request = Request::post(path).header("content-type", "application/json");

	for value in generations {
		request = request.header("leptoskit-protocol", *value);
	}

	app.clone()
		.oneshot(request.body(Body::from("{}")).unwrap())
		.await
		.unwrap()
}

async fn body(response: Response) -> bytes::Bytes {
	response.into_body().collect().await.unwrap().to_bytes()
}

#[test]
fn protocol_windows_are_positive_and_leave_the_current_generation_active() {
	for (min, current) in [(0, 0), (0, 1), (1, 0), (3, 2)] {
		assert!(ProtocolSupport::new(min, current).is_err());
	}

	let support = ProtocolSupport::new(2, 4).unwrap();

	for last in [1, 4, 5] {
		assert!(support.deprecate_through(last).is_err());
	}

	let grace = support.deprecate_through(3).unwrap();
	assert_eq!(grace.protocol_minimum(), 2);
	assert_eq!(grace.current_protocol(), 4);
	assert_eq!(grace.deprecated_through(), Some(3));
}

#[tokio::test]
async fn protocol_v1_is_headerless_on_both_mounts_and_deprecation_is_advisory() {
	let server = Server::new(leptoskit_db::testing::sqlite().await);
	let default = server.clone().router();

	for path in ["/rpc/greeting", "/api/greeting"] {
		let response = post_to(&default, path, &[]).await;
		assert_eq!(response.status(), StatusCode::OK);
		assert_eq!(response.headers()["leptoskit-protocol-minimum"], "1");
		assert_eq!(response.headers()["leptoskit-protocol-current"], "1");
		assert!(!response.headers().contains_key(protocol::DEPRECATED));

		assert_eq!(body(response).await, r#""hello""#);
	}

	let grace = ProtocolSupport::new(1, 3)
		.unwrap()
		.deprecate_through(2)
		.unwrap();
	let app = server.protocol_support(grace).router();

	for generation in [&[][..], &["1"], &["2"]] {
		let response = post_to(&app, "/rpc/greeting", generation).await;
		assert_eq!(response.headers()[protocol::DEPRECATED], "true");
		assert_eq!(response.headers()[protocol::CURRENT], "3");
		assert_eq!(body(response).await, r#""hello""#);
	}

	let current = post_to(&app, "/rpc/greeting", &["3"]).await;
	assert_eq!(current.status(), StatusCode::OK);
	assert!(!current.headers().contains_key(protocol::DEPRECATED));
}

#[tokio::test]
async fn protocol_errors_precede_dispatch_and_a_failed_mutation_runs_once() {
	let support = ProtocolSupport::new(2, 3)
		.unwrap()
		.deprecate_through(2)
		.unwrap();
	let app = Server::new(leptoskit_db::testing::sqlite().await)
		.protocol_support(support)
		.router();

	for values in [&[][..], &["1"], &["4"]] {
		let response = post_to(&app, "/api/write_once", values).await;
		assert_eq!(response.status(), StatusCode::CONFLICT);
		assert_eq!(response.headers()[protocol::MINIMUM], "2");
		assert_eq!(response.headers()[protocol::CURRENT], "3");
		assert!(!response.headers().contains_key(protocol::DEPRECATED));

		let error = rpc::FnError::from_wire(std::str::from_utf8(&body(response).await).unwrap());
		assert_eq!(error.code(), Some(protocol::UNSUPPORTED));
	}
	for values in [
		&[""][..],
		&["0"],
		&["02"],
		&["+2"],
		&["-2"],
		&["2.0"],
		&["2, 3"],
		&["4294967296"],
		&["2", "2"],
		&["2", "3"],
	] {
		let response = post_to(&app, "/rpc/write_once", values).await;
		assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{values:?}");
		assert_eq!(response.headers()[protocol::CURRENT], "3");
	}
	assert_eq!(WRITES.load(Ordering::SeqCst), 0);
	let response = post_to(&app, "/rpc/write_once", &["2"]).await;
	assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
	assert_eq!(response.headers()[protocol::DEPRECATED], "true");
	assert_eq!(body(response).await, "ServerError|write failed");

	assert_eq!(WRITES.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn protocol_custom_handlers_share_the_check_and_recovery_stays_available() {
	let routes = Router::new().route(
		"/custom",
		post(
			|Extension(protocol): Extension<protocol::RequestProtocol>| async move {
				protocol.0.to_string()
			},
		),
	);
	let app = ProtocolSupport::new(2, 2)
		.unwrap()
		.apply(routes)
		.route("/recover", post(|| async { "update" }));
	assert_eq!(
		post_to(&app, "/custom", &[]).await.status(),
		StatusCode::CONFLICT
	);
	assert_eq!(body(post_to(&app, "/custom", &["2"]).await).await, "2");
	assert_eq!(body(post_to(&app, "/recover", &[]).await).await, "update");
}
