//! High-performance binary deltas between bundle or native binary versions.
//!
//! # Algorithm
//!
//! The encoder indexes `base` at fixed strides using a 64-byte Gear rolling
//! hash stored in a flat power-of-two chained hash table (zero per-bucket heap
//! allocations and zero `SipHash` overhead). While scanning `target`, the rolling
//! hash advances in `O(1)` time per byte (two instructions: shift + table add),
//! and candidate matches are extended forward and backward in 8-byte (`u64`)
//! word chunks at memory bandwidth.
//!
//! Containers compress each file in content-defined chunks that resynchronize
//! after an edit (see [`crate::bundle_directory`]), so an update's delta copies
//! every untouched chunk from the bytes already on disk and inserts only the
//! changed chunks.
//!
//! # Wire formats
//!
//! Two wire formats share the same [`Delta`] representation:
//!
//! - **Compact binary (`LKD2`, `.lkdelta`)**: 77-byte binary header (magic,
//!   flags, raw 32-byte base/target SHA-256 digests, little-endian target byte
//!   length) followed by a LEB128 varint op stream with raw literal bytes
//!   (optionally raw-deflate compressed when smaller). Eliminates base64's 33%
//!   wire bloat and supports [`apply_binary_delta_streaming`] in `O(64 KiB)`
//!   RAM even for multi-hundred-megabyte native desktop binaries.
//! - **JSON (`.jsondelta`)**: Compact JSON with base64-encoded literal inserts,
//!   retained for full backward compatibility with older registries and clients.

use std::io::Read;
use std::io::Seek;
use std::io::SeekFrom;
use std::io::Write;

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;

use crate::CodePushError;

/// Rolling hash window length in bytes (matches the 64-bit Gear shift width so
/// bytes older than 64 positions shift completely out with zero subtraction).
const WINDOW: usize = 64;

/// Stride in bytes between indexed base anchors. 256 bytes keeps the index
/// compact (~64 KiB per 4 MiB base, fitting in L2 cache) while finding matches
/// far finer than a 32–64 KiB compressed chunk.
const BASE_STRIDE: usize = 256;

/// Minimum match length required to emit a `Copy` op instead of a literal
/// insert.
const MIN_MATCH: usize = 64;

/// Maximum candidate base offsets stored per hash bucket. Caps worst-case
/// lookup work on highly repetitive inputs (such as zeroed data sections) so
/// encoding stays strictly linear.
const MAX_CANDIDATES: u8 = 16;

/// Sentinel value for empty hash-table slots / end of candidate chain.
const EMPTY_SLOT: u32 = u32::MAX;

/// Magic header for compact binary delta containers (`.lkdelta`).
pub const BINARY_DELTA_MAGIC: &[u8; 4] = b"LKD2";

/// Flag bit indicating the `LKD2` op payload is raw-deflate compressed.
const FLAG_DEFLATE: u8 = 0x01;

/// Fixed byte length of the `LKD2` header:
/// 4 (magic) + 1 (flags) + 32 (base sha256) + 32 (target sha256) + 8 (target len).
const BINARY_HEADER_LEN: usize = 77;

/// Opcode tag for [`DeltaOp::Copy`] in `LKD2`.
const OP_COPY: u8 = 0;

/// Opcode tag for [`DeltaOp::Insert`] in `LKD2`.
const OP_INSERT: u8 = 1;

/// Fixed streaming copy buffer size (64 KiB) for constant-memory patching.
const STREAM_BUF_LEN: usize = 64 * 1024;

/// The largest output [`apply_delta`] will produce: 512 MiB. Deltas come off
/// the network, so their declared output size is checked against this before
/// anything is allocated.
pub const MAX_DELTA_OUTPUT: u64 = 512 * 1024 * 1024;

/// SplitMix64-derived Gear table for `O(1)` 64-byte rolling hashing.
const GEAR: [u64; 256] = {
	let mut table = [0u64; 256];
	let mut state: u64 = 0x243f_6a88_85a3_08d3;
	let mut index = 0;
	while index < table.len() {
		state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
		let mut mixed = state;
		mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
		mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
		table[index] = mixed ^ (mixed >> 31);
		index += 1;
	}

	table
};

/// One delta instruction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeltaOp {
	/// Copies `len` bytes from `offset` in the base.
	Copy {
		/// The offset in the base bytes.
		offset: u64,
		/// The number of bytes to copy.
		len: u64,
	},
	/// Appends the literal bytes.
	Insert {
		/// The literal bytes, base64 encoded on JSON wire formats.
		#[serde(with = "base64_bytes")]
		bytes: Vec<u8>,
	},
}

/// Serializes bytes as one standard base64 string rather than serde's array
/// of numbers, which costs up to four bytes of JSON per byte.
mod base64_bytes {
	use base64::Engine;
	use base64::engine::general_purpose::STANDARD;
	use serde::Deserialize;
	use serde::Deserializer;
	use serde::Serializer;

	pub(super) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
		serializer.serialize_str(&STANDARD.encode(bytes))
	}

	pub(super) fn deserialize<'de, D: Deserializer<'de>>(
		deserializer: D,
	) -> Result<Vec<u8>, D::Error> {
		let encoded = String::deserialize(deserializer)?;
		STANDARD.decode(encoded).map_err(serde::de::Error::custom)
	}
}

/// A binary delta from a base to a target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delta {
	/// The SHA-256 of the base this delta was computed against.
	pub base_hash: String,
	/// The SHA-256 of the target this delta produces.
	pub target_hash: String,
	/// The instructions, in order.
	pub ops: Vec<DeltaOp>,
}

