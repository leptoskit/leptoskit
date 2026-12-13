//! Adaptive leaf column codecs: single-pass O(n) codec selection and bounded decoding.
//!
//! Every leaf column on the wire starts with:
//! `codec: u8`, `byte_len: uvarint`, `payload: [u8; byte_len]`.

use alloc::borrow::ToOwned;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::Error;
use crate::Limits;
use crate::Result;
use crate::varint::Cursor;
use crate::varint::bit_width_u64;
use crate::varint::bitpack_byte_len;
use crate::varint::pack_bits_iter;
use crate::varint::pack_bits_u64;
use crate::varint::unpack_bits_iter;
use crate::varint::unpack_bits_u64;
use crate::varint::uvarint_len;
use crate::varint::write_len_prefixed;
use crate::varint::write_svarint;
use crate::varint::write_svarint128;
use crate::varint::write_uvarint;
use crate::varint::write_uvarint128;
use crate::varint::zigzag_encode_i64;

const FX_K: u64 = 0x517c_c1b7_2722_0a95;

#[inline]
const fn fx_hash_u64(v: u64) -> u32 {
	let h = v.wrapping_mul(FX_K);
	((h >> 32) ^ h) as u32
}

#[inline]
fn fx_hash_bytes(mut bytes: &[u8]) -> u32 {
	let mut h = bytes.len() as u64;

	while bytes.len() >= 8 {
		let w = u64::from_ne_bytes([
			bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
		]);
		h = (h.rotate_left(5) ^ w).wrapping_mul(FX_K);
		bytes = &bytes[8..];
	}

	if bytes.len() >= 4 {
		let w = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
		h = (h.rotate_left(5) ^ u64::from(w)).wrapping_mul(FX_K);

		bytes = &bytes[4..];
	}

	for &b in bytes {
		h = (h.rotate_left(5) ^ u64::from(b)).wrapping_mul(FX_K);
	}

	((h >> 32) ^ h) as u32
}

enum Probe {
	Found(u32),
	Vacant(usize),
}

/// Compact `#![no_std]` open-addressed dictionary probe table storing `(hash32, dict_id)`.
///
/// Used strictly on bounded encode-side dictionary detection (max 4,096 entries; never
/// constructed on untrusted decode). Eliminates all `HashMap`/`hashbrown` monomorphizations.
struct DictIndex {
	slots: Vec<(u32, u32)>,
	mask: usize,
	len: usize,
}

impl DictIndex {
	#[inline]
	fn with_capacity(expected: usize) -> Self {
		let cap = expected.saturating_mul(2).next_power_of_two().max(16);
		Self {
			slots: vec![(0, u32::MAX); cap],
			mask: cap - 1,
			len: 0,
		}
	}

	#[inline]
	fn probe(&self, h32: u32, mut eq: impl FnMut(usize) -> bool) -> Probe {
		let mut pos = (h32 as usize) & self.mask;

		loop {
			let (sh, id) = self.slots[pos];

			if id == u32::MAX {
				return Probe::Vacant(pos);
			}

			if sh == h32 && eq(id as usize) {
				return Probe::Found(id);
			}

			pos = (pos + 1) & self.mask;
		}
	}

	#[inline]
	fn insert_at(&mut self, pos: usize, h32: u32, id: u32) {
		self.slots[pos] = (h32, id);
		self.len += 1;

		if self.len * 2 >= self.slots.len() {
			self.grow();
		}
	}

	#[cold]
	fn grow(&mut self) {
		let new_cap = self.slots.len() * 2;
		let new_mask = new_cap - 1;
		let mut new_slots = vec![(0, u32::MAX); new_cap];

		for &(sh, id) in &self.slots {
			if id != u32::MAX {
				let mut pos = (sh as usize) & new_mask;

				while new_slots[pos].1 != u32::MAX {
					pos = (pos + 1) & new_mask;
				}

				new_slots[pos] = (sh, id);
			}
		}

		self.slots = new_slots;
		self.mask = new_mask;
	}
}

/// Boolean column codec tags.
pub mod bool_codec {
	pub const ALL_FALSE: u8 = 0;
	pub const ALL_TRUE: u8 = 1;
	pub const BITMAP: u8 = 2;
	pub const RLE: u8 = 3;
}

/// Byte (`u8`/`i8`) column codec tags.
pub mod byte_codec {
	pub const RAW: u8 = 0;
	pub const CONST: u8 = 1;
	pub const RLE: u8 = 2;
}

/// Integer (`u16..u64`, `i16..i64`, `char`) column codec tags.
pub mod int_codec {
	pub const RAW_VARINT: u8 = 0;
	pub const CONST: u8 = 1;
	pub const RLE: u8 = 2;
	pub const BITPACK: u8 = 3;
	pub const DELTA: u8 = 4;
	pub const DELTA_BITPACK: u8 = 5;
	pub const DICT: u8 = 6;
}

/// Float (`f32`/`f64`) column codec tags.
pub mod float_codec {
	pub const RAW_LE: u8 = 0;
	pub const CONST: u8 = 1;
	pub const RLE: u8 = 2;
	pub const XOR_BYTE: u8 = 3;
	pub const DICT: u8 = 4;
	pub const SCALED_INT: u8 = 5;
}

/// String column codec tags.
pub mod str_codec {
	pub const RAW: u8 = 0;
	pub const CONST: u8 = 1;
	pub const DICT: u8 = 2;
	pub const PREFIX: u8 = 3;
}

/// Bytes / `FixedBytes` column codec tags.
pub mod bytes_codec {
	pub const RAW: u8 = 0;
	pub const CONST: u8 = 1;
	pub const DICT: u8 = 2;
}

const POW10_F64: [f64; 7] = [1.0, 10.0, 100.0, 1_000.0, 10_000.0, 100_000.0, 1_000_000.0];
const POW10_F32: [f32; 7] = [1.0, 10.0, 100.0, 1_000.0, 10_000.0, 100_000.0, 1_000_000.0];

fn write_framed(out: &mut Vec<u8>, codec: u8, payload: &[u8]) {
	out.push(codec);
	write_uvarint(out, payload.len() as u64);
	out.extend_from_slice(payload);
}

#[inline]
fn write_framed_with(out: &mut Vec<u8>, codec: u8, f: impl FnOnce(&mut Vec<u8>)) {
	out.push(codec);
	write_len_prefixed(out, f);
}

fn read_framed<'a>(cur: &mut Cursor<'a>, limits: &Limits) -> Result<(u8, Cursor<'a>)> {
	let codec = cur.read_u8()?;
	let byte_len = cur.read_usize()?;
	Limits::check(
		"max_uncompressed_bytes",
		byte_len,
		limits.max_uncompressed_bytes,
	)?;
	let slice = cur.read_slice(byte_len)?;
	Ok((codec, Cursor::new(slice)))
}

// ---------------------------------------------------------------------------
// Boolean columns
// ---------------------------------------------------------------------------

/// Encodes `values` (`len >= 1`) as the smallest boolean column codec.
pub fn encode_bool_col(out: &mut Vec<u8>, values: &[bool]) {
	let n = values.len();

	if n == 0 {
		write_framed(out, bool_codec::ALL_FALSE, &[]);

		return;
	}

	let mut true_count = 0usize;
	let mut runs = 1usize;
	let mut prev = values[0];

	for &b in values {
		true_count += usize::from(b);

		if b != prev {
			runs += 1;
			prev = b;
		}
	}

	if true_count == 0 {
		write_framed(out, bool_codec::ALL_FALSE, &[]);

		return;
	}

	if true_count == n {
		write_framed(out, bool_codec::ALL_TRUE, &[]);

		return;
	}

	let bitmap_bytes = n.div_ceil(8);
	// Estimate RLE size (~1-2 bytes per run + 1 byte first_bit).
	if runs * 2 + 1 < bitmap_bytes {
		let mut payload = Vec::with_capacity(runs * 2 + 1);
		payload.push(u8::from(values[0]));
		let mut run_val = values[0];
		let mut run_len = 0u64;

		for &b in values {
			if b == run_val {
				run_len += 1;
			} else {
				write_uvarint(&mut payload, run_len);
				run_val = b;
				run_len = 1;
			}
		}

		write_uvarint(&mut payload, run_len);

		if payload.len() < bitmap_bytes {
			write_framed(out, bool_codec::RLE, &payload);

			return;
		}
	}

	write_framed_with(out, bool_codec::BITMAP, |p| {
		let start = p.len();
		p.resize(start + bitmap_bytes, 0);
		let dst = &mut p[start..];
		for (i, &b) in values.iter().enumerate() {
			if b {
				dst[i >> 3] |= 1u8 << (i & 7);
			}
		}
	});
}

/// Decodes a boolean column of `count` elements.
pub fn decode_bool_col(cur: &mut Cursor<'_>, count: usize, limits: &Limits) -> Result<Vec<bool>> {
	Limits::check("max_elements", count, limits.max_elements)?;
	let (codec, mut p) = read_framed(cur, limits)?;

	match codec {
		bool_codec::ALL_FALSE => {
			p.finish()?;
			Ok(vec![false; count])
		}
		bool_codec::ALL_TRUE => {
			p.finish()?;
			Ok(vec![true; count])
		}
		bool_codec::BITMAP => {
			let expected = count.div_ceil(8);
			let bytes = p.read_slice(expected)?;
			p.finish()?;
			let mut out = Vec::with_capacity(count);
			for i in 0..count {
				out.push(((bytes[i >> 3] >> (i & 7)) & 1) != 0);
			}

			Ok(out)
		}
		bool_codec::RLE => {
			if count == 0 {
				p.finish()?;
				return Ok(Vec::new());
			}

			let mut cur_val = p.read_bool()?;
			let mut out = Vec::with_capacity(count.min(4096));
			while p.remaining() > 0 {
				let run = p.read_usize()?;

				if run == 0 || out.len().saturating_add(run) > count {
					return Err(Error::InvalidRleLength);
				}

				out.resize(out.len() + run, cur_val);
				cur_val = !cur_val;
			}
			if out.len() != count {
				return Err(Error::InvalidRleLength);
			}

			Ok(out)
		}
		other => Err(Error::InvalidCodec {
			kind: "bool",
			codec: other,
		}),
	}
}

// ---------------------------------------------------------------------------
// Byte (u8 / i8) columns
// ---------------------------------------------------------------------------

