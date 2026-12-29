//! Project safety, privacy, and anti-obfuscation auditor driven by an explicit
//! [`AuditMachine`] state machine.
//!
//! Designed for both `lk verify audit` and AI agents (`audit_project_safety`
//! MCP tool) to answer concrete questions about a repository:
//! - Does the app declare `[verify]` and `[verify.capabilities]`?
//! - Does `Cargo.lock` pull in any analytics or telemetry crates that contradict
//!   `[verify.capabilities].tracking = "none"`?
//! - Are there anti-obfuscation violations (`eval`, `inline_js`, unpinned
//!   external scripts, cloaking, opaque `build.rs`, raw env secret reads)?
//! - How many `unsafe` blocks/items and custom `build.rs` files exist?

use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;

use leptoskit_config::AuditabilityProfile;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::LintConfig;
use leptoskit_config::TrackingPolicy;
use serde::Deserialize;
use serde::Serialize;
use syn::visit::Visit;

use crate::LintError;
use crate::auditability::check_auditability;

const TRACKING_CRATE_PREFIXES: &[&str] = &[
	"leptoskit_analytics",
	"posthog",
	"sentry",
	"opentelemetry",
	"amplitude",
	"mixpanel",
	"segment",
	"google-analytics",
	"datadog",
	"newrelic",
	"plausible",
	"fathom",
];

const PENALTY_CAPABILITY_MISMATCH: u8 = 35;
const PENALTY_ANTI_OBFUSCATION_FINDING: u8 = 12;
const PENALTY_MISSING_VERIFY: u8 = 15;
const PENALTY_DISABLED_SECURITY_HEADER: u8 = 8;
const PENALTY_OPAQUE_BUILD_SCRIPT: u8 = 10;

/// Explicit lifecycle stages of [`AuditMachine`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditStage {
	/// Audit has not started.
	#[default]
	Initial,
	/// `leptoskit.toml` parsed (or absence recorded).
	ConfigLoaded,
	/// `Cargo.lock` dependencies inspected and cross-checked against capabilities.
	DependenciesAudited,
	/// Rust sources scanned for anti-obfuscation findings, `build.rs`, and `unsafe`.
	SourceAudited,
	/// Final score and verdict computed.
	Complete,
	/// Audit failed to read project inputs.
	Failed,
}

/// One observable state transition inside [`AuditMachine`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditTransition {
	/// Stage prior to this step.
	pub from: AuditStage,
	/// Stage after this step.
	pub to: AuditStage,
	/// Summary of what this step observed.
	pub detail: String,
}

/// High-level safety & auditability verdict for a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditVerdict {
	/// No contradictions or anti-obfuscation findings detected.
	Clean,
	/// Minor hardening gaps exist (for example missing `[verify]` config).
	Warnings,
	/// Capability contradictions (e.g. undeclared tracking crates) or obfuscation patterns found.
	Dubious,
}

/// Severity of one [`AuditIssue`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditSeverity {
	/// Informational or hardening recommendation.
	Warning,
	/// Contradiction or obfuscation signal that warrants manual review or refusal.
	Critical,
}

/// A single issue surfaced by [`audit_project`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditIssue {
	/// Rule or category identifier (for example `capability_mismatch` or `no_dynamic_eval`).
	pub code: String,
	/// Issue severity.
	pub severity: AuditSeverity,
	/// Optional relative file path.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub file: Option<String>,
	/// Optional 1-based line number.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub line: Option<usize>,
	/// Concrete explanation of what was found.
	pub message: String,
	/// Recommended remediation.
	pub help: String,
}

/// Complete machine-readable audit report returned by [`audit_project`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectAuditReport {
	/// Audited project root path.
	pub root: String,
	/// Final state machine stage.
	pub stage: AuditStage,
	/// Overall safety & auditability verdict.
	pub verdict: AuditVerdict,
	/// Deterministic score from `0` (heavily obscured/contradictory) to `100` (clean).
	pub score: u8,
	/// Whether `leptoskit.toml` defines a `[verify]` table.
	pub has_verify_config: bool,
	/// Declared tracking policy from `[verify.capabilities].tracking`, if present.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub declared_tracking: Option<String>,
	/// Analytics/telemetry crates detected in `Cargo.lock`.
	pub detected_tracking_crates: Vec<String>,
	/// Custom `build.rs` files discovered in the workspace.
	pub build_scripts: Vec<String>,
	/// Number of Rust source files scanned.
	pub rust_files_scanned: usize,
	/// Count of `unsafe` blocks, functions, traits, and impls across scanned sources.
	pub unsafe_occurrences: usize,
	/// All issues detected during the audit.
	pub issues: Vec<AuditIssue>,
	/// Ordered state machine transition log.
	pub transitions: Vec<AuditTransition>,
}

