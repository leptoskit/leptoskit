//! Deterministic, strict Content-Security-Policy (CSP) builder for verifiable
//! `LeptosKit` web applications.
//!
//! Produces a reproducible header string with a strict default posture:
//! - forbids `'unsafe-eval'` and wildcard `*` sources,
//! - restricts scripts to `'self'`, `'wasm-unsafe-eval'` (required for
//!   WebAssembly compilation), and an optional per-request nonce,
//! - restricts `connect-src` strictly to `'self'` plus declared egress origins,
//! - locks `object-src 'none'`, `base-uri 'self'`, `frame-ancestors 'none'`,
//!   and `form-action 'self'`.

use std::collections::BTreeSet;
use std::fmt;

/// Validation error returned when building a strict [`ContentSecurityPolicy`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CspError {
	/// A source expression contains unsafe tokens, whitespace, or header-breaking characters.
	InvalidSource {
		/// CSP directive name (for example `"connect-src"`).
		directive: &'static str,
		/// Offending source expression.
		source_expr: String,
		/// Why it was rejected.
		reason: String,
	},
}

impl fmt::Display for CspError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::InvalidSource {
				directive,
				source_expr,
				reason,
			} => write!(
				f,
				"invalid CSP source `{source_expr}` in `{directive}`: {reason}"
			),
		}
	}
}

impl std::error::Error for CspError {}

/// Deterministic strict Content-Security-Policy header builder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentSecurityPolicy {
	script_nonce: Option<String>,
	style_nonce: Option<String>,
	connect_origins: BTreeSet<String>,
	img_origins: BTreeSet<String>,
	font_origins: BTreeSet<String>,
	frame_ancestors: BTreeSet<String>,
	allow_inline_styles: bool,
	upgrade_insecure_requests: bool,
}

impl Default for ContentSecurityPolicy {
	fn default() -> Self {
		Self::strict()
	}
}

impl ContentSecurityPolicy {
	/// Starts a strict verifiable CSP baseline.
	#[must_use]
	pub fn strict() -> Self {
		Self {
			script_nonce: None,
			style_nonce: None,
			connect_origins: BTreeSet::new(),
			img_origins: BTreeSet::new(),
			font_origins: BTreeSet::new(),
			frame_ancestors: BTreeSet::new(),
			allow_inline_styles: false,
			upgrade_insecure_requests: true,
		}
	}

	/// Attaches a per-request CSP nonce to `script-src` (and `style-src` when
	/// `style_nonce` is not separately overridden).
	///
	/// # Errors
	///
	/// Returns [`CspError::InvalidSource`] if `nonce` is empty or contains
	/// characters outside standard base64/URL-safe token characters.
	pub fn with_nonce(mut self, nonce: impl Into<String>) -> Result<Self, CspError> {
		let nonce = nonce.into();
		validate_nonce(&nonce)?;
		self.script_nonce = Some(nonce.clone());
		self.style_nonce = Some(nonce);
		Ok(self)
	}

	/// Adds an allowed `connect-src` origin (for example `https://api.example.com`).
	///
	/// # Errors
	///
	/// Rejects wildcards, `'unsafe-*'`, whitespace, semicolons, or control characters.
	pub fn allow_connect_origin(mut self, origin: impl Into<String>) -> Result<Self, CspError> {
		let origin = origin.into();
		validate_origin("connect-src", &origin)?;
		self.connect_origins.insert(origin);
		Ok(self)
	}

	/// Adds multiple allowed `connect-src` origins.
	///
	/// # Errors
	///
	/// Returns the first validation error encountered.
	pub fn allow_connect_origins<I, S>(mut self, origins: I) -> Result<Self, CspError>
	where
		I: IntoIterator<Item = S>,
		S: Into<String>,
	{
		for origin in origins {
			self = self.allow_connect_origin(origin)?;
		}

		Ok(self)
	}

	/// Adds an allowed `img-src` origin.
	///
	/// # Errors
	///
	/// Rejects wildcards, whitespace, semicolons, or control characters.
	pub fn allow_img_origin(mut self, origin: impl Into<String>) -> Result<Self, CspError> {
		let origin = origin.into();
		validate_origin("img-src", &origin)?;
		self.img_origins.insert(origin);
		Ok(self)
	}

	/// Adds an allowed `font-src` origin.
	///
	/// # Errors
	///
	/// Rejects wildcards, whitespace, semicolons, or control characters.
	pub fn allow_font_origin(mut self, origin: impl Into<String>) -> Result<Self, CspError> {
		let origin = origin.into();
		validate_origin("font-src", &origin)?;
		self.font_origins.insert(origin);
		Ok(self)
	}

	/// Allows inline `<style>` blocks (for example when using runtime Tailwind
	/// injection without a per-request nonce). Scripts remain strictly locked.
	#[must_use]
	pub const fn allow_inline_styles(mut self, allow: bool) -> Self {
		self.allow_inline_styles = allow;
		self
	}

	/// Controls whether `upgrade-insecure-requests` is included (default `true`).
	#[must_use]
	pub const fn upgrade_insecure_requests(mut self, upgrade: bool) -> Self {
		self.upgrade_insecure_requests = upgrade;
		self
	}

