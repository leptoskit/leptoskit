//! Explicit, deterministic verification state machine.
//!
//! Every claim is tracked independently inside [`ClaimMatrix`], every state
//! change is applied through [`VerificationMachine::apply`], and an immutable
//! audit trail of [`TransitionRecord`] entries makes the exact progression
//! observable to CLI users, UI indicators, and AI agents.
//!
//! Self-reported claims never upgrade [`TrustLevel`]: the level is derived
//! strictly from the independently verified claims held in the state machine.

use serde::Deserialize;
use serde::Serialize;

/// Highest verified trust level reached by a [`VerificationMachine`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevel {
	/// No cryptographic deployment policy or runtime proof verified.
	#[default]
	Level0Unverified,
	/// Signed deployment policy verified and artifacts match public source.
	Level1SourceReproducible,
	/// An independent platform witness (e.g. LeptosKit Cloud) attested the live deployment.
	Level2PlatformWitnessed,
	/// Hardware TEE attestation bound to the active TLS transport session.
	Level3HardwareAttested,
	/// Enforced client verified frontend + hardware-attested backend end to end.
	Level4EnforcedClient,
}

impl TrustLevel {
	/// Short human-readable label describing what this level proves.
	#[must_use]
	pub const fn summary(self) -> &'static str {
		match self {
			Self::Level0Unverified => "unverified: no authenticated deployment claims",
			Self::Level1SourceReproducible => {
				"source-reproducible: signed policy and source-matched release artifacts"
			}
			Self::Level2PlatformWitnessed => {
				"platform-witnessed: independent cloud witness attested the live deployment"
			}
			Self::Level3HardwareAttested => {
				"hardware-attested: confidential runtime and attested TLS verified"
			}
			Self::Level4EnforcedClient => {
				"full-stack enforced: verified client host connected to hardware-attested backend"
			}
		}
	}
}

/// Verification status of one independent security claim.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ClaimStatus {
	/// Cryptographically verified directly by this verifier.
	Proven,
	/// Attested by an independently pinned platform witness key (e.g. LeptosKit Cloud).
	PlatformWitnessed,
	/// Verified through static/source audit of reproduced code and declared capabilities.
	AuditedInSource,
	/// Not checked during this verification run.
	#[default]
	NotVerified,
	/// Verification failed closed for this claim.
	Failed {
		/// Concrete reason the claim failed.
		reason: String,
	},
}

impl ClaimStatus {
	/// Whether this claim succeeded (proven, witnessed, or audited).
	#[must_use]
	pub const fn is_verified(&self) -> bool {
		matches!(
			self,
			Self::Proven | Self::PlatformWitnessed | Self::AuditedInSource
		)
	}
}

/// Identifier of one claim slot inside [`ClaimMatrix`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimKind {
	/// Offline bundle file inventory integrity.
	BundleIntegrity,
	/// Signed deployment policy binding origin, repository, and release digests.
	DeploymentPolicy,
	/// Public append-only transparency log inclusion and consistency proof.
	TransparencyLog,
	/// Live served frontend bytes (HTML/JS/Wasm/CSS) match the signed asset manifest.
	FrontendAssets,
	/// Independent hermetic rebuild from public Git source matched byte for byte.
	SourceReproduction,
	/// Live backend workload identity (cloud witness or hardware TEE + RA-TLS).
	BackendRuntime,
	/// Anti-obfuscation, capability, tracking, and egress audit.
	BehavioralAudit,
}

/// All seven independently verifiable claims, kept strictly separate so one
/// claim never masquerades as another.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimMatrix {
	/// Offline bundle file inventory integrity.
	pub bundle_integrity: ClaimStatus,
	/// Signed deployment policy binding origin, repository, and release digests.
	pub deployment_policy: ClaimStatus,
	/// Public append-only transparency log inclusion and consistency proof.
	pub transparency_log: ClaimStatus,
	/// Live served frontend bytes match the signed asset manifest.
	pub frontend_assets: ClaimStatus,
	/// Independent rebuild from public source matched byte for byte.
	pub source_reproduction: ClaimStatus,
	/// Live backend runtime attestation or cloud witness proof.
	pub backend_runtime: ClaimStatus,
	/// Static anti-obfuscation and behavioral/privacy capability audit.
	pub behavioral_audit: ClaimStatus,
}

