//! Edge-owned witness signing, append-only Merkle transparency anchoring, and
//! `/.well-known/leptoskit/*` Axum routes for `LeptosKit` Cloud.
//!
//! Because these routes are served by the cloud edge / control plane rather
//! than the tenant container, an application process cannot forge or intercept
//! its own `CloudAttestation` or transparency proofs.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::RwLock;

use ed25519_dalek::SigningKey;
use ed25519_dalek::VerifyingKey;
use leptoskit_axum::axum::Json;
use leptoskit_axum::axum::Router;
use leptoskit_axum::axum::body::Body;
use leptoskit_axum::axum::body::Bytes;
use leptoskit_axum::axum::extract::Query;
use leptoskit_axum::axum::extract::State;
use leptoskit_axum::axum::http::HeaderMap;
use leptoskit_axum::axum::http::HeaderName;
use leptoskit_axum::axum::http::HeaderValue;
use leptoskit_axum::axum::http::StatusCode;
use leptoskit_axum::axum::http::header;
use leptoskit_axum::axum::response::IntoResponse;
use leptoskit_axum::axum::response::Response;
use leptoskit_axum::axum::routing::get;
use leptoskit_codepush::verify::ConsistencyProof;
use leptoskit_codepush::verify::DsseEnvelope;
use leptoskit_codepush::verify::InclusionProof;
use leptoskit_codepush::verify::MerkleLog;
use leptoskit_codepush::verify::SignedCheckpoint;
use leptoskit_codepush::verify::TrustAuthority;
use leptoskit_codepush::verify::TrustScoreReport;
use leptoskit_codepush::verify::WELL_KNOWN_CLOUD_ATTESTATION;
use leptoskit_codepush::verify::WELL_KNOWN_TRANSPARENCY;
use leptoskit_codepush::verify::WELL_KNOWN_TRUST_SCORE;
use leptoskit_codepush::verify::sign_dsse;
use leptoskit_codepush::verify::verify_dsse;
use serde::Deserialize;
use serde::Serialize;

use crate::verify::CLOUD_ATTESTATION_PAYLOAD_TYPE;
use crate::verify::CLOUD_ATTESTATION_VERSION;
use crate::verify::CloudAttestation;
use crate::verify::CloudEgressSummary;
use crate::verify::CloudVerificationEvent;
use crate::verify::CloudVerificationMachine;
use crate::verify::CloudVerificationReport;
use crate::verify::CloudVerifyError;
use crate::verify::SLSA_PROVENANCE_PAYLOAD_TYPE;
use crate::verify::VerificationBundle;
use crate::verify::WELL_KNOWN_TRANSPARENCY_CHECKPOINT;
use crate::verify::WELL_KNOWN_TRANSPARENCY_CONSISTENCY;
use crate::verify::sha256_prefixed;

/// Default witness attestation validity window (24 hours).
pub const DEFAULT_ATTESTATION_TTL_SECS: u64 = 24 * 60 * 60;

/// Configuration for [`CloudWitnessService`].
#[derive(Clone)]
pub struct CloudWitnessConfig {
	/// Public origin of the `LeptosKit` Cloud witness (used as checkpoint origin
	/// and `CloudAttestation::cloud_origin`).
	pub cloud_origin: String,
	/// Cloud-managed Ed25519 signing key used to sign DSSE attestations and
	/// Merkle transparency checkpoints.
	pub signing_key: SigningKey,
	/// Trusted build-worker verifying keys. When non-empty, `attest_release`
	/// verifies the worker's SLSA provenance DSSE signature before issuing a
	/// cloud witness attestation.
	pub trusted_builder_keys: Vec<VerifyingKey>,
	/// Lifetime of each issued `CloudAttestation` in seconds.
	pub attestation_ttl_secs: u64,
}

impl std::fmt::Debug for CloudWitnessConfig {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("CloudWitnessConfig")
			.field("cloud_origin", &self.cloud_origin)
			.field(
				"verifying_key",
				&hex::encode(self.signing_key.verifying_key().as_bytes()),
			)
			.field("trusted_builder_keys", &self.trusted_builder_keys.len())
			.field("attestation_ttl_secs", &self.attestation_ttl_secs)
			.finish()
	}
}

/// Inputs passed to [`CloudWitnessService::attest_release`] when pinning a
/// verified deployment.
#[derive(Clone, Debug)]
pub struct AttestReleaseRequest {
	/// Organisation slug.
	pub organization: String,
	/// Project slug.
	pub project: String,
	/// Environment slug.
	pub environment: String,
	/// Monotonic deployment number.
	pub deployment: u64,
	/// Public origin served by this deployment (e.g. `https://notes.leptoskit.app`).
	pub origin: String,
	/// Optional canonical GitHub repository URL.
	pub repository: Option<String>,
	/// Optional Git commit SHA.
	pub commit: Option<String>,
	/// Signed verification bundle produced by the build worker.
	pub bundle: VerificationBundle,
	/// Exact OCI image digest pinned in the `ReleaseSpec` (`sha256:<64 hex>`).
	pub pinned_image_digest: String,
	/// Optional Kubernetes `RuntimeClass` applied to the release.
	pub runtime_class: Option<String>,
	/// Summary of the enforced `NetworkPolicy` egress policy.
	pub egress_policy: CloudEgressSummary,
	/// Current Unix timestamp (seconds).
	pub now_unix: u64,
}

