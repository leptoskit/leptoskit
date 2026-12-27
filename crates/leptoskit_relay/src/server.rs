//! The relay: it has the public addresses, and passes what comes to them on
//! to the computers that called.
//!
//! Serve [`Relay::router`] behind something that ends TLS for the domain and
//! every name right under it. One process holds all connections, so a second
//! one needs a domain of its own.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::response::Response;
use futures::future::BoxFuture;
use http::HeaderMap;
use http::HeaderValue;
use http::Method;
use http::StatusCode;
use http::Version;
use http::header;
use hyper::client::conn::http2::SendRequest;
use hyper::ext::Protocol;
use hyper_util::rt::TokioExecutor;
use hyper_util::rt::TokioIo;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;
use url::Url;

use crate::Key;
use crate::names;
use crate::wire;

/// The most origins one computer can have.
const ORIGINS: usize = 8;

/// Decides who gets an address.
pub trait Admit: Send + Sync + 'static {
	/// The account a credential belongs to, or why it isn't let in, in words
	/// for the person who runs the command.
	fn admit<'a>(&'a self, token: &'a str) -> BoxFuture<'a, Result<String, String>>;
}

/// Lets in everybody who has one secret, as a single account. For a relay of
/// your own.
#[derive(Clone)]
pub struct SharedSecret(String);

impl SharedSecret {
	/// Lets in whoever has `secret`.
	#[must_use]
	pub fn new(secret: impl Into<String>) -> Self {
		Self(secret.into())
	}
}

impl std::fmt::Debug for SharedSecret {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("SharedSecret(..)")
	}
}

impl Admit for SharedSecret {
	fn admit<'a>(&'a self, token: &'a str) -> BoxFuture<'a, Result<String, String>> {
		use subtle::ConstantTimeEq as _;
		let is_right = !self.0.is_empty() && bool::from(self.0.as_bytes().ct_eq(token.as_bytes()));
		let answer = is_right
			.then(|| "shared".to_owned())
			.ok_or_else(|| "that isn't this relay's secret".to_owned());
		Box::pin(async { answer })
	}
}

/// How a relay behaves.
#[derive(Clone, Debug)]
pub struct Options {
	/// What the addresses are under: `https://example.com` gives
	/// `https://r-….example.com`.
	pub base: Url,
	/// How many computers one account can connect at a time.
	pub computers: usize,
}

impl Options {
	/// Addresses under `base`, for up to 20 computers of each account.
	#[must_use]
	pub fn new(base: Url) -> Self {
		Self {
			base,
			computers: 20,
		}
	}
}

/// The computers that are connected right now.
#[derive(Clone)]
pub struct Relay(Arc<Shared>);

struct Shared {
	options: Options,
	admit: Box<dyn Admit>,
	computers: Mutex<Computers>,
}

#[derive(Default)]
struct Computers {
	by_id: HashMap<String, Computer>,
	/// Tells a computer's connections apart, so that one that ends late
	/// doesn't take a newer one with it.
	last: u64,
}

struct Computer {
	account: String,
	names: Vec<String>,
	connection: u64,
	send: SendRequest<Body>,
	/// Ends the connection when a newer one takes its place.
	_open: tokio::sync::oneshot::Sender<()>,
}

impl std::fmt::Debug for Relay {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Relay")
			.field("options", &self.0.options)
			.finish_non_exhaustive()
	}
}

impl Relay {
	/// A relay nobody has called yet.
	#[must_use]
	pub fn new(options: Options, admit: impl Admit) -> Self {
		Self(Arc::new(Shared {
			options,
			admit: Box::new(admit),
			computers: Mutex::default(),
		}))
	}

	/// How many computers are connected.
	#[must_use]
	pub fn connected(&self) -> usize {
		self.computers().by_id.len()
	}

	/// Everything the relay serves: the calls at [`crate::PATH`], `/healthz`,
	/// and the computers' own names.
	pub fn router(&self) -> Router {
		Router::new().fallback(serve).with_state(self.clone())
	}

	fn computers(&self) -> MutexGuard<'_, Computers> {
		self.0
			.computers
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
	}

	/// The label in front of the relay's domain, when a request is for a name
	/// under it.
	fn label<'a>(&self, host: &'a str) -> Option<&'a str> {
		let domain = self.0.options.base.host_str()?;
		let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
		let split = name.len().checked_sub(domain.len())?;
		let label = name.get(..split)?.strip_suffix('.')?;
		name.get(split..)?
			.eq_ignore_ascii_case(domain)
			.then_some(label)
	}

	/// The public origin of a label.
	fn origin(&self, label: &str) -> String {
		let base = &self.0.options.base;
		let host = base.host_str().unwrap_or_default();
		let port = base
			.port()
			.map(|port| format!(":{port}"))
			.unwrap_or_default();
		format!("{}://{label}.{host}{port}", base.scheme())
	}

	/// The connection of the computer a request is for.
	fn find(&self, id: &str, name: &str) -> Option<SendRequest<Body>> {
		self.computers()
			.by_id
			.get(id)
			.filter(|computer| computer.names.iter().any(|known| known == name))
			.map(|computer| computer.send.clone())
	}

	/// Whether an account has room for one more computer.
	fn has_room(&self, account: &str, id: &str) -> bool {
		let computers = self.computers();
		let others = computers
			.by_id
			.iter()
			.filter(|(known, computer)| computer.account == account && known.as_str() != id)
			.count();
		others < self.0.options.computers
	}
}

