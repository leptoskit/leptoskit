//! Platform-witnessed verification types and explicit state machine for
//! `LeptosKit` Cloud deployments.
//!
//! Pure data and deterministic state-transition logic that compiles cleanly for
//! `wasm32-unknown-unknown` so the dashboard, CLI, control plane, and build
//! workers share one canonical model.

pub use leptoskit_config::CloudVerificationMode;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;

/// DSSE payload type for a signed `LeptosKit` Cloud witness attestation.
pub const CLOUD_ATTESTATION_PAYLOAD_TYPE: &str =
	"application/vnd.leptoskit.cloud-attestation.v1+json";

/// DSSE payload type for an in-toto SLSA v1 provenance statement.
pub const SLSA_PROVENANCE_PAYLOAD_TYPE: &str = "application/vnd.in-toto+json";

/// Current schema version of [`CloudAttestation`].
pub const CLOUD_ATTESTATION_VERSION: u32 = 1;

/// Upper bound on a serialized SLSA provenance DSSE envelope stored on a
/// `BuildServerOutput`.
pub const MAX_PROVENANCE_BYTES: usize = 64 * 1024;

/// Well-known path serving the cloud's latest signed Merkle transparency
/// checkpoint.
pub const WELL_KNOWN_TRANSPARENCY_CHECKPOINT: &str =
	"/.well-known/leptoskit/transparency/checkpoint.json";

/// Well-known path serving RFC 6962 consistency proofs (`?from=<old>&to=<new>`).
pub const WELL_KNOWN_TRANSPARENCY_CONSISTENCY: &str =
	"/.well-known/leptoskit/transparency/consistency";

/// Signed build provenance and deterministic web-asset root attached to a
/// verified build worker's `BuildServerOutput`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VerificationBundle {
	/// Verification tier requested for the build.
	pub mode: CloudVerificationMode,
	/// SHA-256 digest of the source archive (`sha256:<64 hex>`).
	pub source_archive_sha256: String,
	/// Built OCI image digest (`sha256:<64 hex>`).
	pub image_digest: String,
	/// Deterministic SHA-256 digest of the staged static web asset manifest,
	/// when the build offloaded static web assets.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub web_assets_root_sha256: Option<String>,
	/// DSSE-signed in-toto SLSA v1 provenance envelope as JSON.
	pub provenance_dsse_json: String,
	/// SHA-256 digest of `provenance_dsse_json` (`sha256:<64 hex>`).
	pub provenance_sha256: String,
	/// Lowercase hex Ed25519 verifying key that signed `provenance_dsse_json`.
	pub witness_key_id: String,
	/// Whether the builder verified bit-for-bit reproducibility across two
	/// isolated builds.
	#[serde(default)]
	pub reproducible_double_build: bool,
}

impl VerificationBundle {
	/// Validates digest formats, key ID syntax, and that `provenance_sha256`
	/// matches `provenance_dsse_json` before the control plane accepts it.
	///
	/// # Errors
	///
	/// Returns [`CloudVerifyError`] when any digest or field is malformed or
	/// inconsistent.
	pub fn validate(&self) -> Result<(), CloudVerifyError> {
		validate_sha256("source_archive_sha256", &self.source_archive_sha256)?;
		validate_sha256("image_digest", &self.image_digest)?;
		validate_sha256("provenance_sha256", &self.provenance_sha256)?;

		if let Some(root) = &self.web_assets_root_sha256 {
			validate_sha256("web_assets_root_sha256", root)?;
		}

		if !is_hex_len(&self.witness_key_id, 64) {
			return Err(CloudVerifyError::InvalidField {
				field: "witness_key_id",
				reason: "must be 64 lowercase hex characters".to_owned(),
			});
		}

		if self.provenance_dsse_json.is_empty()
			|| self.provenance_dsse_json.len() > MAX_PROVENANCE_BYTES
		{
			return Err(CloudVerifyError::InvalidField {
				field: "provenance_dsse_json",
				reason: format!(
					"must be between 1 and {MAX_PROVENANCE_BYTES} bytes, got {}",
					self.provenance_dsse_json.len()
				),
			});
		}

		let actual = sha256_prefixed(self.provenance_dsse_json.as_bytes());

		if actual != self.provenance_sha256 {
			return Err(CloudVerifyError::DigestMismatch {
				field: "provenance_sha256",
				expected: self.provenance_sha256.clone(),
				actual,
			});
		}

		Ok(())
	}
}

