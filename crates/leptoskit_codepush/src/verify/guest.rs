//! Enforced native/desktop guest verification state machine, host-owned
//! plugin capability policies, immutable verification status models, and the
//! `wasm32`-compatible independent browser verifier engine.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use ed25519_dalek::VerifyingKey;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;

use super::ClaimKind;
use super::FrontendAssetManifest;
use super::InclusionProof;
use super::SignedCheckpoint;
use super::TrustLevel;
use super::VerificationEvent;
use super::VerificationMachine;
use super::VerificationReport;
use super::hash_sha256_and_sri_sha384;
use super::transparency::verify_inclusion;
use super::verify_dsse;

/// DSSE payload type for deployment policies verified by [`BrowserVerifier`].
pub const DEPLOYMENT_POLICY_PAYLOAD_TYPE: &str = "application/vnd.leptoskit.deployment-policy+json";

const SHA256_HEX_LEN: usize = 64;
const COMMIT_HEX_LEN: usize = 40;
const KEY_HEX_LEN: usize = 64;

/// Host-owned plugin capability allowlist enforced outside the Wasm guest.
///
/// An enforced desktop or mobile host constructs this policy from its own
/// signed host configuration and preserves it across guest code-push updates so
/// a guest module can never widen its own native capabilities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowedPluginsPolicy {
	/// Permitted bridge plugin names (for example `"http"`, `"store"`).
	pub allowed_plugins: BTreeSet<String>,
	/// Optional per-plugin method allowlist (`plugin_name -> set of method IDs`).
	/// When a plugin has an entry here, only listed method IDs may be invoked.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub allowed_methods: BTreeMap<String, BTreeSet<u32>>,
}

impl AllowedPluginsPolicy {
	/// Deny-all policy: refuses every plugin until explicitly granted.
	#[must_use]
	pub const fn deny_all() -> Self {
		Self {
			allowed_plugins: BTreeSet::new(),
			allowed_methods: BTreeMap::new(),
		}
	}

	/// Creates a policy permitting exactly the named plugins.
	#[must_use]
	pub fn from_plugins<I, S>(plugins: I) -> Self
	where
		I: IntoIterator<Item = S>,
		S: Into<String>,
	{
		Self {
			allowed_plugins: plugins.into_iter().map(Into::into).collect(),
			allowed_methods: BTreeMap::new(),
		}
	}

	/// Grants access to `plugin` (builder style).
	#[must_use]
	pub fn with_plugin(mut self, plugin: impl Into<String>) -> Self {
		self.allowed_plugins.insert(plugin.into());
		self
	}

	/// Restricts `plugin` to only the specified `methods` (builder style).
	#[must_use]
	pub fn with_methods<I>(mut self, plugin: impl Into<String>, methods: I) -> Self
	where
		I: IntoIterator<Item = u32>,
	{
		let name = plugin.into();
		self.allowed_plugins.insert(name.clone());
		self.allowed_methods
			.insert(name, methods.into_iter().collect());
		self
	}

	/// Whether `plugin` is permitted to be resolved by the guest.
	#[must_use]
	pub fn allows_plugin(&self, plugin: &str) -> bool {
		self.allowed_plugins.contains(plugin)
	}

	/// Whether `(plugin, method_id)` is permitted to be submitted by the guest.
	#[must_use]
	pub fn allows_method(&self, plugin: &str, method_id: u32) -> bool {
		if !self.allows_plugin(plugin) {
			return false;
		}

		self.allowed_methods
			.get(plugin)
			.is_none_or(|methods| methods.contains(&method_id))
	}
}

/// Immutable host-owned verification status rendered in native host chrome
/// outside the guest UI tree.
///
/// Guest Wasm code has no API to construct or mutate this value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum HostVerificationStatus {
	/// Guest has not yet completed host-enforced verification.
	Unverified,
	/// Guest passed bundle hashing, publisher signature, independent source
	/// provenance approvals, and host capability policy binding.
	Verified {
		/// Canonical public GitHub repository URL.
		repository: String,
		/// Full 40-character lowercase Git commit SHA.
		commit: String,
		/// SHA-256 hex digest of the active guest bundle.
		bundle_sha256: String,
		/// Distinct independent reviewer signatures verified (excluding publisher).
		approver_count: usize,
		/// Number of plugins permitted under the host's [`AllowedPluginsPolicy`].
		allowed_plugin_count: usize,
		/// Highest achieved [`TrustLevel`].
		trust_level: TrustLevel,
		/// Unix timestamp (seconds) when verification completed.
		verified_at: u64,
	},
	/// Host rejected the guest and refused activation.
	Rejected {
		/// Concrete reason the guest was rejected.
		reason: String,
	},
}