impl ClaimMatrix {
	/// Lists every claim that remains [`ClaimStatus::NotVerified`].
	#[must_use]
	pub fn unverified_claims(&self) -> Vec<ClaimKind> {
		let slots = [
			(ClaimKind::BundleIntegrity, &self.bundle_integrity),
			(ClaimKind::DeploymentPolicy, &self.deployment_policy),
			(ClaimKind::TransparencyLog, &self.transparency_log),
			(ClaimKind::FrontendAssets, &self.frontend_assets),
			(ClaimKind::SourceReproduction, &self.source_reproduction),
			(ClaimKind::BackendRuntime, &self.backend_runtime),
			(ClaimKind::BehavioralAudit, &self.behavioral_audit),
		];
		slots
			.into_iter()
			.filter_map(|(kind, status)| matches!(status, ClaimStatus::NotVerified).then_some(kind))
			.collect()
	}

	/// Sets the status of `claim`.
	pub fn set(&mut self, claim: ClaimKind, status: ClaimStatus) {
		match claim {
			ClaimKind::BundleIntegrity => self.bundle_integrity = status,
			ClaimKind::DeploymentPolicy => self.deployment_policy = status,
			ClaimKind::TransparencyLog => self.transparency_log = status,
			ClaimKind::FrontendAssets => self.frontend_assets = status,
			ClaimKind::SourceReproduction => self.source_reproduction = status,
			ClaimKind::BackendRuntime => self.backend_runtime = status,
			ClaimKind::BehavioralAudit => self.behavioral_audit = status,
		}
	}
}

/// Finite lifecycle state of a [`VerificationMachine`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStage {
	/// Initial state before any evidence has been checked.
	#[default]
	Idle,
	/// Signed deployment policy authenticated for the target origin and repo.
	PolicyVerified,
	/// Policy inclusion in an append-only transparency log verified.
	TransparencyVerified,
	/// Live frontend assets matched the signed asset manifest byte for byte.
	FrontendVerified,
	/// Release bytes reproduced from the public Git commit in a hermetic build.
	SourceReproduced,
	/// Independent cloud witness attested the running workload digest.
	RuntimeWitnessed,
	/// Hardware TEE attestation and Attested TLS binding verified.
	HardwareAttested,
	/// Behavioral capability and anti-obfuscation audit completed cleanly.
	Audited,
	/// Terminal fail-closed state: verification failed and cannot continue.
	Failed,
}

/// Typed transition inputs driving [`VerificationMachine::apply`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VerificationEvent {
	/// Record verified offline bundle inventory check.
	VerifyBundle {
		/// Number of verified entries.
		entry_count: usize,
		/// Independently pinned inventory SHA-256.
		inventory_sha256: String,
	},
	/// Record verified signed deployment policy.
	VerifyPolicy {
		/// Verified HTTPS origin.
		origin: String,
		/// Canonical GitHub repository URL.
		repository: String,
		/// Deployment name.
		deployment: String,
		/// Monotonic policy sequence number.
		sequence: u64,
		/// Policy payload SHA-256.
		policy_sha256: String,
		/// Hex public key of the verifying signer.
		signer_keyid: String,
		/// Commit SHA named by the active release.
		commit: String,
	},
	/// Record verified transparency log inclusion and consistency proof.
	VerifyTransparency {
		/// Transparency log origin.
		log_origin: String,
		/// Verified Merkle tree size.
		tree_size: u64,
		/// Zero-based leaf index of this entry.
		leaf_index: u64,
		/// Hex root hash of the signed checkpoint.
		root_hash: String,
	},
	/// Record byte-for-byte verification of live frontend assets.
	VerifyFrontend {
		/// Number of verified static/frontend assets.
		asset_count: usize,
		/// Canonical Merkle/tree root SHA-256 of verified assets.
		root_sha256: String,
		/// Whether Subresource Integrity attributes matched the assets.
		sri_checked: bool,
	},
	/// Record hermetic source-to-artifact reproduction.
	ReproduceSource {
		/// Reproduced Git commit SHA.
		commit: String,
		/// Reproduced executable SHA-256.
		executable_sha256: String,
		/// Digest-pinned builder container image.
		builder_image: String,
	},
	/// Record an independent platform witness attestation (e.g. LeptosKit Cloud).
	WitnessRuntime {
		/// Hex public key of the platform witness.
		witness_keyid: String,
		/// Running container image digest (`sha256:...`).
		image_digest: String,
		/// Enforced isolation runtime class (`gvisor`, `confidential`, etc.).
		runtime_class: String,
	},
	/// Record hardware TEE attestation bound to the active TLS connection.
	AttestHardware {
		/// Confidential computing backend (`sev_snp`, `tdx`, `nitro`, `contrast`).
		tee_kind: String,
		/// Verified enclave/VM launch measurement digest.
		measurement: String,
		/// Whether the active TLS session key was bound into the hardware quote.
		tls_key_bound: bool,
		/// Whether an independently installed enforced host verified the client.
		enforced_client: bool,
	},
	/// Record completed static behavioral and anti-obfuscation audit.
	CompleteAudit {
		/// Declared tracking posture (`none`, `first_party_consent`, etc.).
		tracking: String,
		/// Count of obfuscation/cloaking findings detected.
		obfuscation_findings: usize,
		/// Digest of the audited capability manifest.
		capabilities_sha256: String,
	},
	/// Transition to terminal [`VerificationStage::Failed`] for `claim`.
	Fail {
		/// Claim that failed verification.
		claim: ClaimKind,
		/// Concrete error explaining why verification failed closed.
		reason: String,
	},
}

