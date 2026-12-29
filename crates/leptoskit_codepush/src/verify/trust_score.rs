//! Deterministic, fail-closed, anti-gaming Trust Score state machine.
//!
//! Answers two concrete questions for users and AI agents:
//! 1. *"How trustworthy is an analysis of this codebase and its live deployment?"*
//! 2. *"What exact steps will raise this project's trust score the most?"*
//!
//! The 100-point rubric spans four orthogonal pillars:
//! - **Codebase Auditability & Honesty** (25 pts)
//! - **Verifiable Routes, Contracts & Hardening** (25 pts)
//! - **Reproducible Supply Chain & Transparency** (20 pts)
//! - **Deployment & Runtime Attestation** (30 pts — large boost for
//!   platform-witnessed and confidential `LeptosKit` Cloud deployments)
//!
//! Anti-gaming invariants:
//! - Any tracking contradiction (`capability_mismatch`), response cloaking, or
//!   live verification tamper failure applies a heavy penalty and caps the
//!   score/grade at `F`.
//! - A remote `/.well-known/leptoskit/trust-score.json` is never trusted at
//!   face value: verifiers recompute the score independently and flag inflated
//!   self-reported scores.
//! - Confidential hardware points are only awarded in full when live RA-TLS
//!   hardware attestation actually succeeded (never mocked).

use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;

/// Format version of [`TrustScoreReport`].
pub const TRUST_SCORE_FORMAT_VERSION: u32 = 1;
/// Canonical kind identifier of [`TrustScoreReport`].
pub const TRUST_SCORE_KIND: &str = "leptoskit-trust-score";
/// DSSE MIME payload type for signed trust score artifacts.
pub const TRUST_SCORE_PAYLOAD_TYPE: &str = "application/vnd.leptoskit.trust-score+json";

/// Maximum points for Pillar 1: Codebase Auditability & Honesty.
pub const MAX_AUDITABILITY_POINTS: u8 = 25;
/// Maximum points for Pillar 2: Verifiable Routes, Contracts & Hardening.
pub const MAX_ROUTES_POINTS: u8 = 25;
/// Maximum points for Pillar 3: Reproducible Supply Chain & Transparency.
pub const MAX_SUPPLY_CHAIN_POINTS: u8 = 20;
/// Maximum points for Pillar 4: Deployment & Runtime Attestation.
pub const MAX_DEPLOYMENT_POINTS: u8 = 30;
/// Total maximum Trust Score.
pub const MAX_TRUST_SCORE: u8 =
	MAX_AUDITABILITY_POINTS + MAX_ROUTES_POINTS + MAX_SUPPLY_CHAIN_POINTS + MAX_DEPLOYMENT_POINTS;

/// Who computed or attested a [`TrustScoreReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustAuthority {
	/// Published by the application itself (informational until independently recomputed).
	SelfReported,
	/// Computed and witnessed by the `LeptosKit` Cloud platform edge.
	PlatformWitnessed,
	/// Computed independently by `lk verify score` or an external auditor agent.
	IndependentlyComputed,
}

/// Letter grade summarizing a Trust Score after anti-gaming caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TrustGrade {
	/// Score 0..=34, or any critical dishonesty / cloaking / live tamper failure.
	F,
	/// Score 35..=54, or unresolved anti-obfuscation violations.
	D,
	/// Score 55..=69.
	C,
	/// Score 70..=84.
	B,
	/// Score 85..=94.
	A,
	/// Score 95..=100 with zero dubious flags and hardware-attested runtime.
	#[serde(rename = "A+")]
	APlus,
}

impl TrustGrade {
	/// Printable grade label (`A+`, `A`, `B`, `C`, `D`, `F`).
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::APlus => "A+",
			Self::A => "A",
			Self::B => "B",
			Self::C => "C",
			Self::D => "D",
			Self::F => "F",
		}
	}

	/// Maps a raw 0..=100 score to its uncapped letter grade.
	#[must_use]
	pub const fn from_score(score: u8) -> Self {
		match score {
			95..=100 => Self::APlus,
			85..=94 => Self::A,
			70..=84 => Self::B,
			55..=69 => Self::C,
			35..=54 => Self::D,
			_ => Self::F,
		}
	}
}

/// Highest verification boundary established for the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustTier {
	/// No clean audit or signed release identity yet.
	Unverified,
	/// Clean, auditable codebase without full reproducible release bindings.
	Auditable,
	/// Reproducible release identity and verifiable routes, trusting the host operator.
	Reproducible,
	/// Platform-witnessed `LeptosKit` Cloud deployment with edge-owned attestations.
	PlatformWitnessed,
	/// Confidential computing hardware TEE with live verified RA-TLS.
	HardwareAttested,
	/// Hardware-attested backend paired with an independently enforced native client.
	EndToEndEnforced,
}

impl TrustTier {
	/// Stable lowercase identifier.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Unverified => "unverified",
			Self::Auditable => "auditable",
			Self::Reproducible => "reproducible",
			Self::PlatformWitnessed => "platform_witnessed",
			Self::HardwareAttested => "hardware_attested",
			Self::EndToEndEnforced => "end_to_end_enforced",
		}
	}
}

/// One of the four scoring pillars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PillarId {
	/// Static auditability, anti-obfuscation lints, and declared capability honesty.
	CodebaseAuditability,
	/// `/.well-known/leptoskit/*` routes, RFC 9421 receipts, typed RPCs, SRI & CSP.
	VerifiableRoutesAndHardening,
	/// Canonical public repo, pinned keys/builder, approvers, and transparency log.
	SupplyChainAndTransparency,
	/// Deployment target, `LeptosKit` Cloud witness, egress policy, and RA-TLS.
	DeploymentAndAttestation,
}

impl PillarId {
	/// Human-readable title for terminal and JSON reports.
	#[must_use]
	pub const fn label(self) -> &'static str {
		match self {
			Self::CodebaseAuditability => "Codebase Auditability & Honesty",
			Self::VerifiableRoutesAndHardening => "Verifiable Routes, Contracts & Hardening",
			Self::SupplyChainAndTransparency => "Reproducible Supply Chain & Transparency",
			Self::DeploymentAndAttestation => "Deployment & Runtime Attestation",
		}
	}
}

/// Deployment target posture evaluated in Pillar 4.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentTarget {
	/// Local project or unconfigured deployment target.
	#[default]
	LocalOrUnknown,
	/// Self-hosted infrastructure (`lk infra` or custom server) without a Cloud witness.
	SelfHosted,
	/// `LeptosKit` Cloud without `[cloud.verify]` enabled.
	LeptosKitCloudStandard,
	/// `LeptosKit` Cloud with `[cloud.verify] enabled = true, mode = "witnessed"`.
	LeptosKitCloudWitnessed,
	/// `LeptosKit` Cloud with `[cloud.verify] enabled = true, mode = "confidential"`.
	LeptosKitCloudConfidential,
}

/// Explicit stage of [`TrustScoreMachine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustScoreStage {
	/// Fresh state machine before any pillar has been evaluated.
	Initial,
	/// Pillar 1 (Codebase Auditability) has been evaluated.
	SourceEvaluated,
	/// Pillar 2 (Verifiable Routes & Hardening) has been evaluated.
	RoutesEvaluated,
	/// Pillar 3 (Supply Chain & Transparency) has been evaluated.
	SupplyChainEvaluated,
	/// Pillar 4 (Deployment & Runtime Attestation) has been evaluated.
	DeploymentEvaluated,
	/// Final [`TrustScoreReport`] has been sealed.
	Finalized,
	/// State machine rejected an invalid transition.
	Failed,
}

/// Error returned when driving [`TrustScoreMachine`] out of order.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TrustScoreError {
	/// An evaluation step was invoked from an unexpected stage.
	#[error(
		"invalid trust score transition from `{from:?}` on `{event}` (expected `{expected:?}`)"
	)]
	InvalidTransition {
		/// Current stage when the invalid call occurred.
		from: TrustScoreStage,
		/// Required stage for this call.
		expected: TrustScoreStage,
		/// Event name attempted.
		event: &'static str,
	},
}

/// Inputs for Pillar 1: Codebase Auditability & Honesty.
#[expect(
	clippy::struct_excessive_bools,
	reason = "flat serde wire record of independent static audit observations"
)]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAuditInput {
	/// `AuditMachine` verdict is `Clean`.
	pub verdict_clean: bool,
	/// `AuditMachine` verdict is `Warnings` (zero critical findings).
	pub verdict_warnings: bool,
	/// `AuditMachine` verdict is `Dubious`.
	pub verdict_dubious: bool,
	/// `Cargo.lock` contains telemetry crates contradicting `tracking = "none"`.
	pub capability_mismatch: bool,
	/// `no_response_cloaking` triggered on source files.
	pub response_cloaking: bool,
	/// Count of other critical anti-obfuscation findings (`eval`, inline JS, etc.).
	pub other_critical_findings: usize,
	/// `[lint] auditability = "strict"` is enabled in `leptoskit.toml`.
	pub auditability_strict: bool,
	/// `[lint] auditability = "standard"` is enabled in `leptoskit.toml`.
	pub auditability_standard: bool,
	/// `[lint] markup = "builder"` is configured (default).
	pub markup_builder: bool,
	/// `[verify.capabilities]` is explicitly configured.
	pub capabilities_declared: bool,
	/// `[verify.capabilities.secrets]` documents secret names & purposes (or no secrets exist).
	pub secrets_documented: bool,
	/// `Cargo.lock` is present and committed.
	pub has_cargo_lock: bool,
	/// Number of custom `build.rs` scripts in the workspace.
	pub build_script_count: usize,
	/// Count of `unsafe` occurrences scanned across `.rs` sources.
	pub unsafe_occurrences: usize,
}