impl HostVerificationStatus {
	/// Whether the guest is actively verified by the host.
	#[must_use]
	pub const fn is_verified(&self) -> bool {
		matches!(self, Self::Verified { .. })
	}

	/// Concise badge label for host-owned window title bars or banners.
	#[must_use]
	pub const fn badge_label(&self) -> &'static str {
		match self {
			Self::Unverified => "Unverified Guest",
			Self::Verified { .. } => "Verified Source",
			Self::Rejected { .. } => "Verification Failed",
		}
	}

	/// Human-readable summary suitable for host-owned status chrome.
	#[must_use]
	pub fn summary(&self) -> String {
		match self {
			Self::Unverified => "Guest bundle has not been verified by the host.".to_owned(),
			Self::Verified {
				repository,
				commit,
				approver_count,
				allowed_plugin_count,
				..
			} => {
				let short_commit = &commit[..commit.len().min(12)];
				format!(
					"Verified {repository}@{short_commit} ({approver_count} independent \
					 approver(s), {allowed_plugin_count} allowed plugin(s))"
				)
			}
			Self::Rejected { reason } => format!("Rejected guest: {reason}"),
		}
	}
}

/// Explicit lifecycle stages of [`GuestVerificationMachine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestStage {
	/// No guest bundle loaded yet.
	Unloaded,
	/// Guest bundle bytes hashed and pinned.
	BundleHashed,
	/// Publisher Ed25519 signature authenticated over the bundle hash.
	PublisherVerified,
	/// Independent source-approval threshold met by distinct non-publisher keys.
	ProvenanceVerified,
	/// Host plugin capability policy bound to the guest.
	PolicyApproved,
	/// Guest verified and active with an immutable [`HostVerificationStatus::Verified`].
	Active,
	/// Terminal fail-closed rejection state.
	Rejected,
}

/// Typed events driving [`GuestVerificationMachine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuestEvent {
	/// Records the SHA-256 hex digest computed by the host over raw bundle bytes.
	HashBundle {
		/// 64 lowercase hex characters (with or without `sha256:` prefix).
		bundle_sha256: String,
	},
	/// Records that a trusted publisher key signed the bundle.
	VerifyPublisher {
		/// 64-char lowercase hex publisher verifying key ID.
		publisher_key_id: String,
	},
	/// Records independent source provenance approvals matching one commit.
	VerifyProvenance {
		/// Canonical `https://github.com/<owner>/<repo>` repository URL.
		repository: String,
		/// 40-char lowercase hex Git commit SHA.
		commit: String,
		/// Hex key IDs of distinct approvers that signed this bundle + commit.
		approver_keys: Vec<String>,
		/// Minimum distinct non-publisher approvers required by host policy.
		threshold: usize,
	},
	/// Binds the host-owned plugin capability allowlist.
	ApprovePolicy {
		/// Enforced host capability policy.
		allowed_plugins: AllowedPluginsPolicy,
	},
	/// Activates the verified guest and produces [`HostVerificationStatus::Verified`].
	Activate {
		/// Whether the backend transport is also hardware-attested (upgrades to
		/// [`TrustLevel::Level4EnforcedClient`] instead of [`TrustLevel::Level1SourceReproducible`]).
		backend_hardware_attested: bool,
	},
	/// Transitions immediately into terminal [`GuestStage::Rejected`].
	Reject {
		/// Concrete reason for rejection.
		reason: String,
	},
}

/// One observable state transition emitted by [`GuestVerificationMachine`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestTransition {
	/// Stage before applying the event.
	pub from: GuestStage,
	/// Stage after applying the event.
	pub to: GuestStage,
	/// Event label.
	pub event: String,
	/// Unix timestamp (seconds) of the transition.
	pub timestamp_unix: u64,
	/// Human-readable audit detail.
	pub detail: String,
}

/// Errors produced by [`GuestVerificationMachine`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GuestVerifyError {
	/// Event arrived out of order or after terminal rejection.
	#[error("invalid guest verification transition `{event}` from `{from:?}`: {reason}")]
	InvalidTransition {
		/// Stage at time of failure.
		from: GuestStage,
		/// Event name.
		event: &'static str,
		/// Explanation.
		reason: String,
	},
	/// Input field failed validation (malformed digest, key, commit, or repo).
	#[error("invalid guest verification field `{field}`: {reason}")]
	InvalidField {
		/// Field name.
		field: &'static str,
		/// Why validation failed.
		reason: String,
	},
	/// Independent approver policy was violated (e.g. publisher self-approval or insufficient distinct approvers).
	#[error("guest provenance policy failed: {0}")]
	ProvenancePolicy(String),
}

