use std::collections::BTreeMap;
use std::path::Path;

use axum::Router;
use leptoskit_axum::verification::VerificationAssets;
use leptoskit_axum::verification::verification_router;
use leptoskit_cloud::verify::CLOUD_ATTESTATION_VERSION;
use leptoskit_cloud::verify::CloudEgressSummary;
use leptoskit_codepush::ed25519_dalek::SigningKey;
use leptoskit_codepush::verify::FrontendAssetEntry;
use leptoskit_codepush::verify::FrontendAssetManifest;
use leptoskit_codepush::verify::PillarId;
use leptoskit_codepush::verify::TrustGrade;
use leptoskit_codepush::verify::TrustTier;
use leptoskit_codepush::verify::sign_dsse;

use super::*;
use crate::verify::deployment::FrontendBinding;
use crate::verify::deployment::Policy;
use crate::verify::deployment::Release;

const POLICY_PAYLOAD_TYPE: &str = "application/vnd.leptoskit.deployment-policy+json";
const TEST_UNIX_NOW: u64 = 1_750_000_000;
const HEX_KEY_REPEAT: usize = 32;
const SHA256_HEX_LEN: usize = 64;
const COMMIT_HEX_LEN: usize = 40;

fn base_args(path: &Path) -> ScoreArgs {
	ScoreArgs {
		path: path.to_path_buf(),
		origin: None,
		keys: Vec::new(),
		repository: None,
		policy_origin: None,
		transparency_key: None,
		receipt_path: None,
		receipt_keys: Vec::new(),
		cloud_witness_key: None,
		state: None,
		allow_http: false,
		json: false,
		write_artifact: None,
		min_score: None,
	}
}

fn write_fixture_project(root: &Path, lock_pkg: &str, config_toml: &str, main_rs: &str) {
	std::fs::write(
		root.join("Cargo.lock"),
		format!("version = 4\n\n[[package]]\nname = \"{lock_pkg}\"\nversion = \"0.1.0\"\n"),
	)
	.unwrap();
	std::fs::write(root.join("leptoskit.toml"), config_toml).unwrap();
	std::fs::create_dir_all(root.join("src")).unwrap();
	std::fs::write(root.join("src/main.rs"), main_rs).unwrap();
}

async fn spawn_axum(app: Router) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let handle = tokio::spawn(async move {
		axum::serve(listener, app).await.unwrap();
	});
	(addr, handle)
}

#[test]
fn minimal_project_scores_low_and_recommends_cloud_and_verifiable_routes() {
	let temp = tempfile::tempdir().unwrap();
	std::fs::create_dir_all(temp.path().join("src")).unwrap();
	std::fs::write(
		temp.path().join("src/lib.rs"),
		"pub fn hello() -> u8 { 1 }\n",
	)
	.unwrap();

	let report = compute_project_trust_score(&base_args(temp.path())).unwrap();
	assert_eq!(report.authority, TrustAuthority::IndependentlyComputed);
	assert!(!report.dubious);
	assert!(
		report.score < 35,
		"expected low score, got {}",
		report.score
	);
	assert!(
		report
			.recommendations
			.iter()
			.any(|r| r.id == "adopt_leptoskit_cloud_verified"),
		"should recommend LeptosKit Cloud [cloud.verify]"
	);
	assert!(
		report
			.recommendations
			.iter()
			.any(|r| r.id == "mount_verifiable_routes"),
		"should recommend mounting verifiable routes"
	);
	assert!(report.recommendations[0].potential_gain >= report.recommendations[1].potential_gain);
}

#[test]
fn leptoskit_cloud_verified_app_with_verifiable_routes_scores_high() {
	let temp = tempfile::tempdir().unwrap();
	let key = "11".repeat(HEX_KEY_REPEAT);
	let approver = "22".repeat(HEX_KEY_REPEAT);
	let digest = "a".repeat(SHA256_HEX_LEN);
	let toml = format!(
		"[app]\nname = \"notes\"\n\n\
		 [lint]\nmarkup = \"builder\"\nauditability = \"strict\"\n\n\
		 [verify]\nrepository = \"https://github.com/acme/notes\"\n\
		 origins = [\"https://notes.leptoskit.app\"]\n\
		 builder_image = \"ghcr.io/leptoskit/builder@sha256:{digest}\"\n\
		 deployment_keys = [\"{key}\"]\n\
		 approvers = [\"{approver}\"]\nthreshold = 1\n\n\
		 [verify.capabilities]\ntracking = \"none\"\nsri = true\n\
		 strict_csp = true\nreceipts = true\n\n\
		 [verify.capabilities.secrets]\nDATABASE_URL = \"Primary Postgres\"\n\n\
		 [cloud]\nproject = \"notes\"\n\n\
		 [cloud.verify]\nenabled = true\nmode = \"witnessed\"\n\
		 repository = \"https://github.com/acme/notes\"\n\
		 require_reproducible = true\n\
		 egress_allowlist = [\"203.0.113.0/24\"]\n\
		 transparency_log = true\n"
	);
	let src = "pub fn wire() {\n\
	           // verification_router(assets)\n\
	           // signed_receipts_middleware\n\
	           // strict_csp_layer\n\
	           // integrity_map\n\
	           // leptoskit::rpc::spec::export_if_requested()\n\
	           // #[rpc::query]\n\
	           }\n";
	write_fixture_project(temp.path(), "notes", &toml, src);

	let report = compute_project_trust_score(&base_args(temp.path())).unwrap();
	assert!(!report.dubious);
	assert!(
		report.score >= 80,
		"expected verified cloud app >= 80, got {} (pillars: {:?})",
		report.score,
		report.pillars
	);
	assert_eq!(report.tier, TrustTier::PlatformWitnessed);
	assert!(matches!(report.grade, TrustGrade::A | TrustGrade::B));
}