/// Transparency artifact served at `/.well-known/leptoskit/transparency.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransparencyArtifact {
	/// Public origin covered by the witnessed attestation.
	pub origin: String,
	/// SHA-256 digest of the serialized `CloudAttestation` DSSE envelope.
	pub attestation_sha256: String,
	/// Zero-based leaf index in the cloud's append-only Merkle log.
	pub leaf_index: u64,
	/// Signed Merkle tree checkpoint covering `leaf_index`.
	pub checkpoint: SignedCheckpoint,
	/// RFC 6962 inclusion proof from the attestation leaf to `checkpoint`.
	pub inclusion: InclusionProof,
}

/// Complete witnessed record stored for one live origin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WitnessedOriginRecord {
	/// Structured attestation payload.
	pub attestation: CloudAttestation,
	/// DSSE envelope signed by the cloud witness key.
	pub attestation_envelope: DsseEnvelope,
	/// SHA-256 digest of the serialized `attestation_envelope`.
	pub attestation_sha256: String,
	/// Signed checkpoint and RFC 6962 inclusion proof.
	pub transparency: TransparencyArtifact,
	/// Full observable state-machine audit trail for this attestation.
	pub verification_report: CloudVerificationReport,
	/// Optional edge-published [`TrustScoreReport`] served at
	/// `/.well-known/leptoskit/trust-score.json` as [`TrustAuthority::PlatformWitnessed`].
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub trust_score: Option<TrustScoreReport>,
}

/// Errors returned by [`CloudWitnessService`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CloudWitnessError {
	/// Underlying verification or state-machine failure.
	#[error(transparent)]
	Verify(#[from] CloudVerifyError),
	/// Build worker SLSA provenance DSSE signature failed verification.
	#[error("untrusted or invalid build provenance DSSE envelope: {0}")]
	UntrustedProvenance(String),
	/// Transparency log consistency proof could not be computed.
	#[error("transparency proof error: {0}")]
	Transparency(String),
	/// Internal lock or serialization error.
	#[error("internal witness error: {0}")]
	Internal(String),
}

const HEADER_WITNESS_KEY: HeaderName = HeaderName::from_static("x-leptoskit-witness-key");

struct CachedOriginRecord {
	record: Arc<WitnessedOriginRecord>,
	attestation_json: Bytes,
	transparency_json: Bytes,
	trust_score_json: Option<Bytes>,
}

struct WitnessState {
	log: MerkleLog,
	latest_checkpoint: Option<SignedCheckpoint>,
	latest_checkpoint_json: Option<Bytes>,
	records: HashMap<String, CachedOriginRecord>,
}

/// Edge-owned witness signer and append-only Merkle transparency log for
/// verified `LeptosKit` Cloud releases.
pub struct CloudWitnessService {
	cloud_origin: String,
	signing_key: SigningKey,
	key_id: String,
	key_id_header: HeaderValue,
	trusted_builder_keys: Vec<VerifyingKey>,
	attestation_ttl_secs: u64,
	state: RwLock<WitnessState>,
}

impl std::fmt::Debug for CloudWitnessService {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("CloudWitnessService")
			.field("cloud_origin", &self.cloud_origin)
			.field("key_id", &self.key_id)
			.finish_non_exhaustive()
	}
}

impl CloudWitnessService {
	/// Creates a fresh witness service with an empty append-only Merkle log.
	#[must_use]
	pub fn new(config: CloudWitnessConfig) -> Self {
		let ttl = if config.attestation_ttl_secs == 0 {
			DEFAULT_ATTESTATION_TTL_SECS
		} else {
			config.attestation_ttl_secs
		};

		let key_id = hex::encode(config.signing_key.verifying_key().as_bytes());
		let key_id_header =
			HeaderValue::from_str(&key_id).expect("lowercase hex key_id is always valid ASCII");

		Self {
			cloud_origin: config.cloud_origin,
			signing_key: config.signing_key,
			key_id,
			key_id_header,
			trusted_builder_keys: config.trusted_builder_keys,
			attestation_ttl_secs: ttl,
			state: RwLock::new(WitnessState {
				log: MerkleLog::new(),
				latest_checkpoint: None,
				latest_checkpoint_json: None,
				records: HashMap::new(),
			}),
		}
	}