/// Explicit fail-closed state machine used by native/desktop hosts before
/// loading or activating a Wasm guest bundle.
#[derive(Debug, Clone)]
pub struct GuestVerificationMachine {
	stage: GuestStage,
	bundle_sha256: Option<String>,
	publisher_key_id: Option<String>,
	repository: Option<String>,
	commit: Option<String>,
	approver_count: usize,
	allowed_plugins: Option<AllowedPluginsPolicy>,
	status: HostVerificationStatus,
	transitions: Vec<GuestTransition>,
}

impl Default for GuestVerificationMachine {
	fn default() -> Self {
		Self::new()
	}
}

impl GuestVerificationMachine {
	/// Creates a new guest verification machine starting at [`GuestStage::Unloaded`].
	#[must_use]
	pub const fn new() -> Self {
		Self {
			stage: GuestStage::Unloaded,
			bundle_sha256: None,
			publisher_key_id: None,
			repository: None,
			commit: None,
			approver_count: 0,
			allowed_plugins: None,
			status: HostVerificationStatus::Unverified,
			transitions: Vec::new(),
		}
	}

	/// Current lifecycle stage.
	#[must_use]
	pub const fn stage(&self) -> GuestStage {
		self.stage
	}

	/// Current immutable host-owned verification status.
	#[must_use]
	pub const fn status(&self) -> &HostVerificationStatus {
		&self.status
	}

	/// Active host-owned plugin policy once approved.
	#[must_use]
	pub const fn allowed_plugins(&self) -> Option<&AllowedPluginsPolicy> {
		self.allowed_plugins.as_ref()
	}

	/// Complete ordered audit trail of state transitions.
	#[must_use]
	pub fn transitions(&self) -> &[GuestTransition] {
		&self.transitions
	}

	/// Applies one explicit [`GuestEvent`], failing closed into
	/// [`GuestStage::Rejected`] on any policy or format violation.
	///
	/// # Errors
	///
	/// Returns [`GuestVerifyError`] when an event violates state order, field
	/// syntax, or publisher/approver separation.
	pub fn apply(
		&mut self,
		event: GuestEvent,
		timestamp_unix: u64,
	) -> Result<GuestStage, GuestVerifyError> {
		if self.stage == GuestStage::Rejected {
			return Err(GuestVerifyError::InvalidTransition {
				from: self.stage,
				event: guest_event_name(&event),
				reason: "guest verification machine is in terminal rejected state".to_owned(),
			});
		}

		match event {
			GuestEvent::HashBundle { bundle_sha256 } => {
				self.on_hash_bundle(&bundle_sha256, timestamp_unix)
			}
			GuestEvent::VerifyPublisher { publisher_key_id } => {
				self.on_verify_publisher(publisher_key_id, timestamp_unix)
			}
			GuestEvent::VerifyProvenance {
				repository,
				commit,
				approver_keys,
				threshold,
			} => self.on_verify_provenance(
				repository,
				commit,
				&approver_keys,
				threshold,
				timestamp_unix,
			),
			GuestEvent::ApprovePolicy { allowed_plugins } => {
				self.on_approve_policy(allowed_plugins, timestamp_unix)
			}
			GuestEvent::Activate {
				backend_hardware_attested,
			} => self.on_activate(backend_hardware_attested, timestamp_unix),
			GuestEvent::Reject { reason } => {
				self.enter_rejected("reject", reason, timestamp_unix);
				Ok(self.stage)
			}
		}
	}

	fn on_hash_bundle(
		&mut self,
		raw_digest: &str,
		timestamp_unix: u64,
	) -> Result<GuestStage, GuestVerifyError> {
		self.expect_stage(GuestStage::Unloaded, "hash_bundle")?;
		let normalized = raw_digest.strip_prefix("sha256:").unwrap_or(raw_digest);

		if !is_lower_hex_len(normalized, SHA256_HEX_LEN) {
			let err = GuestVerifyError::InvalidField {
				field: "bundle_sha256",
				reason: "must be 64 lowercase hex characters".to_owned(),
			};
			self.enter_rejected("hash_bundle", err.to_string(), timestamp_unix);

			return Err(err);
		}

		let detail = format!("pinned bundle sha256:{normalized}");
		self.bundle_sha256 = Some(normalized.to_owned());
		self.advance(
			GuestStage::BundleHashed,
			"hash_bundle",
			timestamp_unix,
			detail,
		);

		Ok(self.stage)
	}

	fn on_verify_publisher(
		&mut self,
		publisher_key_id: String,
		timestamp_unix: u64,
	) -> Result<GuestStage, GuestVerifyError> {
		self.expect_stage(GuestStage::BundleHashed, "verify_publisher")?;

		if !is_lower_hex_len(&publisher_key_id, KEY_HEX_LEN) {
			let err = GuestVerifyError::InvalidField {
				field: "publisher_key_id",
				reason: "must be 64 lowercase hex characters".to_owned(),
			};
			self.enter_rejected("verify_publisher", err.to_string(), timestamp_unix);

			return Err(err);
		}

		let detail = format!("authenticated publisher key {publisher_key_id}");
		self.publisher_key_id = Some(publisher_key_id);
		self.advance(
			GuestStage::PublisherVerified,
			"verify_publisher",
			timestamp_unix,
			detail,
		);

		Ok(self.stage)
	}

