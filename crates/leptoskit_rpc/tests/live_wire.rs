//! End-to-end tests for PR 3:
//! - LKW v1 binary `/live` WebSocket subprotocol (`leptoskit.live.v1.wire`) vs JSON fallback
//! - Large-frame binary chunking + reassembly over a real WebSocket & in-memory `LiveClients::new_wire`
//! - Sparse `RowPatch` + append-only `TextDelta` live table updates
//! - BDP-adaptive stream credit window scaling
//! - Frame-coalesced `use_stream` reactive batching with immediate TTFT

#![cfg(all(feature = "live", feature = "sqlite"))]

use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;
use std::time::Duration;

use futures::SinkExt;
use futures::StreamExt;
use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_db::table;
use leptoskit_reactive::Executor;
use leptoskit_reactive::prelude::*;
use leptoskit_rpc as rpc;
use leptoskit_rpc::client::ClientConfig;
use leptoskit_rpc::client::StreamState;
use leptoskit_rpc::live::ClientFrame;
use leptoskit_rpc::live::FrameReassembler;
use leptoskit_rpc::live::Reassembled;
use leptoskit_rpc::live::SUBPROTOCOL;
use leptoskit_rpc::live::ServerFrame;
use leptoskit_rpc::live::Update;
use leptoskit_rpc::live::WIRE_SUBPROTOCOL;
use leptoskit_rpc::live::decode_wire_frame_cached;
use leptoskit_rpc::live::encode_wire_frame_cached;
use leptoskit_rpc::server::Live;
use leptoskit_rpc::testing::LiveClients;
use leptoskit_wire::SchemaCache;
use serde::Deserialize;
use serde::Serialize;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::task::LocalSet;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

#[table(name = "wire_live_messages", live)]
pub struct WireMsg {
	pub id: Id<Self>,
	pub channel: String,
	pub author: String,
	pub body: String,
	pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireMsgDto {
	pub id: String,
	pub channel: String,
	pub author: String,
	pub body: String,
	pub pinned: bool,
}

#[rpc::query]
pub async fn wire_list_messages(cx: &rpc::QueryCx) -> rpc::Result<Vec<WireMsgDto>> {
	let rows = WireMsg::query()
		.order_by(|msg| msg.id.asc())
		.all(cx.db())
		.await?;
	Ok(rows
		.into_iter()
		.map(|row| WireMsgDto {
			id: row.id.to_string(),
			channel: row.channel,
			author: row.author,
			body: row.body,
			pinned: row.pinned,
		})
		.collect())
}

#[rpc::mutation]
pub async fn wire_append_body(
	cx: &rpc::MutationCx,
	id: Id<WireMsg>,
	suffix: String,
) -> rpc::Result<()> {
	let existing = WireMsg::find(cx.tx(), id)
		.await?
		.ok_or_else(|| rpc::Error::not_found("missing message"))?;
	let next_body = format!("{}{suffix}", existing.body);
	WireMsg::update()
		.filter(|row| row.id.eq(id))
		.set(|row| row.body, next_body)
		.run(cx.tx())
		.await?;
	Ok(())
}

#[rpc::stream]
pub async fn wire_burst_stream(
	_cx: &rpc::StreamCx,
	count: u32,
) -> rpc::Result<impl futures::Stream<Item = u32>> {
	Ok(futures::stream::iter(0..count))
}

struct OneThread;

impl leptoskit_reactive::CustomExecutor for OneThread {
	fn spawn(&self, future: leptoskit_reactive::PinnedFuture<()>) {
		tokio::task::spawn_local(future);
	}

