//! Deterministic verification pipeline benchmark runner consumed by
//! `benchmarks/scripts/verify_bench.ts` in CI.
//!
//! Measures end-to-end latency, throughput, wire/header bandwidth bytes, and
//! security/parity correctness gates across `leptoskit_lint`,
//! `leptoskit_codepush`, and `leptoskit_axum`.
//!
//! Run with:
//! `cargo run --quiet --release -p leptoskit_axum --example verify_bench`

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::time::Instant;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::middleware;
use axum::routing::get;
use axum::routing::post;
use http_body_util::BodyExt as _;
use leptoskit_axum::ReceiptSigner;
use leptoskit_axum::VerificationAssets;
use leptoskit_axum::signed_receipts_middleware;
use leptoskit_axum::verification_router;
use leptoskit_codepush::ed25519_dalek::SigningKey;
use leptoskit_codepush::ed25519_dalek::VerifyingKey;
use leptoskit_codepush::verify::CapabilityManifest;
use leptoskit_codepush::verify::DeclaredEvent;
use leptoskit_codepush::verify::FrontendAssetEntry;
use leptoskit_codepush::verify::FrontendAssetManifest;
use leptoskit_codepush::verify::MerkleLog;
use leptoskit_codepush::verify::ReceiptHeaders;
use leptoskit_codepush::verify::ReceiptMachine;
use leptoskit_codepush::verify::ReceiptRequestContext;
use leptoskit_codepush::verify::ReceiptSignInput;
use leptoskit_codepush::verify::SignedCheckpoint;
use leptoskit_codepush::verify::WELL_KNOWN_ASSETS;
use leptoskit_codepush::verify::WELL_KNOWN_CAPABILITIES;
use leptoskit_codepush::verify::WELL_KNOWN_DEPLOYMENT;
use leptoskit_codepush::verify::WELL_KNOWN_TRANSPARENCY;
use leptoskit_codepush::verify::manifest::CAPABILITY_MANIFEST_KIND;
use leptoskit_codepush::verify::manifest::CAPABILITY_MANIFEST_VERSION;
use leptoskit_codepush::verify::receipts::HEADER_CONTENT_DIGEST;
use leptoskit_codepush::verify::receipts::HEADER_NONCE;
use leptoskit_codepush::verify::receipts::HEADER_RELEASE;
use leptoskit_codepush::verify::receipts::HEADER_REQUEST_DIGEST;
use leptoskit_codepush::verify::receipts::HEADER_SIGNATURE;
use leptoskit_codepush::verify::receipts::HEADER_SIGNATURE_INPUT;
use leptoskit_codepush::verify::sign_http_receipt;
use leptoskit_codepush::verify::verify_consistency;
use leptoskit_codepush::verify::verify_inclusion;
use leptoskit_lint::audit_project;
use leptoskit_lint::audit_project_with_signals;
use serde::Serialize;
use tower::ServiceExt as _;

const MERKLE_APPEND_ENTRIES: u32 = 4096;
const MERKLE_OLD_SIZE: u32 = 1024;
const MERKLE_LEAF_INDEX: u64 = 2047;
const CRYPTO_ITERS: usize = 500;
const MANIFEST_ENTRIES: u32 = 120;
const MANIFEST_ITERS: usize = 200;

const AXUM_WELL_KNOWN_ITERS: usize = 500;
const AXUM_RECEIPT_ITERS: usize = 200;
const RECEIPT_HEADER_BATCH: usize = 100;
const HTTP_HEADER_FRAMING_BYTES: usize = 20;
const HTTP_OK_STATUS: u16 = 200;

const FIXED_TIMESTAMP: u64 = 1_750_000_000;
const FIXED_EXPIRES: u64 = 1_750_000_300;
const RECEIPT_VERIFY_OFFSET_SECS: u64 = 50;
const COMMIT_HEX_LEN: usize = 40;
const SHA256_HEX_LEN: usize = 64;
const SAMPLE_EVENT_SCHEMA_ID: u64 = 42;
const SIGNING_KEY_SEED_BYTE: u8 = 7;
const SIGNING_KEY_LEN: usize = 32;
const MS_PER_SEC: f64 = 1000.0;

#[derive(Serialize)]
struct MetricEntry {
	unit: &'static str,
	class: &'static str,
	label: &'static str,
	value: f64,
}

#[derive(Serialize)]
struct BenchOutput {
	metrics: BTreeMap<&'static str, MetricEntry>,
}

type MetricsMap = BTreeMap<&'static str, MetricEntry>;

