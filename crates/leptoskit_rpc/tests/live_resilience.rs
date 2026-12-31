//! End-to-end live client resilience, wire-efficiency, deduplication,
//! `OnlineManager`/`FocusManager`, silent-socket recovery, and change-log
//! epoch resync tests against a real SQLite [`Live`] server.

#![cfg(all(feature = "live", feature = "sqlite"))]

use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;
use std::time::Duration;

use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_db::table;
use leptoskit_query::FocusManager;
use leptoskit_query::OnlineManager;
use leptoskit_query::QueryClient;
use leptoskit_reactive::Executor;
use leptoskit_reactive::prelude::*;
use leptoskit_rpc as rpc;
use leptoskit_rpc::FnError;
use leptoskit_rpc::client::ClientConfig;
use leptoskit_rpc::client::LiveState;
use leptoskit_rpc::live::ClientFrame;
use leptoskit_rpc::live::Resume;
use leptoskit_rpc::live::ResumeQuery;
use leptoskit_rpc::live::ServerFrame;
use leptoskit_rpc::live::Update;
use leptoskit_rpc::server::Live;
use leptoskit_rpc::testing::LiveClients;
use serde_json::json;
use tokio::task::LocalSet;

#[table(name = "resilience_items", live)]
pub struct Item {
	pub id: Id<Self>,
	pub body: String,
}

static LIST_CALLS: AtomicU32 = AtomicU32::new(0);

#[rpc::query]
pub async fn resilience_items(cx: &rpc::QueryCx) -> rpc::Result<Vec<String>> {
	LIST_CALLS.fetch_add(1, Ordering::SeqCst);
	let rows = Item::query()
		.order_by(|item| item.id.asc())
		.all(cx.db())
		.await?;
	Ok(rows.into_iter().map(|row| row.body).collect())
}

/// The same rows for the other test, whose runs `LIST_CALLS` must not count:
/// both tests share this process.
#[rpc::query]
pub async fn resilience_epoch_items(cx: &rpc::QueryCx) -> rpc::Result<Vec<String>> {
	let rows = Item::query()
		.order_by(|item| item.id.asc())
		.all(cx.db())
		.await?;
	Ok(rows.into_iter().map(|row| row.body).collect())
}

#[rpc::query]
pub async fn resilience_forbidden(cx: &rpc::QueryCx) -> rpc::Result<Vec<String>> {
	let _ = cx;
	Err(rpc::Error::forbidden("members only"))
}

