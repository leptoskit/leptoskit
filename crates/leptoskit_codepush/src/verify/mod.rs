//! Full-stack release verification primitives, DSSE envelopes, Merkle
//! transparency proofs, canonical asset/capability manifests, and explicit
//! observable verification state machines.
//!
//! Pure Rust and `wasm32`-compatible so the CLI, Axum servers, LeptosKit Cloud,
//! native/desktop hosts, and browser verifiers share one canonical protocol.

pub mod attestation;
pub mod guest;
pub mod manifest;
pub mod receipts;
pub mod state;
pub mod transparency;
pub mod trust_score;

pub use attestation::AttestationError;
pub use attestation::AttestationEvidence;
pub use attestation::AttestationPolicy;
pub use attestation::AttestedSessionEvent;
pub use attestation::AttestedSessionMachine;
pub use attestation::AttestedSessionReport;
pub use attestation::AttestedSessionStage;
pub use attestation::AttestedSessionTransition;
pub use attestation::HardwareMeasurement;
pub use attestation::RATLS_REPORT_DATA_DOMAIN;
pub use attestation::TeeKind;
pub use attestation::TlsChannelBinding;
pub use attestation::expected_ratls_report_data;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::Signature;
use ed25519_dalek::Signer as _;
use ed25519_dalek::SigningKey;
use ed25519_dalek::VerifyingKey;
use serde::Deserialize;
use serde::Serialize;

pub use guest::AllowedPluginsPolicy;
pub use guest::BrowserTransparencyInput;
pub use guest::BrowserVerificationInput;
pub use guest::BrowserVerificationReport;
pub use guest::BrowserVerifier;
pub use guest::DEPLOYMENT_POLICY_PAYLOAD_TYPE;
pub use guest::GuestEvent;
pub use guest::GuestStage;
pub use guest::GuestTransition;
pub use guest::GuestVerificationMachine;
pub use guest::GuestVerifyError;
pub use guest::HostVerificationStatus;
pub use manifest::CapabilityManifest;
pub use manifest::DeclaredEvent;
pub use manifest::FrontendAssetEntry;
pub use manifest::FrontendAssetManifest;
pub use manifest::hash_sha256_and_sri_sha384;
pub use manifest::sri_sha384;
pub use receipts::ReceiptError;
pub use receipts::ReceiptHeaders;
pub use receipts::ReceiptMachine;
pub use receipts::ReceiptReport;
pub use receipts::ReceiptRequestContext;
pub use receipts::ReceiptSignInput;
pub use receipts::ReceiptStage;
pub use receipts::ReceiptTransition;
pub use receipts::SignedReceiptHeaders;
pub use receipts::content_digest_sha256;
pub use receipts::request_binding_digest;
pub use receipts::sign_http_receipt;
pub use receipts::verify_content_digest;
pub use state::ClaimKind;
pub use state::ClaimMatrix;
pub use state::ClaimStatus;
pub use state::StateTransitionError;
pub use state::TransitionRecord;
pub use state::TrustLevel;
pub use state::VerificationEvent;
pub use state::VerificationMachine;
pub use state::VerificationReport;
pub use state::VerificationStage;
pub use transparency::ConsistencyProof;
pub use transparency::InclusionProof;
pub use transparency::MerkleLog;
pub use transparency::SignedCheckpoint;
pub use transparency::TransparencyError;
pub use transparency::TransparencyMonitor;
pub use transparency::TransparencyState;
pub use transparency::verify_consistency;
pub use transparency::verify_inclusion;
pub use trust_score::DeploymentAttestationInput;
pub use trust_score::DeploymentTarget;
pub use trust_score::MAX_TRUST_SCORE;
pub use trust_score::PillarId;
pub use trust_score::PillarScore;
pub use trust_score::RemoteScoreComparison;
pub use trust_score::RoutesHardeningInput;
pub use trust_score::ScoreFactor;
pub use trust_score::ScorePenalty;
pub use trust_score::SourceAuditInput;
pub use trust_score::SupplyChainInput;
pub use trust_score::TRUST_SCORE_FORMAT_VERSION;
pub use trust_score::TRUST_SCORE_KIND;
pub use trust_score::TRUST_SCORE_PAYLOAD_TYPE;
pub use trust_score::TrustAuthority;
pub use trust_score::TrustGrade;
pub use trust_score::TrustScoreError;
pub use trust_score::TrustScoreMachine;
pub use trust_score::TrustScoreReport;
pub use trust_score::TrustScoreStage;
pub use trust_score::TrustScoreTransition;
pub use trust_score::TrustTier;
pub use trust_score::UpgradeRecommendation;

