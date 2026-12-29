//! Confidential computing evidence models and fail-closed Attested TLS
//! (RA-TLS) session verification state machine.
//!
//! Pure Rust and `wasm32`-compatible. Enforces strict separation between
//! self-reported claims and hardware-rooted attestation: an
//! [`AttestedSessionMachine`] will NEVER reach [`AttestedSessionStage::Established`]
//! unless an external silicon quote verifier confirms the hardware certificate
//! chain against an independently pinned vendor root fingerprint AND binds the
//! fresh challenge nonce and active TLS session keys into hardware `report_data`.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;

use super::TrustLevel;

/// Domain separation prefix for canonical RA-TLS `report_data` hashing.
pub const RATLS_REPORT_DATA_DOMAIN: &[u8] = b"leptoskit-ratls-v1";

const MIN_NONCE_HEX_LEN: usize = 32;
const SHA256_HEX_LEN: usize = 64;
const SHA384_HEX_LEN: usize = 96;

/// Supported confidential computing hardware / runtime attestation backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeeKind {
	/// AMD SEV-SNP confidential virtual machine.
	AmdSevSnp,
	/// Intel Trust Domain Extensions (TDX).
	IntelTdx,
	/// AWS Nitro Enclave.
	AwsNitro,
	/// Edgeless Systems Contrast Confidential Containers.
	ContrastConfidentialContainer,
}

impl TeeKind {
	/// Stable lowercase identifier for policies and reports.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::AmdSevSnp => "amd_sev_snp",
			Self::IntelTdx => "intel_tdx",
			Self::AwsNitro => "aws_nitro",
			Self::ContrastConfidentialContainer => "contrast_confidential_container",
		}
	}

	/// Default Kubernetes `RuntimeClass` name for cluster-hosted TEE profiles.
	#[must_use]
	pub const fn default_runtime_class(self) -> Option<&'static str> {
		match self {
			Self::AmdSevSnp => Some("kata-cc-snp"),
			Self::IntelTdx => Some("kata-cc-tdx"),
			Self::AwsNitro => None,
			Self::ContrastConfidentialContainer => Some("contrast"),
		}
	}
}

/// Hardware launch measurement and TCB security state extracted from a TEE quote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareMeasurement {
	/// Attested launch measurement digest (64-char SHA-256 or 96-char SHA-384 hex).
	pub launch_digest_hex: String,
	/// Reported platform firmware / TCB version string.
	pub firmware_version: String,
	/// Monotonic security version number (TCB SVN / guest policy minimum).
	pub tcb_svn: u64,
	/// Whether hardware debug / inspection mode is enabled on the enclave.
	/// Production policies always reject `debug_enabled == true`.
	pub debug_enabled: bool,
	/// Whether simultaneous multithreading (SMT) is enabled, when reported.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub smt_enabled: Option<bool>,
	/// Additional platform PCRs or RTMRs (`index -> hex digest`).
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub extra_pcrs: BTreeMap<String, String>,
}

/// Verifier-owned attestation policy pinned independently of the remote server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttestationPolicy {
	/// Required confidential computing hardware / runtime stack.
	pub expected_tee: TeeKind,
	/// Canonical HTTPS origin being verified.
	pub expected_origin: String,
	/// Expected deployment name bound to this enclave identity.
	pub expected_deployment: String,
	/// Set of approved launch measurement digests (64 or 96 lowercase hex chars).
	pub allowed_launch_digests: BTreeSet<String>,
	/// Minimum acceptable TCB security version number (SVN).
	pub min_tcb_svn: u64,
	/// Maximum acceptable age of hardware attestation evidence in seconds.
	pub max_evidence_age_secs: u64,
	/// Independently pinned SHA-256 fingerprint of the vendor silicon root CA
	/// (AMD VCEK/ARK, Intel PCS, AWS Nitro Root, or Contrast Coordinator CA).
	///
	/// When `None`, [`AttestedSessionMachine`] refuses to establish a session
	/// and returns [`AttestationError::HardwareRootUnverified`] so unverified
	/// environments can never masquerade as hardware-attested.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub trusted_root_fingerprint_sha256: Option<String>,
}

