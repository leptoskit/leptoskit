//! Frame POSTs share their own slots, apart from the sessions they feed.

use std::convert::Infallible;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::Response;
use futures::FutureExt as _;
use futures::future::BoxFuture;
use http_body_util::BodyExt as _;
use leptoskit_rpc::live::MAX_FRAME_BYTES;
use tokio::sync::Semaphore;
use tokio::time::Instant;
use tokio::time::timeout;
use tower::ServiceExt as _;

use super::capacity::WAIT;
use super::capacity::event;
use super::capacity::request;
use super::*;

const UNKNOWN: &str = "/live/frames?connection=live-1.unknown";
const ORIGIN: &str = "https://allowed.example";

/// Blocks a session inside a query until the test lets it go.
static BLOCKED: Semaphore = Semaphore::const_new(0);

#[rpc::query]
pub async fn session_blocked(_cx: &rpc::QueryCx) -> rpc::Result<()> {
	BLOCKED.acquire().await.unwrap().forget();
	Ok(())
}

fn post(path: &str, body: Body) -> Request {
	Request::post(path).body(body).unwrap()
}

fn unreadable() -> Body {
	Body::from_stream(futures::stream::poll_fn(
		|_| -> std::task::Poll<Option<Result<Vec<u8>, Infallible>>> {
			panic!("a refused post read its body")
		},
	))
}

/// Starts a post and leaves it waiting for its body.
fn hold(live: &Live) -> BoxFuture<'static, Response> {
	let (started, mut reading) = tokio::sync::oneshot::channel();
	let body = Body::from_stream(futures::stream::once(async move {
		started.send(()).unwrap();
		std::future::pending::<Result<Vec<u8>, Infallible>>().await
	}));
	let router: Router = live.router();
	let mut pending = router
		.oneshot(post(UNKNOWN, body))
		.map(Result::unwrap)
		.boxed();
	assert!(pending.as_mut().now_or_never().is_none());
	reading.try_recv().expect("the post reached its body");
	pending
}

fn busy(live: &Live) {
	let router: Router = live.router();
	let response = router
		.oneshot(post(UNKNOWN, unreadable()))
		.now_or_never()
		.expect("a full server answers at once")
		.unwrap();
	assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
	assert_eq!(response.headers()[header::RETRY_AFTER], "1");
}

/// Opens an event stream as `caller`, and names its connection.
async fn open(live: &Live, caller: &str) -> (String, Body) {
	let events = Request::get("/live/events")
		.header("x-caller", caller)
		.body(Body::empty())
		.unwrap();
	let response = request(live, events).await;
	assert_eq!(response.status(), StatusCode::OK);
	let mut body = response.into_body();
	let ServerFrame::Welcome { connection, .. } = event(&mut body).await else {
		panic!("welcome first");
	};
	(format!("/live/frames?connection={connection}"), body)
}

#[tokio::test]
async fn full_slots_refuse_posts_before_their_body_until_one_is_cancelled() {
	let db = leptoskit_db::testing::sqlite().await;
	let shared = Arc::new(Semaphore::new(3));
	let host = |local: &Arc<Semaphore>| {
		// Settings made after the limits keep them.
		Live::new(db.clone())
			.frame_limit(Arc::clone(local))
			.frame_limit(Arc::clone(&shared))
			.identify(Caller)
			.origin(ORIGIN)
	};
	let first_slots = Arc::new(Semaphore::new(2));
	let other_slots = Arc::new(Semaphore::new(2));
	let first = host(&first_slots);
	let other = host(&other_slots);

	let held = [hold(&first), hold(&first.clone())];
	busy(&first);
	assert_eq!(shared.available_permits(), 1);

	// The shared limit is full now, and gives the local slot back.
	let last = hold(&other);
	busy(&other);
	assert_eq!(other_slots.available_permits(), 1);

	// Neither check needs a slot, and neither does opening a session.
	let mut foreign = post(UNKNOWN, unreadable());
	foreign
		.headers_mut()
		.insert(header::ORIGIN, "https://other.example".parse().unwrap());
	assert_eq!(
		request(&first, foreign).await.status(),
		StatusCode::FORBIDDEN
	);
	assert_eq!(
		request(&first, post("/live/frames", unreadable()))
			.await
			.status(),
		StatusCode::BAD_REQUEST
	);
	let _session = open(&first, "ada").await;

	drop((held, last));
	assert_eq!(first_slots.available_permits(), 2);
	assert_eq!(other_slots.available_permits(), 2);
	assert_eq!(shared.available_permits(), 3);
	drop(hold(&other));
}