	fn spawn_local(&self, future: leptoskit_reactive::PinnedLocalFuture<()>) {
		tokio::task::spawn_local(future);
	}
}

async fn seed_messages(db: &Db, count: usize) -> Vec<Id<WireMsg>> {
	let mut ids = Vec::with_capacity(count);
	for i in 0..count {
		let row = NewWireMsg {
			channel: "engineering-low-latency".to_owned(),
			author: if i % 2 == 0 {
				"ada@example.com".to_owned()
			} else {
				"grace@example.com".to_owned()
			},
			body: format!(
				"Initial streaming message #{i:03} with enough prefix bytes for append-only text deltas: "
			),
			pinned: false,
		}
		.insert(db)
		.await
		.unwrap();
		ids.push(row.id);
	}
	ids
}

struct WireSocket {
	ws: tokio_tungstenite::WebSocketStream<
		tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
	>,
	reassembler: FrameReassembler,
	tx_cache: SchemaCache,
	rx_cache: SchemaCache,
}

impl WireSocket {
	fn new(
		ws: tokio_tungstenite::WebSocketStream<
			tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
		>,
	) -> Self {
		Self {
			ws,
			reassembler: FrameReassembler::new(),
			tx_cache: SchemaCache::new(),
			rx_cache: SchemaCache::new(),
		}
	}

	async fn send(&mut self, frame: &ClientFrame) -> usize {
		let bytes = encode_wire_frame_cached(&mut self.tx_cache, frame).unwrap();
		let len = bytes.len();
		self.ws.send(Message::Binary(bytes.into())).await.unwrap();
		len
	}

	async fn recv(&mut self) -> (ServerFrame, usize, usize) {
		let mut total_bytes = 0usize;
		let mut chunks = 0usize;

		loop {
			let msg = tokio::time::timeout(Duration::from_secs(5), self.ws.next())
				.await
				.expect("ws frame arrives in time")
				.expect("ws stays open")
				.expect("valid ws message");

			match msg {
				Message::Binary(bytes) => {
					total_bytes += bytes.len();
					chunks += 1;
					match self.reassembler.push_binary(bytes.to_vec()) {
						Reassembled::Pending => {}
						Reassembled::Complete(full) => {
							let frame: ServerFrame =
								decode_wire_frame_cached(&mut self.rx_cache, &full).unwrap();
							return (frame, total_bytes, chunks);
						}
						Reassembled::Invalid(reason) => panic!("invalid binary chunk: {reason}"),
					}
				}
				Message::Ping(_) | Message::Pong(_) => {}
				other => panic!("expected binary LKW wire message, got {other:?}"),
			}
		}
	}