/// Encodes a `u8` slice using RAW, CONST, or RLE.
pub fn encode_u8_col(out: &mut Vec<u8>, values: &[u8]) {
	let n = values.len();

	if n == 0 {
		write_framed(out, byte_codec::RAW, &[]);

		return;
	}

	if n >= 128 {
		let mut probe_runs = 1usize;
		let mut prev = values[0];

		for &v in &values[1..64] {
			if v != prev {
				probe_runs += 1;
				prev = v;
			}
		}

		if probe_runs >= 32 {
			write_framed(out, byte_codec::RAW, values);

			return;
		}
	}

	let first = values[0];
	let mut runs = 1usize;
	let mut prev = first;

	for &v in &values[1..] {
		if v != prev {
			runs += 1;
			prev = v;
		}
	}

	if runs == 1 {
		write_framed(out, byte_codec::CONST, &[first]);

		return;
	}

	if runs * 3 + 2 < n {
		let start = out.len();
		let mut payload_len = 0usize;
		write_framed_with(out, byte_codec::RLE, |p| {
			let s = p.len();
			p.reserve(runs * 3 + 2);
			write_uvarint(p, runs as u64);
			let mut cur = values[0];
			let mut cnt = 1u64;
			for &v in &values[1..] {
				if v == cur {
					cnt += 1;
				} else {
					p.push(cur);
					write_uvarint(p, cnt);
					cur = v;
					cnt = 1;
				}
			}

			p.push(cur);
			write_uvarint(p, cnt);
			payload_len = p.len() - s;
		});

		if payload_len < n {
			return;
		}

		out.truncate(start);
	}

	write_framed(out, byte_codec::RAW, values);
}

/// Decodes a `u8` column of `count` elements.
pub fn decode_u8_col(cur: &mut Cursor<'_>, count: usize, limits: &Limits) -> Result<Vec<u8>> {
	Limits::check("max_elements", count, limits.max_elements)?;
	let (codec, mut p) = read_framed(cur, limits)?;

	match codec {
		byte_codec::RAW => {
			let slice = p.read_slice(count)?;
			p.finish()?;
			Ok(slice.to_vec())
		}
		byte_codec::CONST => {
			let val = p.read_u8()?;
			p.finish()?;
			Ok(vec![val; count])
		}
		byte_codec::RLE => {
			let num_runs = p.read_usize()?;
			Limits::check("max_elements", num_runs, limits.max_elements)?;
			let mut out = Vec::with_capacity(count.min(4096));
			for _ in 0..num_runs {
				let val = p.read_u8()?;
				let run = p.read_usize()?;

				if run == 0 || out.len().saturating_add(run) > count {
					return Err(Error::InvalidRleLength);
				}

				out.resize(out.len() + run, val);
			}

			p.finish()?;
			if out.len() != count {
				return Err(Error::InvalidRleLength);
			}

			Ok(out)
		}
		other => Err(Error::InvalidCodec {
			kind: "u8",
			codec: other,
		}),
	}
}

// ---------------------------------------------------------------------------
// Unsigned integer (u16 / u32 / u64 / char) columns
// ---------------------------------------------------------------------------

struct U64Stats {
	min_val: u64,
	runs: usize,
	raw_bytes: usize,
	min_delta: i64,
}

fn scan_u64_varint_sizes(values: &[u64], runs: usize) -> (usize, usize, usize) {
	let first = values[0];
	let mut raw_bytes = uvarint_len(first);
	let mut rle_bytes = 0usize;
	let mut run_len = 1u64;
	let mut delta_bytes = raw_bytes;
	let mut prev = first;

	for &v in &values[1..] {
		raw_bytes += uvarint_len(v);

		if v == prev {
			run_len += 1;
		} else {
			rle_bytes += uvarint_len(prev) + uvarint_len(run_len);
			run_len = 1;
		}

		let diff = v.wrapping_sub(prev) as i64;
		delta_bytes += uvarint_len(zigzag_encode_i64(diff));
		prev = v;
	}

	rle_bytes += uvarint_len(prev) + uvarint_len(run_len) + uvarint_len(runs as u64);
	(raw_bytes, rle_bytes, delta_bytes)
}

/// Encodes unsigned integers (`u16`/`u32`/`u64`/`char`) using two-phase O(n) codec selection.
pub fn encode_u64_col(out: &mut Vec<u8>, values: &[u64]) {
	let n = values.len();

	if n == 0 {
		write_framed(out, int_codec::RAW_VARINT, &[]);

		return;
	}

	// Phase 1: branchless range/delta/runs scan (no varint length calls).
	let first = values[0];
	let mut min_val = first;
	let mut max_val = first;
	let mut runs = 1usize;
	let mut min_delta = i64::MAX;
	let mut max_delta = i64::MIN;
	let mut prev = first;

	for &v in &values[1..] {
		min_val = min_val.min(v);
		max_val = max_val.max(v);
		runs += usize::from(v != prev);
		let diff = v.wrapping_sub(prev) as i64;
		min_delta = min_delta.min(diff);
		max_delta = max_delta.max(diff);
		prev = v;
	}

	if runs == 1 {
		write_framed_with(out, int_codec::CONST, |p| write_uvarint(p, first));

		return;
	}

	let bp_width = bit_width_u64(max_val - min_val);
	let bp_bytes = uvarint_len(min_val) + 1 + bitpack_byte_len(n, bp_width);

	let delta_overflow = max_delta.checked_sub(min_delta).is_none();
	let (dbp_width, dbp_bytes) = if delta_overflow {
		(64, usize::MAX)
	} else {
		let range = max_delta.wrapping_sub(min_delta) as u64;
		let w = bit_width_u64(range);
		let sz = uvarint_len(first)
			+ uvarint_len(zigzag_encode_i64(min_delta))
			+ 1 + bitpack_byte_len(n - 1, w);
		(w, sz)
	};

	// Exact pruning: RAW_VARINT >= n, DELTA >= n, and RLE >= runs * 2 + 1 always.
	let (packed_codec, packed_best) = if dbp_bytes < bp_bytes {
		(int_codec::DELTA_BITPACK, dbp_bytes)
	} else {
		(int_codec::BITPACK, bp_bytes)
	};

	if packed_best < n && packed_best < runs.saturating_mul(2).saturating_add(1) {
		let st = U64Stats {
			min_val,
			runs,
			raw_bytes: 0,
			min_delta,
		};
		emit_u64_codec(out, values, packed_codec, &st, bp_width, dbp_width);

		return;
	}

	// Phase 2: compute exact varint sizes when RAW, RLE, DELTA, or DICT can win.
	let (raw_bytes, rle_bytes, delta_bytes) = scan_u64_varint_sizes(values, runs);
	let mut best_codec = int_codec::RAW_VARINT;
	let mut best_size = raw_bytes;

	if rle_bytes < best_size {
		best_size = rle_bytes;
		best_codec = int_codec::RLE;
	}

	if bp_bytes < best_size {
		best_size = bp_bytes;

		best_codec = int_codec::BITPACK;
	}

	if delta_bytes < best_size {
		best_size = delta_bytes;
		best_codec = int_codec::DELTA;
	}

	if dbp_bytes < best_size {
		best_size = dbp_bytes;
		best_codec = int_codec::DELTA_BITPACK;
	}

	// Opportunistic DICT if best encoding is still > 1 byte/elem and n >= 8.
	if n >= 8 && best_size > n + 8 && try_encode_u64_dict(out, values, best_size) {
		return;
	}

	let st = U64Stats {
		min_val,
		runs,
		raw_bytes,
		min_delta,
	};
	emit_u64_codec(out, values, best_codec, &st, bp_width, dbp_width);
}

fn try_encode_u64_dict(out: &mut Vec<u8>, values: &[u64], best_size: usize) -> bool {
	let n = values.len();
	let max_distinct = (n / 2).min(4096);
	let mut index = DictIndex::with_capacity(max_distinct.min(64));
	let mut dict: Vec<u64> = Vec::new();
	let mut indices: Vec<u64> = Vec::with_capacity(n);
	let mut dict_bytes = 0usize;

	for &v in values {
		let h = fx_hash_u64(v);

		let idx = match index.probe(h, |i| dict[i] == v) {
			Probe::Found(existing) => u64::from(existing),
			Probe::Vacant(slot) => {
				if dict.len() >= max_distinct {
					return false;
				}

				let id = dict.len() as u32;
				index.insert_at(slot, h, id);
				dict.push(v);
				dict_bytes += uvarint_len(v);
				u64::from(id)
			}
		};

		indices.push(idx);
	}

	let idx_width = bit_width_u64((dict.len().saturating_sub(1)) as u64);
	let total = uvarint_len(dict.len() as u64) + dict_bytes + 1 + bitpack_byte_len(n, idx_width);

	if total >= best_size {
		return false;
	}

	write_framed_with(out, int_codec::DICT, |p| {
		p.reserve(total);
		write_uvarint(p, dict.len() as u64);
		for v in dict {
			write_uvarint(p, v);
		}

		p.push(idx_width);
		pack_bits_u64(p, &indices, idx_width);
	});
	true
}

fn emit_u64_codec(
	out: &mut Vec<u8>,
	values: &[u64],
	codec: u8,
	st: &U64Stats,
	bp_width: u8,
	dbp_width: u8,
) {
	write_framed_with(out, codec, |p| match codec {
		int_codec::RLE => {
			write_uvarint(p, st.runs as u64);
			let mut cur = values[0];
			let mut cnt = 1u64;
			for &v in &values[1..] {
				if v == cur {
					cnt += 1;
				} else {
					write_uvarint(p, cur);
					write_uvarint(p, cnt);
					cur = v;
					cnt = 1;
				}
			}

			write_uvarint(p, cur);
			write_uvarint(p, cnt);
		}
		int_codec::BITPACK => {
			write_uvarint(p, st.min_val);
			p.push(bp_width);
			let min_v = st.min_val;
			pack_bits_iter(p, values.len(), bp_width, values.iter().map(|&v| v - min_v));
		}
		int_codec::DELTA => {
			write_uvarint(p, values[0]);
			let mut prev = values[0];
			for &v in &values[1..] {
				write_svarint(p, v.wrapping_sub(prev) as i64);
				prev = v;
			}
		}
		int_codec::DELTA_BITPACK => {
			write_uvarint(p, values[0]);
			write_svarint(p, st.min_delta);
			p.push(dbp_width);
			let min_d = st.min_delta;
			let mut prev = values[0];
			pack_bits_iter(
				p,
				values.len() - 1,
				dbp_width,
				values[1..].iter().map(|&v| {
					let diff = v.wrapping_sub(prev) as i64;
					prev = v;
					diff.wrapping_sub(min_d) as u64
				}),
			);
		}
		_ => {
			p.reserve(st.raw_bytes);
			for &v in values {
				write_uvarint(p, v);
			}
		}
	});
}