	fn on_verify_provenance(
		&mut self,
		repository: String,
		commit: String,
		approver_keys: &[String],
		threshold: usize,
		timestamp_unix: u64,
	) -> Result<GuestStage, GuestVerifyError> {
		self.expect_stage(GuestStage::PublisherVerified, "verify_provenance")?;

		if let Err(err) = validate_provenance_inputs(
			&repository,
			&commit,
			approver_keys,
			threshold,
			self.publisher_key_id.as_deref(),
		) {
			self.enter_rejected("verify_provenance", err.to_string(), timestamp_unix);

			return Err(err);
		}

		let distinct_count = approver_keys.iter().collect::<BTreeSet<_>>().len();
		let detail = format!(
			"verified {distinct_count}/{threshold} independent approver(s) for {repository}@{commit}"
		);
		self.repository = Some(repository);
		self.commit = Some(commit);
		self.approver_count = distinct_count;
		self.advance(
			GuestStage::ProvenanceVerified,
			"verify_provenance",
			timestamp_unix,
			detail,
		);

		Ok(self.stage)
	}

	fn on_approve_policy(
		&mut self,
		allowed_plugins: AllowedPluginsPolicy,
		timestamp_unix: u64,
	) -> Result<GuestStage, GuestVerifyError> {
		self.expect_stage(GuestStage::ProvenanceVerified, "approve_policy")?;
		let count = allowed_plugins.allowed_plugins.len();
		self.allowed_plugins = Some(allowed_plugins);
		self.advance(
			GuestStage::PolicyApproved,
			"approve_policy",
			timestamp_unix,
			format!("bound host plugin policy permitting {count} plugin(s)"),
		);

		Ok(self.stage)
	}

	fn on_activate(
		&mut self,
		backend_hardware_attested: bool,
		timestamp_unix: u64,
	) -> Result<GuestStage, GuestVerifyError> {
		self.expect_stage(GuestStage::PolicyApproved, "activate")?;
		let trust_level = if backend_hardware_attested {
			TrustLevel::Level4EnforcedClient
		} else {
			TrustLevel::Level1SourceReproducible
		};

		let allowed_plugin_count = self
			.allowed_plugins
			.as_ref()
			.map_or(0, |policy| policy.allowed_plugins.len());
		self.status = HostVerificationStatus::Verified {
			repository: self.repository.clone().unwrap_or_default(),
			commit: self.commit.clone().unwrap_or_default(),
			bundle_sha256: self.bundle_sha256.clone().unwrap_or_default(),
			approver_count: self.approver_count,
			allowed_plugin_count,
			trust_level,
			verified_at: timestamp_unix,
		};
		self.advance(
			GuestStage::Active,
			"activate",
			timestamp_unix,
			format!("activated verified guest at {trust_level:?}"),
		);

		Ok(self.stage)
	}

	fn expect_stage(
		&self,
		expected: GuestStage,
		event: &'static str,
	) -> Result<(), GuestVerifyError> {
		if self.stage != expected {
			return Err(GuestVerifyError::InvalidTransition {
				from: self.stage,
				event,
				reason: format!("expected stage `{expected:?}`"),
			});
		}

		Ok(())
	}

	fn advance(&mut self, to: GuestStage, event: &str, timestamp_unix: u64, detail: String) {
		let from = self.stage;
		self.stage = to;
		self.transitions.push(GuestTransition {
			from,
			to,
			event: event.to_owned(),
			timestamp_unix,
			detail,
		});
	}

	fn enter_rejected(&mut self, event: &str, reason: String, timestamp_unix: u64) {
		let from = self.stage;
		self.stage = GuestStage::Rejected;
		self.status = HostVerificationStatus::Rejected {
			reason: reason.clone(),
		};
		self.transitions.push(GuestTransition {
			from,
			to: GuestStage::Rejected,
			event: event.to_owned(),
			timestamp_unix,
			detail: reason,
		});
	}
}

