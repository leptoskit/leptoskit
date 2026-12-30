//! End-to-end live origin verification (`leptoskit verify live <origin>`).
//!
//! Connects to a live HTTP/HTTPS origin and drives the explicit
//! [`VerificationMachine`] across:
//! 1. Signed DSSE Deployment Policy (`/.well-known/leptoskit/deployment.json`)
//!    with pinned Ed25519 keys, expiry, origin binding, and rollback/equivocation
//!    tracking (`--state`).
//! 2. Optional transparency log checkpoint & Merkle inclusion/consistency proofs
//!    (`/.well-known/leptoskit/transparency.json`).
//! 3. Canonical frontend asset manifest (`/.well-known/leptoskit/assets.json`)
//!    and live byte-for-byte SHA-256 + SHA-384 SRI checks of every served asset
//!    plus HTML CSP/SRI header inspection.
//! 4. Canonical capability & privacy manifest
//!    (`/.well-known/leptoskit/capabilities.json`) bound to policy v3 when
//!    declared.
//! 5. Optional nonce-bound RFC 9421 / RFC 9530 signed HTTP response receipt
//!    check via [`ReceiptMachine`].

use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use anyhow::Context;
use anyhow::Result;
use anyhow::anyhow;
use anyhow::ensure;
use leptoskit_codepush::ed25519_dalek::VerifyingKey;
use leptoskit_codepush::verify::CapabilityManifest;
use leptoskit_codepush::verify::ClaimKind;
use leptoskit_codepush::verify::ConsistencyProof;
use leptoskit_codepush::verify::FrontendAssetEntry;
use leptoskit_codepush::verify::FrontendAssetManifest;
use leptoskit_codepush::verify::InclusionProof;
use leptoskit_codepush::verify::ReceiptHeaders;
use leptoskit_codepush::verify::ReceiptMachine;
use leptoskit_codepush::verify::ReceiptReport;
use leptoskit_codepush::verify::ReceiptRequestContext;
use leptoskit_codepush::verify::SignedCheckpoint;
use leptoskit_codepush::verify::TransparencyMonitor;
use leptoskit_codepush::verify::VerificationEvent;
use leptoskit_codepush::verify::VerificationMachine;
use leptoskit_codepush::verify::VerificationReport;
use leptoskit_codepush::verify::WELL_KNOWN_ASSETS;
use leptoskit_codepush::verify::WELL_KNOWN_CAPABILITIES;
use leptoskit_codepush::verify::WELL_KNOWN_DEPLOYMENT;
use leptoskit_codepush::verify::WELL_KNOWN_TRANSPARENCY;
use leptoskit_codepush::verify::hash_sha256_and_sri_sha384;
use leptoskit_codepush::verify::receipts::HEADER_CONTENT_DIGEST;
use leptoskit_codepush::verify::receipts::HEADER_NONCE;
use leptoskit_codepush::verify::receipts::HEADER_RELEASE;
use leptoskit_codepush::verify::receipts::HEADER_REQUEST_DIGEST;
use leptoskit_codepush::verify::receipts::HEADER_SIGNATURE;
use leptoskit_codepush::verify::receipts::HEADER_SIGNATURE_INPUT;
use leptoskit_config::LeptoskitConfig;
use serde::Deserialize;
use serde::Serialize;

use super::deployment;
use super::deployment::Verified;

const MAX_ARTIFACT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;
const HTTP_TIMEOUT_SECONDS: u64 = 15;
const MAX_ASSET_FETCH_CONCURRENCY: usize = 8;

/// Verifies a live web origin end-to-end against pinned keys and manifests.
#[derive(Debug, Clone, clap::Args)]
pub struct LiveArgs {
	/// The live website or API origin to verify, such as `https://example.com`.
	pub origin: String,
	/// Pinned deployment public key in hex (repeat for multiple). Omit to read
	/// `[verify].deployment_keys` from `leptoskit.toml`.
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
	/// State file remembering the newest policy sequence and transparency
	/// checkpoint seen so rollbacks and equivocation are refused.
	#[arg(long)]
	pub state: Option<PathBuf>,
	/// Permit plain `http://` origins for local loopback testing.
	#[arg(long)]
	pub allow_http: bool,
	/// Emit the structured verification report as JSON.
	#[arg(long)]
	pub json: bool,
}

/// Wire format served at `/.well-known/leptoskit/transparency.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransparencyArtifact {
	/// Signed Merkle tree checkpoint.
	pub checkpoint: SignedCheckpoint,
	/// Inclusion proof for the active deployment policy payload.
	pub inclusion_proof: InclusionProof,
	/// Optional consistency proof from an earlier tree size.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub consistency_proof: Option<ConsistencyProof>,
}