/// Summary of the Kubernetes `NetworkPolicy` egress policy enforced for a
/// witnessed deployment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CloudEgressSummary {
	/// Base egress mode (`"none"` or `"internet"`).
	pub egress: String,
	/// Explicit public CIDR allowlist enforced when non-empty.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub allowlist: Vec<String>,
}

/// Platform-witnessed DSSE payload served by the `LeptosKit` Cloud edge at
/// `/.well-known/leptoskit/cloud-attestation.json`.
///
/// Binds the live origin to the exact source archive hash, OCI image digest,
/// offloaded static asset root, Kubernetes `RuntimeClass`, egress policy, and
/// build provenance digest so an independent verifier or agent can confirm
/// what the cloud infrastructure is running without trusting the tenant app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CloudAttestation {
	/// Schema version (`1`).
	pub version: u32,
	/// Control plane / witness origin that signed this attestation.
	pub cloud_origin: String,
	/// Organisation slug owning the deployment.
	pub organization: String,
	/// Project slug owning the deployment.
	pub project: String,
	/// Environment slug receiving traffic.
	pub environment: String,
	/// Monotonic deployment number within the environment.
	pub deployment: u64,
	/// Public origin covered by this attestation (for example `https://notes.leptoskit.app`).
	pub origin: String,
	/// Verification isolation tier (`standard`, `witnessed`, `confidential`).
	pub mode: CloudVerificationMode,
	/// Canonical public GitHub repository URL, when declared.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub repository: Option<String>,
	/// Git commit SHA built by the platform, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub commit: Option<String>,
	/// SHA-256 digest of the source archive unpacked by the build worker.
	pub source_archive_sha256: String,
	/// Digest-pinned OCI image running in the environment (`sha256:<64 hex>`).
	pub image_digest: String,
	/// Deterministic SHA-256 digest of offloaded static web assets, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub web_assets_root_sha256: Option<String>,
	/// Kubernetes `RuntimeClass` pods run under (for example `gvisor`, `kata-cc-snp`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub runtime_class: Option<String>,
	/// Enforced outbound network policy summary.
	pub egress_policy: CloudEgressSummary,
	/// SHA-256 digest of the build worker's signed SLSA v1 provenance envelope.
	pub provenance_sha256: String,
	/// Whether the build worker confirmed bit-for-bit double-build reproducibility.
	pub reproducible_double_build: bool,
	/// Unix timestamp (seconds) when the witness signed this attestation.
	pub issued_at: u64,
	/// Unix timestamp (seconds) after which verifiers must reject this attestation.
	pub expires_at: u64,
}

impl CloudAttestation {
	/// Checks schema invariants, digest formats, and freshness against `now_unix`.
	///
	/// # Errors
	///
	/// Returns [`CloudVerifyError`] when any field is invalid or expired.
	pub fn validate(&self, now_unix: u64) -> Result<(), CloudVerifyError> {
		if self.version != CLOUD_ATTESTATION_VERSION {
			return Err(CloudVerifyError::InvalidField {
				field: "version",
				reason: format!(
					"expected version {CLOUD_ATTESTATION_VERSION}, got {}",
					self.version
				),
			});
		}

		for (field, value) in [
			("cloud_origin", self.cloud_origin.as_str()),
			("organization", self.organization.as_str()),
			("project", self.project.as_str()),
			("environment", self.environment.as_str()),
			("origin", self.origin.as_str()),
		] {
			if value.trim().is_empty() {
				return Err(CloudVerifyError::InvalidField {
					field,
					reason: "must not be empty".to_owned(),
				});
			}
		}

		if self.deployment == 0 {
			return Err(CloudVerifyError::InvalidField {
				field: "deployment",
				reason: "must be >= 1".to_owned(),
			});
		}

		validate_sha256("source_archive_sha256", &self.source_archive_sha256)?;
		validate_sha256("image_digest", &self.image_digest)?;
		validate_sha256("provenance_sha256", &self.provenance_sha256)?;

		if let Some(root) = &self.web_assets_root_sha256 {
			validate_sha256("web_assets_root_sha256", root)?;
		}

		if self.issued_at > self.expires_at {
			return Err(CloudVerifyError::InvalidField {
				field: "expires_at",
				reason: "must be >= issued_at".to_owned(),
			});
		}

		if now_unix > self.expires_at {
			return Err(CloudVerifyError::Expired {
				expires_at: self.expires_at,
				now_unix,
			});
		}

		Ok(())
	}
}