/// One observable state transition recorded in [`VerificationMachine`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionRecord {
	/// Stage before the event.
	pub from: VerificationStage,
	/// Stage after the event.
	pub to: VerificationStage,
	/// Event label.
	pub event: String,
	/// Unix timestamp (seconds) recorded by the caller.
	pub timestamp_unix: u64,
	/// Human-readable summary of the transition.
	pub detail: String,
	/// Optional cryptographic digest bound to this transition.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub digest: Option<String>,
}

/// Illegal transition rejected by [`VerificationMachine::apply`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StateTransitionError {
	/// Attempted to apply an event after the machine already entered `Failed`.
	#[error("verification machine is in terminal failed state; cannot apply `{event}`")]
	TerminalFailure {
		/// Event that was rejected.
		event: String,
	},
	/// A prerequisite verification claim has not been established yet.
	#[error("cannot apply `{event}` from stage `{stage:?}`: {reason}")]
	MissingPrerequisite {
		/// Current stage.
		stage: VerificationStage,
		/// Rejected event name.
		event: String,
		/// Missing prerequisite explanation.
		reason: &'static str,
	},
}

/// Immutable snapshot of a [`VerificationMachine`] for CLI, UI, and MCP output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationReport {
	/// Current finite state.
	pub stage: VerificationStage,
	/// Highest cryptographically justified trust level.
	pub trust_level: TrustLevel,
	/// Human-readable summary of `trust_level`.
	pub trust_summary: String,
	/// Verified target origin, if a policy was verified.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub origin: Option<String>,
	/// Verified GitHub repository URL, if known.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub repository: Option<String>,
	/// Verified commit SHA, if known.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub commit: Option<String>,
	/// Independent claim verification matrix.
	pub claims: ClaimMatrix,
	/// Explicit list of claims that were NOT verified.
	pub not_verified: Vec<ClaimKind>,
	/// Ordered history of every state transition.
	pub transitions: Vec<TransitionRecord>,
}

/// Deterministic, fail-closed full-stack verification state machine.
#[derive(Debug, Clone, Default)]
pub struct VerificationMachine {
	stage: VerificationStage,
	claims: ClaimMatrix,
	enforced_client: bool,
	origin: Option<String>,
	repository: Option<String>,
	commit: Option<String>,
	transitions: Vec<TransitionRecord>,
}

impl VerificationMachine {
	/// Starts a new verification run in [`VerificationStage::Idle`].
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Current lifecycle stage.
	#[must_use]
	pub const fn stage(&self) -> VerificationStage {
		self.stage
	}

	/// Independent claim statuses verified so far.
	#[must_use]
	pub const fn claims(&self) -> &ClaimMatrix {
		&self.claims
	}

