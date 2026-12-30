//! Integration tests for dynamic HTTP compression middleware (`br` and `gzip`).

use std::io::Read as _;
use std::io::Write as _;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use axum::Router;
use axum::body::Body;
use axum::http::HeaderValue;
use axum::http::Request;
use axum::http::Response;
use axum::http::StatusCode;
use axum::http::header;
use axum::middleware;
use axum::routing::get;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use http_body_util::BodyExt as _;
use leptoskit_axum::CompressionOptions;
use leptoskit_axum::GracefulShutdown;
use leptoskit_axum::ReceiptSigner;
use leptoskit_axum::ServeOptions;
use leptoskit_axum::compression_layer;
use leptoskit_axum::compression_layer_with;
use leptoskit_axum::dev_router;
use leptoskit_axum::serve_listener_with;
use leptoskit_axum::signed_receipts_middleware;
use leptoskit_codepush::ed25519_dalek::SigningKey;
use leptoskit_codepush::verify::ReceiptHeaders;
use leptoskit_codepush::verify::ReceiptMachine;
use leptoskit_codepush::verify::ReceiptRequestContext;
use leptoskit_codepush::verify::ReceiptStage;
use leptoskit_codepush::verify::receipts::HEADER_CONTENT_DIGEST;
use leptoskit_codepush::verify::receipts::HEADER_NONCE;
use leptoskit_codepush::verify::receipts::HEADER_RELEASE;
use leptoskit_codepush::verify::receipts::HEADER_REQUEST_DIGEST;
use leptoskit_codepush::verify::receipts::HEADER_SIGNATURE;
use leptoskit_codepush::verify::receipts::HEADER_SIGNATURE_INPUT;
use tokio::io::AsyncReadExt as _;
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpListener;
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tower::util::ServiceExt as _;

struct Scratch {
	path: PathBuf,
}

impl Scratch {
	fn new(tag: &str) -> Self {
		static COUNTER: AtomicU64 = AtomicU64::new(0);
		let unique = COUNTER.fetch_add(1, Ordering::SeqCst);
		let path = std::env::temp_dir().join(format!(
			"leptoskit_axum_compression_test_{tag}_{}_{}",
			std::process::id(),
			unique
		));
		std::fs::create_dir_all(&path).expect("create scratch dir");
		Self { path }
	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.path);
	}
}

fn large_json_payload() -> String {
	let items: Vec<serde_json::Value> = (0..40)
		.map(|index| {
			serde_json::json!({
				"id": index,
				"name": format!("leptoskit-dynamic-compression-entry-{index}"),
				"status": "active",
				"tags": ["rust", "axum", "compression", "performance"],
			})
		})
		.collect();
	serde_json::to_string(&items).expect("serialize json")
}

fn response_with_type(content_type: &'static str, body: Vec<u8>) -> Response<Body> {
	let mut response = Response::new(Body::from(body));
	response
		.headers_mut()
		.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
	response
}

fn header_str<'a>(response: &'a Response<Body>, name: &header::HeaderName) -> Option<&'a str> {
	response
		.headers()
		.get(name)
		.and_then(|value| value.to_str().ok())
}

async fn body_bytes(response: Response<Body>) -> Vec<u8> {
	response
		.into_body()
		.collect()
		.await
		.expect("collect body")
		.to_bytes()
		.to_vec()
}

fn decode_brotli(bytes: &[u8]) -> Vec<u8> {
	let mut out = Vec::new();
	brotli::Decompressor::new(bytes, 4096)
		.read_to_end(&mut out)
		.expect("valid brotli");
	out
}

fn decode_gzip(bytes: &[u8]) -> Vec<u8> {
	let mut out = Vec::new();
	GzDecoder::new(bytes)
		.read_to_end(&mut out)
		.expect("valid gzip");
	out
}

fn encode_gzip(bytes: &[u8]) -> Vec<u8> {
	let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
	encoder.write_all(bytes).expect("write gzip");
	encoder.finish().expect("finish gzip")
}