/// Well-known path serving the signed deployment policy DSSE envelope.
pub const WELL_KNOWN_DEPLOYMENT: &str = "/.well-known/leptoskit/deployment.json";
/// Well-known path serving the canonical frontend asset manifest.
pub const WELL_KNOWN_ASSETS: &str = "/.well-known/leptoskit/assets.json";
/// Well-known path serving the declared privacy, tracking, and egress manifest.
pub const WELL_KNOWN_CAPABILITIES: &str = "/.well-known/leptoskit/capabilities.json";
/// Well-known path served by LeptosKit Cloud edge with its signed witness attestation.
pub const WELL_KNOWN_CLOUD_ATTESTATION: &str = "/.well-known/leptoskit/cloud-attestation.json";
/// Well-known path serving the signed transparency checkpoint and proofs.
pub const WELL_KNOWN_TRANSPARENCY: &str = "/.well-known/leptoskit/transparency.json";
/// Well-known path serving a deployable `TrustScoreReport` (always independently recomputed by external verifiers).
pub const WELL_KNOWN_TRUST_SCORE: &str = "/.well-known/leptoskit/trust-score.json";

/// Dead Simple Signing Envelope (in-toto / DSSE v1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DsseEnvelope {
	/// MIME payload type bound into the pre-authentication encoding.
	pub payload_type: String,
	/// Base64-encoded exact payload bytes.
	pub payload: String,
	/// One or more detached signatures over `DSSEv1` PAE bytes.
	pub signatures: Vec<DsseSignature>,
}

/// One detached signature inside a [`DsseEnvelope`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DsseSignature {
	/// Hex-encoded Ed25519 verifying key identifying the signer.
	pub keyid: String,
	/// Base64-encoded 64-byte Ed25519 signature.
	pub sig: String,
}

/// Errors produced when signing or verifying DSSE envelopes.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DsseError {
	/// Envelope JSON failed to parse.
	#[error("invalid DSSE envelope JSON: {0}")]
	InvalidJson(String),
	/// Envelope `payloadType` did not match the expected domain type.
	#[error("unexpected DSSE payload type: expected `{expected}`, got `{actual}`")]
	WrongPayloadType {
		/// Expected MIME payload type.
		expected: String,
		/// Payload type carried by the envelope.
		actual: String,
	},
	/// Base64 payload decoding failed.
	#[error("invalid base64 payload in DSSE envelope")]
	InvalidPayload,
	/// No trusted key verified any signature on the envelope.
	#[error("no DSSE signature verified against a trusted key")]
	UntrustedSignature,
}

/// Verified DSSE payload bytes and the signer key ID that authenticated them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedDsse {
	/// Exact authenticated payload bytes before any JSON deserialization.
	pub payload: Vec<u8>,
	/// Lowercase hex public key of the verifying signer.
	pub keyid: String,
}

/// Computes the DSSE v1 pre-authentication encoding (`PAE`) over `payload_type`
/// and `payload`.
#[must_use]
pub fn dsse_pae(payload_type: &str, payload: &[u8]) -> Vec<u8> {
	use std::io::Write as _;

	let mut encoded = Vec::with_capacity(32 + payload_type.len() + payload.len());
	let _ = write!(
		encoded,
		"DSSEv1 {} {payload_type} {} ",
		payload_type.len(),
		payload.len()
	);
	encoded.extend_from_slice(payload);
	encoded
}