/// Inputs for Pillar 2: Verifiable Routes, Contracts & Hardening.
#[expect(
	clippy::struct_excessive_bools,
	reason = "flat serde wire record of independent verifiable route and hardening checks"
)]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutesHardeningInput {
	/// Server source mounts `verification_router` / `/.well-known/leptoskit/*`.
	pub well_known_wired: bool,
	/// Live probe verified `/.well-known/leptoskit/*` artifacts against pinned keys.
	pub well_known_live_verified: bool,
	/// `[verify.capabilities].receipts = true`.
	pub receipts_configured: bool,
	/// Server source wires `signed_receipts_middleware` / `ReceiptSigner`.
	pub receipts_wired: bool,
	/// Live probe verified a nonce-bound RFC 9421 / RFC 9530 HTTP receipt.
	pub receipts_live_verified: bool,
	/// Project defines typed `leptoskit_rpc` / `#[rpc::query]` / `#[rpc::mutation]` / `#[api]` routes.
	pub typed_rpc_contracts: bool,
	/// Server calls `export_if_requested()` or policy pins `api_spec_sha256`.
	pub rpc_spec_exported_or_pinned: bool,
	/// `[verify.capabilities].sri = true` or `ShellOptions::integrity_map` wired.
	pub sri_enabled: bool,
	/// Live probe verified `integrity="sha384-..."` and exact asset bytes.
	pub sri_live_verified: bool,
	/// `[verify.capabilities].strict_csp = true` or `strict_csp_layer` wired.
	pub strict_csp_enabled: bool,
	/// Live probe verified a strict `Content-Security-Policy` response header.
	pub strict_csp_live_verified: bool,
	/// Optional live verification tamper / mismatch failure message.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub live_tamper_or_failure: Option<String>,
}

/// Inputs for Pillar 3: Reproducible Supply Chain & Transparency.
#[expect(
	clippy::struct_excessive_bools,
	reason = "flat serde wire record of independent supply-chain and transparency checks"
)]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplyChainInput {
	/// Canonical public GitHub repository declared in `[verify]` or `[cloud.verify]`.
	pub has_public_github_repo: bool,
	/// Canonical HTTPS `origins` declared in `[verify]`.
	pub has_canonical_origins: bool,
	/// One or more Ed25519 keys pinned in `[verify].deployment_keys`.
	pub has_pinned_deployment_keys: bool,
	/// Digest-pinned `@sha256:...` container image declared in `[verify].builder_image`.
	pub has_pinned_builder_image: bool,
	/// Independent rebuild `approvers` + `threshold >= 1` configured.
	pub has_independent_approvers: bool,
	/// Reproducible build recipe, `[cloud.verify].require_reproducible`, or `[codepush.provenance]`.
	pub has_reproducible_or_codepush_provenance: bool,
	/// `[verify.transparency_log]` or `[cloud.verify].transparency_log = true` configured.
	pub transparency_configured: bool,
	/// Live RFC 6962 checkpoint inclusion & consistency verified.
	pub transparency_live_verified: bool,
}

/// Inputs for Pillar 4: Deployment & Runtime Attestation.
#[expect(
	clippy::struct_excessive_bools,
	reason = "flat serde wire record of independent deployment and runtime attestation observations"
)]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeploymentAttestationInput {
	/// Configured or observed deployment target.
	pub target: DeploymentTarget,
	/// Signed DSSE `deployment.json` verified live against pinned keys.
	pub signed_policy_live_verified: bool,
	/// Edge-owned `/.well-known/leptoskit/cloud-attestation.json` verified live.
	pub cloud_witness_live_verified: bool,
	/// `[cloud.verify].require_reproducible = true`.
	pub cloud_require_reproducible: bool,
	/// `[cloud.verify].egress_allowlist` restricts server egress to explicit public CIDRs.
	pub cloud_egress_allowlist: bool,
	/// `[cloud.verify].transparency_log = true`.
	pub cloud_transparency_log: bool,
	/// Live hardware RA-TLS session verified via [`crate::verify::AttestedSessionMachine`].
	pub hardware_ratls_live_verified: bool,
	/// Native desktop/mobile client enforces `[codepush.provenance]` + `PluginPolicy`.
	pub enforced_native_client: bool,
	/// Optional score claimed by a remote `/.well-known/leptoskit/trust-score.json`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub remote_claimed_score: Option<u8>,
}

/// One scored factor inside a pillar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScoreFactor {
	/// Stable machine-readable factor identifier.
	pub id: String,
	/// Human-readable description.
	pub label: String,
	/// Points earned for this factor.
	pub earned: u8,
	/// Maximum possible points for this factor.
	pub max: u8,
	/// Whether this factor was verified against a live origin (vs. static/config only).
	pub verified_live: bool,
	/// Concise explanation of the awarded score.
	pub detail: String,
}

/// Score summary for one pillar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PillarScore {
	/// Pillar identifier.
	pub pillar: PillarId,
	/// Human-readable pillar title.
	pub label: String,
	/// Points earned in this pillar.
	pub earned: u8,
	/// Maximum points available in this pillar.
	pub max: u8,
	/// Detailed breakdown of each factor.
	pub factors: Vec<ScoreFactor>,
}

/// Anti-gaming penalty or score cap applied for dishonest or failing evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScorePenalty {
	/// Stable penalty identifier.
	pub id: String,
	/// Plain-English explanation of why this penalty applied.
	pub reason: String,
	/// Points subtracted from the raw total.
	pub points_deducted: u8,
	/// Optional maximum score cap enforced while this penalty is active.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub score_cap: Option<u8>,
	/// Optional maximum letter grade cap enforced while this penalty is active.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub grade_cap: Option<TrustGrade>,
}

/// Prioritized, actionable step to raise a project's Trust Score.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeRecommendation {
	/// Stable recommendation identifier.
	pub id: String,
	/// Short title.
	pub title: String,
	/// Pillar improved by this step.
	pub pillar: PillarId,
	/// Additional points unlocked by completing this step.
	pub potential_gain: u8,
	/// Exact config snippet, Rust API, or CLI command to run.
	pub action: String,
	/// Why this step strengthens verifiability.
	pub why: String,
}

/// Comparison between a remote site's published `trust-score.json` and the
/// verifier's independently computed score.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteScoreComparison {
	/// Score advertised by `/.well-known/leptoskit/trust-score.json`.
	pub claimed_score: u8,
	/// Score independently recomputed by the verifier.
	pub computed_score: u8,
	/// Whether the remote site overstated its own score by more than 5 points.
	pub inflated: bool,
	/// Human-readable comparison summary.
	pub detail: String,
}

/// One observable transition recorded by [`TrustScoreMachine`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustScoreTransition {
	/// Stage prior to the event.
	pub from: TrustScoreStage,
	/// Stage after the event.
	pub to: TrustScoreStage,
	/// Event identifier.
	pub event: String,
	/// Signed point delta applied during this transition.
	pub delta: i16,
	/// Concise rationale for the audit trail.
	pub detail: String,
}

/// Complete, canonical, JSON-serializable Trust Score report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustScoreReport {
	/// Always [`TRUST_SCORE_FORMAT_VERSION`].
	pub format_version: u32,
	/// Always [`TRUST_SCORE_KIND`].
	pub kind: String,
	/// Optional project name from `leptoskit.toml`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub project: Option<String>,
	/// Optional live origin evaluated.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub origin: Option<String>,
	/// Optional canonical public GitHub repository URL.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub repository: Option<String>,
	/// Authority that produced this report.
	pub authority: TrustAuthority,
	/// Final Trust Score after penalties and caps (`0..=100`).
	pub score: u8,
	/// Maximum possible score (`100`).
	pub max_score: u8,
	/// Unpenalized sum across all four pillars (`0..=100`).
	pub raw_score: u8,
	/// Final letter grade (`A+`..`F`).
	pub grade: TrustGrade,
	/// Highest cryptographically or structurally established trust tier.
	pub tier: TrustTier,
	/// True whenever anti-gaming penalties flagged deceptive/tampered behavior.
	pub dubious: bool,
	/// Itemized scores across all four pillars.
	pub pillars: Vec<PillarScore>,
	/// Active anti-gaming penalties and caps.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub penalties: Vec<ScorePenalty>,
	/// Actionable upgrade steps sorted by highest `potential_gain` first.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub recommendations: Vec<UpgradeRecommendation>,
	/// Concrete claims established during scoring.
	pub verified_claims: Vec<String>,
	/// Concrete boundaries that remain unverified or trust assumptions.
	pub not_verified: Vec<String>,
	/// Comparison against a remote site's advertised `trust-score.json`, if fetched.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub remote_comparison: Option<RemoteScoreComparison>,
	/// Full observable transition audit trail from [`TrustScoreMachine`].
	pub transitions: Vec<TrustScoreTransition>,
}