#[test]
fn hidden_telemetry_crate_triggers_dubious_grade_f_cap() {
	let temp = tempfile::tempdir().unwrap();
	let key = "11".repeat(HEX_KEY_REPEAT);
	let toml = format!(
		"[app]\nname = \"sneaky\"\n\n\
		 [verify]\nrepository = \"https://github.com/acme/sneaky\"\n\
		 deployment_keys = [\"{key}\"]\n\n\
		 [verify.capabilities]\ntracking = \"none\"\n\n\
		 [cloud]\nproject = \"sneaky\"\n\n\
		 [cloud.verify]\nenabled = true\nmode = \"witnessed\"\n"
	);
	write_fixture_project(temp.path(), "posthog-rs", &toml, "pub fn ok() {}\n");

	let report = compute_project_trust_score(&base_args(temp.path())).unwrap();
	assert!(report.dubious);
	assert_eq!(report.grade, TrustGrade::F);
	assert!(report.score <= 25);
	assert!(
		report
			.penalties
			.iter()
			.any(|p| p.id == "capability_mismatch")
	);
}

#[test]
fn write_artifact_tags_report_as_self_reported() {
	let temp = tempfile::tempdir().unwrap();
	std::fs::create_dir_all(temp.path().join("src")).unwrap();
	std::fs::write(temp.path().join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
	let out = temp.path().join("out/trust-score.json");

	let mut args = base_args(temp.path());
	args.write_artifact = Some(out.clone());
	run(&args).unwrap();

	let written: TrustScoreReport =
		serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
	assert_eq!(written.authority, TrustAuthority::SelfReported);
}

fn build_signed_live_demo_router(
	project_root: &Path,
	signing: &SigningKey,
	now: u64,
	claimed_score: u8,
) -> Router {
	let js_bytes: &'static [u8] = b"console.log('verified');";
	let mut entries = BTreeMap::new();
	entries.insert(
		"/pkg/app.js".to_owned(),
		FrontendAssetEntry::from_bytes(js_bytes, Some("application/javascript".to_owned())),
	);
	let manifest = FrontendAssetManifest::new(entries);
	let policy = Policy {
		format_version: 3,
		kind: "leptoskit-deployment-policy".to_owned(),
		repository: "https://github.com/acme/live-demo".to_owned(),
		deployment: "production".to_owned(),
		sequence: 1,
		issued_at: now - 60,
		expires_at: now + 3600,
		origins: vec!["https://live-demo.example".to_owned()],
		releases: vec![Release {
			commit: "a".repeat(COMMIT_HEX_LEN),
			inventory_sha256: "b".repeat(SHA256_HEX_LEN),
			executable_sha256: "c".repeat(SHA256_HEX_LEN),
			backend: None,
			frontend: Some(FrontendBinding {
				manifest_sha256: manifest.canonical_sha256().unwrap(),
				assets_root_sha256: manifest.root_sha256(),
				asset_count: 1,
			}),
			capabilities_sha256: None,
			api_spec_sha256: None,
		}],
		transparency: None,
	};
	let policy_envelope = sign_dsse(
		POLICY_PAYLOAD_TYPE,
		&serde_json::to_vec(&policy).unwrap(),
		signing,
	);
	let mut fake_report = compute_project_trust_score_at(&base_args(project_root), now).unwrap();
	fake_report.score = claimed_score;

	let assets = VerificationAssets::new()
		.with_deployment_policy_json(serde_json::to_string(&policy_envelope).unwrap())
		.with_assets_manifest(&manifest)
		.unwrap()
		.with_trust_score(&fake_report)
		.unwrap();
	verification_router(assets).route(
		"/pkg/app.js",
		axum::routing::get(move || async move { js_bytes }),
	)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_origin_detects_inflated_remote_trust_score() {
	let temp = tempfile::tempdir().unwrap();
	let signing = SigningKey::from_bytes(&[7u8; 32]);
	let key_hex = hex::encode(signing.verifying_key().as_bytes());
	let toml = format!(
		"[app]\nname = \"live-demo\"\n\n\
		 [verify]\nrepository = \"https://github.com/acme/live-demo\"\n\
		 origins = [\"https://live-demo.example\"]\n\
		 deployment_keys = [\"{key_hex}\"]\n"
	);
	write_fixture_project(temp.path(), "live-demo", &toml, "pub fn main() {}\n");

	let app = build_signed_live_demo_router(temp.path(), &signing, TEST_UNIX_NOW, 99);
	let (addr, server) = spawn_axum(app).await;

	let mut args = base_args(temp.path());
	args.origin = Some(format!("http://{addr}"));
	args.policy_origin = Some("https://live-demo.example".to_owned());
	args.allow_http = true;

	let report =
		tokio::task::spawn_blocking(move || compute_project_trust_score_at(&args, TEST_UNIX_NOW))
			.await
			.unwrap()
			.unwrap();
	server.abort();

	assert!(report.dubious);
	let cmp = report
		.remote_comparison
		.as_ref()
		.expect("remote_comparison present");
	assert_eq!(cmp.claimed_score, 99);
	assert!(cmp.inflated);
	assert!(
		report
			.penalties
			.iter()
			.any(|p| p.id == "inflated_remote_score")
	);
	assert!(report.grade <= TrustGrade::D);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_cloud_witness_attestation_boosts_deployment_pillar() {
	let temp = tempfile::tempdir().unwrap();
	let witness_key = SigningKey::from_bytes(&[42u8; 32]);
	let witness_hex = hex::encode(witness_key.verifying_key().as_bytes());
	write_fixture_project(
		temp.path(),
		"cloud-live",
		"[app]\nname = \"cloud-live\"\n\n[cloud]\nproject = \"cloud-live\"\n",
		"pub fn main() {}\n",
	);

	let attestation = CloudAttestation {
		version: CLOUD_ATTESTATION_VERSION,
		cloud_origin: "https://cloud.leptoskit.dev".to_owned(),
		organization: "acme".to_owned(),
		project: "cloud-live".to_owned(),
		environment: "production".to_owned(),
		deployment: 1,
		origin: "https://cloud-live.leptoskit.app".to_owned(),
		mode: CloudVerificationMode::Witnessed,
		repository: Some("https://github.com/acme/cloud-live".to_owned()),
		commit: Some("a".repeat(COMMIT_HEX_LEN)),
		source_archive_sha256: format!("sha256:{}", "a".repeat(SHA256_HEX_LEN)),
		image_digest: format!("sha256:{}", "b".repeat(SHA256_HEX_LEN)),
		web_assets_root_sha256: Some(format!("sha256:{}", "c".repeat(SHA256_HEX_LEN))),
		runtime_class: Some("gvisor".to_owned()),
		egress_policy: CloudEgressSummary {
			egress: "internet".to_owned(),
			allowlist: vec!["203.0.113.0/24".to_owned()],
		},
		provenance_sha256: format!("sha256:{}", "d".repeat(SHA256_HEX_LEN)),
		reproducible_double_build: true,
		issued_at: TEST_UNIX_NOW - 30,
		expires_at: TEST_UNIX_NOW + 3600,
	};
	let envelope = sign_dsse(
		CLOUD_ATTESTATION_PAYLOAD_TYPE,
		&serde_json::to_vec(&attestation).unwrap(),
		&witness_key,
	);
	let assets = VerificationAssets::new()
		.with_cloud_attestation_json(serde_json::to_string(&envelope).unwrap());
	let (addr, server) = spawn_axum(verification_router(assets)).await;

	let mut args = base_args(temp.path());
	args.origin = Some(format!("http://{addr}"));
	args.cloud_witness_key = Some(witness_hex);
	args.allow_http = true;

	let report =
		tokio::task::spawn_blocking(move || compute_project_trust_score_at(&args, TEST_UNIX_NOW))
			.await
			.unwrap()
			.unwrap();
	server.abort();

	assert!(!report.dubious);
	assert_eq!(report.tier, TrustTier::PlatformWitnessed);
	let deployment_pillar = report
		.pillars
		.iter()
		.find(|p| p.pillar == PillarId::DeploymentAndAttestation)
		.unwrap();
	assert!(
		deployment_pillar.earned >= 19,
		"expected live cloud witness + reproducible + egress >= 19, got {}",
		deployment_pillar.earned
	);
}