/// Parsed hardware attestation evidence submitted by an enclave during an
/// Attested TLS handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttestationEvidence {
	/// TEE platform type that produced this quote.
	pub tee: TeeKind,
	/// Parsed hardware launch measurement and TCB fields.
	pub measurement: HardwareMeasurement,
	/// Fresh verifier challenge nonce echoed inside the signed quote.
	pub nonce_hex: String,
	/// Hardware-signed `report_data` (lowercase hex, 64 hex chars for SHA-256 binding).
	pub report_data_hex: String,
	/// Unix timestamp (seconds) when the quote / attestation token was minted.
	pub issued_at: u64,
	/// Whether an external silicon quote verifier cryptographically verified
	/// the hardware certificate chain up to a real vendor root.
	pub hardware_root_verified: bool,
	/// SHA-256 hex fingerprint of the verified vendor root CA, populated ONLY
	/// after real silicon chain verification succeeded.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub verified_root_fingerprint_sha256: Option<String>,
}

/// Cryptographic binding between the active TLS connection and hardware
/// `report_data`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsChannelBinding {
	/// SHA-256 hex digest of the TLS leaf certificate `SubjectPublicKeyInfo` (SPKI).
	pub leaf_spki_sha256: String,
	/// SHA-256 hex digest of the RFC 5705 / TLS 1.3 exported keying material (EKM).
	pub tls_exporter_sha256: String,
	/// Canonical expected `report_data` SHA-256 hex derived from nonce + SPKI + EKM.
	pub expected_report_data_hex: String,
}

/// Explicit stages of an [`AttestedSessionMachine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttestedSessionStage {
	/// Initial state before issuing a fresh challenge nonce.
	Disconnected,
	/// Verifier generated and sent a fresh high-entropy challenge nonce.
	NonceIssued,
	/// Hardware quote parsed, freshness + nonce + vendor silicon root verified,
	/// and debug mode confirmed disabled.
	QuoteParsed,
	/// Launch measurement and TCB SVN matched the pinned [`AttestationPolicy`].
	PolicyMatched,
	/// Active TLS leaf SPKI and TLS exporter key bound to hardware `report_data`.
	TlsKeyBound,
	/// Session established with verified hardware attestation (Level 3).
	Established,
	/// Terminal fail-closed state; no secrets may be sent over this connection.
	Failed,
}

/// Typed events driving [`AttestedSessionMachine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttestedSessionEvent {
	/// Records the fresh verifier challenge nonce (`>= 32` lowercase hex chars).
	IssueNonce {
		/// Lowercase hex nonce.
		nonce_hex: String,
	},
	/// Validates parsed hardware quote evidence, nonce, freshness, debug bit,
	/// and hardware silicon root verification.
	ParseEvidence {
		/// Parsed hardware attestation evidence.
		evidence: AttestationEvidence,
	},
	/// Checks launch measurement and TCB SVN against the pinned policy.
	MatchPolicy,
	/// Verifies the active TLS session's leaf SPKI and exporter key match
	/// the hardware-signed `report_data`.
	BindTlsChannel {
		/// SHA-256 hex of the TLS leaf SPKI.
		leaf_spki_sha256: String,
		/// SHA-256 hex of the TLS 1.3 exporter secret.
		tls_exporter_sha256: String,
	},
	/// Promotes the fully verified channel to [`AttestedSessionStage::Established`].
	Establish,
	/// Forces terminal [`AttestedSessionStage::Failed`].
	Fail {
		/// Human-readable failure reason.
		reason: String,
	},
}

/// One observable state transition emitted by [`AttestedSessionMachine`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttestedSessionTransition {
	/// Stage before applying the event.
	pub from: AttestedSessionStage,
	/// Stage after applying the event.
	pub to: AttestedSessionStage,
	/// Event label.
	pub event: String,
	/// Unix timestamp (seconds) when the transition occurred.
	pub timestamp_unix: u64,
	/// Audit detail.
	pub detail: String,
}

