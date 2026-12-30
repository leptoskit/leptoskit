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
use std::fs::File;
use std::io::Read as _;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU8;
use std::sync::atomic::Ordering;

use ignore::ParallelVisitor;
use ignore::ParallelVisitorBuilder;
use ignore::WalkState;
use leptoskit_config::AuditabilityProfile;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::LintConfig;
use leptoskit_config::LintRules;
use leptoskit_config::TrackingPolicy;
use regex::bytes::RegexSet;
use regex::bytes::RegexSetBuilder;
use serde::Deserialize;
use serde::Serialize;

use crate::LintError;
use crate::auditability::check_auditability_and_unsafe;
use crate::prefilter::ScanAction;
use crate::prefilter::classify_source;
use crate::unsafe_scan::count_unsafe_lexical;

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

const MAX_SIGNAL_SCAN_BYTES: usize = 2 * 1024 * 1024;
const INITIAL_FILE_BUFFER_BYTES: usize = 64 * 1024;

const BIT_WELL_KNOWN: u8 = 1 << 0;
const BIT_RECEIPTS: u8 = 1 << 1;
const BIT_RPC_CONTRACTS: u8 = 1 << 2;
const BIT_RPC_SPEC: u8 = 1 << 3;
const BIT_SRI: u8 = 1 << 4;
const BIT_STRICT_CSP: u8 = 1 << 5;
const BIT_USES_ENV_VAR: u8 = 1 << 6;
const BIT_ENFORCED_NATIVE: u8 = 1 << 7;

const ALL_SIGNAL_BITS: u8 = u8::MAX;

/// Single-pass ASCII SIMD multi-pattern matcher whose pattern index `i` maps
/// directly to signal bit `1 << i`.
fn signal_regex_set() -> &'static RegexSet {
	static SET: OnceLock<RegexSet> = OnceLock::new();
	SET.get_or_init(|| {
		RegexSetBuilder::new([
			r"verification_router|WELL_KNOWN_DEPLOYMENT|/\.well-known/leptoskit/",
			r"signed_receipts_middleware|ReceiptSigner|sign_http_receipt",
			r"#\[rpc::query|#\[rpc::mutation|#\[leptoskit_rpc::|#\[api|leptoskit_rpc::|rpc_router",
			r"export_if_requested|api_spec_sha256|rpc::spec::",
			r"integrity_map|sri_sha384",
			r"strict_csp_layer|strict_csp_from_capabilities",
			r"std::env::var|env::var\(",
			r"PluginPolicy|verify_provenance",
		])
		.unicode(false)
		.build()
		.expect("valid static source-signal regex set")
	})
}

/// Static verification-wiring signals observed across workspace `.rs` files
/// during [`audit_project_with_signals`].
#[expect(
	clippy::struct_excessive_bools,
	reason = "orthogonal static source-wiring signals aggregated in one parallel scan"
)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceSignals {
	/// Whether `verification_router` or `/.well-known/leptoskit/` routes are referenced.
	pub well_known_wired: bool,
	/// Whether RFC 9421 / RFC 9530 signed receipt middleware or signers are referenced.
	pub receipts_wired: bool,
	/// Whether typed `leptoskit_rpc` contracts or routers are referenced.
	pub typed_rpc_contracts: bool,
	/// Whether RPC `ApiSpec` export or digest pinning helpers are referenced.
	pub rpc_spec_exported_or_pinned: bool,
	/// Whether Subresource Integrity helpers (`integrity_map` / `sri_sha384`) are referenced.
	pub sri_wired: bool,
	/// Whether strict CSP helpers (`strict_csp_layer` / `strict_csp_from_capabilities`) are referenced.
	pub strict_csp_wired: bool,
	/// Whether `std::env::var` or `env::var(` is referenced in source files.
	pub uses_env_var: bool,
	/// Whether enforced native guest client verification (`PluginPolicy` / `verify_provenance`) is referenced.
	pub enforced_native_client: bool,
}

impl SourceSignals {
	const fn from_bits(bits: u8) -> Self {
		Self {
			well_known_wired: bits & BIT_WELL_KNOWN != 0,
			receipts_wired: bits & BIT_RECEIPTS != 0,
			typed_rpc_contracts: bits & BIT_RPC_CONTRACTS != 0,
			rpc_spec_exported_or_pinned: bits & BIT_RPC_SPEC != 0,
			sri_wired: bits & BIT_SRI != 0,
			strict_csp_wired: bits & BIT_STRICT_CSP != 0,
			uses_env_var: bits & BIT_USES_ENV_VAR != 0,
			enforced_native_client: bits & BIT_ENFORCED_NATIVE != 0,
		}
	}
}