/// Explicit state machine orchestrating [`audit_project`].
#[derive(Debug, Default)]
pub struct AuditMachine {
	stage: AuditStage,
	transitions: Vec<AuditTransition>,
}

impl AuditMachine {
	/// Starts a fresh audit machine at [`AuditStage::Initial`].
	#[must_use]
	pub const fn new() -> Self {
		Self {
			stage: AuditStage::Initial,
			transitions: Vec::new(),
		}
	}

	/// Current lifecycle stage.
	#[must_use]
	pub const fn stage(&self) -> AuditStage {
		self.stage
	}

	fn advance(&mut self, to: AuditStage, detail: String) {
		let from = self.stage;
		self.stage = to;
		self.transitions.push(AuditTransition { from, to, detail });
	}
}

/// Runs a complete safety, capability-consistency, and anti-obfuscation audit
/// on the project rooted at `root`.
///
/// # Errors
///
/// Returns [`LintError`] if files cannot be read or `leptoskit.toml` is malformed.
pub fn audit_project(root: &Path) -> Result<ProjectAuditReport, LintError> {
	let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
	let mut machine = AuditMachine::new();
	let mut issues = Vec::new();

	let config = load_project_config(&root, &mut machine, &mut issues)?;
	let (declared_tracking, detected_tracking_crates) =
		audit_dependencies(&root, config.as_ref(), &mut machine, &mut issues)?;
	let source_stats = audit_sources(&root, &mut machine, &mut issues)?;

	let (score, verdict) = compute_score_and_verdict(&issues, config.is_some());
	machine.advance(
		AuditStage::Complete,
		format!(
			"score={score}/100 verdict={verdict:?} issues={}",
			issues.len()
		),
	);

	Ok(ProjectAuditReport {
		root: root.display().to_string(),
		stage: machine.stage(),
		verdict,
		score,
		has_verify_config: config.as_ref().is_some_and(|c| c.verify.is_some()),
		declared_tracking,
		detected_tracking_crates,
		build_scripts: source_stats.build_scripts,
		rust_files_scanned: source_stats.rust_files_scanned,
		unsafe_occurrences: source_stats.unsafe_occurrences,
		issues,
		transitions: machine.transitions,
	})
}

fn load_project_config(
	root: &Path,
	machine: &mut AuditMachine,
	issues: &mut Vec<AuditIssue>,
) -> Result<Option<LeptoskitConfig>, LintError> {
	let path = root.join(leptoskit_config::CONFIG_FILE);

	if !path.is_file() {
		issues.push(AuditIssue {
			code: "missing_verify_config".to_owned(),
			severity: AuditSeverity::Warning,
			file: None,
			line: None,
			message: "no `leptoskit.toml` found at audited root".to_owned(),
			help: "run `lk verify init` in a LeptosKit workspace to declare repository, keys, \
			       and privacy capabilities"
				.to_owned(),
		});
		machine.advance(
			AuditStage::ConfigLoaded,
			"no leptoskit.toml found; auditing source and Cargo.lock with strict defaults"
				.to_owned(),
		);

		return Ok(None);
	}

	let text = std::fs::read_to_string(&path).map_err(|source| LintError::Read {
		path: path.clone(),
		source,
	})?;
	let config = LeptoskitConfig::from_toml(&text, root)?;
	inspect_verify_config(&config, issues);
	machine.advance(
		AuditStage::ConfigLoaded,
		format!(
			"loaded leptoskit.toml (verify={}, auditability={:?})",
			config.verify.is_some(),
			config.lint.auditability
		),
	);
	Ok(Some(config))
}

