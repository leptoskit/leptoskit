//! Exercise the upgrade over TCP and the event stream through the same Live.

use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::Response;
use http_body_util::BodyExt as _;
use tokio::sync::Semaphore;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Error;
use tower::ServiceExt as _;

use super::*;

pub(super) const WAIT: Duration = Duration::from_secs(5);

pub(super) async fn request(live: &Live, request: Request) -> Response {
	timeout(WAIT, live.router().oneshot(request))
		.await
		.unwrap()
		.unwrap()
}

pub(super) async fn event(body: &mut Body) -> ServerFrame {
	let data = timeout(WAIT, body.frame())
		.await
		.unwrap()
		.unwrap()
		.unwrap()
		.into_data()
		.unwrap();
	let text = std::str::from_utf8(&data).unwrap();
	serde_json::from_str(text.strip_prefix("data:").unwrap().trim()).unwrap()
}

async fn released(slots: &Semaphore, count: u32) {
	let _available = timeout(WAIT, slots.acquire_many(count))
		.await
		.expect("session released capacity")
		.unwrap();
}

async fn refused_socket(server: &Server) {
	let result = timeout(WAIT, tokio_tungstenite::connect_async(&server.url))
		.await
		.unwrap();
	let Err(Error::Http(response)) = result else {
		panic!("expected HTTP 429");
	};
	assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
	assert_eq!(response.headers()[header::RETRY_AFTER], "1");
}

#[tokio::test]
async fn sockets_and_events_hold_slots_across_auth_until_close_drop_or_drain() {
	let slots = Arc::new(Semaphore::new(2));
	let live = Live::new(leptoskit_db::testing::sqlite().await)
		.connection_limit(Arc::clone(&slots))
		.identify(Caller)
		.origin("https://allowed.example");
	let server = serve_router(live.router(), live.clone()).await;
	let mut socket = connect(&server, None).await;
	let events = || Request::get("/live/events").body(Body::empty()).unwrap();
	let mut body = request(&live, events()).await.into_body();
	let ServerFrame::Welcome { connection, .. } = event(&mut body).await else {
		panic!("welcome first");
	};

	// Both sessions replace their identities while the server is full.
	let auth = ClientFrame::Auth {
		token: "ada".into(),
	};
	send(&mut socket, auth.clone()).await;
	let post = Request::post(format!("/live/frames?connection={connection}"))
		.body(Body::from(serde_json::to_vec(&[auth]).unwrap()))
		.unwrap();
	assert_eq!(request(&live, post).await.status(), StatusCode::ACCEPTED);

	for frame in [next(&mut socket).await, event(&mut body).await] {
		assert!(matches!(
			frame,
			ServerFrame::AuthStatus { refused: false, .. }
		));
	}

	let mut foreign = events();
	foreign
		.headers_mut()
		.insert(header::ORIGIN, "https://other.example".parse().unwrap());
	assert_eq!(
		request(&live, foreign).await.status(),
		StatusCode::FORBIDDEN
	);
	refused_socket(&server).await;
	let busy = request(&live, events()).await;
	assert_eq!(busy.status(), StatusCode::TOO_MANY_REQUESTS);
	assert_eq!(busy.headers()[header::RETRY_AFTER], "1");
	assert_eq!(live.stats().connections, 2);

	socket.close(None).await.unwrap();
	released(&slots, 1).await;
	let mut replacement = connect(&server, None).await;
	drop(body);
	released(&slots, 1).await;
	let mut body = request(&live, events()).await.into_body();
	assert!(matches!(
		event(&mut body).await,
		ServerFrame::Welcome { .. }
	));
	live.drain();

	assert!(matches!(
		next(&mut replacement).await,
		ServerFrame::Reconnect { .. }
	));
	assert!(matches!(
		event(&mut body).await,
		ServerFrame::Reconnect { .. }
	));
	drop(replacement);
	released(&slots, 2).await;
}

#[tokio::test]
async fn invalid_and_failed_upgrades_return_capacity_without_opening_a_session() {
	let slots = Arc::new(Semaphore::new(1));
	let live =
		Live::new(leptoskit_db::testing::sqlite().await).connection_limit(Arc::clone(&slots));
	let invalid = Request::get("/live").body(Body::empty()).unwrap();
	assert_eq!(
		request(&live, invalid).await.status(),
		StatusCode::BAD_REQUEST
	);
	assert_eq!(slots.available_permits(), 1);

	// Fail the HTTP write while Axum's callback is waiting for the upgrade.
	// Changing the status alone still lets Hyper hand off the socket.
	let pending = Arc::clone(&slots);
	let (sent, mut observed) = tokio::sync::mpsc::unbounded_channel();
	let app = live
		.router()
		.layer(axum::middleware::map_response(move |response: Response| {
			sent.send((response.status(), pending.available_permits()))
				.unwrap();
			let broken = futures::stream::once(async {
				Err::<Vec<u8>, _>(std::io::Error::other("connection lost"))
			});
			std::future::ready(Response::new(Body::from_stream(broken)))
		}));
	let server = serve_router(app, live).await;
	let result = timeout(WAIT, tokio_tungstenite::connect_async(&server.url))
		.await
		.unwrap();
	assert!(result.is_err());
	assert_eq!(
		observed.try_recv().unwrap(),
		(StatusCode::SWITCHING_PROTOCOLS, 0)
	);
	released(&slots, 1).await;

	assert_eq!(server.live.stats().connections, 0);
}
