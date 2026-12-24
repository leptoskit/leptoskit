//! What goes over the WebSocket: a greeting each way, then the bytes of one
//! HTTP/2 connection.

use std::time::Duration;

use bytes::BytesMut;
use futures::SinkExt as _;
use futures::StreamExt as _;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::AsyncRead;
use tokio::io::AsyncReadExt as _;
use tokio::io::AsyncWrite;
use tokio::io::AsyncWriteExt as _;
use tokio::io::DuplexStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

/// Where a relay takes calls.
pub const PATH: &str = "/_leptoskit/relay/v1";

/// How often each side says that it is still there. Load balancers close a
/// quiet connection after a minute or so.
const BEAT: Duration = Duration::from_secs(20);

/// How long the other side can be quiet before it counts as gone.
const QUIET: Duration = Duration::from_secs(50);

/// How long a greeting can take.
const GREETING: Duration = Duration::from_secs(15);

/// About how many bytes go in one message.
const CHUNK: usize = 32 * 1024;

/// How much waits between the WebSocket and HTTP/2, in each direction.
const BUFFER: usize = 256 * 1024;

/// What a computer says first.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Hello {
	/// What its address is made from, as [`crate::Key::expose`] gives it.
	pub(crate) key: String,
	/// The names of its origins. The empty one is the id by itself.
	pub(crate) names: Vec<String>,
}

/// What the relay answers.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Answer {
	/// The origins' addresses, in the order of the names.
	Welcome {
		/// Each is an origin, such as `https://r-….example.com`.
		origins: Vec<String>,
	},
	/// It can't have them.
	Refused {
		/// Why, in words for a person.
		reason: String,
	},
}

/// Why a greeting didn't work out.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GreetingError {
	#[error("the other side said nothing for {} seconds", GREETING.as_secs())]
	Quiet,
	#[error("the other side closed the connection")]
	Closed,
	#[error("the other side said something else: {0}")]
	Unexpected(#[from] serde_json::Error),
	#[error(transparent)]
	Socket(#[from] Box<tokio_tungstenite::tungstenite::Error>),
}

pub(crate) async fn greet<S>(
	socket: &mut WebSocketStream<S>,
	greeting: &impl Serialize,
) -> Result<(), GreetingError>
where
	S: AsyncRead + AsyncWrite + Unpin,
{
	let text = serde_json::to_string(greeting)?;
	socket
		.send(Message::text(text))
		.await
		.map_err(|error| Box::new(error).into())
}

pub(crate) async fn greeting<T, S>(socket: &mut WebSocketStream<S>) -> Result<T, GreetingError>
where
	T: DeserializeOwned,
	S: AsyncRead + AsyncWrite + Unpin,
{
	let heard = async {
		loop {
			match socket.next().await {
				Some(Ok(Message::Text(text))) => return Ok(serde_json::from_str(&text)?),
				Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
				Some(Ok(_)) | None => return Err(GreetingError::Closed),
				Some(Err(error)) => return Err(Box::new(error).into()),
			}
		}
	};
	tokio::time::timeout(GREETING, heard)
		.await
		.unwrap_or(Err(GreetingError::Quiet))
}

/// A WebSocket as a stream of bytes, and the task that keeps them moving. It
/// ends when either side does.
pub(crate) fn bytes<S>(socket: WebSocketStream<S>) -> (DuplexStream, impl Future<Output = ()>)
where
	S: AsyncRead + AsyncWrite + Unpin,
{
	let (ours, theirs) = tokio::io::duplex(BUFFER);
	(ours, carry(socket, theirs))
}

async fn carry<S>(socket: WebSocketStream<S>, bytes: DuplexStream)
where
	S: AsyncRead + AsyncWrite + Unpin,
{
	let (mut sink, mut stream) = socket.split();
	let (mut from, mut to) = tokio::io::split(bytes);
	let sending = async {
		let mut buffer = BytesMut::with_capacity(CHUNK);
		let mut beat = tokio::time::interval(BEAT);

		loop {
			buffer.reserve(CHUNK);
			let message = tokio::select! {
				read = from.read_buf(&mut buffer) => match read {
					Ok(0) | Err(_) => break,
					Ok(_) => Message::binary(buffer.split().freeze()),
				},
				_ = beat.tick() => Message::Ping(bytes::Bytes::new()),
			};

			if sink.send(message).await.is_err() {
				return;
			}
		}

		let _ = sink.close().await;
	};
	let receiving = async {
		while let Ok(Some(Ok(message))) = tokio::time::timeout(QUIET, stream.next()).await {
			match message {
				Message::Binary(bytes) => {
					if to.write_all(&bytes).await.is_err() {
						return;
					}
				}
				Message::Close(_) => break,
				_ => {}
			}
		}

		let _ = to.shutdown().await;
	};
	tokio::select! {
		() = sending => {}
		() = receiving => {}
	}
}

/// The headers that are about one connection, so they aren't passed on.
const ONE_HOP: [&str; 8] = [
	"connection",
	"keep-alive",
	"proxy-authenticate",
	"proxy-authorization",
	"te",
	"trailer",
	"transfer-encoding",
	"upgrade",
];

/// Removes what is about one connection.
pub(crate) fn drop_one_hop(headers: &mut http::HeaderMap) {
	for name in ONE_HOP {
		headers.remove(name);
	}
}

/// Passes bytes between two connections that stopped speaking HTTP, once both
/// have.
pub(crate) fn join(one: hyper::upgrade::OnUpgrade, other: hyper::upgrade::OnUpgrade) {
	tokio::spawn(async move {
		if let Ok((one, other)) = tokio::try_join!(one, other) {
			let mut one = hyper_util::rt::TokioIo::new(one);
			let mut other = hyper_util::rt::TokioIo::new(other);
			let _ = tokio::io::copy_bidirectional(&mut one, &mut other).await;
		}
	});
}
