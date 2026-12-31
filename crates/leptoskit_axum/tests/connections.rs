//! How long a connection may stay open, on real sockets with a paused clock.

use std::io::Read;
use std::io::Write;
use std::net::SocketAddr;
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::Version;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::any;
use axum::routing::get;
use futures::StreamExt as _;
use futures::stream;
use hyper_util::rt::TokioIo;
use leptoskit_axum::GracefulShutdown;
use leptoskit_axum::HEADER_READ_TIMEOUT;
use leptoskit_axum::ServeError;
use leptoskit_axum::serve_listener_with;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::advance;

/// How far before and after the deadline the tests look.
const MOMENT: Duration = Duration::from_millis(10);
const JUST_BEFORE: Duration = HEADER_READ_TIMEOUT.saturating_sub(MOMENT);

/// What an HTTP/2 client sends first: the preface and an empty SETTINGS
/// frame.
const HTTP2_PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\x04\0\0\0\0\0";
const DATA: u8 = 0;
const HEADERS: u8 = 1;
const END_STREAM: u8 = 1;
const END_HEADERS: u8 = 4;

/// A client that reads in blocking tasks. While one runs, tokio doesn't move
/// the paused clock, so only `advance` does.
struct Client {
	stream: Arc<TcpStream>,
}

impl Client {
	/// Connects, and returns once the server has accepted the connection.
	async fn open(address: SocketAddr, opening: &[u8]) -> Self {
		let client = Self::connect(address);
		client.send(opening);
		// The server accepts in order.
		answer_another_client(address).await;
		client
	}

	fn connect(address: SocketAddr) -> Self {
		let stream = TcpStream::connect(address).expect("connect");
		stream
			.set_read_timeout(Some(Duration::from_secs(10)))
			.expect("read timeout");
		Self {
			stream: Arc::new(stream),
		}
	}

	fn send(&self, bytes: &[u8]) {
		(&*self.stream).write_all(bytes).expect("send");
	}

	async fn read<T: Send + 'static>(
		&self,
		read: impl FnOnce(&TcpStream) -> T + Send + 'static,
	) -> T {
		let stream = Arc::clone(&self.stream);
		tokio::task::spawn_blocking(move || read(&stream))
			.await
			.expect("read")
	}

	/// Whether `text` arrives before the connection ends.
	async fn receives(&self, text: &'static str) -> bool {
		self.read(move |mut stream| {
			let mut received = Vec::new();
			let mut buffer = [0; 1024];

			while !String::from_utf8_lossy(&received).contains(text) {
				match stream.read(&mut buffer) {
					Ok(0) | Err(_) => return false,
					Ok(count) => received.extend_from_slice(&buffer[..count]),
				}
			}

			true
		})
		.await
	}

	/// Whether the server closes the connection without the clock moving on.
	async fn is_closed(&self) -> bool {
		self.read(|mut stream| std::io::copy(&mut stream, &mut std::io::sink()).is_ok())
			.await
	}

	/// Whether the connection is open once the server has caught up.
	async fn is_open(&self, address: SocketAddr) -> bool {
		answer_another_client(address).await;
		self.stream.set_nonblocking(true).expect("nonblocking");
		let read = std::io::copy(&mut &*self.stream, &mut std::io::sink());
		self.stream.set_nonblocking(false).expect("blocking");
		read.is_err_and(|error| error.kind() == std::io::ErrorKind::WouldBlock)
	}
}

/// A whole request on a connection of its own.
async fn answer_another_client(address: SocketAddr) {
	let client = Client::connect(address);
	client.send(&http1_get("/"));
	assert!(client.receives("hello").await);
}

fn http1_get(path: &str) -> Vec<u8> {
	format!("GET {path} HTTP/1.1\r\nhost: test\r\n\r\n").into_bytes()
}

fn http2_frame(kind: u8, flags: u8, stream: u8, payload: &[u8]) -> Vec<u8> {
	let size = u8::try_from(payload.len()).expect("a short frame");
	[&[0, 0, size, kind, flags, 0, 0, 0, stream], payload].concat()
}

