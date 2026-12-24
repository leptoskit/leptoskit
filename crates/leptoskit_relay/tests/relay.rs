//! A computer behind a relay, asked as a browser would.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::extract::ws::WebSocketUpgrade;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse as _;
use axum::routing::any;
use axum::routing::get;
use axum::routing::post;
use futures::SinkExt as _;
use futures::StreamExt as _;
use leptoskit_relay::Key;
use leptoskit_relay::client;
use leptoskit_relay::client::Origin;
use leptoskit_relay::client::Pass;
use leptoskit_relay::client::Token;
use leptoskit_relay::client::Tunnel;
use leptoskit_relay::server::Options;
use leptoskit_relay::server::Relay;
use leptoskit_relay::server::SharedSecret;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;

const SECRET: &str = "a secret";

async fn listen(router: Router) -> (SocketAddr, JoinHandle<()>) {
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let address = listener.local_addr().unwrap();
	let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
	(address, task)
}

/// A relay for `example.test`, which nothing resolves: every request here
/// goes to its address and names the host itself.
struct World {
	relay: Relay,
	address: SocketAddr,
	browser: reqwest::Client,
}

impl World {
	async fn new() -> Self {
		Self::with(|_| {}).await
	}

	async fn with(change: impl FnOnce(&mut Options)) -> Self {
		let mut options = Options::new("http://example.test".parse().unwrap());
		change(&mut options);
		let relay = Relay::new(options, SharedSecret::new(SECRET));
		let (address, _) = listen(relay.router()).await;
		Self {
			relay,
			address,
			browser: reqwest::Client::builder().no_proxy().build().unwrap(),
		}
	}

	fn options(&self, key: &Key, token: &str, origins: Vec<Origin>) -> client::Options {
		let pass = Pass {
			relay: format!("http://{}", self.address).parse().unwrap(),
			token: Token::new(token),
		};
		client::Options {
			passes: Arc::new(move || {
				let pass = pass.clone();
				Box::pin(async move { Ok(pass) })
			}),
			key: key.clone(),
			origins,
		}
	}

	async fn open(&self, key: &Key, origins: Vec<Origin>) -> Tunnel {
		client::open(self.options(key, SECRET, origins))
			.await
			.unwrap()
	}

	fn get(&self, origin: &str, path: &str) -> reqwest::RequestBuilder {
		self.browser
			.get(format!("http://{}{path}", self.address))
			.header(header::HOST, origin.strip_prefix("http://").unwrap())
	}
}

fn origin(name: &str, address: SocketAddr) -> Origin {
	Origin {
		name: name.to_owned(),
		address,
	}
}

async fn app(says: &'static str) -> SocketAddr {
	let router =
		Router::new()
			.route("/", get(move || async move { says }))
			.route(
				"/seen",
				get(|headers: HeaderMap| async move {
					let header = |name: &str| {
						headers
							.get(name)
							.map(|value| value.to_str().unwrap().to_owned())
							.unwrap_or_default()
					};
					format!(
						"{} {} {}",
						header("host"),
						header("x-forwarded-proto"),
						header("cookie")
					)
				}),
			)
			.route(
				"/sign-in",
				get(|| async {
					(
						[(header::SET_COOKIE, "id=1; Domain=example.test; Path=/")],
						"in",
					)
				}),
			)
			.route(
				"/length",
				post(|body: axum::body::Bytes| async move { body.len().to_string() })
					.layer(axum::extract::DefaultBodyLimit::disable()),
			)
			.route(
				"/drip",
				get(|| async {
					let first = futures::stream::iter([Ok::<_, std::io::Error>("first")]);
					Body::from_stream(first.chain(futures::stream::pending()))
				}),
			)
			.route(
				"/echo",
				any(|request: Request| async move {
					let (mut parts, _) = request.into_parts();
					let upgrade = <WebSocketUpgrade as axum::extract::FromRequestParts<()>>::from_request_parts(
					&mut parts, &(),
				)
				.await;
					match upgrade {
						Ok(upgrade) => upgrade
							.protocols(["echo"])
							.on_upgrade(|mut socket| async move {
								while let Some(Ok(message)) = socket.recv().await {
									if socket.send(message).await.is_err() {
										break;
									}
								}
							})
							.into_response(),
						Err(refused) => refused.into_response(),
					}
				}),
			);
	listen(router).await.0
}

async fn text(request: reqwest::RequestBuilder) -> String {
	let response = request.send().await.unwrap();
	assert_eq!(response.status(), StatusCode::OK);
	response.text().await.unwrap()
}