async fn send_get(router: &Router, uri: &str, accept_encoding: Option<&str>) -> Response<Body> {
	let mut builder = Request::get(uri);
	if let Some(value) = accept_encoding {
		builder = builder.header(header::ACCEPT_ENCODING, value);
	}
	router
		.clone()
		.oneshot(builder.body(Body::empty()).expect("request"))
		.await
		.expect("response")
}

#[tokio::test]
async fn large_json_compresses_with_brotli_and_round_trips() {
	let payload = large_json_payload();
	assert!(payload.len() > 1024);

	let body = payload.clone().into_bytes();
	let router = Router::new()
		.route(
			"/data.json",
			get(move || std::future::ready(response_with_type("application/json", body.clone()))),
		)
		.layer(compression_layer());

	let response = send_get(&router, "/data.json", Some("br")).await;
	assert_eq!(response.status(), StatusCode::OK);
	assert_eq!(header_str(&response, &header::CONTENT_ENCODING), Some("br"));
	assert_eq!(
		header_str(&response, &header::VARY),
		Some("accept-encoding")
	);

	let wire = body_bytes(response).await;
	assert!(
		wire.len() < payload.len(),
		"expected compressed wire ({}) < raw ({})",
		wire.len(),
		payload.len()
	);
	assert_eq!(decode_brotli(&wire), payload.as_bytes());
}

#[tokio::test]
async fn large_json_compresses_with_gzip_and_round_trips() {
	let payload = large_json_payload();
	let body = payload.clone().into_bytes();
	let router = Router::new()
		.route(
			"/data.json",
			get(move || std::future::ready(response_with_type("application/json", body.clone()))),
		)
		.layer(compression_layer());

	let response = send_get(&router, "/data.json", Some("gzip")).await;
	assert_eq!(response.status(), StatusCode::OK);
	assert_eq!(
		header_str(&response, &header::CONTENT_ENCODING),
		Some("gzip")
	);
	assert_eq!(
		header_str(&response, &header::VARY),
		Some("accept-encoding")
	);

	let wire = body_bytes(response).await;
	assert!(wire.len() < payload.len());
	assert_eq!(decode_gzip(&wire), payload.as_bytes());
}

#[tokio::test]
async fn negotiates_brotli_over_gzip_and_respects_q_values() {
	let payload = large_json_payload();
	let body = payload.clone().into_bytes();
	let router = Router::new()
		.route(
			"/data.json",
			get(move || std::future::ready(response_with_type("application/json", body.clone()))),
		)
		.layer(compression_layer());

	let br_resp = send_get(&router, "/data.json", Some("gzip, br")).await;
	assert_eq!(header_str(&br_resp, &header::CONTENT_ENCODING), Some("br"));
	assert_eq!(
		decode_brotli(&body_bytes(br_resp).await),
		payload.as_bytes()
	);

	let gz_resp = send_get(&router, "/data.json", Some("br;q=0, gzip")).await;
	assert_eq!(
		header_str(&gz_resp, &header::CONTENT_ENCODING),
		Some("gzip")
	);
	assert_eq!(decode_gzip(&body_bytes(gz_resp).await), payload.as_bytes());

	let plain_resp = send_get(&router, "/data.json", None).await;
	assert_eq!(header_str(&plain_resp, &header::CONTENT_ENCODING), None);
	assert_eq!(
		header_str(&plain_resp, &header::VARY),
		Some("accept-encoding")
	);
	assert_eq!(body_bytes(plain_resp).await, payload.as_bytes());
}