/// Explicit stages of a cloud deployment's verification lifecycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CloudVerificationStage {
	/// Initial state before any build or release evidence has been recorded.
	Idle,
	/// Source archive SHA-256 has been locked for this deployment.
	SourceArchived,
	/// Build worker signed SLSA provenance and produced an image digest.
	ProvenanceRecorded,
	/// Cluster release spec pinned the exact attested image digest and policy.
	ReleasePinned,
	/// Edge witness signed the `CloudAttestation` DSSE envelope.
	EdgeWitnessed,
	/// Signed attestation has been anchored into the append-only Merkle log.
	TransparencyAnchored,
	/// Terminal fail-closed state; no further progress is permitted.
	Failed,
}

/// Explicit event driving [`CloudVerificationMachine`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CloudVerificationEvent {
	/// Locks the unpacked source archive digest.
	RecordSourceArchive {
		/// `sha256:<64 lowercase hex>`.
		source_archive_sha256: String,
	},
	/// Records build worker SLSA provenance and output digests.
	RecordBuildProvenance {
		/// Built OCI image digest (`sha256:<64 lowercase hex>`).
		image_digest: String,
		/// SHA-256 digest of the signed SLSA provenance DSSE JSON.
		provenance_sha256: String,
		/// Optional deterministic web asset root digest.
		web_assets_root_sha256: Option<String>,
		/// Whether double-build reproducibility passed.
		reproducible: bool,
	},
	/// Verifies the release spec pins the exact same image digest that was built.
	PinRelease {
		/// Image digest pinned in the `ReleaseSpec`.
		image_digest: String,
		/// Optional Kubernetes `RuntimeClass`.
		runtime_class: Option<String>,
		/// Enforced egress CIDR allowlist.
		egress_allowlist: Vec<String>,
	},
	/// Records the signed edge witness attestation digest and key ID.
	SignEdgeWitness {
		/// SHA-256 digest of the serialized `CloudAttestation` DSSE envelope.
		attestation_sha256: String,
		/// Lowercase hex Ed25519 verifying key ID of the cloud witness.
		witness_key_id: String,
	},
	/// Records append-only Merkle transparency anchoring.
	AnchorTransparency {
		/// Tree size after appending the attestation.
		tree_size: u64,
		/// Zero-based leaf index of this attestation.
		leaf_index: u64,
		/// Lowercase hex root hash of the signed checkpoint.
		root_hex: String,
	},
	/// Forces transition into the terminal fail-closed [`CloudVerificationStage::Failed`] state.
	Fail {
		/// Human-readable reason for failure.
		reason: String,
	},
}

/// One observable state transition recorded by [`CloudVerificationMachine`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CloudVerificationTransition {
	/// Stage before applying the event.
	pub from: CloudVerificationStage,
	/// Stage after applying the event.
	pub to: CloudVerificationStage,
	/// Short event label.
	pub event: String,
	/// Unix timestamp (seconds) when the transition occurred.
	pub timestamp_unix: u64,
	/// Structured human-readable transition detail.
	pub detail: String,
}

/// Immutable snapshot of a [`CloudVerificationMachine`]'s state and audit log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CloudVerificationReport {
	/// Public origin being verified.
	pub origin: String,
	/// Deployment number within the environment.
	pub deployment: u64,
	/// Current lifecycle stage.
	pub stage: CloudVerificationStage,
	/// Recorded source archive digest, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source_archive_sha256: Option<String>,
	/// Recorded OCI image digest, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub image_digest: Option<String>,
	/// Recorded SLSA provenance digest, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub provenance_sha256: Option<String>,
	/// Recorded web asset root digest, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub web_assets_root_sha256: Option<String>,
	/// Signed edge attestation digest, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub attestation_sha256: Option<String>,
	/// Cloud witness key ID, if signed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub witness_key_id: Option<String>,
	/// Merkle transparency log leaf index, if anchored.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub transparency_leaf_index: Option<u64>,
	/// Merkle transparency tree size, if anchored.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub transparency_tree_size: Option<u64>,
	/// Terminal failure reason, when `stage == Failed`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub failure_reason: Option<String>,
	/// Complete ordered audit log of every attempted transition.
	pub transitions: Vec<CloudVerificationTransition>,
}

