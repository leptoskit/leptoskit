//! Deterministic RPC & Wire byte-budget and virtual-clock resilience-gate
//! benchmark runner consumed by `benchmarks/scripts/rpc_bench.ts` in CI.
//!
//! Run with:
//! `cargo run --quiet --release -p leptoskit_rpc --example rpc_wire_bench --features live,sqlite`

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use leptoskit_query::BoxFuture;
use leptoskit_query::MemoryCacheStorage;
use leptoskit_query::PersistOptions;
use leptoskit_query::QueryClient;
use leptoskit_query::QueryScope;
use leptoskit_reactive::Executor;
use leptoskit_rpc::client::ClientConfig;
use leptoskit_rpc::client::PreflightResult;
use leptoskit_rpc::client::QueuedCall;
use leptoskit_rpc::client::QueuedKind;
use leptoskit_rpc::client::RouteEndpoint;
use leptoskit_rpc::client::RouteKind;
use leptoskit_rpc::client::RoutePolicy;
use leptoskit_rpc::client::RoutePreflight;
use leptoskit_rpc::client::encode_queue_bytes;
use leptoskit_rpc::live::Patch;
use leptoskit_rpc::live::RowPatch;
use leptoskit_rpc::live::ServerFrame;
use leptoskit_rpc::live::SubscriptionUpdate;
use leptoskit_rpc::live::TextDelta;
use leptoskit_rpc::live::Transition;
use leptoskit_rpc::live::Update;
use leptoskit_rpc::live::encode_wire_frame;
use leptoskit_rpc::live::encode_wire_frame_cached;
use leptoskit_rpc::server::Live;
use leptoskit_rpc::testing::LiveClients;
use leptoskit_rpc::testing::MultiRouteClients;
use leptoskit_wire::SchemaCache;
use serde::Serialize;
use serde_json::json;
use tokio::task::LocalSet;

#[derive(Serialize)]
struct MetricEntry {
	unit: &'static str,
	class: &'static str,
	label: &'static str,
	value: u64,
}

#[derive(Serialize)]
struct BenchOutput {
	metrics: BTreeMap<&'static str, MetricEntry>,
}

struct LocalExecutor;

impl leptoskit_reactive::CustomExecutor for LocalExecutor {
	fn spawn(&self, future: leptoskit_reactive::PinnedFuture<()>) {
		tokio::task::spawn_local(future);
	}

	fn spawn_local(&self, future: leptoskit_reactive::PinnedLocalFuture<()>) {
		tokio::task::spawn_local(future);
	}
}

#[derive(Clone, Default)]
struct BenchPreflight {
	rules: Arc<Mutex<HashMap<String, PreflightMode>>>,
}

#[derive(Clone)]
enum PreflightMode {
	Ok(Duration),
	Blackhole,
}

impl BenchPreflight {
	fn set(&self, route_id: &str, mode: PreflightMode) {
		self.rules.lock().unwrap().insert(route_id.to_owned(), mode);
	}
}

impl RoutePreflight for BenchPreflight {
	fn check(
		&self,
		endpoint: &RouteEndpoint,
	) -> BoxFuture<'static, Result<PreflightResult, String>> {
		let mode = self
			.rules
			.lock()
			.unwrap()
			.get(&endpoint.id)
			.cloned()
			.unwrap_or(PreflightMode::Ok(Duration::ZERO));
		Box::pin(async move {
			match mode {
				PreflightMode::Ok(delay) => {
					if !delay.is_zero() {
						tokio::time::sleep(delay).await;
					}
					Ok(PreflightResult { env_id: None })
				}
				PreflightMode::Blackhole => std::future::pending().await,
			}
		})
	}
}