#[tokio::test]
async fn skips_sse_event_stream() {
	let payload = "data: {\"event\":\"ping\"}\n\n".repeat(80);
	let body = payload.clone().into_bytes();
	let router = Router::new()
		.route(
			"/events",
			get(move || {
				std::future::ready(response_with_type(
					"text/event-stream; charset=utf-8",
					body.clone(),
				))
			}),
		)
		.layer(compression_layer());

	let response = send_get(&router, "/events", Some("br, gzip")).await;
	assert_eq!(response.status(), StatusCode::OK);
	assert_eq!(header_str(&response, &header::CONTENT_ENCODING), None);
	assert_eq!(body_bytes(response).await, payload.as_bytes());
}

#[tokio::test]
async fn skips_lkw_v1_binary_wire() {
	let payload = vec![0x55_u8; 2048];
	let body = payload.clone();
	let body_param = payload.clone();
	let router = Router::new()
		.route(
			"/rpc/raw",
			get(move || {
				std::future::ready(response_with_type(
					"application/vnd.leptoskit.wire.v1",
					body.clone(),
				))
			}),
		)
		.route(
			"/rpc/lz4",
			get(move || {
				std::future::ready(response_with_type(
					"application/vnd.leptoskit.wire.v1; compress=lz4",
					body_param.clone(),
				))
			}),
		)
		.layer(compression_layer());

	for path in ["/rpc/raw", "/rpc/lz4"] {
		let response = send_get(&router, path, Some("br, gzip")).await;
		assert_eq!(response.status(), StatusCode::OK, "{path}");
		assert_eq!(
			header_str(&response, &header::CONTENT_ENCODING),
			None,
			"{path}"
		);
		assert_eq!(body_bytes(response).await, payload, "{path}");
	}
}

#[tokio::test]
async fn skips_small_bodies_and_respects_custom_min_bytes() {
	let payload = br#"{"status":"ok","count":42,"message":"tiny payload"}"#.to_vec();
	assert!(payload.len() < 256);

	let default_body = payload.clone();
	let default_router = Router::new()
		.route(
			"/small",
			get(move || {
				std::future::ready(response_with_type("application/json", default_body.clone()))
			}),
		)
		.layer(compression_layer());

	let uncompressed = send_get(&default_router, "/small", Some("br, gzip")).await;
	assert_eq!(header_str(&uncompressed, &header::CONTENT_ENCODING), None);
	assert_eq!(body_bytes(uncompressed).await, payload);

	let custom_body = payload.clone();
	let custom_router = Router::new()
		.route(
			"/small",
			get(move || {
				std::future::ready(response_with_type("application/json", custom_body.clone()))
			}),
		)
		.layer(compression_layer_with(
			CompressionOptions::default().with_min_bytes(16),
		));

	let compressed = send_get(&custom_router, "/small", Some("br")).await;
	assert_eq!(
		header_str(&compressed, &header::CONTENT_ENCODING),
		Some("br")
	);
	assert_eq!(decode_brotli(&body_bytes(compressed).await), payload);
}

#[tokio::test]
async fn skips_raster_images_and_compresses_svg() {
	let png_payload = vec![0x89_u8; 2048];
	let svg_payload = format!(
		r#"<svg xmlns="http://www.w3.org/2000/svg">{}</svg>"#,
		r#"<rect x="0" y="0" width="10" height="10" fill="currentColor"/>"#.repeat(30)
	);
	assert!(svg_payload.len() > 256);

	let png_body = png_payload.clone();
	let svg_body = svg_payload.clone().into_bytes();
	let router = Router::new()
		.route(
			"/photo.png",
			get(move || std::future::ready(response_with_type("image/png", png_body.clone()))),
		)
		.route(
			"/icon.svg",
			get(move || {
				std::future::ready(response_with_type(
					"image/svg+xml; charset=utf-8",
					svg_body.clone(),
				))
			}),
		)
		.layer(compression_layer());

	let png_resp = send_get(&router, "/photo.png", Some("br, gzip")).await;
	assert_eq!(header_str(&png_resp, &header::CONTENT_ENCODING), None);
	assert_eq!(body_bytes(png_resp).await, png_payload);

	let svg_resp = send_get(&router, "/icon.svg", Some("br")).await;
	assert_eq!(header_str(&svg_resp, &header::CONTENT_ENCODING), Some("br"));
	let svg_wire = body_bytes(svg_resp).await;
	assert!(svg_wire.len() < svg_payload.len());
	assert_eq!(decode_brotli(&svg_wire), svg_payload.as_bytes());
}

