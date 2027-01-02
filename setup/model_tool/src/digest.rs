//! SHA-256, as the lowercase hexadecimal text that keys, records and replies hold.
use sha2::{Digest, Sha256};
use std::fmt::Write;

pub const BYTES: usize = 32;
/// How long a digest is as text.
pub const CHARS: usize = 2 * BYTES;

pub fn raw(bytes: &[u8]) -> [u8; BYTES] {
	Sha256::digest(bytes).into()
}

/// Whether `text` is `chars` digits as this module writes them.
pub fn is_hex(text: &str, chars: usize) -> bool {
	text.len() == chars
		&& text
			.bytes()
			.all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn sha256(bytes: &[u8]) -> String {
	text(&raw(bytes))
}

pub fn text(digest: &[u8; BYTES]) -> String {
	digest.iter().fold(String::new(), |mut text, byte| {
		let _ = write!(text, "{byte:02x}");
		text
	})
}