/// Decodes an unsigned integer column of `count` elements.
pub fn decode_u64_col(cur: &mut Cursor<'_>, count: usize, limits: &Limits) -> Result<Vec<u64>> {
	Limits::check("max_elements", count, limits.max_elements)?;
	let (codec, mut p) = read_framed(cur, limits)?;

	if count == 0 {
		p.finish()?;

		return Ok(Vec::new());
	}

	match codec {
		int_codec::RAW_VARINT => {
			if p.remaining() < count {
				return Err(Error::Truncated);
			}

			let mut out = Vec::with_capacity(count);
			for _ in 0..count {
				out.push(p.read_uvarint()?);
			}

			p.finish()?;
			Ok(out)
		}
		int_codec::CONST => {
			let v = p.read_uvarint()?;
			p.finish()?;
			Ok(vec![v; count])
		}
		int_codec::RLE => {
			let num_runs = p.read_usize()?;
			Limits::check("max_elements", num_runs, limits.max_elements)?;
			let mut out = Vec::with_capacity(count.min(4096));
			for _ in 0..num_runs {
				let v = p.read_uvarint()?;
				let run = p.read_usize()?;

				if run == 0 || out.len().saturating_add(run) > count {
					return Err(Error::InvalidRleLength);
				}

				out.resize(out.len() + run, v);
			}

			p.finish()?;
			if out.len() != count {
				return Err(Error::InvalidRleLength);
			}

			Ok(out)
		}
		int_codec::BITPACK => {
			let base = p.read_uvarint()?;
			let width = p.read_u8()?;
			let mut out = Vec::with_capacity(count);
			unpack_bits_iter(p.rest(), count, width, |d| out.push(base.wrapping_add(d)))?;
			Ok(out)
		}
		int_codec::DELTA => {
			if p.remaining() < count {
				return Err(Error::Truncated);
			}

			let mut acc = p.read_uvarint()?;
			let mut out = Vec::with_capacity(count);
			out.push(acc);
			for _ in 1..count {
				let d = p.read_svarint()?;
				acc = acc.wrapping_add(d as u64);
				out.push(acc);
			}

			p.finish()?;
			Ok(out)
		}
		int_codec::DELTA_BITPACK => {
			let mut acc = p.read_uvarint()?;
			let min_delta = p.read_svarint()?;
			let width = p.read_u8()?;
			let mut out = Vec::with_capacity(count);
			out.push(acc);
			unpack_bits_iter(p.rest(), count - 1, width, |d| {
				let delta = min_delta.wrapping_add(d as i64);
				acc = acc.wrapping_add(delta as u64);
				out.push(acc);
			})?;
			Ok(out)
		}
		int_codec::DICT => {
			let dict_len = p.read_usize()?;
			Limits::check("max_dict_entries", dict_len, limits.max_dict_entries)?;
			let mut dict = Vec::with_capacity(dict_len.min(256));
			for _ in 0..dict_len {
				dict.push(p.read_uvarint()?);
			}

			let width = p.read_u8()?;
			let mut out = Vec::with_capacity(count);
			let mut bad_idx: Option<u64> = None;
			unpack_bits_iter(p.rest(), count, width, |idx| {
				if let Some(&v) = dict.get(idx as usize) {
					out.push(v);
				} else if bad_idx.is_none() {
					bad_idx = Some(idx);
				}
			})?;
			if let Some(index) = bad_idx {
				return Err(Error::IndexOutOfBounds {
					what: "dict",
					index,
					len: dict.len(),
				});
			}

			Ok(out)
		}
		other => Err(Error::InvalidCodec {
			kind: "uint",
			codec: other,
		}),
	}
}

// ---------------------------------------------------------------------------
// Signed integer (i16 / i32 / i64) columns
// ---------------------------------------------------------------------------

struct I64Stats {
	min_val: i64,
	runs: usize,
	raw_bytes: usize,
	min_delta: i64,
}

fn scan_i64_varint_sizes(values: &[i64], runs: usize) -> (usize, usize, usize) {
	let first = values[0];
	let mut raw_bytes = uvarint_len(zigzag_encode_i64(first));
	let mut rle_bytes = 0usize;
	let mut run_len = 1u64;
	let mut delta_bytes = raw_bytes;
	let mut prev = first;

	for &v in &values[1..] {
		raw_bytes += uvarint_len(zigzag_encode_i64(v));

		if v == prev {
			run_len += 1;
		} else {
			rle_bytes += uvarint_len(zigzag_encode_i64(prev)) + uvarint_len(run_len);
			run_len = 1;
		}

		let diff = v.wrapping_sub(prev);
		delta_bytes += uvarint_len(zigzag_encode_i64(diff));
		prev = v;
	}

	rle_bytes +=
		uvarint_len(zigzag_encode_i64(prev)) + uvarint_len(run_len) + uvarint_len(runs as u64);
	(raw_bytes, rle_bytes, delta_bytes)
}

/// Encodes signed integers (`i16`/`i32`/`i64`) using two-phase O(n) codec selection.
pub fn encode_i64_col(out: &mut Vec<u8>, values: &[i64]) {
	let n = values.len();

	if n == 0 {
		write_framed(out, int_codec::RAW_VARINT, &[]);

		return;
	}

	// Phase 1: branchless range/delta/runs scan (no varint length calls).
	let first = values[0];
	let mut min_val = first;
	let mut max_val = first;
	let mut runs = 1usize;
	let mut min_delta = i64::MAX;
	let mut max_delta = i64::MIN;
	let mut prev = first;

	for &v in &values[1..] {
		min_val = min_val.min(v);
		max_val = max_val.max(v);
		runs += usize::from(v != prev);
		let diff = v.wrapping_sub(prev);
		min_delta = min_delta.min(diff);
		max_delta = max_delta.max(diff);
		prev = v;
	}

	if runs == 1 {
		write_framed_with(out, int_codec::CONST, |p| write_svarint(p, first));

		return;
	}

	let range_overflow = max_val.checked_sub(min_val).is_none();
	let (bp_width, bp_bytes) = if range_overflow {
		(64, usize::MAX)
	} else {
		let range = max_val.wrapping_sub(min_val) as u64;
		let w = bit_width_u64(range);
		let sz = uvarint_len(zigzag_encode_i64(min_val)) + 1 + bitpack_byte_len(n, w);
		(w, sz)
	};

	let delta_overflow = max_delta.checked_sub(min_delta).is_none();
	let (dbp_width, dbp_bytes) = if delta_overflow {
		(64, usize::MAX)
	} else {
		let range = max_delta.wrapping_sub(min_delta) as u64;
		let w = bit_width_u64(range);
		let sz = uvarint_len(zigzag_encode_i64(first))
			+ uvarint_len(zigzag_encode_i64(min_delta))
			+ 1 + bitpack_byte_len(n - 1, w);
		(w, sz)
	};

	// Exact pruning: RAW_VARINT >= n, DELTA >= n, and RLE >= runs * 2 + 1 always.
	let (packed_codec, packed_best) = if dbp_bytes < bp_bytes {
		(int_codec::DELTA_BITPACK, dbp_bytes)
	} else {
		(int_codec::BITPACK, bp_bytes)
	};

	if packed_best < n && packed_best < runs.saturating_mul(2).saturating_add(1) {
		let st = I64Stats {
			min_val,
			runs,
			raw_bytes: 0,
			min_delta,
		};
		emit_i64_codec(out, values, packed_codec, &st, bp_width, dbp_width);

		return;
	}

	// Phase 2: compute exact varint sizes when RAW, RLE, DELTA, or DICT can win.
	let (raw_bytes, rle_bytes, delta_bytes) = scan_i64_varint_sizes(values, runs);
	let mut best_codec = int_codec::RAW_VARINT;
	let mut best_size = raw_bytes;

	if rle_bytes < best_size {
		best_size = rle_bytes;
		best_codec = int_codec::RLE;
	}

	if bp_bytes < best_size {
		best_size = bp_bytes;

		best_codec = int_codec::BITPACK;
	}

	if delta_bytes < best_size {
		best_size = delta_bytes;
		best_codec = int_codec::DELTA;
	}

	if dbp_bytes < best_size {
		best_size = dbp_bytes;
		best_codec = int_codec::DELTA_BITPACK;
	}

	if n >= 8 && best_size > n + 8 && try_encode_i64_dict(out, values, best_size) {
		return;
	}

	let st = I64Stats {
		min_val,
		runs,
		raw_bytes,
		min_delta,
	};
	emit_i64_codec(out, values, best_codec, &st, bp_width, dbp_width);
}

fn try_encode_i64_dict(out: &mut Vec<u8>, values: &[i64], best_size: usize) -> bool {
	let n = values.len();
	let max_distinct = (n / 2).min(4096);
	let mut index = DictIndex::with_capacity(max_distinct.min(64));
	let mut dict: Vec<i64> = Vec::new();
	let mut indices: Vec<u64> = Vec::with_capacity(n);
	let mut dict_bytes = 0usize;

	for &v in values {
		let h = fx_hash_u64(v.cast_unsigned());

		let idx = match index.probe(h, |i| dict[i] == v) {
			Probe::Found(existing) => u64::from(existing),
			Probe::Vacant(slot) => {
				if dict.len() >= max_distinct {
					return false;
				}

				let id = dict.len() as u32;
				index.insert_at(slot, h, id);
				dict.push(v);
				dict_bytes += uvarint_len(zigzag_encode_i64(v));
				u64::from(id)
			}
		};

		indices.push(idx);
	}

	let idx_width = bit_width_u64((dict.len().saturating_sub(1)) as u64);
	let total = uvarint_len(dict.len() as u64) + dict_bytes + 1 + bitpack_byte_len(n, idx_width);

	if total >= best_size {
		return false;
	}

	write_framed_with(out, int_codec::DICT, |p| {
		p.reserve(total);
		write_uvarint(p, dict.len() as u64);
		for v in dict {
			write_svarint(p, v);
		}

		p.push(idx_width);
		pack_bits_u64(p, &indices, idx_width);
	});
	true
}

fn emit_i64_codec(
	out: &mut Vec<u8>,
	values: &[i64],
	codec: u8,
	st: &I64Stats,
	bp_width: u8,
	dbp_width: u8,
) {
	write_framed_with(out, codec, |p| match codec {
		int_codec::RLE => {
			write_uvarint(p, st.runs as u64);
			let mut cur = values[0];
			let mut cnt = 1u64;
			for &v in &values[1..] {
				if v == cur {
					cnt += 1;
				} else {
					write_svarint(p, cur);
					write_uvarint(p, cnt);
					cur = v;
					cnt = 1;
				}
			}

			write_svarint(p, cur);
			write_uvarint(p, cnt);
		}
		int_codec::BITPACK => {
			write_svarint(p, st.min_val);
			p.push(bp_width);
			let min_v = st.min_val;
			pack_bits_iter(
				p,
				values.len(),
				bp_width,
				values.iter().map(|&v| v.wrapping_sub(min_v) as u64),
			);
		}
		int_codec::DELTA => {
			write_svarint(p, values[0]);
			let mut prev = values[0];
			for &v in &values[1..] {
				write_svarint(p, v.wrapping_sub(prev));
				prev = v;
			}
		}
		int_codec::DELTA_BITPACK => {
			write_svarint(p, values[0]);
			write_svarint(p, st.min_delta);
			p.push(dbp_width);
			let min_d = st.min_delta;
			let mut prev = values[0];
			pack_bits_iter(
				p,
				values.len() - 1,
				dbp_width,
				values[1..].iter().map(|&v| {
					let diff = v.wrapping_sub(prev);
					prev = v;
					diff.wrapping_sub(min_d) as u64
				}),
			);
		}
		_ => {
			p.reserve(st.raw_bytes);
			for &v in values {
				write_svarint(p, v);
			}
		}
	});
}

