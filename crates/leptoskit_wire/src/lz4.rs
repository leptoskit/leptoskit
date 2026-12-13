//! Pure-safe, dependency-free LZ4 block compressor and bounded decompressor.
//!
//! Produces standard LZ4 raw blocks (RFC / `lz4_Block_format`) so any language
//! can decode them in ~35 lines of code with zero native dependencies, and
//! compiles cleanly to `wasm32-unknown-unknown` with `unsafe_code = "deny"`.

use alloc::vec::Vec;

use crate::Error;
use crate::Result;

const HASH_BITS: usize = 12;
const HASH_SIZE: usize = 1 << HASH_BITS;
const MIN_MATCH: usize = 4;
const LAST_LITERALS: usize = 5;
const MF_LIMIT: usize = 12;
const MAX_DISTANCE: usize = 65_535;

#[inline]
fn hash4(input: &[u8], pos: usize) -> usize {
	let v = u32::from_le_bytes([input[pos], input[pos + 1], input[pos + 2], input[pos + 3]]);
	(v.wrapping_mul(2_654_435_761) >> (32 - HASH_BITS)) as usize
}

fn write_ext_len(out: &mut Vec<u8>, mut extra: usize) {
	while extra >= 255 {
		out.push(255);
		extra -= 255;
	}

	out.push(extra as u8);
}

/// Compresses `input` into a standard LZ4 raw block.
#[must_use]
pub fn compress_block(input: &[u8]) -> Vec<u8> {
	let len = input.len();
	let mut out = Vec::with_capacity(len / 2 + 16);

	if len == 0 {
		return out;
	}

	if len < MF_LIMIT {
		emit_last_literals(&mut out, input);

		return out;
	}

	let mut table = [u32::MAX; HASH_SIZE];
	let mut anchor = 0usize;
	let mut pos = 0usize;
	let match_limit = len - LAST_LITERALS;
	let search_limit = len - MF_LIMIT;

	while pos <= search_limit {
		let h = hash4(input, pos);
		let prev = table[h];
		table[h] = pos as u32;

		let Some(candidate) = check_candidate(input, pos, prev) else {
			pos += 1 + ((pos - anchor) >> 6);
			continue;
		};

		let offset = pos - candidate;
		let mut match_len = MIN_MATCH;

		while pos + match_len < match_limit
			&& input[candidate + match_len] == input[pos + match_len]
		{
			match_len += 1;
		}

		emit_sequence(&mut out, &input[anchor..pos], offset, match_len);
		pos += match_len;
		anchor = pos;
	}

	emit_last_literals(&mut out, &input[anchor..]);
	out
}

#[inline]
fn check_candidate(input: &[u8], pos: usize, prev: u32) -> Option<usize> {
	if prev == u32::MAX {
		return None;
	}

	let candidate = prev as usize;

	if pos <= candidate || pos - candidate > MAX_DISTANCE {
		return None;
	}

	if input[candidate..candidate + 4] == input[pos..pos + 4] {
		Some(candidate)
	} else {
		None
	}
}

fn emit_sequence(out: &mut Vec<u8>, literals: &[u8], offset: usize, match_len: usize) {
	let lit_len = literals.len();
	let m_extra = match_len - MIN_MATCH;
	let token = ((lit_len.min(15) as u8) << 4) | (m_extra.min(15) as u8);
	out.push(token);

	if lit_len >= 15 {
		write_ext_len(out, lit_len - 15);
	}

	out.extend_from_slice(literals);
	out.extend_from_slice(&(offset as u16).to_le_bytes());

	if m_extra >= 15 {
		write_ext_len(out, m_extra - 15);
	}
}

fn emit_last_literals(out: &mut Vec<u8>, literals: &[u8]) {
	let lit_len = literals.len();
	let token = (lit_len.min(15) as u8) << 4;
	out.push(token);

	if lit_len >= 15 {
		write_ext_len(out, lit_len - 15);
	}

	out.extend_from_slice(literals);
}