fn measure_cold_open_bytes() -> (u64, u64) {
	let rows: Vec<serde_json::Value> = (0..100)
		.map(|index| {
			json!({
				"id": format!("msg-{index:04}"),
				"channel": "engineering-ops",
				"author": format!("member-{}", index % 8),
				"status": if index % 5 == 0 { "pinned" } else { "delivered" },
				"created_at": 1_735_500_000_u64 + index as u64,
				"body": format!("Deployment checkpoint #{index}: verified healthz and incremental state sync."),
			})
		})
		.collect();
	let frame = ServerFrame::Done {
		request: 1,
		ok: Some(serde_json::Value::Array(rows)),
		err: None,
		version: 42,
	};
	let json_bytes = serde_json::to_vec(&frame).expect("cold open JSON").len() as u64;
	let lkw_bytes = encode_wire_frame(&frame).expect("cold open LKW").len() as u64;
	(json_bytes, lkw_bytes)
}

fn measure_streaming_delta_bytes() -> (u64, u64) {
	let mut full_row_total = 0_u64;
	let mut text_delta_total = 0_u64;
	let mut accumulated = String::new();
	let mut schema_cache = SchemaCache::new();

	for step in 0..50_u64 {
		let chunk = format!(" token-{step:02} streaming-chunk");
		let offset = accumulated.len();
		accumulated.push_str(&chunk);

		let full_frame = ServerFrame::Transition(Transition {
			from: step,
			to: step + 1,
			full: false,
			updates: vec![SubscriptionUpdate {
				id: 1,
				update: Update::Ok(json!([{
					"id": "turn-1",
					"role": "assistant",
					"body": accumulated,
				}])),
			}],
		});
		full_row_total += serde_json::to_vec(&full_frame)
			.expect("full row JSON")
			.len() as u64;

		let delta_frame = ServerFrame::Transition(Transition {
			from: step,
			to: step + 1,
			full: false,
			updates: vec![SubscriptionUpdate {
				id: 1,
				update: Update::Patch(Patch {
					field: None,
					set: serde_json::Map::new(),
					remove: Vec::new(),
					upsert: Vec::new(),
					modify: vec![RowPatch {
						id: "turn-1".to_owned(),
						set: serde_json::Map::new(),
						unset: Vec::new(),
						text: vec![TextDelta {
							field: "body".to_owned(),
							offset,
							chunk,
						}],
					}],
				}),
			}],
		});
		text_delta_total += encode_wire_frame_cached(&mut schema_cache, &delta_frame)
			.expect("delta LKW")
			.len() as u64;
	}

	(full_row_total, text_delta_total)
}

fn measure_outbox_bytes() -> (u64, u64) {
	let calls: Vec<QueuedCall> = (0..64)
		.map(|index| QueuedCall {
			kind: QueuedKind::Mutation,
			name: "append_note".to_owned(),
			args: json!({
				"channel": "field-notes",
				"body": format!("Offline queued note #{index} waiting for reconnect replay."),
			}),
			key: Some(format!("idem-key-{index:04}")),
			as_identity: Some("cbf29ce484222325".to_owned()),
			seen_state: Some(format!("rev-{index}")),
			attempted: false,
		})
		.collect();
	let json_bytes = serde_json::to_vec(&calls).expect("outbox JSON").len() as u64;
	let lkw_bytes = encode_queue_bytes(&calls).expect("outbox LKW").len() as u64;
	(json_bytes, lkw_bytes)
}

async fn gate_multi_route_failover(live: &Live) -> u64 {
	let lan = LiveClients::new_wire(live);
	let public = LiveClients::new_wire(live);
	let preflight = BenchPreflight::default();
	preflight.set("lan", PreflightMode::Blackhole);
	preflight.set("public", PreflightMode::Ok(Duration::from_millis(100)));
	let multi = MultiRouteClients::new(
		vec![
			(
				RouteEndpoint::new("lan", "https://lan.local", RouteKind::Lan),
				lan,
			),
			(
				RouteEndpoint::new("public", "https://api.example.com", RouteKind::Public),
				public,
			),
		],
		RoutePolicy::default(),
		preflight,
	);
	let started = tokio::time::Instant::now();
	let client = multi.client(&ClientConfig::new());
	tokio::task::yield_now().await;
	for _ in 0..45 {
		if client.status().is_live() {
			break;
		}
		tokio::time::advance(Duration::from_millis(100)).await;
		tokio::task::yield_now().await;
	}
	let ok = client.status().is_live()
		&& multi.metrics().active_route_id.as_deref() == Some("public")
		&& started.elapsed() <= Duration::from_millis(4_000);
	u64::from(!ok)
}

