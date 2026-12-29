//! Static safety, capability-consistency, and anti-obfuscation project audit
//! (`leptoskit verify audit`).
//!
//! Runs [`leptoskit_lint::audit_project`] to verify whether a codebase declares
//! `[verify.capabilities]`, whether `Cargo.lock` contains analytics or
//! telemetry crates contradicting `tracking = "none"`, and whether any source
//! files or `build.rs` scripts use obfuscation or cloaking patterns.

use std::path::PathBuf;

use anyhow::Result;
use anyhow::bail;
use leptoskit_lint::AuditSeverity;
use leptoskit_lint::AuditVerdict;
use leptoskit_lint::ProjectAuditReport;
use leptoskit_lint::audit_project;

/// Audits a local project for capability mismatches, obfuscation, and cloaking.
#[derive(Debug, Clone, clap::Args)]
pub struct AuditArgs {
	/// Project directory to audit (defaults to the current directory).
	#[arg(default_value = ".")]
	pub path: PathBuf,
	/// Emit the structured [`ProjectAuditReport`] as JSON.
	#[arg(long)]
	pub json: bool,
	/// Exit non-zero if the audit verdict is `dubious` (capability mismatch or
	/// anti-obfuscation violation).
	#[arg(long)]
	pub fail_on_dubious: bool,
	/// Exit non-zero if the audit verdict is `warnings` or `dubious`.
	#[arg(long)]
	pub fail_on_warnings: bool,
}

/// Runs `leptoskit verify audit`.
pub(super) fn run(args: &AuditArgs) -> Result<()> {
	let report = audit_project(&args.path)?;

	if args.json {
		println!("{}", serde_json::to_string_pretty(&report)?);
	} else {
		print_human_report(&report);
	}

	enforce_exit_policy(&report, args)
}

fn enforce_exit_policy(report: &ProjectAuditReport, args: &AuditArgs) -> Result<()> {
	if args.fail_on_warnings && report.verdict != AuditVerdict::Clean {
		bail!(
			"project audit finished with verdict {:?} (score {}/100, {} issue(s))",
			report.verdict,
			report.score,
			report.issues.len()
		);
	}

	if args.fail_on_dubious && report.verdict == AuditVerdict::Dubious {
		bail!(
			"project audit flagged dubious patterns or capability contradictions (score {}/100)",
			report.score
		);
	}

	Ok(())
}

fn print_human_report(report: &ProjectAuditReport) {
	println!("Root:        {}", report.root);
	println!(
		"Verdict:     {:?} (score {}/100)",
		report.verdict, report.score
	);
	println!("Verify cfg:  {}", report.has_verify_config);
	println!(
		"Tracking:    declared={}, detected_crates={}",
		report.declared_tracking.as_deref().unwrap_or("undeclared"),
		if report.detected_tracking_crates.is_empty() {
			"none".to_owned()
		} else {
			report.detected_tracking_crates.join(", ")
		}
	);
	println!(
		"Sources:     {} .rs file(s), {} build script(s), {} unsafe occurrence(s)",
		report.rust_files_scanned,
		report.build_scripts.len(),
		report.unsafe_occurrences
	);

	for issue in &report.issues {
		let level = match issue.severity {
			AuditSeverity::Critical => "CRITICAL",
			AuditSeverity::Warning => "WARNING",
		};

		let location = match (&issue.file, issue.line) {
			(Some(file), Some(line)) => format!(" ({file}:{line})"),
			(Some(file), None) => format!(" ({file})"),
			_ => String::new(),
		};

		println!("[{level}] {}{location}: {}", issue.code, issue.message);
		println!("  help: {}", issue.help);
	}
}