fn validate_provenance_inputs(
	repository: &str,
	commit: &str,
	approver_keys: &[String],
	threshold: usize,
	publisher_key_id: Option<&str>,
) -> Result<(), GuestVerifyError> {
	if !is_canonical_github_repo(repository) {
		return Err(GuestVerifyError::InvalidField {
			field: "repository",
			reason: "must be `https://github.com/<owner>/<repo>`".to_owned(),
		});
	}

	if !is_lower_hex_len(commit, COMMIT_HEX_LEN) {
		return Err(GuestVerifyError::InvalidField {
			field: "commit",
			reason: "must be a 40-character lowercase Git commit SHA".to_owned(),
		});
	}

	if threshold == 0 {
		return Err(GuestVerifyError::ProvenancePolicy(
			"provenance threshold must be at least 1".to_owned(),
		));
	}

	let mut distinct = BTreeSet::new();

	for key in approver_keys {
		if !is_lower_hex_len(key, KEY_HEX_LEN) {
			return Err(GuestVerifyError::InvalidField {
				field: "approver_keys",
				reason: format!("approver key `{key}` must be 64 lowercase hex characters"),
			});
		}

		if publisher_key_id == Some(key.as_str()) {
			return Err(GuestVerifyError::ProvenancePolicy(
				"publisher key cannot act as an independent source approver".to_owned(),
			));
		}

		distinct.insert(key.as_str());
	}

	if distinct.len() < threshold {
		return Err(GuestVerifyError::ProvenancePolicy(format!(
			"need at least {threshold} distinct independent approver(s), got {}",
			distinct.len()
		)));
	}

	Ok(())
}

/// Inputs passed by a browser extension (or independent verifier outside page
/// DOM) into [`BrowserVerifier::verify`].
#[derive(Debug, Clone)]
pub struct BrowserVerificationInput {
	/// Canonical HTTPS origin being visited (e.g. `https://example.com`).
	pub origin: String,
	/// Expected canonical GitHub repository pinned independently by the user or extension.
	pub expected_repository: String,
	/// Independently pinned deployment signing keys (never taken from the page).
	pub trusted_keys: Vec<VerifyingKey>,
	/// Raw bytes fetched from `/.well-known/leptoskit/deployment.json`.
	pub policy_envelope_bytes: Vec<u8>,
	/// Optional raw JSON fetched from `/.well-known/leptoskit/assets.json`.
	pub assets_manifest_json: Option<Vec<u8>>,
	/// Fetched frontend assets keyed by site-relative path (`/pkg/app.js`, etc.).
	pub fetched_assets: BTreeMap<String, Vec<u8>>,
	/// Optional transparency log origin, checkpoint, and inclusion proof.
	pub transparency: Option<BrowserTransparencyInput>,
	/// Current Unix timestamp (seconds).
	pub now_unix: u64,
}

/// Optional transparency proof bundle verified by [`BrowserVerifier`].
#[derive(Debug, Clone)]
pub struct BrowserTransparencyInput {
	/// Expected transparency log origin.
	pub log_origin: String,
	/// Pinned transparency log verifying key.
	pub log_key: VerifyingKey,
	/// Signed Merkle tree checkpoint.
	pub checkpoint: SignedCheckpoint,
	/// RFC 6962 inclusion proof for the policy DSSE envelope bytes.
	pub inclusion: InclusionProof,
}

/// Structured output returned by [`BrowserVerifier::verify`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserVerificationReport {
	/// Underlying explicit state-machine verification report.
	pub verification: VerificationReport,
	/// Asset paths that matched both SHA-256 and SRI-384 byte for byte.
	pub verified_assets: Vec<String>,
	/// Asset paths whose fetched bytes diverged from the signed manifest.
	pub mismatched_assets: Vec<String>,
	/// Manifest asset paths missing from `fetched_assets`.
	pub missing_assets: Vec<String>,
	/// Concrete failure summary when any required check failed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub failure_reason: Option<String>,
}

impl BrowserVerificationReport {
	/// Whether policy verification succeeded and every manifest asset verified
	/// cleanly without tampering or omissions.
	#[must_use]
	pub fn is_verified(&self) -> bool {
		self.failure_reason.is_none()
			&& self.verification.claims.deployment_policy.is_verified()
			&& self.mismatched_assets.is_empty()
			&& self.missing_assets.is_empty()
	}
}

#[derive(Deserialize)]
struct MinimalPolicyPayload {
	repository: String,
	deployment: String,
	origins: Vec<String>,
	sequence: u64,
	issued_at: u64,
	expires_at: u64,
	#[serde(default)]
	releases: Vec<MinimalPolicyRelease>,
}

#[derive(Deserialize)]
struct MinimalPolicyRelease {
	commit: String,
	#[serde(default)]
	frontend_manifest_sha256: Option<String>,
}

/// Pure `wasm32`-compatible verifier core for browser extensions and out-of-page
/// verification UIs.
pub struct BrowserVerifier;