/// Summary of Content-Security-Policy and SRI attributes observed on the live
/// root HTML document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HtmlSecuritySummary {
	/// Whether `GET /` returned a 200 HTML response.
	pub checked: bool,
	/// Whether a `Content-Security-Policy` header was present.
	pub csp_present: bool,
	/// Raw `Content-Security-Policy` header value, if present.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub csp_header: Option<String>,
	/// Whether the CSP header avoids `'unsafe-eval'`.
	pub csp_forbids_unsafe_eval: bool,
	/// Number of `integrity="sha384-..."` (or `sha256-`/`sha512-`) attributes
	/// observed in the root document HTML.
	pub sri_attributes_found: usize,
}

/// Complete machine-readable report emitted by `lk verify live --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveVerificationReport {
	/// Checked origin.
	pub origin: String,
	/// Canonical repository attested by the signed policy.
	pub repository: String,
	/// Deployment name from the signed policy.
	pub deployment: String,
	/// Monotonic policy sequence number.
	pub sequence: u64,
	/// Explicit [`VerificationMachine`] report with claim matrix and transitions.
	pub verification: VerificationReport,
	/// Verified capability & privacy manifest, if served.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub capabilities: Option<CapabilityManifest>,
	/// Number of live frontend assets fetched and hash-verified.
	pub assets_checked: usize,
	/// Root HTML CSP and SRI inspection summary.
	pub html_security: HtmlSecuritySummary,
	/// Optional nonce-bound RFC 9421 / RFC 9530 HTTP receipt report.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub receipt: Option<ReceiptReport>,
	/// Non-fatal informational notes or missing optional artifacts.
	pub anomalies: Vec<String>,
}

/// Persisted checkpoint state alongside deployment policy rollback tracking.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckpointState {
	checkpoint: SignedCheckpoint,
}

struct ResolvedPins {
	fetch_origin: String,
	policy_origin: String,
	deployment_keys: Vec<VerifyingKey>,
	repository: Option<String>,
	transparency_key: Option<VerifyingKey>,
	receipt_keys: Vec<(String, VerifyingKey)>,
}

struct BodyFetch {
	status: u16,
	body: Vec<u8>,
}

struct HttpFetch {
	status: u16,
	headers: Vec<(String, String)>,
	body: Vec<u8>,
}

struct PrefetchedArtifacts {
	deployment: Result<BodyFetch>,
	transparency: Result<BodyFetch>,
	root_html: Result<HttpFetch>,
	assets_manifest: Result<BodyFetch>,
	capabilities: Result<BodyFetch>,
	receipt: Option<(String, Result<HttpFetch>)>,
}

/// CLI entrypoint for `leptoskit verify live`.
pub(super) fn run(args: &LiveArgs) -> Result<()> {
	let now = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.context("system clock precedes Unix epoch")?
		.as_secs();
	let report = verify_live(args, now)?;

	if args.json {
		println!("{}", serde_json::to_string_pretty(&report)?);

		return Ok(());
	}

	print_human_report(&report);
	Ok(())
}

/// Executes live origin verification and returns the structured report.
pub(crate) fn verify_live(args: &LiveArgs, now_unix: u64) -> Result<LiveVerificationReport> {
	let agent = build_http_agent();
	verify_live_with_agent(&agent, args, now_unix)
}

/// Executes live origin verification reusing an existing pooled HTTP agent.
pub(crate) fn verify_live_with_agent(
	agent: &ureq::Agent,
	args: &LiveArgs,
	now_unix: u64,
) -> Result<LiveVerificationReport> {
	let pins = resolve_pins(args)?;
	let mut machine = VerificationMachine::new();
	let mut anomalies = Vec::new();

	// Fetch all 6 known verification endpoints concurrently in RTT 1, then
	// validate `deployment.json` first and drive `VerificationMachine` in strict
	// fail-closed order so invalid policies still abort before any other claim.
	let prefetched =
		prefetch_all_artifacts(agent, &pins.fetch_origin, args.receipt_path.as_deref())?;

	let verified = verify_policy_response(
		prefetched.deployment,
		&pins,
		args.state.as_deref(),
		now_unix,
		&mut machine,
	)?;

	verify_transparency_response(
		prefetched.transparency,
		&pins,
		&verified,
		args.state.as_deref(),
		now_unix,
		&mut machine,
		&mut anomalies,
	)?;
	let html_security = inspect_root_html_response(prefetched.root_html, &mut anomalies);
	let assets_checked = verify_frontend_assets_response(
		agent,
		prefetched.assets_manifest,
		&pins,
		&verified,
		html_security.sri_attributes_found > 0,
		now_unix,
		&mut machine,
		&mut anomalies,
	)?;
	let capabilities =
		verify_capabilities_response(prefetched.capabilities, &pins, &verified, &mut anomalies)?;
	let receipt = verify_receipt_response(
		prefetched.receipt,
		&pins,
		args.receipt_path.as_deref(),
		now_unix,
	)?;

	Ok(LiveVerificationReport {
		origin: pins.fetch_origin,
		repository: verified.policy.repository,
		deployment: verified.policy.deployment,
		sequence: verified.policy.sequence,
		verification: machine.report(),
		capabilities,
		assets_checked,
		html_security,
		receipt,
		anomalies,
	})
}