async fn gate_dead_socket_wake(live: &Live) -> u64 {
	let clients = LiveClients::new_wire(live);
	let client = clients.client(&ClientConfig::new());
	for _ in 0..20 {
		if client.status().is_live() {
			break;
		}
		tokio::time::advance(Duration::from_millis(25)).await;
		tokio::task::yield_now().await;
	}
	clients.silence_existing();
	let started = tokio::time::Instant::now();
	client.notify_network_change();
	for _ in 0..30 {
		if clients.traffic().connects >= 2 && client.status().is_live() {
			break;
		}
		tokio::time::advance(Duration::from_millis(50)).await;
		tokio::task::yield_now().await;
	}
	let ok = clients.traffic().connects >= 2 && started.elapsed() <= Duration::from_millis(1_500);
	u64::from(!ok)
}

async fn gate_flapping_lan_drops(live: &Live) -> u64 {
	let lan = LiveClients::new_wire(live);
	let public = LiveClients::new_wire(live);
	let multi = MultiRouteClients::new(
		vec![
			(
				RouteEndpoint::new("lan", "https://lan.local", RouteKind::Lan),
				lan.clone(),
			),
			(
				RouteEndpoint::new("public", "https://api.example.com", RouteKind::Public),
				public,
			),
		],
		RoutePolicy::default(),
		BenchPreflight::default(),
	);
	let _client = multi.client(&ClientConfig::new());
	let mut seen_connects = 0_u64;
	let mut drops = 0_u64;
	let mut drop_due: Option<u64> = None;
	for sec in 0..600_u64 {
		tokio::task::yield_now().await;
		let cur = lan.traffic().connects;
		if cur > seen_connects {
			seen_connects = cur;
			drop_due = Some(sec + 5);
		}
		if let Some(due) = drop_due
			&& sec >= due
		{
			lan.outage(true);
			tokio::task::yield_now().await;
			lan.outage(false);
			drops += 1;
			drop_due = None;
		}
		tokio::time::advance(Duration::from_secs(1)).await;
	}
	u64::from(drops > 2)
}

async fn gate_idle_reconnects(live: &Live) -> u64 {
	let clients = LiveClients::new_wire(live);
	let client = clients.client(&ClientConfig::new());
	for _ in 0..20 {
		if client.status().is_live() {
			break;
		}
		tokio::time::advance(Duration::from_millis(25)).await;
		tokio::task::yield_now().await;
	}
	for _ in 0..300 {
		tokio::time::advance(Duration::from_secs(1)).await;
		tokio::task::yield_now().await;
	}
	u64::from(clients.traffic().connects != 1)
}

async fn gate_stream_cache_writes() -> u64 {
	let storage = MemoryCacheStorage::new();
	let query_client = QueryClient::new();
	let scope =
		QueryScope::new(|id: u32| async move { Ok::<String, String>(format!("initial-{id}")) })
			.with_name("bench_stream")
			.with_ssr();
	let handle = query_client.persist_with(storage.clone(), PersistOptions::default());
	handle.ready().await;

	for step in 0..120_u32 {
		query_client.set_query_data(&scope, 1_u32, format!("stream-step-{step}"));
		tokio::time::advance(Duration::from_millis(500)).await;
		tokio::task::yield_now().await;
	}
	let writes_during_burst = storage.write_count();

	tokio::time::advance(Duration::from_millis(1_200)).await;
	tokio::task::yield_now().await;
	let writes_after_settle = storage.write_count();

	u64::from(!(writes_during_burst == 0 && writes_after_settle == 1))
}