/// Summary returned by [`apply_binary_delta_streaming`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamingPatchSummary {
	/// Verified lowercase hex SHA-256 of the base input.
	pub base_hash: String,
	/// Verified lowercase hex SHA-256 of the written target output.
	pub target_hash: String,
	/// Total bytes written to the output sink.
	pub target_bytes: u64,
	/// Bytes copied directly from the base input.
	pub copied_bytes: u64,
	/// Literal bytes inserted from the delta stream.
	pub inserted_bytes: u64,
}

impl Delta {
	/// Total uncompressed byte length of the target this delta reconstructs,
	/// computed with checked arithmetic.
	pub fn target_len(&self) -> Option<u64> {
		self.ops.iter().try_fold(0u64, |acc, op| {
			let len = match op {
				DeltaOp::Copy { len, .. } => *len,
				DeltaOp::Insert { bytes } => bytes.len() as u64,
			};

			acc.checked_add(len)
		})
	}

	/// Encodes this delta in the compact `LKD2` binary wire format (`.lkdelta`),
	/// automatically raw-deflating the op stream when compression shrinks it.
	pub fn encode_binary(&self) -> Result<Vec<u8>, CodePushError> {
		let base_digest = parse_sha256_bytes(&self.base_hash)?;
		let target_digest = parse_sha256_bytes(&self.target_hash)?;
		let target_len = self.target_len().ok_or_else(|| {
			CodePushError::Malformed("delta target length overflows u64".to_owned())
		})?;

		let raw_capacity = self.ops.iter().fold(16usize, |acc, op| match op {
			DeltaOp::Copy { .. } => acc + 12,
			DeltaOp::Insert { bytes } => acc + 6 + bytes.len(),
		});

		let mut raw_body = Vec::with_capacity(raw_capacity);
		write_varint(&mut raw_body, self.ops.len() as u64);

		for op in &self.ops {
			match op {
				DeltaOp::Copy { offset, len } => {
					raw_body.push(OP_COPY);
					write_varint(&mut raw_body, *offset);
					write_varint(&mut raw_body, *len);
				}
				DeltaOp::Insert { bytes } => {
					raw_body.push(OP_INSERT);
					write_varint(&mut raw_body, bytes.len() as u64);
					raw_body.extend_from_slice(bytes);
				}
			}
		}

		let (flags, payload) = if raw_body.len() > 256 {
			let mut encoder = DeflateEncoder::new(
				Vec::with_capacity(raw_body.len() / 2 + 64),
				Compression::fast(),
			);
			encoder.write_all(&raw_body)?;
			let compressed = encoder.finish()?;

			if compressed.len().saturating_mul(16) < raw_body.len().saturating_mul(15) {
				(FLAG_DEFLATE, compressed)
			} else {
				(0u8, raw_body)
			}
		} else {
			(0u8, raw_body)
		};

		let mut out = Vec::with_capacity(BINARY_HEADER_LEN + payload.len());
		out.extend_from_slice(BINARY_DELTA_MAGIC);
		out.push(flags);
		out.extend_from_slice(&base_digest);
		out.extend_from_slice(&target_digest);
		out.extend_from_slice(&target_len.to_le_bytes());
		out.extend_from_slice(&payload);
		Ok(out)
	}

	/// Decodes a `LKD2` binary delta into memory, enforcing `max_output` before
	/// allocating literal inserts.
	pub fn decode_binary(bytes: &[u8]) -> Result<Self, CodePushError> {
		Self::decode_binary_within(bytes, MAX_DELTA_OUTPUT)
	}

	/// Decodes a `LKD2` binary delta with a caller-chosen output byte bound.
	pub fn decode_binary_within(bytes: &[u8], max_output: u64) -> Result<Self, CodePushError> {
		let header = parse_binary_header(bytes, max_output)?;
		let payload = &bytes[BINARY_HEADER_LEN..];

		if header.flags & FLAG_DEFLATE != 0 {
			let mut decoder = DeflateDecoder::new(payload);
			decode_binary_ops(&mut decoder, header, max_output)
		} else {
			let mut cursor = payload;
			decode_binary_ops(&mut cursor, header, max_output)
		}
	}
}

struct BinaryHeader {
	flags: u8,
	base_hash: String,
	target_hash: String,
	target_len: u64,
}

fn parse_binary_header(bytes: &[u8], max_output: u64) -> Result<BinaryHeader, CodePushError> {
	if bytes.len() < BINARY_HEADER_LEN || &bytes[..4] != BINARY_DELTA_MAGIC {
		return Err(CodePushError::Malformed(
			"not an LKD2 binary delta".to_owned(),
		));
	}

	let flags = bytes[4];

	if flags & !FLAG_DEFLATE != 0 {
		return Err(CodePushError::Malformed(format!(
			"unsupported LKD2 binary delta flags: 0x{flags:02x}"
		)));
	}

	let base_hash = hex::encode(&bytes[5..37]);
	let target_hash = hex::encode(&bytes[37..69]);
	let target_len = u64::from_le_bytes(
		bytes[69..77]
			.try_into()
			.expect("binary header length slice is 8 bytes"),
	);

	if target_len > max_output {
		return Err(CodePushError::Malformed(format!(
			"delta output ({target_len} bytes) exceeds the {max_output} byte limit"
		)));
	}

	Ok(BinaryHeader {
		flags,
		base_hash,
		target_hash,
		target_len,
	})
}