/// A HEADERS frame that is a whole `GET` request.
fn http2_get(stream: u8, path: &str) -> Vec<u8> {
	let length = u8::try_from(path.len()).expect("a short path");
	// `:method: GET`, `:scheme: http`, `:path`, and `:authority: test`.
	let fields = [
		b"\x82\x86\x04",
		&[length][..],
		path.as_bytes(),
		b"\x41\x04test",
	]
	.concat();
	http2_frame(HEADERS, END_STREAM | END_HEADERS, stream, &fields)
}

/// Each protocol, what its client sends first, and its request.
fn first_requests(path: &str) -> [(&'static str, &'static [u8], Vec<u8>); 2] {
	[
		("HTTP/1", b"", http1_get(path)),
		("HTTP/2", HTTP2_PREFACE, http2_get(1, path)),
	]
}

/// Answers once the deadline is long past.
async fn slow() -> &'static str {
	tokio::time::sleep(HEADER_READ_TIMEOUT * 2).await;
	"late"
}

/// Sends the start of its answer at once and the rest as late as [`slow`].
async fn events() -> Body {
	Body::from_stream(
		stream::once(async { "early" })
			.chain(stream::once(slow()))
			.map(Ok::<_, std::convert::Infallible>),
	)
}

/// Takes the connection over, or its stream on HTTP/2, as a WebSocket does,
/// and sends back what arrives.
async fn socket(mut request: Request) -> Response {
	let upgrade = hyper::upgrade::on(&mut request);
	tokio::spawn(async move {
		let upgraded = TokioIo::new(upgrade.await.expect("upgrade"));
		let (mut from, mut to) = tokio::io::split(upgraded);
		tokio::io::copy(&mut from, &mut to).await
	});

	if request.version() == Version::HTTP_2 {
		return StatusCode::OK.into_response();
	}

	(
		StatusCode::SWITCHING_PROTOCOLS,
		[(header::CONNECTION, "upgrade"), (header::UPGRADE, "echo")],
	)
		.into_response()
}

struct Server {
	address: SocketAddr,
	stop: oneshot::Sender<()>,
	serving: JoinHandle<Result<(), ServeError>>,
}

async fn serve() -> Server {
	let router = Router::new()
		.route("/", get(|| async { "hello" }))
		.route("/slow", get(slow))
		.route("/events", get(events))
		.route("/socket", any(socket));
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
		.await
		.expect("bind");
	let address = listener.local_addr().expect("address");
	let (stop, stopped) = oneshot::channel::<()>();
	let shutdown = GracefulShutdown::new()
		.drain_delay(Duration::ZERO)
		.without_grace_period()
		.signal(async move {
			let _ = stopped.await;
		});
	Server {
		address,
		stop,
		serving: tokio::spawn(serve_listener_with(listener, router, shutdown)),
	}
}

async fn closes_at_the_deadline(opening: &[u8]) {
	let server = serve().await;
	let client = Client::open(server.address, opening).await;

	advance(JUST_BEFORE).await;
	assert!(client.is_open(server.address).await, "closed too early");
	advance(MOMENT * 2).await;
	assert!(client.is_closed().await, "open after the deadline");
}

#[tokio::test(start_paused = true)]
async fn a_client_that_sends_nothing_is_disconnected() {
	closes_at_the_deadline(b"").await;
}

/// Three letters that could still become HTTP/2 or HTTP/1.
#[tokio::test(start_paused = true)]
async fn a_client_that_starts_an_http2_preface_is_disconnected() {
	closes_at_the_deadline(b"PRI").await;
}

#[tokio::test(start_paused = true)]
async fn an_http2_client_that_asks_for_nothing_is_disconnected() {
	closes_at_the_deadline(HTTP2_PREFACE).await;
}

/// The request is on its way when the time is up, and the server reads it
/// only then.
#[tokio::test(start_paused = true)]
async fn a_first_request_just_before_the_deadline_is_answered() {
	for (protocol, opening, request) in first_requests("/") {
		let server = serve().await;
		let client = Client::open(server.address, opening).await;

		advance(JUST_BEFORE).await;
		assert!(client.is_open(server.address).await, "{protocol}");
		client.send(&request);
		// Keeps the server, which shares this thread, from reading before
		// the clock moves, and gives the loopback time to deliver.
		std::thread::sleep(Duration::from_millis(50));
		advance(MOMENT * 2).await;
		assert!(client.receives("hello").await, "{protocol}");
	}
}