impl CloudVerificationReport {
	/// Whether verification completed every stage through transparency anchoring.
	#[must_use]
	pub const fn is_complete(&self) -> bool {
		matches!(self.stage, CloudVerificationStage::TransparencyAnchored)
	}
}

/// Errors produced by [`VerificationBundle`], [`CloudAttestation`], and
/// [`CloudVerificationMachine`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CloudVerifyError {
	/// A field failed format or range validation.
	#[error("invalid cloud verification field `{field}`: {reason}")]
	InvalidField {
		/// Field name.
		field: &'static str,
		/// Why validation failed.
		reason: String,
	},
	/// Two digests that must match diverged.
	#[error("cloud verification digest mismatch for `{field}`: expected {expected}, got {actual}")]
	DigestMismatch {
		/// Field name.
		field: &'static str,
		/// Expected digest.
		expected: String,
		/// Observed digest.
		actual: String,
	},
	/// The attestation has expired.
	#[error("cloud attestation expired at {expires_at} (now {now_unix})")]
	Expired {
		/// Attestation expiry timestamp.
		expires_at: u64,
		/// Current Unix timestamp.
		now_unix: u64,
	},
	/// An event violated the explicit fail-closed state machine order.
	#[error("invalid cloud verification transition `{event}` from `{from:?}`: {reason}")]
	InvalidTransition {
		/// Current stage when the invalid event arrived.
		from: CloudVerificationStage,
		/// Event name.
		event: &'static str,
		/// Why the transition was rejected.
		reason: String,
	},
}

/// Explicit fail-closed state machine tracking a `LeptosKit` Cloud release
/// from source archive hashing through SLSA provenance, digest pinning, edge
/// witness signing, and Merkle transparency anchoring.
#[derive(Clone, Debug)]
pub struct CloudVerificationMachine {
	origin: String,
	deployment: u64,
	stage: CloudVerificationStage,
	source_archive_sha256: Option<String>,
	image_digest: Option<String>,
	provenance_sha256: Option<String>,
	web_assets_root_sha256: Option<String>,
	attestation_sha256: Option<String>,
	witness_key_id: Option<String>,
	transparency_leaf_index: Option<u64>,
	transparency_tree_size: Option<u64>,
	failure_reason: Option<String>,
	transitions: Vec<CloudVerificationTransition>,
}

impl CloudVerificationMachine {
	/// Starts a new verification machine in [`CloudVerificationStage::Idle`].
	#[must_use]
	pub fn new(origin: impl Into<String>, deployment: u64) -> Self {
		Self {
			origin: origin.into(),
			deployment,
			stage: CloudVerificationStage::Idle,
			source_archive_sha256: None,
			image_digest: None,
			provenance_sha256: None,
			web_assets_root_sha256: None,
			attestation_sha256: None,
			witness_key_id: None,
			transparency_leaf_index: None,
			transparency_tree_size: None,
			failure_reason: None,
			transitions: Vec::new(),
		}
	}

	/// Current stage of the machine.
	#[must_use]
	pub const fn stage(&self) -> CloudVerificationStage {
		self.stage
	}

	/// Immutable audit report snapshot of the machine.
	#[must_use]
	pub fn report(&self) -> CloudVerificationReport {
		CloudVerificationReport {
			origin: self.origin.clone(),
			deployment: self.deployment,
			stage: self.stage,
			source_archive_sha256: self.source_archive_sha256.clone(),
			image_digest: self.image_digest.clone(),
			provenance_sha256: self.provenance_sha256.clone(),
			web_assets_root_sha256: self.web_assets_root_sha256.clone(),
			attestation_sha256: self.attestation_sha256.clone(),
			witness_key_id: self.witness_key_id.clone(),
			transparency_leaf_index: self.transparency_leaf_index,
			transparency_tree_size: self.transparency_tree_size,
			failure_reason: self.failure_reason.clone(),
			transitions: self.transitions.clone(),
		}
	}

