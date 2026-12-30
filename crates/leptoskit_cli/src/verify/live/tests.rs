use std::net::SocketAddr;

use axum::Router;
use axum::http::HeaderValue;
use axum::http::header;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::get;
use leptoskit_axum::ReceiptSigner;
use leptoskit_axum::VerificationAssets;
use leptoskit_axum::signed_receipts_middleware;
use leptoskit_axum::strict_csp_layer;
use leptoskit_axum::verification_router;
use leptoskit_codepush::ed25519_dalek::SigningKey;
use leptoskit_codepush::verify::FrontendAssetEntry;
use leptoskit_codepush::verify::FrontendAssetManifest;
use leptoskit_codepush::verify::MerkleLog;
use leptoskit_codepush::verify::ReceiptStage;
use leptoskit_codepush::verify::TrustLevel;
use leptoskit_codepush::verify::VerificationStage;
use leptoskit_config::CapabilitiesConfig;
use leptoskit_config::TrackingPolicy;
use sha2::Digest as _;
use sha2::Sha256;

use super::*;
use crate::verify::deployment::FrontendBinding;
use crate::verify::deployment::Policy;
use crate::verify::deployment::Release;

const TEST_REPO: &str = "https://github.com/acme/verifiable-app";
const TEST_POLICY_ORIGIN: &str = "https://app.example.com";
const TEST_LOG_ORIGIN: &str = "https://log.example.com";
const TEST_COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const TEST_HEX: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

struct TestSite {
	addr: SocketAddr,
	deploy_key_hex: String,
	log_key_hex: String,
	_server: tokio::task::JoinHandle<()>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SiteFault {
	#[default]
	None,
	TamperJs,
	MissingWasm,
	TamperCapabilities,
	WrongSigningKey,
	TamperReceiptBody,
}

struct SiteOptions {
	sequence: u64,
	fault: SiteFault,
}

impl Default for SiteOptions {
	fn default() -> Self {
		Self {
			sequence: 5,
			fault: SiteFault::None,
		}
	}
}

fn test_now() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.unwrap()
		.as_secs()
}

