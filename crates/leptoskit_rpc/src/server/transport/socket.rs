//! `GET /live`: a session over a WebSocket. The socket's text messages are
//! client frames, and every server frame is one text message back.

use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use axum::extract::FromRequestParts;
use axum::extract::State;
use axum::extract::WebSocketUpgrade;
use axum::extract::ws::Message;
use axum::extract::ws::WebSocket;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use futures::SinkExt;
use futures::StreamExt;
use futures::stream::SplitSink;
use leptoskit_wire::SchemaCache;
use tokio::sync::mpsc;

use super::Host;
use super::INCOMING;
use super::Incoming;
use super::OUTGOING;
use super::Opened;
use super::Outbound;
use crate::live::ClientFrame;
use crate::live::FrameReassembler;
use crate::live::MAX_FRAME_BYTES;
use crate::live::Reassembled;
use crate::live::SUBPROTOCOL;
use crate::live::WIRE_SUBPROTOCOL;
use crate::live::WS_CHUNK_BYTES;
use crate::live::WireError;
use crate::live::chunk_binary_frame;
use crate::live::decode_wire_frame_cached;
use crate::live::encode_wire_frame_cached;
use crate::server::Identity;

/// How long a closed socket keeps reading for the client's close before
/// it is dropped anyway.
const LINGER: Duration = Duration::from_secs(5);

/// Maximum queued [`Outbound`] items drained into a single WebSocket flush.
const MAX_WRITE_BATCH_ITEMS: usize = 32;

/// Maximum WebSocket messages fed before issuing a flush.
const MAX_WRITE_BATCH_MESSAGES: usize = 64;

pub(crate) async fn upgrade<H: Host>(
	State(live): State<H>,
	request: axum::extract::Request,
) -> Response {
	let (mut parts, _body) = request.into_parts();

	if !live.origin_ok(&parts.headers) {
		return StatusCode::FORBIDDEN.into_response();
	}

	let identity = match live.identifier().identify(&parts).await {
		Ok(identity) => identity,
		Err(error) => return crate::server::failure(&error),
	};

	if let Some(error) = super::refuse_service(&identity) {
		return crate::server::failure(&error);
	}

	let address = live.guards().address(&parts);

	let websocket = match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
		Ok(websocket) => websocket,
		Err(rejection) => return rejection.into_response(),
	};

	// A message just over the frame limit is read and answered with why;
	// one far over it ends the connection before it is buffered, rather than
	// at axum's 64 MiB default. Prefer LKW v1 binary wire when offered by the
	// client, falling back cleanly to JSON.
	websocket
		.protocols([WIRE_SUBPROTOCOL, SUBPROTOCOL])
		.max_message_size(2 * MAX_FRAME_BYTES)
		.max_frame_size(2 * MAX_FRAME_BYTES)
		.on_upgrade(move |socket| async move { run(live, socket, identity, address).await })
}

/// Runs one socket's session on `live` until either side closes it.
async fn run<H: Host>(
	live: H,
	socket: WebSocket,
	identity: Identity,
	address: Option<std::net::IpAddr>,
) {
	let wire = socket
		.protocol()
		.and_then(|value| value.to_str().ok())
		.is_some_and(|proto| proto == WIRE_SUBPROTOCOL);
	let number = live.next_number();
	let (out, mut outgoing) = mpsc::channel::<Outbound>(OUTGOING);
	let (frames, incoming) = mpsc::channel::<Incoming>(INCOMING);
	let (mut sink, mut stream) = socket.split();

	let stall = live.stall();
	let writer = tokio::spawn(async move {
		let mut next_transfer_id = 1_u32;
		let mut tx_schema_cache = SchemaCache::new();

		while let Some(first) = outgoing.recv().await {
			let mut queued_messages = 0_usize;
			let mut batch_items = 0_usize;
			let mut next_outbound = Some(first);

			while let Some(outbound) = next_outbound.take() {
				let messages =
					encode_outbound(outbound, wire, &mut next_transfer_id, &mut tx_schema_cache);
				let Some(fed) = feed_outbound_messages(&mut sink, messages, stall).await else {
					return;
				};
				queued_messages += fed;
				batch_items += 1;

				if batch_items < MAX_WRITE_BATCH_ITEMS && queued_messages < MAX_WRITE_BATCH_MESSAGES
				{
					next_outbound = outgoing.try_recv().ok();
				}
			}

			if queued_messages > 0
				&& !matches!(tokio::time::timeout(stall, sink.flush()).await, Ok(Ok(())))
			{
				return;
			}
		}

		let _ = tokio::time::timeout(stall, sink.close()).await;
	});

	let reader = tokio::spawn(async move {
		let mut frames = Some(frames);
		let mut reassembler = FrameReassembler::new();
		let mut rx_schema_cache = SchemaCache::new();

		while let Some(Ok(message)) = stream.next().await {
			// Once the session has ended, what the client still sends is
			// read and dropped until its close arrives (see [`LINGER`]).
			let Some(open) = &frames else {
				if matches!(message, Message::Close(_)) {
					break;
				}

				continue;
			};

			if matches!(message, Message::Close(_)) {
				break;
			}

			let Some(incoming) =
				decode_message(message, wire, &mut reassembler, &mut rx_schema_cache)
			else {
				continue;
			};

			if open.send(incoming).await.is_err() {
				frames = None;
			}
		}
	});

	live.serve(Opened {
		number,
		connection: format!("live-{number}"),
		identity,
		frames: incoming,
		out,
		resume_floor: None,
		row_patches: wire,
		caller: Arc::new(Mutex::new(None)),
		address,
	})
	.await;

	// The writer ends with the server's close. Dropping the socket while
	// the client's frames sit unread makes the kernel reset the
	// connection, and a reset discards what the client hasn't read yet,
	// on Windows its last frames and the close with them. So the reader
	// keeps draining until the client answers the close, or for
	// [`LINGER`] if it never does.
	let _ = writer.await;
	let draining = reader.abort_handle();

	if tokio::time::timeout(LINGER, reader).await.is_err() {
		draining.abort();
	}
}