#[tokio::test]
async fn skips_grpc_and_precompressed_media_formats() {
	let media_types = [
		"application/grpc",
		"application/grpc+proto",
		"audio/mpeg",
		"video/mp4",
		"font/woff",
		"font/woff2",
		"application/zip",
		"application/gzip",
		"application/x-gzip",
		"application/zstd",
		"application/pdf",
	];
	let payload = vec![0x42_u8; 1024];

	for media_type in media_types {
		let body = payload.clone();
		let router = Router::new()
			.route(
				"/asset",
				get(move || std::future::ready(response_with_type(media_type, body.clone()))),
			)
			.layer(compression_layer());

		let response = send_get(&router, "/asset", Some("br, gzip")).await;
		assert_eq!(
			header_str(&response, &header::CONTENT_ENCODING),
			None,
			"expected {media_type} to stay uncompressed"
		);
		assert_eq!(body_bytes(response).await, payload, "{media_type}");
	}
}

#[tokio::test]
async fn does_not_double_compress_preencoded_responses() {
	let plaintext = large_json_payload();
	let precompressed = encode_gzip(plaintext.as_bytes());
	let expected_wire = precompressed.clone();

	let router = Router::new()
		.route(
			"/preencoded",
			get(move || {
				let mut response = response_with_type("application/json", precompressed.clone());
				response
					.headers_mut()
					.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
				std::future::ready(response)
			}),
		)
		.layer(compression_layer());

	for accept in ["br", "gzip", "br, gzip"] {
		let response = send_get(&router, "/preencoded", Some(accept)).await;
		let encodings: Vec<&str> = response
			.headers()
			.get_all(header::CONTENT_ENCODING)
			.iter()
			.filter_map(|value| value.to_str().ok())
			.collect();
		assert_eq!(encodings, ["gzip"], "accept={accept}");

		let wire = body_bytes(response).await;
		assert_eq!(wire, expected_wire, "accept={accept}");
		assert_eq!(decode_gzip(&wire), plaintext.as_bytes(), "accept={accept}");
	}
}

#[tokio::test]
async fn dev_router_compresses_large_dynamic_static_asset_without_duplicating_vary() {
	let scratch = Scratch::new("dev_router");
	let payload = large_json_payload();
	std::fs::write(scratch.path.join("data.json"), &payload).expect("write data.json");

	let router = dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0));

	let response = send_get(&router, "/data.json", Some("br")).await;
	assert_eq!(response.status(), StatusCode::OK);
	assert_eq!(header_str(&response, &header::CONTENT_ENCODING), Some("br"));
	let vary_values: Vec<&str> = response
		.headers()
		.get_all(header::VARY)
		.iter()
		.filter_map(|value| value.to_str().ok())
		.collect();
	assert_eq!(vary_values, ["accept-encoding"]);

	let wire = body_bytes(response).await;
	assert!(wire.len() < payload.len());
	assert_eq!(decode_brotli(&wire), payload.as_bytes());

	let health = send_get(&router, "/_leptoskit/health", Some("br, gzip")).await;
	assert_eq!(health.status(), StatusCode::OK);
	assert_eq!(header_str(&health, &header::CONTENT_ENCODING), None);
	assert_eq!(body_bytes(health).await, b"ok");
}