	/// Ordered audit log of every accepted transition.
	#[must_use]
	pub fn transitions(&self) -> &[TransitionRecord] {
		&self.transitions
	}

	/// Computes the strictly justified [`TrustLevel`] from verified claims.
	#[must_use]
	pub fn trust_level(&self) -> TrustLevel {
		if self.stage == VerificationStage::Failed {
			return TrustLevel::Level0Unverified;
		}

		let has_policy = self.claims.deployment_policy == ClaimStatus::Proven;
		let has_hw = self.claims.backend_runtime == ClaimStatus::Proven;
		let has_witness = self.claims.backend_runtime == ClaimStatus::PlatformWitnessed;
		let has_frontend = self.claims.frontend_assets == ClaimStatus::Proven;
		let has_source = self.claims.source_reproduction == ClaimStatus::Proven;

		if has_policy && has_hw && has_frontend && self.enforced_client {
			return TrustLevel::Level4EnforcedClient;
		}

		if has_policy && has_hw {
			return TrustLevel::Level3HardwareAttested;
		}

		if has_policy && has_witness {
			return TrustLevel::Level2PlatformWitnessed;
		}

		if has_policy && (has_source || has_frontend) {
			return TrustLevel::Level1SourceReproducible;
		}

		TrustLevel::Level0Unverified
	}

	/// Applies one typed [`VerificationEvent`], enforcing prerequisites and
	/// appending an explicit [`TransitionRecord`].
	pub fn apply(
		&mut self,
		event: VerificationEvent,
		timestamp_unix: u64,
	) -> Result<&TransitionRecord, StateTransitionError> {
		let name = event_name(&event);

		if self.stage == VerificationStage::Failed {
			return Err(StateTransitionError::TerminalFailure {
				event: name.to_owned(),
			});
		}

		self.check_prerequisites(&event, name)?;
		let from = self.stage;
		let (to, detail, digest) = self.apply_unchecked(event);
		self.stage = to;
		self.transitions.push(TransitionRecord {
			from,
			to,
			event: name.to_owned(),
			timestamp_unix,
			detail,
			digest,
		});
		Ok(self
			.transitions
			.last()
			.expect("transition record was just pushed"))
	}

	/// Produces a serializable [`VerificationReport`] of the current state.
	#[must_use]
	pub fn report(&self) -> VerificationReport {
		let trust_level = self.trust_level();
		VerificationReport {
			stage: self.stage,
			trust_level,
			trust_summary: trust_level.summary().to_owned(),
			origin: self.origin.clone(),
			repository: self.repository.clone(),
			commit: self.commit.clone(),
			claims: self.claims.clone(),
			not_verified: self.claims.unverified_claims(),
			transitions: self.transitions.clone(),
		}
	}

	fn check_prerequisites(
		&self,
		event: &VerificationEvent,
		name: &str,
	) -> Result<(), StateTransitionError> {
		let needs_policy = matches!(
			event,
			VerificationEvent::VerifyTransparency { .. }
				| VerificationEvent::VerifyFrontend { .. }
				| VerificationEvent::WitnessRuntime { .. }
				| VerificationEvent::AttestHardware { .. }
		);

		if needs_policy && self.claims.deployment_policy != ClaimStatus::Proven {
			return Err(StateTransitionError::MissingPrerequisite {
				stage: self.stage,
				event: name.to_owned(),
				reason: "signed deployment policy must be verified first",
			});
		}

		if let VerificationEvent::AttestHardware { tls_key_bound, .. } = event
			&& !tls_key_bound
		{
			return Err(StateTransitionError::MissingPrerequisite {
				stage: self.stage,
				event: name.to_owned(),
				reason: "hardware attestation must bind the active TLS session key",
			});
		}

		Ok(())
	}

