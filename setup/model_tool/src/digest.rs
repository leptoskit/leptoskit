//! SHA-256, as the lowercase hexadecimal text that keys, records and replies hold.
use sha2::{Digest, Sha256};
use std::fmt::Write;

pub const BYTES: usize = 32;

pub fn raw(bytes: &[u8]) -> [u8; BYTES] {
	Sha256::digest(bytes).into()
}

pub fn sha256(bytes: &[u8]) -> String {
	raw(bytes).iter().fold(String::new(), |mut text, byte| {
		let _ = write!(text, "{byte:02x}");
		text
	})
}