fn prefetch_all_artifacts(
	agent: &ureq::Agent,
	origin: &str,
	receipt_path: Option<&str>,
) -> Result<PrefetchedArtifacts> {
	let receipt_nonce = if let Some(path) = receipt_path
		&& path.starts_with('/')
	{
		let mut nonce_bytes = [0u8; 16];
		getrandom::fill(&mut nonce_bytes)
			.map_err(|err| anyhow!("failed to generate receipt nonce: {err}"))?;
		Some((path, hex::encode(nonce_bytes)))
	} else {
		None
	};

	let deploy_url = format!("{origin}{WELL_KNOWN_DEPLOYMENT}");
	let trans_url = format!("{origin}{WELL_KNOWN_TRANSPARENCY}");
	let root_url = format!("{origin}/");
	let assets_url = format!("{origin}{WELL_KNOWN_ASSETS}");
	let caps_url = format!("{origin}{WELL_KNOWN_CAPABILITIES}");

	std::thread::scope(|scope| {
		let deploy_handle = scope.spawn(|| fetch_body_only(agent, &deploy_url, MAX_ARTIFACT_BYTES));
		let trans_handle = scope.spawn(|| fetch_body_only(agent, &trans_url, MAX_ARTIFACT_BYTES));
		let html_handle = scope.spawn(|| fetch_url(agent, &root_url, MAX_ARTIFACT_BYTES, None));
		let assets_handle = scope.spawn(|| fetch_body_only(agent, &assets_url, MAX_ARTIFACT_BYTES));
		let caps_handle = scope.spawn(|| fetch_body_only(agent, &caps_url, MAX_ARTIFACT_BYTES));
		let receipt_handle = receipt_nonce.map(|(path, nonce)| {
			let url = format!("{origin}{path}");
			scope.spawn(move || {
				let resp = fetch_url(
					agent,
					&url,
					MAX_ARTIFACT_BYTES,
					Some((HEADER_NONCE, &nonce)),
				);
				(nonce, resp)
			})
		});

		Ok(PrefetchedArtifacts {
			deployment: deploy_handle
				.join()
				.unwrap_or_else(|_| Err(anyhow!("deployment policy fetch worker panicked"))),
			transparency: trans_handle
				.join()
				.unwrap_or_else(|_| Err(anyhow!("transparency fetch worker panicked"))),
			root_html: html_handle
				.join()
				.unwrap_or_else(|_| Err(anyhow!("root HTML fetch worker panicked"))),
			assets_manifest: assets_handle
				.join()
				.unwrap_or_else(|_| Err(anyhow!("assets manifest fetch worker panicked"))),
			capabilities: caps_handle
				.join()
				.unwrap_or_else(|_| Err(anyhow!("capabilities fetch worker panicked"))),
			receipt: receipt_handle.map(|handle| {
				handle.join().unwrap_or_else(|_| {
					(String::new(), Err(anyhow!("receipt fetch worker panicked")))
				})
			}),
		})
	})
}

fn resolve_pins(args: &LiveArgs) -> Result<ResolvedPins> {
	let fetch_origin = normalize_fetch_origin(&args.origin, args.allow_http)?;

	let policy_origin = match &args.policy_origin {
		Some(explicit) => deployment::origin(explicit)?,
		None => deployment::origin(&fetch_origin).with_context(|| {
			"signed deployment policies require an `https://` origin; pass --policy-origin \
			 https://... when checking a local mirror with --allow-http"
		})?,
	};

	let config_verify = load_local_verify_config();
	let key_hexes = if args.keys.is_empty() {
		config_verify
			.as_ref()
			.map(|v| v.deployment_keys.clone())
			.unwrap_or_default()
	} else {
		args.keys.clone()
	};

	ensure!(
		!key_hexes.is_empty(),
		"provide at least one pinned deployment public key via --key <HEX> or \
		 [verify].deployment_keys in leptoskit.toml"
	);

	let deployment_keys = parse_verifying_keys(&key_hexes)?;
	let repository = args
		.repository
		.clone()
		.or_else(|| config_verify.as_ref().and_then(|v| v.repository.clone()));

	let transparency_hex = args.transparency_key.clone().or_else(|| {
		config_verify
			.as_ref()
			.and_then(|v| v.transparency_log.as_ref())
			.map(|t| t.public_key.clone())
	});
	let transparency_key = transparency_hex
		.as_deref()
		.map(parse_single_key)
		.transpose()?;

	let receipt_keys = if args.receipt_keys.is_empty() {
		deployment_keys
			.iter()
			.map(|k| (hex::encode(k.as_bytes()), *k))
			.collect()
	} else {
		parse_verifying_keys(&args.receipt_keys)?
			.into_iter()
			.map(|k| (hex::encode(k.as_bytes()), k))
			.collect()
	};

	Ok(ResolvedPins {
		fetch_origin,
		policy_origin,
		deployment_keys,
		repository,
		transparency_key,
		receipt_keys,
	})
}