impl BrowserVerifier {
	/// Verifies a live site's DSSE deployment policy, optional Merkle
	/// transparency proof, and fetched frontend asset bytes against an
	/// independently pinned key set and expected repository.
	#[must_use]
	pub fn verify(input: &BrowserVerificationInput) -> BrowserVerificationReport {
		let mut machine = VerificationMachine::new();
		let mut report = BrowserVerificationReport {
			verification: machine.report(),
			verified_assets: Vec::new(),
			mismatched_assets: Vec::new(),
			missing_assets: Vec::new(),
			failure_reason: None,
		};

		let policy = match verify_browser_policy(input, &mut machine) {
			Ok(policy) => policy,
			Err(reason) => {
				let _ = machine.apply(
					VerificationEvent::Fail {
						claim: ClaimKind::DeploymentPolicy,
						reason: reason.clone(),
					},
					input.now_unix,
				);
				report.failure_reason = Some(reason);
				report.verification = machine.report();

				return report;
			}
		};

		if let Some(trans) = &input.transparency
			&& let Err(reason) = verify_browser_transparency(input, trans, &mut machine)
		{
			let _ = machine.apply(
				VerificationEvent::Fail {
					claim: ClaimKind::TransparencyLog,
					reason: reason.clone(),
				},
				input.now_unix,
			);
			report.failure_reason = Some(reason);
			report.verification = machine.report();

			return report;
		}

		if let Some(manifest_bytes) = &input.assets_manifest_json
			&& let Err(reason) =
				verify_browser_assets(input, &policy, manifest_bytes, &mut machine, &mut report)
		{
			let _ = machine.apply(
				VerificationEvent::Fail {
					claim: ClaimKind::FrontendAssets,
					reason: reason.clone(),
				},
				input.now_unix,
			);
			report.failure_reason = Some(reason);
		}

		report.verification = machine.report();
		report
	}
}

fn verify_browser_policy(
	input: &BrowserVerificationInput,
	machine: &mut VerificationMachine,
) -> Result<MinimalPolicyPayload, String> {
	let verified = verify_dsse(
		&input.policy_envelope_bytes,
		DEPLOYMENT_POLICY_PAYLOAD_TYPE,
		&input.trusted_keys,
	)
	.map_err(|err| format!("policy DSSE signature failed: {err}"))?;
	let policy: MinimalPolicyPayload = serde_json::from_slice(&verified.payload)
		.map_err(|err| format!("invalid policy payload JSON: {err}"))?;

	if policy.repository != input.expected_repository {
		return Err(format!(
			"policy repository `{}` does not match expected `{}`",
			policy.repository, input.expected_repository
		));
	}

	let normalized_origin = input.origin.trim_end_matches('/');

	if !policy
		.origins
		.iter()
		.any(|origin| origin.trim_end_matches('/') == normalized_origin)
	{
		return Err(format!(
			"origin `{normalized_origin}` is not authorized by the signed policy"
		));
	}

	if input.now_unix > policy.expires_at {
		return Err(format!(
			"deployment policy expired at {} (now {})",
			policy.expires_at, input.now_unix
		));
	}

	if policy.issued_at > input.now_unix.saturating_add(300) {
		return Err(format!(
			"deployment policy issued_at {} is too far in the future",
			policy.issued_at
		));
	}

	let commit = policy
		.releases
		.first()
		.map(|r| r.commit.clone())
		.unwrap_or_default();
	let policy_sha256 = hex::encode(Sha256::digest(&verified.payload));
	machine
		.apply(
			VerificationEvent::VerifyPolicy {
				origin: normalized_origin.to_owned(),
				repository: policy.repository.clone(),
				deployment: policy.deployment.clone(),
				sequence: policy.sequence,
				policy_sha256,
				signer_keyid: verified.keyid,
				commit,
			},
			input.now_unix,
		)
		.map_err(|err| err.to_string())?;

	Ok(policy)
}

fn verify_browser_transparency(
	input: &BrowserVerificationInput,
	trans: &BrowserTransparencyInput,
	machine: &mut VerificationMachine,
) -> Result<(), String> {
	let root = trans
		.checkpoint
		.verify(&trans.log_origin, &trans.log_key)
		.map_err(|err| format!("transparency checkpoint invalid: {err}"))?;
	verify_inclusion(&input.policy_envelope_bytes, &trans.inclusion, &root)
		.map_err(|err| format!("transparency inclusion proof invalid: {err}"))?;
	machine
		.apply(
			VerificationEvent::VerifyTransparency {
				log_origin: trans.log_origin.clone(),
				tree_size: trans.checkpoint.tree_size,
				leaf_index: trans.inclusion.leaf_index,
				root_hash: trans.checkpoint.root_hash.clone(),
			},
			input.now_unix,
		)
		.map_err(|err| err.to_string())?;

	Ok(())
}