/// Decodes a validated `LKD2` op stream into an in-memory [`Delta`], enforcing
/// declared target length and `max_output` caps against allocation bombs.
fn decode_binary_ops<R: Read>(
	reader: &mut R,
	header: BinaryHeader,
	max_output: u64,
) -> Result<Delta, CodePushError> {
	let op_count = read_varint(reader)?;
	// Each op emits at least one byte (or is a valid zero-len op), so cap
	// upfront capacity against a reasonable bound to defeat allocation bombs.
	let max_ops = max_output.saturating_add(1).min(4 * 1024 * 1024);

	if op_count > max_ops {
		return Err(CodePushError::Malformed(format!(
			"binary delta op count {op_count} exceeds limit"
		)));
	}

	let mut ops = Vec::with_capacity((op_count as usize).min(65_536));
	let mut total: u64 = 0;

	for _ in 0..op_count {
		let op = decode_single_binary_op(reader, &header, max_output, &mut total)?;
		ops.push(op);
	}

	if total != header.target_len {
		return Err(CodePushError::Malformed(format!(
			"binary delta ops produce {total} bytes, expected {}",
			header.target_len
		)));
	}

	ensure_eof(reader)?;

	Ok(Delta {
		base_hash: header.base_hash,
		target_hash: header.target_hash,
		ops,
	})
}

fn decode_single_binary_op<R: Read>(
	reader: &mut R,
	header: &BinaryHeader,
	max_output: u64,
	total: &mut u64,
) -> Result<DeltaOp, CodePushError> {
	let mut tag = [0u8; 1];
	reader
		.read_exact(&mut tag)
		.map_err(|_| CodePushError::Malformed("truncated binary delta op".to_owned()))?;

	match tag[0] {
		OP_COPY => {
			let offset = read_varint(reader)?;
			let len = read_varint(reader)?;
			*total = checked_target_sum(*total, len, header.target_len.min(max_output))?;

			Ok(DeltaOp::Copy { offset, len })
		}
		OP_INSERT => {
			let len = read_varint(reader)?;
			*total = checked_target_sum(*total, len, header.target_len.min(max_output))?;
			let byte_len = usize::try_from(len).map_err(|_| {
				CodePushError::Malformed("binary delta insert length overflows usize".to_owned())
			})?;
			let mut literal = vec![0u8; byte_len];
			reader.read_exact(&mut literal).map_err(|_| {
				CodePushError::Malformed("truncated binary delta insert bytes".to_owned())
			})?;

			Ok(DeltaOp::Insert { bytes: literal })
		}
		other => Err(CodePushError::Malformed(format!(
			"unknown binary delta op tag {other}"
		))),
	}
}

fn checked_target_sum(current: u64, len: u64, limit: u64) -> Result<u64, CodePushError> {
	current
		.checked_add(len)
		.filter(|&sum| sum <= limit)
		.ok_or_else(|| {
			CodePushError::Malformed("delta output exceeds declared target length".to_owned())
		})
}

fn ensure_eof<R: Read>(reader: &mut R) -> Result<(), CodePushError> {
	let mut trailing = [0u8; 1];

	if reader.read(&mut trailing).unwrap_or(0) != 0 {
		return Err(CodePushError::Malformed(
			"trailing bytes follow binary delta op stream".to_owned(),
		));
	}

	Ok(())
}

/// Walks a single hash-bucket chain in the flat anchor index to find the
/// longest matching run in `base` at `target[position..]`, short-circuiting
/// once a match reaches the end of `target`.
#[inline]
fn find_best_match(
	base: &[u8],
	target: &[u8],
	position: usize,
	mut candidate: u32,
	next: &[u32],
) -> Option<(usize, usize)> {
	let mut best: Option<(usize, usize)> = None;

	while candidate != EMPTY_SLOT {
		let base_offset = (candidate as usize) * BASE_STRIDE;
		candidate = next[candidate as usize];

		if base[base_offset..base_offset + 8] != target[position..position + 8] {
			continue;
		}

		let length = extend_match_fast(base, base_offset, target, position);

		if length < MIN_MATCH || best.is_some_and(|(_, best_len)| length <= best_len) {
			continue;
		}

		best = Some((base_offset, length));

		if position + length == target.len() {
			break;
		}
	}

	best
}

struct AnchorIndex {
	shift: u32,
	heads: Vec<u32>,
	present: Vec<u64>,
	next: Vec<u32>,
}

impl AnchorIndex {
	fn build(base: &[u8]) -> Self {
		let anchor_count = (base.len() - WINDOW) / BASE_STRIDE + 1;
		let table_len = (anchor_count.saturating_mul(2))
			.next_power_of_two()
			.clamp(64, 1 << 22);
		let shift = 64 - table_len.trailing_zeros();

		let mut heads = vec![EMPTY_SLOT; table_len];
		let mut present = vec![0u64; table_len >> 6];
		let mut counts = vec![0u8; table_len];
		let mut next = vec![EMPTY_SLOT; anchor_count];
		let mut tails = vec![EMPTY_SLOT; table_len];

		for idx in 0..anchor_count {
			let offset = idx * BASE_STRIDE;
			let hash = gear_window_hash(&base[offset..offset + WINDOW]);
			let bucket = hash_bucket(hash, shift);

			if counts[bucket] >= MAX_CANDIDATES {
				continue;
			}

			let slot = idx as u32;
			insert_anchor(
				&mut heads,
				&mut tails,
				&mut next,
				&mut present,
				bucket,
				slot,
			);
			counts[bucket] += 1;
		}

		Self {
			shift,
			heads,
			present,
			next,
		}
	}

	#[inline]
	fn lookup(
		&self,
		rolling: u64,
		base: &[u8],
		target: &[u8],
		pos: usize,
	) -> Option<(usize, usize)> {
		let bucket = hash_bucket(rolling, self.shift);

		// L1-resident 1-bit presence check skips L2/L3 misses on unmatched runs.
		if (self.present[bucket >> 6] & (1u64 << (bucket & 63))) == 0 {
			return None;
		}

		find_best_match(base, target, pos, self.heads[bucket], &self.next)
	}
}