fn push_metric(
	metrics: &mut MetricsMap,
	id: &'static str,
	unit: &'static str,
	class: &'static str,
	label: &'static str,
	value: f64,
) {
	metrics.insert(
		id,
		MetricEntry {
			unit,
			class,
			label,
			value,
		},
	);
}

fn elapsed_ms(start: Instant) -> f64 {
	start.elapsed().as_secs_f64() * MS_PER_SEC
}

fn parse_audit_root() -> PathBuf {
	let mut args = std::env::args().skip(1);

	while let Some(arg) = args.next() {
		if arg == "--audit-root"
			&& let Some(path) = args.next()
		{
			return PathBuf::from(path);
		}
	}

	PathBuf::from(".")
}

fn measure_audit(root: &Path, metrics: &mut MetricsMap) {
	// Warm OS page cache and regex OnceLocks once before timing.
	let warm = audit_project(root).expect("warmup audit_project");

	let t_audit = Instant::now();
	let report = audit_project(root).expect("audit_project");
	let audit_ms = elapsed_ms(t_audit);

	let t_signals = Instant::now();
	let with_signals = audit_project_with_signals(root).expect("audit_project_with_signals");
	let signals_ms = elapsed_ms(t_signals);

	let files_per_sec = if audit_ms > 0.0 {
		(report.rust_files_scanned as f64) / (audit_ms / MS_PER_SEC)
	} else {
		0.0
	};

	let parity_ok = report.rust_files_scanned > 0
		&& report.rust_files_scanned == warm.rust_files_scanned
		&& report.rust_files_scanned == with_signals.report.rust_files_scanned
		&& report.unsafe_occurrences == with_signals.report.unsafe_occurrences
		&& report.build_scripts == with_signals.report.build_scripts
		&& report.issues == with_signals.report.issues;

	push_metric(
		metrics,
		"verify.audit_workspace.ms",
		"ms",
		"duration",
		"audit_project (full workspace)",
		audit_ms,
	);
	push_metric(
		metrics,
		"verify.audit_with_signals.ms",
		"ms",
		"duration",
		"audit_project_with_signals (full workspace)",
		signals_ms,
	);
	push_metric(
		metrics,
		"verify.audit_throughput.files_per_sec",
		"per-sec",
		"throughput",
		"static audit throughput",
		files_per_sec,
	);
	push_metric(
		metrics,
		"verify.audit_parity.gate",
		"count",
		"gate",
		"audit parity gate failures",
		f64::from(u8::from(!parity_ok)),
	);
}

fn build_sample_manifests() -> (FrontendAssetManifest, CapabilityManifest) {
	let mut entries = BTreeMap::new();

	for idx in 0..MANIFEST_ENTRIES {
		entries.insert(
			format!("/pkg/chunk_{idx:03}.js"),
			FrontendAssetEntry::from_bytes(
				format!("export const chunk_{idx} = {idx};").as_bytes(),
				Some("text/javascript; charset=utf-8".to_owned()),
			),
		);
	}

	let frontend = FrontendAssetManifest::new(entries);
	let capabilities = CapabilityManifest {
		format_version: CAPABILITY_MANIFEST_VERSION,
		kind: CAPABILITY_MANIFEST_KIND.to_owned(),
		repository: "https://github.com/leptoskit/example".to_owned(),
		commit: "a".repeat(COMMIT_HEX_LEN),
		tracking: "first_party_consent".to_owned(),
		egress_origins: vec!["https://api.example.com".to_owned()],
		cookies: vec!["session".to_owned()],
		local_storage: vec!["theme".to_owned()],
		secrets: BTreeMap::from([("DATABASE_URL".to_owned(), "primary database".to_owned())]),
		analytics_events: vec![DeclaredEvent {
			name: "signup".to_owned(),
			schema_id: SAMPLE_EVENT_SCHEMA_ID,
			fields: vec![("plan".to_owned(), "String".to_owned())],
		}],
		rpc_spec_sha256: Some("b".repeat(SHA256_HEX_LEN)),
		strict_csp: true,
		sri_enabled: true,
		receipts_enabled: true,
	};

	(frontend, capabilities)
}