	/// Public Ed25519 verifying key used to sign cloud attestations and
	/// transparency checkpoints.
	#[must_use]
	pub fn verifying_key(&self) -> VerifyingKey {
		self.signing_key.verifying_key()
	}

	/// Lowercase hex key identifier of the witness verifying key.
	#[must_use]
	pub fn key_id(&self) -> String {
		self.key_id.clone()
	}

	/// Verifies the build provenance bundle, drives [`CloudVerificationMachine`]
	/// to completion, signs a DSSE [`CloudAttestation`], anchors it in the
	/// append-only Merkle log, and publishes it for the origin.
	///
	/// Fails closed without mutating the Merkle log or published records if any
	/// provenance check, signature check, or digest pin check fails.
	///
	/// # Errors
	///
	/// Returns [`CloudWitnessError`] on invalid digests, untrusted builder
	/// signatures, or mismatched release image digests.
	pub fn attest_release(
		&self,
		req: AttestReleaseRequest,
	) -> Result<WitnessedOriginRecord, CloudWitnessError> {
		req.bundle.validate()?;

		if !self.trusted_builder_keys.is_empty() {
			verify_dsse(
				req.bundle.provenance_dsse_json.as_bytes(),
				SLSA_PROVENANCE_PAYLOAD_TYPE,
				&self.trusted_builder_keys,
			)
			.map_err(|err| CloudWitnessError::UntrustedProvenance(err.to_string()))?;
		}

		let normalized_origin = normalize_origin(&req.origin);
		let mut machine = CloudVerificationMachine::new(normalized_origin.clone(), req.deployment);
		machine.apply(
			CloudVerificationEvent::RecordSourceArchive {
				source_archive_sha256: req.bundle.source_archive_sha256.clone(),
			},
			req.now_unix,
		)?;
		machine.apply(
			CloudVerificationEvent::RecordBuildProvenance {
				image_digest: req.bundle.image_digest.clone(),
				provenance_sha256: req.bundle.provenance_sha256.clone(),
				web_assets_root_sha256: req.bundle.web_assets_root_sha256.clone(),
				reproducible: req.bundle.reproducible_double_build,
			},
			req.now_unix,
		)?;
		machine.apply(
			CloudVerificationEvent::PinRelease {
				image_digest: req.pinned_image_digest,
				runtime_class: req.runtime_class.clone(),
				egress_allowlist: req.egress_policy.allowlist.clone(),
			},
			req.now_unix,
		)?;

		let attestation = CloudAttestation {
			version: CLOUD_ATTESTATION_VERSION,
			cloud_origin: self.cloud_origin.clone(),
			organization: req.organization,
			project: req.project,
			environment: req.environment,
			deployment: req.deployment,
			origin: normalized_origin.clone(),
			mode: req.bundle.mode,
			repository: req.repository,
			commit: req.commit,
			source_archive_sha256: req.bundle.source_archive_sha256,
			image_digest: req.bundle.image_digest,
			web_assets_root_sha256: req.bundle.web_assets_root_sha256,
			runtime_class: req.runtime_class,
			egress_policy: req.egress_policy,
			provenance_sha256: req.bundle.provenance_sha256,
			reproducible_double_build: req.bundle.reproducible_double_build,
			issued_at: req.now_unix,
			expires_at: req.now_unix.saturating_add(self.attestation_ttl_secs),
		};
		attestation.validate(req.now_unix)?;

		let payload_bytes = serde_json::to_vec(&attestation)
			.map_err(|err| CloudWitnessError::Internal(err.to_string()))?;
		let attestation_envelope = sign_dsse(
			CLOUD_ATTESTATION_PAYLOAD_TYPE,
			&payload_bytes,
			&self.signing_key,
		);
		let envelope_bytes = serde_json::to_vec(&attestation_envelope)
			.map_err(|err| CloudWitnessError::Internal(err.to_string()))?;
		let attestation_sha256 = sha256_prefixed(&envelope_bytes);
		let attestation_json = Bytes::from(envelope_bytes);

		machine.apply(
			CloudVerificationEvent::SignEdgeWitness {
				attestation_sha256: attestation_sha256.clone(),
				witness_key_id: self.key_id.clone(),
			},
			req.now_unix,
		)?;

		let mut state = self
			.state
			.write()
			.map_err(|_| CloudWitnessError::Internal("witness state lock poisoned".to_owned()))?;
		let leaf_index = state.log.append(&attestation_json);
		let tree_size = state.log.len();
		let checkpoint = state
			.log
			.checkpoint(&self.cloud_origin, req.now_unix, &self.signing_key);
		let inclusion = state
			.log
			.inclusion_proof(leaf_index, tree_size)
			.map_err(|err| CloudWitnessError::Transparency(err.to_string()))?;

		machine.apply(
			CloudVerificationEvent::AnchorTransparency {
				tree_size,
				leaf_index,
				root_hex: checkpoint.root_hash.clone(),
			},
			req.now_unix,
		)?;

		let transparency = TransparencyArtifact {
			origin: normalized_origin.clone(),
			attestation_sha256: attestation_sha256.clone(),
			leaf_index,
			checkpoint: checkpoint.clone(),
			inclusion,
		};
		let transparency_json = serde_json::to_vec(&transparency)
			.map(Bytes::from)
			.map_err(|err| CloudWitnessError::Internal(err.to_string()))?;
		let checkpoint_json = serde_json::to_vec(&checkpoint)
			.map(Bytes::from)
			.map_err(|err| CloudWitnessError::Internal(err.to_string()))?;

		let record = WitnessedOriginRecord {
			attestation,
			attestation_envelope,
			attestation_sha256,
			transparency,
			verification_report: machine.report(),
			trust_score: None,
		};

		state.latest_checkpoint = Some(checkpoint);
		state.latest_checkpoint_json = Some(checkpoint_json);
		state.records.insert(
			normalized_origin,
			CachedOriginRecord {
				record: Arc::new(record.clone()),
				attestation_json,
				transparency_json,
				trust_score_json: None,
			},
		);
		drop(state);

		Ok(record)
	}