#[inline]
fn insert_anchor(
	heads: &mut [u32],
	tails: &mut [u32],
	next: &mut [u32],
	present: &mut [u64],
	bucket: usize,
	slot: u32,
) {
	if heads[bucket] == EMPTY_SLOT {
		heads[bucket] = slot;
		tails[bucket] = slot;
		present[bucket >> 6] |= 1u64 << (bucket & 63);
		return;
	}

	next[tails[bucket] as usize] = slot;
	tails[bucket] = slot;
}

/// Emits any unmatched literal prefix followed by the matched copy span,
/// extending backward into the pending literal buffer when possible.
fn emit_match_ops(
	ops: &mut Vec<DeltaOp>,
	base: &[u8],
	target: &[u8],
	literal_start: usize,
	position: usize,
	base_offset: usize,
	forward: usize,
) {
	let pending = &target[literal_start..position];
	let back = extend_backward_fast(base, base_offset, pending);
	let literal_end = position - back;

	if literal_end > literal_start {
		ops.push(DeltaOp::Insert {
			bytes: target[literal_start..literal_end].to_vec(),
		});
	}

	let copy_start = base_offset - back;
	let copy_len = back + forward;
	push_copy(ops, copy_start as u64, copy_len as u64);
}

/// Computes the delta from `base` to `target` using an `O(1)` Gear rolling hash
/// and 8-byte word-aligned match extension.
pub fn create_delta(base: &[u8], target: &[u8]) -> Delta {
	create_delta_with_hashes(
		base,
		target,
		crate::manifest::hash_bytes(base),
		crate::manifest::hash_bytes(target),
	)
}

/// Computes the delta from `base` to `target` when callers already hold the
/// verified SHA-256 digests of `base` and `target`, skipping two full-buffer
/// hash passes.
pub fn create_delta_with_hashes(
	base: &[u8],
	target: &[u8],
	base_hash: String,
	target_hash: String,
) -> Delta {
	let mut ops: Vec<DeltaOp> = Vec::new();

	if base.len() < WINDOW || target.len() < WINDOW {
		if !target.is_empty() {
			ops.push(DeltaOp::Insert {
				bytes: target.to_vec(),
			});
		}

		return Delta {
			base_hash,
			target_hash,
			ops,
		};
	}

	let index = AnchorIndex::build(base);
	let mut literal_start = 0usize;
	let mut position = 0usize;
	let limit = target.len() - WINDOW;

	// Warm initial 64-byte rolling hash at position 0.
	let mut rolling = gear_window_hash(&target[..WINDOW]);

	while position <= limit {
		if let Some((base_offset, forward)) = index.lookup(rolling, base, target, position) {
			emit_match_ops(
				&mut ops,
				base,
				target,
				literal_start,
				position,
				base_offset,
				forward,
			);
			position += forward;
			literal_start = position;
			rolling = next_window_hash(target, position, limit);
			continue;
		}

		position += 1;

		if position <= limit {
			rolling = (rolling << 1).wrapping_add(GEAR[usize::from(target[position + WINDOW - 1])]);
		}
	}

	if literal_start < target.len() {
		ops.push(DeltaOp::Insert {
			bytes: target[literal_start..].to_vec(),
		});
	}

	Delta {
		base_hash,
		target_hash,
		ops,
	}
}

#[inline]
fn next_window_hash(target: &[u8], position: usize, limit: usize) -> u64 {
	if position <= limit {
		gear_window_hash(&target[position..position + WINDOW])
	} else {
		0
	}
}

/// Applies a delta to `base`, producing the target bytes.
///
/// The base hash is verified first, then every op is bounds-checked and the
/// total output length is computed with checked arithmetic and capped at
/// [`MAX_DELTA_OUTPUT`] before the output is allocated. The result must hash
/// to the delta's target hash.
pub fn apply_delta(base: &[u8], delta: &Delta) -> Result<Vec<u8>, CodePushError> {
	apply_delta_within(base, delta, MAX_DELTA_OUTPUT)
}

/// [`apply_delta`] with a caller-chosen output limit, for hosts that bound
/// memory more tightly than [`MAX_DELTA_OUTPUT`], such as mobile apps.
pub fn apply_delta_within(
	base: &[u8],
	delta: &Delta,
	max_output: u64,
) -> Result<Vec<u8>, CodePushError> {
	let actual = crate::manifest::hash_bytes(base);
	apply_delta_with_base_hash(base, &actual, delta, max_output)
}

/// Applies a delta when the caller has already computed and verified `base_hash`
/// for `base`, avoiding a redundant SHA-256 pass over the entire base buffer.
pub fn apply_delta_with_base_hash(
	base: &[u8],
	base_hash: &str,
	delta: &Delta,
	max_output: u64,
) -> Result<Vec<u8>, CodePushError> {
	if base_hash != delta.base_hash {
		return Err(CodePushError::DeltaBaseMismatch {
			expected: delta.base_hash.clone(),
			actual: base_hash.to_owned(),
		});
	}

	let mut total: u64 = 0;

	for op in &delta.ops {
		let len = match op {
			DeltaOp::Copy { offset, len } => {
				let in_bounds = offset
					.checked_add(*len)
					.is_some_and(|end| end <= base.len() as u64);
				if !in_bounds {
					return Err(CodePushError::Malformed(format!(
						"delta copy out of bounds: {offset} + {len} over {}",
						base.len()
					)));
				}
				*len
			}

			DeltaOp::Insert { bytes } => bytes.len() as u64,
		};

		total = total
			.checked_add(len)
			.filter(|&total| total <= max_output)
			.ok_or_else(|| {
				CodePushError::Malformed(format!(
					"delta output exceeds the {max_output} byte limit"
				))
			})?;
	}

	let mut out = Vec::with_capacity(total as usize);
	let mut hasher = Sha256::new();

	for op in &delta.ops {
		match op {
			// Bounds were checked above, and both ends fit in `base.len()`.
			DeltaOp::Copy { offset, len } => {
				let start = *offset as usize;
				let slice = &base[start..start + *len as usize];
				out.extend_from_slice(slice);
				hasher.update(slice);
			}
			DeltaOp::Insert { bytes } => {
				out.extend_from_slice(bytes);
				hasher.update(bytes);
			}
		}
	}

	let produced = hex::encode(hasher.finalize());

	if produced != delta.target_hash {
		return Err(CodePushError::HashMismatch {
			path: "<delta result>".to_owned(),
			expected: delta.target_hash.clone(),
			actual: produced,
		});
	}

	Ok(out)
}