/// Immutable audit snapshot of an [`AttestedSessionMachine`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttestedSessionReport {
	/// Expected origin from policy.
	pub origin: String,
	/// Expected deployment name from policy.
	pub deployment: String,
	/// Expected TEE backend.
	pub tee: TeeKind,
	/// Current lifecycle stage.
	pub stage: AttestedSessionStage,
	/// Derived [`TrustLevel`]: `Level3HardwareAttested` ONLY when `stage == Established`.
	pub trust_level: TrustLevel,
	/// Verified launch measurement digest, once parsed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub launch_digest_hex: Option<String>,
	/// Verified TLS channel binding, once bound.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub channel_binding: Option<TlsChannelBinding>,
	/// Failure reason when `stage == Failed`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub failure_reason: Option<String>,
	/// Ordered audit trail of every state transition.
	pub transitions: Vec<AttestedSessionTransition>,
}

impl AttestedSessionReport {
	/// Whether the session is established and safe to release user credentials.
	#[must_use]
	pub const fn is_established(&self) -> bool {
		matches!(self.stage, AttestedSessionStage::Established)
	}
}

/// Errors produced by [`AttestedSessionMachine`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AttestationError {
	/// Transition arrived out of order or after terminal failure.
	#[error("invalid attested session transition `{event}` from `{from:?}`: {reason}")]
	InvalidTransition {
		/// Stage when event arrived.
		from: AttestedSessionStage,
		/// Event name.
		event: &'static str,
		/// Reason.
		reason: String,
	},
	/// Nonce or cryptographic field was malformed.
	#[error("invalid attestation field `{field}`: {reason}")]
	InvalidField {
		/// Field name.
		field: &'static str,
		/// Explanation.
		reason: String,
	},
	/// Hardware silicon certificate chain was not verified against a pinned root.
	#[error("hardware attestation root unverified: {0}")]
	HardwareRootUnverified(String),
	/// Enclave was launched with hardware debug mode enabled.
	#[error("enclave debug mode is enabled and strictly forbidden")]
	DebugModeForbidden,
	/// Evidence TEE backend did not match policy.
	#[error("TEE kind mismatch: expected {expected:?}, got {actual:?}")]
	TeeMismatch {
		/// Expected TEE.
		expected: TeeKind,
		/// Reported TEE.
		actual: TeeKind,
	},
	/// Nonce echoed in evidence did not match verifier's fresh challenge.
	#[error("attestation nonce mismatch or replay detected")]
	NonceMismatch,
	/// Evidence timestamp exceeded `max_evidence_age_secs` or lay in the future.
	#[error("attestation evidence is stale or outside freshness window")]
	EvidenceStale,
	/// Launch measurement or TCB SVN did not satisfy policy.
	#[error("attestation policy mismatch: {0}")]
	PolicyMismatch(String),
	/// Active TLS session keys did not match hardware-signed `report_data`.
	#[error("TLS channel binding mismatch against hardware report_data (possible MITM/relay)")]
	ChannelBindingMismatch,
}

/// Computes the canonical SHA-256 hex `report_data` binding a verifier
/// challenge nonce, TLS leaf certificate SPKI digest, and TLS exporter key.
#[must_use]
pub fn expected_ratls_report_data(
	nonce_hex: &str,
	leaf_spki_sha256: &str,
	tls_exporter_sha256: &str,
) -> String {
	let mut hasher = Sha256::new();
	hasher.update(RATLS_REPORT_DATA_DOMAIN);
	hasher.update([0]);
	hasher.update(nonce_hex.as_bytes());
	hasher.update([0]);
	hasher.update(leaf_spki_sha256.as_bytes());
	hasher.update([0]);
	hasher.update(tls_exporter_sha256.as_bytes());
	hex::encode(hasher.finalize())
}

