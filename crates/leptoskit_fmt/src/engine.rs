//! Formatting one source text with `rustfmt`.

use std::time::Duration;

use crate::Diagnostic;
use crate::config::Settings;
use crate::error::FormatError;
use crate::rustfmt::Rustfmt;

/// The result of formatting one source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
	/// The formatted text.
	pub text: String,
	/// Non-fatal diagnostics collected while formatting.
	pub diagnostics: Vec<Diagnostic>,
	/// Where the time went.
	pub stats: Stats,
}

/// Where the time formatting one file went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
	/// Passes over the file: one when it was already formatted.
	pub passes: usize,
	/// rustfmt processes started.
	pub rustfmt_runs: usize,
	/// Time spent waiting for rustfmt; the rest is this crate's own work.
	pub rustfmt: Duration,
}

/// Formats `source` with `settings`, running `rustfmt`.
///
/// # Errors
///
/// Returns [`FormatError::Rustfmt`] when rustfmt rejects the file, which
/// usually means a syntax error.
pub fn format_source(
	source: &str,
	settings: &Settings,
	rustfmt: &Rustfmt,
) -> Result<Output, FormatError> {
	let (bom, body) = match source.strip_prefix('\u{feff}') {
		Some(body) => ("\u{feff}", body),
		None => ("", source),
	};

	let crlf = settings.layout.newline_style.use_crlf(body);
	let normalized = body.replace("\r\n", "\n");
	let mut stats = Stats {
		passes: 1,
		..Stats::default()
	};
	let formatted = rustfmt
		.run(&normalized, settings, &mut stats)
		.map_err(FormatError::Rustfmt)?;
	let text = if crlf {
		formatted.replace('\n', "\r\n")
	} else {
		formatted
	};

	Ok(Output {
		text: format!("{bom}{text}"),
		diagnostics: Vec::new(),
		stats,
	})
}