	/// Attaches a platform-witnessed [`TrustScoreReport`] to an already
	/// attested origin so the edge serves it at
	/// `/.well-known/leptoskit/trust-score.json` tagged
	/// [`TrustAuthority::PlatformWitnessed`].
	///
	/// # Errors
	///
	/// Returns [`CloudWitnessError::Internal`] if the origin has no witnessed
	/// record yet or the state lock is poisoned.
	pub fn set_origin_trust_score(
		&self,
		origin: &str,
		report: TrustScoreReport,
	) -> Result<TrustScoreReport, CloudWitnessError> {
		let witnessed = report.with_authority(TrustAuthority::PlatformWitnessed);
		let trust_score_json = serde_json::to_vec(&witnessed)
			.map(Bytes::from)
			.map_err(|err| CloudWitnessError::Internal(err.to_string()))?;

		let mut state = self
			.state
			.write()
			.map_err(|_| CloudWitnessError::Internal("witness state lock poisoned".to_owned()))?;
		let normalized = normalize_origin(origin);
		let https_form = (!normalized.starts_with("https://")
			&& !normalized.starts_with("http://"))
		.then(|| format!("https://{normalized}"));
		let key = if state.records.contains_key(&normalized) {
			normalized
		} else if let Some(https_key) = https_form
			&& state.records.contains_key(&https_key)
		{
			https_key
		} else {
			return Err(CloudWitnessError::Internal(format!(
				"no witnessed record exists for origin `{origin}`"
			)));
		};

		if let Some(cached) = state.records.get_mut(&key) {
			Arc::make_mut(&mut cached.record).trust_score = Some(witnessed.clone());
			cached.trust_score_json = Some(trust_score_json);
		}

		drop(state);
		Ok(witnessed)
	}

	/// Looks up the latest witnessed record for an origin (accepting either full
	/// `https://host` origin or bare `host`).
	#[must_use]
	pub fn record_for_origin(&self, origin: &str) -> Option<WitnessedOriginRecord> {
		let state = self.state.read().ok()?;
		lookup_cached_origin(&state.records, origin).map(|cached| (*cached.record).clone())
	}

	/// Returns the latest signed Merkle transparency checkpoint, if at least
	/// one release has been attested.
	#[must_use]
	pub fn latest_checkpoint(&self) -> Option<SignedCheckpoint> {
		self.state.read().ok()?.latest_checkpoint.clone()
	}

	/// Computes an RFC 6962 consistency proof between `from_size` and `to_size`.
	///
	/// # Errors
	///
	/// Returns [`CloudWitnessError::Transparency`] if the range is invalid.
	pub fn consistency_proof(
		&self,
		from_size: u64,
		to_size: u64,
	) -> Result<ConsistencyProof, CloudWitnessError> {
		let state = self
			.state
			.read()
			.map_err(|_| CloudWitnessError::Internal("witness state lock poisoned".to_owned()))?;
		state
			.log
			.consistency_proof(from_size, to_size)
			.map_err(|err| CloudWitnessError::Transparency(err.to_string()))
	}

	fn attestation_bytes_for_origin(&self, origin: &str) -> Option<Bytes> {
		let state = self.state.read().ok()?;
		lookup_cached_origin(&state.records, origin).map(|cached| cached.attestation_json.clone())
	}

	fn transparency_bytes_for_origin(&self, origin: &str) -> Option<Bytes> {
		let state = self.state.read().ok()?;
		lookup_cached_origin(&state.records, origin).map(|cached| cached.transparency_json.clone())
	}