	/// Applies one explicit event to the machine.
	///
	/// Any digest mismatch or invariant violation moves the machine into the
	/// terminal [`CloudVerificationStage::Failed`] state and returns an error.
	///
	/// # Errors
	///
	/// Returns [`CloudVerifyError`] when the event is out of order, malformed,
	/// or contradicts earlier evidence.
	pub fn apply(
		&mut self,
		event: CloudVerificationEvent,
		timestamp_unix: u64,
	) -> Result<CloudVerificationStage, CloudVerifyError> {
		if self.stage == CloudVerificationStage::Failed {
			return Err(CloudVerifyError::InvalidTransition {
				from: self.stage,
				event: event_name(&event),
				reason: "verification machine is already in terminal failed state".to_owned(),
			});
		}

		match event {
			CloudVerificationEvent::RecordSourceArchive {
				source_archive_sha256,
			} => self.on_source_archive(source_archive_sha256, timestamp_unix),
			CloudVerificationEvent::RecordBuildProvenance {
				image_digest,
				provenance_sha256,
				web_assets_root_sha256,
				reproducible,
			} => self.on_build_provenance(
				image_digest,
				provenance_sha256,
				web_assets_root_sha256,
				reproducible,
				timestamp_unix,
			),
			CloudVerificationEvent::PinRelease {
				image_digest,
				runtime_class,
				egress_allowlist,
			} => self.on_pin_release(
				&image_digest,
				runtime_class.as_deref(),
				&egress_allowlist,
				timestamp_unix,
			),
			CloudVerificationEvent::SignEdgeWitness {
				attestation_sha256,
				witness_key_id,
			} => self.on_sign_witness(attestation_sha256, witness_key_id, timestamp_unix),
			CloudVerificationEvent::AnchorTransparency {
				tree_size,
				leaf_index,
				root_hex,
			} => self.on_anchor_transparency(tree_size, leaf_index, &root_hex, timestamp_unix),
			CloudVerificationEvent::Fail { reason } => {
				self.enter_failed("fail", reason, timestamp_unix);
				Ok(self.stage)
			}
		}
	}

	fn on_source_archive(
		&mut self,
		source_archive_sha256: String,
		timestamp_unix: u64,
	) -> Result<CloudVerificationStage, CloudVerifyError> {
		self.expect_stage(CloudVerificationStage::Idle, "record_source_archive")?;

		if let Err(err) = validate_sha256("source_archive_sha256", &source_archive_sha256) {
			self.enter_failed("record_source_archive", err.to_string(), timestamp_unix);

			return Err(err);
		}

		let detail = format!("locked source archive {source_archive_sha256}");
		self.source_archive_sha256 = Some(source_archive_sha256);
		self.advance(
			CloudVerificationStage::SourceArchived,
			"record_source_archive",
			timestamp_unix,
			detail,
		);

		Ok(self.stage)
	}

	fn on_build_provenance(
		&mut self,
		image_digest: String,
		provenance_sha256: String,
		web_assets_root_sha256: Option<String>,
		reproducible: bool,
		timestamp_unix: u64,
	) -> Result<CloudVerificationStage, CloudVerifyError> {
		self.expect_stage(
			CloudVerificationStage::SourceArchived,
			"record_build_provenance",
		)?;

		if let Err(err) = validate_sha256("image_digest", &image_digest)
			.and_then(|()| validate_sha256("provenance_sha256", &provenance_sha256))
			.and_then(|()| {
				web_assets_root_sha256.as_deref().map_or(Ok(()), |root| {
					validate_sha256("web_assets_root_sha256", root)
				})
			}) {
			self.enter_failed("record_build_provenance", err.to_string(), timestamp_unix);

			return Err(err);
		}

		let detail = format!(
			"recorded provenance {provenance_sha256} for image {image_digest} (reproducible={reproducible})"
		);
		self.image_digest = Some(image_digest);
		self.provenance_sha256 = Some(provenance_sha256);
		self.web_assets_root_sha256 = web_assets_root_sha256;
		self.advance(
			CloudVerificationStage::ProvenanceRecorded,
			"record_build_provenance",
			timestamp_unix,
			detail,
		);

		Ok(self.stage)
	}