/// Applies an `LKD2` binary delta directly to an in-memory `base` buffer without
/// constructing an intermediate `Delta` Vec of literal allocations.
pub fn apply_binary_delta(
	base: &[u8],
	verified_base_hash: Option<&str>,
	delta_bytes: &[u8],
	max_output: u64,
) -> Result<Vec<u8>, CodePushError> {
	let header = parse_binary_header(delta_bytes, max_output)?;
	let actual_base_hash;
	let base_hash = if let Some(hash) = verified_base_hash {
		hash
	} else {
		actual_base_hash = crate::manifest::hash_bytes(base);
		&actual_base_hash
	};

	if base_hash != header.base_hash {
		return Err(CodePushError::DeltaBaseMismatch {
			expected: header.base_hash,
			actual: base_hash.to_owned(),
		});
	}

	let mut out = Vec::with_capacity(header.target_len as usize);
	let mut hasher = Sha256::new();
	let payload = &delta_bytes[BINARY_HEADER_LEN..];

	if header.flags & FLAG_DEFLATE != 0 {
		let mut decoder = DeflateDecoder::new(payload);
		apply_binary_ops_to_vec(base, &mut decoder, header.target_len, &mut out, &mut hasher)?;
	} else {
		let mut cursor = payload;
		apply_binary_ops_to_vec(base, &mut cursor, header.target_len, &mut out, &mut hasher)?;
	}

	let produced = hex::encode(hasher.finalize());

	if produced != header.target_hash {
		return Err(CodePushError::HashMismatch {
			path: "<delta result>".to_owned(),
			expected: header.target_hash,
			actual: produced,
		});
	}

	Ok(out)
}

fn apply_binary_ops_to_vec<R: Read>(
	base: &[u8],
	reader: &mut R,
	target_len: u64,
	out: &mut Vec<u8>,
	hasher: &mut Sha256,
) -> Result<(), CodePushError> {
	let op_count = read_varint(reader)?;
	let mut written: u64 = 0;

	for _ in 0..op_count {
		let mut tag = [0u8; 1];
		reader
			.read_exact(&mut tag)
			.map_err(|_| CodePushError::Malformed("truncated binary delta op".to_owned()))?;

		match tag[0] {
			OP_COPY => {
				let offset = read_varint(reader)?;
				let len = read_varint(reader)?;
				let end = offset
					.checked_add(len)
					.filter(|&end| end <= base.len() as u64)
					.ok_or_else(|| {
						CodePushError::Malformed(format!(
							"delta copy out of bounds: {offset} + {len} over {}",
							base.len()
						))
					})?;
				written = written
					.checked_add(len)
					.filter(|&sum| sum <= target_len)
					.ok_or_else(|| {
						CodePushError::Malformed(
							"delta output exceeds declared target length".to_owned(),
						)
					})?;
				let slice = &base[offset as usize..end as usize];
				out.extend_from_slice(slice);
				hasher.update(slice);
			}
			OP_INSERT => {
				let len = read_varint(reader)?;
				written = written
					.checked_add(len)
					.filter(|&sum| sum <= target_len)
					.ok_or_else(|| {
						CodePushError::Malformed(
							"delta output exceeds declared target length".to_owned(),
						)
					})?;
				let start = out.len();
				let byte_len = len as usize;
				out.resize(start + byte_len, 0);
				reader.read_exact(&mut out[start..]).map_err(|_| {
					CodePushError::Malformed("truncated binary delta insert bytes".to_owned())
				})?;
				hasher.update(&out[start..]);
			}
			other => {
				return Err(CodePushError::Malformed(format!(
					"unknown binary delta op tag {other}"
				)));
			}
		}
	}

	if written != target_len {
		return Err(CodePushError::Malformed(format!(
			"binary delta produced {written} bytes, expected {target_len}"
		)));
	}

	let mut trailing = [0u8; 1];

	if reader.read(&mut trailing).unwrap_or(0) != 0 {
		return Err(CodePushError::Malformed(
			"trailing bytes follow binary delta op stream".to_owned(),
		));
	}

	Ok(())
}

/// Resolves the base file's SHA-256 hash either from a caller-provided verified
/// digest or by streaming `base_len` bytes through `buf`.
fn resolve_base_hash<R: Read + Seek>(
	base: &mut R,
	base_len: u64,
	verified_base_hash: Option<&str>,
	buf: &mut [u8],
) -> Result<String, CodePushError> {
	if let Some(hash) = verified_base_hash {
		return Ok(hash.to_owned());
	}

	base.seek(SeekFrom::Start(0))?;
	let mut base_hasher = Sha256::new();
	let mut remaining = base_len;

	while remaining > 0 {
		let want = (remaining as usize).min(buf.len());
		let read = base.read(&mut buf[..want])?;

		if read == 0 {
			return Err(CodePushError::Malformed(
				"base input ended before declared base_len".to_owned(),
			));
		}

		base_hasher.update(&buf[..read]);
		remaining -= read as u64;
	}

	Ok(hex::encode(base_hasher.finalize()))
}