	fn trust_score_bytes_for_origin(&self, origin: &str) -> Option<Bytes> {
		let state = self.state.read().ok()?;
		lookup_cached_origin(&state.records, origin)
			.and_then(|cached| cached.trust_score_json.clone())
	}

	fn latest_checkpoint_bytes(&self) -> Option<Bytes> {
		self.state.read().ok()?.latest_checkpoint_json.clone()
	}
}

const MAX_STACK_ORIGIN_BYTES: usize = 256;
const HTTPS_PREFIX: &[u8] = b"https://";

/// Normalizes `origin` in a stack buffer for typical hostnames so hot-path
/// `GET /.well-known/*` lookups allocate zero heap memory, falling back to heap
/// allocation only for unusually long origins and checking both exact and
/// implicit `https://` forms.
fn lookup_cached_origin<'a>(
	records: &'a HashMap<String, CachedOriginRecord>,
	origin: &str,
) -> Option<&'a CachedOriginRecord> {
	let trimmed = origin.trim().trim_end_matches('/');

	if trimmed.len() + HTTPS_PREFIX.len() <= MAX_STACK_ORIGIN_BYTES {
		let mut buf = [0u8; MAX_STACK_ORIGIN_BYTES];
		buf[..HTTPS_PREFIX.len()].copy_from_slice(HTTPS_PREFIX);

		for (dst, src) in buf[HTTPS_PREFIX.len()..].iter_mut().zip(trimmed.bytes()) {
			*dst = src.to_ascii_lowercase();
		}

		let direct =
			std::str::from_utf8(&buf[HTTPS_PREFIX.len()..HTTPS_PREFIX.len() + trimmed.len()])
				.ok()?;

		if let Some(cached) = records.get(direct) {
			return Some(cached);
		}

		if direct.starts_with("https://") || direct.starts_with("http://") {
			return None;
		}

		let https_form = std::str::from_utf8(&buf[..HTTPS_PREFIX.len() + trimmed.len()]).ok()?;

		return records.get(https_form);
	}

	let normalized = normalize_origin(trimmed);

	if let Some(cached) = records.get(&normalized) {
		return Some(cached);
	}

	if normalized.starts_with("https://") || normalized.starts_with("http://") {
		return None;
	}

	let https_form = format!("https://{normalized}");
	records.get(&https_form)
}

#[derive(Deserialize)]
struct OriginQuery {
	origin: Option<String>,
}

#[derive(Deserialize)]
struct ConsistencyQuery {
	from: u64,
	to: u64,
}

/// Builds the edge-owned Axum router serving cloud witness attestations,
/// Merkle transparency proofs, and platform-witnessed trust scores under
/// `/.well-known/leptoskit/*`.
///
/// Mount this router at the cloud ingress/edge ahead of tenant reverse-proxy
/// routes so tenant code cannot override or forge witness responses.
pub fn cloud_attestation_router(witness: Arc<CloudWitnessService>) -> Router {
	Router::new()
		.route(WELL_KNOWN_CLOUD_ATTESTATION, get(get_cloud_attestation))
		.route(WELL_KNOWN_TRANSPARENCY, get(get_transparency))
		.route(WELL_KNOWN_TRUST_SCORE, get(get_trust_score))
		.route(
			WELL_KNOWN_TRANSPARENCY_CHECKPOINT,
			get(get_latest_checkpoint),
		)
		.route(
			WELL_KNOWN_TRANSPARENCY_CONSISTENCY,
			get(get_consistency_proof),
		)
		.with_state(witness)
}

fn json_bytes_response(body: Bytes, witness_key: Option<HeaderValue>, nosniff: bool) -> Response {
	let mut response = Response::new(Body::from(body));
	let headers = response.headers_mut();
	headers.insert(
		header::CONTENT_TYPE,
		HeaderValue::from_static("application/json"),
	);
	headers.insert(
		header::CACHE_CONTROL,
		HeaderValue::from_static("no-store, max-age=0"),
	);

	if nosniff {
		headers.insert(
			header::X_CONTENT_TYPE_OPTIONS,
			HeaderValue::from_static("nosniff"),
		);
	}

	if let Some(key_val) = witness_key {
		headers.insert(HEADER_WITNESS_KEY, key_val);
	}

	response
}

async fn get_cloud_attestation(
	State(witness): State<Arc<CloudWitnessService>>,
	Query(query): Query<OriginQuery>,
	headers: HeaderMap,
) -> Response {
	let Some(origin) = resolve_requested_origin(query.origin.as_deref(), &headers) else {
		return StatusCode::BAD_REQUEST.into_response();
	};
	let Some(body) = witness.attestation_bytes_for_origin(origin) else {
		return StatusCode::NOT_FOUND.into_response();
	};

	json_bytes_response(body, Some(witness.key_id_header.clone()), false)
}