#[tokio::test]
async fn compression_inside_signed_receipts_signs_compressed_wire_bytes() {
	let payload = large_json_payload();
	let body = payload.clone().into_bytes();
	let signing = SigningKey::from_bytes(&[7_u8; 32]);
	let verifying = signing.verifying_key();
	let signer = ReceiptSigner::new(signing, "release-compression-v1");
	let key_id = signer.key_id().to_owned();

	// Apply `compression_layer()` before `signed_receipts_middleware` so the
	// receipt commits directly to the compressed wire representation.
	let router = Router::new()
		.route(
			"/api/report",
			get(move || std::future::ready(response_with_type("application/json", body.clone()))),
		)
		.layer(compression_layer())
		.layer(middleware::from_fn_with_state(
			signer,
			signed_receipts_middleware,
		));

	let response = router
		.oneshot(
			Request::get("/api/report")
				.header(header::ACCEPT_ENCODING, "br")
				.header(HEADER_NONCE, "nonce-compress-1")
				.body(Body::empty())
				.expect("request"),
		)
		.await
		.expect("response");

	assert_eq!(response.status(), StatusCode::OK);
	assert_eq!(header_str(&response, &header::CONTENT_ENCODING), Some("br"));
	let status = response.status().as_u16();
	let headers = response.headers().clone();

	let wire = body_bytes(response).await;
	assert!(wire.len() < payload.len());
	assert_eq!(decode_brotli(&wire), payload.as_bytes());

	let view = ReceiptHeaders {
		status,
		content_digest: headers[HEADER_CONTENT_DIGEST].to_str().expect("digest"),
		release_id: headers[HEADER_RELEASE].to_str().expect("release"),
		request_digest: headers[HEADER_REQUEST_DIGEST]
			.to_str()
			.expect("request digest"),
		signature_input: headers[HEADER_SIGNATURE_INPUT].to_str().expect("sig input"),
		signature: headers[HEADER_SIGNATURE].to_str().expect("sig"),
	};
	let req_ctx = ReceiptRequestContext {
		method: "GET",
		target: "/api/report",
		body: &[],
		nonce: Some("nonce-compress-1"),
	};
	let now = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |duration| duration.as_secs());

	let report = ReceiptMachine::verify_all(&view, &wire, &req_ctx, &[(key_id, verifying)], now);
	assert!(report.verified, "report: {report:?}");
	assert_eq!(report.stage, ReceiptStage::RequestBound);
}

struct RawHttpResponse {
	status: u16,
	headers: Vec<(String, String)>,
	body: Vec<u8>,
}

impl RawHttpResponse {
	fn header(&self, name: &str) -> Option<&str> {
		self.headers
			.iter()
			.find(|(key, _)| key.eq_ignore_ascii_case(name))
			.map(|(_, value)| value.as_str())
	}

	fn headers(&self, name: &str) -> Vec<&str> {
		self.headers
			.iter()
			.filter(|(key, _)| key.eq_ignore_ascii_case(name))
			.map(|(_, value)| value.as_str())
			.collect()
	}
}

fn decode_chunked(mut input: &[u8]) -> Vec<u8> {
	let mut out = Vec::new();
	loop {
		let crlf = input
			.windows(2)
			.position(|pair| pair == b"\r\n")
			.expect("chunk size line");
		let size_line = std::str::from_utf8(&input[..crlf]).expect("ascii chunk size");
		let size_hex = size_line.split(';').next().unwrap_or(size_line).trim();
		let size = usize::from_str_radix(size_hex, 16).expect("hex chunk size");
		input = &input[crlf + 2..];
		if size == 0 {
			break;
		}
		out.extend_from_slice(&input[..size]);
		assert_eq!(&input[size..size + 2], b"\r\n");
		input = &input[size + 2..];
	}
	out
}

