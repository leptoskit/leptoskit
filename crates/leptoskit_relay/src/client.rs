//! The computer's side: it calls the relay, and answers what comes back from
//! servers of its own.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use futures::future::BoxFuture;
use http::HeaderValue;
use http::Method;
use http::Request;
use http::Response;
use http::StatusCode;
use http::Version;
use http::header;
use http_body_util::BodyExt as _;
use http_body_util::Empty;
use http_body_util::combinators::BoxBody;
use hyper::body::Bytes;
use hyper::body::Incoming;
use hyper::ext::Protocol;
use hyper::service::service_fn;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use hyper_util::rt::TokioIo;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::Role;
use url::Url;

use crate::Key;
use crate::wire;

/// How long the relay has to answer a call.
const CALL: Duration = Duration::from_secs(30);

/// The longest wait before calling a relay again.
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// How many requests can be open at once, over all origins.
const REQUESTS: u32 = 512;

/// The relay to call, and what lets this computer in.
#[derive(Clone, Debug)]
pub struct Pass {
	/// The relay's address, such as `https://relay.example.com`.
	pub relay: Url,
	/// What it asks for. Kept out of `Debug`.
	pub token: Token,
}

/// A credential. `Debug` doesn't show it.
#[derive(Clone)]
pub struct Token(String);

impl Token {
	/// Wraps a credential.
	#[must_use]
	pub fn new(token: impl Into<String>) -> Self {
		Self(token.into())
	}
}

impl std::fmt::Debug for Token {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Token(..)")
	}
}

/// Gets a pass. Asked again for every call, so a pass can be short-lived.
pub type Passes = Arc<dyn Fn() -> BoxFuture<'static, Result<Pass, String>> + Send + Sync>;

/// A server on this computer that gets a public address.
#[derive(Clone, Debug)]
pub struct Origin {
	/// What its address ends with, such as `before`: up to 16 lowercase
	/// letters and digits. One origin can have the empty name.
	pub name: String,
	/// Where the server listens.
	pub address: SocketAddr,
}

/// What to share, and where.
#[derive(Clone)]
pub struct Options {
	/// How to get in at a relay.
	pub passes: Passes,
	/// What the addresses are made from.
	pub key: Key,
	/// The servers to share.
	pub origins: Vec<Origin>,
}

impl std::fmt::Debug for Options {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Options")
			.field("origins", &self.origins)
			.finish_non_exhaustive()
	}
}

/// Why there is no public address.
#[derive(Debug, thiserror::Error)]
pub enum Error {
	/// Nothing lets this computer in.
	#[error("{0}")]
	Pass(String),
	/// The relay can't be reached.
	#[error("couldn't reach the relay: {0}")]
	Unreachable(String),
	/// The relay answered, and said no.
	#[error("the relay said no: {0}")]
	Refused(String),
}

/// What happens to a [`Tunnel`] while it runs.
#[derive(Debug)]
pub enum Event {
	/// The connection is gone. It is made again, at the same addresses.
	Lost,
	/// It couldn't be made again yet.
	Failed(Error),
	/// The addresses work again.
	Back,
}

/// This computer's public addresses.
#[derive(Debug)]
pub struct Tunnel {
	options: Options,
	line: Line,
}

/// One connection to the relay.
struct Line {
	socket: WebSocketStream<reqwest::Upgraded>,
	/// The public origins, in the order of [`Options::origins`].
	origins: Vec<String>,
}

impl std::fmt::Debug for Line {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Line")
			.field("origins", &self.origins)
			.finish_non_exhaustive()
	}
}

/// Calls the relay and gets this computer's public addresses. They answer
/// once [`Tunnel::serve`] runs.
///
/// # Errors
///
/// When there is no pass, or the relay can't be reached or says no.
pub async fn open(options: Options) -> Result<Tunnel, Error> {
	let line = call(&options).await?;
	Ok(Tunnel { options, line })
}

impl Tunnel {
	/// The public address of an origin, such as `https://r-….example.com`.
	#[must_use]
	pub fn origin(&self, name: &str) -> Option<&str> {
		self.options
			.origins
			.iter()
			.position(|origin| origin.name == name)
			.and_then(|index| self.line.origins.get(index))
			.map(String::as_str)
	}