/// Decodes a signed integer column of `count` elements.
pub fn decode_i64_col(cur: &mut Cursor<'_>, count: usize, limits: &Limits) -> Result<Vec<i64>> {
	decode_i64_col_map(cur, count, limits, |v| v)
}

/// Decodes a signed integer column of `count` elements, transforming each element
/// inline without allocating an intermediate `Vec<i64>`.
fn decode_i64_col_map<T: Clone>(
	cur: &mut Cursor<'_>,
	count: usize,
	limits: &Limits,
	mut f: impl FnMut(i64) -> T,
) -> Result<Vec<T>> {
	Limits::check("max_elements", count, limits.max_elements)?;
	let (codec, mut p) = read_framed(cur, limits)?;

	if count == 0 {
		p.finish()?;

		return Ok(Vec::new());
	}

	match codec {
		int_codec::RAW_VARINT => {
			if p.remaining() < count {
				return Err(Error::Truncated);
			}

			let mut out = Vec::with_capacity(count);
			for _ in 0..count {
				out.push(f(p.read_svarint()?));
			}

			p.finish()?;
			Ok(out)
		}
		int_codec::CONST => {
			let v = p.read_svarint()?;
			p.finish()?;
			Ok(vec![f(v); count])
		}
		int_codec::RLE => {
			let num_runs = p.read_usize()?;
			Limits::check("max_elements", num_runs, limits.max_elements)?;
			let mut out = Vec::with_capacity(count.min(4096));
			for _ in 0..num_runs {
				let v = p.read_svarint()?;
				let run = p.read_usize()?;

				if run == 0 || out.len().saturating_add(run) > count {
					return Err(Error::InvalidRleLength);
				}

				out.resize(out.len() + run, f(v));
			}

			p.finish()?;
			if out.len() != count {
				return Err(Error::InvalidRleLength);
			}

			Ok(out)
		}
		int_codec::BITPACK => {
			let base = p.read_svarint()?;
			let width = p.read_u8()?;
			let mut out = Vec::with_capacity(count);
			unpack_bits_iter(p.rest(), count, width, |d| {
				out.push(f(base.wrapping_add(d as i64)));
			})?;
			Ok(out)
		}
		int_codec::DELTA => {
			if p.remaining() < count {
				return Err(Error::Truncated);
			}

			let mut acc = p.read_svarint()?;
			let mut out = Vec::with_capacity(count);
			out.push(f(acc));
			for _ in 1..count {
				let d = p.read_svarint()?;
				acc = acc.wrapping_add(d);
				out.push(f(acc));
			}

			p.finish()?;
			Ok(out)
		}
		int_codec::DELTA_BITPACK => {
			let mut acc = p.read_svarint()?;
			let min_delta = p.read_svarint()?;
			let width = p.read_u8()?;
			let mut out = Vec::with_capacity(count);
			out.push(f(acc));
			unpack_bits_iter(p.rest(), count - 1, width, |d| {
				let delta = min_delta.wrapping_add(d as i64);
				acc = acc.wrapping_add(delta);
				out.push(f(acc));
			})?;
			Ok(out)
		}
		int_codec::DICT => {
			let dict_len = p.read_usize()?;
			Limits::check("max_dict_entries", dict_len, limits.max_dict_entries)?;
			let mut dict = Vec::with_capacity(dict_len.min(256));
			for _ in 0..dict_len {
				dict.push(f(p.read_svarint()?));
			}

			let width = p.read_u8()?;
			let mut out = Vec::with_capacity(count);
			let mut bad_idx: Option<u64> = None;
			unpack_bits_iter(p.rest(), count, width, |idx| {
				if let Some(v) = dict.get(idx as usize) {
					out.push(v.clone());
				} else if bad_idx.is_none() {
					bad_idx = Some(idx);
				}
			})?;
			if let Some(index) = bad_idx {
				return Err(Error::IndexOutOfBounds {
					what: "dict",
					index,
					len: dict.len(),
				});
			}

			Ok(out)
		}
		other => Err(Error::InvalidCodec {
			kind: "int",
			codec: other,
		}),
	}
}

// ---------------------------------------------------------------------------
// 128-bit integer columns
// ---------------------------------------------------------------------------

/// Encodes `u128` values using RAW or CONST.
pub fn encode_u128_col(out: &mut Vec<u8>, values: &[u128]) {
	if values.is_empty() {
		write_framed(out, int_codec::RAW_VARINT, &[]);

		return;
	}

	if values.iter().all(|&v| v == values[0]) {
		write_framed_with(out, int_codec::CONST, |p| write_uvarint128(p, values[0]));

		return;
	}

	write_framed_with(out, int_codec::RAW_VARINT, |p| {
		p.reserve(values.len() * 8);
		for &v in values {
			write_uvarint128(p, v);
		}
	});
}

/// Decodes a `u128` column of `count` elements.
pub fn decode_u128_col(cur: &mut Cursor<'_>, count: usize, limits: &Limits) -> Result<Vec<u128>> {
	Limits::check("max_elements", count, limits.max_elements)?;
	let (codec, mut p) = read_framed(cur, limits)?;

	match codec {
		int_codec::RAW_VARINT => {
			if p.remaining() < count {
				return Err(Error::Truncated);
			}

			let mut out = Vec::with_capacity(count);
			for _ in 0..count {
				out.push(p.read_uvarint128()?);
			}

			p.finish()?;
			Ok(out)
		}
		int_codec::CONST => {
			let v = p.read_uvarint128()?;
			p.finish()?;
			Ok(vec![v; count])
		}
		other => Err(Error::InvalidCodec {
			kind: "u128",
			codec: other,
		}),
	}
}

/// Encodes `i128` values using RAW or CONST.
pub fn encode_i128_col(out: &mut Vec<u8>, values: &[i128]) {
	if values.is_empty() {
		write_framed(out, int_codec::RAW_VARINT, &[]);

		return;
	}

	if values.iter().all(|&v| v == values[0]) {
		write_framed_with(out, int_codec::CONST, |p| write_svarint128(p, values[0]));

		return;
	}

	write_framed_with(out, int_codec::RAW_VARINT, |p| {
		p.reserve(values.len() * 8);
		for &v in values {
			write_svarint128(p, v);
		}
	});
}

/// Decodes an `i128` column of `count` elements.
pub fn decode_i128_col(cur: &mut Cursor<'_>, count: usize, limits: &Limits) -> Result<Vec<i128>> {
	Limits::check("max_elements", count, limits.max_elements)?;
	let (codec, mut p) = read_framed(cur, limits)?;

	match codec {
		int_codec::RAW_VARINT => {
			if p.remaining() < count {
				return Err(Error::Truncated);
			}

			let mut out = Vec::with_capacity(count);
			for _ in 0..count {
				out.push(p.read_svarint128()?);
			}

			p.finish()?;
			Ok(out)
		}
		int_codec::CONST => {
			let v = p.read_svarint128()?;
			p.finish()?;
			Ok(vec![v; count])
		}
		other => Err(Error::InvalidCodec {
			kind: "i128",
			codec: other,
		}),
	}
}

// ---------------------------------------------------------------------------
// Float (f32 / f64) columns: RAW_LE, CONST, RLE, XOR_BYTE, DICT, SCALED_INT
// ---------------------------------------------------------------------------

#[inline]
const fn nonzero_bytes_u32(x: u32) -> usize {
	((x & 0x0000_00FF) != 0) as usize
		+ ((x & 0x0000_FF00) != 0) as usize
		+ ((x & 0x00FF_0000) != 0) as usize
		+ ((x & 0xFF00_0000) != 0) as usize
}

#[inline]
const fn nonzero_bytes_u64(x: u64) -> usize {
	nonzero_bytes_u32(x as u32) + nonzero_bytes_u32((x >> 32) as u32)
}

/// Encodes an `f32` column adaptively while preserving bit-exact IEEE-754 identity.
pub fn encode_f32_col(out: &mut Vec<u8>, values: &[f32]) {
	let n = values.len();

	if n == 0 {
		write_framed(out, float_codec::RAW_LE, &[]);

		return;
	}

	let first_bits = values[0].to_bits();

	// Fast path: probe bit-exact decimal scaling first (skips full XOR scan on sensor/UI floats).
	if n >= 4
		&& let Some(res) = try_scale_f32_checked(values, first_bits)
	{
		match res {
			ScaledResult::AllSame => {
				write_framed(out, float_codec::CONST, &first_bits.to_le_bytes());
				return;
			}
			ScaledResult::Scaled(scale, scaled) => {
				let start = out.len();
				write_framed_with(out, float_codec::SCALED_INT, |p| {
					p.push(scale);
					encode_i64_col(p, &scaled);
				});
				if out.len() - start < n * 4 + 4 {
					return;
				}

				out.truncate(start);
			}
		}
	}

	let mut runs = 1usize;
	let mut prev = first_bits;
	let mut xor_est = 4usize;

	for &v in &values[1..] {
		let b = v.to_bits();

		if b != prev {
			runs += 1;
		}

		xor_est += 1 + nonzero_bytes_u32(b ^ prev);

		prev = b;
	}

	if runs == 1 {
		write_framed(out, float_codec::CONST, &first_bits.to_le_bytes());

		return;
	}

	let raw_size = n * 4;
	let mut best_codec = float_codec::RAW_LE;
	let mut best_size = raw_size;
	let rle_est = uvarint_len(runs as u64) + runs * 5;

	if rle_est < best_size {
		best_size = rle_est;
		best_codec = float_codec::RLE;
	}

	if xor_est < best_size {
		best_size = xor_est;
		best_codec = float_codec::XOR_BYTE;
	}

	if n >= 8 && try_encode_f32_dict(out, values, best_size) {
		return;
	}

	write_framed_with(out, best_codec, |p| match best_codec {
		float_codec::RLE => {
			write_uvarint(p, runs as u64);
			let mut cur = values[0].to_bits();
			let mut cnt = 1u64;
			for &v in &values[1..] {
				let b = v.to_bits();
				if b == cur {
					cnt += 1;
				} else {
					p.extend_from_slice(&cur.to_le_bytes());
					write_uvarint(p, cnt);
					cur = b;
					cnt = 1;
				}
			}

			p.extend_from_slice(&cur.to_le_bytes());
			write_uvarint(p, cnt);
		}
		float_codec::XOR_BYTE => {
			let mut prev_b = values[0].to_bits();
			p.extend_from_slice(&prev_b.to_le_bytes());
			for &v in &values[1..] {
				let b = v.to_bits();
				let xbytes = (b ^ prev_b).to_le_bytes();
				let mut mask = 0u8;
				for (idx, &xb) in xbytes.iter().enumerate() {
					if xb != 0 {
						mask |= 1u8 << idx;
					}
				}

				p.push(mask);
				for &xb in &xbytes {
					if xb != 0 {
						p.push(xb);
					}
				}

				prev_b = b;
			}
		}
		_ => {
			p.reserve(raw_size);
			for &v in values {
				p.extend_from_slice(&v.to_le_bytes());
			}
		}
	});
}