async fn http1_get(
	address: SocketAddr,
	path: &str,
	accept_encoding: Option<&str>,
) -> RawHttpResponse {
	let mut stream = TcpStream::connect(address).await.expect("connect");
	let accept = accept_encoding
		.map(|value| format!("accept-encoding: {value}\r\n"))
		.unwrap_or_default();
	let request = format!("GET {path} HTTP/1.1\r\nhost: test\r\n{accept}connection: close\r\n\r\n");
	stream.write_all(request.as_bytes()).await.expect("write");

	let mut raw = Vec::new();
	stream.read_to_end(&mut raw).await.expect("read");
	let split = raw
		.windows(4)
		.position(|window| window == b"\r\n\r\n")
		.expect("header terminator");
	let head = std::str::from_utf8(&raw[..split]).expect("utf-8 headers");
	let mut lines = head.split("\r\n");
	let status_line = lines.next().expect("status line");
	let status = status_line
		.split_whitespace()
		.nth(1)
		.and_then(|code| code.parse().ok())
		.expect("status code");
	let headers: Vec<(String, String)> = lines
		.filter_map(|line| {
			let (name, value) = line.split_once(':')?;
			Some((name.trim().to_ascii_lowercase(), value.trim().to_owned()))
		})
		.collect();

	let is_chunked = headers.iter().any(|(name, value)| {
		name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked")
	});
	let body_slice = &raw[split + 4..];
	let body = if is_chunked {
		decode_chunked(body_slice)
	} else {
		body_slice.to_vec()
	};

	RawHttpResponse {
		status,
		headers,
		body,
	}
}

#[tokio::test]
async fn serve_listener_with_compresses_dynamic_json_and_html_by_default() {
	let json_payload = large_json_payload();
	let html_payload = format!(
		"<!doctype html><html><body>{}</body></html>",
		"<section><h1>LeptosKit SSR</h1><p>Compressed by default.</p></section>".repeat(25)
	);
	assert!(html_payload.len() > 1024);

	let json_body = json_payload.clone().into_bytes();
	let html_body = html_payload.clone().into_bytes();
	// Plain router with no explicit `compression_layer()`.
	let router = Router::new()
		.route(
			"/api/items",
			get(move || {
				std::future::ready(response_with_type("application/json", json_body.clone()))
			}),
		)
		.route(
			"/page",
			get(move || {
				std::future::ready(response_with_type(
					"text/html; charset=utf-8",
					html_body.clone(),
				))
			}),
		)
		.route("/tiny", get(|| async { "ok" }));

	let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
	let address = listener.local_addr().expect("address");
	let (stop, stopped) = oneshot::channel::<()>();
	let shutdown = GracefulShutdown::new()
		.drain_delay(Duration::ZERO)
		.grace_period(Duration::from_secs(5))
		.signal(async move {
			let _ = stopped.await;
		});
	let server = tokio::spawn(serve_listener_with(listener, router, shutdown));

	let json_br = http1_get(address, "/api/items", Some("br")).await;
	assert_eq!(json_br.status, 200);
	assert_eq!(json_br.header("content-encoding"), Some("br"));
	assert_eq!(json_br.headers("vary"), ["accept-encoding"]);
	assert!(json_br.body.len() < json_payload.len());
	assert_eq!(decode_brotli(&json_br.body), json_payload.as_bytes());

	let json_gz = http1_get(address, "/api/items", Some("gzip")).await;
	assert_eq!(json_gz.status, 200);
	assert_eq!(json_gz.header("content-encoding"), Some("gzip"));
	assert!(json_gz.body.len() < json_payload.len());
	assert_eq!(decode_gzip(&json_gz.body), json_payload.as_bytes());

	let html_br = http1_get(address, "/page", Some("gzip, br")).await;
	assert_eq!(html_br.status, 200);
	assert_eq!(html_br.header("content-encoding"), Some("br"));
	assert_eq!(html_br.headers("vary"), ["accept-encoding"]);
	assert!(html_br.body.len() < html_payload.len());
	assert_eq!(decode_brotli(&html_br.body), html_payload.as_bytes());

	let html_gz = http1_get(address, "/page", Some("gzip")).await;
	assert_eq!(html_gz.status, 200);
	assert_eq!(html_gz.header("content-encoding"), Some("gzip"));
	assert_eq!(decode_gzip(&html_gz.body), html_payload.as_bytes());

	let plain = http1_get(address, "/api/items", None).await;
	assert_eq!(plain.status, 200);
	assert_eq!(plain.header("content-encoding"), None);
	assert_eq!(plain.body, json_payload.as_bytes());

	let tiny = http1_get(address, "/tiny", Some("br, gzip")).await;
	assert_eq!(tiny.status, 200);
	assert_eq!(tiny.header("content-encoding"), None);
	assert_eq!(tiny.body, b"ok");

	stop.send(()).expect("signal");
	server.await.expect("join").expect("clean stop");
}

