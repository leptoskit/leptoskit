//! End-to-end LKW v1 binary columnar wire (`application/vnd.leptoskit.wire.v1`)
//! interoperability tests across a real live Axum `leptoskit_rpc` server and
//! the **real generated `Client` + models** for all 5 SDK languages:
//! TypeScript (Node 22), Python 3.12 (sync `Client` + `AsyncClient`),
//! Go (real `client.go`), Dart (real `lib/wire_sdk.dart`), and
//! Rust (compiled & executed generated SDK crate).

#![cfg(all(feature = "server", feature = "sqlite"))]

use std::net::SocketAddr;
use std::path::Path;
use std::process::Command;

use leptoskit_rpc as rpc;
use leptoskit_rpc::api;
use leptoskit_rpc::spec::SpecOptions;
use leptoskit_rpc_codegen::GenerateOptions;
use leptoskit_rpc_codegen::Scaffold;
use leptoskit_rpc_codegen::TargetLanguage;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use tokio::net::TcpListener;

/// One sensor sample exercising delta-bitpacked timestamps, dictionary strings,
/// scaled floats, bitpacked u16, RLE bools, and sparse optional strings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SensorReading {
	pub ts_us: i64,
	pub device: String,
	pub temp_c: f64,
	pub pressure: f32,
	pub battery_mv: u16,
	pub anomaly: bool,
	pub note: Option<String>,
}

/// Full 4-shape Rust algebraic data type enum (unit, struct, newtype, tuple).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum EventKind {
	Ping,
	Click { x: i32, y: i32 },
	Metric(f64),
	Range(u32, u32),
}

/// Large heterogeneous response exercising columnar structs, enums, and UTF-8 strings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotPayload {
	pub readings: Vec<SensorReading>,
	pub events: Vec<EventKind>,
	pub tags: Vec<String>,
	pub summary: String,
	pub total: u64,
}

/// Server receipt returned after decoding a client-encoded LKW binary batch request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IngestReceipt {
	pub batch_name: String,
	pub accepted: u32,
	pub avg_temp: f64,
	pub dry_run: bool,
}

#[api]
#[rpc::query]
pub async fn wire_snapshot(
	_cx: &rpc::QueryCx,
	count: u32,
	prefix: String,
) -> rpc::Result<SnapshotPayload> {
	let n = count as usize;
	let devices = [
		"sensor-alpha",
		"sensor-beta",
		"sensor-gamma",
		"sensor-delta",
	];
	let mut readings = Vec::with_capacity(n);

	for i in 0..n {
		readings.push(SensorReading {
			ts_us: 1_733_500_000_000_000i64 + (i as i64) * 10_000,
			device: devices[i % devices.len()].to_owned(),
			temp_c: f64::from(2150 + ((i % 40) as i32) - 20) / 100.0,
			pressure: ((101_325 + ((i % 25) as i32)) as f32) / 100.0,
			battery_mv: 3700 + ((i % 50) as u16),
			anomaly: i % 37 == 0,
			note: if i % 15 == 0 {
				Some(format!("{prefix}-alert-{i:04}"))
			} else {
				None
			},
		});
	}

	let mut events = Vec::with_capacity(n / 2);

	for i in 0..(n / 2) {
		let ev = match i % 4 {
			0 => EventKind::Ping,
			1 => EventKind::Click {
				x: (i as i32) * 3 - 50,
				y: (i as i32) * 5,
			},
			2 => EventKind::Metric(f64::from((i as i32) * 25) / 100.0),
			_ => EventKind::Range(i as u32, (i as u32) + 10),
		};

		events.push(ev);
	}

	let tags = (0..16)
		.map(|i| format!("{prefix}/café-🚀-{i:03}"))
		.collect();

	Ok(SnapshotPayload {
		readings,
		events,
		tags,
		summary: format!("{prefix}:{n}"),
		total: n as u64,
	})
}

#[api]
#[rpc::mutation]
pub async fn wire_ingest(
	_cx: &rpc::MutationCx,
	batch_name: String,
	readings: Vec<SensorReading>,
	dry_run: bool,
) -> rpc::Result<IngestReceipt> {
	let accepted = readings.len() as u32;
	let avg_temp = if readings.is_empty() {
		0.0
	} else {
		readings.iter().map(|r| r.temp_c).sum::<f64>() / (readings.len() as f64)
	};

	Ok(IngestReceipt {
		batch_name,
		accepted,
		avg_temp,
		dry_run,
	})
}

#[api]
#[rpc::query]
pub async fn wire_ping(_cx: &rpc::QueryCx) -> rpc::Result<String> {
	Ok("pong".to_owned())
}

#[api]
#[rpc::query]
pub async fn wire_fail(_cx: &rpc::QueryCx, reason: String) -> rpc::Result<String> {
	Err(rpc::Error::invalid(reason))
}

async fn start_server() -> SocketAddr {
	let db = leptoskit_db::testing::sqlite().await;
	let app = rpc::server::Server::new(db).with_wire().router::<()>();
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	tokio::spawn(async move {
		axum::serve(listener, app).await.unwrap();
	});
	addr
}