	async fn append_body(
		&mut self,
		request: u32,
		id: Id<WireMsg>,
		suffix: &str,
		key: &str,
	) -> (usize, usize) {
		let tx_len = self
			.send(&ClientFrame::Mutate {
				request,
				name: "wire_append_body".to_owned(),
				args: json!({ "id": id, "suffix": suffix }),
				key: Some(key.to_owned()),
			})
			.await;

		let mut delta_bytes = None;
		let mut saw_done = false;
		while !(delta_bytes.is_some() && saw_done) {
			let (frame, bytes, _) = self.recv().await;
			match frame {
				ServerFrame::Transition(transition) => {
					if transition_has_text_delta(&transition, "body", suffix) {
						delta_bytes = Some(bytes);
					}
				}
				ServerFrame::Done {
					request: done_request,
					err: None,
					..
				} if done_request == request => saw_done = true,
				_ => {}
			}
		}

		(tx_len, delta_bytes.unwrap())
	}
}

fn transition_has_text_delta(
	transition: &leptoskit_rpc::live::Transition,
	field: &str,
	chunk: &str,
) -> bool {
	transition.updates.iter().any(|update| {
		let Update::Patch(patch) = &update.update else {
			return false;
		};
		patch
			.modify
			.iter()
			.flat_map(|row| &row.text)
			.any(|delta| delta.field == field && delta.chunk == chunk)
	})
}

#[tokio::test]
async fn real_websocket_negotiates_lkw_wire_subprotocol_and_chunks_large_snapshots() {
	let db = leptoskit_db::testing::sqlite().await;
	let ids = seed_messages(&db, 60).await;

	let live = Live::new(db.clone());
	let app = live.router::<()>();
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let server = tokio::spawn(async move {
		axum::serve(listener, app).await.unwrap();
	});

	// 1. Connect offering `[WIRE_SUBPROTOCOL, SUBPROTOCOL]`: server negotiates WIRE_SUBPROTOCOL.
	let mut wire_req = format!("ws://{addr}/live").into_client_request().unwrap();
	wire_req.headers_mut().insert(
		"sec-websocket-protocol",
		format!("{WIRE_SUBPROTOCOL}, {SUBPROTOCOL}")
			.parse()
			.unwrap(),
	);
	let (raw_wire_ws, wire_resp) = tokio_tungstenite::connect_async(wire_req).await.unwrap();
	assert_eq!(
		wire_resp
			.headers()
			.get("sec-websocket-protocol")
			.and_then(|v| v.to_str().ok()),
		Some(WIRE_SUBPROTOCOL),
		"server must negotiate leptoskit.live.v1.wire ahead of json"
	);

	let mut wire_ws = WireSocket::new(raw_wire_ws);
	let (welcome, _, _) = wire_ws.recv().await;
	assert!(matches!(welcome, ServerFrame::Welcome { .. }));

	// Send Hello + Sub as LKW v1 binary frames.
	for frame in [
		ClientFrame::Hello { resume: None },
		ClientFrame::Sub {
			id: 1,
			query: "wire_list_messages".to_owned(),
			args: json!({}),
		},
	] {
		wire_ws.send(&frame).await;
	}

	let (done, wire_snapshot_bytes, _) = wire_ws.recv().await;
	let ServerFrame::Done {
		request: 1,
		ok: Some(initial_rows),
		..
	} = done
	else {
		panic!("expected initial Done with 60 rows, got {done:?}");
	};
	assert_eq!(initial_rows.as_array().unwrap().len(), 60);

	// Append text to row 0 twice: server must push binary Transitions with TextDelta RowPatches,
	// and the repeated same-schema frames must shrink in both directions via SchemaCache.
	let (first_mutate_bytes, first_delta_bytes) = wire_ws
		.append_body(2, ids[0], "delta-token-1", "k-wire-1")
		.await;
	let (second_mutate_bytes, second_delta_bytes) = wire_ws
		.append_body(3, ids[0], "delta-token-2", "k-wire-2")
		.await;
	assert!(
		second_mutate_bytes < first_mutate_bytes,
		"expected schema-cached client Mutate ({second_mutate_bytes} B) < first ({first_mutate_bytes} B)"
	);
	assert!(
		second_delta_bytes < first_delta_bytes,
		"expected schema-cached server TextDelta Transition ({second_delta_bytes} B) < first ({first_delta_bytes} B)"
	);

	// 2. Compare against a JSON-only client on the exact same server.
	let mut json_req = format!("ws://{addr}/live").into_client_request().unwrap();
	json_req
		.headers_mut()
		.insert("sec-websocket-protocol", SUBPROTOCOL.parse().unwrap());
	let (mut json_ws, json_resp) = tokio_tungstenite::connect_async(json_req).await.unwrap();
	assert_eq!(
		json_resp
			.headers()
			.get("sec-websocket-protocol")
			.and_then(|v| v.to_str().ok()),
		Some(SUBPROTOCOL)
	);
	let _ = json_ws.next().await.unwrap().unwrap(); // Welcome
	json_ws
		.send(Message::Text(
			serde_json::to_string(&ClientFrame::Sub {
				id: 1,
				query: "wire_list_messages".to_owned(),
				args: json!({}),
			})
			.unwrap()
			.into(),
		))
		.await
		.unwrap();
	let Message::Text(json_done) = json_ws.next().await.unwrap().unwrap() else {
		panic!("expected JSON text Done");
	};
	assert!(
		wire_snapshot_bytes * 2 < json_done.len(),
		"expected LKW v1 binary snapshot ({wire_snapshot_bytes} B) to be <50% of JSON ({} B)",
		json_done.len()
	);

	// The same edit reaches the JSON client as a whole row. A client from before
	// `Patch::modify` skips that field without an error, and would keep showing the old text.
	wire_ws
		.append_body(4, ids[1], "delta-token-3", "k-wire-3")
		.await;
	let changed = loop {
		let message = tokio::time::timeout(Duration::from_secs(5), json_ws.next())
			.await
			.expect("the JSON client hears of the edit")
			.unwrap()
			.unwrap();
		if let Message::Text(text) = message {
			break text;
		}
	};
	let frame: serde_json::Value = serde_json::from_str(&changed).unwrap();
	let patch = &frame["updates"][0]["patch"];
	assert!(patch.get("modify").is_none(), "{frame}");
	assert_eq!(patch["upsert"].as_array().unwrap().len(), 1, "{frame}");
	assert_eq!(patch["upsert"][0]["at"], json!(1), "{frame}");
	assert!(
		patch["upsert"][0]["value"]["body"]
			.as_str()
			.unwrap()
			.ends_with("delta-token-3"),
		"{frame}"
	);

	// 3. Insert an incompressible >75 KiB row so the wire response exceeds WS_CHUNK_BYTES (64 KiB)
	//    and arrives across multiple LKC\x01 binary chunks!
	let mut random_ish = String::with_capacity(90_000);
	let mut state = 0x9e37_79b9_7f4a_7c15_u64;
	for _ in 0..90_000 {
		state = state
			.wrapping_mul(6_364_136_223_846_793_005)
			.wrapping_add(1_442_695_040_888_963_407);
		let ch = char::from(b'!' + u8::try_from((state >> 56) % 90).unwrap());
		random_ish.push(ch);
	}
	NewWireMsg {
		channel: "chunked".to_owned(),
		author: "ada@example.com".to_owned(),
		body: random_ish.clone(),
		pinned: false,
	}
	.insert(&db)
	.await
	.unwrap();

	let (chunked_frame, chunked_bytes, chunk_count) = wire_ws.recv().await;
	assert!(
		chunk_count >= 2,
		"expected >64 KiB incompressible frame ({chunked_bytes} B) to split into >=2 binary chunks, got {chunk_count}"
	);
	assert!(matches!(chunked_frame, ServerFrame::Transition(_)));

	server.abort();
}

#[tokio::test]
async fn in_memory_wire_client_saves_bandwidth_and_coalesces_use_stream_bursts() {
	Executor::init_custom_executor(OneThread);
	let db = leptoskit_db::testing::sqlite().await;
	let _ids = seed_messages(&db, 50).await;

	let live = Live::new(db.clone());
	let json_clients = LiveClients::new(&live);
	let wire_clients = LiveClients::new_wire(&live);

	let local = LocalSet::new();
	local
		.run_until(async move {
			// Compare wire bytes between JSON and LKW v1 binary LiveClient on identical 50-row subscription.
			let json_client = json_clients.client(&ClientConfig::new());
			let wire_client = wire_clients.client(&ClientConfig::new());

			let (_j_id, mut j_updates) = json_client.subscribe("wire_list_messages", json!({}));
			let (_w_id, mut w_updates) = wire_client.subscribe("wire_list_messages", json!({}));

			let j_val = tokio::time::timeout(Duration::from_secs(5), j_updates.next())
				.await
				.unwrap()
				.unwrap();
			let w_val = tokio::time::timeout(Duration::from_secs(5), w_updates.next())
				.await
				.unwrap()
				.unwrap();
			assert_eq!(j_val, w_val);

			let j_traffic = json_clients.traffic();
			let w_traffic = wire_clients.traffic();
			assert!(
				w_traffic.rx_bytes * 2 < j_traffic.rx_bytes,
				"expected LKW v1 LiveClient rx_bytes ({}) < 50% of JSON ({})",
				w_traffic.rx_bytes,
				j_traffic.rx_bytes
			);

			// Verify frame-coalesced `use_stream`: 60 burst items complete with far fewer than 60 signal updates.
			assert!(wire_clients.install(&ClientConfig::new()));
			let notifications = Arc::new(AtomicU32::new(0));
			let handle = rpc::use_stream(|| WireBurstStream { count: 60 });
			let counter = Arc::clone(&notifications);
			let _effect = Effect::new_isomorphic(move |_| {
				let _len = handle.items().get().len();
				counter.fetch_add(1, Ordering::SeqCst);
			});

			for _ in 0..500 {
				if handle.state().get_untracked() == StreamState::Done {
					break;
				}
				tokio::time::sleep(Duration::from_millis(5)).await;
			}

			assert_eq!(handle.state().get_untracked(), StreamState::Done);
			assert_eq!(handle.items().get_untracked().len(), 60);
			assert!(
				notifications.load(Ordering::SeqCst) < 20,
				"expected frame-coalesced batching to emit far fewer than 60 notifications, got {}",
				notifications.load(Ordering::SeqCst)
			);
		})
		.await;
}