#[tokio::test]
async fn every_answer_returns_its_slot_and_a_full_server_still_takes_frames() {
	let sessions = Arc::new(Semaphore::new(1));
	let slots = Arc::new(Semaphore::new(1));
	let live = Live::new(leptoskit_db::testing::sqlite().await)
		.connection_limit(Arc::clone(&sessions))
		.frame_limit(Arc::clone(&slots))
		.identify(Caller);
	let (path, mut events) = open(&live, "ada").await;
	assert_eq!(sessions.available_permits(), 0);

	let ping = serde_json::to_vec(&[ClientFrame::Ping]).unwrap();
	let oversized = vec![b' '; MAX_FRAME_BYTES + 1];

	for (path, caller, body, status) in [
		(&*path, "ada", oversized, StatusCode::PAYLOAD_TOO_LARGE),
		(&*path, "ada", b"no".to_vec(), StatusCode::BAD_REQUEST),
		(&*path, "eve", ping.clone(), StatusCode::FORBIDDEN),
		(UNKNOWN, "ada", ping.clone(), StatusCode::NOT_FOUND),
		(&*path, "ada", ping, StatusCode::ACCEPTED),
	] {
		let mut frames = post(path, Body::from(body));
		frames
			.headers_mut()
			.insert("x-caller", caller.parse().unwrap());
		assert_eq!(request(&live, frames).await.status(), status);
		assert_eq!(slots.available_permits(), 1, "{status}");
	}

	assert!(matches!(event(&mut events).await, ServerFrame::Pong));
}

/// An empty list of frames that takes ten seconds for each of its `chunks`.
fn slow(chunks: usize) -> Body {
	let text = format!("{:>chunks$}", "[]").into_bytes();
	Body::from_stream(futures::stream::iter(text).then(|byte| async move {
		tokio::time::sleep(Duration::from_secs(10)).await;
		Ok::<_, Infallible>(vec![byte])
	}))
}

#[tokio::test]
async fn a_limited_body_has_thirty_seconds_however_steadily_it_arrives() {
	let slots = Arc::new(Semaphore::new(1));
	let unlimited = Live::new(leptoskit_db::testing::sqlite().await);
	let limited = unlimited.clone().frame_limit(Arc::clone(&slots));
	tokio::time::pause();

	// A complete body goes on to find that its connection doesn't exist.
	for (router, chunks, status, seconds) in [
		(limited.router(), 2, StatusCode::NOT_FOUND, 20),
		(limited.router(), 4, StatusCode::REQUEST_TIMEOUT, 30),
		(unlimited.router(), 4, StatusCode::NOT_FOUND, 40),
		(
			rpc::server::LiveStreams::new().router(),
			4,
			StatusCode::NOT_FOUND,
			40,
		),
	] {
		let router: Router = router;
		let started = Instant::now();
		let response = router.oneshot(post(UNKNOWN, slow(chunks))).await.unwrap();
		assert_eq!(response.status(), status);
		assert_eq!(started.elapsed().as_secs(), seconds);
		assert_eq!(slots.available_permits(), 1);
	}
}

#[tokio::test]
async fn a_session_that_stops_taking_frames_closes_instead_of_keeping_the_slot() {
	const STALL: Duration = Duration::from_millis(50);
	let slots = Arc::new(Semaphore::new(1));
	let unlimited = Live::new(leptoskit_db::testing::sqlite().await)
		.identify(Caller)
		.stall_timeout(STALL);
	let limited = unlimited.clone().frame_limit(Arc::clone(&slots));

	// The query blocks the session, and the pings overfill its queue.
	let mut frames = vec![ClientFrame::Sub {
		id: 1,
		query: "session_blocked".into(),
		args: json!({}),
	}];
	frames.extend(vec![ClientFrame::Ping; 100]);
	let frames = serde_json::to_vec(&frames).unwrap();
	let send = |live: &Live, path: &str| {
		let mut post = post(path, Body::from(frames.clone()));
		post.headers_mut()
			.insert("x-caller", "ada".parse().unwrap());
		let router: Router = live.router();
		router.oneshot(post).map(|sent| sent.unwrap().status())
	};

	let (path, mut events) = open(&limited, "ada").await;
	let status = timeout(WAIT, send(&limited, &path)).await.unwrap();
	assert_eq!(status, StatusCode::NOT_FOUND);
	assert_eq!(slots.available_permits(), 1);

	// The session ends rather than carrying on without the lost frames.
	let status = timeout(WAIT, send(&limited, &path)).await.unwrap();
	assert_eq!(status, StatusCode::NOT_FOUND);
	BLOCKED.add_permits(1);
	timeout(WAIT, async { while events.frame().await.is_some() {} })
		.await
		.expect("the event stream ends");

	// Without a limit, the post still waits for as long as the session does.
	let (path, mut events) = open(&unlimited, "ada").await;
	let mut waiting = send(&unlimited, &path).boxed();
	assert!(timeout(STALL * 4, &mut waiting).await.is_err());
	BLOCKED.add_permits(1);
	let reading = tokio::spawn(async move { while events.frame().await.is_some() {} });
	assert_eq!(timeout(WAIT, waiting).await.unwrap(), StatusCode::ACCEPTED);
	reading.abort();
}
