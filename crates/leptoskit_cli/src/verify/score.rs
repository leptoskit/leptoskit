//! Project and live-deployment Trust Score evaluation (`leptoskit verify score`).
//!
//! Combines:
//! 1. Static codebase auditability, anti-obfuscation lints, and `Cargo.lock`
//!    tracking honesty (`leptoskit_lint::audit_project`).
//! 2. Verifiable route, receipt, typed RPC, SRI, and strict CSP posture
//!    (source inspection plus optional live probing via `lk verify live`).
//! 3. Supply-chain reproducibility, pinned keys/builder, and RFC 6962
//!    transparency configuration/proofs.
//! 4. Deployment & runtime attestation posture (with large boosts for
//!    `LeptosKit` Cloud `[cloud.verify]` witnessed and confidential TEE modes).
//!
//! Feeds every observation into the deterministic, fail-closed
//! [`TrustScoreMachine`] and returns a canonical [`TrustScoreReport`] complete
//! with prioritized upgrade recommendations.

use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use leptoskit_cloud::verify::CLOUD_ATTESTATION_PAYLOAD_TYPE;
use leptoskit_cloud::verify::CloudAttestation;
use leptoskit_codepush::ed25519_dalek::VerifyingKey;
use leptoskit_codepush::verify::DeploymentAttestationInput;
use leptoskit_codepush::verify::DeploymentTarget;
use leptoskit_codepush::verify::RoutesHardeningInput;
use leptoskit_codepush::verify::SourceAuditInput;
use leptoskit_codepush::verify::SupplyChainInput;
use leptoskit_codepush::verify::TrustAuthority;
use leptoskit_codepush::verify::TrustScoreMachine;
use leptoskit_codepush::verify::TrustScoreReport;
use leptoskit_codepush::verify::WELL_KNOWN_CLOUD_ATTESTATION;
use leptoskit_codepush::verify::WELL_KNOWN_TRUST_SCORE;
use leptoskit_codepush::verify::verify_dsse;
use leptoskit_config::AuditabilityProfile;
use leptoskit_config::CloudVerificationMode;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::MarkupStyle;
use leptoskit_lint::AuditSeverity;
use leptoskit_lint::AuditVerdict;
use leptoskit_lint::ProjectAuditReport;
use leptoskit_lint::audit_project;
use walkdir::WalkDir;

use super::live::LiveArgs;
use super::live::verify_live;

const MAX_SOURCE_SCAN_BYTES: u64 = 2 * 1024 * 1024;
const MAX_REMOTE_JSON_BYTES: u64 = 4 * 1024 * 1024;
const HTTP_TIMEOUT_SECONDS: u64 = 15;

const SKIPPED_DIRS: &[&str] = &[
	"target",
	".git",
	"node_modules",
	".leptoskit",
	"dist",
	"pkg",
];