/// Explicit fail-closed state machine governing Attested TLS (RA-TLS) session
/// establishment against a confidential computing workload.
#[derive(Debug, Clone)]
pub struct AttestedSessionMachine {
	policy: AttestationPolicy,
	stage: AttestedSessionStage,
	nonce_hex: Option<String>,
	evidence: Option<AttestationEvidence>,
	channel_binding: Option<TlsChannelBinding>,
	failure_reason: Option<String>,
	transitions: Vec<AttestedSessionTransition>,
}

impl AttestedSessionMachine {
	/// Starts a new RA-TLS session verifier in [`AttestedSessionStage::Disconnected`].
	#[must_use]
	pub const fn new(policy: AttestationPolicy) -> Self {
		Self {
			policy,
			stage: AttestedSessionStage::Disconnected,
			nonce_hex: None,
			evidence: None,
			channel_binding: None,
			failure_reason: None,
			transitions: Vec::new(),
		}
	}

	/// Current lifecycle stage.
	#[must_use]
	pub const fn stage(&self) -> AttestedSessionStage {
		self.stage
	}

	/// Immutable audit snapshot of the session state machine.
	#[must_use]
	pub fn report(&self) -> AttestedSessionReport {
		let trust_level = if self.stage == AttestedSessionStage::Established {
			TrustLevel::Level3HardwareAttested
		} else {
			TrustLevel::Level0Unverified
		};

		AttestedSessionReport {
			origin: self.policy.expected_origin.clone(),
			deployment: self.policy.expected_deployment.clone(),
			tee: self.policy.expected_tee,
			stage: self.stage,
			trust_level,
			launch_digest_hex: self
				.evidence
				.as_ref()
				.map(|ev| ev.measurement.launch_digest_hex.clone()),
			channel_binding: self.channel_binding.clone(),
			failure_reason: self.failure_reason.clone(),
			transitions: self.transitions.clone(),
		}
	}

	/// Applies one explicit event to the session state machine.
	///
	/// Any security violation transitions immediately to terminal
	/// [`AttestedSessionStage::Failed`] and returns an [`AttestationError`].
	///
	/// # Errors
	///
	/// Returns [`AttestationError`] on invalid order, unverified silicon root,
	/// debug mode, stale/replayed evidence, policy mismatch, or TLS binding
	/// mismatch.
	pub fn apply(
		&mut self,
		event: AttestedSessionEvent,
		timestamp_unix: u64,
	) -> Result<AttestedSessionStage, AttestationError> {
		if self.stage == AttestedSessionStage::Failed {
			return Err(AttestationError::InvalidTransition {
				from: self.stage,
				event: session_event_name(&event),
				reason: "attested session machine is in terminal failed state".to_owned(),
			});
		}

		match event {
			AttestedSessionEvent::IssueNonce { nonce_hex } => {
				self.on_issue_nonce(nonce_hex, timestamp_unix)
			}
			AttestedSessionEvent::ParseEvidence { evidence } => {
				self.on_parse_evidence(evidence, timestamp_unix)
			}
			AttestedSessionEvent::MatchPolicy => self.on_match_policy(timestamp_unix),
			AttestedSessionEvent::BindTlsChannel {
				leaf_spki_sha256,
				tls_exporter_sha256,
			} => self.on_bind_tls_channel(&leaf_spki_sha256, &tls_exporter_sha256, timestamp_unix),
			AttestedSessionEvent::Establish => self.on_establish(timestamp_unix),
			AttestedSessionEvent::Fail { reason } => {
				self.enter_failed("fail", reason, timestamp_unix);
				Ok(self.stage)
			}
		}
	}

	fn on_issue_nonce(
		&mut self,
		nonce_hex: String,
		timestamp_unix: u64,
	) -> Result<AttestedSessionStage, AttestationError> {
		self.expect_stage(AttestedSessionStage::Disconnected, "issue_nonce")?;

		if nonce_hex.len() < MIN_NONCE_HEX_LEN || !is_lower_hex(&nonce_hex) {
			let err = AttestationError::InvalidField {
				field: "nonce_hex",
				reason: format!("must be at least {MIN_NONCE_HEX_LEN} lowercase hex characters"),
			};
			self.enter_failed("issue_nonce", err.to_string(), timestamp_unix);

			return Err(err);
		}

		self.nonce_hex = Some(nonce_hex);
		self.advance(
			AttestedSessionStage::NonceIssued,
			"issue_nonce",
			timestamp_unix,
			"issued fresh RA-TLS challenge nonce".to_owned(),
		);

		Ok(self.stage)
	}