fn inspect_verify_config(config: &LeptoskitConfig, issues: &mut Vec<AuditIssue>) {
	let Some(verify) = &config.verify else {
		issues.push(AuditIssue {
			code: "missing_verify_config".to_owned(),
			severity: AuditSeverity::Warning,
			file: Some(leptoskit_config::CONFIG_FILE.to_owned()),
			line: None,
			message: "`leptoskit.toml` has no `[verify]` table".to_owned(),
			help: "run `lk verify init` to configure deployment keys, builder image, and \
			       `[verify.capabilities]`"
				.to_owned(),
		});

		return;
	};

	if verify.deployment_keys.is_empty() {
		issues.push(AuditIssue {
			code: "missing_deployment_keys".to_owned(),
			severity: AuditSeverity::Warning,
			file: Some(leptoskit_config::CONFIG_FILE.to_owned()),
			line: None,
			message: "`[verify].deployment_keys` is empty".to_owned(),
			help: "commit at least one Ed25519 public key so verifiers can pin your deployment"
				.to_owned(),
		});
	}

	if !verify.capabilities.sri {
		issues.push(AuditIssue {
			code: "sri_disabled".to_owned(),
			severity: AuditSeverity::Warning,
			file: Some(leptoskit_config::CONFIG_FILE.to_owned()),
			line: None,
			message: "`[verify.capabilities].sri` is disabled".to_owned(),
			help:
				"enable `sri = true` so browsers verify JS, CSS, and Wasm digests before execution"
					.to_owned(),
		});
	}

	if !verify.capabilities.strict_csp {
		issues.push(AuditIssue {
			code: "strict_csp_disabled".to_owned(),
			severity: AuditSeverity::Warning,
			file: Some(leptoskit_config::CONFIG_FILE.to_owned()),
			line: None,
			message: "`[verify.capabilities].strict_csp` is disabled".to_owned(),
			help: "enable `strict_csp = true` so `connect-src` and `script-src` are locked to \
			       declared origins"
				.to_owned(),
		});
	}
}

fn audit_dependencies(
	root: &Path,
	config: Option<&LeptoskitConfig>,
	machine: &mut AuditMachine,
	issues: &mut Vec<AuditIssue>,
) -> Result<(Option<String>, Vec<String>), LintError> {
	let lock_path = root.join("Cargo.lock");
	let declared = config
		.and_then(|c| c.verify.as_ref())
		.map(|v| v.capabilities.tracking);
	let declared_label = declared.map(|policy| policy.as_str().to_owned());

	if !lock_path.is_file() {
		machine.advance(
			AuditStage::DependenciesAudited,
			"no Cargo.lock present; skipped lockfile dependency scan".to_owned(),
		);

		return Ok((declared_label, Vec::new()));
	}

	let lock_text = std::fs::read_to_string(&lock_path).map_err(|source| LintError::Read {
		path: lock_path,
		source,
	})?;
	let detected = detect_tracking_crates(&lock_text);

	if declared == Some(TrackingPolicy::None) && !detected.is_empty() {
		issues.push(AuditIssue {
			code: "capability_mismatch".to_owned(),
			severity: AuditSeverity::Critical,
			file: Some("Cargo.lock".to_owned()),
			line: None,
			message: format!(
				"`[verify.capabilities].tracking = \"none\"` contradicts telemetry/analytics \
				 crates present in Cargo.lock: {}",
				detected.join(", ")
			),
			help: "remove the analytics/telemetry dependencies or update \
			       `[verify.capabilities].tracking` honestly"
				.to_owned(),
		});
	}

	machine.advance(
		AuditStage::DependenciesAudited,
		format!(
			"scanned Cargo.lock: {} telemetry/analytics crate(s) detected",
			detected.len()
		),
	);
	Ok((declared_label, detected))
}

fn detect_tracking_crates(lock_text: &str) -> Vec<String> {
	let mut found = BTreeSet::new();

	for line in lock_text.lines() {
		let trimmed = line.trim();

		if let Some(rest) = trimmed.strip_prefix("name = \"")
			&& let Some(name) = rest.strip_suffix('"')
		{
			let lower = name.to_ascii_lowercase();

			if TRACKING_CRATE_PREFIXES.iter().any(|prefix| {
				lower == *prefix
					|| lower.starts_with(&format!("{prefix}-"))
					|| lower.starts_with(&format!("{prefix}_"))
			}) {
				found.insert(name.to_owned());
			}
		}
	}

	found.into_iter().collect()
}

struct SourceAuditStats {
	rust_files_scanned: usize,
	unsafe_occurrences: usize,
	build_scripts: Vec<String>,
}