async fn feed_outbound_messages(
	sink: &mut SplitSink<WebSocket, Message>,
	messages: Vec<Message>,
	stall: Duration,
) -> Option<usize> {
	let count = messages.len();
	for message in messages {
		// A client that stops reading can't hold the writer forever.
		if !matches!(
			tokio::time::timeout(stall, sink.feed(message)).await,
			Ok(Ok(()))
		) {
			return None;
		}
	}
	Some(count)
}

fn encode_outbound(
	outbound: Outbound,
	wire: bool,
	next_transfer_id: &mut u32,
	cache: &mut SchemaCache,
) -> Vec<Message> {
	match outbound {
		Outbound::Heartbeat => vec![Message::Ping(Vec::new().into())],
		Outbound::Frame { frame, .. } if wire => {
			match encode_wire_frame_cached(cache, frame.as_ref()) {
				Ok(bytes) => {
					let transfer_id = *next_transfer_id;
					*next_transfer_id = next_transfer_id.wrapping_add(1).max(1);
					chunk_binary_frame(transfer_id, &bytes, WS_CHUNK_BYTES)
						.into_iter()
						.map(|chunk| Message::Binary(chunk.into()))
						.collect()
				}
				Err(_) => Vec::new(),
			}
		}
		Outbound::Frame { frame, .. } => match serde_json::to_string(frame.as_ref()) {
			Ok(text) => vec![Message::Text(text.into())],
			Err(_) => Vec::new(),
		},
	}
}

fn decode_message(
	message: Message,
	wire: bool,
	reassembler: &mut FrameReassembler,
	cache: &mut SchemaCache,
) -> Option<Incoming> {
	match message {
		Message::Text(text) => match reassembler.push_text(text.to_string()) {
			Reassembled::Complete(full) => Some(read(&full)),
			Reassembled::Pending => None,
			Reassembled::Invalid(reason) => Some(Incoming::Invalid(WireError::invalid(reason))),
		},
		Message::Binary(bytes) => match reassembler.push_binary(bytes.to_vec()) {
			Reassembled::Complete(full) => {
				if wire {
					Some(read_wire(&full, cache))
				} else {
					std::str::from_utf8(&full).ok().map(read)
				}
			}
			Reassembled::Pending => None,
			Reassembled::Invalid(reason) => Some(Incoming::Invalid(WireError::invalid(reason))),
		},
		Message::Close(_) | Message::Ping(_) | Message::Pong(_) => None,
	}
}

/// One text message as a client frame, or why it isn't one.
pub(crate) fn read(text: &str) -> Incoming {
	if text.len() > MAX_FRAME_BYTES {
		return Incoming::Invalid(WireError::invalid(format!(
			"the frame is larger than {MAX_FRAME_BYTES} bytes"
		)));
	}

	match serde_json::from_str::<ClientFrame>(text) {
		Ok(frame) => Incoming::Frame(frame),
		Err(error) => Incoming::Invalid(WireError::invalid(format!(
			"the frame doesn't parse: {error}"
		))),
	}
}

/// One LKW v1 binary message as a client frame, or why it isn't one.
pub(crate) fn read_wire(bytes: &[u8], cache: &mut SchemaCache) -> Incoming {
	if bytes.len() > MAX_FRAME_BYTES {
		return Incoming::Invalid(WireError::invalid(format!(
			"the frame is larger than {MAX_FRAME_BYTES} bytes"
		)));
	}

	match decode_wire_frame_cached::<ClientFrame>(cache, bytes) {
		Ok(frame) => Incoming::Frame(frame),
		Err(error) => Incoming::Invalid(WireError::invalid(format!(
			"the wire frame doesn't decode: {error}"
		))),
	}
}