#[tokio::test]
async fn each_name_opens_its_own_server() {
	let world = World::new().await;
	let (page, before) = (app("the page").await, app("before").await);
	let tunnel = world
		.open(
			&Key::fresh().unwrap(),
			vec![origin("", page), origin("before", before)],
		)
		.await;
	let (public, public_before) = (
		tunnel.origin("").unwrap().to_owned(),
		tunnel.origin("before").unwrap().to_owned(),
	);
	assert_eq!(tunnel.origin("after"), None);
	assert_eq!(
		public_before,
		public.replace(".example.test", "-before.example.test")
	);
	tokio::spawn(tunnel.serve(|_| {}));

	assert_eq!(text(world.get(&public, "/")).await, "the page");
	assert_eq!(text(world.get(&public_before, "/")).await, "before");
	// The server sees the address people see, and what they sent.
	assert_eq!(
		text(world.get(&public, "/seen").header(header::COOKIE, "a=b")).await,
		format!("{} http a=b", public.strip_prefix("http://").unwrap())
	);

	let other = public.replace(".example.test", "-after.example.test");
	let response = world.get(&other, "/").send().await.unwrap();
	assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn bodies_stream_in_both_directions() {
	let world = World::new().await;
	let tunnel = world
		.open(
			&Key::fresh().unwrap(),
			vec![origin("", app("the page").await)],
		)
		.await;
	let public = tunnel.origin("").unwrap().to_owned();
	tokio::spawn(tunnel.serve(|_| {}));

	// This body never ends, and holds up nothing else.
	let mut drip = world.get(&public, "/drip").send().await.unwrap();
	let first = tokio::time::timeout(Duration::from_secs(5), drip.chunk()).await;
	assert_eq!(first.unwrap().unwrap().unwrap(), "first");

	let big = vec![7; 6 * 1024 * 1024];
	let length = world
		.browser
		.post(format!("http://{}/length", world.address))
		.header(header::HOST, public.strip_prefix("http://").unwrap())
		.body(big.clone());
	assert_eq!(text(length).await, big.len().to_string());
}

#[tokio::test]
async fn a_websocket_works_through_it() {
	let world = World::new().await;
	let tunnel = world
		.open(
			&Key::fresh().unwrap(),
			vec![origin("", app("the page").await)],
		)
		.await;
	let host = tunnel
		.origin("")
		.unwrap()
		.strip_prefix("http://")
		.unwrap()
		.to_owned();
	tokio::spawn(tunnel.serve(|_| {}));

	let mut request = format!("ws://{host}/echo").into_client_request().unwrap();
	request
		.headers_mut()
		.insert(header::SEC_WEBSOCKET_PROTOCOL, "echo".parse().unwrap());
	let stream = tokio::net::TcpStream::connect(world.address).await.unwrap();
	let (mut socket, response) = tokio_tungstenite::client_async(request, stream)
		.await
		.unwrap();
	assert_eq!(response.headers()[header::SEC_WEBSOCKET_PROTOCOL], "echo");

	for word in ["one", "two"] {
		socket.send(Message::text(word)).await.unwrap();
		assert_eq!(
			socket.next().await.unwrap().unwrap(),
			Message::text(word),
			"{word}"
		);
	}

	let mut request = format!("ws://{host}/").into_client_request().unwrap();
	request.headers_mut().remove(header::ORIGIN);
	let stream = tokio::net::TcpStream::connect(world.address).await.unwrap();
	// A page isn't a WebSocket.
	assert!(
		tokio_tungstenite::client_async(request, stream)
			.await
			.is_err()
	);
}

#[tokio::test]
async fn cookies_stay_with_one_address() {
	let world = World::new().await;
	let tunnel = world
		.open(
			&Key::fresh().unwrap(),
			vec![origin("", app("the page").await)],
		)
		.await;
	let public = tunnel.origin("").unwrap().to_owned();
	tokio::spawn(tunnel.serve(|_| {}));
	let response = world.get(&public, "/sign-in").send().await.unwrap();
	assert_eq!(response.headers()[header::SET_COOKIE], "id=1; Path=/");
	assert_eq!(response.headers()["x-robots-tag"], "noindex");
}

#[tokio::test]
async fn an_address_survives_a_restart_and_a_broken_connection() {
	let world = World::new().await;
	let key = Key::fresh().unwrap();
	let page = app("the page").await;
	let first = world.open(&key, vec![origin("", page)]).await;
	let public = first.origin("").unwrap().to_owned();
	let (told, mut events) = tokio::sync::mpsc::unbounded_channel();
	let first = tokio::spawn(first.serve(move |event| {
		let _ = told.send(format!("{event:?}"));
	}));
	assert_eq!(text(world.get(&public, "/")).await, "the page");

	// A newer connection with the same key takes the address over, and the
	// older one notices.
	let second = world.open(&key, vec![origin("", app("newer").await)]).await;
	assert_eq!(second.origin(""), Some(public.as_str()));
	let second = tokio::spawn(second.serve(|_| {}));
	assert_eq!(events.recv().await.unwrap(), "Lost");
	first.abort();
	assert_eq!(world.relay.connected(), 1);
	assert_eq!(text(world.get(&public, "/")).await, "newer");

	second.abort();
	let _ = second.await;

	for _ in 0..100 {
		if world.relay.connected() == 0 {
			break;
		}

		tokio::time::sleep(Duration::from_millis(20)).await;
	}

	let gone = world.get(&public, "/").send().await.unwrap();
	assert_eq!(gone.status(), StatusCode::SERVICE_UNAVAILABLE);
	assert!(gone.text().await.unwrap().contains("isn't running"));
}

#[tokio::test]
async fn only_who_is_let_in_gets_an_address() {
	let world = World::with(|options| options.computers = 1).await;
	let page = app("the page").await;
	let key = Key::fresh().unwrap();
	let refused = client::open(world.options(&key, "wrong", vec![origin("", page)]))
		.await
		.unwrap_err();
	assert_eq!(
		refused.to_string(),
		"the relay said no: that isn't this relay's secret"
	);

	let named = client::open(world.options(&key, SECRET, vec![origin("Not A Name", page)]))
		.await
		.unwrap_err();
	assert!(named.to_string().contains("lowercase letters"), "{named}");

	let first = world.open(&key, vec![origin("", page)]).await;
	tokio::spawn(first.serve(|_| {}));

	for _ in 0..100 {
		if world.relay.connected() == 1 {
			break;
		}

		tokio::time::sleep(Duration::from_millis(20)).await;
	}

	let second =
		client::open(world.options(&Key::fresh().unwrap(), SECRET, vec![origin("", page)]))
			.await
			.unwrap_err();
	assert!(second.to_string().contains("too many"), "{second}");
	// The computer that is connected can always come back.
	world.open(&key, vec![origin("", page)]).await;
}