enum ScaledResult {
	AllSame,
	Scaled(u8, Vec<i64>),
}

#[inline]
const fn f32_abs(x: f32) -> f32 {
	f32::from_bits(x.to_bits() & 0x7FFF_FFFF)
}

#[inline]
const fn f32_half_with_sign(x: f32) -> f32 {
	f32::from_bits(0.5_f32.to_bits() | (x.to_bits() & 0x8000_0000))
}

#[inline]
fn scale_f32_zero(v: f32) -> Option<i64> {
	if !v.is_finite() || f32_abs(v) > 16_777_215.0 {
		return None;
	}

	let iv = v as i64;

	if (iv as f32).to_bits() == v.to_bits() {
		Some(iv)
	} else {
		None
	}
}

#[inline]
fn scale_f32_one(v: f32, factor: f32) -> Option<i64> {
	let x = v * factor;

	if !x.is_finite() || f32_abs(x) > 16_777_215.0 {
		return None;
	}

	let iv = (x + f32_half_with_sign(x)) as i64;

	if ((iv as f32) / factor).to_bits() == v.to_bits() {
		Some(iv)
	} else {
		None
	}
}

fn try_scale_f32_checked(values: &[f32], first_bits: u32) -> Option<ScaledResult> {
	let probe = &values[..values.len().min(16)];
	let scale = if probe.iter().all(|&v| scale_f32_zero(v).is_some()) {
		0u8
	} else {
		(1u8..=4).find(|&s| {
			let factor = POW10_F32[usize::from(s)];
			probe.iter().all(|&v| scale_f32_one(v, factor).is_some())
		})?
	};

	let mut out = Vec::with_capacity(values.len());
	let mut diff_bits = 0u32;

	if scale == 0 {
		for &v in values {
			diff_bits |= v.to_bits() ^ first_bits;
			out.push(scale_f32_zero(v)?);
		}
	} else {
		let factor = POW10_F32[usize::from(scale)];

		for &v in values {
			diff_bits |= v.to_bits() ^ first_bits;
			out.push(scale_f32_one(v, factor)?);
		}
	}

	if diff_bits == 0 {
		Some(ScaledResult::AllSame)
	} else {
		Some(ScaledResult::Scaled(scale, out))
	}
}

fn try_encode_f32_dict(out: &mut Vec<u8>, values: &[f32], best_size: usize) -> bool {
	let n = values.len();
	let max_distinct = (n / 3).min(2048);

	if max_distinct == 0 {
		return false;
	}

	let mut index = DictIndex::with_capacity(max_distinct.min(64));
	let mut dict: Vec<u32> = Vec::new();
	let mut indices: Vec<u64> = Vec::with_capacity(n);

	for &v in values {
		let b = v.to_bits();
		let h = fx_hash_u64(u64::from(b));

		let idx = match index.probe(h, |i| dict[i] == b) {
			Probe::Found(existing) => u64::from(existing),
			Probe::Vacant(slot) => {
				if dict.len() >= max_distinct {
					return false;
				}

				let id = dict.len() as u32;
				index.insert_at(slot, h, id);
				dict.push(b);
				u64::from(id)
			}
		};

		indices.push(idx);
	}

	let w = bit_width_u64((dict.len().saturating_sub(1)) as u64);
	let total = uvarint_len(dict.len() as u64) + dict.len() * 4 + 1 + bitpack_byte_len(n, w);

	if total >= best_size {
		return false;
	}

	write_framed_with(out, float_codec::DICT, |p| {
		p.reserve(total);
		write_uvarint(p, dict.len() as u64);
		for b in dict {
			p.extend_from_slice(&b.to_le_bytes());
		}

		p.push(w);
		pack_bits_u64(p, &indices, w);
	});
	true
}

/// Decodes an `f32` column of `count` elements.
pub fn decode_f32_col(cur: &mut Cursor<'_>, count: usize, limits: &Limits) -> Result<Vec<f32>> {
	Limits::check("max_elements", count, limits.max_elements)?;
	let (codec, mut p) = read_framed(cur, limits)?;

	if count == 0 {
		p.finish()?;

		return Ok(Vec::new());
	}

	match codec {
		float_codec::RAW_LE => {
			let bytes = p.read_slice(count.checked_mul(4).ok_or(Error::Truncated)?)?;
			p.finish()?;
			let mut out = Vec::with_capacity(count);
			for &chunk in bytes.as_chunks::<4>().0 {
				out.push(f32::from_le_bytes(chunk));
			}

			Ok(out)
		}
		float_codec::CONST => {
			let v = p.read_f32()?;
			p.finish()?;
			Ok(vec![v; count])
		}
		float_codec::RLE => {
			let num_runs = p.read_usize()?;
			Limits::check("max_elements", num_runs, limits.max_elements)?;
			let mut out = Vec::with_capacity(count.min(4096));
			for _ in 0..num_runs {
				let v = p.read_f32()?;
				let run = p.read_usize()?;

				if run == 0 || out.len().saturating_add(run) > count {
					return Err(Error::InvalidRleLength);
				}

				out.resize(out.len() + run, v);
			}

			p.finish()?;
			if out.len() != count {
				return Err(Error::InvalidRleLength);
			}

			Ok(out)
		}
		float_codec::XOR_BYTE => {
			let mut prev = p.read_f32()?.to_bits();
			let mut out = Vec::with_capacity(count);
			out.push(f32::from_bits(prev));
			for _ in 1..count {
				let mask = p.read_u8()?;

				if mask > 0x0F {
					return Err(Error::InvalidCodec {
						kind: "f32_xor_mask",
						codec: mask,
					});
				}

				let mut xbytes = [0u8; 4];

				for (i, slot) in xbytes.iter_mut().enumerate() {
					if ((mask >> i) & 1) != 0 {
						*slot = p.read_u8()?;
					}
				}

				prev ^= u32::from_le_bytes(xbytes);
				out.push(f32::from_bits(prev));
			}

			p.finish()?;
			Ok(out)
		}
		float_codec::DICT => {
			let dict_len = p.read_usize()?;
			Limits::check("max_dict_entries", dict_len, limits.max_dict_entries)?;
			let mut dict = Vec::with_capacity(dict_len.min(256));
			for _ in 0..dict_len {
				dict.push(p.read_f32()?);
			}

			let width = p.read_u8()?;
			let indices = unpack_bits_u64(p.rest(), count, width)?;
			let mut out = Vec::with_capacity(count);
			for idx in indices {
				let &v = dict.get(idx as usize).ok_or(Error::IndexOutOfBounds {
					what: "f32_dict",
					index: idx,
					len: dict.len(),
				})?;
				out.push(v);
			}

			Ok(out)
		}
		float_codec::SCALED_INT => {
			let scale = p.read_u8()?;
			let &factor = POW10_F32
				.get(usize::from(scale))
				.ok_or(Error::InvalidCodec {
					kind: "f32_scale",
					codec: scale,
				})?;
			#[cfg(not(target_arch = "wasm32"))]
			let out = if scale == 0 {
				decode_i64_col_map(&mut p, count, limits, |i| i as f32)?
			} else {
				decode_i64_col_map(&mut p, count, limits, |i| (i as f32) / factor)?
			};

			#[cfg(target_arch = "wasm32")]
			let out: Vec<f32> = decode_i64_col(&mut p, count, limits)?
				.into_iter()
				.map(|i| (i as f32) / factor)
				.collect();
			p.finish()?;
			Ok(out)
		}
		other => Err(Error::InvalidCodec {
			kind: "f32",
			codec: other,
		}),
	}
}

/// Encodes an `f64` column adaptively while preserving bit-exact IEEE-754 identity.
pub fn encode_f64_col(out: &mut Vec<u8>, values: &[f64]) {
	let n = values.len();

	if n == 0 {
		write_framed(out, float_codec::RAW_LE, &[]);

		return;
	}

	let first_bits = values[0].to_bits();

	if n >= 4
		&& let Some(res) = try_scale_f64_checked(values, first_bits)
	{
		match res {
			ScaledResult::AllSame => {
				write_framed(out, float_codec::CONST, &first_bits.to_le_bytes());
				return;
			}
			ScaledResult::Scaled(scale, scaled) => {
				let start = out.len();
				write_framed_with(out, float_codec::SCALED_INT, |p| {
					p.push(scale);
					encode_i64_col(p, &scaled);
				});
				if out.len() - start < n * 8 + 4 {
					return;
				}

				out.truncate(start);
			}
		}
	}

	let mut runs = 1usize;
	let mut prev = first_bits;
	let mut xor_est = 8usize;

	for &v in &values[1..] {
		let b = v.to_bits();

		if b != prev {
			runs += 1;
		}

		xor_est += 1 + nonzero_bytes_u64(b ^ prev);

		prev = b;
	}

	if runs == 1 {
		write_framed(out, float_codec::CONST, &first_bits.to_le_bytes());

		return;
	}

	let raw_size = n * 8;
	let mut best_codec = float_codec::RAW_LE;
	let mut best_size = raw_size;
	let rle_est = uvarint_len(runs as u64) + runs * 9;

	if rle_est < best_size {
		best_size = rle_est;
		best_codec = float_codec::RLE;
	}

	if xor_est < best_size {
		best_size = xor_est;
		best_codec = float_codec::XOR_BYTE;
	}

	if n >= 8 && try_encode_f64_dict(out, values, best_size) {
		return;
	}

	write_framed_with(out, best_codec, |p| match best_codec {
		float_codec::RLE => {
			write_uvarint(p, runs as u64);
			let mut cur = values[0].to_bits();
			let mut cnt = 1u64;
			for &v in &values[1..] {
				let b = v.to_bits();
				if b == cur {
					cnt += 1;
				} else {
					p.extend_from_slice(&cur.to_le_bytes());
					write_uvarint(p, cnt);
					cur = b;
					cnt = 1;
				}
			}

			p.extend_from_slice(&cur.to_le_bytes());
			write_uvarint(p, cnt);
		}
		float_codec::XOR_BYTE => {
			let mut prev_b = values[0].to_bits();
			p.extend_from_slice(&prev_b.to_le_bytes());
			for &v in &values[1..] {
				let b = v.to_bits();
				let xbytes = (b ^ prev_b).to_le_bytes();
				let mut mask = 0u8;
				for (idx, &xb) in xbytes.iter().enumerate() {
					if xb != 0 {
						mask |= 1u8 << idx;
					}
				}

				p.push(mask);
				for &xb in &xbytes {
					if xb != 0 {
						p.push(xb);
					}
				}

				prev_b = b;
			}
		}
		_ => {
			p.reserve(raw_size);
			for &v in values {
				p.extend_from_slice(&v.to_le_bytes());
			}
		}
	});
}

#[inline]
const fn f64_abs(x: f64) -> f64 {
	f64::from_bits(x.to_bits() & 0x7FFF_FFFF_FFFF_FFFF)
}

#[inline]
const fn f64_half_with_sign(x: f64) -> f64 {
	f64::from_bits(0.5_f64.to_bits() | (x.to_bits() & 0x8000_0000_0000_0000))
}

