//! Exercise the registered routes with a private process budget per test.

use std::convert::Infallible;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::Relaxed;

use futures::FutureExt as _;
use leptoskit_axum::axum::body::Body;
use leptoskit_axum::axum::body::to_bytes;
use leptoskit_axum::axum::http::header;
use leptoskit_axum::tower::ServiceExt as _;
use rpc::server::Anonymous;
use rpc::server::ServiceCallers;
use tokio::sync::oneshot;
use tokio::time::timeout;

use super::*;

const BATCH: &str = "v1/batch";
const METRICS: &str = "otlp/v1/metrics";
const REPORTS: &str = "v1/crashes";
const NAMES: &str = "v1/crashes/names";
const CAPTURE: &str = "rpc/capture";
const FRAMES: &str = "live/frames?connection=live-1.unknown";
const SHORT_DEADLINE: Duration = Duration::from_millis(20);
const TEST_TIMEOUT: Duration = Duration::from_secs(5);

fn callers() -> ServiceCallers<Anonymous> {
	ServiceCallers::new(Anonymous).caller("test-app", rpc::server::APP_CALLER)
}

async fn collector(process: &HttpCapacity, source: Source) -> Router {
	let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
	serve::build(
		db,
		None,
		IngestConfig::default(),
		callers(),
		Some((source, process)),
	)
	.0
}

async fn post(router: Router, path: &str, body: Body) -> Response {
	let request = Request::post(format!("{}/{path}", rpc::service_prefix(crate::SERVICE)))
		.header(header::AUTHORIZATION, "Bearer test-app")
		.header(header::CONTENT_TYPE, "application/json")
		.body(body)
		.unwrap();
	router.oneshot(request).await.unwrap()
}

// Drive the handler to its first body poll. Keeping the future without
// polling it again holds the request there until the test cancels it.
fn hold(router: &Router, path: &'static str) -> BoxFuture<'static, Response> {
	let (started, mut reading) = oneshot::channel();
	let body = Body::from_stream(futures::stream::once(async move {
		started.send(()).unwrap();
		std::future::pending::<Result<Vec<u8>, Infallible>>().await
	}));
	let mut request = post(router.clone(), path, body).boxed();
	assert!(request.as_mut().now_or_never().is_none(), "{path}");
	reading.try_recv().expect("the handler reached the body");
	request
}

fn unreadable() -> Body {
	Body::from_stream(futures::stream::poll_fn(
		|_| -> std::task::Poll<Option<Result<Vec<u8>, Infallible>>> {
			panic!("an overloaded request polled its body")
		},
	))
}

fn busy(router: &Router, path: &str) -> Response {
	let response = post(router.clone(), path, unreadable())
		.now_or_never()
		.expect("overload must not queue");
	assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS, "{path}");
	assert_eq!(response.headers()[header::RETRY_AFTER], "1");
	response
}