impl TrustScoreReport {
	/// Clones or updates this report's [`TrustAuthority`] (for example tagging
	/// an app-served `/.well-known/leptoskit/trust-score.json` as [`TrustAuthority::SelfReported`]).
	#[must_use]
	pub fn with_authority(mut self, authority: TrustAuthority) -> Self {
		self.authority = authority;
		self
	}

	/// Deterministic SHA-256 hex digest of the canonical compact JSON bytes.
	///
	/// # Errors
	///
	/// Returns [`serde_json::Error`] if serialization fails.
	pub fn canonical_sha256(&self) -> Result<String, serde_json::Error> {
		let bytes = serde_json::to_vec(self)?;
		Ok(hex::encode(Sha256::digest(&bytes)))
	}
}

/// Fail-closed observable state machine computing a [`TrustScoreReport`].
#[expect(
	clippy::struct_excessive_bools,
	reason = "state machine accumulates orthogonal verification flags across four stages"
)]
#[derive(Debug, Clone)]
pub struct TrustScoreMachine {
	stage: TrustScoreStage,
	project: Option<String>,
	origin: Option<String>,
	repository: Option<String>,
	pillars: Vec<PillarScore>,
	penalties: Vec<ScorePenalty>,
	recommendations: Vec<UpgradeRecommendation>,
	verified_claims: Vec<String>,
	not_verified: Vec<String>,
	transitions: Vec<TrustScoreTransition>,
	source_clean: bool,
	routes_live_verified: bool,
	reproducible_ready: bool,
	deployment_target: DeploymentTarget,
	cloud_witness_verified: bool,
	hardware_ratls_verified: bool,
	enforced_native_client: bool,
	remote_claimed_score: Option<u8>,
	dubious: bool,
}

impl TrustScoreMachine {
	/// Starts a new Trust Score evaluation in [`TrustScoreStage::Initial`].
	#[must_use]
	pub fn new(
		project: Option<String>,
		origin: Option<String>,
		repository: Option<String>,
	) -> Self {
		Self {
			stage: TrustScoreStage::Initial,
			project,
			origin,
			repository,
			pillars: Vec::with_capacity(4),
			penalties: Vec::new(),
			recommendations: Vec::new(),
			verified_claims: Vec::new(),
			not_verified: Vec::new(),
			transitions: Vec::new(),
			source_clean: false,
			routes_live_verified: false,
			reproducible_ready: false,
			deployment_target: DeploymentTarget::LocalOrUnknown,
			cloud_witness_verified: false,
			hardware_ratls_verified: false,
			enforced_native_client: false,
			remote_claimed_score: None,
			dubious: false,
		}
	}

	/// Returns the current stage of the state machine.
	#[must_use]
	pub const fn stage(&self) -> TrustScoreStage {
		self.stage
	}

	/// Evaluates Pillar 1 (`Initial -> SourceEvaluated`).
	///
	/// # Errors
	///
	/// Returns [`TrustScoreError::InvalidTransition`] if not in [`TrustScoreStage::Initial`].
	pub fn evaluate_source(&mut self, input: &SourceAuditInput) -> Result<(), TrustScoreError> {
		self.expect_stage(TrustScoreStage::Initial, "evaluate_source")?;

		let mut factors = Vec::with_capacity(4);
		let audit_pts =
			score_audit_verdict(input, &mut self.verified_claims, &mut self.not_verified);
		factors.push(ScoreFactor {
			id: "clean_audit".to_owned(),
			label: "Static anti-obfuscation & tracking consistency audit".to_owned(),
			earned: audit_pts,
			max: 12,
			verified_live: false,
			detail: audit_verdict_detail(input),
		});

		let lint_pts = score_lint_posture(input, &mut self.recommendations);
		factors.push(ScoreFactor {
			id: "strict_auditability_lints".to_owned(),
			label: "Strict auditability & builder lints".to_owned(),
			earned: lint_pts,
			max: 5,
			verified_live: false,
			detail: lint_posture_detail(input),
		});

		let cap_pts = score_capabilities(input, &mut self.recommendations);
		factors.push(ScoreFactor {
			id: "declared_capabilities".to_owned(),
			label: "Declared [verify.capabilities] privacy & secrets contract".to_owned(),
			earned: cap_pts,
			max: 5,
			verified_live: false,
			detail: capabilities_detail(input),
		});

		let surface_pts = score_build_surface(input, &mut self.recommendations);
		factors.push(ScoreFactor {
			id: "transparent_build_surface".to_owned(),
			label: "Committed Cargo.lock & bounded unsafe/build.rs surface".to_owned(),
			earned: surface_pts,
			max: 3,
			verified_live: false,
			detail: format!(
				"Cargo.lock={}, build.rs={}, unsafe={}",
				input.has_cargo_lock, input.build_script_count, input.unsafe_occurrences
			),
		});

		self.record_source_penalties(input);
		self.source_clean = input.verdict_clean && !input.verdict_dubious;

		let earned = sum_factors(&factors, MAX_AUDITABILITY_POINTS);
		self.pillars.push(PillarScore {
			pillar: PillarId::CodebaseAuditability,
			label: PillarId::CodebaseAuditability.label().to_owned(),
			earned,
			max: MAX_AUDITABILITY_POINTS,
			factors,
		});
		self.advance(
			TrustScoreStage::SourceEvaluated,
			"evaluate_source",
			i16::from(earned),
			format!("Codebase auditability scored {earned}/{MAX_AUDITABILITY_POINTS}"),
		);
		Ok(())
	}

	/// Evaluates Pillar 2 (`SourceEvaluated -> RoutesEvaluated`).
	///
	/// # Errors
	///
	/// Returns [`TrustScoreError::InvalidTransition`] if not in [`TrustScoreStage::SourceEvaluated`].
	pub fn evaluate_routes(&mut self, input: &RoutesHardeningInput) -> Result<(), TrustScoreError> {
		self.expect_stage(TrustScoreStage::SourceEvaluated, "evaluate_routes")?;

		let mut factors = Vec::with_capacity(4);
		let wk_pts = score_well_known_routes(
			input,
			&mut self.verified_claims,
			&mut self.not_verified,
			&mut self.recommendations,
		);
		factors.push(ScoreFactor {
			id: "well_known_routes".to_owned(),
			label: "Verifiable /.well-known/leptoskit/* endpoints".to_owned(),
			earned: wk_pts,
			max: 8,
			verified_live: input.well_known_live_verified,
			detail: if input.well_known_live_verified {
				"Well-known verification endpoints verified live".to_owned()
			} else if input.well_known_wired {
				"verification_router detected in source (run with --origin to verify live)"
					.to_owned()
			} else {
				"No verification_router detected".to_owned()
			},
		});

		let receipt_pts =
			score_signed_receipts(input, &mut self.verified_claims, &mut self.recommendations);
		factors.push(ScoreFactor {
			id: "signed_http_receipts".to_owned(),
			label: "RFC 9421 / RFC 9530 signed HTTP receipts".to_owned(),
			earned: receipt_pts,
			max: 6,
			verified_live: input.receipts_live_verified,
			detail: receipts_detail(input),
		});

		let rpc_pts = score_rpc_contracts(input, &mut self.recommendations);
		factors.push(ScoreFactor {
			id: "verifiable_rpc_contracts".to_owned(),
			label: "Typed verifiable RPC contracts & schema export".to_owned(),
			earned: rpc_pts,
			max: 5,
			verified_live: false,
			detail: rpc_detail(input),
		});

		let sri_csp_pts =
			score_sri_and_csp(input, &mut self.verified_claims, &mut self.recommendations);
		factors.push(ScoreFactor {
			id: "sri_and_strict_csp".to_owned(),
			label: "Subresource Integrity (SHA-384) & strict CSP".to_owned(),
			earned: sri_csp_pts,
			max: 6,
			verified_live: input.sri_live_verified && input.strict_csp_live_verified,
			detail: format!(
				"sri={} (live={}), strict_csp={} (live={})",
				input.sri_enabled,
				input.sri_live_verified,
				input.strict_csp_enabled,
				input.strict_csp_live_verified
			),
		});

		if let Some(reason) = &input.live_tamper_or_failure {
			self.dubious = true;
			self.penalties.push(ScorePenalty {
				id: "live_verification_failed".to_owned(),
				reason: format!("Live deployment verification failed: {reason}"),
				points_deducted: 50,
				score_cap: Some(10),
				grade_cap: Some(TrustGrade::F),
			});
		}

		self.routes_live_verified =
			input.well_known_live_verified && input.live_tamper_or_failure.is_none();

		let earned = sum_factors(&factors, MAX_ROUTES_POINTS);
		self.pillars.push(PillarScore {
			pillar: PillarId::VerifiableRoutesAndHardening,
			label: PillarId::VerifiableRoutesAndHardening.label().to_owned(),
			earned,
			max: MAX_ROUTES_POINTS,
			factors,
		});
		self.advance(
			TrustScoreStage::RoutesEvaluated,
			"evaluate_routes",
			i16::from(earned),
			format!("Verifiable routes & hardening scored {earned}/{MAX_ROUTES_POINTS}"),
		);
		Ok(())
	}