	fn apply_unchecked(
		&mut self,
		event: VerificationEvent,
	) -> (VerificationStage, String, Option<String>) {
		match event {
			VerificationEvent::VerifyBundle {
				entry_count,
				inventory_sha256,
			} => {
				self.claims.bundle_integrity = ClaimStatus::Proven;
				(
					self.stage,
					format!("verified offline bundle ({entry_count} entries)"),
					Some(inventory_sha256),
				)
			}
			VerificationEvent::VerifyPolicy {
				origin,
				repository,
				deployment,
				sequence,
				policy_sha256,
				signer_keyid,
				commit,
			} => {
				self.origin = Some(origin.clone());
				self.repository = Some(repository.clone());
				self.commit = Some(commit);
				self.claims.deployment_policy = ClaimStatus::Proven;
				(
					VerificationStage::PolicyVerified,
					format!(
						"{origin} authorized {deployment} of {repository} (seq {sequence}, key \
						 {signer_keyid})"
					),
					Some(policy_sha256),
				)
			}
			VerificationEvent::VerifyTransparency {
				log_origin,
				tree_size,
				leaf_index,
				root_hash,
			} => {
				self.claims.transparency_log = ClaimStatus::Proven;
				(
					VerificationStage::TransparencyVerified,
					format!(
						"inclusion verified in {log_origin} (leaf {leaf_index} of {tree_size})"
					),
					Some(root_hash),
				)
			}
			VerificationEvent::VerifyFrontend {
				asset_count,
				root_sha256,
				sri_checked,
			} => {
				self.claims.frontend_assets = ClaimStatus::Proven;
				let sri = if sri_checked { " with SRI" } else { "" };
				(
					VerificationStage::FrontendVerified,
					format!("matched {asset_count} live frontend assets{sri}"),
					Some(root_sha256),
				)
			}
			VerificationEvent::ReproduceSource {
				commit,
				executable_sha256,
				builder_image,
			} => {
				self.commit = Some(commit.clone());
				self.claims.source_reproduction = ClaimStatus::Proven;
				(
					VerificationStage::SourceReproduced,
					format!("reproduced commit {commit} in {builder_image}"),
					Some(executable_sha256),
				)
			}
			VerificationEvent::WitnessRuntime {
				witness_keyid,
				image_digest,
				runtime_class,
			} => {
				self.claims.backend_runtime = ClaimStatus::PlatformWitnessed;
				(
					VerificationStage::RuntimeWitnessed,
					format!(
						"platform witness {witness_keyid} attested {runtime_class} workload \
						 {image_digest}"
					),
					Some(image_digest),
				)
			}
			VerificationEvent::AttestHardware {
				tee_kind,
				measurement,
				enforced_client,
				..
			} => {
				self.claims.backend_runtime = ClaimStatus::Proven;
				self.enforced_client = enforced_client;
				(
					VerificationStage::HardwareAttested,
					format!("hardware {tee_kind} attestation bound to TLS session"),
					Some(measurement),
				)
			}
			VerificationEvent::CompleteAudit {
				tracking,
				obfuscation_findings,
				capabilities_sha256,
			} => {
				let status = if obfuscation_findings == 0 {
					ClaimStatus::AuditedInSource
				} else {
					ClaimStatus::Failed {
						reason: format!("{obfuscation_findings} obfuscation finding(s) detected"),
					}
				};
				self.claims.behavioral_audit = status;
				let next = if obfuscation_findings == 0 {
					VerificationStage::Audited
				} else {
					VerificationStage::Failed
				};
				(
					next,
					format!(
						"audit tracking={tracking}, obfuscation_findings={obfuscation_findings}"
					),
					Some(capabilities_sha256),
				)
			}
			VerificationEvent::Fail { claim, reason } => {
				self.claims.set(
					claim,
					ClaimStatus::Failed {
						reason: reason.clone(),
					},
				);
				(VerificationStage::Failed, reason, None)
			}
		}
	}
}