fn verify_browser_assets(
	input: &BrowserVerificationInput,
	policy: &MinimalPolicyPayload,
	manifest_bytes: &[u8],
	machine: &mut VerificationMachine,
	report: &mut BrowserVerificationReport,
) -> Result<(), String> {
	let manifest: FrontendAssetManifest = serde_json::from_slice(manifest_bytes)
		.map_err(|err| format!("invalid frontend asset manifest: {err}"))?;
	manifest.validate()?;

	let canonical_sha = manifest
		.canonical_sha256()
		.map_err(|err| format!("failed to canonicalize asset manifest: {err}"))?;
	let expected_pins: Vec<&str> = policy
		.releases
		.iter()
		.filter_map(|rel| rel.frontend_manifest_sha256.as_deref())
		.collect();

	if !expected_pins.is_empty() && !expected_pins.contains(&canonical_sha.as_str()) {
		return Err(format!(
			"frontend asset manifest digest {canonical_sha} is not authorized by the signed policy"
		));
	}

	for (path, entry) in &manifest.entries {
		let Some(bytes) = input.fetched_assets.get(path) else {
			report.missing_assets.push(path.clone());
			continue;
		};

		if bytes.len() as u64 != entry.size {
			report.mismatched_assets.push(path.clone());
			continue;
		}

		let (actual_sha, actual_sri) = hash_sha256_and_sri_sha384(bytes);

		if actual_sha == entry.sha256 && actual_sri == entry.sri_sha384 {
			report.verified_assets.push(path.clone());
		} else {
			report.mismatched_assets.push(path.clone());
		}
	}

	if !report.mismatched_assets.is_empty() {
		return Err(format!(
			"tampered frontend asset(s): {}",
			report.mismatched_assets.join(", ")
		));
	}

	if !report.missing_assets.is_empty() {
		return Err(format!(
			"missing frontend asset(s): {}",
			report.missing_assets.join(", ")
		));
	}

	machine
		.apply(
			VerificationEvent::VerifyFrontend {
				asset_count: report.verified_assets.len(),
				root_sha256: manifest.root_sha256(),
				sri_checked: true,
			},
			input.now_unix,
		)
		.map_err(|err| err.to_string())?;

	Ok(())
}

fn is_canonical_github_repo(repo: &str) -> bool {
	repo.strip_prefix("https://github.com/")
		.and_then(|rest| rest.split_once('/'))
		.is_some_and(|(owner, name)| {
			!owner.is_empty()
				&& !name.is_empty()
				&& !name.contains('/')
				&& !std::path::Path::new(name)
					.extension()
					.is_some_and(|ext| ext.eq_ignore_ascii_case("git"))
		})
}

fn is_lower_hex_len(value: &str, expected_len: usize) -> bool {
	value.len() == expected_len
		&& value
			.bytes()
			.all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

const fn guest_event_name(event: &GuestEvent) -> &'static str {
	match event {
		GuestEvent::HashBundle { .. } => "hash_bundle",
		GuestEvent::VerifyPublisher { .. } => "verify_publisher",
		GuestEvent::VerifyProvenance { .. } => "verify_provenance",
		GuestEvent::ApprovePolicy { .. } => "approve_policy",
		GuestEvent::Activate { .. } => "activate",
		GuestEvent::Reject { .. } => "reject",
	}
}

#[cfg(test)]
mod tests {
	use ed25519_dalek::SigningKey;

	use super::*;
	use crate::verify::FrontendAssetEntry;
	use crate::verify::MerkleLog;
	use crate::verify::sign_dsse;