	fn on_parse_evidence(
		&mut self,
		evidence: AttestationEvidence,
		timestamp_unix: u64,
	) -> Result<AttestedSessionStage, AttestationError> {
		self.expect_stage(AttestedSessionStage::NonceIssued, "parse_evidence")?;

		if let Err(err) = self.validate_evidence(&evidence, timestamp_unix) {
			self.enter_failed("parse_evidence", err.to_string(), timestamp_unix);

			return Err(err);
		}

		let detail = format!(
			"verified {} hardware root and parsed launch digest {}",
			evidence.tee.as_str(),
			evidence.measurement.launch_digest_hex
		);
		self.evidence = Some(evidence);
		self.advance(
			AttestedSessionStage::QuoteParsed,
			"parse_evidence",
			timestamp_unix,
			detail,
		);

		Ok(self.stage)
	}

	/// Validates hardware evidence invariants: TEE kind, silicon root
	/// verification against pinned fingerprint, non-debug launch, fresh
	/// timestamp, echoed challenge nonce, and digest syntax.
	fn validate_evidence(
		&self,
		evidence: &AttestationEvidence,
		timestamp_unix: u64,
	) -> Result<(), AttestationError> {
		if evidence.tee != self.policy.expected_tee {
			return Err(AttestationError::TeeMismatch {
				expected: self.policy.expected_tee,
				actual: evidence.tee,
			});
		}

		let Some(expected_root) = self.policy.trusted_root_fingerprint_sha256.as_deref() else {
			return Err(AttestationError::HardwareRootUnverified(
				"policy pins no vendor silicon root CA fingerprint; mock or self-reported quotes \
				 are refused"
					.to_owned(),
			));
		};

		if !evidence.hardware_root_verified
			|| evidence.verified_root_fingerprint_sha256.as_deref() != Some(expected_root)
		{
			return Err(AttestationError::HardwareRootUnverified(
				"silicon certificate chain was not verified against the pinned vendor root CA"
					.to_owned(),
			));
		}

		if evidence.measurement.debug_enabled {
			return Err(AttestationError::DebugModeForbidden);
		}

		if self.nonce_hex.as_deref() != Some(evidence.nonce_hex.as_str()) {
			return Err(AttestationError::NonceMismatch);
		}

		let too_old =
			timestamp_unix.saturating_sub(evidence.issued_at) > self.policy.max_evidence_age_secs;
		let too_future = evidence.issued_at > timestamp_unix.saturating_add(60);

		if too_old || too_future {
			return Err(AttestationError::EvidenceStale);
		}

		let digest_len = evidence.measurement.launch_digest_hex.len();

		if !matches!(digest_len, SHA256_HEX_LEN | SHA384_HEX_LEN)
			|| !is_lower_hex(&evidence.measurement.launch_digest_hex)
		{
			return Err(AttestationError::InvalidField {
				field: "launch_digest_hex",
				reason: "must be 64 (SHA-256) or 96 (SHA-384) lowercase hex characters".to_owned(),
			});
		}

		if evidence.report_data_hex.len() != SHA256_HEX_LEN
			|| !is_lower_hex(&evidence.report_data_hex)
		{
			return Err(AttestationError::InvalidField {
				field: "report_data_hex",
				reason: "must be 64 lowercase hex characters".to_owned(),
			});
		}

		Ok(())
	}