async fn get_transparency(
	State(witness): State<Arc<CloudWitnessService>>,
	Query(query): Query<OriginQuery>,
	headers: HeaderMap,
) -> Response {
	let Some(origin) = resolve_requested_origin(query.origin.as_deref(), &headers) else {
		return StatusCode::BAD_REQUEST.into_response();
	};
	let Some(body) = witness.transparency_bytes_for_origin(origin) else {
		return StatusCode::NOT_FOUND.into_response();
	};

	json_bytes_response(body, None, false)
}

async fn get_trust_score(
	State(witness): State<Arc<CloudWitnessService>>,
	Query(query): Query<OriginQuery>,
	headers: HeaderMap,
) -> Response {
	let Some(origin) = resolve_requested_origin(query.origin.as_deref(), &headers) else {
		return StatusCode::BAD_REQUEST.into_response();
	};
	let Some(body) = witness.trust_score_bytes_for_origin(origin) else {
		return StatusCode::NOT_FOUND.into_response();
	};

	json_bytes_response(body, Some(witness.key_id_header.clone()), true)
}

async fn get_latest_checkpoint(State(witness): State<Arc<CloudWitnessService>>) -> Response {
	let Some(body) = witness.latest_checkpoint_bytes() else {
		return StatusCode::NOT_FOUND.into_response();
	};

	json_bytes_response(body, None, false)
}

async fn get_consistency_proof(
	State(witness): State<Arc<CloudWitnessService>>,
	Query(query): Query<ConsistencyQuery>,
) -> impl IntoResponse {
	match witness.consistency_proof(query.from, query.to) {
		Ok(proof) => (
			StatusCode::OK,
			[(header::CACHE_CONTROL, "no-store, max-age=0")],
			Json(proof),
		)
			.into_response(),
		Err(err) => (StatusCode::BAD_REQUEST, err.to_string()).into_response(),
	}
}

fn resolve_requested_origin<'a>(
	query_origin: Option<&'a str>,
	headers: &'a HeaderMap,
) -> Option<&'a str> {
	if let Some(origin) = query_origin.map(str::trim).filter(|s| !s.is_empty()) {
		return Some(origin);
	}

	headers
		.get(header::HOST)
		.and_then(|value| value.to_str().ok())
		.map(str::trim)
		.filter(|host| !host.is_empty())
}