fn load_local_verify_config() -> Option<leptoskit_config::VerifyConfig> {
	LeptoskitConfig::load().ok().and_then(|(cfg, _)| cfg.verify)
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

fn parse_verifying_keys(hexes: &[String]) -> Result<Vec<VerifyingKey>> {
	hexes.iter().map(|h| parse_single_key(h)).collect()
}

fn parse_single_key(value: &str) -> Result<VerifyingKey> {
	let mut bytes = [0u8; 32];
	hex::decode_to_slice(value.trim(), &mut bytes)
		.ok()
		.with_context(|| format!("{value:?} is not a 32-byte Ed25519 public key in hex"))?;
	VerifyingKey::from_bytes(&bytes)
		.with_context(|| format!("{value:?} is not a valid Ed25519 public key"))
}

pub(crate) fn build_http_agent() -> ureq::Agent {
	ureq::Agent::config_builder()
		.timeout_global(Some(Duration::from_secs(HTTP_TIMEOUT_SECONDS)))
		.max_redirects(0)
		.max_idle_connections_per_host(MAX_ASSET_FETCH_CONCURRENCY)
		.http_status_as_error(false)
		.build()
		.into()
}

fn fetch_body_only(agent: &ureq::Agent, url: &str, limit: u64) -> Result<BodyFetch> {
	let mut response = agent
		.get(url)
		.call()
		.with_context(|| format!("HTTP GET {url} failed"))?;
	let status = response.status().as_u16();
	let body = response
		.body_mut()
		.with_config()
		.limit(limit)
		.read_to_vec()
		.with_context(|| format!("failed to read response body from {url}"))?;
	Ok(BodyFetch { status, body })
}

fn fetch_url(
	agent: &ureq::Agent,
	url: &str,
	limit: u64,
	extra_header: Option<(&str, &str)>,
) -> Result<HttpFetch> {
	let mut req = agent.get(url);

	if let Some((name, val)) = extra_header {
		req = req.header(name, val);
	}

	let mut response = req
		.call()
		.with_context(|| format!("HTTP GET {url} failed"))?;
	let status = response.status().as_u16();
	let headers = response
		.headers()
		.iter()
		.filter_map(|(name, value)| {
			value
				.to_str()
				.ok()
				.map(|s| (name.as_str().to_ascii_lowercase(), s.to_owned()))
		})
		.collect();
	let body = response
		.body_mut()
		.with_config()
		.limit(limit)
		.read_to_vec()
		.with_context(|| format!("failed to read response body from {url}"))?;
	Ok(HttpFetch {
		status,
		headers,
		body,
	})
}

fn verify_policy_response(
	fetched: Result<BodyFetch>,
	pins: &ResolvedPins,
	state_path: Option<&Path>,
	now_unix: u64,
	machine: &mut VerificationMachine,
) -> Result<Verified> {
	let url = format!("{}{WELL_KNOWN_DEPLOYMENT}", pins.fetch_origin);
	let resp = fetched?;

	if resp.status != 200 {
		return fail_machine(
			machine,
			ClaimKind::DeploymentPolicy,
			now_unix,
			format!("{url} returned HTTP {}", resp.status),
		);
	}

	let verified = match deployment::verify(
		&resp.body,
		&pins.deployment_keys,
		&pins.policy_origin,
		pins.repository.as_deref(),
		now_unix,
	) {
		Ok(verified) => verified,
		Err(err) => {
			return fail_machine(
				machine,
				ClaimKind::DeploymentPolicy,
				now_unix,
				err.to_string(),
			);
		}
	};

	if let Some(path) = state_path
		&& let Err(err) = deployment::remember(path, &verified)
	{
		return fail_machine(
			machine,
			ClaimKind::DeploymentPolicy,
			now_unix,
			err.to_string(),
		);
	}

	let commit = verified
		.policy
		.releases
		.first()
		.map(|r| r.commit.clone())
		.unwrap_or_default();
	machine
		.apply(
			VerificationEvent::VerifyPolicy {
				origin: pins.policy_origin.clone(),
				repository: verified.policy.repository.clone(),
				deployment: verified.policy.deployment.clone(),
				sequence: verified.policy.sequence,
				policy_sha256: verified.sha256.clone(),
				signer_keyid: verified.keyid.clone(),
				commit,
			},
			now_unix,
		)
		.map_err(|err| anyhow!("state machine error: {err}"))?;

	Ok(verified)
}

fn verify_transparency_response(
	fetched: Result<BodyFetch>,
	pins: &ResolvedPins,
	verified: &Verified,
	state_path: Option<&Path>,
	now_unix: u64,
	machine: &mut VerificationMachine,
	anomalies: &mut Vec<String>,
) -> Result<()> {
	let required = verified.policy.transparency.is_some() || pins.transparency_key.is_some();
	let url = format!("{}{WELL_KNOWN_TRANSPARENCY}", pins.fetch_origin);
	let resp = fetched?;

	if resp.status == 404 && !required {
		anomalies.push(
			"transparency log artifact absent (`/.well-known/leptoskit/transparency.json` returned 404)"
				.to_owned(),
		);

		return Ok(());
	}

	if resp.status != 200 {
		return fail_machine(
			machine,
			ClaimKind::TransparencyLog,
			now_unix,
			format!("{url} returned HTTP {}", resp.status),
		);
	}

	let Some(log_key) = pins.transparency_key.as_ref() else {
		return fail_machine(
			machine,
			ClaimKind::TransparencyLog,
			now_unix,
			"origin published transparency proof, but no pinned --transparency-key was provided"
				.to_owned(),
		);
	};

	let artifact: TransparencyArtifact = serde_json::from_slice(&resp.body)
		.context("invalid JSON at /.well-known/leptoskit/transparency.json")?;
	check_transparency_artifact(&artifact, log_key, verified, state_path, now_unix, machine)?;

	machine
		.apply(
			VerificationEvent::VerifyTransparency {
				log_origin: artifact.checkpoint.origin.clone(),
				tree_size: artifact.checkpoint.tree_size,
				leaf_index: artifact.inclusion_proof.leaf_index,
				root_hash: artifact.checkpoint.root_hash.clone(),
			},
			now_unix,
		)
		.map_err(|err| anyhow!("state machine error: {err}"))?;
	Ok(())
}

fn check_transparency_artifact(
	artifact: &TransparencyArtifact,
	log_key: &VerifyingKey,
	verified: &Verified,
	state_path: Option<&Path>,
	now_unix: u64,
	machine: &mut VerificationMachine,
) -> Result<()> {
	let expected_origin = verified
		.policy
		.transparency
		.as_ref()
		.map_or(artifact.checkpoint.origin.as_str(), |b| {
			b.log_origin.as_str()
		});

	let root_bytes = match artifact.checkpoint.verify(expected_origin, log_key) {
		Ok(root) => root,
		Err(err) => {
			return fail_machine(
				machine,
				ClaimKind::TransparencyLog,
				now_unix,
				format!("transparency checkpoint signature invalid: {err}"),
			);
		}
	};

	if let Some(binding) = &verified.policy.transparency {
		let matches = artifact.checkpoint.origin == binding.log_origin
			&& artifact.checkpoint.tree_size >= binding.tree_size
			&& artifact.inclusion_proof.leaf_index == binding.leaf_index
			&& (artifact.checkpoint.tree_size > binding.tree_size
				|| artifact.checkpoint.root_hash == binding.root_hash);

		if !matches {
			return fail_machine(
				machine,
				ClaimKind::TransparencyLog,
				now_unix,
				"transparency artifact does not match the policy's transparency binding".to_owned(),
			);
		}
	}

	let leaf_bytes = verified.sha256.as_bytes();
	if let Err(err) = leptoskit_codepush::verify::verify_inclusion(
		leaf_bytes,
		&artifact.inclusion_proof,
		&root_bytes,
	) {
		return fail_machine(
			machine,
			ClaimKind::TransparencyLog,
			now_unix,
			format!("transparency inclusion proof invalid: {err}"),
		);
	}

	if let Some(path) = state_path {
		check_and_store_checkpoint(path, artifact, log_key, now_unix, machine)?;
	}

	Ok(())
}

fn check_and_store_checkpoint(
	state_path: &Path,
	artifact: &TransparencyArtifact,
	log_key: &VerifyingKey,
	now_unix: u64,
	machine: &mut VerificationMachine,
) -> Result<()> {
	let cp_path = state_path.with_extension("checkpoint.json");
	let mut monitor = TransparencyMonitor::new(artifact.checkpoint.origin.clone(), *log_key);

	if cp_path.exists() {
		let previous: CheckpointState = super::read_json(&cp_path)?;

		if let Err(err) = monitor.observe(&previous.checkpoint, None) {
			return fail_machine(
				machine,
				ClaimKind::TransparencyLog,
				now_unix,
				format!("corrupt saved checkpoint state: {err}"),
			);
		}
	}

	if let Err(err) = monitor.observe(&artifact.checkpoint, artifact.consistency_proof.as_ref()) {
		return fail_machine(
			machine,
			ClaimKind::TransparencyLog,
			now_unix,
			format!("transparency consistency/rollback failure: {err}"),
		);
	}

	let temp = cp_path.with_extension("tmp");
	let saved = CheckpointState {
		checkpoint: artifact.checkpoint.clone(),
	};
	std::fs::write(&temp, serde_json::to_vec_pretty(&saved)?)?;
	std::fs::rename(&temp, &cp_path)?;
	Ok(())
}

#[expect(
	clippy::too_many_arguments,
	reason = "step receives prefetched HTTP response alongside verification pins and state machine"
)]
fn verify_frontend_assets_response(
	agent: &ureq::Agent,
	fetched: Result<BodyFetch>,
	pins: &ResolvedPins,
	verified: &Verified,
	sri_checked: bool,
	now_unix: u64,
	machine: &mut VerificationMachine,
	anomalies: &mut Vec<String>,
) -> Result<usize> {
	let expected_frontend = verified
		.policy
		.releases
		.iter()
		.find_map(|release| release.frontend.as_ref());
	let url = format!("{}{WELL_KNOWN_ASSETS}", pins.fetch_origin);
	let resp = fetched?;

	if resp.status == 404 && expected_frontend.is_none() {
		anomalies.push(
			"frontend asset manifest absent (`/.well-known/leptoskit/assets.json` returned 404)"
				.to_owned(),
		);

		return Ok(0);
	}

	if resp.status != 200 {
		return fail_machine(
			machine,
			ClaimKind::FrontendAssets,
			now_unix,
			format!("{url} returned HTTP {}", resp.status),
		);
	}

	let manifest: FrontendAssetManifest =
		serde_json::from_slice(&resp.body).context("invalid /.well-known/leptoskit/assets.json")?;

	if let Err(err) = manifest.validate() {
		return fail_machine(
			machine,
			ClaimKind::FrontendAssets,
			now_unix,
			format!("invalid frontend asset manifest: {err}"),
		);
	}

	let root_sha = manifest.root_sha256();

	if let Some(binding) = expected_frontend {
		let manifest_sha = manifest.canonical_sha256()?;

		if manifest_sha != binding.manifest_sha256
			|| root_sha != binding.assets_root_sha256
			|| manifest.entries.len() as u64 != binding.asset_count
		{
			return fail_machine(
				machine,
				ClaimKind::FrontendAssets,
				now_unix,
				"served frontend asset manifest does not match policy v3 frontend binding"
					.to_owned(),
			);
		}
	}

	verify_each_live_asset(agent, &pins.fetch_origin, &manifest, now_unix, machine)?;

	machine
		.apply(
			VerificationEvent::VerifyFrontend {
				asset_count: manifest.entries.len(),
				root_sha256: root_sha,
				sri_checked,
			},
			now_unix,
		)
		.map_err(|err| anyhow!("state machine error: {err}"))?;
	Ok(manifest.entries.len())
}