async fn spawn_site(opts: SiteOptions) -> TestSite {
	let now = test_now();
	let deploy_key = SigningKey::from_bytes(&[11u8; 32]);
	let wrong_key = SigningKey::from_bytes(&[99u8; 32]);
	let log_key = SigningKey::from_bytes(&[22u8; 32]);
	let deploy_key_hex = hex::encode(deploy_key.verifying_key().as_bytes());
	let log_key_hex = hex::encode(log_key.verifying_key().as_bytes());

	let js_bytes: &'static [u8] = b"export function hydrate() { return 42; }";
	let wasm_bytes: &'static [u8] = b"\0asm\x01\x00\x00\x00";
	let js_entry =
		FrontendAssetEntry::from_bytes(js_bytes, Some("application/javascript".to_owned()));
	let wasm_entry =
		FrontendAssetEntry::from_bytes(wasm_bytes, Some("application/wasm".to_owned()));
	let js_sri = js_entry.sri_sha384.clone();
	let wasm_sri = wasm_entry.sri_sha384.clone();

	let mut entries = std::collections::BTreeMap::new();
	entries.insert("/pkg/app.js".to_owned(), js_entry);
	entries.insert("/pkg/app_bg.wasm".to_owned(), wasm_entry);
	let manifest = FrontendAssetManifest::new(entries);

	let caps_cfg = CapabilitiesConfig {
		tracking: TrackingPolicy::None,
		egress: vec!["https://api.example.com".to_owned()],
		..CapabilitiesConfig::default()
	};
	let caps_manifest =
		leptoskit_axum::capability_manifest_from_config(&caps_cfg, TEST_REPO, TEST_COMMIT);
	let caps_sha256 = caps_manifest.canonical_sha256().unwrap();

	let policy = Policy {
		format_version: 3,
		kind: "leptoskit-deployment-policy".to_owned(),
		repository: TEST_REPO.to_owned(),
		deployment: "production".to_owned(),
		origins: vec![TEST_POLICY_ORIGIN.to_owned()],
		sequence: opts.sequence,
		issued_at: now.saturating_sub(60),
		expires_at: now.saturating_add(86_400),
		releases: vec![Release {
			commit: TEST_COMMIT.to_owned(),
			inventory_sha256: TEST_HEX.to_owned(),
			executable_sha256: TEST_HEX.to_owned(),
			backend: None,
			frontend: Some(FrontendBinding {
				assets_root_sha256: manifest.root_sha256(),
				manifest_sha256: manifest.canonical_sha256().unwrap(),
				asset_count: 2,
			}),
			api_spec_sha256: None,
			capabilities_sha256: Some(caps_sha256),
		}],
		transparency: None,
	};

	let policy_bytes = serde_json::to_vec(&policy).unwrap();
	let policy_sha256 = hex::encode(Sha256::digest(&policy_bytes));

	// Build a real Merkle transparency log containing the policy payload digest.
	let mut log = MerkleLog::new();
	let _ = log.append(b"genesis-entry");
	let leaf_index = log.append(policy_sha256.as_bytes());
	let checkpoint = log.checkpoint(TEST_LOG_ORIGIN, now, &log_key);
	let inclusion_proof = log.inclusion_proof(leaf_index, log.len()).unwrap();
	let transparency_artifact = TransparencyArtifact {
		checkpoint,
		inclusion_proof,
		consistency_proof: None,
	};

	let signer_for_policy = if opts.fault == SiteFault::WrongSigningKey {
		&wrong_key
	} else {
		&deploy_key
	};

	let envelope = deployment::sign(&policy_bytes, signer_for_policy).unwrap();
	let envelope_json = serde_json::to_string(&envelope).unwrap();

	let mut served_caps = caps_manifest;

	if opts.fault == SiteFault::TamperCapabilities {
		served_caps.tracking = "third_party".to_owned();
	}

	let assets = VerificationAssets::new()
		.with_deployment_policy_json(envelope_json)
		.with_assets_manifest(&manifest)
		.unwrap()
		.with_capabilities_manifest(&served_caps)
		.unwrap()
		.with_transparency_json(serde_json::to_string(&transparency_artifact).unwrap());

	let served_js: &'static [u8] = if opts.fault == SiteFault::TamperJs {
		b"export function hydrate() { fetch('https://evil.invalid'); }"
	} else {
		js_bytes
	};

	let html_page = format!(
		"<!doctype html><html><head>\
		 <link rel=\"modulepreload\" href=\"/pkg/app.js\" integrity=\"{js_sri}\" crossorigin=\"anonymous\">\
		 <link rel=\"preload\" href=\"/pkg/app_bg.wasm\" integrity=\"{wasm_sri}\" crossorigin=\"anonymous\">\
		 </head><body>ok</body></html>"
	);

	let receipt_signer = ReceiptSigner::new(deploy_key.clone(), "release-v3-live");
	let tamper_receipt = opts.fault == SiteFault::TamperReceiptBody;
	let api_router = Router::new()
		.route("/api/health", get(|| async { r#"{"status":"ok"}"# }))
		.layer(middleware::from_fn_with_state(
			receipt_signer,
			signed_receipts_middleware,
		))
		.layer(middleware::map_response(
			move |mut resp: axum::response::Response| async move {
				if tamper_receipt {
					*resp.body_mut() = axum::body::Body::from(r#"{"status":"tampered"}"#);
				}

				resp
			},
		));

	let mut app = Router::new()
		.route(
			"/",
			get(move || {
				let page = html_page.clone();
				async move {
					(
						[(header::CONTENT_TYPE, HeaderValue::from_static("text/html"))],
						page,
					)
				}
			}),
		)
		.route("/pkg/app.js", get(move || async move { served_js }))
		.merge(verification_router(assets))
		.merge(api_router)
		.layer(strict_csp_layer(&caps_cfg, Some("nonce42")).unwrap());

	if opts.fault != SiteFault::MissingWasm {
		app = app.route(
			"/pkg/app_bg.wasm",
			get(move || async move { wasm_bytes.into_response() }),
		);
	}

	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let server = tokio::spawn(async move {
		let _ = axum::serve(listener, app).await;
	});

	TestSite {
		addr,
		deploy_key_hex,
		log_key_hex,
		_server: server,
	}
}

fn live_args(site: &TestSite, state: Option<PathBuf>) -> LiveArgs {
	LiveArgs {
		origin: format!("http://{}", site.addr),
		keys: vec![site.deploy_key_hex.clone()],
		repository: Some(TEST_REPO.to_owned()),
		policy_origin: Some(TEST_POLICY_ORIGIN.to_owned()),
		transparency_key: Some(site.log_key_hex.clone()),
		receipt_path: Some("/api/health".to_owned()),
		receipt_keys: Vec::new(),
		state,
		allow_http: true,
		json: true,
	}
}

#[tokio::test]
async fn honest_live_origin_verifies_all_layers_and_receipt() {
	let site = spawn_site(SiteOptions::default()).await;
	let temp = tempfile::tempdir().unwrap();
	let state = temp.path().join("state.json");
	let args = live_args(&site, Some(state));

	let report = tokio::task::spawn_blocking(move || verify_live(&args, test_now()))
		.await
		.unwrap()
		.expect("honest site must verify");

	assert_eq!(
		report.verification.stage,
		VerificationStage::FrontendVerified
	);
	assert_eq!(
		report.verification.trust_level,
		TrustLevel::Level1SourceReproducible
	);
	assert_eq!(report.assets_checked, 2);
	assert!(report.html_security.csp_present);
	assert!(report.html_security.csp_forbids_unsafe_eval);
	assert_eq!(report.html_security.sri_attributes_found, 2);
	assert_eq!(report.capabilities.as_ref().unwrap().tracking, "none");
	let receipt = report.receipt.as_ref().unwrap();

	assert!(receipt.verified);
	assert_eq!(receipt.stage, ReceiptStage::RequestBound);
	assert_eq!(receipt.release_id.as_deref(), Some("release-v3-live"));
}

#[tokio::test]
async fn tampered_js_asset_fails_closed() {
	let site = spawn_site(SiteOptions {
		fault: SiteFault::TamperJs,
		..Default::default()
	})
	.await;
	let args = live_args(&site, None);

	let err = tokio::task::spawn_blocking(move || verify_live(&args, test_now()))
		.await
		.unwrap()
		.unwrap_err();
	assert!(
		err.to_string().contains("/pkg/app.js"),
		"unexpected error: {err}"
	);
}

#[tokio::test]
async fn missing_wasm_asset_fails_closed() {
	let site = spawn_site(SiteOptions {
		fault: SiteFault::MissingWasm,
		..Default::default()
	})
	.await;
	let args = live_args(&site, None);

	let err = tokio::task::spawn_blocking(move || verify_live(&args, test_now()))
		.await
		.unwrap()
		.unwrap_err();
	assert!(
		err.to_string().contains("/pkg/app_bg.wasm") && err.to_string().contains("404"),
		"unexpected error: {err}"
	);
}

#[tokio::test]
async fn tampered_capabilities_manifest_fails_closed() {
	let site = spawn_site(SiteOptions {
		fault: SiteFault::TamperCapabilities,
		..Default::default()
	})
	.await;
	let args = live_args(&site, None);

	let err = tokio::task::spawn_blocking(move || verify_live(&args, test_now()))
		.await
		.unwrap()
		.unwrap_err();
	assert!(
		err.to_string().contains("capabilities manifest SHA-256"),
		"unexpected error: {err}"
	);
}

#[tokio::test]
async fn forged_policy_signature_fails_closed() {
	let site = spawn_site(SiteOptions {
		fault: SiteFault::WrongSigningKey,
		..Default::default()
	})
	.await;
	let args = live_args(&site, None);

	let err = tokio::task::spawn_blocking(move || verify_live(&args, test_now()))
		.await
		.unwrap()
		.unwrap_err();
	assert!(
		err.to_string().contains("no signature on the policy"),
		"unexpected error: {err}"
	);
}

#[tokio::test]
async fn tampered_http_receipt_body_fails_closed() {
	let site = spawn_site(SiteOptions {
		fault: SiteFault::TamperReceiptBody,
		..Default::default()
	})
	.await;
	let args = live_args(&site, None);

	let err = tokio::task::spawn_blocking(move || verify_live(&args, test_now()))
		.await
		.unwrap()
		.unwrap_err();
	assert!(
		err.to_string()
			.contains("signed HTTP receipt verification failed"),
		"unexpected error: {err}"
	);
}

#[tokio::test]
async fn rollback_to_older_policy_sequence_is_refused() {
	let newer = spawn_site(SiteOptions {
		sequence: 10,
		..Default::default()
	})
	.await;
	let older = spawn_site(SiteOptions {
		sequence: 9,
		..Default::default()
	})
	.await;
	let temp = tempfile::tempdir().unwrap();
	let state = temp.path().join("state.json");

	let args_new = live_args(&newer, Some(state.clone()));
	tokio::task::spawn_blocking(move || verify_live(&args_new, test_now()))
		.await
		.unwrap()
		.expect("newer policy succeeds");

	let args_old = live_args(&older, Some(state));
	let err = tokio::task::spawn_blocking(move || verify_live(&args_old, test_now()))
		.await
		.unwrap()
		.unwrap_err();
	assert!(
		err.to_string().contains("refusing a rollback"),
		"unexpected error: {err}"
	);
}

#[tokio::test]
async fn concurrent_multi_asset_verification_handles_many_assets_and_fails_deterministically() {
	let mut entries = std::collections::BTreeMap::new();
	let mut app = Router::new();

	for i in 0..12_usize {
		let path = format!("/pkg/chunk-{i:02}.js");
		let body = format!("export const chunk = {i};").into_bytes();
		entries.insert(
			path.clone(),
			FrontendAssetEntry::from_bytes(&body, Some("application/javascript".to_owned())),
		);
		app = app.route(&path, get(move || std::future::ready(body.clone())));
	}

	let manifest = FrontendAssetManifest::new(entries);
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let server = tokio::spawn(async move {
		axum::serve(listener, app).await.unwrap();
	});

	let origin = format!("http://{addr}");
	let ok_manifest = manifest.clone();
	let ok_origin = origin.clone();
	tokio::task::spawn_blocking(move || {
		let agent = build_http_agent();
		let mut machine = VerificationMachine::new();
		verify_each_live_asset(&agent, &ok_origin, &ok_manifest, test_now(), &mut machine)
	})
	.await
	.unwrap()
	.expect("all 12 assets verify concurrently");

	// Corrupt two assets' expected digests; the lexicographically earlier one
	// must deterministically win even under concurrent fetching.
	let mut tampered = manifest;
	tampered.entries.get_mut("/pkg/chunk-03.js").unwrap().sha256 = "0".repeat(64);
	tampered.entries.get_mut("/pkg/chunk-09.js").unwrap().sha256 = "f".repeat(64);

	let err = tokio::task::spawn_blocking(move || {
		let agent = build_http_agent();
		let mut machine = VerificationMachine::new();
		verify_each_live_asset(&agent, &origin, &tampered, test_now(), &mut machine)
	})
	.await
	.unwrap()
	.unwrap_err();
	assert!(
		err.to_string().contains("/pkg/chunk-03.js"),
		"expected deterministic lexicographically first failure (/pkg/chunk-03.js), got: {err}"
	);

	server.abort();
}