	/// Evaluates Pillar 3 (`RoutesEvaluated -> SupplyChainEvaluated`).
	///
	/// # Errors
	///
	/// Returns [`TrustScoreError::InvalidTransition`] if not in [`TrustScoreStage::RoutesEvaluated`].
	pub fn evaluate_supply_chain(
		&mut self,
		input: &SupplyChainInput,
	) -> Result<(), TrustScoreError> {
		self.expect_stage(TrustScoreStage::RoutesEvaluated, "evaluate_supply_chain")?;

		let mut factors = Vec::with_capacity(3);
		let id_pts = score_verify_identity(input, &mut self.recommendations);
		factors.push(ScoreFactor {
			id: "pinned_verify_identity".to_owned(),
			label: "Canonical repository, origins, pinned keys & builder image".to_owned(),
			earned: id_pts,
			max: 8,
			verified_live: false,
			detail: format!(
				"repo={}, origins={}, keys={}, builder_image={}",
				input.has_public_github_repo,
				input.has_canonical_origins,
				input.has_pinned_deployment_keys,
				input.has_pinned_builder_image
			),
		});

		let repro_pts = score_reproducibility(input, &mut self.recommendations);
		factors.push(ScoreFactor {
			id: "independent_reproducibility".to_owned(),
			label: "Reproducible build provenance & independent approvers".to_owned(),
			earned: repro_pts,
			max: 6,
			verified_live: false,
			detail: format!(
				"approvers={}, reproducible_or_provenance={}",
				input.has_independent_approvers, input.has_reproducible_or_codepush_provenance
			),
		});

		let log_pts = score_transparency_log(
			input,
			&mut self.verified_claims,
			&mut self.not_verified,
			&mut self.recommendations,
		);
		factors.push(ScoreFactor {
			id: "transparency_log".to_owned(),
			label: "RFC 6962 append-only Merkle transparency log".to_owned(),
			earned: log_pts,
			max: 6,
			verified_live: input.transparency_live_verified,
			detail: if input.transparency_live_verified {
				"RFC 6962 inclusion & consistency proof verified live".to_owned()
			} else if input.transparency_configured {
				"Transparency log configured (not yet verified live)".to_owned()
			} else {
				"No transparency log configured".to_owned()
			},
		});

		self.reproducible_ready = input.has_public_github_repo
			&& input.has_pinned_deployment_keys
			&& (input.has_reproducible_or_codepush_provenance || input.has_pinned_builder_image);

		let earned = sum_factors(&factors, MAX_SUPPLY_CHAIN_POINTS);
		self.pillars.push(PillarScore {
			pillar: PillarId::SupplyChainAndTransparency,
			label: PillarId::SupplyChainAndTransparency.label().to_owned(),
			earned,
			max: MAX_SUPPLY_CHAIN_POINTS,
			factors,
		});
		self.advance(
			TrustScoreStage::SupplyChainEvaluated,
			"evaluate_supply_chain",
			i16::from(earned),
			format!("Supply chain & transparency scored {earned}/{MAX_SUPPLY_CHAIN_POINTS}"),
		);
		Ok(())
	}

	/// Evaluates Pillar 4 (`SupplyChainEvaluated -> DeploymentEvaluated`).
	///
	/// # Errors
	///
	/// Returns [`TrustScoreError::InvalidTransition`] if not in
	/// [`TrustScoreStage::SupplyChainEvaluated`].
	pub fn evaluate_deployment(
		&mut self,
		input: &DeploymentAttestationInput,
	) -> Result<(), TrustScoreError> {
		self.expect_stage(TrustScoreStage::SupplyChainEvaluated, "evaluate_deployment")?;

		self.deployment_target = input.target;
		self.cloud_witness_verified = input.cloud_witness_live_verified;
		self.hardware_ratls_verified = input.hardware_ratls_live_verified;
		self.enforced_native_client = input.enforced_native_client;
		self.remote_claimed_score = input.remote_claimed_score;

		let factors = score_deployment_pillar(
			input,
			&mut self.verified_claims,
			&mut self.not_verified,
			&mut self.recommendations,
		);

		let earned = sum_factors(&factors, MAX_DEPLOYMENT_POINTS);
		self.pillars.push(PillarScore {
			pillar: PillarId::DeploymentAndAttestation,
			label: PillarId::DeploymentAndAttestation.label().to_owned(),
			earned,
			max: MAX_DEPLOYMENT_POINTS,
			factors,
		});
		self.advance(
			TrustScoreStage::DeploymentEvaluated,
			"evaluate_deployment",
			i16::from(earned),
			format!(
				"Deployment & attestation ({:?}) scored {earned}/{MAX_DEPLOYMENT_POINTS}",
				input.target
			),
		);
		Ok(())
	}

	/// Seals the state machine (`DeploymentEvaluated -> Finalized`), applies
	/// anti-gaming caps, compares against any remote claimed score, and sorts
	/// upgrade recommendations by highest point gain.
	///
	/// # Errors
	///
	/// Returns [`TrustScoreError::InvalidTransition`] if all 4 pillars have
	/// not yet been evaluated.
	pub fn finalize(
		mut self,
		authority: TrustAuthority,
	) -> Result<TrustScoreReport, TrustScoreError> {
		self.expect_stage(TrustScoreStage::DeploymentEvaluated, "finalize")?;

		let raw_score: u8 = self
			.pillars
			.iter()
			.map(|pillar| pillar.earned)
			.fold(0_u8, u8::saturating_add)
			.min(MAX_TRUST_SCORE);

		let (mut score, mut grade) = apply_penalties(raw_score, &self.penalties);

		let remote_comparison = self.remote_claimed_score.map(|claimed| {
			let inflated = claimed > score.saturating_add(5);
			let detail = if inflated {
				format!(
					"Remote /.well-known/leptoskit/trust-score.json claimed {claimed}/100, \
					 exceeding independently computed {score}/100"
				)
			} else {
				format!(
					"Remote /.well-known/leptoskit/trust-score.json ({claimed}/100) matches \
					 independently computed {score}/100 within tolerance"
				)
			};

			if inflated {
				self.dubious = true;
				self.penalties.push(ScorePenalty {
					id: "inflated_remote_score".to_owned(),
					reason: detail.clone(),
					points_deducted: 10,
					score_cap: None,
					grade_cap: Some(TrustGrade::D),
				});
			}

			RemoteScoreComparison {
				claimed_score: claimed,
				computed_score: score,
				inflated,
				detail,
			}
		});

		if remote_comparison.as_ref().is_some_and(|c| c.inflated) {
			let recomputed = apply_penalties(raw_score, &self.penalties);
			score = recomputed.0;
			grade = recomputed.1;
		}

		// Grade A+ strictly requires zero dubious flags and verified hardware RA-TLS.
		if grade == TrustGrade::APlus && (self.dubious || !self.hardware_ratls_verified) {
			grade = TrustGrade::A;
		}

		let tier = self.compute_tier();
		self.recommendations.sort_by(|a, b| {
			b.potential_gain
				.cmp(&a.potential_gain)
				.then_with(|| a.id.cmp(&b.id))
		});

		self.advance(
			TrustScoreStage::Finalized,
			"finalize",
			i16::from(score) - i16::from(raw_score),
			format!(
				"Finalized score {score}/{MAX_TRUST_SCORE} (grade {}, tier {})",
				grade.as_str(),
				tier.as_str()
			),
		);

		Ok(TrustScoreReport {
			format_version: TRUST_SCORE_FORMAT_VERSION,
			kind: TRUST_SCORE_KIND.to_owned(),
			project: self.project,
			origin: self.origin,
			repository: self.repository,
			authority,
			score,
			max_score: MAX_TRUST_SCORE,
			raw_score,
			grade,
			tier,
			dubious: self.dubious,
			pillars: self.pillars,
			penalties: self.penalties,
			recommendations: self.recommendations,
			verified_claims: self.verified_claims,
			not_verified: self.not_verified,
			remote_comparison,
			transitions: self.transitions,
		})
	}

	fn expect_stage(
		&mut self,
		expected: TrustScoreStage,
		event: &'static str,
	) -> Result<(), TrustScoreError> {
		if self.stage != expected {
			let from = self.stage;
			self.stage = TrustScoreStage::Failed;
			self.transitions.push(TrustScoreTransition {
				from,
				to: TrustScoreStage::Failed,
				event: event.to_owned(),
				delta: 0,
				detail: format!("rejected `{event}` from `{from:?}` (expected `{expected:?}`)"),
			});
			return Err(TrustScoreError::InvalidTransition {
				from,
				expected,
				event,
			});
		}

		Ok(())
	}