enum AssetCheckFailure {
	Transport(anyhow::Error),
	Mismatch(String),
}

fn verify_single_live_asset(
	agent: &ureq::Agent,
	origin: &str,
	path: &str,
	entry: &FrontendAssetEntry,
) -> std::result::Result<(), AssetCheckFailure> {
	let url = format!("{origin}{path}");
	let resp =
		fetch_body_only(agent, &url, MAX_ASSET_BYTES).map_err(AssetCheckFailure::Transport)?;

	if resp.status != 200 {
		return Err(AssetCheckFailure::Mismatch(format!(
			"manifest asset `{path}` returned HTTP {}",
			resp.status
		)));
	}

	if resp.body.len() as u64 != entry.size {
		return Err(AssetCheckFailure::Mismatch(format!(
			"asset `{path}` size mismatch: expected {} bytes, received {}",
			entry.size,
			resp.body.len()
		)));
	}

	let (actual_sha256, actual_sri) = hash_sha256_and_sri_sha384(&resp.body);

	if actual_sha256 != entry.sha256 {
		return Err(AssetCheckFailure::Mismatch(format!(
			"asset `{path}` SHA-256 mismatch: expected {}, received {actual_sha256}",
			entry.sha256
		)));
	}

	if actual_sri != entry.sri_sha384 {
		return Err(AssetCheckFailure::Mismatch(format!(
			"asset `{path}` SHA-384 SRI mismatch: expected {}, received {actual_sri}",
			entry.sri_sha384
		)));
	}

	Ok(())
}