	fn on_match_policy(
		&mut self,
		timestamp_unix: u64,
	) -> Result<AttestedSessionStage, AttestationError> {
		self.expect_stage(AttestedSessionStage::QuoteParsed, "match_policy")?;
		let evidence =
			self.evidence
				.as_ref()
				.ok_or_else(|| AttestationError::InvalidTransition {
					from: self.stage,
					event: "match_policy",
					reason: "no parsed evidence present".to_owned(),
				})?;

		if !self
			.policy
			.allowed_launch_digests
			.contains(&evidence.measurement.launch_digest_hex)
		{
			let err = AttestationError::PolicyMismatch(format!(
				"launch digest `{}` is not in the approved policy allowlist",
				evidence.measurement.launch_digest_hex
			));
			self.enter_failed("match_policy", err.to_string(), timestamp_unix);

			return Err(err);
		}

		if evidence.measurement.tcb_svn < self.policy.min_tcb_svn {
			let err = AttestationError::PolicyMismatch(format!(
				"TCB SVN {} is below required minimum {}",
				evidence.measurement.tcb_svn, self.policy.min_tcb_svn
			));
			self.enter_failed("match_policy", err.to_string(), timestamp_unix);

			return Err(err);
		}

		let detail = format!(
			"matched launch digest and TCB SVN {} >= {}",
			evidence.measurement.tcb_svn, self.policy.min_tcb_svn
		);
		self.advance(
			AttestedSessionStage::PolicyMatched,
			"match_policy",
			timestamp_unix,
			detail,
		);

		Ok(self.stage)
	}

	fn on_bind_tls_channel(
		&mut self,
		leaf_spki_sha256: &str,
		tls_exporter_sha256: &str,
		timestamp_unix: u64,
	) -> Result<AttestedSessionStage, AttestationError> {
		self.expect_stage(AttestedSessionStage::PolicyMatched, "bind_tls_channel")?;

		if leaf_spki_sha256.len() != SHA256_HEX_LEN || !is_lower_hex(leaf_spki_sha256) {
			let err = AttestationError::InvalidField {
				field: "leaf_spki_sha256",
				reason: "must be 64 lowercase hex characters".to_owned(),
			};
			self.enter_failed("bind_tls_channel", err.to_string(), timestamp_unix);

			return Err(err);
		}

		if tls_exporter_sha256.len() != SHA256_HEX_LEN || !is_lower_hex(tls_exporter_sha256) {
			let err = AttestationError::InvalidField {
				field: "tls_exporter_sha256",
				reason: "must be 64 lowercase hex characters".to_owned(),
			};
			self.enter_failed("bind_tls_channel", err.to_string(), timestamp_unix);

			return Err(err);
		}

		let nonce = self.nonce_hex.as_deref().unwrap_or_default();
		let expected = expected_ratls_report_data(nonce, leaf_spki_sha256, tls_exporter_sha256);
		let actual = self
			.evidence
			.as_ref()
			.map(|ev| ev.report_data_hex.as_str())
			.unwrap_or_default();

		if actual != expected {
			let err = AttestationError::ChannelBindingMismatch;
			self.enter_failed("bind_tls_channel", err.to_string(), timestamp_unix);

			return Err(err);
		}

		self.channel_binding = Some(TlsChannelBinding {
			leaf_spki_sha256: leaf_spki_sha256.to_owned(),
			tls_exporter_sha256: tls_exporter_sha256.to_owned(),
			expected_report_data_hex: expected,
		});
		self.advance(
			AttestedSessionStage::TlsKeyBound,
			"bind_tls_channel",
			timestamp_unix,
			"bound active TLS SPKI and exporter key to hardware report_data".to_owned(),
		);

		Ok(self.stage)
	}

	fn on_establish(
		&mut self,
		timestamp_unix: u64,
	) -> Result<AttestedSessionStage, AttestationError> {
		self.expect_stage(AttestedSessionStage::TlsKeyBound, "establish")?;
		self.advance(
			AttestedSessionStage::Established,
			"establish",
			timestamp_unix,
			format!(
				"established hardware-attested session for {}",
				self.policy.expected_origin
			),
		);

		Ok(self.stage)
	}

	fn expect_stage(
		&self,
		expected: AttestedSessionStage,
		event: &'static str,
	) -> Result<(), AttestationError> {
		if self.stage != expected {
			return Err(AttestationError::InvalidTransition {
				from: self.stage,
				event,
				reason: format!("expected stage `{expected:?}`"),
			});
		}

		Ok(())
	}