#[tokio::test(start_paused = true)]
async fn an_answer_may_take_longer_than_the_deadline() {
	for (protocol, opening, request) in first_requests("/slow") {
		let server = serve().await;
		let client = Client::open(server.address, &[opening, &request].concat()).await;

		advance(HEADER_READ_TIMEOUT + MOMENT).await;
		assert!(client.is_open(server.address).await, "{protocol}");
		advance(HEADER_READ_TIMEOUT).await;
		assert!(client.receives("late").await, "{protocol}");
	}
}

#[tokio::test(start_paused = true)]
async fn a_streaming_answer_outlives_the_deadline() {
	for (protocol, opening, request) in first_requests("/events") {
		let server = serve().await;
		let client = Client::open(server.address, &[opening, &request].concat()).await;
		assert!(client.receives("early").await, "{protocol}");

		advance(HEADER_READ_TIMEOUT + MOMENT).await;
		assert!(client.is_open(server.address).await, "{protocol}");
		advance(HEADER_READ_TIMEOUT).await;
		assert!(client.receives("late").await, "{protocol}");
	}
}

#[tokio::test(start_paused = true)]
async fn a_socket_outlives_the_deadline() {
	let message = b"still here";
	let http1 =
		b"GET /socket HTTP/1.1\r\nhost: test\r\nconnection: upgrade\r\nupgrade: echo\r\n\r\n";
	// `:method: CONNECT`, `:scheme: http`, `:path: /socket`,
	// `:authority: test`, and `:protocol: echo`.
	let http2 = http2_frame(
		HEADERS,
		END_HEADERS,
		1,
		b"\x02\x07CONNECT\x86\x04\x07/socket\x41\x04test\0\x09:protocol\x04echo",
	);

	for (protocol, opening, message) in [
		("HTTP/1", http1.to_vec(), message.to_vec()),
		(
			"HTTP/2",
			[HTTP2_PREFACE, &http2].concat(),
			http2_frame(DATA, 0, 1, message),
		),
	] {
		let server = serve().await;
		let client = Client::open(server.address, &opening).await;
		client.send(&message);
		assert!(client.receives("still here").await, "{protocol}");

		advance(HEADER_READ_TIMEOUT * 2).await;
		assert!(client.is_open(server.address).await, "{protocol}");
		client.send(&message);
		assert!(client.receives("still here").await, "{protocol}");
	}
}

/// On HTTP/1 the time for the next request starts again with each answer.
#[tokio::test(start_paused = true)]
async fn an_http1_connection_may_wait_as_long_for_each_next_request() {
	let server = serve().await;
	let client = Client::open(server.address, &http1_get("/")).await;
	assert!(client.receives("hello").await);

	for _ in 0..2 {
		advance(JUST_BEFORE).await;
		client.send(&http1_get("/"));
		assert!(client.receives("hello").await);
	}

	advance(JUST_BEFORE).await;
	assert!(client.is_open(server.address).await, "closed too early");
	advance(MOMENT * 2).await;
	assert!(client.is_closed().await, "open after the deadline");
}

#[tokio::test(start_paused = true)]
async fn an_http2_connection_may_stay_idle_after_its_first_request() {
	let server = serve().await;
	let opening = [HTTP2_PREFACE, &http2_get(1, "/")].concat();
	let client = Client::open(server.address, &opening).await;
	assert!(client.receives("hello").await);

	advance(HEADER_READ_TIMEOUT * 2).await;
	assert!(client.is_open(server.address).await);
	client.send(&http2_get(3, "/"));
	assert!(client.receives("hello").await);
}

/// The server waits for an HTTP/2 client to confirm that it's leaving. One
/// that never does holds the server up until the deadline, not for ever.
#[tokio::test(start_paused = true)]
async fn a_client_that_asks_for_nothing_does_not_keep_the_server_from_stopping() {
	let server = serve().await;
	let silent = Client::open(server.address, b"").await;
	let undecided = Client::open(server.address, b"PRI").await;
	let http2 = Client::open(server.address, HTTP2_PREFACE).await;

	server.stop.send(()).expect("signal");
	assert!(silent.is_closed().await);
	assert!(undecided.is_closed().await);
	assert!(!server.serving.is_finished());
	advance(HEADER_READ_TIMEOUT + MOMENT).await;
	assert!(http2.is_closed().await);
	server.serving.await.expect("join").expect("a clean stop");
}