fn measure_merkle_and_checkpoint(key: &SigningKey, metrics: &mut MetricsMap) -> (u64, String) {
	let verifying_key = key.verifying_key();
	let mut failures = 0u64;

	let t_append = Instant::now();
	let mut log = MerkleLog::new();

	for idx in 0..MERKLE_APPEND_ENTRIES {
		log.append(format!("entry-{idx}").as_bytes());
	}

	let root = std::hint::black_box(log.root_hash());
	let append_ms = elapsed_ms(t_append);

	let inc_proof = log
		.inclusion_proof(MERKLE_LEAF_INDEX, u64::from(MERKLE_APPEND_ENTRIES))
		.expect("inclusion proof");
	let cons_proof = log
		.consistency_proof(u64::from(MERKLE_OLD_SIZE), u64::from(MERKLE_APPEND_ENTRIES))
		.expect("consistency proof");

	let mut old_log = MerkleLog::new();

	for idx in 0..MERKLE_OLD_SIZE {
		old_log.append(format!("entry-{idx}").as_bytes());
	}

	let old_root = old_log.root_hash();
	let checkpoint = SignedCheckpoint::sign(
		"https://app.example",
		u64::from(MERKLE_APPEND_ENTRIES),
		root,
		FIXED_TIMESTAMP,
		key,
	);
	let transparency_json = serde_json::to_string(&checkpoint).expect("serialize checkpoint");

	let t_inc = Instant::now();
	failures += (0..CRYPTO_ITERS)
		.filter(|_| verify_inclusion(b"entry-2047", &inc_proof, &root).is_err())
		.count() as u64;
	let inc_ms = elapsed_ms(t_inc);

	let t_cons = Instant::now();
	failures += (0..CRYPTO_ITERS)
		.filter(|_| verify_consistency(&old_root, &root, &cons_proof).is_err())
		.count() as u64;
	let cons_ms = elapsed_ms(t_cons);

	let t_cp = Instant::now();
	failures += (0..CRYPTO_ITERS)
		.filter(|_| {
			checkpoint
				.verify("https://app.example", &verifying_key)
				.is_err()
		})
		.count() as u64;
	let cp_ms = elapsed_ms(t_cp);

	push_metric(
		metrics,
		"verify.merkle_append_4096.ms",
		"ms",
		"latency",
		"MerkleLog append (4,096 leaves + root)",
		append_ms,
	);
	push_metric(
		metrics,
		"verify.merkle_inclusion_500.ms",
		"ms",
		"latency",
		"Merkle inclusion proof verify (500x)",
		inc_ms,
	);
	push_metric(
		metrics,
		"verify.merkle_consistency_500.ms",
		"ms",
		"latency",
		"Merkle consistency proof verify (500x)",
		cons_ms,
	);
	push_metric(
		metrics,
		"verify.checkpoint_verify_500.ms",
		"ms",
		"latency",
		"SignedCheckpoint Ed25519 verify (500x)",
		cp_ms,
	);

	(failures, transparency_json)
}

fn measure_manifest_canonical(
	frontend: &FrontendAssetManifest,
	capabilities: &CapabilityManifest,
	metrics: &mut MetricsMap,
) {
	let t_manifest = Instant::now();

	for _ in 0..MANIFEST_ITERS {
		std::hint::black_box(frontend.canonical_sha256().expect("frontend sha256"));
		std::hint::black_box(capabilities.canonical_sha256().expect("cap sha256"));
	}

	push_metric(
		metrics,
		"verify.manifest_canonical_200.ms",
		"ms",
		"latency",
		"manifest canonical SHA-256 (200x pair)",
		elapsed_ms(t_manifest),
	);
}