/// The host a request is for.
fn host(request: &Request) -> Option<String> {
	request
		.uri()
		.authority()
		.map(http::uri::Authority::as_str)
		.or_else(|| request.headers().get(header::HOST)?.to_str().ok())
		.map(str::to_ascii_lowercase)
}

async fn serve(State(relay): State<Relay>, request: Request) -> Response {
	let Some(host) = host(&request) else {
		return StatusCode::BAD_REQUEST.into_response();
	};

	if let Some(label) = relay.label(&host)
		&& let Some((id, name)) = names::parse(label)
	{
		return match relay.find(id, name) {
			Some(computer) => pass_on(computer, &host, &relay, request).await,
			None => nobody(),
		};
	}

	match request.uri().path() {
		"/healthz" => "ok".into_response(),
		wire::PATH => take_call(relay, request).await,
		_ => StatusCode::NOT_FOUND.into_response(),
	}
}

/// Whether a request opens a WebSocket.
fn is_socket(headers: &HeaderMap) -> bool {
	let says = |name: header::HeaderName, what: &str| {
		headers.get_all(name).iter().any(|value| {
			value
				.to_str()
				.unwrap_or_default()
				.split(',')
				.any(|part| part.trim().eq_ignore_ascii_case(what))
		})
	};
	says(header::CONNECTION, "upgrade") && says(header::UPGRADE, "websocket")
}

/// Lets a computer in.
async fn take_call(relay: Relay, mut request: Request) -> Response {
	let headers = request.headers();
	let (true, Some(key)) = (
		is_socket(headers),
		headers.get(header::SEC_WEBSOCKET_KEY).cloned(),
	) else {
		return (StatusCode::UPGRADE_REQUIRED, "this is a WebSocket\n").into_response();
	};
	let token = headers
		.get(header::AUTHORIZATION)
		.and_then(|value| value.to_str().ok())
		.and_then(|value| value.strip_prefix("Bearer "))
		.unwrap_or_default();
	let account = match relay.0.admit.admit(token).await {
		Ok(account) => account,
		Err(reason) => return (StatusCode::FORBIDDEN, reason).into_response(),
	};
	let upgrade = hyper::upgrade::on(&mut request);
	tokio::spawn(async move {
		if let Ok(upgraded) = upgrade.await {
			let socket =
				WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None).await;
			hold(relay, account, socket).await;
		}
	});
	(
		StatusCode::SWITCHING_PROTOCOLS,
		[
			(header::CONNECTION, "Upgrade".to_owned()),
			(header::UPGRADE, "websocket".to_owned()),
			(
				header::SEC_WEBSOCKET_ACCEPT,
				derive_accept_key(key.as_bytes()),
			),
		],
	)
		.into_response()
}

type Socket = WebSocketStream<TokioIo<hyper::upgrade::Upgraded>>;

/// Gives a computer its names, and holds its connection until it ends.
async fn hold(relay: Relay, account: String, mut socket: Socket) {
	let Ok(hello) = wire::greeting::<wire::Hello, _>(&mut socket).await else {
		return;
	};
	let id = match agree(&relay, &account, &hello) {
		Ok(id) => id,
		Err(reason) => {
			let refused = wire::Answer::Refused {
				reason: reason.to_owned(),
			};
			let _ = wire::greet(&mut socket, &refused).await;
			let _ = socket.close(None).await;
			return;
		}
	};
	let origins = hello
		.names
		.iter()
		.map(|name| relay.origin(&names::label(&id, name)))
		.collect();

	if wire::greet(&mut socket, &wire::Answer::Welcome { origins })
		.await
		.is_err()
	{
		return;
	}

	let (bytes, carry) = wire::bytes(socket);
	// Moves the bytes from here on, which the handshake needs already.
	let mut carry = tokio::spawn(carry);
	let mut http2 = hyper::client::conn::http2::Builder::new(TokioExecutor::new());
	http2.adaptive_window(true);
	let Ok((send, connection)) = http2.handshake::<_, Body>(TokioIo::new(bytes)).await else {
		return;
	};
	let (open, replaced) = tokio::sync::oneshot::channel();
	let number = {
		let mut computers = relay.computers();
		computers.last += 1;
		let connection = computers.last;
		computers.by_id.insert(
			id.clone(),
			Computer {
				account,
				names: hello.names,
				connection,
				send,
				_open: open,
			},
		);
		connection
	};
	tokio::select! {
		_ = connection => {}
		_ = &mut carry => {}
		_ = replaced => {}
	}
	carry.abort();
	let mut computers = relay.computers();

	if computers
		.by_id
		.get(&id)
		.is_some_and(|computer| computer.connection == number)
	{
		computers.by_id.remove(&id);
	}
}