	/// Answers what comes to the public addresses, for as long as this runs.
	/// A connection that breaks is made again.
	pub async fn serve(self, mut happened: impl FnMut(Event) + Send) {
		let Self { options, line } = self;
		let mut line = Some(line);
		let mut wait = Duration::from_secs(1);

		loop {
			if let Some(line) = line.take() {
				answer(&options, line).await;
				happened(Event::Lost);
				wait = Duration::from_secs(1);
			}

			tokio::time::sleep(wait).await;

			match call(&options).await {
				Ok(made) => {
					happened(Event::Back);
					line = Some(made);
				}
				Err(error) => {
					happened(Event::Failed(error));
					wait = (wait * 2).min(LONGEST_WAIT);
				}
			}
		}
	}
}

/// Makes the connection and says hello.
async fn call(options: &Options) -> Result<Line, Error> {
	let pass = (options.passes)().await.map_err(Error::Pass)?;
	tokio::time::timeout(CALL, dial(&pass, options))
		.await
		.unwrap_or_else(|_| Err(Error::Unreachable("it didn't answer in time".to_owned())))
}

async fn dial(pass: &Pass, options: &Options) -> Result<Line, Error> {
	let unreachable = |error: &dyn std::error::Error| Error::Unreachable(chain(error));
	let mut nonce = [0; 16];
	getrandom::fill(&mut nonce).map_err(|error| Error::Unreachable(error.to_string()))?;
	let mut url = pass.relay.clone();
	url.set_path(wire::PATH);
	let response = reqwest::Client::builder()
		// Only HTTP/1.1 has the `Upgrade` header.
		.http1_only()
		.redirect(reqwest::redirect::Policy::none())
		.build()
		.map_err(|error| unreachable(&error))?
		.get(url)
		.bearer_auth(&pass.token.0)
		.header(header::CONNECTION, "Upgrade")
		.header(header::UPGRADE, "websocket")
		.header(header::SEC_WEBSOCKET_VERSION, "13")
		.header(header::SEC_WEBSOCKET_KEY, BASE64_STANDARD.encode(nonce))
		.send()
		.await
		.map_err(|error| unreachable(&error))?;
	let status = response.status();

	if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
		return Err(Error::Refused(
			response.text().await.unwrap_or_default().trim().to_owned(),
		));
	}

	if status != StatusCode::SWITCHING_PROTOCOLS {
		return Err(Error::Unreachable(format!(
			"it answered {status}, so it may not be a relay"
		)));
	}

	let upgraded = response
		.upgrade()
		.await
		.map_err(|error| unreachable(&error))?;
	let mut socket = WebSocketStream::from_raw_socket(upgraded, Role::Client, None).await;
	let hello = wire::Hello {
		key: options.key.expose(),
		names: options
			.origins
			.iter()
			.map(|origin| origin.name.clone())
			.collect(),
	};
	wire::greet(&mut socket, &hello)
		.await
		.map_err(|error| unreachable(&error))?;

	match wire::greeting(&mut socket)
		.await
		.map_err(|error| unreachable(&error))?
	{
		wire::Answer::Welcome { origins } if origins.len() == options.origins.len() => {
			Ok(Line { socket, origins })
		}
		wire::Answer::Welcome { .. } => Err(Error::Unreachable(
			"it gave another number of addresses than it was asked for".to_owned(),
		)),
		wire::Answer::Refused { reason } => Err(Error::Refused(reason)),
	}
}

/// An error with what caused it: `reqwest` keeps the useful part there.
fn chain(error: &dyn std::error::Error) -> String {
	let mut text = error.to_string();
	let mut cause = error.source();

	while let Some(error) = cause {
		text = format!("{text}: {error}");
		cause = error.source();
	}

	text
}

type Local = Client<HttpConnector, BoxBody<Bytes, hyper::Error>>;