fn audit_sources(
	root: &Path,
	machine: &mut AuditMachine,
	issues: &mut Vec<AuditIssue>,
) -> Result<SourceAuditStats, LintError> {
	let strict_config = LintConfig {
		auditability: Some(AuditabilityProfile::Strict),
		..LintConfig::default()
	};
	let strict_rules = strict_config.effective_rules();
	let files = collect_rust_files(root)?;
	let mut unsafe_occurrences = 0usize;
	let mut build_scripts = Vec::new();

	for path in &files {
		let relative = path
			.strip_prefix(root)
			.unwrap_or(path)
			.to_string_lossy()
			.replace(std::path::MAIN_SEPARATOR, "/");

		if path.file_name().is_some_and(|name| name == "build.rs") {
			build_scripts.push(relative.clone());
		}

		let source = std::fs::read_to_string(path).map_err(|source| LintError::Read {
			path: path.clone(),
			source,
		})?;
		let Ok(parsed) = syn::parse_file(&source) else {
			continue;
		};

		unsafe_occurrences += count_unsafe(&parsed);

		for finding in check_auditability(&parsed, Some(path), &strict_rules) {
			issues.push(AuditIssue {
				code: finding.rule.name().to_owned(),
				severity: AuditSeverity::Critical,
				file: Some(relative.clone()),
				line: Some(finding.start.line),
				message: finding.message,
				help: finding.help,
			});
		}
	}

	build_scripts.sort();
	machine.advance(
		AuditStage::SourceAudited,
		format!(
			"scanned {} Rust file(s), {} build script(s), {} unsafe occurrence(s)",
			files.len(),
			build_scripts.len(),
			unsafe_occurrences
		),
	);

	Ok(SourceAuditStats {
		rust_files_scanned: files.len(),
		unsafe_occurrences,
		build_scripts,
	})
}

fn collect_rust_files(root: &Path) -> Result<Vec<PathBuf>, LintError> {
	let walk = ignore::WalkBuilder::new(root)
		.require_git(false)
		.filter_entry(|entry| {
			!matches!(
				entry.file_name().to_str(),
				Some("target" | ".git" | "node_modules" | ".leptoskit" | "dist")
			)
		})
		.build();
	let mut files = Vec::new();

	for entry in walk {
		let entry = entry.map_err(|source| LintError::Walk {
			path: root.to_path_buf(),
			source,
		})?;

		if entry.file_type().is_some_and(|kind| kind.is_file())
			&& entry.path().extension().is_some_and(|ext| ext == "rs")
		{
			files.push(entry.into_path());
		}
	}

	files.sort();
	Ok(files)
}

fn count_unsafe(file: &syn::File) -> usize {
	struct UnsafeCounter(usize);

	impl<'ast> Visit<'ast> for UnsafeCounter {
		fn visit_expr_unsafe(&mut self, node: &'ast syn::ExprUnsafe) {
			self.0 += 1;
			syn::visit::visit_expr_unsafe(self, node);
		}

		fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
			if matches!(node.sig.safety, syn::Safety::Unsafe(_)) {
				self.0 += 1;
			}

			syn::visit::visit_item_fn(self, node);
		}

		fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
			if node.unsafety.is_some() {
				self.0 += 1;
			}

			syn::visit::visit_item_impl(self, node);
		}

		fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
			if node.unsafety.is_some() {
				self.0 += 1;
			}

			syn::visit::visit_item_trait(self, node);
		}
	}

	let mut counter = UnsafeCounter(0);
	counter.visit_file(file);
	counter.0
}

fn compute_score_and_verdict(issues: &[AuditIssue], has_config: bool) -> (u8, AuditVerdict) {
	let mut score = 100u8;
	let mut has_critical = false;

	for issue in issues {
		if issue.severity == AuditSeverity::Critical {
			has_critical = true;
		}

		let penalty = match issue.code.as_str() {
			"capability_mismatch" => PENALTY_CAPABILITY_MISMATCH,
			"missing_verify_config" | "missing_deployment_keys" => PENALTY_MISSING_VERIFY,
			"sri_disabled" | "strict_csp_disabled" => PENALTY_DISABLED_SECURITY_HEADER,
			"no_opaque_build_script" => PENALTY_OPAQUE_BUILD_SCRIPT,
			_ => PENALTY_ANTI_OBFUSCATION_FINDING,
		};

		score = score.saturating_sub(penalty);
	}

	let verdict = if has_critical {
		AuditVerdict::Dubious
	} else if !issues.is_empty() || !has_config {
		AuditVerdict::Warnings
	} else {
		AuditVerdict::Clean
	};

	(score, verdict)
}