/// The id a computer gets, or why it gets none.
fn agree(relay: &Relay, account: &str, hello: &wire::Hello) -> Result<String, &'static str> {
	let key: Key = hello.key.parse()?;

	if hello.names.is_empty() || hello.names.len() > ORIGINS {
		return Err("a computer has between one and eight addresses");
	}

	if !hello.names.iter().all(|name| names::is_name(name)) {
		return Err("a name is up to 16 lowercase letters and digits");
	}

	let id = names::id(account, &key);
	relay
		.has_room(account, &id)
		.then_some(id)
		.ok_or("too many reviews of this account are shared right now")
}

/// Passes a request on to the computer it is for.
async fn pass_on(
	mut computer: SendRequest<Body>,
	host: &str,
	relay: &Relay,
	mut request: Request,
) -> Response {
	let socket = is_socket(request.headers());
	let visitor = socket.then(|| hyper::upgrade::on(&mut request));
	let (mut parts, body) = request.into_parts();
	let path = parts
		.uri
		.path_and_query()
		.map_or("/", http::uri::PathAndQuery::as_str);
	let Ok(uri) = format!("{}://{host}{path}", relay.0.options.base.scheme()).parse() else {
		return StatusCode::BAD_REQUEST.into_response();
	};
	parts.uri = uri;
	parts.version = Version::HTTP_2;
	parts.extensions.clear();
	wire::drop_one_hop(&mut parts.headers);
	parts.headers.remove(header::HOST);
	let body = if socket {
		parts.method = Method::CONNECT;
		parts.extensions.insert(Protocol::from_static("websocket"));
		Body::empty()
	} else {
		body
	};
	let answer = computer
		.send_request(Request::from_parts(parts, body))
		.await;
	let Ok(mut response) = answer else {
		return nobody();
	};

	if let Some(visitor) = visitor
		&& response.status() == StatusCode::OK
	{
		wire::join(visitor, hyper::upgrade::on(&mut response));
		*response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
		wire::drop_one_hop(response.headers_mut());
		response
			.headers_mut()
			.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
		response
			.headers_mut()
			.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
	} else {
		wire::drop_one_hop(response.headers_mut());
	}

	keep_apart(response.headers_mut());
	let (mut parts, body) = response.into_parts();
	parts.version = Version::HTTP_11;
	parts.extensions.clear();
	Response::from_parts(parts, Body::new(body))
}

/// Keeps one address's cookies from the others under the domain, and all of
/// them out of search engines.
fn keep_apart(headers: &mut HeaderMap) {
	let cookies: Vec<HeaderValue> = headers
		.get_all(header::SET_COOKIE)
		.iter()
		.filter_map(|cookie| {
			let own: Vec<&str> = cookie
				.to_str()
				.ok()?
				.split(';')
				.filter(|part| {
					!part
						.trim_start()
						.get(..7)
						.is_some_and(|name| name.eq_ignore_ascii_case("domain="))
				})
				.collect();
			HeaderValue::from_str(&own.join(";")).ok()
		})
		.collect();
	headers.remove(header::SET_COOKIE);

	for cookie in cookies {
		headers.append(header::SET_COOKIE, cookie);
	}

	headers.insert("x-robots-tag", HeaderValue::from_static("noindex"));
}

/// What an address says when its computer isn't there.
fn nobody() -> Response {
	const PAGE: &str = "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\">\
		<meta name=\"viewport\" content=\"width=device-width\"><meta http-equiv=\"refresh\" content=\"5\">\
		<title>Not running</title><style>body{font:16px/1.5 system-ui;max-width:32rem;margin:20vh auto;\
		padding:0 1.5rem;color-scheme:light dark}</style><h1>This isn't running right now</h1>\
		<p>The computer that shares it is off, or the command that shares it has stopped. The address \
		stays the same, and this page opens it when it is back.</p></html>";
	(
		StatusCode::SERVICE_UNAVAILABLE,
		[
			(header::CONTENT_TYPE, "text/html; charset=utf-8"),
			(header::CACHE_CONTROL, "no-store"),
			(header::RETRY_AFTER, "5"),
		],
		PAGE,
	)
		.into_response()
}