fn normalize_origin(raw: &str) -> String {
	raw.trim().trim_end_matches('/').to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
	use leptoskit_codepush::verify::TransparencyMonitor;
	use leptoskit_codepush::verify::verify_inclusion;
	use leptoskit_config::CloudVerificationMode;

	use super::*;

	fn digest(ch: char) -> String {
		format!("sha256:{}", ch.to_string().repeat(64))
	}

	fn signed_bundle(builder_key: &SigningKey, image_char: char) -> VerificationBundle {
		let statement = serde_json::json!({
			"_type": "https://in-toto.io/Statement/v1",
			"predicateType": "https://slsa.dev/provenance/v1",
			"subject": [{"name": "ghcr.io/acme/notes", "digest": {"sha256": image_char.to_string().repeat(64)}}],
			"predicate": {}
		});
		let envelope = sign_dsse(
			SLSA_PROVENANCE_PAYLOAD_TYPE,
			&serde_json::to_vec(&statement).unwrap(),
			builder_key,
		);
		let provenance_dsse_json = serde_json::to_string(&envelope).unwrap();
		let provenance_sha256 = sha256_prefixed(provenance_dsse_json.as_bytes());

		VerificationBundle {
			mode: CloudVerificationMode::Witnessed,
			source_archive_sha256: digest('a'),
			image_digest: digest(image_char),
			web_assets_root_sha256: Some(digest('c')),
			provenance_dsse_json,
			provenance_sha256,
			witness_key_id: hex::encode(builder_key.verifying_key().as_bytes()),
			reproducible_double_build: true,
		}
	}

	fn make_request(
		origin: &str,
		deployment: u64,
		bundle: VerificationBundle,
		pinned_image_digest: String,
		now_unix: u64,
	) -> AttestReleaseRequest {
		AttestReleaseRequest {
			organization: "acme".to_owned(),
			project: "notes".to_owned(),
			environment: "production".to_owned(),
			deployment,
			origin: origin.to_owned(),
			repository: Some("https://github.com/acme/notes".to_owned()),
			commit: Some("c".repeat(40)),
			bundle,
			pinned_image_digest,
			runtime_class: Some("gvisor".to_owned()),
			egress_policy: CloudEgressSummary {
				egress: "internet".to_owned(),
				allowlist: vec!["203.0.113.0/24".to_owned()],
			},
			now_unix,
		}
	}

	#[tokio::test]
	async fn edge_witness_serves_verifiable_attestation_and_transparency_proofs() {
		let witness_key = SigningKey::from_bytes(&[11; 32]);
		let builder_key = SigningKey::from_bytes(&[22; 32]);
		let service = Arc::new(CloudWitnessService::new(CloudWitnessConfig {
			cloud_origin: "https://cloud.leptoskit.dev".to_owned(),
			signing_key: witness_key.clone(),
			trusted_builder_keys: vec![builder_key.verifying_key()],
			attestation_ttl_secs: 3600,
		}));

		// Deployment 1
		let rec1 = service
			.attest_release(make_request(
				"https://notes.leptoskit.app",
				1,
				signed_bundle(&builder_key, 'b'),
				digest('b'),
				1_700_000_000,
			))
			.expect("attest deployment 1");
		assert!(rec1.verification_report.is_complete());
		assert_eq!(rec1.transparency.leaf_index, 0);
		assert_eq!(rec1.transparency.checkpoint.tree_size, 1);

		// Start live loopback Axum server mounting edge-owned routes
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let addr = listener.local_addr().unwrap();
		let app = cloud_attestation_router(Arc::clone(&service));
		let server = tokio::spawn(async move {
			leptoskit_axum::axum::serve(listener, app).await.unwrap();
		});

		let client = reqwest::Client::new();
		let base = format!("http://{addr}");

		// Fetch attestation by Host header (simulating edge ingress routing)
		let att_resp = client
			.get(format!("{base}{WELL_KNOWN_CLOUD_ATTESTATION}"))
			.header(header::HOST, "notes.leptoskit.app")
			.send()
			.await
			.unwrap();
		assert_eq!(att_resp.status(), StatusCode::OK);
		let att_bytes = att_resp.bytes().await.unwrap();

		let verified = verify_dsse(
			&att_bytes,
			CLOUD_ATTESTATION_PAYLOAD_TYPE,
			&[witness_key.verifying_key()],
		)
		.expect("cloud witness DSSE verifies");
		let parsed: CloudAttestation = serde_json::from_slice(&verified.payload).unwrap();
		parsed.validate(1_700_000_100).unwrap();
		assert_eq!(parsed.image_digest, digest('b'));
		assert_eq!(parsed.egress_policy.allowlist, vec!["203.0.113.0/24"]);

		// Fetch transparency artifact and verify inclusion proof against signed checkpoint
		let trans_resp = client
			.get(format!("{base}{WELL_KNOWN_TRANSPARENCY}"))
			.header(header::HOST, "notes.leptoskit.app")
			.send()
			.await
			.unwrap();
		assert_eq!(trans_resp.status(), StatusCode::OK);
		let artifact: TransparencyArtifact = trans_resp.json().await.unwrap();
		let root1 = artifact
			.checkpoint
			.verify("https://cloud.leptoskit.dev", &witness_key.verifying_key())
			.expect("checkpoint 1 verifies");
		verify_inclusion(&att_bytes, &artifact.inclusion, &root1)
			.expect("RFC 6962 inclusion proof verifies");

		// Observe checkpoint 1 in TransparencyMonitor
		let mut monitor =
			TransparencyMonitor::new("https://cloud.leptoskit.dev", witness_key.verifying_key());
		monitor.observe(&artifact.checkpoint, None).unwrap();

		// Deployment 2 appends to log; verify consistency proof between tree size 1 and 2
		service
			.attest_release(make_request(
				"https://notes.leptoskit.app",
				2,
				signed_bundle(&builder_key, 'd'),
				digest('d'),
				1_700_000_500,
			))
			.expect("attest deployment 2");

		let cp2: SignedCheckpoint = client
			.get(format!("{base}{WELL_KNOWN_TRANSPARENCY_CHECKPOINT}"))
			.send()
			.await
			.unwrap()
			.json()
			.await
			.unwrap();
		assert_eq!(cp2.tree_size, 2);

		let consistency: ConsistencyProof = client
			.get(format!(
				"{base}{WELL_KNOWN_TRANSPARENCY_CONSISTENCY}?from=1&to=2"
			))
			.send()
			.await
			.unwrap()
			.json()
			.await
			.unwrap();
		monitor
			.observe(&cp2, Some(&consistency))
			.expect("append-only consistency verified");

		// Unknown origin returns 404
		let missing = client
			.get(format!("{base}{WELL_KNOWN_CLOUD_ATTESTATION}"))
			.header(header::HOST, "unknown.leptoskit.app")
			.send()
			.await
			.unwrap();
		assert_eq!(missing.status(), StatusCode::NOT_FOUND);

		server.abort();
	}

	#[test]
	fn witness_fails_closed_on_mismatched_image_or_untrusted_builder() {
		let witness_key = SigningKey::from_bytes(&[11; 32]);
		let builder_key = SigningKey::from_bytes(&[22; 32]);
		let attacker_key = SigningKey::from_bytes(&[99; 32]);
		let service = CloudWitnessService::new(CloudWitnessConfig {
			cloud_origin: "https://cloud.leptoskit.dev".to_owned(),
			signing_key: witness_key,
			trusted_builder_keys: vec![builder_key.verifying_key()],
			attestation_ttl_secs: 3600,
		});

		// Untrusted builder key fails before touching the log
		let err = service
			.attest_release(make_request(
				"https://notes.leptoskit.app",
				1,
				signed_bundle(&attacker_key, 'b'),
				digest('b'),
				1_700_000_000,
			))
			.unwrap_err();
		assert!(matches!(err, CloudWitnessError::UntrustedProvenance(_)));
		assert!(service.latest_checkpoint().is_none());

		// Mismatched pinned image digest fails before touching the log
		let err = service
			.attest_release(make_request(
				"https://notes.leptoskit.app",
				1,
				signed_bundle(&builder_key, 'b'),
				digest('f'),
				1_700_000_000,
			))
			.unwrap_err();
		assert!(matches!(
			err,
			CloudWitnessError::Verify(CloudVerifyError::DigestMismatch {
				field: "image_digest",
				..
			})
		));
		assert!(service.latest_checkpoint().is_none());
		assert!(
			service
				.record_for_origin("https://notes.leptoskit.app")
				.is_none()
		);
	}

	#[tokio::test]
	async fn edge_witness_serves_platform_witnessed_trust_score() {
		use leptoskit_codepush::verify::DeploymentAttestationInput;
		use leptoskit_codepush::verify::DeploymentTarget;
		use leptoskit_codepush::verify::RoutesHardeningInput;
		use leptoskit_codepush::verify::SourceAuditInput;
		use leptoskit_codepush::verify::SupplyChainInput;
		use leptoskit_codepush::verify::TrustScoreMachine;

		let witness_key = SigningKey::from_bytes(&[15; 32]);
		let builder_key = SigningKey::from_bytes(&[25; 32]);
		let service = Arc::new(CloudWitnessService::new(CloudWitnessConfig {
			cloud_origin: "https://cloud.leptoskit.dev".to_owned(),
			signing_key: witness_key,
			trusted_builder_keys: vec![builder_key.verifying_key()],
			attestation_ttl_secs: 3600,
		}));

		service
			.attest_release(make_request(
				"https://notes.leptoskit.app",
				1,
				signed_bundle(&builder_key, 'b'),
				digest('b'),
				1_700_000_000,
			))
			.expect("attest deployment");

		let mut machine = TrustScoreMachine::new(
			Some("notes".to_owned()),
			Some("https://notes.leptoskit.app".to_owned()),
			Some("https://github.com/acme/notes".to_owned()),
		);
		machine
			.evaluate_source(&SourceAuditInput {
				verdict_clean: true,
				auditability_strict: true,
				markup_builder: true,
				capabilities_declared: true,
				secrets_documented: true,
				has_cargo_lock: true,
				..SourceAuditInput::default()
			})
			.unwrap();
		machine
			.evaluate_routes(&RoutesHardeningInput {
				well_known_wired: true,
				well_known_live_verified: true,
				..RoutesHardeningInput::default()
			})
			.unwrap();
		machine
			.evaluate_supply_chain(&SupplyChainInput::default())
			.unwrap();
		machine
			.evaluate_deployment(&DeploymentAttestationInput {
				target: DeploymentTarget::LeptosKitCloudWitnessed,
				cloud_witness_live_verified: true,
				cloud_require_reproducible: true,
				cloud_egress_allowlist: true,
				cloud_transparency_log: true,
				..DeploymentAttestationInput::default()
			})
			.unwrap();
		let computed = machine.finalize(TrustAuthority::SelfReported).unwrap();
		service
			.set_origin_trust_score("https://notes.leptoskit.app", computed.clone())
			.expect("attach trust score");

		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let addr = listener.local_addr().unwrap();
		let app = cloud_attestation_router(Arc::clone(&service));
		let server = tokio::spawn(async move {
			leptoskit_axum::axum::serve(listener, app).await.unwrap();
		});

		let client = reqwest::Client::new();
		let resp = client
			.get(format!("http://{addr}{WELL_KNOWN_TRUST_SCORE}"))
			.header(header::HOST, "notes.leptoskit.app")
			.send()
			.await
			.unwrap();
		assert_eq!(resp.status(), StatusCode::OK);
		assert_eq!(
			resp.headers()
				.get("x-leptoskit-witness-key")
				.and_then(|v| v.to_str().ok()),
			Some(service.key_id().as_str())
		);
		let report: TrustScoreReport = resp.json().await.unwrap();
		assert_eq!(report.authority, TrustAuthority::PlatformWitnessed);
		assert_eq!(report.score, computed.score);

		server.abort();
	}
}