	fn on_pin_release(
		&mut self,
		image_digest: &str,
		runtime_class: Option<&str>,
		egress_allowlist: &[String],
		timestamp_unix: u64,
	) -> Result<CloudVerificationStage, CloudVerifyError> {
		self.expect_stage(CloudVerificationStage::ProvenanceRecorded, "pin_release")?;

		if let Err(err) = validate_sha256("image_digest", image_digest) {
			self.enter_failed("pin_release", err.to_string(), timestamp_unix);

			return Err(err);
		}

		let expected = self.image_digest.as_deref().unwrap_or_default();

		if image_digest != expected {
			let err = CloudVerifyError::DigestMismatch {
				field: "image_digest",
				expected: expected.to_owned(),
				actual: image_digest.to_owned(),
			};
			self.enter_failed("pin_release", err.to_string(), timestamp_unix);

			return Err(err);
		}

		let detail = format!(
			"pinned image {image_digest} (runtime_class={}, egress_cidrs={})",
			runtime_class.unwrap_or("default"),
			egress_allowlist.len()
		);
		self.advance(
			CloudVerificationStage::ReleasePinned,
			"pin_release",
			timestamp_unix,
			detail,
		);

		Ok(self.stage)
	}

	fn on_sign_witness(
		&mut self,
		attestation_sha256: String,
		witness_key_id: String,
		timestamp_unix: u64,
	) -> Result<CloudVerificationStage, CloudVerifyError> {
		self.expect_stage(CloudVerificationStage::ReleasePinned, "sign_edge_witness")?;

		if let Err(err) = validate_sha256("attestation_sha256", &attestation_sha256) {
			self.enter_failed("sign_edge_witness", err.to_string(), timestamp_unix);

			return Err(err);
		}

		if !is_hex_len(&witness_key_id, 64) {
			let err = CloudVerifyError::InvalidField {
				field: "witness_key_id",
				reason: "must be 64 lowercase hex characters".to_owned(),
			};
			self.enter_failed("sign_edge_witness", err.to_string(), timestamp_unix);

			return Err(err);
		}

		let detail = format!("signed attestation {attestation_sha256} with key {witness_key_id}");
		self.attestation_sha256 = Some(attestation_sha256);
		self.witness_key_id = Some(witness_key_id);
		self.advance(
			CloudVerificationStage::EdgeWitnessed,
			"sign_edge_witness",
			timestamp_unix,
			detail,
		);

		Ok(self.stage)
	}

	fn on_anchor_transparency(
		&mut self,
		tree_size: u64,
		leaf_index: u64,
		root_hex: &str,
		timestamp_unix: u64,
	) -> Result<CloudVerificationStage, CloudVerifyError> {
		self.expect_stage(CloudVerificationStage::EdgeWitnessed, "anchor_transparency")?;

		if tree_size == 0 || leaf_index >= tree_size {
			let err = CloudVerifyError::InvalidField {
				field: "leaf_index",
				reason: format!("leaf_index {leaf_index} must be < tree_size {tree_size}"),
			};
			self.enter_failed("anchor_transparency", err.to_string(), timestamp_unix);

			return Err(err);
		}

		if !is_hex_len(root_hex, 64) {
			let err = CloudVerifyError::InvalidField {
				field: "root_hex",
				reason: "must be 64 lowercase hex characters".to_owned(),
			};
			self.enter_failed("anchor_transparency", err.to_string(), timestamp_unix);

			return Err(err);
		}

		let detail = format!(
			"anchored leaf {leaf_index} in transparency tree size {tree_size} (root {root_hex})"
		);
		self.transparency_leaf_index = Some(leaf_index);
		self.transparency_tree_size = Some(tree_size);
		self.advance(
			CloudVerificationStage::TransparencyAnchored,
			"anchor_transparency",
			timestamp_unix,
			detail,
		);

		Ok(self.stage)
	}

	fn expect_stage(
		&self,
		expected: CloudVerificationStage,
		event: &'static str,
	) -> Result<(), CloudVerifyError> {
		if self.stage != expected {
			return Err(CloudVerifyError::InvalidTransition {
				from: self.stage,
				event,
				reason: format!("expected stage `{expected:?}`"),
			});
		}

		Ok(())
	}

	fn advance(
		&mut self,
		to: CloudVerificationStage,
		event: &str,
		timestamp_unix: u64,
		detail: String,
	) {
		let from = self.stage;
		self.stage = to;
		self.transitions.push(CloudVerificationTransition {
			from,
			to,
			event: event.to_owned(),
			timestamp_unix,
			detail,
		});
	}