	fn advance(
		&mut self,
		to: AttestedSessionStage,
		event: &str,
		timestamp_unix: u64,
		detail: String,
	) {
		let from = self.stage;
		self.stage = to;
		self.transitions.push(AttestedSessionTransition {
			from,
			to,
			event: event.to_owned(),
			timestamp_unix,
			detail,
		});
	}

	fn enter_failed(&mut self, event: &str, reason: String, timestamp_unix: u64) {
		let from = self.stage;
		self.stage = AttestedSessionStage::Failed;
		self.failure_reason = Some(reason.clone());
		self.transitions.push(AttestedSessionTransition {
			from,
			to: AttestedSessionStage::Failed,
			event: event.to_owned(),
			timestamp_unix,
			detail: reason,
		});
	}
}

fn is_lower_hex(value: &str) -> bool {
	value
		.bytes()
		.all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

const fn session_event_name(event: &AttestedSessionEvent) -> &'static str {
	match event {
		AttestedSessionEvent::IssueNonce { .. } => "issue_nonce",
		AttestedSessionEvent::ParseEvidence { .. } => "parse_evidence",
		AttestedSessionEvent::MatchPolicy => "match_policy",
		AttestedSessionEvent::BindTlsChannel { .. } => "bind_tls_channel",
		AttestedSessionEvent::Establish => "establish",
		AttestedSessionEvent::Fail { .. } => "fail",
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn sample_policy(tee: TeeKind) -> AttestationPolicy {
		AttestationPolicy {
			expected_tee: tee,
			expected_origin: "https://vault.example.com".to_owned(),
			expected_deployment: "production".to_owned(),
			allowed_launch_digests: BTreeSet::from(["a".repeat(96)]),
			min_tcb_svn: 5,
			max_evidence_age_secs: 300,
			trusted_root_fingerprint_sha256: Some("f".repeat(64)),
		}
	}

	fn valid_evidence(tee: TeeKind, nonce: &str, spki: &str, ekm: &str) -> AttestationEvidence {
		AttestationEvidence {
			tee,
			measurement: HardwareMeasurement {
				launch_digest_hex: "a".repeat(96),
				firmware_version: "1.55.0".to_owned(),
				tcb_svn: 7,
				debug_enabled: false,
				smt_enabled: Some(false),
				extra_pcrs: BTreeMap::new(),
			},
			nonce_hex: nonce.to_owned(),
			report_data_hex: expected_ratls_report_data(nonce, spki, ekm),
			issued_at: 1_700_000_000,
			hardware_root_verified: true,
			verified_root_fingerprint_sha256: Some("f".repeat(64)),
		}
	}

	#[test]
	fn attested_session_establishes_for_all_supported_tees() {
		let nonce = "1".repeat(32);
		let spki = "2".repeat(64);
		let ekm = "3".repeat(64);

		for tee in [
			TeeKind::AmdSevSnp,
			TeeKind::IntelTdx,
			TeeKind::AwsNitro,
			TeeKind::ContrastConfidentialContainer,
		] {
			let mut machine = AttestedSessionMachine::new(sample_policy(tee));
			machine
				.apply(
					AttestedSessionEvent::IssueNonce {
						nonce_hex: nonce.clone(),
					},
					1_700_000_010,
				)
				.unwrap();
			machine
				.apply(
					AttestedSessionEvent::ParseEvidence {
						evidence: valid_evidence(tee, &nonce, &spki, &ekm),
					},
					1_700_000_015,
				)
				.unwrap();
			machine
				.apply(AttestedSessionEvent::MatchPolicy, 1_700_000_016)
				.unwrap();
			machine
				.apply(
					AttestedSessionEvent::BindTlsChannel {
						leaf_spki_sha256: spki.clone(),
						tls_exporter_sha256: ekm.clone(),
					},
					1_700_000_017,
				)
				.unwrap();
			machine
				.apply(AttestedSessionEvent::Establish, 1_700_000_018)
				.unwrap();

			let report = machine.report();
			assert!(report.is_established());
			assert_eq!(report.trust_level, TrustLevel::Level3HardwareAttested);
			assert_eq!(report.transitions.len(), 5);
		}
	}

	#[test]
	fn refuses_unverified_hardware_root_debug_mode_stale_replay_and_mitm_relay() {
		let nonce = "1".repeat(32);
		let spki = "2".repeat(64);
		let ekm = "3".repeat(64);

		// 1. Missing trusted root fingerprint refuses to fake attestation
		let mut no_root_policy = sample_policy(TeeKind::AmdSevSnp);
		no_root_policy.trusted_root_fingerprint_sha256 = None;
		let mut m = AttestedSessionMachine::new(no_root_policy);
		m.apply(
			AttestedSessionEvent::IssueNonce {
				nonce_hex: nonce.clone(),
			},
			1_700_000_010,
		)
		.unwrap();
		assert!(matches!(
			m.apply(
				AttestedSessionEvent::ParseEvidence {
					evidence: valid_evidence(TeeKind::AmdSevSnp, &nonce, &spki, &ekm),
				},
				1_700_000_015,
			),
			Err(AttestationError::HardwareRootUnverified(_))
		));
		assert_eq!(m.stage(), AttestedSessionStage::Failed);

		// 2. hardware_root_verified = false fails closed
		let mut unverified_ev = valid_evidence(TeeKind::IntelTdx, &nonce, &spki, &ekm);
		unverified_ev.hardware_root_verified = false;
		let mut m2 = AttestedSessionMachine::new(sample_policy(TeeKind::IntelTdx));
		m2.apply(
			AttestedSessionEvent::IssueNonce {
				nonce_hex: nonce.clone(),
			},
			1_700_000_010,
		)
		.unwrap();
		assert!(matches!(
			m2.apply(
				AttestedSessionEvent::ParseEvidence {
					evidence: unverified_ev,
				},
				1_700_000_015,
			),
			Err(AttestationError::HardwareRootUnverified(_))
		));

		// 3. Debug mode enabled fails closed
		let mut debug_ev = valid_evidence(TeeKind::AmdSevSnp, &nonce, &spki, &ekm);
		debug_ev.measurement.debug_enabled = true;
		let mut m3 = AttestedSessionMachine::new(sample_policy(TeeKind::AmdSevSnp));
		m3.apply(
			AttestedSessionEvent::IssueNonce {
				nonce_hex: nonce.clone(),
			},
			1_700_000_010,
		)
		.unwrap();
		assert_eq!(
			m3.apply(
				AttestedSessionEvent::ParseEvidence { evidence: debug_ev },
				1_700_000_015,
			),
			Err(AttestationError::DebugModeForbidden)
		);

		// 4. Relayed/MITM TLS gateway leaf key fails channel binding
		let mut m4 =
			AttestedSessionMachine::new(sample_policy(TeeKind::ContrastConfidentialContainer));
		m4.apply(
			AttestedSessionEvent::IssueNonce {
				nonce_hex: nonce.clone(),
			},
			1_700_000_010,
		)
		.unwrap();
		m4.apply(
			AttestedSessionEvent::ParseEvidence {
				evidence: valid_evidence(
					TeeKind::ContrastConfidentialContainer,
					&nonce,
					&spki,
					&ekm,
				),
			},
			1_700_000_015,
		)
		.unwrap();
		m4.apply(AttestedSessionEvent::MatchPolicy, 1_700_000_016)
			.unwrap();
		assert_eq!(
			m4.apply(
				AttestedSessionEvent::BindTlsChannel {
					leaf_spki_sha256: "9".repeat(64),
					tls_exporter_sha256: ekm,
				},
				1_700_000_017,
			),
			Err(AttestationError::ChannelBindingMismatch)
		);
		assert!(!m4.report().is_established());
		assert_eq!(m4.report().trust_level, TrustLevel::Level0Unverified);
	}
}