/// Computes a deterministic 0–100 Trust Score for a project and optional live
/// deployment, with prioritized upgrade steps.
#[derive(Debug, Clone, clap::Args)]
pub struct ScoreArgs {
	/// Project directory to score (defaults to the current directory).
	#[arg(default_value = ".")]
	pub path: PathBuf,
	/// Optional live origin URL (such as `https://example.com`) to probe and
	/// verify against pinned keys alongside the local codebase.
	#[arg(long)]
	pub origin: Option<String>,
	/// Pinned deployment public key in hex (repeat for multiple). Omit to read
	/// `[verify].deployment_keys` from `<PATH>/leptoskit.toml`.
	#[arg(long = "key", value_name = "HEX")]
	pub keys: Vec<String>,
	/// Expected canonical GitHub repository (`https://github.com/<owner>/<repo>`).
	#[arg(long)]
	pub repository: Option<String>,
	/// Expected `https://` origin inside the signed policy when checking a local
	/// mirror or test server with `--allow-http`.
	#[arg(long)]
	pub policy_origin: Option<String>,
	/// Pinned Ed25519 transparency log public key in hex.
	#[arg(long, value_name = "HEX")]
	pub transparency_key: Option<String>,
	/// Optional API path (for example `/api/health`) to probe with a fresh
	/// nonce and verify its RFC 9421 / RFC 9530 signed HTTP receipt.
	#[arg(long)]
	pub receipt_path: Option<String>,
	/// Pinned Ed25519 public key(s) in hex for verifying signed HTTP receipts.
	/// Defaults to `--key` when omitted.
	#[arg(long = "receipt-key", value_name = "HEX")]
	pub receipt_keys: Vec<String>,
	/// Pinned Ed25519 public key in hex for verifying `LeptosKit` Cloud's
	/// edge-owned `/.well-known/leptoskit/cloud-attestation.json` DSSE envelope.
	#[arg(long, value_name = "HEX")]
	pub cloud_witness_key: Option<String>,
	/// State file remembering the newest policy sequence and transparency
	/// checkpoint seen so rollbacks and equivocation are refused.
	#[arg(long)]
	pub state: Option<PathBuf>,
	/// Permit plain `http://` origins for local loopback testing.
	#[arg(long)]
	pub allow_http: bool,
	/// Emit the structured [`TrustScoreReport`] as JSON.
	#[arg(long)]
	pub json: bool,
	/// Write a deployable `trust-score.json` artifact tagged `self_reported`
	/// for serving via `VerificationAssets::with_trust_score_file`.
	#[arg(long, value_name = "FILE")]
	pub write_artifact: Option<PathBuf>,
	/// Exit non-zero if the computed Trust Score is below this threshold (`0..=100`).
	#[arg(long, value_name = "SCORE")]
	pub min_score: Option<u8>,
}

/// Static source signals detected across `.rs` files in the workspace.
#[expect(
	clippy::struct_excessive_bools,
	reason = "internal accumulator of orthogonal static source-scan flags"
)]
#[derive(Debug, Default)]
struct SourceScan {
	well_known_wired: bool,
	receipts_wired: bool,
	typed_rpc_contracts: bool,
	rpc_spec_exported_or_pinned: bool,
	sri_wired: bool,
	strict_csp_wired: bool,
	uses_env_var: bool,
	enforced_native_client: bool,
}

/// Live probing outcomes collected when `--origin` is supplied.
#[expect(
	clippy::struct_excessive_bools,
	reason = "internal accumulator of orthogonal live-origin verification flags"
)]
#[derive(Debug, Default)]
struct LiveProbeOutcome {
	well_known_live_verified: bool,
	receipts_live_verified: bool,
	sri_live_verified: bool,
	strict_csp_live_verified: bool,
	transparency_live_verified: bool,
	signed_policy_live_verified: bool,
	cloud_witness_live_verified: bool,
	cloud_mode_observed: Option<CloudVerificationMode>,
	cloud_reproducible_observed: bool,
	cloud_egress_allowlist_observed: bool,
	remote_claimed_score: Option<u8>,
	failure: Option<String>,
}

/// CLI entrypoint for `leptoskit verify score`.
pub(super) fn run(args: &ScoreArgs) -> Result<()> {
	let report = compute_project_trust_score(args)?;

	if let Some(artifact_path) = &args.write_artifact {
		write_deployable_artifact(artifact_path, &report)?;
	}

	if args.json {
		println!("{}", serde_json::to_string_pretty(&report)?);
	} else {
		print_human_report(&report);
	}

	if let Some(min) = args.min_score
		&& report.score < min
	{
		bail!(
			"trust score {}/100 (grade {}) is below required --min-score {min}",
			report.score,
			report.grade.as_str()
		);
	}

	Ok(())
}

/// Computes a [`TrustScoreReport`] for the project at `args.path` and optional
/// live `--origin`.
pub(crate) fn compute_project_trust_score(args: &ScoreArgs) -> Result<TrustScoreReport> {
	let now_unix = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.context("system clock precedes Unix epoch")?
		.as_secs();
	compute_project_trust_score_at(args, now_unix)
}

