//! <!-- {=fmtSummary|trim|linePrefix:"//! ":true} -->
//!
//! Parallel, content-cached `rustfmt` behind `leptoskit format`. It runs in editor
//! integrations, pre-commit, and CI with the project's own `rustfmt.toml`.
//!
//! <!-- {/fmtSummary} -->
//!
//! ```no_run
//! use leptoskit_fmt::Rustfmt;
//! use leptoskit_fmt::Settings;
//!
//! let rustfmt = Rustfmt::locate("stable")?;
//! let source = "fn app() -> Element { Text(\"hi\") }";
//! let output = leptoskit_fmt::format_source(source, &Settings::default(), &rustfmt)?;
//! print!("{}", output.text);
//! # Ok::<(), leptoskit_fmt::FormatError>(())
//! ```
#![doc(
	html_logo_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/icon.svg"
)]
#![doc(
	html_favicon_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/mark.svg"
)]

mod config;
mod engine;
mod error;
mod rustfmt;
pub mod workspace;

#[cfg(feature = "cli")]
pub mod cli;

pub use config::AttributeBraces;
pub use config::ClosingTags;
pub use config::FormatConfig;
pub use config::Layout;
pub use config::NewlineStyle;
pub use config::Settings;
pub use config::find_rustfmt_config;
pub use engine::Output;
pub use engine::Stats;
pub use engine::format_source;
pub use error::FormatError;
pub use rustfmt::RUSTFMT_ENV;
pub use rustfmt::Rustfmt;

/// A non-fatal formatting diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
	/// The 1-based line in the formatted text's input.
	pub line: usize,
	/// The 1-based column, in characters.
	pub column: usize,
	/// What went wrong.
	pub message: String,
}

impl std::fmt::Display for Diagnostic {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(formatter, "{}:{}: {}", self.line, self.column, self.message)
	}
}