	#[test]
	fn guest_machine_enforces_order_and_publisher_approver_separation() {
		let mut machine = GuestVerificationMachine::new();
		assert_eq!(machine.stage(), GuestStage::Unloaded);
		assert!(!machine.status().is_verified());

		let publisher = "1".repeat(64);
		let reviewer_a = "2".repeat(64);
		let reviewer_b = "3".repeat(64);

		machine
			.apply(
				GuestEvent::HashBundle {
					bundle_sha256: format!("sha256:{}", "a".repeat(64)),
				},
				10,
			)
			.unwrap();
		machine
			.apply(
				GuestEvent::VerifyPublisher {
					publisher_key_id: publisher.clone(),
				},
				11,
			)
			.unwrap();
		machine
			.apply(
				GuestEvent::VerifyProvenance {
					repository: "https://github.com/acme/notes".to_owned(),
					commit: "b".repeat(40),
					approver_keys: vec![reviewer_a, reviewer_b],
					threshold: 2,
				},
				12,
			)
			.unwrap();
		machine
			.apply(
				GuestEvent::ApprovePolicy {
					allowed_plugins: AllowedPluginsPolicy::deny_all()
						.with_plugin("http")
						.with_methods("store", [1, 2]),
				},
				13,
			)
			.unwrap();
		machine
			.apply(
				GuestEvent::Activate {
					backend_hardware_attested: true,
				},
				14,
			)
			.unwrap();

		assert_eq!(machine.stage(), GuestStage::Active);
		assert!(machine.status().is_verified());
		assert_eq!(machine.status().badge_label(), "Verified Source");
		assert_eq!(machine.transitions().len(), 5);
		assert!(machine.allowed_plugins().unwrap().allows_method("store", 2));
		assert!(
			!machine
				.allowed_plugins()
				.unwrap()
				.allows_method("store", 99)
		);
		assert!(
			!machine
				.allowed_plugins()
				.unwrap()
				.allows_plugin("filesystem")
		);

		// Publisher trying to self-approve fails closed!
		let mut self_approve = GuestVerificationMachine::new();
		self_approve
			.apply(
				GuestEvent::HashBundle {
					bundle_sha256: "a".repeat(64),
				},
				1,
			)
			.unwrap();
		self_approve
			.apply(
				GuestEvent::VerifyPublisher {
					publisher_key_id: publisher.clone(),
				},
				2,
			)
			.unwrap();
		let err = self_approve
			.apply(
				GuestEvent::VerifyProvenance {
					repository: "https://github.com/acme/notes".to_owned(),
					commit: "b".repeat(40),
					approver_keys: vec![publisher],
					threshold: 1,
				},
				3,
			)
			.unwrap_err();
		assert!(matches!(err, GuestVerifyError::ProvenancePolicy(_)));
		assert_eq!(self_approve.stage(), GuestStage::Rejected);
		assert!(matches!(
			self_approve.status(),
			HostVerificationStatus::Rejected { .. }
		));
	}

	#[test]
	fn browser_verifier_accepts_honest_site_and_rejects_tampered_asset() {
		let key = SigningKey::from_bytes(&[5; 32]);
		let log_key = SigningKey::from_bytes(&[8; 32]);
		let js_bytes = b"export function boot() { return 42; }".to_vec();
		let mut entries = BTreeMap::new();
		entries.insert(
			"/pkg/app.js".to_owned(),
			FrontendAssetEntry::from_bytes(&js_bytes, Some("text/javascript".to_owned())),
		);
		let manifest = FrontendAssetManifest::new(entries);
		let manifest_json = serde_json::to_vec(&manifest).unwrap();

		let policy_payload = serde_json::json!({
			"format_version": 3,
			"kind": "leptoskit-deployment-policy",
			"repository": "https://github.com/acme/notes",
			"deployment": "production",
			"origins": ["https://notes.example.com"],
			"sequence": 1,
			"issued_at": 1000,
			"expires_at": 2000,
			"releases": [{
				"commit": "a".repeat(40),
				"frontend_manifest_sha256": manifest.canonical_sha256().unwrap(),
			}]
		});
		let envelope = sign_dsse(
			DEPLOYMENT_POLICY_PAYLOAD_TYPE,
			&serde_json::to_vec(&policy_payload).unwrap(),
			&key,
		);
		let envelope_bytes = serde_json::to_vec(&envelope).unwrap();

		let mut log = MerkleLog::new();
		let leaf = log.append(&envelope_bytes);
		let checkpoint = log.checkpoint("https://log.example.com", 1500, &log_key);
		let inclusion = log.inclusion_proof(leaf, log.len()).unwrap();

		let input = BrowserVerificationInput {
			origin: "https://notes.example.com".to_owned(),
			expected_repository: "https://github.com/acme/notes".to_owned(),
			trusted_keys: vec![key.verifying_key()],
			policy_envelope_bytes: envelope_bytes,
			assets_manifest_json: Some(manifest_json),
			fetched_assets: BTreeMap::from([("/pkg/app.js".to_owned(), js_bytes)]),
			transparency: Some(BrowserTransparencyInput {
				log_origin: "https://log.example.com".to_owned(),
				log_key: log_key.verifying_key(),
				checkpoint,
				inclusion,
			}),
			now_unix: 1500,
		};

		let ok = BrowserVerifier::verify(&input);
		assert!(ok.is_verified(), "{ok:?}");
		assert_eq!(ok.verified_assets, vec!["/pkg/app.js"]);
		assert!(ok.verification.claims.transparency_log.is_verified());
		assert!(ok.verification.claims.frontend_assets.is_verified());

		// Tampering a single byte in the JS bundle fails closed.
		let mut tampered = input;
		tampered.fetched_assets.insert(
			"/pkg/app.js".to_owned(),
			b"export function boot() { return 0; }".to_vec(),
		);
		let bad = BrowserVerifier::verify(&tampered);
		assert!(!bad.is_verified());
		assert_eq!(bad.mismatched_assets, vec!["/pkg/app.js"]);
		assert!(bad.failure_reason.as_deref().unwrap().contains("tampered"));
	}
}