pub(crate) fn compute_project_trust_score_at(
	args: &ScoreArgs,
	now_unix: u64,
) -> Result<TrustScoreReport> {
	let root = std::path::absolute(&args.path).unwrap_or_else(|_| args.path.clone());
	ensure!(
		root.is_dir(),
		"{} is not an existing directory",
		root.display()
	);

	// Validate explicit CLI keys upfront so typos fail fast rather than being
	// misattributed to a live tampering event.
	for key in &args.keys {
		parse_ed25519_key(key)?;
	}

	for key in &args.receipt_keys {
		parse_ed25519_key(key)?;
	}

	if let Some(key) = &args.transparency_key {
		parse_ed25519_key(key)?;
	}

	let cloud_witness_key = args
		.cloud_witness_key
		.as_deref()
		.map(parse_ed25519_key)
		.transpose()?;

	let config = load_config_at(&root)?;
	let audit = audit_project(&root)?;
	let scan = scan_workspace_sources(&root);

	let live = if let Some(raw_origin) = &args.origin {
		let fetch_origin = normalize_fetch_origin(raw_origin, args.allow_http)?;
		probe_live_origin(
			&fetch_origin,
			args,
			config.as_ref(),
			cloud_witness_key.as_ref(),
			now_unix,
		)
	} else {
		LiveProbeOutcome::default()
	};

	let source_input = build_source_input(&root, config.as_ref(), &audit, &scan);
	let routes_input = build_routes_input(config.as_ref(), &scan, &live);
	let supply_input = build_supply_chain_input(config.as_ref(), &live);
	let deployment_input = build_deployment_input(config.as_ref(), &scan, &live);

	let project = config
		.as_ref()
		.map(|c| c.app.name.clone())
		.filter(|name| !name.is_empty());
	let origin = args.origin.clone().or_else(|| {
		config
			.as_ref()
			.and_then(|c| c.verify.as_ref())
			.and_then(|v| v.origins.first().cloned())
	});
	let repository = resolve_repository(args, config.as_ref());

	let mut machine = TrustScoreMachine::new(project, origin, repository);
	machine.evaluate_source(&source_input)?;
	machine.evaluate_routes(&routes_input)?;
	machine.evaluate_supply_chain(&supply_input)?;
	machine.evaluate_deployment(&deployment_input)?;
	Ok(machine.finalize(TrustAuthority::IndependentlyComputed)?)
}

fn load_config_at(root: &Path) -> Result<Option<LeptoskitConfig>> {
	let path = root.join(leptoskit_config::CONFIG_FILE);

	if !path.is_file() {
		return Ok(None);
	}

	let text = std::fs::read_to_string(&path)
		.with_context(|| format!("failed to read {}", path.display()))?;
	let config = LeptoskitConfig::from_toml(&text, root)
		.with_context(|| format!("failed to parse {}", path.display()))?;
	Ok(Some(config))
}

fn resolve_repository(args: &ScoreArgs, config: Option<&LeptoskitConfig>) -> Option<String> {
	args.repository
		.clone()
		.or_else(|| {
			config
				.and_then(|c| c.verify.as_ref())
				.and_then(|v| v.repository.clone())
		})
		.or_else(|| {
			config
				.and_then(|c| c.cloud.as_ref())
				.and_then(|c| c.verify.as_ref())
				.and_then(|v| v.repository.clone())
		})
		.or_else(|| {
			config
				.and_then(|c| c.codepush.provenance.as_ref())
				.map(|p| p.repository.clone())
		})
}

fn build_source_input(
	root: &Path,
	config: Option<&LeptoskitConfig>,
	audit: &ProjectAuditReport,
	scan: &SourceScan,
) -> SourceAuditInput {
	let capability_mismatch = audit
		.issues
		.iter()
		.any(|issue| issue.code == "capability_mismatch");
	let response_cloaking = audit
		.issues
		.iter()
		.any(|issue| issue.code == "no_response_cloaking");
	let raw_secret_env = audit
		.issues
		.iter()
		.any(|issue| issue.code == "no_undeclared_secret_env");
	let other_critical_findings = audit
		.issues
		.iter()
		.filter(|issue| {
			issue.severity == AuditSeverity::Critical
				&& issue.code != "capability_mismatch"
				&& issue.code != "no_response_cloaking"
		})
		.count();

	let verify = config.and_then(|c| c.verify.as_ref());
	let capabilities_declared = verify.is_some();
	let secrets_documented = verify.is_some_and(|v| {
		!raw_secret_env && (!v.capabilities.secrets.is_empty() || !scan.uses_env_var)
	});

	SourceAuditInput {
		verdict_clean: audit.verdict == AuditVerdict::Clean,
		verdict_warnings: audit.verdict == AuditVerdict::Warnings,
		verdict_dubious: audit.verdict == AuditVerdict::Dubious,
		capability_mismatch,
		response_cloaking,
		other_critical_findings,
		auditability_strict: config
			.is_some_and(|c| c.lint.auditability == Some(AuditabilityProfile::Strict)),
		auditability_standard: config
			.is_some_and(|c| c.lint.auditability == Some(AuditabilityProfile::Standard)),
		markup_builder: config.is_some_and(|c| c.lint.markup == MarkupStyle::Builder),
		capabilities_declared,
		secrets_documented,
		has_cargo_lock: root.join("Cargo.lock").is_file(),
		build_script_count: audit.build_scripts.len(),
		unsafe_occurrences: audit.unsafe_occurrences,
	}
}