/// Applies an `LKD2` binary delta stream using fixed 64 KiB I/O buffers on the
/// fly. Designed for both `.lkb` Wasm bundles and large (50–300+ MiB) native
/// desktop binary updates without loading either file into RAM.
pub fn apply_binary_delta_streaming<R: Read + Seek, D: Read, W: Write>(
	base: &mut R,
	base_len: u64,
	verified_base_hash: Option<&str>,
	mut delta_reader: D,
	output: &mut W,
	max_output: u64,
) -> Result<StreamingPatchSummary, CodePushError> {
	let mut header_bytes = [0u8; BINARY_HEADER_LEN];
	delta_reader
		.read_exact(&mut header_bytes)
		.map_err(|_| CodePushError::Malformed("truncated LKD2 binary delta header".to_owned()))?;
	let header = parse_binary_header(&header_bytes, max_output)?;

	let mut buf = vec![0u8; STREAM_BUF_LEN];
	let actual_base_hash = resolve_base_hash(base, base_len, verified_base_hash, &mut buf)?;

	if actual_base_hash != header.base_hash {
		return Err(CodePushError::DeltaBaseMismatch {
			expected: header.base_hash,
			actual: actual_base_hash,
		});
	}

	let mut out_hasher = Sha256::new();
	let (copied_bytes, inserted_bytes) = if header.flags & FLAG_DEFLATE != 0 {
		let mut decoder = DeflateDecoder::new(delta_reader);
		stream_binary_ops(
			base,
			base_len,
			&mut decoder,
			output,
			header.target_len,
			&mut out_hasher,
			&mut buf,
		)?
	} else {
		stream_binary_ops(
			base,
			base_len,
			&mut delta_reader,
			output,
			header.target_len,
			&mut out_hasher,
			&mut buf,
		)?
	};

	output.flush()?;
	let produced = hex::encode(out_hasher.finalize());

	if produced != header.target_hash {
		return Err(CodePushError::HashMismatch {
			path: "<delta result>".to_owned(),
			expected: header.target_hash,
			actual: produced,
		});
	}

	Ok(StreamingPatchSummary {
		base_hash: header.base_hash,
		target_hash: produced,
		target_bytes: header.target_len,
		copied_bytes,
		inserted_bytes,
	})
}

/// Streams a validated `LKD2` op sequence directly into `output` while updating
/// the running SHA-256 digest in fixed `buf.len()` chunks.
fn stream_binary_ops<R: Read + Seek, D: Read, W: Write>(
	base: &mut R,
	base_len: u64,
	delta: &mut D,
	output: &mut W,
	target_len: u64,
	out_hasher: &mut Sha256,
	buf: &mut [u8],
) -> Result<(u64, u64), CodePushError> {
	let op_count = read_varint(delta)?;
	let mut written: u64 = 0;
	let mut copied_bytes: u64 = 0;
	let mut inserted_bytes: u64 = 0;

	for _ in 0..op_count {
		let mut tag = [0u8; 1];
		delta
			.read_exact(&mut tag)
			.map_err(|_| CodePushError::Malformed("truncated binary delta op".to_owned()))?;

		match tag[0] {
			OP_COPY => {
				let len = stream_copy_op(
					base,
					base_len,
					delta,
					output,
					target_len,
					&mut written,
					out_hasher,
					buf,
				)?;
				copied_bytes += len;
			}
			OP_INSERT => {
				let len =
					stream_insert_op(delta, output, target_len, &mut written, out_hasher, buf)?;
				inserted_bytes += len;
			}
			other => {
				return Err(CodePushError::Malformed(format!(
					"unknown binary delta op tag {other}"
				)));
			}
		}
	}

	if written != target_len {
		return Err(CodePushError::Malformed(format!(
			"binary delta produced {written} bytes, expected {target_len}"
		)));
	}

	ensure_eof(delta)?;

	Ok((copied_bytes, inserted_bytes))
}

#[allow(clippy::too_many_arguments)]
fn stream_copy_op<R: Read + Seek, D: Read, W: Write>(
	base: &mut R,
	base_len: u64,
	delta: &mut D,
	output: &mut W,
	target_len: u64,
	written: &mut u64,
	out_hasher: &mut Sha256,
	buf: &mut [u8],
) -> Result<u64, CodePushError> {
	let offset = read_varint(delta)?;
	let len = read_varint(delta)?;

	if offset.checked_add(len).is_none_or(|end| end > base_len) {
		return Err(CodePushError::Malformed(format!(
			"delta copy out of bounds: {offset} + {len} over {base_len}"
		)));
	}

	*written = checked_target_sum(*written, len, target_len)?;
	base.seek(SeekFrom::Start(offset))?;
	pump_exact(base, output, out_hasher, buf, len, None)?;

	Ok(len)
}

fn stream_insert_op<D: Read, W: Write>(
	delta: &mut D,
	output: &mut W,
	target_len: u64,
	written: &mut u64,
	out_hasher: &mut Sha256,
	buf: &mut [u8],
) -> Result<u64, CodePushError> {
	let len = read_varint(delta)?;
	*written = checked_target_sum(*written, len, target_len)?;
	pump_exact(
		delta,
		output,
		out_hasher,
		buf,
		len,
		Some("truncated binary delta insert bytes"),
	)?;

	Ok(len)
}