const fn event_name(event: &VerificationEvent) -> &'static str {
	match event {
		VerificationEvent::VerifyBundle { .. } => "verify_bundle",
		VerificationEvent::VerifyPolicy { .. } => "verify_policy",
		VerificationEvent::VerifyTransparency { .. } => "verify_transparency",
		VerificationEvent::VerifyFrontend { .. } => "verify_frontend",
		VerificationEvent::ReproduceSource { .. } => "reproduce_source",
		VerificationEvent::WitnessRuntime { .. } => "witness_runtime",
		VerificationEvent::AttestHardware { .. } => "attest_hardware",
		VerificationEvent::CompleteAudit { .. } => "complete_audit",
		VerificationEvent::Fail { .. } => "fail",
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn policy_event() -> VerificationEvent {
		VerificationEvent::VerifyPolicy {
			origin: "https://example.com".to_owned(),
			repository: "https://github.com/example/app".to_owned(),
			deployment: "production".to_owned(),
			sequence: 1,
			policy_sha256: "a".repeat(64),
			signer_keyid: "b".repeat(64),
			commit: "c".repeat(40),
		}
	}

	#[test]
	fn trust_level_advances_explicitly_through_every_tier() {
		let mut machine = VerificationMachine::new();
		assert_eq!(machine.stage(), VerificationStage::Idle);
		assert_eq!(machine.trust_level(), TrustLevel::Level0Unverified);

		// Prerequisite enforcement: cannot witness runtime before policy.
		let err = machine
			.apply(
				VerificationEvent::WitnessRuntime {
					witness_keyid: "1".repeat(64),
					image_digest: format!("sha256:{}", "2".repeat(64)),
					runtime_class: "gvisor".to_owned(),
				},
				10,
			)
			.unwrap_err();
		assert!(matches!(
			err,
			StateTransitionError::MissingPrerequisite { .. }
		));

		machine.apply(policy_event(), 100).unwrap();
		assert_eq!(machine.stage(), VerificationStage::PolicyVerified);
		assert_eq!(machine.trust_level(), TrustLevel::Level0Unverified);

		machine
			.apply(
				VerificationEvent::VerifyFrontend {
					asset_count: 4,
					root_sha256: "d".repeat(64),
					sri_checked: true,
				},
				101,
			)
			.unwrap();
		assert_eq!(machine.trust_level(), TrustLevel::Level1SourceReproducible);

		machine
			.apply(
				VerificationEvent::WitnessRuntime {
					witness_keyid: "1".repeat(64),
					image_digest: format!("sha256:{}", "2".repeat(64)),
					runtime_class: "gvisor".to_owned(),
				},
				102,
			)
			.unwrap();
		assert_eq!(machine.trust_level(), TrustLevel::Level2PlatformWitnessed);

		machine
			.apply(
				VerificationEvent::AttestHardware {
					tee_kind: "sev_snp".to_owned(),
					measurement: "e".repeat(64),
					tls_key_bound: true,
					enforced_client: false,
				},
				103,
			)
			.unwrap();
		assert_eq!(machine.trust_level(), TrustLevel::Level3HardwareAttested);

		machine
			.apply(
				VerificationEvent::AttestHardware {
					tee_kind: "sev_snp".to_owned(),
					measurement: "e".repeat(64),
					tls_key_bound: true,
					enforced_client: true,
				},
				104,
			)
			.unwrap();
		assert_eq!(machine.trust_level(), TrustLevel::Level4EnforcedClient);

		let report = machine.report();
		assert_eq!(report.transitions.len(), 5);
		assert!(report.not_verified.contains(&ClaimKind::TransparencyLog));
	}

	#[test]
	fn hardware_attestation_without_tls_binding_is_refused() {
		let mut machine = VerificationMachine::new();
		machine.apply(policy_event(), 100).unwrap();
		let err = machine
			.apply(
				VerificationEvent::AttestHardware {
					tee_kind: "sev_snp".to_owned(),
					measurement: "e".repeat(64),
					tls_key_bound: false,
					enforced_client: false,
				},
				101,
			)
			.unwrap_err();
		assert!(matches!(
			err,
			StateTransitionError::MissingPrerequisite { .. }
		));
	}

	#[test]
	fn failed_stage_is_terminal_and_drops_trust_to_zero() {
		let mut machine = VerificationMachine::new();
		machine.apply(policy_event(), 100).unwrap();
		machine
			.apply(
				VerificationEvent::Fail {
					claim: ClaimKind::FrontendAssets,
					reason: "served app.wasm differs from manifest".to_owned(),
				},
				101,
			)
			.unwrap();
		assert_eq!(machine.stage(), VerificationStage::Failed);
		assert_eq!(machine.trust_level(), TrustLevel::Level0Unverified);

		let err = machine
			.apply(
				VerificationEvent::CompleteAudit {
					tracking: "none".to_owned(),
					obfuscation_findings: 0,
					capabilities_sha256: "f".repeat(64),
				},
				102,
			)
			.unwrap_err();
		assert!(matches!(err, StateTransitionError::TerminalFailure { .. }));
	}
}