fn apply_asset_failure(
	failure: AssetCheckFailure,
	now_unix: u64,
	machine: &mut VerificationMachine,
) -> Result<()> {
	match failure {
		AssetCheckFailure::Transport(err) => Err(err),
		AssetCheckFailure::Mismatch(reason) => {
			fail_machine(machine, ClaimKind::FrontendAssets, now_unix, reason)
		}
	}
}

struct AssetWorkerPool<'a> {
	agent: &'a ureq::Agent,
	origin: &'a str,
	entries: &'a [(&'a str, &'a FrontendAssetEntry)],
	next_index: AtomicUsize,
	stop: AtomicBool,
	first_failure: Mutex<Option<(usize, AssetCheckFailure)>>,
}

impl AssetWorkerPool<'_> {
	fn run_worker(&self) {
		while !self.stop.load(Ordering::Relaxed) {
			let idx = self.next_index.fetch_add(1, Ordering::Relaxed);
			let Some(&(path, entry)) = self.entries.get(idx) else {
				return;
			};

			if let Err(failure) = verify_single_live_asset(self.agent, self.origin, path, entry) {
				self.record_failure(idx, failure);

				return;
			}
		}
	}

	fn record_failure(&self, idx: usize, failure: AssetCheckFailure) {
		self.stop.store(true, Ordering::Relaxed);
		let mut slot = self
			.first_failure
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);

		if slot.as_ref().is_none_or(|(prev, _)| idx < *prev) {
			*slot = Some((idx, failure));
		}
	}
}