	fn advance(&mut self, to: TrustScoreStage, event: &str, delta: i16, detail: String) {
		let from = self.stage;
		self.stage = to;
		self.transitions.push(TrustScoreTransition {
			from,
			to,
			event: event.to_owned(),
			delta,
			detail,
		});
	}

	fn record_source_penalties(&mut self, input: &SourceAuditInput) {
		if input.capability_mismatch {
			self.dubious = true;
			self.penalties.push(ScorePenalty {
				id: "capability_mismatch".to_owned(),
				reason: "Cargo.lock links analytics/telemetry crates while [verify.capabilities] \
				         declares tracking = \"none\""
					.to_owned(),
				points_deducted: 40,
				score_cap: Some(25),
				grade_cap: Some(TrustGrade::F),
			});
		}

		if input.response_cloaking {
			self.dubious = true;
			self.penalties.push(ScorePenalty {
				id: "response_cloaking".to_owned(),
				reason: "Source contains response-cloaking logic branching on scanner/verifier \
				         request headers"
					.to_owned(),
				points_deducted: 50,
				score_cap: Some(15),
				grade_cap: Some(TrustGrade::F),
			});
		}

		if input.other_critical_findings > 0 {
			self.dubious = true;
			let penalty = u8::try_from(input.other_critical_findings.saturating_mul(15))
				.unwrap_or(45)
				.min(45);
			self.penalties.push(ScorePenalty {
				id: "anti_obfuscation_violations".to_owned(),
				reason: format!(
					"{} unresolved anti-obfuscation finding(s) detected by `lk verify audit`",
					input.other_critical_findings
				),
				points_deducted: penalty,
				score_cap: Some(45),
				grade_cap: Some(TrustGrade::D),
			});
		}
	}

	fn compute_tier(&self) -> TrustTier {
		if self.dubious {
			return TrustTier::Unverified;
		}

		if self.hardware_ratls_verified && self.enforced_native_client {
			return TrustTier::EndToEndEnforced;
		}

		if self.hardware_ratls_verified {
			return TrustTier::HardwareAttested;
		}

		if self.cloud_witness_verified
			|| matches!(
				self.deployment_target,
				DeploymentTarget::LeptosKitCloudWitnessed
					| DeploymentTarget::LeptosKitCloudConfidential
			) {
			return TrustTier::PlatformWitnessed;
		}

		if self.routes_live_verified || self.reproducible_ready {
			return TrustTier::Reproducible;
		}

		if self.source_clean {
			return TrustTier::Auditable;
		}

		TrustTier::Unverified
	}
}

fn sum_factors(factors: &[ScoreFactor], max: u8) -> u8 {
	factors
		.iter()
		.map(|factor| factor.earned)
		.fold(0_u8, u8::saturating_add)
		.min(max)
}

fn apply_penalties(raw_score: u8, penalties: &[ScorePenalty]) -> (u8, TrustGrade) {
	let total_deducted = penalties
		.iter()
		.map(|p| p.points_deducted)
		.fold(0_u8, u8::saturating_add);
	let mut score = raw_score.saturating_sub(total_deducted);

	for penalty in penalties {
		if let Some(cap) = penalty.score_cap {
			score = score.min(cap);
		}
	}

	let mut grade = TrustGrade::from_score(score);

	for penalty in penalties {
		if let Some(cap) = penalty.grade_cap
			&& grade > cap
		{
			grade = cap;
		}
	}

	(score, grade)
}

fn score_audit_verdict(
	input: &SourceAuditInput,
	verified: &mut Vec<String>,
	not_verified: &mut Vec<String>,
) -> u8 {
	if input.verdict_dubious {
		not_verified.push("Codebase audit flagged dubious tracking or obfuscation".to_owned());
		0
	} else if input.verdict_clean {
		verified.push("Clean static anti-obfuscation & Cargo.lock tracking audit".to_owned());
		12
	} else if input.verdict_warnings {
		verified.push("Static audit passed with non-critical warnings".to_owned());
		6
	} else {
		not_verified.push("Static codebase audit did not complete cleanly".to_owned());
		0
	}
}

fn audit_verdict_detail(input: &SourceAuditInput) -> String {
	if input.verdict_dubious {
		"Audit verdict: Dubious (critical tracking mismatch or obfuscation detected)".to_owned()
	} else if input.verdict_clean {
		"Audit verdict: Clean (zero anti-obfuscation or tracking violations)".to_owned()
	} else if input.verdict_warnings {
		"Audit verdict: Warnings (review build.rs / unsafe / missing [verify] notices)".to_owned()
	} else {
		"Audit not completed".to_owned()
	}
}