/// Combined result of [`audit_project_with_signals`], letting callers such as
/// `lk verify score` reuse the parsed `leptoskit.toml` and static wiring
/// signals without walking or reading workspace files a second time.
#[derive(Debug)]
pub struct ProjectAuditWithSignals {
	/// Full safety, capability-consistency, and anti-obfuscation report.
	pub report: ProjectAuditReport,
	/// Parsed `leptoskit.toml` at the audited root, if present.
	pub config: Option<LeptoskitConfig>,
	/// Static verification-wiring signals collected during the same file pass.
	pub signals: SourceSignals,
	/// Whether `Cargo.lock` exists at the audited root.
	pub has_cargo_lock: bool,
}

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
	audit_project_inner(root, false).map(|combined| combined.report)
}

/// Runs [`audit_project`] and simultaneously collects parsed `leptoskit.toml`
/// configuration and static verification-wiring [`SourceSignals`] in one
/// parallel workspace pass.
///
/// # Errors
///
/// Returns [`LintError`] if files cannot be read or `leptoskit.toml` is malformed.
pub fn audit_project_with_signals(root: &Path) -> Result<ProjectAuditWithSignals, LintError> {
	audit_project_inner(root, true)
}

fn audit_project_inner(
	root: &Path,
	collect_signals: bool,
) -> Result<ProjectAuditWithSignals, LintError> {
	let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
	let mut machine = AuditMachine::new();
	let mut issues = Vec::new();

	let config = load_project_config(&root, &mut machine, &mut issues)?;
	let (declared_tracking, detected_tracking_crates, has_cargo_lock) =
		audit_dependencies(&root, config.as_ref(), &mut machine, &mut issues)?;
	let source_stats = audit_sources(&root, collect_signals, &mut machine, &mut issues)?;

	let (score, verdict) = compute_score_and_verdict(&issues, config.is_some());
	machine.advance(
		AuditStage::Complete,
		format!(
			"score={score}/100 verdict={verdict:?} issues={}",
			issues.len()
		),
	);

	let report = ProjectAuditReport {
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
	};

	Ok(ProjectAuditWithSignals {
		report,
		config,
		signals: source_stats.signals,
		has_cargo_lock,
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
) -> Result<(Option<String>, Vec<String>, bool), LintError> {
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

		return Ok((declared_label, Vec::new(), false));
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
	Ok((declared_label, detected, true))
}

fn detect_tracking_crates(lock_text: &str) -> Vec<String> {
	let mut found = BTreeSet::new();

	for line in lock_text.lines() {
		let trimmed = line.trim();

		if let Some(rest) = trimmed.strip_prefix("name = \"")
			&& let Some(name) = rest.strip_suffix('"')
			&& is_tracking_crate(name)
		{
			found.insert(name.to_owned());
		}
	}

	found.into_iter().collect()
}

fn is_tracking_crate(name: &str) -> bool {
	if name.bytes().any(|b| b.is_ascii_uppercase()) {
		let lower = name.to_ascii_lowercase();

		return matches_any_tracking_prefix(&lower);
	}

	matches_any_tracking_prefix(name)
}

fn matches_any_tracking_prefix(lower: &str) -> bool {
	TRACKING_CRATE_PREFIXES.iter().any(|prefix| {
		lower
			.strip_prefix(prefix)
			.is_some_and(|rest| rest.is_empty() || rest.starts_with('-') || rest.starts_with('_'))
	})
}

struct SourceAuditStats {
	rust_files_scanned: usize,
	unsafe_occurrences: usize,
	build_scripts: Vec<String>,
	signals: SourceSignals,
}

struct FileAuditOutcome {
	build_script: Option<String>,
	unsafe_occurrences: usize,
	issues: Vec<AuditIssue>,
}

struct WorkerScratch {
	file_bytes: Vec<u8>,
	unescape_buf: String,
}

impl WorkerScratch {
	fn new() -> Self {
		Self {
			file_bytes: Vec::with_capacity(INITIAL_FILE_BUFFER_BYTES),
			unescape_buf: String::new(),
		}
	}
}

fn audit_sources(
	root: &Path,
	collect_signals: bool,
	machine: &mut AuditMachine,
	issues: &mut Vec<AuditIssue>,
) -> Result<SourceAuditStats, LintError> {
	let strict_config = LintConfig {
		auditability: Some(AuditabilityProfile::Strict),
		..LintConfig::default()
	};
	let strict_rules = strict_config.effective_rules();
	let signal_bits = AtomicU8::new(0);
	let shared = Mutex::new(WalkAuditTotals::default());
	let mut builder = AuditWalkerBuilder {
		root,
		strict_rules: &strict_rules,
		signal_bits: collect_signals.then_some(&signal_bits),
		shared: &shared,
	};

	ignore::WalkBuilder::new(root)
		.require_git(false)
		.filter_entry(|entry| {
			!matches!(
				entry.file_name().to_str(),
				Some("target" | ".git" | "node_modules" | ".leptoskit" | "dist")
			)
		})
		.build_parallel()
		.visit(&mut builder);

	let mut totals = shared
		.into_inner()
		.unwrap_or_else(std::sync::PoisonError::into_inner);

	if let Some(error) = totals.first_error {
		return Err(error);
	}

	totals.build_scripts.sort();
	totals.file_issues.sort_by(|a, b| a.0.cmp(&b.0));

	for (_, file_issues) in totals.file_issues {
		issues.extend(file_issues);
	}

	machine.advance(
		AuditStage::SourceAudited,
		format!(
			"scanned {} Rust file(s), {} build script(s), {} unsafe occurrence(s)",
			totals.rust_files_scanned,
			totals.build_scripts.len(),
			totals.unsafe_occurrences
		),
	);

	Ok(SourceAuditStats {
		rust_files_scanned: totals.rust_files_scanned,
		unsafe_occurrences: totals.unsafe_occurrences,
		build_scripts: totals.build_scripts,
		signals: SourceSignals::from_bits(signal_bits.load(Ordering::Relaxed)),
	})
}

/// Reads one Rust source file into `scratch.file_bytes`, updates shared
/// verification-wiring signal bits if requested, classifies the file via the
/// SIMD pre-filter, and dispatches either skip, lexical `unsafe` counting, or
/// full `syn` AST auditing.
fn audit_single_file(
	root: &Path,
	path: &Path,
	strict_rules: &LintRules,
	signal_bits: Option<&AtomicU8>,
	scratch: &mut WorkerScratch,
) -> Result<FileAuditOutcome, LintError> {
	let is_build_script = path.file_name().is_some_and(|name| name == "build.rs");
	let relative_path = path.strip_prefix(root).unwrap_or(path);
	let source = read_file_into(path, &mut scratch.file_bytes)?;

	if let Some(bits) = signal_bits
		&& source.len() <= MAX_SIGNAL_SCAN_BYTES
		&& !relative_path_has_component(relative_path, "pkg")
	{
		update_signal_bits(source, bits);
	}

	let build_script = is_build_script.then(|| format_relative_path(relative_path));

	match classify_source(source, is_build_script, &mut scratch.unescape_buf) {
		ScanAction::Skip => Ok(FileAuditOutcome::empty(build_script)),

		ScanAction::CountUnsafeOnly => match count_unsafe_lexical(source) {
			Some(unsafe_occurrences) => Ok(FileAuditOutcome {
				build_script,
				unsafe_occurrences,
				issues: Vec::new(),
			}),
			None => Ok(audit_with_syn(
				source,
				path,
				relative_path,
				strict_rules,
				build_script,
			)),
		},

		ScanAction::FullAst => Ok(audit_with_syn(
			source,
			path,
			relative_path,
			strict_rules,
			build_script,
		)),
	}
}

impl FileAuditOutcome {
	const fn empty(build_script: Option<String>) -> Self {
		Self {
			build_script,
			unsafe_occurrences: 0,
			issues: Vec::new(),
		}
	}
}

fn format_relative_path(relative_path: &Path) -> String {
	relative_path
		.to_string_lossy()
		.replace(std::path::MAIN_SEPARATOR, "/")
}

fn audit_with_syn(
	source: &str,
	path: &Path,
	relative_path: &Path,
	strict_rules: &LintRules,
	build_script: Option<String>,
) -> FileAuditOutcome {
	let Ok(parsed) = syn::parse_file(source) else {
		return FileAuditOutcome::empty(build_script);
	};

	let (findings, unsafe_occurrences) =
		check_auditability_and_unsafe(&parsed, Some(path), strict_rules, true);

	if findings.is_empty() {
		return FileAuditOutcome {
			build_script,
			unsafe_occurrences,
			issues: Vec::new(),
		};
	}

	let relative = build_script
		.clone()
		.unwrap_or_else(|| format_relative_path(relative_path));
	let issues = findings
		.into_iter()
		.map(|finding| AuditIssue {
			code: finding.rule.name().to_owned(),
			severity: AuditSeverity::Critical,
			file: Some(relative.clone()),
			line: Some(finding.start.line),
			message: finding.message,
			help: finding.help,
		})
		.collect();

	FileAuditOutcome {
		build_script,
		unsafe_occurrences,
		issues,
	}
}

fn read_file_into<'a>(path: &Path, buf: &'a mut Vec<u8>) -> Result<&'a str, LintError> {
	buf.clear();
	let mut file = File::open(path).map_err(|source| LintError::Read {
		path: path.to_path_buf(),
		source,
	})?;

	file.read_to_end(buf).map_err(|source| LintError::Read {
		path: path.to_path_buf(),
		source,
	})?;

	std::str::from_utf8(buf).map_err(|err| LintError::Read {
		path: path.to_path_buf(),
		source: std::io::Error::new(std::io::ErrorKind::InvalidData, err),
	})
}