	/// Renders the deterministic `Content-Security-Policy` header string.
	#[must_use]
	pub fn to_header_value(&self) -> String {
		let mut directives = Vec::with_capacity(11);
		directives.push(String::from("default-src 'self'"));
		directives.push(self.render_script_src());
		directives.push(self.render_style_src());
		directives.push(render_origin_list(
			"connect-src",
			&["'self'"],
			&self.connect_origins,
		));
		directives.push(render_origin_list(
			"img-src",
			&["'self'", "data:"],
			&self.img_origins,
		));
		directives.push(render_origin_list(
			"font-src",
			&["'self'", "data:"],
			&self.font_origins,
		));
		directives.push(String::from("object-src 'none'"));

		directives.push(String::from("base-uri 'self'"));
		directives.push(String::from("form-action 'self'"));

		if self.frame_ancestors.is_empty() {
			directives.push(String::from("frame-ancestors 'none'"));
		} else {
			directives.push(render_origin_list(
				"frame-ancestors",
				&[],
				&self.frame_ancestors,
			));
		}

		if self.upgrade_insecure_requests {
			directives.push(String::from("upgrade-insecure-requests"));
		}

		directives.join("; ")
	}

	fn render_script_src(&self) -> String {
		let mut parts = vec![String::from("'self'"), String::from("'wasm-unsafe-eval'")];

		if let Some(nonce) = &self.script_nonce {
			parts.push(format!("'nonce-{nonce}'"));
		}

		format!("script-src {}", parts.join(" "))
	}

	fn render_style_src(&self) -> String {
		let mut parts = vec![String::from("'self'")];

		if let Some(nonce) = &self.style_nonce {
			parts.push(format!("'nonce-{nonce}'"));
		}

		if self.allow_inline_styles {
			parts.push(String::from("'unsafe-inline'"));
		}

		format!("style-src {}", parts.join(" "))
	}
}

fn render_origin_list(directive: &str, base: &[&str], extras: &BTreeSet<String>) -> String {
	let mut parts: Vec<&str> = base.to_vec();
	parts.extend(extras.iter().map(String::as_str));
	format!("{directive} {}", parts.join(" "))
}

fn validate_nonce(nonce: &str) -> Result<(), CspError> {
	if nonce.is_empty() {
		return Err(CspError::InvalidSource {
			directive: "script-src",
			source_expr: String::new(),
			reason: "nonce must not be empty".to_owned(),
		});
	}

	let valid = nonce
		.bytes()
		.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'));

	if !valid {
		return Err(CspError::InvalidSource {
			directive: "script-src",
			source_expr: nonce.to_owned(),
			reason: "nonce must contain only base64 / URL-safe characters".to_owned(),
		});
	}

	Ok(())
}

fn validate_origin(directive: &'static str, origin: &str) -> Result<(), CspError> {
	let trimmed = origin.trim();

	if trimmed.is_empty() || trimmed != origin {
		return Err(CspError::InvalidSource {
			directive,
			source_expr: origin.to_owned(),
			reason: "origin must be non-empty without surrounding whitespace".to_owned(),
		});
	}

	if trimmed.contains('*')
		|| trimmed.contains(';')
		|| trimmed.contains('\'')
		|| trimmed
			.bytes()
			.any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
	{
		return Err(CspError::InvalidSource {
			directive,
			source_expr: origin.to_owned(),
			reason:
				"wildcards, quotes, whitespace, semicolons, and control characters are forbidden"
					.to_owned(),
		});
	}

	let valid_scheme = trimmed.starts_with("https://")
		|| trimmed.starts_with("wss://")
		|| trimmed.starts_with("http://localhost")
		|| trimmed.starts_with("http://127.0.0.1")
		|| trimmed.starts_with("ws://localhost")
		|| trimmed.starts_with("ws://127.0.0.1");

	if !valid_scheme {
		return Err(CspError::InvalidSource {
			directive,
			source_expr: origin.to_owned(),
			reason: "origin must use `https://` or `wss://` (or loopback `http://`/`ws://`)"
				.to_owned(),
		});
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn strict_csp_is_deterministic_and_forbids_unsafe_eval() {
		let csp = ContentSecurityPolicy::strict()
			.with_nonce("abcDEF123+/=")
			.expect("valid nonce")
			.allow_connect_origins(["https://api.example.com", "https://auth.example.com"])
			.expect("valid origins");

		let header = csp.to_header_value();
		assert!(!header.contains("'unsafe-eval'"));
		assert!(header.contains("script-src 'self' 'wasm-unsafe-eval' 'nonce-abcDEF123+/='"));
		assert!(
			header.contains("connect-src 'self' https://api.example.com https://auth.example.com")
		);
		assert!(header.contains("object-src 'none'"));
		assert!(header.contains("frame-ancestors 'none'"));
		assert!(header.contains("upgrade-insecure-requests"));
	}

	#[test]
	fn csp_rejects_wildcards_and_header_injection() {
		assert!(
			ContentSecurityPolicy::strict()
				.allow_connect_origin("https://*.example.com")
				.is_err()
		);
		assert!(
			ContentSecurityPolicy::strict()
				.allow_connect_origin("https://example.com; script-src 'unsafe-inline'")
				.is_err()
		);
		assert!(
			ContentSecurityPolicy::strict()
				.with_nonce("bad nonce!")
				.is_err()
		);
	}
}