fn pump_exact<R: Read, W: Write>(
	src: &mut R,
	output: &mut W,
	out_hasher: &mut Sha256,
	buf: &mut [u8],
	mut remaining: u64,
	eof_err: Option<&str>,
) -> Result<(), CodePushError> {
	while remaining > 0 {
		let want = (remaining as usize).min(buf.len());

		if let Some(msg) = eof_err {
			src.read_exact(&mut buf[..want])
				.map_err(|_| CodePushError::Malformed(msg.to_owned()))?;
		} else {
			src.read_exact(&mut buf[..want])?;
		}

		output.write_all(&buf[..want])?;
		out_hasher.update(&buf[..want]);
		remaining -= want as u64;
	}

	Ok(())
}

fn push_copy(ops: &mut Vec<DeltaOp>, offset: u64, len: u64) {
	if let Some(DeltaOp::Copy {
		offset: prev_offset,
		len: prev_len,
	}) = ops.last_mut()
		&& prev_offset.checked_add(*prev_len) == Some(offset)
	{
		*prev_len += len;

		return;
	}

	ops.push(DeltaOp::Copy { offset, len });
}

#[inline]
fn gear_window_hash(window: &[u8]) -> u64 {
	let mut hash = 0u64;

	for &byte in window {
		hash = (hash << 1).wrapping_add(GEAR[usize::from(byte)]);
	}

	hash
}