fn generate_wire_sdk(language: TargetLanguage, package: &str, default_wire: bool, dir: &Path) {
	let spec = rpc::spec::collect(&SpecOptions::new("WireInterop", "0.1.0")).expect("collect spec");
	spec.generate(
		&GenerateOptions::new(language, package)
			.with_wire(true)
			.with_default_wire(default_wire),
	)
	.write_to(dir, Scaffold::Full)
	.expect("write sdk");
}

#[tokio::test(flavor = "multi_thread")]
async fn rust_http_wire_roundtrip_and_negotiation() {
	let addr = start_server().await;
	let client = reqwest::Client::new();
	let url = format!("http://{addr}/rpc/wire_snapshot");

	// 1. JSON baseline.
	let json_resp = client
		.post(&url)
		.header("content-type", "application/json")
		.header("accept", "application/json")
		.body(r#"{"count":200,"prefix":"quant"}"#)
		.send()
		.await
		.unwrap();
	assert_eq!(json_resp.status(), 200);
	let json_bytes = json_resp.bytes().await.unwrap();
	let expected: SnapshotPayload = serde_json::from_slice(&json_bytes).unwrap();
	assert_eq!(expected.readings.len(), 200);
	assert_eq!(expected.events.len(), 100);

	// 2. LKW wire uncompressed, Auto-LZ4, and Deflate.
	let args = leptoskit_wire::to_bytes_with(
		&WireSnapshot {
			count: 200,
			prefix: "quant".to_owned(),
		},
		leptoskit_wire::Options::fast().human_readable(true),
	)
	.unwrap();

	let mut wire_sizes = Vec::new();
	for accept in [
		"application/vnd.leptoskit.wire.v1; compress=none",
		leptoskit_wire::CONTENT_TYPE,
		"application/vnd.leptoskit.wire.v1; compress=deflate",
	] {
		let resp = client
			.post(&url)
			.header("content-type", leptoskit_wire::CONTENT_TYPE)
			.header("accept", accept)
			.body(args.clone())
			.send()
			.await
			.unwrap();
		assert_eq!(resp.status(), 200, "accept={accept}");
		assert_eq!(
			resp.headers()
				.get("content-type")
				.unwrap()
				.to_str()
				.unwrap(),
			leptoskit_wire::CONTENT_TYPE
		);
		let bytes = resp.bytes().await.unwrap();
		wire_sizes.push(bytes.len());
		let got: SnapshotPayload =
			leptoskit_wire::from_bytes_with(&bytes, None, &leptoskit_wire::Limits::rpc(), true)
				.unwrap();
		assert_eq!(got, expected, "mismatch for accept={accept}");
	}

	eprintln!(
		"HTTP wire_snapshot(200): JSON={} B | LKW-raw={} B ({:.1}x) | LKW-wire(Auto-LZ4)={} B \
		 ({:.1}x) | LKW-Deflate={} B ({:.1}x)",
		json_bytes.len(),
		wire_sizes[0],
		json_bytes.len() as f64 / wire_sizes[0] as f64,
		wire_sizes[1],
		json_bytes.len() as f64 / wire_sizes[1] as f64,
		wire_sizes[2],
		json_bytes.len() as f64 / wire_sizes[2] as f64,
	);

	assert!(
		json_bytes.len() / wire_sizes[0] >= 10,
		"expected >=10x reduction: json={}B, lkw_raw={}B",
		json_bytes.len(),
		wire_sizes[0]
	);
	assert!(
		json_bytes.len() / wire_sizes[2] >= 15,
		"expected >=15x reduction: json={}B, lkw_deflate={}B",
		json_bytes.len(),
		wire_sizes[2]
	);

	// 3. Retired LK Pod content type is still rejected.
	let pod_resp = client
		.post(&url)
		.header("content-type", "application/vnd.leptoskit.rpc.v1+bin")
		.body(vec![1, 2, 3])
		.send()
		.await
		.unwrap();
	assert_eq!(pod_resp.status(), 400);
	let err_text = pod_resp.text().await.unwrap();
	assert!(err_text.contains("LK Pod is retired"), "{err_text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn typescript_sdk_wire_interop() {
	let addr = start_server().await;
	let dir = tempfile::Builder::new()
		.prefix("lkw_ts_sdk_")
		.tempdir()
		.unwrap();
	generate_wire_sdk(TargetLanguage::TypeScript, "wire-sdk", true, dir.path());

	let script = format!(
		r#"import {{ Client, FnError, WIRE_CONTENT_TYPE, decodeWireSync }} from "./index.ts";
import assert from "node:assert/strict";

const url = "http://{addr}";
const transports = ["json", "wire", "wire+raw", "wire+lz4", "wire+deflate"] as const;

// 1. Default transport must be "wire" when generated with default_wire = true.
let seenContentType = "";
const defaultClient = new Client({{
	serverUrl: url,
	fetch: async (input, init) => {{
		const resp = await globalThis.fetch(input, init);
		seenContentType = resp.headers.get("content-type") ?? "";
		return resp;
	}},
}});
assert.equal(defaultClient.transport, "wire");
assert.equal(await defaultClient.wirePing(), "pong");
assert.ok(seenContentType.includes(WIRE_CONTENT_TYPE), `expected wire response, got ${{seenContentType}}`);

// 2. All 5 transports + queries, mutations, empty args, and structured errors.
let baseline: any = null;
for (const transport of transports) {{
	const api = new Client({{ serverUrl: url, transport }});
	assert.equal(await api.wirePing(), "pong");

	await assert.rejects(
		() => api.wireFail({{ reason: `bad-${{transport}}` }}),
		(err: unknown) =>
			err instanceof FnError &&
			err.kind === "invalid" &&
			err.status === 400 &&
			err.message.includes(`bad-${{transport}}`),
	);

	const snap = await api.wireSnapshot({{ count: 200, prefix: "ts-test" }});
	assert.equal(snap.readings.length, 200);
	assert.equal(snap.events.length, 100);
	assert.equal(snap.tags[0], "ts-test/café-🚀-000");
	assert.equal(snap.summary, "ts-test:200");
	assert.equal(snap.total, 200);
	if (baseline === null) {{
		baseline = snap;
	}} else {{
		assert.deepEqual(snap, baseline, `mismatch for ${{transport}}`);
	}}

	const receipt = await api.wireIngest({{
		batch_name: `batch-${{transport}}`,
		readings: snap.readings.slice(0, 12),
		dry_run: transport !== "json",
	}});
	assert.equal(receipt.batch_name, `batch-${{transport}}`);
	assert.equal(receipt.accepted, 12);
	assert.equal(receipt.dry_run, transport !== "json");
	assert.ok(Math.abs(receipt.avg_temp - 21.355) < 0.01, `avg_temp=${{receipt.avg_temp}}`);
}}

// 3. Measure Pure-TS decodeWireSync speed vs JSON.parse on 2,000 rows + 1,000 ADTs.
const jsonRes = await fetch(`${{url}}/rpc/wire_snapshot`, {{
	method: "POST",
	headers: {{ "content-type": "application/json", accept: "application/json" }},
	body: JSON.stringify({{ count: 2000, prefix: "bench" }}),
}});
const jsonText = await jsonRes.text();
const wireRes = await fetch(`${{url}}/rpc/wire_snapshot`, {{
	method: "POST",
	headers: {{ "content-type": "application/json", accept: WIRE_CONTENT_TYPE }},
	body: JSON.stringify({{ count: 2000, prefix: "bench" }}),
}});
const wireBuf = new Uint8Array(await wireRes.arrayBuffer());
assert.deepEqual(decodeWireSync(wireBuf), JSON.parse(jsonText));

for (let i = 0; i < 15; i++) {{
	JSON.parse(jsonText);
	decodeWireSync(wireBuf);
}}
const iters = 60;
const t0 = performance.now();
for (let i = 0; i < iters; i++) JSON.parse(jsonText);
const jsonMs = (performance.now() - t0) / iters;
const t1 = performance.now();
for (let i = 0; i < iters; i++) decodeWireSync(wireBuf);
const wireMs = (performance.now() - t1) / iters;
console.log(
	`TS_BENCH json=${{jsonText.length}}B wire=${{wireBuf.length}}B ratio=${{(jsonText.length / wireBuf.length).toFixed(1)}}x json_ms=${{jsonMs.toFixed(3)}} wire_ms=${{wireMs.toFixed(3)}} speedup=${{(jsonMs / wireMs).toFixed(2)}}x`,
);
console.log("TS_WIRE_OK");
"#
	);
	std::fs::write(dir.path().join("verify.ts"), script).unwrap();

	let out = Command::new("node")
		.args(["--experimental-strip-types", "--no-warnings", "verify.ts"])
		.current_dir(dir.path())
		.output()
		.expect("run node");
	let stdout = String::from_utf8_lossy(&out.stdout);
	let stderr = String::from_utf8_lossy(&out.stderr);
	assert!(
		out.status.success(),
		"TypeScript wire SDK failed:\nstdout: {stdout}\nstderr: {stderr}"
	);

	for line in stdout.lines() {
		if line.starts_with("TS_BENCH ") {
			eprintln!("{line}");
		}
	}

	assert!(stdout.contains("TS_WIRE_OK"));
}

#[tokio::test(flavor = "multi_thread")]
async fn python_sdk_wire_interop() {
	let addr = start_server().await;
	let dir = tempfile::Builder::new()
		.prefix("lkw_py_sdk_")
		.tempdir()
		.unwrap();
	generate_wire_sdk(TargetLanguage::Python, "wire_sdk", true, dir.path());

	let script = format!(
		r#"import asyncio
import urllib.error
import urllib.request
from wire_sdk import AsyncClient, Client, FnError, WIRE_CONTENT_TYPE

url = "http://{addr}"
transports = ["json", "wire", "wire+raw", "wire+lz4", "wire+deflate"]
baseline = None

# 1. Default transport must be "wire" when generated with default_wire = True.
default_client = Client(url)
assert default_client.transport == "wire"
assert default_client.wire_ping() == "pong"

# 2. Sync Client across all 5 transports + queries, mutations, empty args, errors.
for transport in transports:
    api = Client(url, transport=transport)
    assert api.wire_ping() == "pong"

    try:
        api.wire_fail(reason=f"bad-{{transport}}")
        raise AssertionError("expected FnError")
    except FnError as err:
        assert err.kind == "invalid", err
        assert err.status == 400, err
        assert f"bad-{{transport}}" in err.message, err

    snap = api.wire_snapshot(count=200, prefix="py-test")
    assert len(snap["readings"]) == 200
    assert len(snap["events"]) == 100
    assert snap["tags"][0] == "py-test/café-🚀-000"
    assert snap["summary"] == "py-test:200"
    assert snap["total"] == 200
    if baseline is None:
        baseline = snap
    else:
        assert snap == baseline, f"mismatch for {{transport}}"

    receipt = api.wire_ingest(
        batch_name=f"batch-{{transport}}",
        readings=snap["readings"][:12],
        dry_run=(transport != "json"),
    )
    assert receipt["batch_name"] == f"batch-{{transport}}"
    assert receipt["accepted"] == 12
    assert receipt["dry_run"] == (transport != "json")
    assert abs(receipt["avg_temp"] - 21.355) < 0.01

# 3. AsyncClient over real HTTP (via stdlib urllib adapter implementing httpx's interface).
class _Resp:
    def __init__(self, status_code: int, headers: dict[str, str], content: bytes) -> None:
        self.status_code = status_code
        self.headers = {{k.lower(): v for k, v in headers.items()}}
        self.content = content
        self.text = content.decode("utf-8", "replace")

class _AsyncUrllibHttp:
    def __init__(self) -> None:
        self.last_content_type = ""
        self.closed = False

    async def request(self, method: str, req_url: str, *, headers=None, content=None) -> _Resp:
        def _send() -> _Resp:
            req = urllib.request.Request(req_url, data=content, method=method, headers=dict(headers or {{}}))
            try:
                with urllib.request.urlopen(req, timeout=15.0) as r:
                    raw = r.read()
                    hdrs = dict(r.headers.items())
                    self.last_content_type = r.headers.get("Content-Type", "")
                    return _Resp(r.status, hdrs, raw)
            except urllib.error.HTTPError as e:
                raw = e.read()
                return _Resp(e.code, dict(e.headers.items()), raw)
        return await asyncio.to_thread(_send)

    async def aclose(self) -> None:
        self.closed = True

async def verify_async() -> None:
    http = _AsyncUrllibHttp()
    async with AsyncClient(url, http=http) as default_async:
        assert default_async.transport == "wire"
        assert await default_async.wire_ping() == "pong"
        assert WIRE_CONTENT_TYPE in http.last_content_type
    assert http.closed

    for transport in transports:
        adapter = _AsyncUrllibHttp()
        async with AsyncClient(url, http=adapter, transport=transport) as api:
            snap = await api.wire_snapshot(count=40, prefix="py-async")
            assert len(snap["readings"]) == 40
            assert len(snap["events"]) == 20
            receipt = await api.wire_ingest(
                batch_name=f"async-{{transport}}",
                readings=snap["readings"][:6],
                dry_run=(transport != "json"),
            )
            assert receipt["accepted"] == 6
            try:
                await api.wire_fail(reason=f"async-bad-{{transport}}")
                raise AssertionError("expected FnError")
            except FnError as err:
                assert err.kind == "invalid" and err.status == 400

asyncio.run(verify_async())
print("PY_WIRE_OK")
"#
	);
	std::fs::write(dir.path().join("verify.py"), script).unwrap();

	let out = Command::new("python3")
		.arg("verify.py")
		.current_dir(dir.path())
		.output()
		.expect("run python3");
	assert!(
		out.status.success(),
		"Python wire SDK failed:\nstdout: {}\nstderr: {}",
		String::from_utf8_lossy(&out.stdout),
		String::from_utf8_lossy(&out.stderr)
	);
	assert!(String::from_utf8_lossy(&out.stdout).contains("PY_WIRE_OK"));
}

#[tokio::test(flavor = "multi_thread")]
async fn go_sdk_wire_interop() {
	let addr = start_server().await;
	let dir = tempfile::Builder::new()
		.prefix("lkw_go_sdk_")
		.tempdir()
		.unwrap();
	generate_wire_sdk(TargetLanguage::Go, "wiresdk", true, dir.path());

	// Keep the REAL generated `client.go`, `models.go`, and `wire.go` untouched!
	// Replace only `live.go` with a tiny offline stub so `go test` doesn't need
	// network access to fetch gorilla/websocket.
	std::fs::write(
		dir.path().join("live.go"),
		r#"package wiresdk

import "context"

type LiveOptions struct{}
type liveClient struct{}
type LiveConnection struct{}
type LiveSubscription[T any] struct{}

func (c *Client) Live() *LiveConnection { return nil }
func LiveSubscribe[T any](_ context.Context, _ *LiveConnection, _ string, _ any) (*LiveSubscription[T], error) {
	return nil, nil
}
func LiveMutate[T any](_ context.Context, _ *LiveConnection, _ string, _ any) (T, error) {
	var zero T
	return zero, nil
}
"#,
	)
	.unwrap();
	std::fs::write(
		dir.path().join("go.mod"),
		"module example.com/wiresdk\n\ngo 1.22\n",
	)
	.unwrap();
	let _ = std::fs::remove_file(dir.path().join("go.sum"));

	let test_go = format!(
		r#"package wiresdk

import (
	"context"
	"errors"
	"math"
	"reflect"
	"strings"
	"testing"
)

func TestGoRealGeneratedClientWireInterop(t *testing.T) {{
	ctx := context.Background()
	baseURL := "http://{addr}"

	// 1. Default transport must be TransportWire when generated with default_wire = true.
	defaultClient := NewClient(baseURL)
	if defaultClient.Transport != TransportWire {{
		t.Fatalf("expected default TransportWire, got %q", defaultClient.Transport)
	}}
	pong, err := defaultClient.WirePing(ctx)
	if err != nil || pong != "pong" {{
		t.Fatalf("default WirePing: pong=%q err=%v", pong, err)
	}}

	// 2. Exercise REAL generated Client methods across all 5 transports.
	transports := []WireTransport{{TransportJSON, TransportWire, TransportWireRaw, TransportWireLZ4, TransportWireDeflate}}
	var baseline SnapshotPayload

	for idx, tr := range transports {{
		api := NewClient(baseURL)
		api.Transport = tr

		p, err := api.WirePing(ctx)
		if err != nil || p != "pong" {{
			t.Fatalf("WirePing %s: p=%q err=%v", tr, p, err)
		}}

		_, err = api.WireFail(ctx, "bad-"+string(tr))
		var fnErr *FnError
		if !errors.As(err, &fnErr) || fnErr.Kind != KindInvalid || fnErr.Status != 400 || !strings.Contains(fnErr.Message, "bad-"+string(tr)) {{
			t.Fatalf("WireFail %s: expected KindInvalid/400, got %#v", tr, err)
		}}

		snap, err := api.WireSnapshot(ctx, 200, "go-test")
		if err != nil {{
			t.Fatalf("WireSnapshot %s: %v", tr, err)
		}}
		if len(snap.Readings) != 200 || len(snap.Events) != 100 || snap.Tags[0] != "go-test/café-🚀-000" {{
			t.Fatalf("unexpected snapshot for %s: len=%d/%d tag0=%q", tr, len(snap.Readings), len(snap.Events), snap.Tags[0])
		}}
		if idx == 0 {{
			baseline = snap
		}} else if !reflect.DeepEqual(snap, baseline) {{
			t.Fatalf("snapshot mismatch between json and %s", tr)
		}}

		receipt, err := api.WireIngest(ctx, "batch-"+string(tr), snap.Readings[:12], tr != TransportJSON)
		if err != nil {{
			t.Fatalf("WireIngest %s: %v", tr, err)
		}}
		if receipt.Accepted != 12 || receipt.BatchName != "batch-"+string(tr) || receipt.DryRun != (tr != TransportJSON) || math.Abs(receipt.AvgTemp-21.355) >= 0.01 {{
			t.Fatalf("unexpected receipt for %s: %+v", tr, receipt)
		}}
	}}
}}
"#
	);
	std::fs::write(dir.path().join("wire_interop_test.go"), test_go).unwrap();

	let out = Command::new("go")
		.args(["test", "-v", "./..."])
		.current_dir(dir.path())
		.output()
		.expect("run go test");
	assert!(
		out.status.success(),
		"Go real generated Client failed:\nstdout: {}\nstderr: {}",
		String::from_utf8_lossy(&out.stdout),
		String::from_utf8_lossy(&out.stderr)
	);
}

/// Writes offline local `package:http` (backed by `dart:io` `HttpClient`) and
/// `lib/src/live.dart` stubs so the real generated Dart `Client` runs with zero
/// network `dart pub` calls.
fn write_dart_offline_stubs(dir: &Path) {
	std::fs::create_dir_all(dir.join(".dart_tool")).unwrap();
	std::fs::create_dir_all(dir.join("_offline_http/lib")).unwrap();
	std::fs::write(
		dir.join("_offline_http/lib/http.dart"),
		r"import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

class Request {
  Request(this.method, this.url);
  final String method;
  final Uri url;
  final Map<String, String> headers = <String, String>{};
  Uint8List bodyBytes = Uint8List(0);
}

class StreamedResponse {
  StreamedResponse(this.statusCode, this.headers, this.bytes);
  final int statusCode;
  final Map<String, String> headers;
  final Uint8List bytes;
}

class Response {
  Response(this.statusCode, this.headers, this.bodyBytes);
  final int statusCode;
  final Map<String, String> headers;
  final Uint8List bodyBytes;
  String get body => utf8.decode(bodyBytes, allowMalformed: true);
  static Future<Response> fromStream(StreamedResponse s) async =>
      Response(s.statusCode, s.headers, s.bytes);
}

class Client {
  final HttpClient _io = HttpClient();
  Future<StreamedResponse> send(Request request) async {
    final req = await _io.openUrl(request.method, request.url);
    request.headers.forEach((k, v) => req.headers.set(k, v));
    if (request.bodyBytes.isNotEmpty) {
      req.add(request.bodyBytes);
    }
    final resp = await req.close();
    final builder = BytesBuilder(copy: false);
    await for (final chunk in resp) {
      builder.add(chunk);
    }
    final hdrs = <String, String>{};
    resp.headers.forEach((name, values) {
      hdrs[name.toLowerCase()] = values.join(', ');
    });
    return StreamedResponse(resp.statusCode, hdrs, builder.toBytes());
  }
  void close() => _io.close(force: true);
}
",
	)
	.unwrap();
	std::fs::write(
		dir.join("lib/src/live.dart"),
		r"class LiveOptions {
  const LiveOptions();
}
class LiveConnection {
  LiveConnection(Uri _uri, LiveOptions _options);
  Stream<T> watch<T>(String _name, Map<String, Object?> _args, T Function(Object?) _decode) => Stream<T>.empty();
  Future<Object?> mutate(String _name, Map<String, Object?> _args, {String? idempotencyKey}) async => null;
  void close() {}
}
Uri liveUrl(String? serverUrl, String livePath) => Uri.parse('${serverUrl ?? ''}$livePath');
",
	)
	.unwrap();
	std::fs::write(
		dir.join(".dart_tool/package_config.json"),
		r#"{
  "configVersion": 2,
  "packages": [
    {
      "name": "wire_sdk",
      "rootUri": "../",
      "packageUri": "lib/",
      "languageVersion": "3.0"
    },
    {
      "name": "http",
      "rootUri": "../_offline_http",
      "packageUri": "lib/",
      "languageVersion": "3.0"
    }
  ]
}
"#,
	)
	.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs dart; run with --run-ignored all"]
async fn dart_sdk_wire_interop() {
	let addr = start_server().await;
	let dir = tempfile::Builder::new()
		.prefix("lkw_dart_sdk_")
		.tempdir()
		.unwrap();
	generate_wire_sdk(TargetLanguage::Dart, "wire_sdk", true, dir.path());
	write_dart_offline_stubs(dir.path());

	let script = format!(
		r"import 'package:http/http.dart' as http;
import 'package:wire_sdk/wire_sdk.dart';

bool deepEqual(Object? a, Object? b) {{
  if (a == b) return true;
  if (a is List && b is List) {{
    if (a.length != b.length) return false;
    for (var i = 0; i < a.length; i++) {{
      if (!deepEqual(a[i], b[i])) return false;
    }}
    return true;
  }}
  if (a is Map && b is Map) {{
    if (a.length != b.length) return false;
    for (final k in a.keys) {{
      if (!b.containsKey(k) || !deepEqual(a[k], b[k])) return false;
    }}
    return true;
  }}
  return false;
}}

Future<void> main() async {{
  const baseUrl = 'http://{addr}';

  // 1. Default transport must be WireTransport.wire when generated with default_wire = true.
  final defaultHttp = http.Client();
  final defaultClient = Client(serverUrl: baseUrl, httpClient: defaultHttp);
  try {{
    if (defaultClient.transport != WireTransport.wire) {{
      throw StateError('expected default WireTransport.wire, got ${{defaultClient.transport}}');
    }}
    if (await defaultClient.wirePing() != 'pong') {{
      throw StateError('unexpected default wirePing');
    }}
  }} finally {{
    defaultHttp.close();
  }}

  // 2. Exercise REAL generated Client methods + models across all 5 transports.
  Map<String, Object?>? baseline;
  for (final tr in WireTransport.values) {{
    final httpClient = http.Client();
    final api = Client(serverUrl: baseUrl, httpClient: httpClient, transport: tr);
    try {{
      if (await api.wirePing() != 'pong') {{
        throw StateError('unexpected wirePing for $tr');
      }}

      var caught = false;
      try {{
        await api.wireFail(reason: 'bad-${{tr.name}}');
      }} on FnError catch (err) {{
        if (err.kind != 'invalid' || err.status != 400 || !err.message.contains('bad-${{tr.name}}')) {{
          throw StateError('unexpected FnError for $tr: $err');
        }}
        caught = true;
      }}
      if (!caught) throw StateError('expected FnError for $tr');

      final snap = await api.wireSnapshot(count: 200, prefix: 'dart-test');
      if (snap.readings.length != 200 || snap.events.length != 100 || snap.tags[0] != 'dart-test/café-🚀-000') {{
        throw StateError('unexpected snap for $tr');
      }}
      final snapJson = snap.toJson();
      if (baseline == null) {{
        baseline = snapJson;
      }} else if (!deepEqual(snapJson, baseline)) {{
        throw StateError('deepEqual mismatch between JSON and $tr');
      }}

      final receipt = await api.wireIngest(
        batchName: 'batch-${{tr.name}}',
        readings: snap.readings.sublist(0, 12),
        dryRun: tr != WireTransport.json,
      );
      if (receipt.accepted != 12 ||
          receipt.batchName != 'batch-${{tr.name}}' ||
          receipt.dryRun != (tr != WireTransport.json) ||
          (receipt.avgTemp - 21.355).abs() > 0.01) {{
        throw StateError('unexpected receipt for $tr: ${{receipt.toJson()}}');
      }}
    }} finally {{
      httpClient.close();
    }}
  }}
  print('DART_WIRE_OK');
}}
"
	);
	std::fs::write(dir.path().join("verify.dart"), script).unwrap();

	let out = Command::new("dart")
		.args(["run", "verify.dart"])
		.current_dir(dir.path())
		.output()
		.expect("run dart");
	assert!(
		out.status.success(),
		"Dart real generated Client failed:\nstdout: {}\nstderr: {}",
		String::from_utf8_lossy(&out.stdout),
		String::from_utf8_lossy(&out.stderr)
	);
	assert!(String::from_utf8_lossy(&out.stdout).contains("DART_WIRE_OK"));
}

#[tokio::test(flavor = "multi_thread")]
async fn rust_sdk_wire_interop() {
	let addr = start_server().await;
	let dir = tempfile::Builder::new()
		.prefix("lkw_rust_sdk_")
		.tempdir()
		.unwrap();
	generate_wire_sdk(TargetLanguage::Rust, "wire_sdk", true, dir.path());

	// Point `leptoskit_wire` at the local workspace crate and add tokio dev-dep so the
	// REAL generated Rust SDK crate compiles and executes completely offline.
	let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
	let workspace_root = manifest_dir
		.parent()
		.and_then(Path::parent)
		.expect("workspace root");
	let wire_crate_path = workspace_root.join("crates/leptoskit_wire");
	let cargo_toml_path = dir.path().join("Cargo.toml");
	let cargo_toml = std::fs::read_to_string(&cargo_toml_path).unwrap();
	let patched = cargo_toml.replace(
		"leptoskit_wire = \"0.4\"",
		&format!("leptoskit_wire = {{ path = {wire_crate_path:?} }}"),
	) + "\n[dev-dependencies]\ntokio = { version = \"1\", features = [\"macros\", \"rt-multi-thread\"] }\n";
	std::fs::write(&cargo_toml_path, patched).unwrap();

	// Reuse the workspace's Cargo.lock so `--offline` resolves every crate from local cache.
	std::fs::copy(
		workspace_root.join("Cargo.lock"),
		dir.path().join("Cargo.lock"),
	)
	.unwrap();

	std::fs::create_dir_all(dir.path().join("tests")).unwrap();
	let test_rs = format!(
		r#"use wire_sdk::{{Client, Error, FnErrorKind, Transport}};

#[tokio::test]
async fn real_generated_rust_client_wire_interop() {{
	let base_url = "http://{addr}";

	// 1. Default transport must be Wire when generated with default_wire = true.
	let default_client = Client::with_server_url(base_url);
	assert_eq!(default_client.wire_ping().await.unwrap(), "pong");

	// 2. Exercise REAL generated Client methods across all 5 transports.
	let transports = [
		Transport::Json,
		Transport::Wire,
		Transport::WireRaw,
		Transport::WireLz4,
		Transport::WireDeflate,
	];
	let mut baseline = None;

	for transport in transports {{
		let api = Client::with_server_url(base_url).with_transport(transport);
		assert_eq!(api.wire_ping().await.unwrap(), "pong");

		let err = api
			.wire_fail(format!("bad-{{transport:?}}"))
			.await
			.expect_err("expected invalid error");
		match err {{
			Error::Fn {{ kind, message, .. }} => {{
				assert_eq!(kind, FnErrorKind::Invalid);
				assert!(message.contains(&format!("bad-{{transport:?}}")), "{{message}}");
			}}
			other => panic!("unexpected error variant for {{transport:?}}: {{other:?}}"),
		}}

		let snap = api
			.wire_snapshot(200, "rust-sdk".to_owned())
			.await
			.unwrap();
		assert_eq!(snap.readings.len(), 200);
		assert_eq!(snap.events.len(), 100);
		assert_eq!(snap.tags[0], "rust-sdk/café-🚀-000");
		assert_eq!(snap.summary, "rust-sdk:200");
		assert_eq!(snap.total, 200);

		let snap_json = serde_json::to_value(&snap).unwrap();
		if let Some(ref expected) = baseline {{
			assert_eq!(&snap_json, expected, "mismatch for {{transport:?}}");
		}} else {{
			baseline = Some(snap_json);
		}}

		let dry_run = !matches!(transport, Transport::Json);
		let receipt = api
			.wire_ingest(
				format!("batch-{{transport:?}}"),
				snap.readings[..12].to_vec(),
				dry_run,
			)
			.await
			.unwrap();
		assert_eq!(receipt.batch_name, format!("batch-{{transport:?}}"));
		assert_eq!(receipt.accepted, 12);
		assert_eq!(receipt.dry_run, dry_run);
		assert!((receipt.avg_temp - 21.355).abs() < 0.01, "avg_temp={{}}", receipt.avg_temp);
	}}
}}
"#
	);
	std::fs::write(dir.path().join("tests/wire_roundtrip.rs"), test_rs).unwrap();

	let out = Command::new("cargo")
		.args([
			"test",
			"--no-default-features",
			"--offline",
			"--test",
			"wire_roundtrip",
		])
		.env("CARGO_BUILD_JOBS", "4")
		.current_dir(dir.path())
		.output()
		.expect("run cargo test on generated Rust SDK");
	assert!(
		out.status.success(),
		"Rust real generated SDK failed:\nstdout: {}\nstderr: {}",
		String::from_utf8_lossy(&out.stdout),
		String::from_utf8_lossy(&out.stderr)
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_multi_transport_wire_interop() {
	let addr = start_server().await;
	let base_url = format!("http://{addr}");
	let dir = tempfile::Builder::new()
		.prefix("lkw_cli_sdk_")
		.tempdir()
		.unwrap();
	generate_wire_sdk(TargetLanguage::Cli, "wire_cli", true, dir.path());

	let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
	let workspace_root = manifest_dir
		.parent()
		.and_then(Path::parent)
		.expect("workspace root");
	let wire_crate_path = workspace_root.join("crates/leptoskit_wire");
	let cargo_toml_path = dir.path().join("Cargo.toml");
	let cargo_toml = std::fs::read_to_string(&cargo_toml_path).unwrap();
	assert!(
		cargo_toml.contains("leptoskit_wire = \"0.5\""),
		"generated CLI Cargo.toml missing leptoskit_wire dep"
	);
	let patched = cargo_toml.replace(
		"leptoskit_wire = \"0.5\"",
		&format!("leptoskit_wire = {{ path = {wire_crate_path:?} }}"),
	);
	std::fs::write(&cargo_toml_path, patched).unwrap();

	std::fs::copy(
		workspace_root.join("Cargo.lock"),
		dir.path().join("Cargo.lock"),
	)
	.unwrap();

	let build = Command::new("cargo")
		.args(["build", "--offline"])
		.env("CARGO_BUILD_JOBS", "4")
		.current_dir(dir.path())
		.output()
		.expect("build generated CLI");
	assert!(
		build.status.success(),
		"generated CLI failed to build:\nstdout: {}\nstderr: {}",
		String::from_utf8_lossy(&build.stdout),
		String::from_utf8_lossy(&build.stderr)
	);

	let bin = dir.path().join("target/debug/wire_cli");

	// 1. Default transport (compiled with default_wire = true) works without --transport.
	let def = Command::new(&bin)
		.args(["--server-url", &base_url, "wire-ping"])
		.output()
		.expect("run wire_cli default");
	assert!(
		def.status.success(),
		"default ping failed: {}",
		String::from_utf8_lossy(&def.stderr)
	);
	assert_eq!(String::from_utf8_lossy(&def.stdout).trim(), "\"pong\"");

	// 2. Exercise all 5 transports via --transport across query + mutation.
	let mut baseline: Option<serde_json::Value> = None;

	for transport in ["json", "wire", "wire+raw", "wire+lz4", "wire+deflate"] {
		let snap_out = Command::new(&bin)
			.args([
				"--server-url",
				&base_url,
				"--transport",
				transport,
				"wire-snapshot",
				"--count",
				"32",
				"--prefix",
				"\"cli-test\"",
			])
			.output()
			.expect("run wire-snapshot");
		assert!(
			snap_out.status.success(),
			"wire-snapshot failed for {transport}: {}",
			String::from_utf8_lossy(&snap_out.stderr)
		);
		let snap: serde_json::Value = serde_json::from_slice(&snap_out.stdout)
			.unwrap_or_else(|e| panic!("invalid JSON stdout for {transport}: {e}"));
		assert_eq!(snap["readings"].as_array().unwrap().len(), 32);
		assert_eq!(snap["tags"][0], "cli-test/café-🚀-000");

		if let Some(ref expected) = baseline {
			assert_eq!(
				&snap, expected,
				"snapshot mismatch for --transport {transport}"
			);
		} else {
			baseline = Some(snap.clone());
		}

		let readings_slice =
			serde_json::to_string(&snap["readings"].as_array().unwrap()[..8]).unwrap();
		let dry_run = if transport == "json" { "false" } else { "true" };
		let ingest_out = Command::new(&bin)
			.args([
				"--server-url",
				&base_url,
				"--transport",
				transport,
				"wire-ingest",
				"--batch-name",
				&format!("\"cli-{transport}\""),
				"--readings",
				&readings_slice,
				"--dry-run",
				dry_run,
			])
			.output()
			.expect("run wire-ingest");
		assert!(
			ingest_out.status.success(),
			"wire-ingest failed for {transport}: {}",
			String::from_utf8_lossy(&ingest_out.stderr)
		);
		let receipt: serde_json::Value = serde_json::from_slice(&ingest_out.stdout).unwrap();
		assert_eq!(receipt["accepted"], 8);
		assert_eq!(receipt["batch_name"], format!("cli-{transport}"));

		assert_eq!(receipt["dry_run"], transport != "json");
	}

	// 3. Environment variable override (both package-specific and LEPTOSKIT_RPC_TRANSPORT).
	for (env_key, env_val) in [
		("WIRE_CLI_TRANSPORT", "wire+raw"),
		("LEPTOSKIT_RPC_TRANSPORT", "wire+deflate"),
	] {
		let env_out = Command::new(&bin)
			.args(["--server-url", &base_url, "wire-ping"])
			.env(env_key, env_val)
			.output()
			.expect("run wire_cli with env transport");
		assert!(
			env_out.status.success(),
			"{env_key}={env_val} failed: {}",
			String::from_utf8_lossy(&env_out.stderr)
		);
		assert_eq!(String::from_utf8_lossy(&env_out.stdout).trim(), "\"pong\"");
	}

	// 4. Name the invalid setting without echoing its contents.
	for key in ["WIRE_CLI_TRANSPORT", "LEPTOSKIT_RPC_TRANSPORT"] {
		let bad_env = Command::new(&bin)
			.args(["--server-url", &base_url, "wire-ping"])
			.env_remove("WIRE_CLI_TRANSPORT")
			.env(key, "private-value")
			.output()
			.expect("run wire_cli with invalid env transport");
		assert_eq!(bad_env.status.code(), Some(2));
		assert!(bad_env.stdout.is_empty());
		let stderr = String::from_utf8_lossy(&bad_env.stderr);
		assert!(stderr.contains(key), "stderr: {stderr}");
		assert!(!stderr.contains("private-value"));
	}
}