fn relative_path_has_component(path: &Path, component_name: &str) -> bool {
	path.components()
		.any(|comp| comp.as_os_str() == component_name)
}

/// Updates shared atomic verification-wiring bits in one ASCII SIMD pass,
/// skipping completely once every category has already been observed.
fn update_signal_bits(source: &str, bits: &AtomicU8) {
	let current = bits.load(Ordering::Relaxed);

	if current == ALL_SIGNAL_BITS {
		return;
	}

	let matches = signal_regex_set().matches(source.as_bytes());

	if !matches.matched_any() {
		return;
	}

	let mut newly_found = 0u8;

	for idx in matches {
		newly_found |= 1u8 << idx;
	}

	if newly_found & !current != 0 {
		bits.fetch_or(newly_found, Ordering::Relaxed);
	}
}

#[derive(Default)]
struct WalkAuditTotals {
	rust_files_scanned: usize,
	unsafe_occurrences: usize,
	build_scripts: Vec<String>,
	file_issues: Vec<(PathBuf, Vec<AuditIssue>)>,
	first_error: Option<LintError>,
}

impl WalkAuditTotals {
	fn record_outcome(&mut self, path: &Path, outcome: FileAuditOutcome) {
		self.rust_files_scanned += 1;
		self.unsafe_occurrences += outcome.unsafe_occurrences;

		if let Some(script) = outcome.build_script {
			self.build_scripts.push(script);
		}

		if !outcome.issues.is_empty() {
			self.file_issues.push((path.to_path_buf(), outcome.issues));
		}
	}

