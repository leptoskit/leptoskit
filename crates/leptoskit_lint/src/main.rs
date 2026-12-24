//! `leptoskit-lint`: the leptoskit rules of `leptoskit lint`, without clippy
//! and without the rest of the CLI.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

/// Checks Rust files against the leptoskit project rules.
#[derive(Debug, Parser)]
#[command(name = "leptoskit-lint", version)]
struct Cli {
	/// Files or directories to check; the current directory by default.
	paths: Vec<PathBuf>,
	/// Fail on warnings as well as errors.
	#[arg(long)]
	deny_warnings: bool,
	/// Discover and lint every `leptoskit.toml` project under the given paths
	/// (or current directory) and aggregate the results.
	#[arg(long)]
	workspaces: bool,
	/// List `snake_case` functions returning views (`IntoView`, `AnyView`,
	/// `Element`, `Fragment`) that can be migrated to `PascalCase` `#[component]`.
	#[arg(long)]
	suggest_components: bool,
}

fn main() -> ExitCode {
	let cli = Cli::parse();
	let input_paths = if cli.paths.is_empty() {
		vec![PathBuf::from(".")]
	} else {
		cli.paths
	};

	let paths = if cli.workspaces {
		match leptoskit_lint::discover_projects(&input_paths) {
			Ok(roots) if roots.is_empty() => {
				let _ = writeln!(anstream::stderr(), "error: no leptoskit.toml found");
				return ExitCode::from(2);
			}

			Ok(roots) => roots,
			Err(error) => return print_error(&error),
		}
	} else {
		input_paths
	};

	let report = match leptoskit_lint::lint_paths(&paths) {
		Ok(report) => report,
		Err(error) => return print_error(&error),
	};

	let base = std::env::current_dir().unwrap_or_default();
	let mut out = anstream::stdout().lock();

	for diagnostic in &report.diagnostics {
		let _ = writeln!(
			out,
			"{}",
			leptoskit_lint::render_diagnostic(diagnostic, &base)
		);
	}

	if cli.suggest_components {
		match leptoskit_lint::suggest_components(&paths) {
			Ok(suggestions) => {
				for suggestion in &suggestions {
					let _ = writeln!(
						out,
						"{}",
						leptoskit_lint::render_suggestion(suggestion, &base)
					);
				}
			}
			Err(error) => {
				drop(out);
				return print_error(&error);
			}
		}
	}

	for path in &report.unparsed {
		let shown = path.strip_prefix(&base).unwrap_or(path);
		let _ = writeln!(out, "skipped {}: it does not parse", shown.display());
	}

	let plural = |count: usize, noun: &str| {
		if count == 1 {
			format!("{count} {noun}")
		} else {
			format!("{count} {noun}s")
		}
	};
	let _ = writeln!(
		out,
		"{} checked: {}, {}",
		plural(report.files, "file"),
		plural(report.warnings(), "warning"),
		plural(report.errors(), "error")
	);

	if report.failed(cli.deny_warnings) {
		ExitCode::FAILURE
	} else {
		ExitCode::SUCCESS
	}
}

fn print_error(error: &dyn std::error::Error) -> ExitCode {
	let chain: Vec<String> = std::iter::successors(Some(error), |error| error.source())
		.map(ToString::to_string)
		.collect();
	let _ = writeln!(anstream::stderr(), "error: {}", chain.join(": "));
	ExitCode::from(2)
}