#[inline]
fn scale_f64_zero(v: f64) -> Option<i64> {
	// Keep within JS safe integer range (2^53 - 1) for exact cross-language division.
	if !v.is_finite() || f64_abs(v) > 9_007_199_254_740_991.0 {
		return None;
	}

	let iv = v as i64;

	if (iv as f64).to_bits() == v.to_bits() {
		Some(iv)
	} else {
		None
	}
}

#[inline]
fn scale_f64_one(v: f64, factor: f64) -> Option<i64> {
	let x = v * factor;
	// Keep within JS safe integer range (2^53 - 1) for exact cross-language division.
	if !x.is_finite() || f64_abs(x) > 9_007_199_254_740_991.0 {
		return None;
	}

	let iv = (x + f64_half_with_sign(x)) as i64;

	if ((iv as f64) / factor).to_bits() == v.to_bits() {
		Some(iv)
	} else {
		None
	}
}

fn try_scale_f64_checked(values: &[f64], first_bits: u64) -> Option<ScaledResult> {
	let probe = &values[..values.len().min(16)];
	let scale = if probe.iter().all(|&v| scale_f64_zero(v).is_some()) {
		0u8
	} else {
		(1u8..=6).find(|&s| {
			let factor = POW10_F64[usize::from(s)];
			probe.iter().all(|&v| scale_f64_one(v, factor).is_some())
		})?
	};

	let mut out = Vec::with_capacity(values.len());
	let mut diff_bits = 0u64;

	if scale == 0 {
		for &v in values {
			diff_bits |= v.to_bits() ^ first_bits;
			out.push(scale_f64_zero(v)?);
		}
	} else {
		let factor = POW10_F64[usize::from(scale)];

		for &v in values {
			diff_bits |= v.to_bits() ^ first_bits;
			out.push(scale_f64_one(v, factor)?);
		}
	}

	if diff_bits == 0 {
		Some(ScaledResult::AllSame)
	} else {
		Some(ScaledResult::Scaled(scale, out))
	}
}

fn try_encode_f64_dict(out: &mut Vec<u8>, values: &[f64], best_size: usize) -> bool {
	let n = values.len();
	let max_distinct = (n / 3).min(2048);

	if max_distinct == 0 {
		return false;
	}

	let mut index = DictIndex::with_capacity(max_distinct.min(64));
	let mut dict: Vec<u64> = Vec::new();
	let mut indices: Vec<u64> = Vec::with_capacity(n);

	for &v in values {
		let b = v.to_bits();
		let h = fx_hash_u64(b);

		let idx = match index.probe(h, |i| dict[i] == b) {
			Probe::Found(existing) => u64::from(existing),
			Probe::Vacant(slot) => {
				if dict.len() >= max_distinct {
					return false;
				}

				let id = dict.len() as u32;
				index.insert_at(slot, h, id);
				dict.push(b);
				u64::from(id)
			}
		};

		indices.push(idx);
	}

	let w = bit_width_u64((dict.len().saturating_sub(1)) as u64);
	let total = uvarint_len(dict.len() as u64) + dict.len() * 8 + 1 + bitpack_byte_len(n, w);

	if total >= best_size {
		return false;
	}

	write_framed_with(out, float_codec::DICT, |p| {
		p.reserve(total);
		write_uvarint(p, dict.len() as u64);
		for b in dict {
			p.extend_from_slice(&b.to_le_bytes());
		}

		p.push(w);
		pack_bits_u64(p, &indices, w);
	});
	true
}

/// Decodes an `f64` column of `count` elements.
pub fn decode_f64_col(cur: &mut Cursor<'_>, count: usize, limits: &Limits) -> Result<Vec<f64>> {
	Limits::check("max_elements", count, limits.max_elements)?;
	let (codec, mut p) = read_framed(cur, limits)?;

	if count == 0 {
		p.finish()?;

		return Ok(Vec::new());
	}

	match codec {
		float_codec::RAW_LE => {
			let bytes = p.read_slice(count.checked_mul(8).ok_or(Error::Truncated)?)?;
			p.finish()?;
			let mut out = Vec::with_capacity(count);
			for &chunk in bytes.as_chunks::<8>().0 {
				out.push(f64::from_le_bytes(chunk));
			}

			Ok(out)
		}
		float_codec::CONST => {
			let v = p.read_f64()?;
			p.finish()?;
			Ok(vec![v; count])
		}
		float_codec::RLE => {
			let num_runs = p.read_usize()?;
			Limits::check("max_elements", num_runs, limits.max_elements)?;
			let mut out = Vec::with_capacity(count.min(4096));
			for _ in 0..num_runs {
				let v = p.read_f64()?;
				let run = p.read_usize()?;

				if run == 0 || out.len().saturating_add(run) > count {
					return Err(Error::InvalidRleLength);
				}

				out.resize(out.len() + run, v);
			}

			p.finish()?;
			if out.len() != count {
				return Err(Error::InvalidRleLength);
			}

			Ok(out)
		}
		float_codec::XOR_BYTE => {
			let mut prev = p.read_f64()?.to_bits();
			let mut out = Vec::with_capacity(count);
			out.push(f64::from_bits(prev));
			for _ in 1..count {
				let mask = p.read_u8()?;
				let mut xbytes = [0u8; 8];

				for (i, slot) in xbytes.iter_mut().enumerate() {
					if ((mask >> i) & 1) != 0 {
						*slot = p.read_u8()?;
					}
				}

				prev ^= u64::from_le_bytes(xbytes);
				out.push(f64::from_bits(prev));
			}

			p.finish()?;
			Ok(out)
		}
		float_codec::DICT => {
			let dict_len = p.read_usize()?;
			Limits::check("max_dict_entries", dict_len, limits.max_dict_entries)?;
			let mut dict = Vec::with_capacity(dict_len.min(256));
			for _ in 0..dict_len {
				dict.push(p.read_f64()?);
			}

			let width = p.read_u8()?;
			let indices = unpack_bits_u64(p.rest(), count, width)?;
			let mut out = Vec::with_capacity(count);
			for idx in indices {
				let &v = dict.get(idx as usize).ok_or(Error::IndexOutOfBounds {
					what: "f64_dict",
					index: idx,
					len: dict.len(),
				})?;
				out.push(v);
			}

			Ok(out)
		}
		float_codec::SCALED_INT => {
			let scale = p.read_u8()?;
			let &factor = POW10_F64
				.get(usize::from(scale))
				.ok_or(Error::InvalidCodec {
					kind: "f64_scale",
					codec: scale,
				})?;
			#[cfg(not(target_arch = "wasm32"))]
			let out = if scale == 0 {
				decode_i64_col_map(&mut p, count, limits, |i| i as f64)?
			} else {
				decode_i64_col_map(&mut p, count, limits, |i| (i as f64) / factor)?
			};

			#[cfg(target_arch = "wasm32")]
			let out: Vec<f64> = decode_i64_col(&mut p, count, limits)?
				.into_iter()
				.map(|i| (i as f64) / factor)
				.collect();
			p.finish()?;
			Ok(out)
		}
		other => Err(Error::InvalidCodec {
			kind: "f64",
			codec: other,
		}),
	}
}

// ---------------------------------------------------------------------------
// String columns (flat arena: data + offsets) — RAW, CONST, DICT, PREFIX
// ---------------------------------------------------------------------------

/// Contiguous string arena storing `n` UTF-8 strings with zero per-string allocations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StrArena {
	/// Concatenated UTF-8 bytes of all strings (guaranteed valid UTF-8).
	pub data: String,
	/// `len + 1` byte offsets into `data` (starts with `0`).
	pub offsets: Vec<usize>,
}

impl StrArena {
	/// Creates an empty arena.
	#[must_use]
	pub fn new() -> Self {
		Self {
			data: String::new(),
			offsets: vec![0],
		}
	}

	/// Creates an arena pre-reserved for `count` strings.
	#[must_use]
	pub fn with_capacity(count: usize, bytes: usize) -> Self {
		let mut offsets = Vec::with_capacity(count + 1);
		offsets.push(0);
		Self {
			data: String::with_capacity(bytes),
			offsets,
		}
	}

	/// Number of strings stored.
	#[inline]
	pub fn len(&self) -> usize {
		self.offsets.len().saturating_sub(1)
	}

	/// Whether empty.
	#[inline]
	pub fn is_empty(&self) -> bool {
		self.len() == 0
	}

	/// Appends a UTF-8 string.
	#[inline]
	pub fn push(&mut self, s: &str) {
		self.data.push_str(s);
		self.offsets.push(self.data.len());
	}

	/// Borrows the `i`-th string in O(1) with zero UTF-8 re-validation.
	#[inline]
	pub fn get(&self, i: usize) -> &str {
		let start = self.offsets[i];
		let end = self.offsets[i + 1];
		&self.data[start..end]
	}
}

/// Encodes a slice `[start..start+count]` of a [`StrArena`] using RAW, CONST, DICT, or PREFIX.
pub fn encode_str_col(out: &mut Vec<u8>, arena: &StrArena, start: usize, count: usize) {
	if count == 0 {
		write_framed(out, str_codec::RAW, &[]);

		return;
	}

	let first = arena.get(start);
	let total_bytes = arena.offsets[start + count] - arena.offsets[start];
	let all_same = (1..count).all(|i| arena.get(start + i) == first);

	if all_same {
		write_framed_with(out, str_codec::CONST, |p| {
			write_uvarint(p, first.len() as u64);
			p.extend_from_slice(first.as_bytes());
		});

		return;
	}

	// Opportunistic dictionary check with early bailout at high cardinality.
	if count >= 4 && try_write_str_dict(out, arena, start, count, total_bytes) {
		return;
	}

	// Opportunistic front-coding prefix compression (great for URLs, paths, ISO timestamps).
	if count >= 4 && try_write_str_prefix(out, arena, start, count, total_bytes) {
		return;
	}

	encode_str_raw(out, arena, start, count, total_bytes);
}

fn encode_str_raw(
	out: &mut Vec<u8>,
	arena: &StrArena,
	start: usize,
	count: usize,
	total_bytes: usize,
) {
	let mut lens = Vec::with_capacity(count);

	for i in 0..count {
		lens.push((arena.offsets[start + i + 1] - arena.offsets[start + i]) as u64);
	}

	let byte_start = arena.offsets[start];
	let byte_end = arena.offsets[start + count];
	write_framed_with(out, str_codec::RAW, |p| {
		p.reserve(total_bytes + count + 16);
		encode_u64_col(p, &lens);
		p.extend_from_slice(&arena.data.as_bytes()[byte_start..byte_end]);
	});
}

