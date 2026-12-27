//! End-to-end HTTP/1.1 integration tests for LKW v1 binary wire transport in `leptoskit_rpc`.
//!
//! Verifies simultaneous JSON + LKW Wire negotiation on the same `/rpc/<name>`
//! routes, all compression hints (Auto-LZ4 default, `compress=none`,
//! `compress=deflate`), wire-only & JSON-only servers, retired LK Pod rejection,
//! empty args, ADTs, binary `Vec<u8>`, 1,000-row columnar bandwidth reduction,
//! idempotent mutations, error propagation, and adversarial corrupt wire frames.

#![cfg(all(
	feature = "sqlite",
	feature = "server",
	feature = "client",
	feature = "services",
	not(target_arch = "wasm32")
))]

use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

use leptoskit_config::RpcConfig;
use leptoskit_rpc as rpc;
use leptoskit_rpc::JSON_CONTENT_TYPE;
use leptoskit_rpc::Transport;
use leptoskit_rpc::TransportSet;
use leptoskit_rpc::WIRE_CONTENT_TYPE;
use leptoskit_rpc::server::Server;
use leptoskit_wire::Compression;
use leptoskit_wire::Limits;
use leptoskit_wire::Options;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct TelemetryRow {
	id: u64,
	ts_ms: i64,
	device: String,
	region: String,
	temp_c: f64,
	humidity: f64,
	battery_pct: u8,
	online: bool,
	alert: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
enum EventPayload {
	Ping,
	Click { x: f32, y: f32 },
	Blob { name: String, data: Vec<u8> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct BatchResult {
	accepted: u32,
	checksum: u64,
}

static MUTATION_CALLS: AtomicU32 = AtomicU32::new(0);

#[rpc::query]
async fn wire_http_empty(_cx: &rpc::QueryCx) -> rpc::Result<String> {
	Ok("ok-empty".to_owned())
}

#[rpc::query]
async fn wire_http_telemetry(_cx: &rpc::QueryCx, count: u32) -> rpc::Result<Vec<TelemetryRow>> {
	let devices = ["sensor-a", "sensor-b", "sensor-c", "sensor-d"];
	let regions = ["us-east", "eu-west"];
	Ok((0..u64::from(count))
		.map(|i| TelemetryRow {
			id: 10_000 + i,
			ts_ms: 1_733_470_000_000 + (i as i64) * 1_000,
			device: devices[(i as usize) % devices.len()].to_owned(),
			region: regions[(i as usize) % regions.len()].to_owned(),
			temp_c: (2150 + (i % 30) as i64) as f64 / 100.0,
			humidity: (500 + (i % 20) as i64) as f64 / 10.0,
			battery_pct: 80 + (i % 20) as u8,
			online: i % 50 != 0,
			alert: (i % 250 == 0).then(|| "high-temp".to_owned()),
		})
		.collect())
}

#[rpc::query]
async fn wire_http_echo_event(
	_cx: &rpc::QueryCx,
	event: EventPayload,
	fail_code: Option<String>,
) -> rpc::Result<EventPayload> {
	if let Some(code) = fail_code {
		return match code.as_str() {
			"invalid" => Err(rpc::Error::invalid("bad event payload")),
			"not_found" => Err(rpc::Error::not_found("event missing")),
			"unauth" => Err(rpc::Error::unauthorized("sign in required")),
			_ => Err(rpc::Error::server("internal boom")),
		};
	}

	Ok(event)
}

#[rpc::mutation]
async fn wire_http_ingest(
	_cx: &rpc::MutationCx,
	rows: Vec<TelemetryRow>,
) -> rpc::Result<BatchResult> {
	MUTATION_CALLS.fetch_add(1, Ordering::SeqCst);
	let checksum = rows.iter().fold(0u64, |acc, r| acc.wrapping_add(r.id));
	Ok(BatchResult {
		accepted: rows.len() as u32,
		checksum,
	})
}

async fn spawn_server(config: RpcConfig) -> (String, tokio::task::JoinHandle<()>) {
	let db = leptoskit_db::testing::sqlite().await;
	let app = Server::new(db).rpc_config(&config).router::<()>();
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let handle = tokio::spawn(async move {
		axum::serve(listener, app).await.unwrap();
	});
	(format!("http://{addr}"), handle)
}

#[tokio::test]
async fn simultaneous_json_and_wire_transports_all_modes_and_compression_hints() {
	let config = RpcConfig {
		transports: vec!["json".to_owned(), "wire".to_owned()],
		default_transport: "wire".to_owned(),
		..RpcConfig::default()
	};
	let (origin, handle) = spawn_server(config).await;
	let http = reqwest::Client::new();

	// 1. JSON client on the exact same /rpc/wire_http_telemetry route.
	let json_resp = http
		.post(format!("{origin}/rpc/wire_http_telemetry"))
		.header("content-type", JSON_CONTENT_TYPE)
		.header("accept", JSON_CONTENT_TYPE)
		.body(r#"{"count":500}"#)
		.send()
		.await
		.unwrap();
	assert_eq!(json_resp.status(), 200);
	assert_eq!(
		json_resp.headers().get("content-type").unwrap(),
		JSON_CONTENT_TYPE
	);
	let json_bytes = json_resp.bytes().await.unwrap();
	let json_rows: Vec<TelemetryRow> = serde_json::from_slice(&json_bytes).unwrap();
	assert_eq!(json_rows.len(), 500);

	// 2. All three LKW Wire modes (Auto-LZ4 default, compress=none, compress=deflate).
	for transport in [
		Transport::WIRE,
		Transport::WIRE_RAW,
		Transport::WIRE_DEFLATE,
	] {
		let req_frame = leptoskit_wire::to_bytes_with(
			&WireHttpTelemetry { count: 500 },
			Options::fast().human_readable(true),
		)
		.unwrap();
		let resp = http
			.post(format!("{origin}/rpc/wire_http_telemetry"))
			.header("content-type", transport.content_type())
			.header("accept", transport.accept_header())
			.body(req_frame)
			.send()
			.await
			.unwrap();
		assert_eq!(resp.status(), 200);
		assert_eq!(
			resp.headers().get("content-type").unwrap(),
			WIRE_CONTENT_TYPE
		);
		let wire_bytes = resp.bytes().await.unwrap();
		assert!(
			wire_bytes.len() * 10 < json_bytes.len(),
			"expected >10x wire savings for {transport:?}: wire={}B vs json={}B",
			wire_bytes.len(),
			json_bytes.len()
		);
		let wire_rows: Vec<TelemetryRow> =
			leptoskit_wire::from_bytes_with(&wire_bytes, None, &Limits::rpc(), true).unwrap();
		assert_eq!(wire_rows, json_rows);
	}

	// 3. Empty body wire call (`{}` / zero-arg query).
	let empty_resp = http
		.post(format!("{origin}/rpc/wire_http_empty"))
		.header("content-type", WIRE_CONTENT_TYPE)
		.header("accept", WIRE_CONTENT_TYPE)
		.body(Vec::<u8>::new())
		.send()
		.await
		.unwrap();
	assert_eq!(empty_resp.status(), 200);
	let empty_bytes = empty_resp.bytes().await.unwrap();
	let empty_val: String =
		leptoskit_wire::from_bytes_with(&empty_bytes, None, &Limits::rpc(), true).unwrap();
	assert_eq!(empty_val, "ok-empty");
	handle.abort();
}

#[tokio::test]
async fn wire_adts_errors_idempotency_and_corrupt_frames() {
	let config = RpcConfig {
		transports: vec!["json".to_owned(), "wire".to_owned()],
		default_transport: "wire".to_owned(),
		..RpcConfig::default()
	};
	let (origin, handle) = spawn_server(config).await;
	let http = reqwest::Client::new();

	// 1. Rich ADTs + binary Vec<u8> over Wire.
	for event in [
		EventPayload::Ping,
		EventPayload::Click { x: 12.5, y: -4.25 },
		EventPayload::Blob {
			name: "avatar.bin".to_owned(),
			data: (0u8..=255).collect(),
		},
	] {
		let args = WireHttpEchoEvent {
			event: event.clone(),
			fail_code: None,
		};
		let body =
			leptoskit_wire::to_bytes_with(&args, Options::lz4().human_readable(true)).unwrap();
		let resp = http
			.post(format!("{origin}/rpc/wire_http_echo_event"))
			.header("content-type", WIRE_CONTENT_TYPE)
			.header("accept", WIRE_CONTENT_TYPE)
			.body(body)
			.send()
			.await
			.unwrap();
		assert_eq!(resp.status(), 200);
		let out: EventPayload = leptoskit_wire::from_bytes_with(
			&resp.bytes().await.unwrap(),
			None,
			&Limits::rpc(),
			true,
		)
		.unwrap();
		assert_eq!(out, event);
	}

	// 2. Structured error status codes propagate cleanly when speaking Wire.
	for (code, expected_status) in [
		("invalid", 400u16),
		("unauth", 401),
		("not_found", 404),
		("server", 500),
	] {
		let args = WireHttpEchoEvent {
			event: EventPayload::Ping,
			fail_code: Some(code.to_owned()),
		};
		let body =
			leptoskit_wire::to_bytes_with(&args, Options::fast().human_readable(true)).unwrap();
		let resp = http
			.post(format!("{origin}/rpc/wire_http_echo_event"))
			.header("content-type", WIRE_CONTENT_TYPE)
			.header("accept", WIRE_CONTENT_TYPE)
			.body(body)
			.send()
			.await
			.unwrap();
		assert_eq!(resp.status().as_u16(), expected_status);
	}

	// 3. Mutation with Idempotency-Key deduplication over Wire (runs once even if sent twice).
	let before = MUTATION_CALLS.load(Ordering::SeqCst);
	let rows: Vec<TelemetryRow> = (0..100u64)
		.map(|i| TelemetryRow {
			id: 10_000 + i,
			ts_ms: 1_733_470_000_000 + (i as i64) * 1_000,
			device: "sensor-a".to_owned(),
			region: "us-east".to_owned(),
			temp_c: 21.5,
			humidity: 50.0,
			battery_pct: 90,
			online: true,
			alert: None,
		})
		.collect();
	let ingest_args = WireHttpIngest { rows };
	let ingest_body =
		leptoskit_wire::to_bytes_with(&ingest_args, Options::lz4().human_readable(true)).unwrap();
	let mut first_res = None;

	for _ in 0..2 {
		let resp = http
			.post(format!("{origin}/rpc/wire_http_ingest"))
			.header("content-type", WIRE_CONTENT_TYPE)
			.header("accept", WIRE_CONTENT_TYPE)
			.header("idempotency-key", "wire-idem-test-001")
			.body(ingest_body.clone())
			.send()
			.await
			.unwrap();

		assert_eq!(resp.status(), 200);
		let res: BatchResult = leptoskit_wire::from_bytes_with(
			&resp.bytes().await.unwrap(),
			None,
			&Limits::rpc(),
			true,
		)
		.unwrap();
		assert_eq!(res.accepted, 100);

		if let Some(prev) = &first_res {
			assert_eq!(&res, prev);
		}

		first_res = Some(res);
	}

	assert_eq!(MUTATION_CALLS.load(Ordering::SeqCst), before + 1);

	// 7. Corrupt / truncated LKW frame returns 400 Invalid, never 500.
	let corrupt = http
		.post(format!("{origin}/rpc/wire_http_telemetry"))
		.header("content-type", WIRE_CONTENT_TYPE)
		.header("accept", WIRE_CONTENT_TYPE)
		.body(vec![0x4C, 0x05, 0xFF, 0xFF])
		.send()
		.await
		.unwrap();
	assert_eq!(corrupt.status(), 400);

	// 8. Retired LK Pod content type is explicitly rejected with 400.
	let pod = http
		.post(format!("{origin}/rpc/wire_http_empty"))
		.header("content-type", "application/vnd.leptoskit.rpc.v1+bin")
		.body(vec![0u8])
		.send()
		.await
		.unwrap();
	assert_eq!(pod.status(), 400);
	let pod_text = pod.text().await.unwrap();
	assert!(pod_text.contains("LK Pod is retired"));

	handle.abort();
}

#[tokio::test]
async fn transport_enforcement_json_only_and_wire_only_servers() {
	let http = reqwest::Client::new();

	// JSON-only server rejects Wire requests cleanly.
	let (json_origin, json_handle) = spawn_server(RpcConfig::default()).await;
	let rej_wire = http
		.post(format!("{json_origin}/rpc/wire_http_empty"))
		.header("content-type", WIRE_CONTENT_TYPE)
		.body(Vec::<u8>::new())
		.send()
		.await
		.unwrap();
	assert_eq!(rej_wire.status(), 400);
	assert!(rej_wire.text().await.unwrap().contains("not enabled"));
	json_handle.abort();

	// Wire-only server accepts Wire and rejects JSON cleanly.
	let wire_only = RpcConfig {
		transports: vec!["wire".to_owned()],
		default_transport: "wire".to_owned(),
		..RpcConfig::default()
	};
	let (wire_origin, wire_handle) = spawn_server(wire_only).await;
	let rej_json = http
		.post(format!("{wire_origin}/rpc/wire_http_empty"))
		.header("content-type", JSON_CONTENT_TYPE)
		.body("{}")
		.send()
		.await
		.unwrap();
	assert_eq!(rej_json.status(), 400);
	assert!(
		rej_json
			.text()
			.await
			.unwrap()
			.contains("JSON is not enabled")
	);

	let ok_wire = http
		.post(format!("{wire_origin}/rpc/wire_http_empty"))
		.header("content-type", WIRE_CONTENT_TYPE)
		.header("accept", WIRE_CONTENT_TYPE)
		.body(Vec::<u8>::new())
		.send()
		.await
		.unwrap();
	assert_eq!(ok_wire.status(), 200);
	wire_handle.abort();

	// Also verify TransportSet helpers directly.
	assert!(TransportSet::json_and_wire().allows(Transport::Json));
	assert!(TransportSet::json_and_wire().allows(Transport::Wire(Compression::Lz4)));
	assert!(!TransportSet::default().allows(Transport::WIRE));
}