fn build_routes_input(
	config: Option<&LeptoskitConfig>,
	scan: &SourceScan,
	live: &LiveProbeOutcome,
) -> RoutesHardeningInput {
	let verify = config.and_then(|c| c.verify.as_ref());
	let caps = verify.map(|v| &v.capabilities);

	RoutesHardeningInput {
		well_known_wired: scan.well_known_wired,
		well_known_live_verified: live.well_known_live_verified,
		receipts_configured: caps.is_some_and(|c| c.receipts),
		receipts_wired: scan.receipts_wired,
		receipts_live_verified: live.receipts_live_verified,
		typed_rpc_contracts: scan.typed_rpc_contracts,
		rpc_spec_exported_or_pinned: scan.rpc_spec_exported_or_pinned,
		sri_enabled: caps.is_some_and(|c| c.sri) || scan.sri_wired,
		sri_live_verified: live.sri_live_verified,
		strict_csp_enabled: caps.is_some_and(|c| c.strict_csp) || scan.strict_csp_wired,
		strict_csp_live_verified: live.strict_csp_live_verified,
		live_tamper_or_failure: live.failure.clone(),
	}
}

fn build_supply_chain_input(
	config: Option<&LeptoskitConfig>,
	live: &LiveProbeOutcome,
) -> SupplyChainInput {
	let verify = config.and_then(|c| c.verify.as_ref());
	let cloud_verify = config
		.and_then(|c| c.cloud.as_ref())
		.and_then(|c| c.verify.as_ref())
		.filter(|cv| cv.enabled);
	let codepush_prov = config.and_then(|c| c.codepush.provenance.as_ref());

	let has_public_github_repo = verify.and_then(|v| v.repository.as_ref()).is_some()
		|| cloud_verify.and_then(|cv| cv.repository.as_ref()).is_some()
		|| codepush_prov.is_some();
	let has_canonical_origins = verify.is_some_and(|v| !v.origins.is_empty());
	let has_pinned_deployment_keys = verify.is_some_and(|v| !v.deployment_keys.is_empty());
	let has_pinned_builder_image = verify.and_then(|v| v.builder_image.as_ref()).is_some();
	let has_independent_approvers = verify
		.is_some_and(|v| !v.approvers.is_empty() && v.threshold >= 1)
		|| codepush_prov.is_some_and(|p| !p.approvers.is_empty() && p.threshold >= 1);
	let has_reproducible_or_codepush_provenance = cloud_verify
		.is_some_and(|cv| cv.require_reproducible)
		|| live.cloud_reproducible_observed
		|| codepush_prov.is_some()
		|| has_pinned_builder_image;
	let transparency_configured = verify.and_then(|v| v.transparency_log.as_ref()).is_some()
		|| cloud_verify.is_some_and(|cv| cv.transparency_log);

	SupplyChainInput {
		has_public_github_repo,
		has_canonical_origins,
		has_pinned_deployment_keys,
		has_pinned_builder_image,
		has_independent_approvers,
		has_reproducible_or_codepush_provenance,
		transparency_configured,
		transparency_live_verified: live.transparency_live_verified,
	}
}

fn cloud_mode_to_target(mode: CloudVerificationMode) -> DeploymentTarget {
	match mode {
		CloudVerificationMode::Standard => DeploymentTarget::LeptosKitCloudStandard,
		CloudVerificationMode::Witnessed => DeploymentTarget::LeptosKitCloudWitnessed,
		CloudVerificationMode::Confidential => DeploymentTarget::LeptosKitCloudConfidential,
	}
}

