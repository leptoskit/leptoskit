//! Compressed binary codec (`.lktrace`) and JSON helpers.
//!
//! Wire layout:
//! - Bytes `0..8`: [`MAGIC`] (`b"LKTRACE1"`)
//! - Bytes `8..12`: format version as little-endian `u32`
//! - Bytes `12..`: gzip-compressed UTF-8 JSON of [`Trace`]

use std::io::Read;
use std::io::Write;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use thiserror::Error;

use crate::FORMAT_VERSION;
use crate::Trace;

/// Eight-byte magic prefix identifying a `.lktrace` payload.
pub const MAGIC: [u8; 8] = *b"LKTRACE1";

/// Maximum uncompressed JSON payload size accepted by [`decode`] (64 MiB).
pub const MAX_DECODED_BYTES: usize = 64 * 1024 * 1024;

/// Size of the fixed binary header (`MAGIC` + little-endian `u32` version).
const HEADER_LEN: usize = MAGIC.len() + 4;

/// Errors raised while encoding or decoding a trace.
#[derive(Debug, Error)]
pub enum CodecError {
	/// The input does not start with [`MAGIC`].
	#[error("invalid trace magic header")]
	InvalidMagic,
	/// The trace uses an unsupported format version.
	#[error("unsupported trace format version {found}; this build supports {supported}")]
	UnsupportedVersion {
		/// Version found in the input.
		found: u32,
		/// Version supported by this crate ([`FORMAT_VERSION`]).
		supported: u32,
	},
	/// The decompressed trace payload exceeded [`MAX_DECODED_BYTES`].
	#[error("decompressed trace exceeds the {limit}-byte limit")]
	TooLarge {
		/// Configured maximum byte size.
		limit: usize,
	},
	/// Compression or decompression I/O error.
	#[error("trace compression error: {0}")]
	Io(#[from] std::io::Error),
	/// JSON serialization or deserialization error.
	#[error("trace json error: {0}")]
	Json(#[from] serde_json::Error),
}

/// Encodes `trace` as `MAGIC + version(u32 LE) + gzip(JSON)`.
pub fn encode(trace: &Trace) -> Result<Vec<u8>, CodecError> {
	let json = serde_json::to_vec(trace)?;
	let mut out = Vec::with_capacity(HEADER_LEN + json.len() / 2);
	out.extend_from_slice(&MAGIC);
	out.extend_from_slice(&trace.header.format_version.to_le_bytes());

	let mut encoder = GzEncoder::new(out, Compression::default());
	encoder.write_all(&json)?;
	Ok(encoder.finish()?)
}

/// Decodes a `.lktrace` byte slice produced by [`encode`].
pub fn decode(bytes: &[u8]) -> Result<Trace, CodecError> {
	let Some((prefix, body)) = bytes.split_at_checked(HEADER_LEN) else {
		return Err(CodecError::InvalidMagic);
	};

	if prefix[..MAGIC.len()] != MAGIC {
		return Err(CodecError::InvalidMagic);
	}

	let version_bytes: [u8; 4] = prefix[MAGIC.len()..]
		.try_into()
		.expect("header slice is 4 bytes");
	let version = u32::from_le_bytes(version_bytes);

	if version != FORMAT_VERSION {
		return Err(CodecError::UnsupportedVersion {
			found: version,
			supported: FORMAT_VERSION,
		});
	}

	let decoder = GzDecoder::new(body);
	let mut limited = decoder.take((MAX_DECODED_BYTES + 1) as u64);
	let mut json = Vec::new();
	limited.read_to_end(&mut json)?;

	if json.len() > MAX_DECODED_BYTES {
		return Err(CodecError::TooLarge {
			limit: MAX_DECODED_BYTES,
		});
	}

	let trace: Trace = serde_json::from_slice(&json)?;

	if trace.header.format_version != FORMAT_VERSION {
		return Err(CodecError::UnsupportedVersion {
			found: trace.header.format_version,
			supported: FORMAT_VERSION,
		});
	}

	Ok(trace)
}

/// Serializes `trace` as compact JSON.
pub fn encode_json(trace: &Trace) -> Result<String, CodecError> {
	Ok(serde_json::to_string(trace)?)
}

/// Serializes `trace` as pretty-printed JSON.
pub fn encode_json_pretty(trace: &Trace) -> Result<String, CodecError> {
	Ok(serde_json::to_string_pretty(trace)?)
}

/// Deserializes a [`Trace`] from JSON.
pub fn decode_json(json: &str) -> Result<Trace, CodecError> {
	let trace: Trace = serde_json::from_str(json)?;

	if trace.header.format_version != FORMAT_VERSION {
		return Err(CodecError::UnsupportedVersion {
			found: trace.header.format_version,
			supported: FORMAT_VERSION,
		});
	}

	Ok(trace)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::CaptureReason;
	use crate::GuestPanic;
	use crate::Header;
	use crate::Input;
	use crate::Observation;
	use crate::ObservationEntry;
	use crate::Outcome;
	use crate::PanicLocation;
	use crate::Redaction;
	use crate::TapeEntry;
	use crate::sha256_hex;

	fn sample_trace() -> Trace {
		Trace {
			header: Header {
				format_version: FORMAT_VERSION,
				app_name: Some("demo".to_owned()),
				app_version: Some("0.1.0".to_owned()),
				platform: Some("linux".to_owned()),
				leptoskit_version: "0.4.0".to_owned(),
				guest_sha256: sha256_hex(b"wasm-bytes"),
				source_revision: Some("abc1234".to_owned()),
				abi_version: 1,
				wire_features: 3,
				fuel_budget: 2_000_000_000,
				capture_reason: CaptureReason::Trap,
				redaction: Redaction::None,
			},
			tape: vec![
				TapeEntry {
					seq: 0,
					offset_ms: 0,
					input: Input::WireFeatures { features: 3 },
				},
				TapeEntry {
					seq: 1,
					offset_ms: 1,
					input: Input::Viewport {
						width: 390.0,
						height: 844.0,
					},
				},
				TapeEntry {
					seq: 2,
					offset_ms: 2,
					input: Input::Start,
				},
				TapeEntry {
					seq: 3,
					offset_ms: 3,
					input: Input::Clock {
						unix_ms: 1_750_000_000_000,
					},
				},
				TapeEntry {
					seq: 4,
					offset_ms: 10,
					input: Input::Event {
						wire_id: 7,
						event_kind: 1,
						payload: Some(br#"{"value":"hello"}"#.to_vec()),
					},
				},
				TapeEntry {
					seq: 5,
					offset_ms: 12,
					input: Input::PluginTakeResult {
						call_id: 1,
						result: 4,
						bytes: b"pong".to_vec(),
					},
				},
				TapeEntry {
					seq: 6,
					offset_ms: 14,
					input: Input::PluginEventInfo {
						result: 1,
						info: Some([1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]),
					},
				},
			],
			observations: vec![
				ObservationEntry {
					step: 3,
					offset_ms: 4,
					observation: Observation::Commit {
						index: 1,
						tree_sha256: sha256_hex(b"tree-1"),
					},
				},
				ObservationEntry {
					step: 4,
					offset_ms: 11,
					observation: Observation::PluginRequest {
						plugin: 0,
						method: 2,
						plugin_name: Some("probe".to_owned()),
						body_sha256: sha256_hex(b"ping"),
						body_len: 4,
					},
				},
			],
			outcome: Outcome::Trap {
				step: 5,
				message: "unreachable".to_owned(),
				panic: Some(GuestPanic {
					message: "boom".to_owned(),
					location: Some(PanicLocation {
						file: "src/lib.rs".to_owned(),
						line: 42,
						column: 9,
					}),
				}),
			},
			truncated: false,
		}
	}

	#[test]
	fn binary_codec_round_trip() {
		let trace = sample_trace();
		let encoded = encode(&trace).expect("encode trace");
		assert_eq!(&encoded[..8], &MAGIC);
		assert_eq!(
			u32::from_le_bytes(encoded[8..12].try_into().unwrap()),
			FORMAT_VERSION
		);

		let decoded = decode(&encoded).expect("decode trace");
		assert_eq!(decoded, trace);
	}

	#[test]
	fn json_codec_round_trip() {
		let trace = sample_trace();
		let json = encode_json_pretty(&trace).expect("encode json");
		let decoded = decode_json(&json).expect("decode json");
		assert_eq!(decoded, trace);
	}

	#[test]
	fn rejects_bad_magic_and_version() {
		assert!(matches!(decode(b"short"), Err(CodecError::InvalidMagic)));
		assert!(matches!(
			decode(b"NOTRACE1\x01\x00\x00\x00abc"),
			Err(CodecError::InvalidMagic)
		));

		let mut wrong_version = Vec::new();
		wrong_version.extend_from_slice(&MAGIC);
		wrong_version.extend_from_slice(&99_u32.to_le_bytes());
		assert!(matches!(
			decode(&wrong_version),
			Err(CodecError::UnsupportedVersion {
				found: 99,
				supported: FORMAT_VERSION,
			})
		));
	}
}