async fn text(response: Response) -> String {
	const MAX_ERROR_BYTES: usize = 4096;
	let bytes = to_bytes(response.into_body(), MAX_ERROR_BYTES)
		.await
		.unwrap();
	String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn aliases_queries_and_uploads_share_slots_before_policy_or_body() {
	let process = HttpCapacity::new();
	let (mut source, settings) = project().await;
	settings.send_modify(|policy| policy.crashes = true);

	let reads = Arc::new(AtomicUsize::new(0));
	let calls = Arc::clone(&reads);
	let read = source.read;
	source.read = Arc::new(move || {
		calls.fetch_add(1, Relaxed);
		read()
	});

	let router = collector(&process, source).await;
	let first = hold(&router, "api/capture");
	let second = hold(&router, BATCH);
	let before = reads.load(Relaxed);

	for path in [
		CAPTURE,
		"api/capture",
		"rpc/register_events",
		"api/register_events",
		"rpc/persons",
	] {
		let response = busy(&router, path);
		assert_eq!(response.headers()[header::CONTENT_TYPE], "text/plain");
		assert_eq!(response.headers()[rpc::protocol::CURRENT], "1");
		let error = rpc::FnError::from_wire(&text(response).await);
		assert_eq!(error.code(), Some("rate_limited"));
		assert_eq!(error.retry_after(), Some(Duration::from_secs(1)));
	}

	for path in [BATCH, METRICS] {
		let response = busy(&router, path);
		let json: serde_json::Value = serde_json::from_str(&text(response).await).unwrap();
		assert!(json["error"].is_string());
	}

	assert_eq!(reads.load(Relaxed), before);

	let names = hold(&router, NAMES);
	busy(&router, NAMES);
	let reports = [hold(&router, REPORTS), hold(&router, REPORTS)];
	busy(&router, REPORTS);
	let frames = post(router.clone(), "live/frames", unreadable()).await;
	assert_eq!(frames.status(), StatusCode::BAD_REQUEST);
	for (path, status) in [
		("rpc/persons", StatusCode::TOO_MANY_REQUESTS),
		("live", StatusCode::BAD_REQUEST), // No WebSocket upgrade headers.
		("live/events", StatusCode::OK),
	] {
		let request = Request::get(format!("{}/{path}", rpc::service_prefix(crate::SERVICE)))
			.body(unreadable())
			.unwrap();
		let response = router.clone().oneshot(request).await.unwrap();
		assert_eq!(response.status(), status, "{path}");
	}

	drop(first);
	let metrics = hold(&router, METRICS);
	busy(&router, CAPTURE);
	drop((second, metrics, names, reports));
}

#[tokio::test]
async fn distinct_collectors_share_process_capacity_and_release_on_cancellation() {
	let process = HttpCapacity::new();
	let mut routers = Vec::new();

	for id in 0..=4 {
		let (source, settings) = project().await;
		settings.send_modify(|p| {
			p.project = Uuid::from_u128(id);
			p.crashes = true;
		});
		routers.push(collector(&process, source).await);
	}

	let mut ordinary = Vec::new();
	let mut reports = Vec::new();
	let mut names = Vec::new();

	for router in &routers[..4] {
		ordinary.push(hold(router, CAPTURE));
		ordinary.push(hold(router, METRICS));
	}

	for router in &routers[..2] {
		names.push(hold(router, NAMES));
	}

	for router in &routers[..4] {
		reports.push(hold(router, REPORTS));
		reports.push(hold(router, REPORTS));
	}

	let other = &routers[4];

	for path in [BATCH, "api/capture", METRICS, REPORTS, NAMES] {
		busy(other, path);
	}

	// A failed process acquisition must also return the local permit.
	drop((ordinary, reports, names));
	let _recovered = [
		hold(other, BATCH),
		hold(other, CAPTURE),
		hold(other, NAMES),
		hold(other, REPORTS),
		hold(other, REPORTS),
	];
}

#[tokio::test]
async fn policy_rejection_size_and_decode_errors_and_success_return_the_slot() {
	let process = HttpCapacity::new();
	let (source, settings) = project().await;
	let router = collector(&process, source).await;
	let _occupied = hold(&router, CAPTURE);

	settings.send_modify(|p| p.analytics = false);
	assert_eq!(
		post(router.clone(), BATCH, unreadable()).await.status(),
		StatusCode::FORBIDDEN
	);
	settings.send_modify(|p| p.analytics = true);

	let oversized = Body::from(vec![0; serve::MAX_BODY_BYTES + 1]);
	assert_eq!(
		post(router.clone(), BATCH, oversized).await.status(),
		StatusCode::PAYLOAD_TOO_LARGE
	);
	assert_eq!(
		post(router.clone(), BATCH, Body::empty()).await.status(),
		StatusCode::BAD_REQUEST
	);
	assert_eq!(
		post(router.clone(), CAPTURE, Body::from(r#"{"batch":[]}"#))
			.await
			.status(),
		StatusCode::OK
	);
	drop(hold(&router, METRICS));
}

#[tokio::test]
async fn stalled_bodies_time_out_and_restore_capacity() {
	let mut process = HttpCapacity::new();
	process.body_timeout = SHORT_DEADLINE;
	let (source, settings) = project().await;
	settings.send_modify(|p| p.crashes = true);
	let router = collector(&process, source).await;

	for path in [BATCH, CAPTURE, NAMES, REPORTS] {
		let response = timeout(TEST_TIMEOUT, hold(&router, path)).await.unwrap();
		assert_eq!(response.status(), StatusCode::REQUEST_TIMEOUT, "{path}");
		assert_eq!(response.headers()[header::RETRY_AFTER], "1");

		if path == CAPTURE {
			assert_eq!(
				rpc::FnError::from_wire(&text(response).await).code(),
				Some("request_timeout")
			);
		}
	}

	let _recovered = [
		hold(&router, METRICS),
		hold(&router, CAPTURE),
		hold(&router, NAMES),
		hold(&router, REPORTS),
		hold(&router, REPORTS),
	];
}

#[tokio::test]
async fn self_hosted_requests_have_no_managed_gate() {
	let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
	let (router, _) = serve::routes_with(db, None, IngestConfig::default(), callers());
	let _uploads = [
		hold(&router, BATCH),
		hold(&router, METRICS),
		hold(&router, CAPTURE),
		hold(&router, NAMES),
		hold(&router, NAMES),
		hold(&router, FRAMES),
		hold(&router, FRAMES),
		hold(&router, FRAMES),
	];
}

#[tokio::test]
async fn body_deadline_does_not_cancel_a_write_or_release_its_slot() {
	let mut process = HttpCapacity::new();
	process.body_timeout = SHORT_DEADLINE;
	let (mut source, _settings) = project().await;
	let (entered, mut writing) = tokio::sync::mpsc::unbounded_channel();
	let (release, gate) = tokio::sync::watch::channel(false);
	let lock = source.lock;
	source.lock = Arc::new(move || {
		let mut gate = gate.clone();
		let lock = Arc::clone(&lock);
		entered.send(()).unwrap();
		Box::pin(async move {
			gate.wait_for(|open| *open).await.unwrap();
			lock().await
		})
	});

	let router = collector(&process, source).await;
	let body = Body::from(r#"{"batch":[{"event":"opened","distinct_id":"guest"}]}"#);
	let mut request = tokio::spawn(post(router.clone(), CAPTURE, body));
	timeout(TEST_TIMEOUT, writing.recv())
		.await
		.unwrap()
		.unwrap();
	assert!(
		timeout(process.body_timeout * 2, &mut request)
			.await
			.is_err()
	);

	let _other = hold(&router, BATCH);
	busy(&router, METRICS);
	release.send_replace(true);
	assert_eq!(request.await.unwrap().status(), StatusCode::OK);
	drop(hold(&router, CAPTURE));
}

async fn events(router: &Router) -> Response {
	let path = format!("{}/live/events", rpc::service_prefix(crate::SERVICE));
	let request = Request::get(path).body(Body::empty()).unwrap();
	router.clone().oneshot(request).await.unwrap()
}

#[tokio::test]
async fn managed_live_sessions_share_capacity_with_the_returned_live_router() {
	let process = HttpCapacity::new();
	let (mut source, _settings) = project().await;
	let reads = Arc::new(AtomicUsize::new(0));
	let calls = Arc::clone(&reads);
	let read = source.read;
	source.read = Arc::new(move || {
		calls.fetch_add(1, Relaxed);
		read()
	});

	let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
	let (router, live) = serve::build(
		db,
		None,
		IngestConfig::default(),
		callers(),
		Some((source, &process)),
	);
	let mut sessions = Vec::new();

	for _ in 0..4 {
		let response = events(&router).await;
		assert_eq!(response.status(), StatusCode::OK);
		sessions.push(response);
	}

	let before = reads.load(Relaxed);

	let request = Request::get("/live/events").body(Body::empty()).unwrap();
	let response = live
		.router()
		.oneshot(request)
		.now_or_never()
		.expect("no waiting for capacity")
		.unwrap();
	assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
	assert_eq!(response.headers()[header::RETRY_AFTER], "1");
	assert_eq!(reads.load(Relaxed), before);
	assert_eq!(live.stats().connections, 4);
	drop(hold(&router, BATCH));
}

#[tokio::test]
async fn collectors_share_live_slots_and_recover_after_process_denial() {
	let mut process = HttpCapacity::new();
	assert_eq!(process.live.available_permits(), 32);
	process.live = Arc::new(Semaphore::new(1));
	let first = collector(&process, project().await.0).await;
	let (source, settings) = project().await;
	settings.send_modify(|p| p.project = Uuid::from_u128(3));
	let other = collector(&process, source).await;
	let session = events(&first).await;

	assert_eq!(session.status(), StatusCode::OK);

	// Each failed process admission must give back the collector's slot.
	for _ in 0..4 {
		let response = events(&other).now_or_never().unwrap();
		assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
		assert_eq!(response.headers()[header::RETRY_AFTER], "1");
	}

	drop(session);
	drop(
		timeout(TEST_TIMEOUT, process.live.acquire())
			.await
			.unwrap()
			.unwrap(),
	);
	assert_eq!(events(&other).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn cancelling_or_refusing_identification_returns_live_slots() {
	let mut process = HttpCapacity::new();
	process.live = Arc::new(Semaphore::new(1));
	let (mut source, _settings) = project().await;
	let (refuse, waiting) = tokio::sync::watch::channel(false);
	source.read = Arc::new(move || {
		let mut waiting = waiting.clone();
		Box::pin(async move {
			waiting.wait_for(|ready| *ready).await.unwrap();
			Err(rpc::Error::unauthorized("signed out"))
		})
	});
	let router = collector(&process, source).await;
	let mut pending = events(&router).boxed();
	assert!(pending.as_mut().now_or_never().is_none());

	assert_eq!(process.live.available_permits(), 0);
	assert_eq!(
		events(&router).now_or_never().unwrap().status(),
		StatusCode::TOO_MANY_REQUESTS
	);
	drop(pending);
	assert_eq!(process.live.available_permits(), 1);

	refuse.send_replace(true);

	for _ in 0..4 {
		assert_eq!(events(&router).await.status(), StatusCode::UNAUTHORIZED);
		assert_eq!(process.live.available_permits(), 1);
	}
}

#[tokio::test]
async fn frame_posts_have_their_own_collector_and_process_slots() {
	let process = HttpCapacity::new();
	let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
	let (first, live) = serve::build(
		db,
		None,
		IngestConfig::default(),
		callers(),
		Some((project().await.0, &process)),
	);
	let mut uploads = vec![hold(&first, FRAMES), hold(&first, FRAMES)];
	busy(&first, FRAMES);
	let prefix = rpc::service_prefix(crate::SERVICE);
	busy(&Router::new().nest(&prefix, live.router()), FRAMES);

	// Other requests and new sessions don't compete with the uploads.
	let _others = [hold(&first, BATCH), hold(&first, CAPTURE)];
	assert_eq!(events(&first).await.status(), StatusCode::OK);

	for id in 3..6 {
		let (source, settings) = project().await;
		settings.send_modify(|p| p.project = Uuid::from_u128(id));
		let router = collector(&process, source).await;
		uploads.push(hold(&router, FRAMES));
		uploads.push(hold(&router, FRAMES));
	}

	let (source, settings) = project().await;
	settings.send_modify(|p| p.project = Uuid::from_u128(6));
	let last = collector(&process, source).await;

	// Each refusal by the process must give back the collector's slot.
	for _ in 0..3 {
		busy(&last, FRAMES);
	}

	drop(uploads);
	let _recovered = [hold(&last, FRAMES), hold(&last, FRAMES)];
}

#[tokio::test]
async fn full_live_sessions_still_take_frames_and_signed_out_posts_return_the_slot() {
	let mut process = HttpCapacity::new();
	process.frames = Arc::new(Semaphore::new(1));
	let (mut source, _settings) = project().await;
	let (signed_out, refused) = tokio::sync::watch::channel(false);
	let read = source.read;
	source.read = Arc::new(move || {
		if *refused.borrow() {
			return Box::pin(async { Err(rpc::Error::unauthorized("signed out")) });
		}

		read()
	});
	let router = collector(&process, source).await;
	let mut sessions = Vec::new();

	for _ in 0..4 {
		let mut events = events(&router).await.into_body().into_data_stream();
		let rpc::live::ServerFrame::Welcome { connection, .. } = frame(&mut events).await else {
			panic!("welcome first");
		};
		sessions.push((connection, events));
	}

	assert_eq!(
		events(&router).await.status(),
		StatusCode::TOO_MANY_REQUESTS
	);

	let ping = async |connection: &str| {
		let path = format!(
			"{}/live/frames?connection={connection}",
			rpc::service_prefix(crate::SERVICE)
		);
		let body = serde_json::to_vec(&[rpc::live::ClientFrame::Ping]).unwrap();
		let request = Request::post(path).body(Body::from(body)).unwrap();
		router.clone().oneshot(request).await.unwrap().status()
	};

	for (connection, events) in &mut sessions {
		assert_eq!(ping(connection).await, StatusCode::ACCEPTED);
		assert!(matches!(frame(events).await, rpc::live::ServerFrame::Pong));
		assert_eq!(process.frames.available_permits(), 1);
	}

	signed_out.send_replace(true);

	for _ in 0..3 {
		assert_eq!(ping(&sessions[0].0).await, StatusCode::UNAUTHORIZED);
		assert_eq!(process.frames.available_permits(), 1);
	}
}

async fn frame(events: &mut leptoskit_axum::axum::body::BodyDataStream) -> rpc::live::ServerFrame {
	let data = timeout(TEST_TIMEOUT, futures::StreamExt::next(events))
		.await
		.unwrap()
		.unwrap()
		.unwrap();
	let text = std::str::from_utf8(&data).unwrap();
	serde_json::from_str(text.strip_prefix("data:").unwrap().trim()).unwrap()
}

#[tokio::test]
async fn self_hosted_live_sessions_have_no_managed_limit() {
	let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
	let (router, _) = serve::routes_with(db, None, IngestConfig::default(), callers());
	let mut sessions = Vec::new();

	for _ in 0..5 {
		let response = events(&router).await;
		assert_eq!(response.status(), StatusCode::OK);
		sessions.push(response);
	}
}
