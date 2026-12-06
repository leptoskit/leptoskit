//! Security and resource limits enforced during decoding.
//!
//! Every allocation and recursion step checks these bounds *before* allocating
//! so untrusted network frames cannot trigger OOMs or stack overflows.

use crate::Error;
use crate::Result;

/// Bounds applied while decoding untrusted wire frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
	/// Maximum compressed/raw frame size in bytes (default: 16 MiB).
	pub max_frame_bytes: usize,
	/// Maximum decompressed payload size in bytes (default: 64 MiB).
	pub max_uncompressed_bytes: usize,
	/// Maximum nesting depth of schemas, values, and columns (default: 64).
	pub max_depth: usize,
	/// Maximum element count for any single sequence, map, or column (default: 1,000,000).
	pub max_elements: usize,
	/// Maximum type entries in a `SchemaTable` (default: 4,096).
	pub max_schema_types: usize,
	/// Maximum fields in a single struct or variants in an enum (default: 1,024).
	pub max_fields: usize,
	/// Maximum byte length of a single string or byte blob (default: 16 MiB).
	pub max_string_bytes: usize,
	/// Maximum entries in a single column dictionary (default: 262,144).
	pub max_dict_entries: usize,
}

impl Default for Limits {
	fn default() -> Self {
		Self {
			max_frame_bytes: 16 * 1024 * 1024,
			max_uncompressed_bytes: 64 * 1024 * 1024,
			max_depth: 64,
			max_elements: 1_000_000,
			max_schema_types: 4_096,
			max_fields: 1_024,
			max_string_bytes: 16 * 1024 * 1024,
			max_dict_entries: 262_144,
		}
	}
}

impl Limits {
	/// Tighter bounds suitable for public internet RPC endpoints (2 MiB frame).
	#[must_use]
	pub const fn rpc() -> Self {
		Self {
			max_frame_bytes: 2 * 1024 * 1024,
			max_uncompressed_bytes: 16 * 1024 * 1024,
			max_depth: 32,
			max_elements: 250_000,
			max_schema_types: 1_024,
			max_fields: 256,
			max_string_bytes: 4 * 1024 * 1024,
			max_dict_entries: 65_536,
		}
	}

	/// Checks that `actual <= max`, returning [`Error::LimitExceeded`] otherwise.
	pub fn check(limit: &'static str, actual: usize, max: usize) -> Result<()> {
		if actual > max {
			Err(Error::LimitExceeded { limit, actual, max })
		} else {
			Ok(())
		}
	}
}
