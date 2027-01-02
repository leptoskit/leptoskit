//! SHA-256, as the lowercase hexadecimal text that keys, records and replies hold.
use ring::digest::{Context, SHA256};
use std::fmt::Write;

pub const BYTES: usize = 32;
/// How long a digest is as text.
pub const CHARS: usize = 2 * BYTES;

pub fn raw(bytes: &[u8]) -> [u8; BYTES] {
	joined(&[bytes])
}

/// The digest of some parts as if they were one, without putting them together.
pub fn joined(parts: &[&[u8]]) -> [u8; BYTES] {
	let mut context = Context::new(&SHA256);

	for part in parts {
		context.update(part);
	}

	let mut digest = [0; BYTES];
	digest.copy_from_slice(context.finish().as_ref());
	digest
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