/// Resolves the deployment target and runtime attestation inputs from static
/// `leptoskit.toml` config plus any verified live Cloud witness evidence.
/// Live Cloud witness observations intentionally upgrade the inferred target
/// while hardware RA-TLS stays `false` until a real TEE verifier proves it.
fn build_deployment_input(
	config: Option<&LeptoskitConfig>,
	scan: &SourceScan,
	live: &LiveProbeOutcome,
) -> DeploymentAttestationInput {
	let cloud = config.and_then(|c| c.cloud.as_ref());
	let cloud_verify = cloud
		.and_then(|c| c.verify.as_ref())
		.filter(|cv| cv.enabled);

	let mut target = infer_static_deployment_target(config, cloud, cloud_verify);

	if live.cloud_witness_live_verified
		&& let Some(observed_mode) = live.cloud_mode_observed
	{
		target = cloud_mode_to_target(observed_mode);
	}

	let enforced_native_client = config
		.is_some_and(|c| c.codepush.enabled && c.codepush.provenance.is_some())
		|| scan.enforced_native_client;

	DeploymentAttestationInput {
		target,
		signed_policy_live_verified: live.signed_policy_live_verified,
		cloud_witness_live_verified: live.cloud_witness_live_verified,
		cloud_require_reproducible: cloud_verify.is_some_and(|cv| cv.require_reproducible)
			|| live.cloud_reproducible_observed,
		cloud_egress_allowlist: cloud_verify.is_some_and(|cv| !cv.egress_allowlist.is_empty())
			|| live.cloud_egress_allowlist_observed,
		cloud_transparency_log: cloud_verify.is_some_and(|cv| cv.transparency_log)
			|| live.transparency_live_verified,
		// Live hardware RA-TLS is never mocked or assumed from config alone.
		hardware_ratls_live_verified: false,
		enforced_native_client,
		remote_claimed_score: live.remote_claimed_score,
	}
}

fn infer_static_deployment_target(
	config: Option<&LeptoskitConfig>,
	cloud: Option<&leptoskit_config::CloudConfig>,
	cloud_verify: Option<&leptoskit_config::CloudVerifyConfig>,
) -> DeploymentTarget {
	if let Some(cv) = cloud_verify {
		return cloud_mode_to_target(cv.mode);
	}

	if cloud.is_some() {
		return DeploymentTarget::LeptosKitCloudStandard;
	}

	let is_self_hosted = config.is_some_and(|c| {
		c.infra.is_some() || c.verify.as_ref().is_some_and(|v| !v.origins.is_empty())
	});

	if is_self_hosted {
		DeploymentTarget::SelfHosted
	} else {
		DeploymentTarget::LocalOrUnknown
	}
}

/// Walks workspace `.rs` files (skipping build artifacts and symlinks) to detect
/// whether verifiable routes, receipts, typed RPCs, SRI, and strict CSP are wired.
fn scan_workspace_sources(root: &Path) -> SourceScan {
	let mut scan = SourceScan::default();
	let walker = WalkDir::new(root)
		.follow_links(false)
		.into_iter()
		.filter_entry(is_scannable_entry);

	for entry in walker.flatten() {
		if let Some(content) = read_scannable_rust_file(&entry) {
			scan_source_text(&content, &mut scan);
		}
	}

	scan
}

fn is_scannable_entry(entry: &walkdir::DirEntry) -> bool {
	if entry.depth() == 0 {
		return true;
	}

	let name = entry.file_name().to_string_lossy();
	!SKIPPED_DIRS.contains(&name.as_ref())
}

fn read_scannable_rust_file(entry: &walkdir::DirEntry) -> Option<String> {
	if !entry.file_type().is_file() {
		return None;
	}

	if entry.path().extension().and_then(|e| e.to_str()) != Some("rs") {
		return None;
	}

	let meta = entry.metadata().ok()?;

	if meta.len() > MAX_SOURCE_SCAN_BYTES {
		return None;
	}

	std::fs::read_to_string(entry.path()).ok()
}

fn contains_any(content: &str, needles: &[&str]) -> bool {
	needles.iter().any(|needle| content.contains(needle))
}