#[inline]
fn hash_bucket(hash: u64, shift: u32) -> usize {
	let mixed = (hash ^ (hash >> 32)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
	(mixed >> shift) as usize
}

/// Extends a match forward in 8-byte word chunks.
#[inline]
fn extend_match_fast(
	base: &[u8],
	base_offset: usize,
	target: &[u8],
	target_offset: usize,
) -> usize {
	let max_len = (base.len() - base_offset).min(target.len() - target_offset);
	let a = &base[base_offset..base_offset + max_len];
	let b = &target[target_offset..target_offset + max_len];
	let mut matched = 0usize;

	while matched + 8 <= max_len {
		let wa = u64::from_ne_bytes(a[matched..matched + 8].try_into().expect("8-byte slice"));
		let wb = u64::from_ne_bytes(b[matched..matched + 8].try_into().expect("8-byte slice"));
		let diff = wa ^ wb;

		if diff != 0 {
			#[cfg(target_endian = "little")]
			let bytes = (diff.trailing_zeros() / 8) as usize;
			#[cfg(target_endian = "big")]
			let bytes = (diff.leading_zeros() / 8) as usize;

			return matched + bytes;
		}

		matched += 8;
	}

	while matched < max_len && a[matched] == b[matched] {
		matched += 1;
	}

	matched
}

/// Extends a match backward into pending `literal` bytes in 8-byte word chunks.
#[inline]
fn extend_backward_fast(base: &[u8], base_offset: usize, literal: &[u8]) -> usize {
	let max_back = base_offset.min(literal.len());
	let mut back = 0usize;

	while back + 8 <= max_back {
		let b_start = base_offset - back - 8;
		let l_start = literal.len() - back - 8;
		let wa = u64::from_ne_bytes(base[b_start..b_start + 8].try_into().expect("8-byte slice"));
		let wb = u64::from_ne_bytes(
			literal[l_start..l_start + 8]
				.try_into()
				.expect("8-byte slice"),
		);
		let diff = wa ^ wb;

		if diff != 0 {
			#[cfg(target_endian = "little")]
			let bytes = (diff.leading_zeros() / 8) as usize;
			#[cfg(target_endian = "big")]
			let bytes = (diff.trailing_zeros() / 8) as usize;

			return back + bytes;
		}

		back += 8;
	}

	while back < max_back && base[base_offset - back - 1] == literal[literal.len() - back - 1] {
		back += 1;
	}

	back
}

fn parse_sha256_bytes(hex_str: &str) -> Result<[u8; 32], CodePushError> {
	let bytes = hex::decode(hex_str)
		.map_err(|_| CodePushError::Malformed(format!("invalid SHA-256 hex digest: {hex_str}")))?;
	bytes
		.try_into()
		.map_err(|_| CodePushError::Malformed(format!("SHA-256 digest is not 32 bytes: {hex_str}")))
}

fn write_varint(out: &mut Vec<u8>, mut value: u64) {
	loop {
		let byte = (value & 0x7f) as u8;
		value >>= 7;

		if value == 0 {
			out.push(byte);
			break;
		}

		out.push(byte | 0x80);
	}
}

fn read_varint<R: Read>(reader: &mut R) -> Result<u64, CodePushError> {
	let mut result: u64 = 0;
	let mut shift: u32 = 0;

	loop {
		let mut byte = [0u8; 1];
		reader
			.read_exact(&mut byte)
			.map_err(|_| CodePushError::Malformed("truncated varint in binary delta".to_owned()))?;
		let low = u64::from(byte[0] & 0x7f);

		if shift == 63 && low > 1 {
			return Err(CodePushError::Malformed(
				"varint overflows u64 in binary delta".to_owned(),
			));
		}

		result |= low << shift;

		if byte[0] & 0x80 == 0 {
			return Ok(result);
		}

		shift += 7;

		if shift > 63 {
			return Err(CodePushError::Malformed(
				"varint exceeds 10 bytes in binary delta".to_owned(),
			));
		}
	}
}

#[cfg(test)]
mod tests {
	use std::io::Cursor;

	use super::*;

	#[test]
	fn apply_rejects_output_over_the_limit_before_allocating() {
		let base = vec![0u8; 1024 * 1024];
		let copies = MAX_DELTA_OUTPUT / base.len() as u64 + 1;
		let delta = Delta {
			base_hash: crate::manifest::hash_bytes(&base),
			target_hash: String::new(),
			ops: (0..copies)
				.map(|_| DeltaOp::Copy {
					offset: 0,
					len: base.len() as u64,
				})
				.collect(),
		};
		let result = apply_delta(&base, &delta);
		assert!(
			matches!(&result, Err(CodePushError::Malformed(message)) if message.contains("limit")),
			"got {result:?}"
		);
	}

	#[test]
	fn inserted_bytes_travel_as_base64() {
		let delta = Delta {
			base_hash: "base".to_owned(),
			target_hash: "target".to_owned(),
			ops: vec![
				DeltaOp::Copy { offset: 0, len: 3 },
				DeltaOp::Insert {
					bytes: vec![0, 1, 2, 255],
				},
			],
		};
		let json = serde_json::to_string(&delta).expect("serialize");
		assert_eq!(
			json,
			r#"{"base_hash":"base","target_hash":"target","ops":[{"Copy":{"offset":0,"len":3}},{"Insert":{"bytes":"AAEC/w=="}}]}"#
		);
		assert_eq!(
			serde_json::from_str::<Delta>(&json).expect("deserialize"),
			delta
		);
		assert!(serde_json::from_str::<Delta>(&json.replace("AAEC/w==", "not base64!")).is_err());
	}

	#[test]
	fn matches_extend_back_over_bytes_the_base_shares() {
		// The edit lands mid-block, so the next stride-aligned match starts
		// after shared bytes that only extending backwards recovers.
		let mut state = 0x2545_f491_4f6c_dd1d_u64;
		let base: Vec<u8> = (0..8 * 512)
			.map(|_| {
				state ^= state << 13;
				state ^= state >> 7;
				state ^= state << 17;
				state as u8
			})
			.collect();
		let mut target = base.clone();
		target[512 + 10] ^= 0xff;
		let delta = create_delta(&base, &target);
		assert_eq!(apply_delta(&base, &delta).expect("apply"), target);
		let inserted: usize = delta
			.ops
			.iter()
			.map(|op| match op {
				DeltaOp::Insert { bytes } => bytes.len(),
				DeltaOp::Copy { .. } => 0,
			})
			.sum();
		assert!(
			inserted < 16,
			"{inserted} bytes inserted for one changed byte"
		);
	}

	#[test]
	fn a_base_of_one_repeated_block_encodes_in_linear_time() {
		// Every base block hashes alike. Without a cap on candidates, a
		// matching target position tries all offsets, making encoding quadratic.
		let base = vec![0u8; 4 * 1024 * 1024];
		let mut target = base.clone();
		target[2 * 1024 * 1024] = 1;
		let delta = create_delta(&base, &target);
		assert_eq!(apply_delta(&base, &delta).expect("apply"), target);
		assert!(delta.ops.len() <= 4, "{:?}", delta.ops);
	}

	#[test]
	fn apply_rejects_copies_whose_end_overflows() {
		let base = vec![0u8; 16];
		let delta = Delta {
			base_hash: crate::manifest::hash_bytes(&base),
			target_hash: String::new(),
			ops: vec![DeltaOp::Copy {
				offset: 8,
				len: u64::MAX,
			}],
		};
		let result = apply_delta(&base, &delta);
		assert!(
			matches!(result, Err(CodePushError::Malformed(_))),
			"got {result:?}"
		);
	}

	#[test]
	fn binary_delta_lkd2_round_trip_and_streaming_apply() {
		let mut state = 0xdead_beef_cafe_babe_u64;
		let base: Vec<u8> = (0..128 * 1024)
			.map(|_| {
				state ^= state << 13;
				state ^= state >> 7;
				state ^= state << 17;
				state as u8
			})
			.collect();
		let mut target = base.clone();
		target.splice(40_000..40_000, vec![0x42; 1500]);
		target[90_000..90_128].fill(0x7f);

		let delta = create_delta(&base, &target);
		let json_wire = serde_json::to_vec(&delta).expect("json");
		let bin_wire = delta.encode_binary().expect("lkd2 encode");
		assert!(
			bin_wire.len() < json_wire.len(),
			"expected LKD2 ({}) < JSON ({})",
			bin_wire.len(),
			json_wire.len()
		);

		let decoded = Delta::decode_binary(&bin_wire).expect("lkd2 decode");
		assert_eq!(decoded, delta);

		let patched_mem =
			apply_binary_delta(&base, None, &bin_wire, MAX_DELTA_OUTPUT).expect("in-mem apply");
		assert_eq!(patched_mem, target);

		let mut base_cursor = Cursor::new(&base);
		let mut out = Vec::new();
		let summary = apply_binary_delta_streaming(
			&mut base_cursor,
			base.len() as u64,
			None,
			Cursor::new(&bin_wire),
			&mut out,
			MAX_DELTA_OUTPUT,
		)
		.expect("streaming apply");
		assert_eq!(out, target);
		assert_eq!(summary.target_bytes, target.len() as u64);
		assert!(summary.copied_bytes > 120_000);
	}

	#[test]
	fn binary_delta_rejects_oversized_target_and_trailing_bytes() {
		let base = vec![1u8; 2048];
		let mut target = base.clone();
		target[500] = 2;
		let mut bin = create_delta(&base, &target)
			.encode_binary()
			.expect("encode");
		// Output cap enforced before allocating.
		assert!(matches!(
			apply_binary_delta(&base, None, &bin, 1024),
			Err(CodePushError::Malformed(_))
		));
		// Trailing byte rejected.
		bin.push(0);
		assert!(matches!(
			Delta::decode_binary(&bin),
			Err(CodePushError::Malformed(_))
		));
	}
}