	fn record_error(&mut self, err: LintError) {
		if self.first_error.is_none() {
			self.first_error = Some(err);
		}
	}
}

struct AuditWalkerBuilder<'a> {
	root: &'a Path,
	strict_rules: &'a LintRules,
	signal_bits: Option<&'a AtomicU8>,
	shared: &'a Mutex<WalkAuditTotals>,
}

struct AuditWalkerVisitor<'a> {
	root: &'a Path,
	strict_rules: &'a LintRules,
	signal_bits: Option<&'a AtomicU8>,
	shared: &'a Mutex<WalkAuditTotals>,
	scratch: WorkerScratch,
	local: WalkAuditTotals,
}

impl<'s> ParallelVisitorBuilder<'s> for AuditWalkerBuilder<'s> {
	fn build(&mut self) -> Box<dyn ParallelVisitor + 's> {
		Box::new(AuditWalkerVisitor {
			root: self.root,
			strict_rules: self.strict_rules,
			signal_bits: self.signal_bits,
			shared: self.shared,
			scratch: WorkerScratch::new(),
			local: WalkAuditTotals::default(),
		})
	}
}

impl ParallelVisitor for AuditWalkerVisitor<'_> {
	/// Audits each `.rs` file directly inside the parallel walker thread so
	/// directory entries remain warm in the page/dentry cache and no 3k-path
	/// intermediate buffer is allocated or sorted.
	fn visit(&mut self, entry: Result<ignore::DirEntry, ignore::Error>) -> WalkState {
		let entry = match entry {
			Ok(entry) => entry,
			Err(source) => {
				self.local.record_error(LintError::Walk {
					path: self.root.to_path_buf(),
					source,
				});

				return WalkState::Quit;
			}
		};

		if !entry.file_type().is_some_and(|kind| kind.is_file())
			|| entry.path().extension().is_none_or(|ext| ext != "rs")
		{
			return WalkState::Continue;
		}

		let path = entry.path();

		match audit_single_file(
			self.root,
			path,
			self.strict_rules,
			self.signal_bits,
			&mut self.scratch,
		) {
			Ok(outcome) => {
				self.local.record_outcome(path, outcome);
				WalkState::Continue
			}
			Err(err) => {
				self.local.record_error(err);
				WalkState::Quit
			}
		}
	}
}

impl Drop for AuditWalkerVisitor<'_> {
	fn drop(&mut self) {
		let mut totals = self
			.shared
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		totals.rust_files_scanned += self.local.rust_files_scanned;
		totals.unsafe_occurrences += self.local.unsafe_occurrences;
		totals.build_scripts.append(&mut self.local.build_scripts);
		totals.file_issues.append(&mut self.local.file_issues);

		if totals.first_error.is_none() {
			totals.first_error = self.local.first_error.take();
		}
	}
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