fn measure_receipts(key: &SigningKey, metrics: &mut MetricsMap) -> u64 {
	let verifying_key = key.verifying_key();
	let key_id = hex_encode(verifying_key.as_bytes());
	let trusted = vec![(key_id.clone(), verifying_key)];

	let req = ReceiptRequestContext {
		method: "POST",
		target: "/api/v1/transfer",
		body: br#"{"amount":42,"to":"alice"}"#,
		nonce: Some("nonce-1234567890abcdef"),
	};
	let body = br#"{"ok":true,"tx":"0xdeadbeef","balance":958}"#;
	let sign_input = ReceiptSignInput {
		key_id: &key_id,
		release_id: "rel-2026-12-30-01",
		request: req.clone(),
		status: HTTP_OK_STATUS,
		response_body: body,
		created: FIXED_TIMESTAMP,
		expires: FIXED_EXPIRES,
	};

	let t_sign = Instant::now();
	let mut last_signed = sign_http_receipt(key, &sign_input).expect("sign receipt");

	for _ in 1..CRYPTO_ITERS {
		last_signed = std::hint::black_box(sign_http_receipt(key, &sign_input).expect("sign"));
	}

	let sign_ms = elapsed_ms(t_sign);
	let receipt_header_bytes = HEADER_CONTENT_DIGEST.len()
		+ last_signed.content_digest.len()
		+ HEADER_RELEASE.len()
		+ last_signed.release_id.len()
		+ HEADER_REQUEST_DIGEST.len()
		+ last_signed.request_digest.len()
		+ HEADER_SIGNATURE_INPUT.len()
		+ last_signed.signature_input.len()
		+ HEADER_SIGNATURE.len()
		+ last_signed.signature.len()
		+ HTTP_HEADER_FRAMING_BYTES;

	let headers = ReceiptHeaders {
		status: HTTP_OK_STATUS,
		content_digest: &last_signed.content_digest,
		release_id: &last_signed.release_id,
		request_digest: &last_signed.request_digest,
		signature_input: &last_signed.signature_input,
		signature: &last_signed.signature,
	};
	let verify_now = FIXED_TIMESTAMP + RECEIPT_VERIFY_OFFSET_SECS;

	let t_verify = Instant::now();
	let mut failures = (0..CRYPTO_ITERS)
		.filter(|_| {
			let rep = ReceiptMachine::verify_all(&headers, body, &req, &trusted, verify_now);
			let failed = !rep.verified;
			std::hint::black_box(rep);
			failed
		})
		.count() as u64;
	let verify_ms = elapsed_ms(t_verify);

	// Tampered body must fail closed.
	let tampered =
		ReceiptMachine::verify_all(&headers, b"{\"ok\":false}", &req, &trusted, verify_now);
	failures += u64::from(tampered.verified);

	push_metric(
		metrics,
		"verify.receipt_sign_500.ms",
		"ms",
		"latency",
		"HTTP receipt sign RFC 9421 (500x)",
		sign_ms,
	);
	push_metric(
		metrics,
		"verify.receipt_verify_500.ms",
		"ms",
		"latency",
		"HTTP receipt verify state machine (500x)",
		verify_ms,
	);
	push_metric(
		metrics,
		"verify.receipt_headers_100req.bytes",
		"bytes",
		"bytes",
		"signed HTTP receipt headers (100 responses)",
		(receipt_header_bytes * RECEIPT_HEADER_BATCH) as f64,
	);

	failures
}

async fn measure_well_known_routes(
	frontend: &FrontendAssetManifest,
	capabilities: &CapabilityManifest,
	transparency_json: String,
	metrics: &mut MetricsMap,
) -> u64 {
	let deployment_json = r#"{"payloadType":"application/vnd.leptoskit.deployment-policy+json","payload":"e30=","signatures":[]}"#;
	let assets = VerificationAssets::new()
		.with_deployment_policy_json(deployment_json)
		.with_assets_manifest(frontend)
		.expect("assets json")
		.with_capabilities_manifest(capabilities)
		.expect("capabilities json")
		.with_transparency_json(transparency_json);

	let bundle_bytes = assets
		.deployment_policy_json
		.as_ref()
		.map_or(0, String::len)
		+ assets.assets_manifest_json.as_ref().map_or(0, String::len)
		+ assets.capabilities_json.as_ref().map_or(0, String::len)
		+ assets.transparency_json.as_ref().map_or(0, String::len);

	let well_known_app = verification_router(assets);
	let mut failures = 0u64;

	let t_wk = Instant::now();

	for _ in 0..AXUM_WELL_KNOWN_ITERS {
		for path in [WELL_KNOWN_DEPLOYMENT, WELL_KNOWN_CAPABILITIES] {
			failures += fetch_well_known_ok(&well_known_app, path).await;
		}
	}

	let wk_ms = elapsed_ms(t_wk);

	for path in [WELL_KNOWN_ASSETS, WELL_KNOWN_TRANSPARENCY] {
		failures += fetch_well_known_ok(&well_known_app, path).await;
	}

	push_metric(
		metrics,
		"verify.well_known_bundle.bytes",
		"bytes",
		"bytes",
		"/.well-known/leptoskit/ bundle payload",
		bundle_bytes as f64,
	);
	push_metric(
		metrics,
		"verify.axum_well_known_500.ms",
		"ms",
		"latency",
		"Axum well-known routes (500x pair)",
		wk_ms,
	);

	failures
}

async fn fetch_well_known_ok(app: &Router, path: &str) -> u64 {
	let resp = app
		.clone()
		.oneshot(
			Request::builder()
				.uri(path)
				.body(Body::empty())
				.expect("request"),
		)
		.await
		.expect("well-known response");
	let failed = u64::from(resp.status() != StatusCode::OK);
	let _ = std::hint::black_box(resp.into_body().collect().await.expect("body"));
	failed
}

