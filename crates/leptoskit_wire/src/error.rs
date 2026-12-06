//! Wire encoding and decoding errors.

use alloc::string::String;
use alloc::string::ToString;
use core::fmt;

/// Result alias for `leptoskit_wire` operations.
pub type Result<T, E = Error> = core::result::Result<T, E>;

/// Errors produced while encoding or decoding an LKW v1 frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
	/// Input ended before the expected value or header finished.
	Truncated,
	/// Leading magic byte did not match `0x4C` (`'L'`).
	InvalidMagic(u8),
	/// Unsupported wire format version in frame flags.
	UnsupportedVersion(u8),
	/// Unknown compression tag or unsupported compression codec.
	UnsupportedCompression(u8),
	/// A varint overflowed its integer width or had too many bytes.
	InvalidVarint,
	/// A boolean byte was neither `0` nor `1`.
	InvalidBool(u8),
	/// A Unicode scalar value (`char`) was invalid.
	InvalidChar(u32),
	/// Bytes in a string were not valid UTF-8.
	InvalidUtf8,
	/// Unknown schema type tag.
	InvalidTypeTag(u8),
	/// Unknown column codec tag for the column's type.
	InvalidCodec {
		/// Type name or description.
		kind: &'static str,
		/// Invalid codec byte encountered.
		codec: u8,
	},
	/// Unknown dynamic value tag.
	InvalidDynTag(u8),
	/// Schema referenced a `TypeId` outside the table.
	UnknownTypeId(u32),
	/// Enum discriminant or dictionary index out of bounds.
	IndexOutOfBounds {
		/// What index overflowed.
		what: &'static str,
		/// Value seen on the wire.
		index: u64,
		/// Exclusive upper bound.
		len: usize,
	},
	/// Frame requires an external schema (`SELF_DESCRIBING = 0`) that was not provided.
	MissingExternalSchema,
	/// External schema hash did not match the frame's embedded hash.
	SchemaMismatch {
		/// Hash expected by the local schema.
		expected: u64,
		/// Hash carried on the wire.
		actual: u64,
	},
	/// A security or resource limit in [`crate::Limits`] was exceeded.
	LimitExceeded {
		/// Name of the limit that fired.
		limit: &'static str,
		/// Value requested by the wire payload.
		actual: usize,
		/// Maximum permitted by `Limits`.
		max: usize,
	},
	/// Unread bytes remained after decoding the root value or a length-delimited column.
	TrailingBytes(usize),
	/// Compressed payload failed integrity or decompression checks.
	DecompressFailed(String),
	/// RLE run counts did not sum to the expected column length.
	InvalidRleLength,
	/// Bit-packing width was invalid for the target integer size.
	InvalidBitWidth(u8),
	/// Data type on the wire did not match the target Rust type.
	TypeMismatch {
		/// Expected Rust type description.
		expected: &'static str,
		/// Wire type encountered.
		actual: &'static str,
	},
	/// Error forwarded from `serde::ser::Error` or `serde::de::Error`.
	Serde(String),
}

impl fmt::Display for Error {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Truncated => f.write_str("unexpected end of wire payload"),
			Self::InvalidMagic(byte) => write!(f, "invalid LKW magic byte: 0x{byte:02x}"),
			Self::UnsupportedVersion(ver) => write!(f, "unsupported LKW version: {ver}"),
			Self::UnsupportedCompression(code) => {
				write!(f, "unsupported LKW compression mode: {code}")
			}
			Self::InvalidVarint => f.write_str("malformed or overflowing varint"),
			Self::InvalidBool(byte) => write!(f, "invalid boolean byte: {byte}"),
			Self::InvalidChar(code) => write!(f, "invalid Unicode scalar value: 0x{code:x}"),
			Self::InvalidUtf8 => f.write_str("invalid UTF-8 in wire string"),
			Self::InvalidTypeTag(tag) => write!(f, "invalid schema type tag: 0x{tag:02x}"),
			Self::InvalidCodec { kind, codec } => {
				write!(f, "invalid {kind} column codec: 0x{codec:02x}")
			}
			Self::InvalidDynTag(tag) => write!(f, "invalid dynamic value tag: 0x{tag:02x}"),
			Self::UnknownTypeId(id) => write!(f, "unknown schema type id: {id}"),
			Self::IndexOutOfBounds { what, index, len } => {
				write!(f, "{what} index {index} out of bounds (len {len})")
			}
			Self::MissingExternalSchema => {
				f.write_str("frame omits schema table and no external schema was supplied")
			}
			Self::SchemaMismatch { expected, actual } => {
				write!(
					f,
					"schema fingerprint mismatch: expected 0x{expected:016x}, got 0x{actual:016x}"
				)
			}
			Self::LimitExceeded { limit, actual, max } => {
				write!(f, "wire limit `{limit}` exceeded: {actual} > {max}")
			}
			Self::TrailingBytes(count) => write!(f, "{count} unexpected trailing bytes"),
			Self::DecompressFailed(msg) => write!(f, "decompression failed: {msg}"),
			Self::InvalidRleLength => f.write_str("RLE runs do not match column length"),
			Self::InvalidBitWidth(width) => write!(f, "invalid bit-packing width: {width}"),
			Self::TypeMismatch { expected, actual } => {
				write!(f, "wire type mismatch: expected {expected}, found {actual}")
			}
			Self::Serde(msg) => f.write_str(msg),
		}
	}
}

impl core::error::Error for Error {}

impl serde::ser::Error for Error {
	fn custom<T: fmt::Display>(msg: T) -> Self {
		Self::Serde(msg.to_string())
	}
}

impl serde::de::Error for Error {
	fn custom<T: fmt::Display>(msg: T) -> Self {
		Self::Serde(msg.to_string())
	}
}