fn try_write_str_dict(
	out: &mut Vec<u8>,
	arena: &StrArena,
	start: usize,
	count: usize,
	raw_data_bytes: usize,
) -> bool {
	let max_distinct = (count * 2 / 3).min(4096);
	let probe = count.min(16);
	let mut index = DictIndex::with_capacity(probe);
	let mut dict = StrArena::new();
	let mut first_ids = [0u64; 16];

	for (i, slot) in first_ids.iter_mut().enumerate().take(probe) {
		let s = arena.get(start + i);
		let h = fx_hash_bytes(s.as_bytes());
		*slot = match index.probe(h, |id| dict.get(id) == s) {
			Probe::Found(existing) => u64::from(existing),
			Probe::Vacant(pos) => {
				let next_id = dict.len() as u32;
				index.insert_at(pos, h, next_id);
				dict.push(s);
				u64::from(next_id)
			}
		};
	}

	// Fast early bailout on high-cardinality strings (UUIDs, titles, messages)
	// before allocating the full `indices` vector.
	if count >= 24 && dict.len() >= 14 {
		return false;
	}

	let mut indices = Vec::with_capacity(count);
	indices.extend_from_slice(&first_ids[..probe]);

	for i in probe..count {
		let s = arena.get(start + i);
		let h = fx_hash_bytes(s.as_bytes());

		let id = match index.probe(h, |id| dict.get(id) == s) {
			Probe::Found(existing) => u64::from(existing),
			Probe::Vacant(pos) => {
				if dict.len() >= max_distinct {
					return false;
				}
				if i == 63 && dict.len() > 48 {
					return false;
				}

				let next_id = dict.len() as u32;
				index.insert_at(pos, h, next_id);
				dict.push(s);
				u64::from(next_id)
			}
		};

		indices.push(id);
	}

	let out_start = out.len();
	let mut payload_len = 0usize;
	write_framed_with(out, str_codec::DICT, |p| {
		let s = p.len();
		p.reserve(dict.data.len() + count);
		let dict_len = dict.len();
		let dict_total = dict.data.len();
		write_uvarint(p, dict_len as u64);
		if !(dict_len >= 4 && try_write_str_prefix(p, &dict, 0, dict_len, dict_total)) {
			encode_str_raw(p, &dict, 0, dict_len, dict_total);
		}

		encode_u64_col(p, &indices);
		payload_len = p.len() - s;
	});

	if payload_len < raw_data_bytes + count / 2 {
		true
	} else {
		out.truncate(out_start);
		false
	}
}

fn common_utf8_prefix(a: &str, b: &str) -> usize {
	let ab = a.as_bytes();
	let bb = b.as_bytes();
	let limit = ab.len().min(bb.len());
	let mut len = 0usize;

	while len + 8 <= limit && ab[len..len + 8] == bb[len..len + 8] {
		len += 8;
	}

	while len < limit && ab[len] == bb[len] {
		len += 1;
	}

	while len > 0 && !a.is_char_boundary(len) {
		len -= 1;
	}

	len
}

fn try_write_str_prefix(
	out: &mut Vec<u8>,
	arena: &StrArena,
	start: usize,
	count: usize,
	raw_data_bytes: usize,
) -> bool {
	let sample = count.min(16);
	let mut sample_saved = 0usize;

	for i in 1..sample {
		sample_saved += common_utf8_prefix(arena.get(start + i - 1), arena.get(start + i));
	}

	if sample_saved < sample * 3 {
		return false;
	}

	let mut shared = Vec::with_capacity(count);
	let mut suffix_lens = Vec::with_capacity(count);
	let mut suffix_data = Vec::with_capacity(raw_data_bytes / 2);

	let first = arena.get(start);
	shared.push(0u64);
	suffix_lens.push(first.len() as u64);
	suffix_data.extend_from_slice(first.as_bytes());
	let mut prev = first;

	for i in 1..count {
		let cur = arena.get(start + i);
		let pre = common_utf8_prefix(prev, cur);
		let suf = &cur.as_bytes()[pre..];
		shared.push(pre as u64);
		suffix_lens.push(suf.len() as u64);
		suffix_data.extend_from_slice(suf);
		prev = cur;
	}

	let out_start = out.len();
	let mut payload_len = 0usize;
	write_framed_with(out, str_codec::PREFIX, |p| {
		let s = p.len();
		p.reserve(suffix_data.len() + count * 2);
		encode_u64_col(p, &shared);
		encode_u64_col(p, &suffix_lens);
		p.extend_from_slice(&suffix_data);
		payload_len = p.len() - s;
	});

	if payload_len + 8 < raw_data_bytes + count {
		true
	} else {
		out.truncate(out_start);
		false
	}
}

/// Zero-materialization decoded string column (`CONST` and `DICT` stay compressed in memory).
#[derive(Clone, Debug)]
pub enum DecodedStr {
	Flat(StrArena),
	Const { val: String, count: usize },
	Dict { dict: StrArena, indices: Vec<u32> },
}

/// Decodes a string column of `count` strings without materializing `N` copies for `CONST` or `DICT`.
pub fn decode_str_col_lazy(
	cur: &mut Cursor<'_>,
	count: usize,
	limits: &Limits,
) -> Result<DecodedStr> {
	Limits::check("max_elements", count, limits.max_elements)?;
	let (codec, mut p) = read_framed(cur, limits)?;

	if count == 0 {
		p.finish()?;

		return Ok(DecodedStr::Flat(StrArena::new()));
	}

	match codec {
		str_codec::RAW => Ok(DecodedStr::Flat(decode_str_raw(&mut p, count, limits)?)),
		str_codec::CONST => {
			let s = p.read_str(limits.max_string_bytes)?;
			p.finish()?;
			let total = s.len().checked_mul(count).ok_or(Error::LimitExceeded {
				limit: "max_uncompressed_bytes",
				actual: usize::MAX,
				max: limits.max_uncompressed_bytes,
			})?;
			Limits::check(
				"max_uncompressed_bytes",
				total,
				limits.max_uncompressed_bytes,
			)?;
			Ok(DecodedStr::Const {
				val: s.to_owned(),
				count,
			})
		}
		str_codec::DICT => {
			let dict_len = p.read_usize()?;
			Limits::check("max_dict_entries", dict_len, limits.max_dict_entries)?;
			let dict = decode_str_col(&mut p, dict_len, limits)?;
			let raw_indices = decode_u64_col(&mut p, count, limits)?;
			p.finish()?;
			let mut total = 0usize;
			let mut indices = Vec::with_capacity(count);
			for idx in raw_indices {
				let i = idx as usize;

				if i >= dict.len() {
					return Err(Error::IndexOutOfBounds {
						what: "str_dict",
						index: idx,
						len: dict.len(),
					});
				}

				total = total.saturating_add(dict.offsets[i + 1] - dict.offsets[i]);
				indices.push(i as u32);
			}

			Limits::check(
				"max_uncompressed_bytes",
				total,
				limits.max_uncompressed_bytes,
			)?;
			Ok(DecodedStr::Dict { dict, indices })
		}
		str_codec::PREFIX => Ok(DecodedStr::Flat(decode_str_prefix(&mut p, count, limits)?)),
		other => Err(Error::InvalidCodec {
			kind: "str",
			codec: other,
		}),
	}
}

/// Decodes a string column of `count` strings into a materialized contiguous [`StrArena`].
pub fn decode_str_col(cur: &mut Cursor<'_>, count: usize, limits: &Limits) -> Result<StrArena> {
	match decode_str_col_lazy(cur, count, limits)? {
		DecodedStr::Flat(arena) => Ok(arena),
		DecodedStr::Const { val, count } => {
			let mut arena = StrArena::with_capacity(count, val.len() * count);
			for _ in 0..count {
				arena.push(&val);
			}

			Ok(arena)
		}
		DecodedStr::Dict { dict, indices } => {
			let mut arena = StrArena::with_capacity(indices.len(), indices.len() * 8);
			for idx in indices {
				arena.push(dict.get(idx as usize));
			}

			Ok(arena)
		}
	}
}

fn decode_str_prefix(p: &mut Cursor<'_>, count: usize, limits: &Limits) -> Result<StrArena> {
	let shared = decode_u64_col(p, count, limits)?;
	let suf_lens = decode_u64_col(p, count, limits)?;
	let suf_bytes = p.rest();
	let suf_str = core::str::from_utf8(suf_bytes).map_err(|_| Error::InvalidUtf8)?;
	let mut arena = StrArena::with_capacity(count, suf_bytes.len());
	let mut prev = String::new();
	let mut suf_pos = 0usize;

	for i in 0..count {
		let pre = usize::try_from(shared[i]).map_err(|_| Error::InvalidVarint)?;
		let slen = usize::try_from(suf_lens[i]).map_err(|_| Error::InvalidVarint)?;

		if pre > prev.len() || !prev.is_char_boundary(pre) {
			return Err(if pre > prev.len() {
				Error::InvalidRleLength
			} else {
				Error::InvalidUtf8
			});
		}

		let suf_end = suf_pos.checked_add(slen).ok_or(Error::Truncated)?;

		if suf_end > suf_bytes.len()
			|| !suf_str.is_char_boundary(suf_pos)
			|| !suf_str.is_char_boundary(suf_end)
		{
			return Err(Error::InvalidUtf8);
		}
		let next_total = arena.data.len().saturating_add(pre).saturating_add(slen);
		Limits::check(
			"max_uncompressed_bytes",
			next_total,
			limits.max_uncompressed_bytes,
		)?;
		prev.truncate(pre);
		prev.push_str(&suf_str[suf_pos..suf_end]);
		arena.push(&prev);
		suf_pos = suf_end;
	}

	if suf_pos != suf_bytes.len() {
		return Err(Error::TrailingBytes(suf_bytes.len() - suf_pos));
	}

	Ok(arena)
}

fn decode_str_raw(p: &mut Cursor<'_>, count: usize, limits: &Limits) -> Result<StrArena> {
	let lens = decode_u64_col(p, count, limits)?;
	let raw = p.rest();
	let valid = core::str::from_utf8(raw).map_err(|_| Error::InvalidUtf8)?;
	let mut offsets = Vec::with_capacity(count + 1);
	offsets.push(0);
	let mut pos = 0usize;

	for len in lens {
		let l = usize::try_from(len).map_err(|_| Error::InvalidVarint)?;

		Limits::check("max_string_bytes", l, limits.max_string_bytes)?;
		pos = pos.checked_add(l).ok_or(Error::Truncated)?;

		if pos > raw.len() || !valid.is_char_boundary(pos) {
			return Err(Error::InvalidUtf8);
		}

		offsets.push(pos);
	}

	if pos != raw.len() {
		return Err(Error::TrailingBytes(raw.len() - pos));
	}

	Ok(StrArena {
		data: valid.to_owned(),
		offsets,
	})
}

// ---------------------------------------------------------------------------
// Bytes columns (flat arena: data + offsets) — RAW, CONST, DICT
// ---------------------------------------------------------------------------

/// Contiguous byte-blob arena storing `n` byte slices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BytesArena {
	/// Concatenated bytes.
	pub data: Vec<u8>,
	/// `len + 1` byte offsets into `data`.
	pub offsets: Vec<usize>,
}

impl BytesArena {
	/// Creates an empty arena.
	#[must_use]
	pub fn new() -> Self {
		Self {
			data: Vec::new(),
			offsets: vec![0],
		}
	}