fn verify_each_live_asset(
	agent: &ureq::Agent,
	origin: &str,
	manifest: &FrontendAssetManifest,
	now_unix: u64,
	machine: &mut VerificationMachine,
) -> Result<()> {
	let entries: Vec<(&str, &FrontendAssetEntry)> = manifest
		.entries
		.iter()
		.map(|(path, entry)| (path.as_str(), entry))
		.collect();

	if entries.len() <= 1 {
		if let Some((path, entry)) = entries.first()
			&& let Err(failure) = verify_single_live_asset(agent, origin, path, entry)
		{
			return apply_asset_failure(failure, now_unix, machine);
		}

		return Ok(());
	}

	let worker_count = entries.len().min(MAX_ASSET_FETCH_CONCURRENCY);
	let pool = AssetWorkerPool {
		agent,
		origin,
		entries: &entries,
		next_index: AtomicUsize::new(0),
		stop: AtomicBool::new(false),
		first_failure: Mutex::new(None),
	};

	// Fetch and dual-hash manifest assets with bounded concurrency while
	// preserving deterministic lexicographical error precedence.
	std::thread::scope(|scope| {
		for _ in 0..worker_count {
			scope.spawn(|| pool.run_worker());
		}
	});

	if let Some((_, failure)) = pool
		.first_failure
		.into_inner()
		.unwrap_or_else(std::sync::PoisonError::into_inner)
	{
		return apply_asset_failure(failure, now_unix, machine);
	}

	Ok(())
}

fn verify_capabilities_response(
	fetched: Result<BodyFetch>,
	pins: &ResolvedPins,
	verified: &Verified,
	anomalies: &mut Vec<String>,
) -> Result<Option<CapabilityManifest>> {
	let expected_digest = verified
		.policy
		.releases
		.iter()
		.find_map(|release| release.capabilities_sha256.as_deref());
	let url = format!("{}{WELL_KNOWN_CAPABILITIES}", pins.fetch_origin);
	let resp = fetched?;

	if resp.status == 404 && expected_digest.is_none() {
		anomalies.push(
			"capability manifest absent (`/.well-known/leptoskit/capabilities.json` returned 404)"
				.to_owned(),
		);

		return Ok(None);
	}

	ensure!(
		resp.status == 200,
		"{url} returned HTTP {} (required by policy capabilities binding)",
		resp.status
	);

	let manifest: CapabilityManifest = serde_json::from_slice(&resp.body)
		.context("invalid /.well-known/leptoskit/capabilities.json")?;

	if let Err(err) = manifest.validate() {
		return Err(anyhow!("invalid capability manifest: {err}"));
	}

	if let Some(expected) = expected_digest {
		let actual = manifest.canonical_sha256()?;
		ensure!(
			actual == expected,
			"served capabilities manifest SHA-256 ({actual}) does not match policy binding ({expected})"
		);
	}

	Ok(Some(manifest))
}

fn inspect_root_html_response(
	fetched: Result<HttpFetch>,
	anomalies: &mut Vec<String>,
) -> HtmlSecuritySummary {
	let Ok(resp) = fetched else {
		anomalies.push("could not fetch root HTML document for CSP/SRI inspection".to_owned());

		return HtmlSecuritySummary::default();
	};

	if resp.status != 200 {
		return HtmlSecuritySummary::default();
	}

	let csp_header = resp
		.headers
		.iter()
		.find(|(k, _)| k == "content-security-policy")
		.map(|(_, v)| v.clone());
	let csp_present = csp_header.is_some();
	let csp_forbids_unsafe_eval = csp_header
		.as_deref()
		.is_some_and(|header| !header.contains("'unsafe-eval'"));
	let html_text = String::from_utf8_lossy(&resp.body);
	let sri_attributes_found = count_sri_attributes(&html_text);

	if !csp_present {
		anomalies.push("root HTML response has no Content-Security-Policy header".to_owned());
	} else if !csp_forbids_unsafe_eval {
		anomalies.push("Content-Security-Policy permits 'unsafe-eval'".to_owned());
	}

	HtmlSecuritySummary {
		checked: true,
		csp_present,
		csp_header,
		csp_forbids_unsafe_eval,
		sri_attributes_found,
	}
}