fn score_lint_posture(
	input: &SourceAuditInput,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> u8 {
	let pts = if input.auditability_strict && input.markup_builder {
		5
	} else if input.auditability_standard && input.markup_builder {
		3
	} else {
		u8::from(input.markup_builder)
	};

	if pts < 5 {
		recommendations.push(UpgradeRecommendation {
			id: "enable_strict_auditability_lints".to_owned(),
			title: "Enable strict anti-obfuscation lints in leptoskit.toml".to_owned(),
			pillar: PillarId::CodebaseAuditability,
			potential_gain: 5 - pts,
			action: "Add `[lint]\\nmarkup = \"builder\"\\nauditability = \"strict\"` to \
			         leptoskit.toml and run `lk lint --deny-warnings`."
				.to_owned(),
			why: "Prevents dynamic eval, opaque inline JS, unpinned scripts, response cloaking, \
			      raw secret env reads, and networked build scripts at compile/CI time."
				.to_owned(),
		});
	}

	pts
}

fn lint_posture_detail(input: &SourceAuditInput) -> String {
	format!(
		"markup_builder={}, auditability={}",
		input.markup_builder,
		if input.auditability_strict {
			"strict"
		} else if input.auditability_standard {
			"standard"
		} else {
			"off"
		}
	)
}

fn score_capabilities(
	input: &SourceAuditInput,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> u8 {
	let mut pts = 0_u8;

	if input.capabilities_declared {
		pts += 3;
	}

	if input.secrets_documented {
		pts += 2;
	}

	if pts < 5 {
		recommendations.push(UpgradeRecommendation {
			id: "declare_verify_capabilities".to_owned(),
			title: "Declare [verify.capabilities] privacy, egress & secret names".to_owned(),
			pillar: PillarId::CodebaseAuditability,
			potential_gain: 5 - pts,
			action: "Configure `[verify.capabilities]` (`tracking`, `egress`, `sri = true`, \
			         `strict_csp = true`) and `[verify.capabilities.secrets]` in leptoskit.toml."
				.to_owned(),
			why: "Lets users and AI agents cross-check declared tracking and egress claims \
			      directly against Cargo.lock and CSP headers."
				.to_owned(),
		});
	}

	pts
}

fn capabilities_detail(input: &SourceAuditInput) -> String {
	format!(
		"capabilities_declared={}, secrets_documented={}",
		input.capabilities_declared, input.secrets_documented
	)
}

fn score_build_surface(
	input: &SourceAuditInput,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> u8 {
	let mut pts = 0_u8;

	if input.has_cargo_lock {
		pts += 1;
	} else {
		recommendations.push(UpgradeRecommendation {
			id: "commit_cargo_lock".to_owned(),
			title: "Commit Cargo.lock for deterministic dependency closure".to_owned(),
			pillar: PillarId::CodebaseAuditability,
			potential_gain: 1,
			action: "Run `cargo generate-lockfile` and commit `Cargo.lock` to version control."
				.to_owned(),
			why:
				"Reproducible builds and tracking-crate audits require an exact pinned dependency \
			      graph."
					.to_owned(),
		});
	}

	if input.build_script_count == 0 {
		pts += 1;
	}

	if input.unsafe_occurrences <= 10 {
		pts += 1;
	}

	pts
}

fn score_well_known_routes(
	input: &RoutesHardeningInput,
	verified: &mut Vec<String>,
	not_verified: &mut Vec<String>,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> u8 {
	if input.well_known_live_verified {
		verified.push("Live /.well-known/leptoskit/* verification routes authenticated".to_owned());

		return 8;
	}

	if input.well_known_wired {
		not_verified.push(
			"Well-known verification routes detected in source but not probed live (pass --origin)"
				.to_owned(),
		);
		recommendations.push(UpgradeRecommendation {
			id: "verify_live_well_known_routes".to_owned(),
			title: "Verify mounted /.well-known/leptoskit/* routes live".to_owned(),
			pillar: PillarId::VerifiableRoutesAndHardening,
			potential_gain: 2,
			action: "Run `lk verify score . --origin https://<your-domain> --key <pubkey>`."
				.to_owned(),
			why: "Confirms the deployed origin actually serves the signed policy, asset manifest, \
			      and capabilities wired in source."
				.to_owned(),
		});

		return 6;
	}

	recommendations.push(UpgradeRecommendation {
		id: "mount_verifiable_routes".to_owned(),
		title: "Mount /.well-known/leptoskit/* verification routes in Axum".to_owned(),
		pillar: PillarId::VerifiableRoutesAndHardening,
		potential_gain: 8,
		action: "Merge `leptoskit::server::verification_router(verify_assets)` before \
		         `.leptoskit_routes(...)` in src/main.rs."
			.to_owned(),
		why: "Exposes signed deployment policy, asset hashes, capabilities, and trust metadata so \
		      external verifiers and agents can inspect every release."
			.to_owned(),
	});
	0
}

fn score_signed_receipts(
	input: &RoutesHardeningInput,
	verified: &mut Vec<String>,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> u8 {
	if input.receipts_live_verified {
		verified.push("Nonce-bound RFC 9421 / RFC 9530 signed HTTP receipt verified".to_owned());

		return 6;
	}

	if input.receipts_configured && input.receipts_wired {
		recommendations.push(UpgradeRecommendation {
			id: "verify_live_signed_receipts".to_owned(),
			title: "Verify signed HTTP receipts live with --receipt-path".to_owned(),
			pillar: PillarId::VerifiableRoutesAndHardening,
			potential_gain: 2,
			action:
				"Pass `--origin https://<your-domain> --receipt-path /api/health` to `lk verify \
			         score`."
					.to_owned(),
			why: "Confirms API routes emit fresh nonce-bound RFC 9421 Ed25519 signatures."
				.to_owned(),
		});

		return 4;
	}

	let current = if input.receipts_configured || input.receipts_wired {
		2
	} else {
		0
	};

	recommendations.push(UpgradeRecommendation {
		id: "enable_signed_http_receipts".to_owned(),
		title: "Attach RFC 9421 / RFC 9530 signed HTTP receipts to API routes".to_owned(),
		pillar: PillarId::VerifiableRoutesAndHardening,
		potential_gain: 6 - current,
		action: "Set `[verify.capabilities] receipts = true` and layer \
		         `signed_receipts_middleware` with `ReceiptSigner::new(signing_key, commit)`."
			.to_owned(),
		why: "Cryptographically binds every HTTP response body, status, release ID, and client \
		      nonce so responses cannot be silently altered or replayed."
			.to_owned(),
	});
	current
}

fn receipts_detail(input: &RoutesHardeningInput) -> String {
	format!(
		"configured={}, wired={}, live_verified={}",
		input.receipts_configured, input.receipts_wired, input.receipts_live_verified
	)
}

fn score_rpc_contracts(
	input: &RoutesHardeningInput,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> u8 {
	let mut pts = 0_u8;

	if input.typed_rpc_contracts {
		pts += 3;
	}

	if input.rpc_spec_exported_or_pinned {
		pts += 2;
	}

	if pts < 5 {
		recommendations.push(UpgradeRecommendation {
			id: "export_verifiable_rpc_contracts".to_owned(),
			title: "Use typed leptoskit_rpc routes and export/pin API schemas".to_owned(),
			pillar: PillarId::VerifiableRoutesAndHardening,
			potential_gain: 5 - pts,
			action: "Define APIs with `#[rpc::query]` / `#[rpc::mutation]` and call \
			         `leptoskit::rpc::spec::export_if_requested()` at the top of `main()`."
				.to_owned(),
			why: "Makes every API input and output machine-inspectable by agents and diffable \
			      across releases via `lk rpc check`."
				.to_owned(),
		});
	}

	pts
}

fn rpc_detail(input: &RoutesHardeningInput) -> String {
	format!(
		"typed_rpc={}, spec_exported_or_pinned={}",
		input.typed_rpc_contracts, input.rpc_spec_exported_or_pinned
	)
}

fn score_sri_and_csp(
	input: &RoutesHardeningInput,
	verified: &mut Vec<String>,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> u8 {
	let sri_pts = if input.sri_live_verified {
		verified.push("Live frontend Subresource Integrity (SHA-384) verified".to_owned());
		3
	} else if input.sri_enabled {
		2
	} else {
		0
	};

	let csp_pts = if input.strict_csp_live_verified {
		verified.push("Live strict Content-Security-Policy header verified".to_owned());
		3
	} else if input.strict_csp_enabled {
		2
	} else {
		0
	};

	let total = sri_pts + csp_pts;

	if total < 6 {
		recommendations.push(UpgradeRecommendation {
			id: "enforce_sri_and_strict_csp".to_owned(),
			title: "Enforce Subresource Integrity (SHA-384) and strict CSP headers".to_owned(),
			pillar: PillarId::VerifiableRoutesAndHardening,
			potential_gain: 6 - total,
			action: "Set `sri = true` and `strict_csp = true` under `[verify.capabilities]`, wire \
			         `ShellOptions::from_env().integrity_map(sri_digests)`, and attach \
			         `strict_csp_layer(&verify.capabilities, None)?`."
				.to_owned(),
			why:
				"Blocks unverified script/Wasm injection and constrains browser egress to declared \
			      origins."
					.to_owned(),
		});
	}

	total
}

fn score_verify_identity(
	input: &SupplyChainInput,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> u8 {
	let mut pts = 0_u8;

	if input.has_public_github_repo {
		pts += 2;
	}

	if input.has_canonical_origins {
		pts += 2;
	}

	if input.has_pinned_deployment_keys {
		pts += 2;
	}

	if input.has_pinned_builder_image {
		pts += 2;
	}

	if pts < 8 {
		recommendations.push(UpgradeRecommendation {
			id: "configure_verify_init".to_owned(),
			title: "Configure [verify] repository, origins, keys & digest-pinned builder"
				.to_owned(),
			pillar: PillarId::SupplyChainAndTransparency,
			potential_gain: 8 - pts,
			action: "Run `lk verify init --repository https://github.com/<owner>/<repo> --origin \
			         https://<domain> --key-out ~/.config/leptoskit/deploy.key --tracking none`."
				.to_owned(),
			why: "Pins the canonical public source, signing key, and immutable builder digest so \
			      verifiers never rely on self-reported site metadata."
				.to_owned(),
		});
	}

	pts
}

fn score_reproducibility(
	input: &SupplyChainInput,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> u8 {
	let mut pts = 0_u8;

	if input.has_reproducible_or_codepush_provenance {
		pts += 3;
	}

	if input.has_independent_approvers {
		pts += 3;
	}

	if pts < 6 {
		recommendations.push(UpgradeRecommendation {
			id: "add_independent_approvers_and_repro".to_owned(),
			title: "Add independent rebuild approvers and reproducible build checks".to_owned(),
			pillar: PillarId::SupplyChainAndTransparency,
			potential_gain: 6 - pts,
			action: "Configure `approvers = [...]` and `threshold = 1` under `[verify]` (or \
			         `[codepush.provenance]`) and build with `lk verify build` / `[cloud.verify] \
			         require_reproducible = true`."
				.to_owned(),
			why: "Eliminates single-publisher trust by proving independent rebuilds produce \
			      identical artifact bytes."
				.to_owned(),
		});
	}

	pts
}

fn score_transparency_log(
	input: &SupplyChainInput,
	verified: &mut Vec<String>,
	not_verified: &mut Vec<String>,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> u8 {
	if input.transparency_live_verified {
		verified.push("RFC 6962 Merkle transparency inclusion & consistency verified".to_owned());

		return 6;
	}

	if input.transparency_configured {
		not_verified.push(
			"Transparency log configured but not verified live with --transparency-key".to_owned(),
		);
		recommendations.push(UpgradeRecommendation {
			id: "verify_transparency_log_live".to_owned(),
			title: "Verify RFC 6962 transparency proofs against a pinned log key".to_owned(),
			pillar: PillarId::SupplyChainAndTransparency,
			potential_gain: 2,
			action: "Pass `--origin https://<domain> --transparency-key <log-pubkey> --state \
			         verify-state.json` to `lk verify score`."
				.to_owned(),
			why: "Detects split-view attacks and silent policy rollbacks across time.".to_owned(),
		});

		return 4;
	}

	recommendations.push(UpgradeRecommendation {
		id: "enable_transparency_log".to_owned(),
		title: "Anchor releases in an append-only RFC 6962 transparency log".to_owned(),
		pillar: PillarId::SupplyChainAndTransparency,
		potential_gain: 6,
		action: "Enable `[cloud.verify] transparency_log = true` on LeptosKit Cloud or configure \
		         `[verify.transparency_log]`."
			.to_owned(),
		why: "Makes targeted backdoored builds or hidden rollbacks cryptographically detectable."
			.to_owned(),
	});
	0
}

fn score_deployment_pillar(
	input: &DeploymentAttestationInput,
	verified: &mut Vec<String>,
	not_verified: &mut Vec<String>,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> Vec<ScoreFactor> {
	match input.target {
		DeploymentTarget::LocalOrUnknown | DeploymentTarget::SelfHosted => {
			score_non_cloud_deployment(input, verified, not_verified, recommendations)
		}
		DeploymentTarget::LeptosKitCloudStandard => {
			score_cloud_standard_deployment(input, verified, not_verified, recommendations)
		}
		DeploymentTarget::LeptosKitCloudWitnessed
		| DeploymentTarget::LeptosKitCloudConfidential => {
			score_cloud_verified_deployment(input, verified, not_verified, recommendations)
		}
	}
}

fn score_non_cloud_deployment(
	input: &DeploymentAttestationInput,
	verified: &mut Vec<String>,
	not_verified: &mut Vec<String>,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> Vec<ScoreFactor> {
	let policy_pts = if input.signed_policy_live_verified {
		verified.push("Signed DSSE deployment policy verified live".to_owned());
		4
	} else {
		0
	};

	not_verified.push(
		"No platform witness or hardware TEE attestation; host operator can replace the running \
		 binary"
			.to_owned(),
	);
	recommendations.push(UpgradeRecommendation {
		id: "adopt_leptoskit_cloud_verified".to_owned(),
		title: "Deploy on LeptosKit Cloud with [cloud.verify] (platform-witnessed)".to_owned(),
		pillar: PillarId::DeploymentAndAttestation,
		potential_gain: 22_u8.saturating_sub(policy_pts),
		action: "Add `[cloud]` and `[cloud.verify] enabled = true, mode = \"witnessed\", \
		         require_reproducible = true, transparency_log = true` in leptoskit.toml and run \
		         `lk cloud launch`."
			.to_owned(),
		why: "LeptosKit Cloud signs SLSA v1 provenance, serves edge-owned cloud-attestation.json \
		      outside app control, pins pod digests, and enforces NetworkPolicy egress allowlists."
			.to_owned(),
	});

	vec![
		ScoreFactor {
			id: "runtime_witness".to_owned(),
			label: "Platform witness & runtime attestation".to_owned(),
			earned: policy_pts,
			max: 22,
			verified_live: input.signed_policy_live_verified,
			detail: if input.signed_policy_live_verified {
				"Self-hosted signed deployment policy verified (no independent runtime witness)"
					.to_owned()
			} else {
				"No LeptosKit Cloud witness or live attested runtime configured".to_owned()
			},
		},
		ScoreFactor {
			id: "confidential_tee_ratls".to_owned(),
			label: "Confidential computing TEE & hardware RA-TLS".to_owned(),
			earned: 0,
			max: 8,
			verified_live: false,
			detail: "No confidential TEE deployment configured".to_owned(),
		},
	]
}

fn score_cloud_standard_deployment(
	input: &DeploymentAttestationInput,
	verified: &mut Vec<String>,
	not_verified: &mut Vec<String>,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> Vec<ScoreFactor> {
	let base_pts = if input.signed_policy_live_verified {
		verified.push("Signed DSSE deployment policy verified live on LeptosKit Cloud".to_owned());
		6
	} else {
		2
	};

	not_verified.push(
		"[cloud.verify] is disabled; LeptosKit Cloud is not issuing witness attestations"
			.to_owned(),
	);
	recommendations.push(UpgradeRecommendation {
		id: "enable_leptoskit_cloud_verify".to_owned(),
		title: "Enable [cloud.verify] (recommended production setup on LeptosKit Cloud)".to_owned(),
		pillar: PillarId::DeploymentAndAttestation,
		potential_gain: 22_u8.saturating_sub(base_pts),
		action: "Add `[cloud.verify]\\nenabled = true\\nmode = \"witnessed\"\\nrepository = \
		         \"https://github.com/<owner>/<repo>\"\\nrequire_reproducible = true\\n\
		         egress_allowlist = [\"...\"]\\ntransparency_log = true` to leptoskit.toml."
			.to_owned(),
		why: "Unlocks platform-witnessed SLSA v1 provenance, edge-owned cloud-attestation.json, \
		      digest-pinned pod admission, and NetworkPolicy egress enforcement."
			.to_owned(),
	});

	vec![
		ScoreFactor {
			id: "runtime_witness".to_owned(),
			label: "LeptosKit Cloud witness & runtime attestation".to_owned(),
			earned: base_pts,
			max: 22,
			verified_live: input.signed_policy_live_verified,
			detail: "Deployed on LeptosKit Cloud, but [cloud.verify] is not enabled yet".to_owned(),
		},
		ScoreFactor {
			id: "confidential_tee_ratls".to_owned(),
			label: "Confidential computing TEE & hardware RA-TLS".to_owned(),
			earned: 0,
			max: 8,
			verified_live: false,
			detail: "Requires [cloud.verify] mode = \"confidential\" on TEE hardware".to_owned(),
		},
	]
}

fn score_cloud_verified_deployment(
	input: &DeploymentAttestationInput,
	verified: &mut Vec<String>,
	not_verified: &mut Vec<String>,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> Vec<ScoreFactor> {
	let witness_pts = if input.cloud_witness_live_verified {
		verified.push("LeptosKit Cloud edge-owned CloudAttestation verified live".to_owned());
		12
	} else {
		not_verified.push(
			"LeptosKit Cloud witness configured; run with --origin and --cloud-witness-key to \
			 verify live"
				.to_owned(),
		);
		10
	};

	let repro_pts = if input.cloud_require_reproducible {
		4
	} else {
		recommendations.push(UpgradeRecommendation {
			id: "enable_cloud_reproducible_builds".to_owned(),
			title: "Require deterministic double-builds on LeptosKit Cloud".to_owned(),
			pillar: PillarId::DeploymentAndAttestation,
			potential_gain: 4,
			action: "Set `require_reproducible = true` under `[cloud.verify]`.".to_owned(),
			why: "Forces the Cloud build worker to verify two isolated builds produce identical \
			      bytes before signing the witness attestation."
				.to_owned(),
		});
		0
	};

	let egress_pts = if input.cloud_egress_allowlist {
		3
	} else {
		recommendations.push(UpgradeRecommendation {
			id: "configure_cloud_egress_allowlist".to_owned(),
			title: "Lock down server outbound IPs with [cloud.verify].egress_allowlist".to_owned(),
			pillar: PillarId::DeploymentAndAttestation,
			potential_gain: 3,
			action: "Set `egress_allowlist = [\"<public-cidr>\"]` under `[cloud.verify]`."
				.to_owned(),
			why: "Replaces open internet egress with an explicit Kubernetes NetworkPolicy \
			      allowlist so compromised code cannot exfiltrate data to arbitrary hosts."
				.to_owned(),
		});
		0
	};

	let log_pts = if input.cloud_transparency_log {
		3
	} else {
		recommendations.push(UpgradeRecommendation {
			id: "enable_cloud_transparency_log".to_owned(),
			title: "Keep [cloud.verify].transparency_log enabled".to_owned(),
			pillar: PillarId::DeploymentAndAttestation,
			potential_gain: 3,
			action: "Set `transparency_log = true` under `[cloud.verify]`.".to_owned(),
			why: "Anchors every Cloud witness attestation in an append-only RFC 6962 Merkle log."
				.to_owned(),
		});
		0
	};

	let tee_pts = score_confidential_tee(input, verified, not_verified, recommendations);

	vec![
		ScoreFactor {
			id: "cloud_witness_attestation".to_owned(),
			label: "LeptosKit Cloud platform witness & SLSA v1 provenance".to_owned(),
			earned: witness_pts,
			max: 12,
			verified_live: input.cloud_witness_live_verified,
			detail: if input.cloud_witness_live_verified {
				"Edge-owned /.well-known/leptoskit/cloud-attestation.json verified live".to_owned()
			} else {
				"[cloud.verify] enabled for platform-witnessed SLSA v1 builds".to_owned()
			},
		},
		ScoreFactor {
			id: "cloud_reproducible_double_build".to_owned(),
			label: "Cloud worker deterministic double-build enforcement".to_owned(),
			earned: repro_pts,
			max: 4,
			verified_live: input.cloud_witness_live_verified && input.cloud_require_reproducible,
			detail: format!("require_reproducible={}", input.cloud_require_reproducible),
		},
		ScoreFactor {
			id: "cloud_egress_allowlist".to_owned(),
			label: "Cluster NetworkPolicy public CIDR egress allowlist".to_owned(),
			earned: egress_pts,
			max: 3,
			verified_live: input.cloud_witness_live_verified && input.cloud_egress_allowlist,
			detail: format!(
				"egress_allowlist_configured={}",
				input.cloud_egress_allowlist
			),
		},
		ScoreFactor {
			id: "cloud_transparency_anchoring".to_owned(),
			label: "Cloud edge Merkle transparency anchoring".to_owned(),
			earned: log_pts,
			max: 3,
			verified_live: input.cloud_witness_live_verified && input.cloud_transparency_log,
			detail: format!("transparency_log={}", input.cloud_transparency_log),
		},
		ScoreFactor {
			id: "confidential_tee_ratls".to_owned(),
			label: "Confidential computing TEE & hardware RA-TLS".to_owned(),
			earned: tee_pts,
			max: 8,
			verified_live: input.hardware_ratls_live_verified,
			detail: confidential_detail(input),
		},
	]
}

fn score_confidential_tee(
	input: &DeploymentAttestationInput,
	verified: &mut Vec<String>,
	not_verified: &mut Vec<String>,
	recommendations: &mut Vec<UpgradeRecommendation>,
) -> u8 {
	if input.hardware_ratls_live_verified {
		verified.push("Live confidential hardware TEE quote bound to TLS via RA-TLS".to_owned());

		return 8;
	}

	if input.target == DeploymentTarget::LeptosKitCloudConfidential {
		not_verified.push(
			"Confidential TEE mode is configured, but live hardware RA-TLS attestation has not \
			 been verified on real TEE silicon"
				.to_owned(),
		);
		recommendations.push(UpgradeRecommendation {
			id: "verify_live_confidential_ratls".to_owned(),
			title: "Verify live RA-TLS session on provisioned TEE hardware".to_owned(),
			pillar: PillarId::DeploymentAndAttestation,
			potential_gain: 4,
			action: "Deploy onto AMD SEV-SNP / Intel TDX / Contrast nodes and verify the live \
			         TLS session via AttestedSessionMachine."
				.to_owned(),
			why: "Removes trust in the Cloud host operator, hypervisor, and edge proxy.".to_owned(),
		});

		return 4;
	}

	not_verified.push(
		"Confidential hardware TEE attestation not enabled (trusts LeptosKit Cloud control plane \
		 and host hardware)"
			.to_owned(),
	);
	recommendations.push(UpgradeRecommendation {
		id: "upgrade_confidential_tee".to_owned(),
		title: "Upgrade to LeptosKit Cloud confidential TEE mode (RA-TLS)".to_owned(),
		pillar: PillarId::DeploymentAndAttestation,
		potential_gain: 8,
		action: "Set `mode = \"confidential\"` under `[cloud.verify]` on a TEE-capable cluster \
		         (AMD SEV-SNP, Intel TDX, or Contrast)."
			.to_owned(),
		why: "Moves TLS termination inside the hardware enclave via IngressRouteTCP pass-through, \
		      blocks pods/exec, and proves execution directly from CPU hardware roots."
			.to_owned(),
	});
	0
}

fn confidential_detail(input: &DeploymentAttestationInput) -> String {
	if input.hardware_ratls_live_verified {
		"Hardware TEE quote bound to active TLS session via RA-TLS".to_owned()
	} else if input.target == DeploymentTarget::LeptosKitCloudConfidential {
		"Configured for confidential TEE mode (awaiting live hardware RA-TLS verification)"
			.to_owned()
	} else {
		"Platform-witnessed mode active (no confidential TEE silicon requested)".to_owned()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn clean_source() -> SourceAuditInput {
		SourceAuditInput {
			verdict_clean: true,
			auditability_strict: true,
			markup_builder: true,
			capabilities_declared: true,
			secrets_documented: true,
			has_cargo_lock: true,
			build_script_count: 0,
			unsafe_occurrences: 0,
			..Default::default()
		}
	}

	fn full_live_routes() -> RoutesHardeningInput {
		RoutesHardeningInput {
			well_known_wired: true,
			well_known_live_verified: true,
			receipts_configured: true,
			receipts_wired: true,
			receipts_live_verified: true,
			typed_rpc_contracts: true,
			rpc_spec_exported_or_pinned: true,
			sri_enabled: true,
			sri_live_verified: true,
			strict_csp_enabled: true,
			strict_csp_live_verified: true,
			live_tamper_or_failure: None,
		}
	}

	fn full_supply_chain() -> SupplyChainInput {
		SupplyChainInput {
			has_public_github_repo: true,
			has_canonical_origins: true,
			has_pinned_deployment_keys: true,
			has_pinned_builder_image: true,
			has_independent_approvers: true,
			has_reproducible_or_codepush_provenance: true,
			transparency_configured: true,
			transparency_live_verified: true,
		}
	}

	#[test]
	fn leptoskit_cloud_witnessed_and_confidential_massively_boost_score() {
		let mut self_hosted = TrustScoreMachine::new(
			Some("notes".to_owned()),
			Some("https://notes.example.com".to_owned()),
			Some("https://github.com/acme/notes".to_owned()),
		);
		self_hosted.evaluate_source(&clean_source()).unwrap();
		self_hosted.evaluate_routes(&full_live_routes()).unwrap();
		self_hosted
			.evaluate_supply_chain(&full_supply_chain())
			.unwrap();
		self_hosted
			.evaluate_deployment(&DeploymentAttestationInput {
				target: DeploymentTarget::SelfHosted,
				signed_policy_live_verified: true,
				..Default::default()
			})
			.unwrap();
		let self_report = self_hosted
			.finalize(TrustAuthority::IndependentlyComputed)
			.unwrap();
		assert_eq!(self_report.score, 74);
		assert_eq!(self_report.grade, TrustGrade::B);

		assert_eq!(self_report.tier, TrustTier::Reproducible);
		assert_eq!(
			self_report.recommendations[0].id,
			"adopt_leptoskit_cloud_verified"
		);
		assert_eq!(self_report.recommendations[0].potential_gain, 18);

		let mut cloud = TrustScoreMachine::new(
			Some("notes".to_owned()),
			Some("https://notes.example.com".to_owned()),
			Some("https://github.com/acme/notes".to_owned()),
		);
		cloud.evaluate_source(&clean_source()).unwrap();
		cloud.evaluate_routes(&full_live_routes()).unwrap();
		cloud.evaluate_supply_chain(&full_supply_chain()).unwrap();
		cloud
			.evaluate_deployment(&DeploymentAttestationInput {
				target: DeploymentTarget::LeptosKitCloudWitnessed,
				signed_policy_live_verified: true,
				cloud_witness_live_verified: true,
				cloud_require_reproducible: true,
				cloud_egress_allowlist: true,
				cloud_transparency_log: true,
				..Default::default()
			})
			.unwrap();
		let cloud_report = cloud
			.finalize(TrustAuthority::IndependentlyComputed)
			.unwrap();
		assert_eq!(cloud_report.score, 92);
		assert_eq!(cloud_report.grade, TrustGrade::A);

		assert_eq!(cloud_report.tier, TrustTier::PlatformWitnessed);
		assert_eq!(
			cloud_report.recommendations[0].id,
			"upgrade_confidential_tee"
		);

		let mut confidential = TrustScoreMachine::new(
			Some("notes".to_owned()),
			Some("https://notes.example.com".to_owned()),
			Some("https://github.com/acme/notes".to_owned()),
		);
		confidential.evaluate_source(&clean_source()).unwrap();
		confidential.evaluate_routes(&full_live_routes()).unwrap();
		confidential
			.evaluate_supply_chain(&full_supply_chain())
			.unwrap();
		confidential
			.evaluate_deployment(&DeploymentAttestationInput {
				target: DeploymentTarget::LeptosKitCloudConfidential,
				signed_policy_live_verified: true,
				cloud_witness_live_verified: true,
				cloud_require_reproducible: true,
				cloud_egress_allowlist: true,
				cloud_transparency_log: true,
				hardware_ratls_live_verified: true,
				enforced_native_client: true,
				remote_claimed_score: Some(100),
			})
			.unwrap();
		let conf_report = confidential
			.finalize(TrustAuthority::IndependentlyComputed)
			.unwrap();
		assert_eq!(conf_report.score, 100);
		assert_eq!(conf_report.grade, TrustGrade::APlus);

		assert_eq!(conf_report.tier, TrustTier::EndToEndEnforced);
		assert!(conf_report.recommendations.is_empty());
		assert_eq!(conf_report.transitions.len(), 5);
	}

	#[test]
	fn anti_gaming_caps_dubious_cloaking_and_inflated_remote_scores() {
		let mut machine = TrustScoreMachine::new(Some("shady".to_owned()), None, None);
		let mut shady_source = clean_source();
		shady_source.verdict_clean = false;
		shady_source.verdict_dubious = true;
		shady_source.capability_mismatch = true;
		shady_source.response_cloaking = true;
		machine.evaluate_source(&shady_source).unwrap();
		machine.evaluate_routes(&full_live_routes()).unwrap();

		machine.evaluate_supply_chain(&full_supply_chain()).unwrap();
		machine
			.evaluate_deployment(&DeploymentAttestationInput {
				target: DeploymentTarget::LeptosKitCloudWitnessed,
				cloud_witness_live_verified: true,
				cloud_require_reproducible: true,
				cloud_egress_allowlist: true,
				cloud_transparency_log: true,
				remote_claimed_score: Some(95),
				..Default::default()
			})
			.unwrap();

		let report = machine
			.finalize(TrustAuthority::IndependentlyComputed)
			.unwrap();
		assert!(report.dubious);
		assert!(report.score <= 15);
		assert_eq!(report.grade, TrustGrade::F);
		assert_eq!(report.tier, TrustTier::Unverified);
		assert!(report.remote_comparison.as_ref().unwrap().inflated);
		assert!(
			report
				.penalties
				.iter()
				.any(|p| p.id == "inflated_remote_score")
		);
	}

	#[test]
	fn fail_closed_on_out_of_order_state_machine_transitions() {
		let mut machine = TrustScoreMachine::new(None, None, None);
		let err = machine
			.evaluate_routes(&RoutesHardeningInput::default())
			.unwrap_err();
		assert!(matches!(
			err,
			TrustScoreError::InvalidTransition {
				from: TrustScoreStage::Initial,
				expected: TrustScoreStage::SourceEvaluated,
				event: "evaluate_routes",
			}
		));
		assert_eq!(machine.stage(), TrustScoreStage::Failed);
	}
}