async fn measure_axum_receipt_middleware(key: &SigningKey, metrics: &mut MetricsMap) -> u64 {
	let verifying_key = key.verifying_key();
	let signer = ReceiptSigner::new(key.clone(), "rel-bench-01");
	let trusted = vec![(signer.key_id().to_owned(), verifying_key)];
	let receipt_app = Router::new()
		.route("/api/ping", get(|| async { r#"{"ok":true}"# }))
		.route("/api/tx", post(|| async { r#"{"status":"committed"}"# }))
		.layer(middleware::from_fn_with_state(
			signer,
			signed_receipts_middleware,
		));

	let mut failures = 0u64;
	let t_mw = Instant::now();

	for idx in 0..AXUM_RECEIPT_ITERS {
		let resp = receipt_app
			.clone()
			.oneshot(
				Request::builder()
					.method("POST")
					.uri("/api/tx")
					.header(HEADER_NONCE, "bench-nonce-42")
					.body(Body::from(r#"{"id":1}"#))
					.expect("receipt request"),
			)
			.await
			.expect("receipt response");

		failures += u64::from(resp.status() != StatusCode::OK);

		if idx == 0 {
			failures += verify_axum_receipt_response(resp, &trusted).await;
		} else {
			let _ = std::hint::black_box(resp.into_body().collect().await.expect("body"));
		}
	}

	let mw_ms = elapsed_ms(t_mw);

	push_metric(
		metrics,
		"verify.axum_receipt_middleware_200.ms",
		"ms",
		"latency",
		"Axum signed_receipts_middleware (200x)",
		mw_ms,
	);

	failures
}

async fn verify_axum_receipt_response(
	resp: axum::response::Response,
	trusted: &[(String, VerifyingKey)],
) -> u64 {
	let status = resp.status().as_u16();
	let headers = resp.headers().clone();
	let body_bytes = resp
		.into_body()
		.collect()
		.await
		.expect("collect receipt body")
		.to_bytes();
	let header_str = |name: &str| {
		headers
			.get(name)
			.and_then(|val| val.to_str().ok())
			.unwrap_or_default()
	};
	let receipt_headers = ReceiptHeaders {
		status,
		content_digest: header_str(HEADER_CONTENT_DIGEST),
		release_id: header_str(HEADER_RELEASE),
		request_digest: header_str(HEADER_REQUEST_DIGEST),
		signature_input: header_str(HEADER_SIGNATURE_INPUT),
		signature: header_str(HEADER_SIGNATURE),
	};
	let req_ctx = ReceiptRequestContext {
		method: "POST",
		target: "/api/tx",
		body: br#"{"id":1}"#,
		nonce: Some("bench-nonce-42"),
	};
	let now = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(FIXED_TIMESTAMP, |dur| dur.as_secs());
	let report = ReceiptMachine::verify_all(&receipt_headers, &body_bytes, &req_ctx, trusted, now);

	u64::from(!report.verified)
}

fn hex_encode(bytes: &[u8]) -> String {
	const HEX: &[u8; 16] = b"0123456789abcdef";
	const NIBBLE_SHIFT: u8 = 4;
	const LOW_NIBBLE_MASK: u8 = 0x0f;
	let mut out = String::with_capacity(bytes.len() * 2);

	for &byte in bytes {
		out.push(HEX[usize::from(byte >> NIBBLE_SHIFT)] as char);
		out.push(HEX[usize::from(byte & LOW_NIBBLE_MASK)] as char);
	}

	out
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
	let root = parse_audit_root();
	let mut metrics = BTreeMap::new();

	measure_audit(&root, &mut metrics);

	let key = SigningKey::from_bytes(&[SIGNING_KEY_SEED_BYTE; SIGNING_KEY_LEN]);
	let (frontend, capabilities) = build_sample_manifests();
	let (merkle_failures, transparency_json) = measure_merkle_and_checkpoint(&key, &mut metrics);
	measure_manifest_canonical(&frontend, &capabilities, &mut metrics);
	let receipt_failures = measure_receipts(&key, &mut metrics);
	let wk_failures =
		measure_well_known_routes(&frontend, &capabilities, transparency_json, &mut metrics).await;
	let mw_failures = measure_axum_receipt_middleware(&key, &mut metrics).await;

	push_metric(
		&mut metrics,
		"verify.crypto_and_http.gate",
		"count",
		"gate",
		"crypto and HTTP receipt gate failures",
		(merkle_failures + receipt_failures + wk_failures + mw_failures) as f64,
	);

	let output = BenchOutput { metrics };
	println!(
		"{}",
		serde_json::to_string_pretty(&output).expect("serialize benchmark JSON")
	);
}