const WELL_KNOWN_PATTERNS: &[&str] = &[
	"verification_router",
	"WELL_KNOWN_DEPLOYMENT",
	"/.well-known/leptoskit/",
];
const RECEIPT_PATTERNS: &[&str] = &[
	"signed_receipts_middleware",
	"ReceiptSigner",
	"sign_http_receipt",
];
const RPC_CONTRACT_PATTERNS: &[&str] = &[
	"#[rpc::query",
	"#[rpc::mutation",
	"#[leptoskit_rpc::",
	"#[api",
	"leptoskit_rpc::",
	"rpc_router",
];
const RPC_SPEC_PATTERNS: &[&str] = &["export_if_requested", "api_spec_sha256", "rpc::spec::"];
const SRI_PATTERNS: &[&str] = &["integrity_map", "sri_sha384"];
const CSP_PATTERNS: &[&str] = &["strict_csp_layer", "strict_csp_from_capabilities"];
const ENV_PATTERNS: &[&str] = &["std::env::var", "env::var("];
const NATIVE_ENFORCEMENT_PATTERNS: &[&str] = &["PluginPolicy", "verify_provenance"];

fn scan_source_text(content: &str, scan: &mut SourceScan) {
	scan.well_known_wired |= contains_any(content, WELL_KNOWN_PATTERNS);
	scan.receipts_wired |= contains_any(content, RECEIPT_PATTERNS);
	scan.typed_rpc_contracts |= contains_any(content, RPC_CONTRACT_PATTERNS);
	scan.rpc_spec_exported_or_pinned |= contains_any(content, RPC_SPEC_PATTERNS);
	scan.sri_wired |= contains_any(content, SRI_PATTERNS);
	scan.strict_csp_wired |= contains_any(content, CSP_PATTERNS);
	scan.uses_env_var |= contains_any(content, ENV_PATTERNS);
	scan.enforced_native_client |= contains_any(content, NATIVE_ENFORCEMENT_PATTERNS);
}

fn append_probe_failure(outcome: &mut LiveProbeOutcome, message: String) {
	outcome.failure = Some(match outcome.failure.take() {
		Some(existing) => format!("{existing}; {message}"),
		None => message,
	});
}

fn apply_live_report(
	outcome: &mut LiveProbeOutcome,
	live_report: &super::live::LiveVerificationReport,
) {
	outcome.well_known_live_verified = true;
	outcome.signed_policy_live_verified = true;
	outcome.receipts_live_verified = live_report.receipt.as_ref().is_some_and(|r| r.verified);
	outcome.sri_live_verified =
		live_report.assets_checked > 0 && live_report.html_security.sri_attributes_found > 0;
	outcome.strict_csp_live_verified =
		live_report.html_security.csp_present && live_report.html_security.csp_forbids_unsafe_eval;
	outcome.transparency_live_verified = live_report
		.verification
		.claims
		.transparency_log
		.is_verified();
}

/// Probes a live origin for DSSE deployment policies, Cloud witness
/// attestations, and remote `trust-score.json` claims without trusting
/// unauthenticated responses.
fn probe_live_origin(
	fetch_origin: &str,
	args: &ScoreArgs,
	config: Option<&LeptoskitConfig>,
	cloud_witness_key: Option<&VerifyingKey>,
	now_unix: u64,
) -> LiveProbeOutcome {
	let mut outcome = LiveProbeOutcome::default();

	if let Some(live_args) = build_live_args(fetch_origin, args, config) {
		match verify_live(&live_args, now_unix) {
			Ok(live_report) => apply_live_report(&mut outcome, &live_report),
			Err(err) => append_probe_failure(&mut outcome, err.to_string()),
		}
	}

	let agent = build_http_agent();

	if let Some(witness_key) = cloud_witness_key {
		apply_cloud_witness_probe(&agent, fetch_origin, witness_key, now_unix, &mut outcome);
	}

	outcome.remote_claimed_score = probe_remote_trust_score(&agent, fetch_origin);
	outcome
}