fn count_sri_attributes(html: &str) -> usize {
	const PREFIX: &str = "integrity=\"sha";
	let mut count = 0usize;
	let mut offset = 0usize;

	while let Some(rel) = html[offset..].find(PREFIX) {
		let alg_start = offset + rel + PREFIX.len();

		if let Some(alg) = html.as_bytes().get(alg_start..alg_start + 4)
			&& matches!(alg, b"384-" | b"256-" | b"512-")
		{
			count += 1;
		}

		offset = alg_start;
	}

	count
}

fn verify_receipt_response(
	prefetched: Option<(String, Result<HttpFetch>)>,
	pins: &ResolvedPins,
	receipt_path: Option<&str>,
	now_unix: u64,
) -> Result<Option<ReceiptReport>> {
	let Some(path) = receipt_path else {
		return Ok(None);
	};
	ensure!(
		path.starts_with('/'),
		"--receipt-path must start with `/`: got {path:?}"
	);

	let Some((nonce, fetched)) = prefetched else {
		anyhow::bail!("missing prefetched receipt response for {path:?}");
	};
	let resp = fetched?;

	let content_digest = header_value(&resp.headers, HEADER_CONTENT_DIGEST)?;
	let release_id = header_value(&resp.headers, HEADER_RELEASE)?;
	let request_digest = header_value(&resp.headers, HEADER_REQUEST_DIGEST)?;
	let signature_input = header_value(&resp.headers, HEADER_SIGNATURE_INPUT)?;
	let signature = header_value(&resp.headers, HEADER_SIGNATURE)?;

	let headers = ReceiptHeaders {
		status: resp.status,
		content_digest,
		release_id,
		request_digest,
		signature_input,
		signature,
	};
	let request = ReceiptRequestContext {
		method: "GET",
		target: path,
		body: &[],
		nonce: Some(&nonce),
	};
	let report =
		ReceiptMachine::verify_all(&headers, &resp.body, &request, &pins.receipt_keys, now_unix);
	ensure!(
		report.verified,
		"signed HTTP receipt verification failed at {:?}: {}",
		report.stage,
		report.failure.as_deref().unwrap_or("unknown error")
	);
	Ok(Some(report))
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Result<&'a str> {
	headers
		.iter()
		.find(|(k, _)| k == name)
		.map(|(_, v)| v.as_str())
		.with_context(|| format!("response missing required receipt header `{name}`"))
}

fn fail_machine<T>(
	machine: &mut VerificationMachine,
	claim: ClaimKind,
	now_unix: u64,
	reason: String,
) -> Result<T> {
	let _ = machine.apply(
		VerificationEvent::Fail {
			claim,
			reason: reason.clone(),
		},
		now_unix,
	);
	Err(anyhow!(reason))
}

fn print_human_report(report: &LiveVerificationReport) {
	println!("Origin:      {}", report.origin);
	println!("Repository:  {}", report.repository);
	println!(
		"Deployment:  {} (sequence {})",
		report.deployment, report.sequence
	);
	println!("Trust level: {:?}", report.verification.trust_level);
	println!("Stage:       {:?}", report.verification.stage);
	println!("Assets:      {} verified", report.assets_checked);
	println!(
		"HTML CSP:    {} (SRI tags: {})",
		if report.html_security.csp_present {
			if report.html_security.csp_forbids_unsafe_eval {
				"present, strict"
			} else {
				"present, allows unsafe-eval"
			}
		} else {
			"absent"
		},
		report.html_security.sri_attributes_found
	);

	if let Some(caps) = &report.capabilities {
		println!(
			"Privacy:     tracking={}, cookies={}, egress={}, sri={}, strict_csp={}",
			caps.tracking,
			caps.cookies.len(),
			caps.egress_origins.len(),
			caps.sri_enabled,
			caps.strict_csp,
		);
	}

	if let Some(receipt) = &report.receipt {
		println!(
			"Receipt:     verified={} release={} stage={:?}",
			receipt.verified,
			receipt.release_id.as_deref().unwrap_or("-"),
			receipt.stage
		);
	}

	for anomaly in &report.anomalies {
		println!("Note:        {anomaly}");
	}
}

#[cfg(test)]
mod tests;