	fn enter_failed(&mut self, event: &str, reason: String, timestamp_unix: u64) {
		let from = self.stage;
		self.stage = CloudVerificationStage::Failed;
		self.failure_reason = Some(reason.clone());
		self.transitions.push(CloudVerificationTransition {
			from,
			to: CloudVerificationStage::Failed,
			event: event.to_owned(),
			timestamp_unix,
			detail: reason,
		});
	}
}

/// Computes `sha256:<64 lowercase hex>` for `bytes`.
#[must_use]
pub fn sha256_prefixed(bytes: &[u8]) -> String {
	const HEX: &[u8; 16] = b"0123456789abcdef";
	let digest = sha2::Sha256::digest(bytes);
	let mut out = String::with_capacity(7 + 64);
	out.push_str("sha256:");

	for byte in digest {
		out.push(char::from(HEX[usize::from(byte >> 4)]));
		out.push(char::from(HEX[usize::from(byte & 0x0f)]));
	}

	out
}

fn validate_sha256(field: &'static str, value: &str) -> Result<(), CloudVerifyError> {
	let Some(hex_part) = value.strip_prefix("sha256:") else {
		return Err(CloudVerifyError::InvalidField {
			field,
			reason: "must start with `sha256:`".to_owned(),
		});
	};

	if !is_hex_len(hex_part, 64) {
		return Err(CloudVerifyError::InvalidField {
			field,
			reason: "must contain 64 lowercase hex characters after `sha256:`".to_owned(),
		});
	}

	Ok(())
}