#[tokio::test]
async fn serve_listener_with_is_idempotent_over_dev_router_and_preserves_signed_receipts() {
	let scratch = Scratch::new("serve_idempotent");
	let payload = large_json_payload();
	std::fs::write(scratch.path.join("data.json"), &payload).expect("write");

	let signing = SigningKey::from_bytes(&[9_u8; 32]);
	let verifying = signing.verifying_key();
	let signer = ReceiptSigner::new(signing, "release-serve-v1");
	let key_id = signer.key_id().to_owned();
	let signed_body = payload.clone().into_bytes();

	let signed_route = Router::new()
		.route(
			"/api/signed",
			get(move || {
				std::future::ready(response_with_type("application/json", signed_body.clone()))
			}),
		)
		.layer(middleware::from_fn_with_state(
			signer,
			signed_receipts_middleware,
		));

	let app = dev_router(&ServeOptions::new(&scratch.path, "127.0.0.1", 0)).merge(signed_route);

	let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
	let address = listener.local_addr().expect("address");
	let (stop, stopped) = oneshot::channel::<()>();
	let shutdown = GracefulShutdown::new()
		.drain_delay(Duration::ZERO)
		.grace_period(Duration::from_secs(5))
		.signal(async move {
			let _ = stopped.await;
		});
	let server = tokio::spawn(serve_listener_with(listener, app, shutdown));

	// `dev_router` already wraps `compression_layer()`; serving it through
	// `serve_listener_with` compresses once and emits a single `Vary` header.
	let asset = http1_get(address, "/data.json", Some("br")).await;
	assert_eq!(asset.status, 200);
	assert_eq!(asset.headers("content-encoding"), ["br"]);
	assert_eq!(asset.headers("vary"), ["accept-encoding"]);
	assert_eq!(decode_brotli(&asset.body), payload.as_bytes());

	// Signed responses carrying `Content-Digest` are not mutated by the outer
	// default compression layer, so their receipt stays verifiable.
	let receipt_resp = http1_get(address, "/api/signed", Some("br, gzip")).await;
	assert_eq!(receipt_resp.status, 200);
	assert_eq!(receipt_resp.header("content-encoding"), None);
	assert_eq!(receipt_resp.body, payload.as_bytes());
	let view = ReceiptHeaders {
		status: receipt_resp.status,
		content_digest: receipt_resp.header(HEADER_CONTENT_DIGEST).expect("digest"),
		release_id: receipt_resp.header(HEADER_RELEASE).expect("release"),
		request_digest: receipt_resp
			.header(HEADER_REQUEST_DIGEST)
			.expect("req digest"),
		signature_input: receipt_resp
			.header(HEADER_SIGNATURE_INPUT)
			.expect("sig input"),
		signature: receipt_resp.header(HEADER_SIGNATURE).expect("sig"),
	};
	let req_ctx = ReceiptRequestContext {
		method: "GET",
		target: "/api/signed",
		body: &[],
		nonce: None,
	};
	let now = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |duration| duration.as_secs());
	let report = ReceiptMachine::verify_all(
		&view,
		&receipt_resp.body,
		&req_ctx,
		&[(key_id, verifying)],
		now,
	);
	assert!(report.verified, "report: {report:?}");

	stop.send(()).expect("signal");
	server.await.expect("join").expect("clean stop");
}