/// Answers the requests of one connection until it ends.
async fn answer(options: &Options, line: Line) {
	let hosts: HashMap<String, SocketAddr> = line
		.origins
		.iter()
		.zip(&options.origins)
		.filter_map(|(public, origin)| Some((authority(public)?, origin.address)))
		.collect();
	let hosts = Arc::new(hosts);
	let local: Local = Client::builder(TokioExecutor::new()).build_http();
	let service = service_fn(move |request| {
		let (hosts, local) = (Arc::clone(&hosts), local.clone());
		async move { Ok::<_, Infallible>(pass_on(&hosts, &local, request).await) }
	});
	let (bytes, carry) = wire::bytes(line.socket);
	let connection = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
		.enable_connect_protocol()
		.max_concurrent_streams(REQUESTS)
		.adaptive_window(true)
		.serve_connection(TokioIo::new(bytes), service);
	tokio::select! {
		_ = connection => {}
		() = carry => {}
	}
}

/// The host and port of an origin, as a request names them.
fn authority(origin: &str) -> Option<String> {
	let uri: http::Uri = origin.parse().ok()?;
	Some(uri.authority()?.as_str().to_ascii_lowercase())
}

/// Passes a request on to the server it is for.
async fn pass_on(
	hosts: &HashMap<String, SocketAddr>,
	local: &Local,
	mut request: Request<Incoming>,
) -> Response<BoxBody<Bytes, hyper::Error>> {
	let scheme = request.uri().scheme_str().unwrap_or("https").to_owned();
	let Some((host, address)) = request.uri().authority().and_then(|authority| {
		let host = authority.as_str().to_ascii_lowercase();
		let address = *hosts.get(&host)?;
		Some((host, address))
	}) else {
		return nothing(StatusCode::MISDIRECTED_REQUEST);
	};
	// HTTP/2 opens a WebSocket with `CONNECT`, and HTTP/1.1 with `Upgrade`.
	let socket = request.extensions().get::<Protocol>().cloned();
	let theirs = socket.is_some().then(|| hyper::upgrade::on(&mut request));
	let (mut parts, body) = request.into_parts();
	let path = parts
		.uri
		.path_and_query()
		.map_or("/", http::uri::PathAndQuery::as_str);
	let (Ok(uri), Ok(host)) = (
		format!("http://{address}{path}").parse(),
		HeaderValue::from_str(&host),
	) else {
		return nothing(StatusCode::BAD_REQUEST);
	};
	parts.uri = uri;
	parts.version = Version::HTTP_11;
	parts.extensions.clear();
	wire::drop_one_hop(&mut parts.headers);
	parts.headers.insert(header::HOST, host.clone());
	parts.headers.insert("x-forwarded-host", host);

	if let Ok(scheme) = HeaderValue::from_str(&scheme) {
		parts.headers.insert("x-forwarded-proto", scheme);
	}

	let body = if let Some(protocol) = &socket {
		parts.method = Method::GET;
		parts
			.headers
			.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));

		if let Ok(protocol) = HeaderValue::from_str(protocol.as_str()) {
			parts.headers.insert(header::UPGRADE, protocol);
		}

		empty()
	} else {
		body.boxed()
	};
	let Ok(mut response) = local.request(Request::from_parts(parts, body)).await else {
		return nothing(StatusCode::BAD_GATEWAY);
	};

	if let Some(theirs) = theirs {
		if response.status() == StatusCode::SWITCHING_PROTOCOLS {
			wire::join(theirs, hyper::upgrade::on(&mut response));
			*response.status_mut() = StatusCode::OK;
		} else if response.status().is_success() {
			// Success would mean that the WebSocket is open.
			return nothing(StatusCode::BAD_GATEWAY);
		}
	}

	let (mut parts, body) = response.into_parts();
	wire::drop_one_hop(&mut parts.headers);
	parts.version = Version::HTTP_2;
	Response::from_parts(parts, body.boxed())
}

fn empty() -> BoxBody<Bytes, hyper::Error> {
	Empty::new().map_err(|never| match never {}).boxed()
}

fn nothing(status: StatusCode) -> Response<BoxBody<Bytes, hyper::Error>> {
	let mut response = Response::new(empty());
	*response.status_mut() = status;
	response
}