/// Signs `payload` under `payload_type` into a [`DsseEnvelope`].
#[must_use]
pub fn sign_dsse(payload_type: &str, payload: &[u8], key: &SigningKey) -> DsseEnvelope {
	let message = dsse_pae(payload_type, payload);
	let signature = key.sign(&message);
	DsseEnvelope {
		payload_type: payload_type.to_owned(),
		payload: STANDARD.encode(payload),
		signatures: vec![DsseSignature {
			keyid: hex::encode(key.verifying_key().as_bytes()),
			sig: STANDARD.encode(signature.to_bytes()),
		}],
	}
}

/// Authenticates `envelope_bytes` against `trusted_keys` and `expected_type`
/// before returning the exact raw payload bytes.
pub fn verify_dsse(
	envelope_bytes: &[u8],
	expected_type: &str,
	trusted_keys: &[VerifyingKey],
) -> Result<VerifiedDsse, DsseError> {
	let envelope: DsseEnvelope = serde_json::from_slice(envelope_bytes)
		.map_err(|e| DsseError::InvalidJson(e.to_string()))?;

	if envelope.payload_type != expected_type {
		return Err(DsseError::WrongPayloadType {
			expected: expected_type.to_owned(),
			actual: envelope.payload_type,
		});
	}

	let payload = STANDARD
		.decode(&envelope.payload)
		.map_err(|_| DsseError::InvalidPayload)?;
	let message = dsse_pae(expected_type, &payload);

	let keyid = envelope
		.signatures
		.iter()
		.find_map(|entry| find_matching_key(entry, &message, trusted_keys))
		.ok_or(DsseError::UntrustedSignature)?;

	Ok(VerifiedDsse { payload, keyid })
}

fn find_matching_key(
	entry: &DsseSignature,
	message: &[u8],
	trusted_keys: &[VerifyingKey],
) -> Option<String> {
	let mut sig_buf = [0u8; 96];
	let decoded_len = STANDARD.decode_slice(&entry.sig, &mut sig_buf).ok()?;
	let sig_bytes: [u8; 64] = sig_buf[..decoded_len].try_into().ok()?;
	let signature = Signature::from_bytes(&sig_bytes);

	// Fast path: when multiple trusted keys are pinned and `keyid` carries a
	// 32-byte hex public key hint, check that key first before scanning all.
	let mut hinted_index = None;

	if trusted_keys.len() > 1 {
		let mut hint = [0u8; 32];

		if hex::decode_to_slice(&entry.keyid, &mut hint).is_ok()
			&& let Some(idx) = trusted_keys.iter().position(|key| key.as_bytes() == &hint)
		{
			if trusted_keys[idx].verify_strict(message, &signature).is_ok() {
				return Some(hex::encode(trusted_keys[idx].as_bytes()));
			}

			hinted_index = Some(idx);
		}
	}

	trusted_keys
		.iter()
		.enumerate()
		.filter(|(idx, _)| Some(*idx) != hinted_index)
		.find(|(_, key)| key.verify_strict(message, &signature).is_ok())
		.map(|(_, key)| hex::encode(key.as_bytes()))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn dsse_round_trip_and_domain_separation() {
		let key = SigningKey::from_bytes(&[7; 32]);
		let other = SigningKey::from_bytes(&[9; 32]);
		let payload = br#"{"hello":"world"}"#;
		let env = sign_dsse("application/vnd.leptoskit.test+json", payload, &key);
		let bytes = serde_json::to_vec(&env).unwrap();

		let verified = verify_dsse(
			&bytes,
			"application/vnd.leptoskit.test+json",
			&[key.verifying_key()],
		)
		.unwrap();
		assert_eq!(verified.payload, payload);
		assert_eq!(verified.keyid, hex::encode(key.verifying_key().as_bytes()));

		assert!(matches!(
			verify_dsse(
				&bytes,
				"application/vnd.leptoskit.other+json",
				&[key.verifying_key()]
			),
			Err(DsseError::WrongPayloadType { .. })
		));
		assert!(matches!(
			verify_dsse(
				&bytes,
				"application/vnd.leptoskit.test+json",
				&[other.verifying_key()]
			),
			Err(DsseError::UntrustedSignature)
		));
	}
}