	/// Number of byte blobs stored.
	#[inline]
	pub fn len(&self) -> usize {
		self.offsets.len().saturating_sub(1)
	}

	/// Whether empty.
	#[inline]
	pub fn is_empty(&self) -> bool {
		self.len() == 0
	}

	/// Appends a byte slice.
	#[inline]
	pub fn push(&mut self, bytes: &[u8]) {
		self.data.extend_from_slice(bytes);
		self.offsets.push(self.data.len());
	}

	/// Borrows the `i`-th slice.
	#[inline]
	pub fn get(&self, i: usize) -> &[u8] {
		&self.data[self.offsets[i]..self.offsets[i + 1]]
	}
}

/// Encodes a slice `[start..start+count]` of a [`BytesArena`] using RAW, CONST, or DICT.
pub fn encode_bytes_col(out: &mut Vec<u8>, arena: &BytesArena, start: usize, count: usize) {
	if count == 0 {
		write_framed(out, bytes_codec::RAW, &[]);

		return;
	}

	let first = arena.get(start);
	let total = arena.offsets[start + count] - arena.offsets[start];
	let all_same = (1..count).all(|i| arena.get(start + i) == first);

	if all_same {
		write_framed_with(out, bytes_codec::CONST, |p| {
			write_uvarint(p, first.len() as u64);
			p.extend_from_slice(first);
		});

		return;
	}

	if count >= 4 && try_write_bytes_dict(out, arena, start, count, total) {
		return;
	}

	encode_bytes_raw(out, arena, start, count, total);
}

fn encode_bytes_raw(
	out: &mut Vec<u8>,
	arena: &BytesArena,
	start: usize,
	count: usize,
	total: usize,
) {
	let mut lens = Vec::with_capacity(count);

	for i in 0..count {
		lens.push((arena.offsets[start + i + 1] - arena.offsets[start + i]) as u64);
	}

	write_framed_with(out, bytes_codec::RAW, |p| {
		p.reserve(total + count + 16);
		encode_u64_col(p, &lens);
		p.extend_from_slice(&arena.data[arena.offsets[start]..arena.offsets[start + count]]);
	});
}

fn try_write_bytes_dict(
	out: &mut Vec<u8>,
	arena: &BytesArena,
	start: usize,
	count: usize,
	raw_total: usize,
) -> bool {
	let max_distinct = (count / 2).min(2048);

	if max_distinct == 0 {
		return false;
	}

	let mut index = DictIndex::with_capacity(count.min(64));
	let mut dict = BytesArena::new();
	let mut indices = Vec::with_capacity(count);

	for i in 0..count {
		let b = arena.get(start + i);
		let h = fx_hash_bytes(b);

		let id = match index.probe(h, |id| dict.get(id) == b) {
			Probe::Found(existing) => u64::from(existing),
			Probe::Vacant(pos) => {
				if dict.len() >= max_distinct || (i == 63 && dict.len() > 40) {
					return false;
				}

				let next = dict.len() as u32;
				index.insert_at(pos, h, next);
				dict.push(b);
				u64::from(next)
			}
		};

		indices.push(id);
	}

	let out_start = out.len();
	let mut payload_len = 0usize;
	write_framed_with(out, bytes_codec::DICT, |p| {
		let s = p.len();
		p.reserve(dict.data.len() + count);
		write_uvarint(p, dict.len() as u64);
		encode_bytes_raw(p, &dict, 0, dict.len(), dict.data.len());
		encode_u64_col(p, &indices);
		payload_len = p.len() - s;
	});

	if payload_len < raw_total + count / 2 {
		true
	} else {
		out.truncate(out_start);

		false
	}
}

/// Decodes a bytes column of `count` blobs into a [`BytesArena`].
pub fn decode_bytes_col(cur: &mut Cursor<'_>, count: usize, limits: &Limits) -> Result<BytesArena> {
	Limits::check("max_elements", count, limits.max_elements)?;
	let (codec, mut p) = read_framed(cur, limits)?;

	if count == 0 {
		p.finish()?;

		return Ok(BytesArena::new());
	}

	match codec {
		bytes_codec::RAW => {
			let lens = decode_u64_col(&mut p, count, limits)?;
			let raw = p.rest();
			let mut offsets = Vec::with_capacity(count + 1);
			offsets.push(0);
			let mut pos = 0usize;
			for len in lens {
				let l = usize::try_from(len).map_err(|_| Error::InvalidVarint)?;
				Limits::check("max_string_bytes", l, limits.max_string_bytes)?;
				pos = pos.checked_add(l).ok_or(Error::Truncated)?;

				if pos > raw.len() {
					return Err(Error::Truncated);
				}

				offsets.push(pos);
			}
			if pos != raw.len() {
				return Err(Error::TrailingBytes(raw.len() - pos));
			}

			Ok(BytesArena {
				data: raw.to_vec(),
				offsets,
			})
		}
		bytes_codec::CONST => {
			let b = p.read_bytes(limits.max_string_bytes)?;
			p.finish()?;
			let total = b.len().checked_mul(count).ok_or(Error::LimitExceeded {
				limit: "max_uncompressed_bytes",
				actual: usize::MAX,
				max: limits.max_uncompressed_bytes,
			})?;
			Limits::check(
				"max_uncompressed_bytes",
				total,
				limits.max_uncompressed_bytes,
			)?;
			let mut arena = BytesArena {
				data: Vec::with_capacity(total),
				offsets: Vec::with_capacity(count + 1),
			};
			arena.offsets.push(0);
			for _ in 0..count {
				arena.push(b);
			}

			Ok(arena)
		}
		bytes_codec::DICT => {
			let dict_len = p.read_usize()?;
			Limits::check("max_dict_entries", dict_len, limits.max_dict_entries)?;
			let dict = decode_bytes_col(&mut p, dict_len, limits)?;
			let indices = decode_u64_col(&mut p, count, limits)?;
			p.finish()?;
			let mut total = 0usize;
			for &idx in &indices {
				let i = idx as usize;

				if i >= dict.len() {
					return Err(Error::IndexOutOfBounds {
						what: "bytes_dict",
						index: idx,
						len: dict.len(),
					});
				}

				total = total.saturating_add(dict.offsets[i + 1] - dict.offsets[i]);
			}

			Limits::check(
				"max_uncompressed_bytes",
				total,
				limits.max_uncompressed_bytes,
			)?;
			let mut arena = BytesArena {
				data: Vec::with_capacity(total),
				offsets: Vec::with_capacity(count + 1),
			};
			arena.offsets.push(0);
			for idx in indices {
				arena.push(dict.get(idx as usize));
			}

			Ok(arena)
		}
		other => Err(Error::InvalidCodec {
			kind: "bytes",
			codec: other,
		}),
	}
}

// ---------------------------------------------------------------------------
// FixedBytes columns (e.g., UUID = 16 bytes) — RAW, CONST, DICT
// ---------------------------------------------------------------------------

/// Encodes `count` fixed-width byte chunks of size `width`.
pub fn encode_fixed_bytes_col(out: &mut Vec<u8>, data: &[u8], width: usize, count: usize) {
	if count == 0 || width == 0 {
		write_framed(out, bytes_codec::RAW, &[]);

		return;
	}

	let first = &data[..width];

	if data.chunks_exact(width).all(|c| c == first) {
		write_framed(out, bytes_codec::CONST, first);

		return;
	}

	if count >= 4 {
		let max_distinct = (count / 2).min(2048);
		let mut index = DictIndex::with_capacity(count.min(64));
		let mut dict_bytes = Vec::new();
		let mut dict_len = 0usize;
		let mut indices = Vec::with_capacity(count);
		let mut aborted = false;

		for (i, chunk) in data.chunks_exact(width).enumerate() {
			let h = fx_hash_bytes(chunk);

			match index.probe(h, |id| &dict_bytes[id * width..(id + 1) * width] == chunk) {
				Probe::Found(id) => indices.push(u64::from(id)),
				Probe::Vacant(pos) => {
					if dict_len >= max_distinct || (i == 63 && dict_len > 40) {
						aborted = true;
						break;
					}

					let id = dict_len as u32;
					index.insert_at(pos, h, id);
					dict_bytes.extend_from_slice(chunk);
					dict_len += 1;
					indices.push(u64::from(id));
				}
			}
		}

		if !aborted {
			let out_start = out.len();
			let mut payload_len = 0usize;
			write_framed_with(out, bytes_codec::DICT, |p| {
				let s = p.len();
				p.reserve(dict_bytes.len() + count);
				write_uvarint(p, dict_len as u64);
				p.extend_from_slice(&dict_bytes);
				encode_u64_col(p, &indices);
				payload_len = p.len() - s;
			});

			if payload_len < data.len() {
				return;
			}

			out.truncate(out_start);
		}
	}

	write_framed(out, bytes_codec::RAW, data);
}

/// Decodes `count` fixed-width byte chunks of size `width`.
pub fn decode_fixed_bytes_col(
	cur: &mut Cursor<'_>,
	width: usize,
	count: usize,
	limits: &Limits,
) -> Result<Vec<u8>> {
	Limits::check("max_elements", count, limits.max_elements)?;
	let total = count.checked_mul(width).ok_or(Error::LimitExceeded {
		limit: "max_uncompressed_bytes",
		actual: usize::MAX,
		max: limits.max_uncompressed_bytes,
	})?;
	Limits::check(
		"max_uncompressed_bytes",
		total,
		limits.max_uncompressed_bytes,
	)?;
	let (codec, mut p) = read_framed(cur, limits)?;

	if count == 0 || width == 0 {
		p.finish()?;

		return Ok(Vec::new());
	}

	match codec {
		bytes_codec::RAW => {
			let slice = p.read_slice(total)?;
			p.finish()?;
			Ok(slice.to_vec())
		}
		bytes_codec::CONST => {
			let chunk = p.read_slice(width)?;
			p.finish()?;
			let mut out = Vec::with_capacity(total);
			for _ in 0..count {
				out.extend_from_slice(chunk);
			}

			Ok(out)
		}
		bytes_codec::DICT => {
			let dict_len = p.read_usize()?;
			Limits::check("max_dict_entries", dict_len, limits.max_dict_entries)?;
			let dict_bytes_len = dict_len.checked_mul(width).ok_or(Error::Truncated)?;
			let dict_bytes = p.read_slice(dict_bytes_len)?;
			let indices = decode_u64_col(&mut p, count, limits)?;
			p.finish()?;
			let mut out = Vec::with_capacity(total);
			for idx in indices {
				let i = idx as usize;

				if i >= dict_len {
					return Err(Error::IndexOutOfBounds {
						what: "fixed_bytes_dict",
						index: idx,
						len: dict_len,
					});
				}

				out.extend_from_slice(&dict_bytes[i * width..(i + 1) * width]);
			}

			Ok(out)
		}
		other => Err(Error::InvalidCodec {
			kind: "fixed_bytes",
			codec: other,
		}),
	}
}