fn is_hex_len(value: &str, len: usize) -> bool {
	value.len() == len
		&& value
			.bytes()
			.all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

const fn event_name(event: &CloudVerificationEvent) -> &'static str {
	match event {
		CloudVerificationEvent::RecordSourceArchive { .. } => "record_source_archive",
		CloudVerificationEvent::RecordBuildProvenance { .. } => "record_build_provenance",
		CloudVerificationEvent::PinRelease { .. } => "pin_release",
		CloudVerificationEvent::SignEdgeWitness { .. } => "sign_edge_witness",
		CloudVerificationEvent::AnchorTransparency { .. } => "anchor_transparency",
		CloudVerificationEvent::Fail { .. } => "fail",
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn digest(ch: char) -> String {
		format!("sha256:{}", ch.to_string().repeat(64))
	}

	#[test]
	fn machine_advances_through_every_stage_and_records_audit_trail() {
		let mut machine = CloudVerificationMachine::new("https://notes.leptoskit.app", 42);
		assert_eq!(machine.stage(), CloudVerificationStage::Idle);

		assert_eq!(
			machine
				.apply(
					CloudVerificationEvent::RecordSourceArchive {
						source_archive_sha256: digest('a'),
					},
					100
				)
				.unwrap(),
			CloudVerificationStage::SourceArchived
		);
		assert_eq!(
			machine
				.apply(
					CloudVerificationEvent::RecordBuildProvenance {
						image_digest: digest('b'),
						provenance_sha256: digest('c'),
						web_assets_root_sha256: Some(digest('d')),
						reproducible: true,
					},
					101
				)
				.unwrap(),
			CloudVerificationStage::ProvenanceRecorded
		);
		assert_eq!(
			machine
				.apply(
					CloudVerificationEvent::PinRelease {
						image_digest: digest('b'),
						runtime_class: Some("gvisor".to_owned()),
						egress_allowlist: vec!["203.0.113.0/24".to_owned()],
					},
					102
				)
				.unwrap(),
			CloudVerificationStage::ReleasePinned
		);
		assert_eq!(
			machine
				.apply(
					CloudVerificationEvent::SignEdgeWitness {
						attestation_sha256: digest('e'),
						witness_key_id: "f".repeat(64),
					},
					103
				)
				.unwrap(),
			CloudVerificationStage::EdgeWitnessed
		);
		assert_eq!(
			machine
				.apply(
					CloudVerificationEvent::AnchorTransparency {
						tree_size: 7,
						leaf_index: 6,
						root_hex: "1".repeat(64),
					},
					104
				)
				.unwrap(),
			CloudVerificationStage::TransparencyAnchored
		);

		let report = machine.report();
		assert!(report.is_complete());
		assert_eq!(report.transitions.len(), 5);
		assert_eq!(report.transparency_leaf_index, Some(6));
		assert_eq!(report.transparency_tree_size, Some(7));
		assert!(report.failure_reason.is_none());
	}

	#[test]
	fn machine_fails_closed_when_pinned_image_digest_diverges() {
		let mut machine = CloudVerificationMachine::new("https://notes.leptoskit.app", 1);
		machine
			.apply(
				CloudVerificationEvent::RecordSourceArchive {
					source_archive_sha256: digest('a'),
				},
				10,
			)
			.unwrap();
		machine
			.apply(
				CloudVerificationEvent::RecordBuildProvenance {
					image_digest: digest('b'),
					provenance_sha256: digest('c'),
					web_assets_root_sha256: None,
					reproducible: false,
				},
				11,
			)
			.unwrap();

		let err = machine
			.apply(
				CloudVerificationEvent::PinRelease {
					image_digest: digest('9'),
					runtime_class: None,
					egress_allowlist: Vec::new(),
				},
				12,
			)
			.unwrap_err();
		assert!(matches!(
			err,
			CloudVerifyError::DigestMismatch {
				field: "image_digest",
				..
			}
		));
		assert_eq!(machine.stage(), CloudVerificationStage::Failed);

		// Terminal failed state refuses any subsequent transition.
		let after = machine
			.apply(
				CloudVerificationEvent::SignEdgeWitness {
					attestation_sha256: digest('e'),
					witness_key_id: "f".repeat(64),
				},
				13,
			)
			.unwrap_err();
		assert!(matches!(
			after,
			CloudVerifyError::InvalidTransition {
				from: CloudVerificationStage::Failed,
				..
			}
		));
	}

	#[test]
	fn machine_rejects_out_of_order_events() {
		let mut machine = CloudVerificationMachine::new("https://notes.leptoskit.app", 1);
		let err = machine
			.apply(
				CloudVerificationEvent::SignEdgeWitness {
					attestation_sha256: digest('e'),
					witness_key_id: "f".repeat(64),
				},
				10,
			)
			.unwrap_err();
		assert!(matches!(
			err,
			CloudVerifyError::InvalidTransition {
				from: CloudVerificationStage::Idle,
				event: "sign_edge_witness",
				..
			}
		));
	}

	#[test]
	fn verification_bundle_checks_provenance_sha256() {
		let json =
			r#"{"payloadType":"application/vnd.in-toto+json","payload":"e30=","signatures":[]}"#;
		let mut bundle = VerificationBundle {
			mode: CloudVerificationMode::Witnessed,
			source_archive_sha256: digest('a'),
			image_digest: digest('b'),
			web_assets_root_sha256: Some(digest('c')),
			provenance_dsse_json: json.to_owned(),
			provenance_sha256: sha256_prefixed(json.as_bytes()),
			witness_key_id: "2".repeat(64),
			reproducible_double_build: true,
		};
		bundle.validate().expect("valid bundle");

		bundle.provenance_sha256 = digest('0');
		assert!(matches!(
			bundle.validate(),
			Err(CloudVerifyError::DigestMismatch {
				field: "provenance_sha256",
				..
			})
		));
	}

	#[test]
	fn cloud_attestation_rejects_expired_timestamps() {
		let attestation = CloudAttestation {
			version: CLOUD_ATTESTATION_VERSION,
			cloud_origin: "https://cloud.leptoskit.dev".to_owned(),
			organization: "acme".to_owned(),
			project: "notes".to_owned(),
			environment: "production".to_owned(),
			deployment: 5,
			origin: "https://notes.leptoskit.app".to_owned(),
			mode: CloudVerificationMode::Witnessed,
			repository: Some("https://github.com/acme/notes".to_owned()),
			commit: Some("a".repeat(40)),
			source_archive_sha256: digest('a'),
			image_digest: digest('b'),
			web_assets_root_sha256: Some(digest('c')),
			runtime_class: Some("gvisor".to_owned()),
			egress_policy: CloudEgressSummary {
				egress: "internet".to_owned(),
				allowlist: vec!["203.0.113.0/24".to_owned()],
			},
			provenance_sha256: digest('d'),
			reproducible_double_build: true,
			issued_at: 1000,
			expires_at: 2000,
		};
		attestation.validate(1500).expect("valid at 1500");
		assert!(matches!(
			attestation.validate(2001),
			Err(CloudVerifyError::Expired { .. })
		));
	}
}