async fn run_virtual_clock_gates() -> [u64; 5] {
	let db = leptoskit_db::testing::sqlite().await;
	let live = Live::new(db);
	[
		gate_multi_route_failover(&live).await,
		gate_dead_socket_wake(&live).await,
		gate_flapping_lan_drops(&live).await,
		gate_idle_reconnects(&live).await,
		gate_stream_cache_writes().await,
	]
}

fn main() {
	let runtime = tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.start_paused(true)
		.build()
		.expect("tokio paused runtime");

	let (cold_json, cold_lkw) = measure_cold_open_bytes();
	let (stream_full, stream_delta) = measure_streaming_delta_bytes();
	let (outbox_json, outbox_lkw) = measure_outbox_bytes();
	let [
		gate_failover,
		gate_wake,
		gate_flap,
		gate_idle,
		gate_cache_burst,
	] = runtime.block_on(async {
		Executor::init_custom_executor(LocalExecutor);
		LocalSet::new().run_until(run_virtual_clock_gates()).await
	});

	let mut metrics = BTreeMap::new();
	metrics.insert(
		"rpc_cold_open_json_bytes",
		MetricEntry {
			unit: "bytes",
			class: "bytes",
			label: "Live cold-open 100 rows (JSON)",
			value: cold_json,
		},
	);
	metrics.insert(
		"rpc_cold_open_lkw_bytes",
		MetricEntry {
			unit: "bytes",
			class: "bytes",
			label: "Live cold-open 100 rows (LKW v1 + LZ4)",
			value: cold_lkw,
		},
	);
	metrics.insert(
		"rpc_stream_full_row_bytes",
		MetricEntry {
			unit: "bytes",
			class: "bytes",
			label: "Stream 50 appends (full-row JSON)",
			value: stream_full,
		},
	);
	metrics.insert(
		"rpc_stream_text_delta_lkw_bytes",
		MetricEntry {
			unit: "bytes",
			class: "bytes",
			label: "Stream 50 appends (TextDelta LKW v1)",
			value: stream_delta,
		},
	);
	metrics.insert(
		"rpc_outbox_json_bytes",
		MetricEntry {
			unit: "bytes",
			class: "bytes",
			label: "Offline outbox 64 calls (JSON)",
			value: outbox_json,
		},
	);
	metrics.insert(
		"rpc_outbox_lkw_bytes",
		MetricEntry {
			unit: "bytes",
			class: "bytes",
			label: "Offline outbox 64 calls (LKW v1 + LZ4)",
			value: outbox_lkw,
		},
	);
	metrics.insert(
		"rpc_gate_failover_over_4s",
		MetricEntry {
			unit: "count",
			class: "gate",
			label: "Gate: multi-route failover <= 4000 ms",
			value: gate_failover,
		},
	);
	metrics.insert(
		"rpc_gate_wake_over_1500ms",
		MetricEntry {
			unit: "count",
			class: "gate",
			label: "Gate: dead-socket wake <= 1500 ms",
			value: gate_wake,
		},
	);
	metrics.insert(
		"rpc_gate_flap_drops_over_2",
		MetricEntry {
			unit: "count",
			class: "gate",
			label: "Gate: flapping LAN drops <= 2 per 10m",
			value: gate_flap,
		},
	);
	metrics.insert(
		"rpc_gate_idle_requests_5m",
		MetricEntry {
			unit: "count",
			class: "gate",
			label: "Gate: idle reconnects in 5m == 0",
			value: gate_idle,
		},
	);
	metrics.insert(
		"rpc_gate_stream_cache_writes",
		MetricEntry {
			unit: "count",
			class: "gate",
			label: "Gate: cache writes during 60s burst == 0",
			value: gate_cache_burst,
		},
	);

	let output = BenchOutput { metrics };
	println!(
		"{}",
		serde_json::to_string_pretty(&output).expect("serialize bench JSON")
	);
}