fn build_live_args(
	fetch_origin: &str,
	args: &ScoreArgs,
	config: Option<&LeptoskitConfig>,
) -> Option<LiveArgs> {
	let config_verify = config.and_then(|c| c.verify.as_ref());
	let resolved_keys = if args.keys.is_empty() {
		config_verify
			.map(|v| v.deployment_keys.clone())
			.unwrap_or_default()
	} else {
		args.keys.clone()
	};

	if resolved_keys.is_empty() {
		return None;
	}

	let resolved_policy_origin = args.policy_origin.clone().or_else(|| {
		fetch_origin
			.starts_with("http://")
			.then(|| config_verify.and_then(|v| v.origins.first().cloned()))
			.flatten()
	});

	let resolved_transparency_key = args.transparency_key.clone().or_else(|| {
		config_verify
			.and_then(|v| v.transparency_log.as_ref())
			.map(|log| log.public_key.clone())
	});

	Some(LiveArgs {
		origin: fetch_origin.to_owned(),
		keys: resolved_keys,
		repository: resolve_repository(args, config),
		policy_origin: resolved_policy_origin,
		transparency_key: resolved_transparency_key,
		receipt_path: args.receipt_path.clone(),
		receipt_keys: args.receipt_keys.clone(),
		state: args.state.clone(),
		allow_http: args.allow_http,
		json: true,
	})
}

fn apply_cloud_witness_probe(
	agent: &ureq::Agent,
	fetch_origin: &str,
	witness_key: &VerifyingKey,
	now_unix: u64,
	outcome: &mut LiveProbeOutcome,
) {
	match probe_cloud_witness(agent, fetch_origin, witness_key, now_unix) {
		Ok(attestation) => {
			outcome.cloud_witness_live_verified = true;
			outcome.cloud_mode_observed = Some(attestation.mode);
			outcome.cloud_reproducible_observed = attestation.reproducible_double_build;
			outcome.cloud_egress_allowlist_observed =
				!attestation.egress_policy.allowlist.is_empty();
		}
		Err(err) => {
			append_probe_failure(outcome, format!("cloud witness verification failed: {err}"));
		}
	}
}

fn probe_cloud_witness(
	agent: &ureq::Agent,
	fetch_origin: &str,
	witness_key: &VerifyingKey,
	now_unix: u64,
) -> Result<CloudAttestation> {
	let url = format!("{fetch_origin}{WELL_KNOWN_CLOUD_ATTESTATION}");
	let mut response = agent
		.get(&url)
		.call()
		.with_context(|| format!("HTTP GET {url} failed"))?;
	let status = response.status().as_u16();
	ensure!(status == 200, "{url} returned HTTP {status}");
	let body = response
		.body_mut()
		.with_config()
		.limit(MAX_REMOTE_JSON_BYTES)
		.read_to_vec()
		.with_context(|| format!("failed to read response body from {url}"))?;
	let verified = verify_dsse(&body, CLOUD_ATTESTATION_PAYLOAD_TYPE, &[*witness_key])
		.map_err(|err| anyhow::anyhow!("invalid cloud attestation DSSE envelope: {err}"))?;
	let attestation: CloudAttestation = serde_json::from_slice(&verified.payload)
		.context("invalid CloudAttestation JSON payload")?;
	attestation
		.validate(now_unix)
		.map_err(|err| anyhow::anyhow!("invalid CloudAttestation fields: {err}"))?;
	Ok(attestation)
}

fn probe_remote_trust_score(agent: &ureq::Agent, fetch_origin: &str) -> Option<u8> {
	let url = format!("{fetch_origin}{WELL_KNOWN_TRUST_SCORE}");
	let mut response = agent.get(&url).call().ok()?;

	if response.status().as_u16() != 200 {
		return None;
	}

	let body = response
		.body_mut()
		.with_config()
		.limit(MAX_REMOTE_JSON_BYTES)
		.read_to_vec()
		.ok()?;
	let remote: TrustScoreReport = serde_json::from_slice(&body).ok()?;
	Some(remote.score)
}

fn write_deployable_artifact(path: &Path, report: &TrustScoreReport) -> Result<()> {
	if let Some(parent) = path.parent()
		&& !parent.as_os_str().is_empty()
	{
		std::fs::create_dir_all(parent)
			.with_context(|| format!("could not create directory {}", parent.display()))?;
	}

	let published = report.clone().with_authority(TrustAuthority::SelfReported);
	let json = serde_json::to_string_pretty(&published)?;
	std::fs::write(path, format!("{json}\n"))
		.with_context(|| format!("could not write trust score artifact to {}", path.display()))?;
	Ok(())
}

