//! In-process text redaction for trace capture.
//!
//! Shape-preserving redaction replaces letters and digits with fixed
//! representatives (`A`, `a`, `0`) while keeping punctuation and whitespace so
//! length and format bugs still reproduce during replay without capturing
//! personal text. Secure fields (passwords, secrets) collapse to a fixed-length
//! placeholder so not even their length is leaked.

use serde::Deserialize;
use serde::Serialize;

/// Fixed-length placeholder emitted for secure text inputs (such as passwords).
pub const SECURE_PLACEHOLDER: &str = "********";

/// Policy controlling what the recorder redacts at record time.
///
/// The default ([`Redaction::None`]) records everything verbatim, which is
/// suited for local development and tests. Production per-plugin redaction
/// policies build on this enum in a later phase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Redaction {
	/// Record all inputs verbatim without redaction.
	#[default]
	None,
	/// Redact user-entered text in-process while preserving character shape
	/// (or collapsing secure fields to [`SECURE_PLACEHOLDER`]).
	Text,
}

/// Masks `input` while preserving character count and character classes:
///
/// - uppercase letters -> `'A'`
/// - lowercase letters -> `'a'`
/// - other alphabetic characters -> `'a'`
/// - digits and numeric characters -> `'0'`
/// - punctuation, symbols, and whitespace -> preserved verbatim
///
/// For example, `"Jo3!"` becomes `"Aa0!"`.
#[must_use]
pub fn redact_text(input: &str) -> String {
	let mut out = String::with_capacity(input.len());

	for ch in input.chars() {
		let mapped = if ch.is_uppercase() {
			'A'
		} else if ch.is_lowercase() || ch.is_alphabetic() {
			'a'
		} else if ch.is_numeric() {
			'0'
		} else {
			ch
		};

		out.push(mapped);
	}

	out
}

/// Replaces a secure field's text with the fixed-length [`SECURE_PLACEHOLDER`]
/// regardless of input length or contents.
#[must_use]
pub fn redact_secure(_input: &str) -> String {
	SECURE_PLACEHOLDER.to_owned()
}

/// Redacts `input` using [`redact_secure`] when `secure` is true, or
/// [`redact_text`] otherwise.
#[must_use]
pub fn redact(input: &str, secure: bool) -> String {
	if secure {
		redact_secure(input)
	} else {
		redact_text(input)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn shape_preserving_redaction_keeps_length_and_classes() {
		assert_eq!(redact_text("Jo3!"), "Aa0!");
		assert_eq!(redact_text("alice@example.com"), "aaaaa@aaaaaaa.aaa");
		assert_eq!(redact_text("Order #12345-ZX"), "Aaaaa #00000-AA");
		assert_eq!(redact_text("line 1\n\tLINE 2"), "aaaa 0\n\tAAAA 0");
		assert_eq!(redact_text(""), "");
	}

	#[test]
	fn unicode_letters_and_digits_preserve_character_count() {
		let input = "Éclair 東京 ４2!";
		let masked = redact_text(input);
		assert_eq!(masked.chars().count(), input.chars().count());
		assert_eq!(masked, "Aaaaaa aa 00!");
	}

	#[test]
	fn secure_redaction_uses_fixed_length_placeholder() {
		assert_eq!(redact_secure(""), SECURE_PLACEHOLDER);
		assert_eq!(redact_secure("s3cr3t"), SECURE_PLACEHOLDER);
		assert_eq!(
			redact_secure("a-very-long-passphrase-with-many-words"),
			SECURE_PLACEHOLDER
		);
		assert_eq!(redact("Jo3!", false), "Aa0!");
		assert_eq!(redact("Jo3!", true), SECURE_PLACEHOLDER);
	}

	#[test]
	fn default_redaction_policy_records_everything() {
		assert_eq!(Redaction::default(), Redaction::None);
	}
}
