//! SHA-256, as the lowercase hexadecimal text that keys, records and replies hold.
#[cfg(feature = "host")]
use ring::digest::{Context, SHA256};
#[cfg(not(feature = "host"))]
use sha2::{Digest, Sha256};
use std::fmt::Write;

pub const BYTES: usize = 32;
/// How long a digest is as text.
pub const CHARS: usize = 2 * BYTES;

pub fn raw(bytes: &[u8]) -> [u8; BYTES] {
	joined(&[bytes])
}

/// The digest of some parts as if they were one, without putting them together.
pub fn joined(parts: &[&[u8]]) -> [u8; BYTES] {
	#[cfg(feature = "host")]
	{
		let mut context = Context::new(&SHA256);

		for part in parts {
			context.update(part);
		}

		let mut digest = [0; BYTES];
		digest.copy_from_slice(context.finish().as_ref());
		digest
	}
	#[cfg(not(feature = "host"))]
	{
		let mut hasher = Sha256::new();

		for part in parts {
			hasher.update(part);
		}

		hasher.finalize().into()
	}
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

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn standard_vectors_and_backends_agree() {
		assert_eq!(
			sha256(b""),
			"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
		);
		assert_eq!(
			sha256(b"abc"),
			"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
		);
		assert_eq!(text(&joined(&[b"a", b"bc"])), sha256(b"abc"));

		#[cfg(feature = "host")]
		{
			use sha2::{Digest, Sha256};

			for sample in [b"".as_slice(), b"abc", b"leptoskit-model/1"] {
				let portable: [u8; BYTES] = Sha256::digest(sample).into();
				assert_eq!(raw(sample), portable);
			}
		}
	}
}