fn build_http_agent() -> ureq::Agent {
	ureq::Agent::config_builder()
		.timeout_global(Some(Duration::from_secs(HTTP_TIMEOUT_SECONDS)))
		.max_redirects(0)
		.http_status_as_error(false)
		.build()
		.into()
}

fn normalize_fetch_origin(value: &str, allow_http: bool) -> Result<String> {
	let url = url::Url::parse(value).with_context(|| format!("{value:?} is not a valid URL"))?;
	let scheme_ok = url.scheme() == "https" || (allow_http && url.scheme() == "http");
	ensure!(
		scheme_ok,
		"{value:?} must use `https://` (pass --allow-http only for local loopback testing)"
	);
	ensure!(
		url.username().is_empty()
			&& url.password().is_none()
			&& url.path() == "/"
			&& url.query().is_none()
			&& url.fragment().is_none(),
		"{value:?} must be an origin without path, query, fragment, or credentials"
	);
	Ok(url.origin().ascii_serialization())
}

fn parse_ed25519_key(value: &str) -> Result<VerifyingKey> {
	let bytes: [u8; 32] = hex::decode(value.trim())
		.ok()
		.and_then(|raw| raw.try_into().ok())
		.with_context(|| format!("{value:?} is not a 32-byte Ed25519 public key in hex"))?;
	VerifyingKey::from_bytes(&bytes)
		.with_context(|| format!("{value:?} is not a valid Ed25519 public key"))
}

fn print_human_report(report: &TrustScoreReport) {
	print_report_header(report);
	print_report_pillars(report);
	print_report_penalties_and_remote(report);
	print_report_claims(report);
	print_report_recommendations(report);
}

fn print_report_header(report: &TrustScoreReport) {
	println!(
		"Trust Score: {}/{} (Grade {}, Tier: {}, Authority: {:?})",
		report.score,
		report.max_score,
		report.grade.as_str(),
		report.tier.as_str(),
		report.authority
	);

	for (label, value) in [
		("Project:    ", report.project.as_deref()),
		("Origin:     ", report.origin.as_deref()),
		("Repository: ", report.repository.as_deref()),
	] {
		if let Some(val) = value {
			println!("{label} {val}");
		}
	}

	if report.dubious {
		println!("Status:      DUBIOUS (anti-gaming caps active)");
	}
}

fn print_report_pillars(report: &TrustScoreReport) {
	println!("\nPillars:");

	for pillar in &report.pillars {
		println!(
			"  - {:<42} {:>2}/{:>2}",
			pillar.label, pillar.earned, pillar.max
		);
	}
}

fn print_report_penalties_and_remote(report: &TrustScoreReport) {
	if !report.penalties.is_empty() {
		println!("\nPenalties:");

		for penalty in &report.penalties {
			println!(
				"  - [{}] -{} pts: {}",
				penalty.id, penalty.points_deducted, penalty.reason
			);
		}
	}

	if let Some(remote) = &report.remote_comparison {
		println!("\nRemote trust-score.json check:");
		println!("  - {}", remote.detail);
	}
}

fn print_report_claims(report: &TrustScoreReport) {
	if !report.verified_claims.is_empty() {
		println!("\nVerified:");

		for claim in &report.verified_claims {
			println!("  + {claim}");
		}
	}

	if !report.not_verified.is_empty() {
		println!("\nNot verified / Trust boundaries:");

		for boundary in &report.not_verified {
			println!("  ! {boundary}");
		}
	}
}

fn print_report_recommendations(report: &TrustScoreReport) {
	if report.recommendations.is_empty() {
		return;
	}

	println!("\nHow to increase your Trust Score:");

	for (index, rec) in report.recommendations.iter().enumerate() {
		println!(
			"  {}. [+{} pts] {} ({})",
			index + 1,
			rec.potential_gain,
			rec.title,
			rec.pillar.label()
		);
		println!("     action: {}", rec.action);
	}
}

#[cfg(test)]
mod tests;