/// Decompresses a standard LZ4 raw block into a buffer bounded by `expected_len`.
pub fn decompress_block(input: &[u8], expected_len: usize) -> Result<Vec<u8>> {
	if expected_len == 0 {
		return if input.is_empty() {
			Ok(Vec::new())
		} else {
			Err(Error::DecompressFailed(
				"non-empty LZ4 block for empty output".into(),
			))
		};
	}

	let mut out = Vec::with_capacity(expected_len.min(65_536));
	let mut pos = 0usize;

	while pos < input.len() {
		let token = input[pos];
		pos += 1;

		let lit_len = read_lz4_len(input, &mut pos, usize::from(token >> 4))?;
		let lit_end = pos
			.checked_add(lit_len)
			.ok_or_else(|| Error::DecompressFailed("LZ4 literal length overflow".into()))?;

		if lit_end > input.len() || out.len().saturating_add(lit_len) > expected_len {
			return Err(Error::DecompressFailed("LZ4 literal out of bounds".into()));
		}

		out.extend_from_slice(&input[pos..lit_end]);
		pos = lit_end;

		if pos == input.len() {
			break;
		}

		if pos + 2 > input.len() {
			return Err(Error::DecompressFailed("truncated LZ4 match offset".into()));
		}

		let offset = usize::from(u16::from_le_bytes([input[pos], input[pos + 1]]));
		pos += 2;

		if offset == 0 || offset > out.len() {
			return Err(Error::DecompressFailed("invalid LZ4 match offset".into()));
		}

		let match_len = read_lz4_len(input, &mut pos, usize::from(token & 0x0F))? + MIN_MATCH;

		if out.len().saturating_add(match_len) > expected_len {
			return Err(Error::DecompressFailed(
				"LZ4 match exceeds uncompressed length".into(),
			));
		}

		copy_match(&mut out, offset, match_len);
	}

	if out.len() != expected_len {
		return Err(Error::DecompressFailed(
			"LZ4 decoded byte count does not match expected length".into(),
		));
	}

	Ok(out)
}

fn read_lz4_len(input: &[u8], pos: &mut usize, base: usize) -> Result<usize> {
	let mut total = base;

	if base == 15 {
		loop {
			let b = *input
				.get(*pos)
				.ok_or_else(|| Error::DecompressFailed("truncated LZ4 length".into()))?;
			*pos += 1;
			total = total
				.checked_add(usize::from(b))
				.ok_or_else(|| Error::DecompressFailed("LZ4 length overflow".into()))?;

			if b != 255 {
				break;
			}
		}
	}

	Ok(total)
}

fn copy_match(out: &mut Vec<u8>, offset: usize, match_len: usize) {
	if offset >= match_len {
		let start = out.len() - offset;
		out.extend_from_within(start..start + match_len);
	} else {
		// Overlapping copy (RLE pattern).
		for _ in 0..match_len {
			let byte = out[out.len() - offset];
			out.push(byte);
		}
	}
}

#[cfg(test)]
mod tests {
	use alloc::vec;

	use super::*;

	#[test]
	fn lz4_roundtrips_varied_inputs() {
		let cases: Vec<Vec<u8>> = vec![
			Vec::new(),
			b"a".to_vec(),
			b"hello world".to_vec(),
			b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_vec(),
			b"the quick brown fox jumps over the lazy dog. ".repeat(50),
			(0u8..=255).cycle().take(4096).collect(),
		];

		for case in cases {
			let compressed = compress_block(&case);
			let decoded = decompress_block(&compressed, case.len()).unwrap();
			assert_eq!(decoded, case);
		}
	}

	#[test]
	fn lz4_rejects_corrupt_offsets_and_overruns() {
		// Offset 0 is illegal in LZ4.
		assert!(decompress_block(&[0x10, b'a', 0x00, 0x00], 10).is_err());
		// Output overrun.
		let c = compress_block(&[b'x'; 200]);
		assert!(decompress_block(&c, 100).is_err());
	}
}