#[rpc::mutation]
pub async fn resilience_add(cx: &rpc::MutationCx, body: String) -> rpc::Result<()> {
	NewItem { body }.insert(cx.tx()).await?;
	Ok(())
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

async fn eventually<T>(what: &str, read: impl Fn() -> Option<T>) -> T {
	for _ in 0..1_000 {
		if let Some(value) = read() {
			return value;
		}
		tokio::time::sleep(Duration::from_millis(10)).await;
	}
	panic!("waited too long for {what}");
}

async fn write_item(db: &Db, body: &str) {
	NewItem {
		body: body.to_owned(),
	}
	.insert(db)
	.await
	.unwrap();
}

/// Drives all global-client resilience checks sequentially against one real
/// SQLite `Live` server, plus epoch mismatch resync.
#[tokio::test]
async fn live_resilience_and_dedup_end_to_end() {
	Executor::init_custom_executor(OneThread);
	let db = leptoskit_db::testing::sqlite().await;
	write_item(&db, "alpha").await;

	rpc::server::Server::new(db.clone()).install();
	let live = Live::new(db.clone()).log_epoch("epoch-alpha");
	let clients = LiveClients::new(&live);

	Box::pin(LocalSet::new().run_until(async {
		assert!(clients.install(&ClientConfig::new()));
		let owner = Owner::new();
		owner.set();
		QueryClient::new().provide();

		let client = rpc::client::live::client();
		eventually("live connection", || client.status().is_live().then_some(())).await;
		eventually("welcome epoch", || {
			(client.epoch().as_deref() == Some("epoch-alpha")).then_some(())
		})
		.await;

		// 1. Two mounted `use_live` hooks watching the same query share ONE
		//    server subscription and perform ZERO redundant HTTP fetches when
		//    already live -> total server executions == 1.
		LIST_CALLS.store(0, Ordering::SeqCst);
		let first = rpc::use_live(|| ResilienceItems {});
		let second = rpc::use_live(|| ResilienceItems {});
		eventually("both handles loaded", || {
			let a = first.data()?;
			let b = second.data()?;
			(a == ["alpha"] && b == ["alpha"]).then_some(())
		})
		.await;
		assert_eq!(
			LIST_CALLS.load(Ordering::SeqCst),
			1,
			"two use_live hooks on a live socket must execute the server query once (0 HTTP + 1 shared WS Sub)"
		);

		// A database write pushes one update that reaches both hooks.
		write_item(&db, "beta").await;
		eventually("both handles patched", || {
			let a = first.data()?;
			let b = second.data()?;
			(a == ["alpha", "beta"] && b == ["alpha", "beta"]).then_some(())
		})
		.await;

		// 2. A refused live query surfaces its error on `QueryHandle::error()`.
		let denied = rpc::use_live(|| ResilienceForbidden {});
		let err = eventually("forbidden error", || denied.error()).await;
		assert_eq!(
			err,
			FnError::Server("members only".to_owned()),
			"expected surfaced live query error, got {err:?}"
		);

		// 3. `OnlineManager::set_online(false)` probes a healthy socket rather
		//    than blindly closing it, so a healthy socket remains live.
		let connects_before = clients.traffic().connects;
		OnlineManager::set_online(false);
		tokio::time::sleep(Duration::from_millis(120)).await;
		assert!(
			client.status().is_live(),
			"false-negative offline event must not drop a healthy socket"
		);
		assert_eq!(clients.traffic().connects, connects_before);

		// If the socket DOES drop while offline, the client pauses in Offline
		// without burning reconnect attempts until online returns.
		clients.outage(true);
		eventually("paused offline", || {
			(client.status().state == LiveState::Offline).then_some(())
		})
		.await;
		let paused_connects = clients.traffic().connects;
		tokio::time::sleep(Duration::from_millis(400)).await;
		assert_eq!(
			clients.traffic().connects,
			paused_connects,
			"client must not dial while OnlineManager reports offline"
		);

		clients.outage(false);
		OnlineManager::set_online(true);
		eventually("resumed live after online", || {
			client.status().is_live().then_some(())
		})
		.await;

		// 4. Silent (half-open) socket recovery via `probe()` / focus return:
		//    silence only the existing connection, trigger focus return, and
		//    verify the client races a replacement socket and receives writes.
		let connects_before_silent = clients.traffic().connects;
		clients.silence_existing();
		FocusManager::set_focused(Some(false));
		FocusManager::set_focused(Some(true));
		eventually("replacement socket connected", || {
			(clients.traffic().connects > connects_before_silent && client.status().is_live())
				.then_some(())
		})
		.await;

		write_item(&db, "gamma").await;
		eventually("updates resume after silent-socket replacement", || {
			first
				.data()
				.filter(|rows| rows == &["alpha", "beta", "gamma"])
		})
		.await;
		FocusManager::set_focused(None);

		// Traffic accounting recorded frames and bytes on both directions.
		let traffic = clients.traffic();
		assert!(traffic.frames_sent > 0 && traffic.tx_bytes > 0);
		assert!(traffic.frames_received > 0 && traffic.rx_bytes > 0);
	}))
	.await;
}

/// Resuming against a server with a different `log_epoch` forces a full
/// snapshot (`Transition { full: true }`) even if the numeric version is
/// within the change log window.
#[tokio::test]
async fn mismatched_log_epoch_forces_full_resync() {
	let db = leptoskit_db::testing::sqlite().await;
	write_item(&db, "one").await;

	let live_a = Live::new(db.clone()).log_epoch("epoch-a");
	let live_b = Live::new(db.clone()).log_epoch("epoch-b");
	let version = u64::try_from(db.live_version().await.unwrap()).unwrap();

	// Serve `live_b` on an ephemeral TCP port and send a real WebSocket `Hello`
	// claiming `epoch-a` at the current `version`.
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let app = live_b.router::<()>();
	let server = tokio::spawn(async move {
		let _ = axum::serve(listener, app).await;
	});

	let url = format!("ws://{addr}/live");
	let request = http::Request::builder()
		.uri(&url)
		.header("host", addr.to_string())
		.header("upgrade", "websocket")
		.header("connection", "Upgrade")
		.header("sec-websocket-version", "13")
		.header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
		.header("sec-websocket-protocol", leptoskit_rpc::live::SUBPROTOCOL)
		.body(())
		.unwrap();
	let (mut ws, _) = tokio_tungstenite::connect_async(request).await.unwrap();
	use futures::SinkExt;
	use futures::StreamExt;
	use tokio_tungstenite::tungstenite::Message;

	// First frame is Welcome announcing `epoch-b`.
	let Message::Text(welcome_text) = ws.next().await.unwrap().unwrap() else {
		panic!("expected welcome text frame");
	};
	let ServerFrame::Welcome { epoch, .. } = serde_json::from_str(&welcome_text).unwrap() else {
		panic!("expected Welcome frame, got {welcome_text}");
	};
	assert_eq!(epoch.as_deref(), Some("epoch-b"));
	assert_eq!(live_a.epoch(), "epoch-a");

	// Send Hello with stale `epoch-a` at current `version` -> must get full: true!
	let hello = ClientFrame::Hello {
		resume: Some(Resume {
			version,
			epoch: Some("epoch-a".into()),
			queries: vec![ResumeQuery {
				id: 1,
				query: "resilience_epoch_items".into(),
				args: json!({}),
			}],
		}),
	};
	ws.send(Message::Text(serde_json::to_string(&hello).unwrap().into()))
		.await
		.unwrap();

	let Message::Text(reply_text) = ws.next().await.unwrap().unwrap() else {
		panic!("expected transition text frame");
	};
	let ServerFrame::Transition(transition) = serde_json::from_str(&reply_text).unwrap() else {
		panic!("expected Transition frame, got {reply_text}");
	};
	assert!(
		transition.full,
		"mismatched log_epoch must force a full resync even at matching version"
	);
	assert_eq!(transition.updates.len(), 1);
	assert_eq!(transition.updates[0].update, Update::Ok(json!(["one"])));

	server.abort();
}
