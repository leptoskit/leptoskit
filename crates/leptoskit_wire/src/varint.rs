//! Compact primitive encodings: LEB128 unsigned varints, `ZigZag` signed
//! varints, LSB-first integer bit-packing, and checked cursor reader.

use alloc::vec::Vec;

use crate::Error;
use crate::Result;

/// ZigZag-encodes a signed 64-bit integer so small magnitudes become small unsigned values.
#[inline]
pub const fn zigzag_encode_i64(value: i64) -> u64 {
	((value << 1) ^ (value >> 63)) as u64
}

/// Decodes a ZigZag-encoded signed 64-bit integer.
#[inline]
pub const fn zigzag_decode_i64(value: u64) -> i64 {
	((value >> 1) as i64) ^ -((value & 1) as i64)
}

/// ZigZag-encodes a signed 128-bit integer.
#[inline]
pub const fn zigzag_encode_i128(value: i128) -> u128 {
	((value << 1) ^ (value >> 127)) as u128
}

/// Decodes a ZigZag-encoded signed 128-bit integer.
#[inline]
pub const fn zigzag_decode_i128(value: u128) -> i128 {
	((value >> 1) as i128) ^ -((value & 1) as i128)
}

/// Returns how many bytes `write_uvarint` needs for `value`.
#[inline]
pub const fn uvarint_len(value: u64) -> usize {
	(((value | 1).ilog2() * 9 + 73) >> 6) as usize
}

/// Writes an unsigned LEB128 varint (`u64`) directly into `dst` (which must have length `uvarint_len(value)`).
#[inline]
pub fn write_uvarint_at(dst: &mut [u8], mut value: u64) {
	let mut i = 0;

	while value >= 0x80 {
		dst[i] = (value as u8 & 0x7F) | 0x80;
		value >>= 7;
		i += 1;
	}

	dst[i] = value as u8;
}

/// Appends a length-prefixed payload directly into `out` with zero temporary buffer allocation.
///
/// Optimistically reserves 1 byte for the varint length (zero shift for payloads `< 128` bytes),
/// and shifts in place by `uvarint_len(len) - 1` bytes only for larger payloads.
#[inline]
pub fn write_len_prefixed(out: &mut Vec<u8>, f: impl FnOnce(&mut Vec<u8>)) {
	let len_pos = out.len();
	out.push(0);
	f(out);
	finish_len_prefixed(out, len_pos);
}

#[inline]
fn finish_len_prefixed(out: &mut Vec<u8>, len_pos: usize) {
	let start = len_pos + 1;
	let payload_len = out.len() - start;

	if payload_len < 0x80 {
		out[len_pos] = payload_len as u8;
	} else {
		finish_len_prefixed_slow(out, len_pos, payload_len);
	}
}

#[cold]
fn finish_len_prefixed_slow(out: &mut Vec<u8>, len_pos: usize, payload_len: usize) {
	let start = len_pos + 1;
	let vlen = uvarint_len(payload_len as u64);
	let extra = vlen - 1;
	out.resize(out.len() + extra, 0);
	out.copy_within(start..start + payload_len, start + extra);
	write_uvarint_at(&mut out[len_pos..len_pos + vlen], payload_len as u64);
}

/// Appends an unsigned LEB128 varint (`u64`) to `out`.
#[inline]
pub fn write_uvarint(out: &mut Vec<u8>, mut value: u64) {
	while value >= 0x80 {
		out.push((value as u8 & 0x7F) | 0x80);
		value >>= 7;
	}

	out.push(value as u8);
}

/// Appends a signed `ZigZag` LEB128 varint (`i64`) to `out`.
#[inline]
pub fn write_svarint(out: &mut Vec<u8>, value: i64) {
	write_uvarint(out, zigzag_encode_i64(value));
}

/// Appends an unsigned LEB128 varint (`u128`) to `out`.
#[inline]
pub fn write_uvarint128(out: &mut Vec<u8>, mut value: u128) {
	while value >= 0x80 {
		out.push((value as u8 & 0x7F) | 0x80);
		value >>= 7;
	}

	out.push(value as u8);
}

/// Appends a signed `ZigZag` LEB128 varint (`i128`) to `out`.
#[inline]
pub fn write_svarint128(out: &mut Vec<u8>, value: i128) {
	write_uvarint128(out, zigzag_encode_i128(value));
}

/// Minimum number of bits required to represent `max_val` (`0` returns `0`).
#[inline]
pub const fn bit_width_u64(max_val: u64) -> u8 {
	if max_val == 0 {
		0
	} else {
		(64 - max_val.leading_zeros()) as u8
	}
}

/// Exact byte length of `count` values packed at `bit_width` bits each.
#[inline]
pub const fn bitpack_byte_len(count: usize, bit_width: u8) -> usize {
	if bit_width == 0 || count == 0 {
		return 0;
	}

	let total_bits = (count as u128) * (bit_width as u128);
	total_bits.div_ceil(8) as usize
}

/// Streams `count` unsigned values (`0..2^bit_width`) LSB-first directly into `out`
/// with zero temporary slice allocation.
#[cfg(not(target_arch = "wasm32"))]
pub fn pack_bits_iter(
	out: &mut Vec<u8>,
	count: usize,
	bit_width: u8,
	values: impl IntoIterator<Item = u64>,
) {
	if bit_width == 0 || count == 0 {
		return;
	}

	let byte_len = bitpack_byte_len(count, bit_width);
	let start = out.len();
	out.resize(start + byte_len, 0);
	let buf = &mut out[start..];

	match bit_width {
		8 => {
			for (slot, val) in buf.iter_mut().zip(values) {
				*slot = val as u8;
			}
			return;
		}
		16 => {
			for (chunk, val) in buf.as_chunks_mut::<2>().0.iter_mut().zip(values) {
				*chunk = (val as u16).to_le_bytes();
			}
			return;
		}
		32 => {
			for (chunk, val) in buf.as_chunks_mut::<4>().0.iter_mut().zip(values) {
				*chunk = (val as u32).to_le_bytes();
			}
			return;
		}
		64 => {
			for (chunk, val) in buf.as_chunks_mut::<8>().0.iter_mut().zip(values) {
				*chunk = val.to_le_bytes();
			}
			return;
		}
		_ => {}
	}

	let w = u32::from(bit_width);

	if bit_width <= 56 {
		let mut acc: u64 = 0;
		let mut bits_in_acc: u32 = 0;
		let mut pos: usize = 0;

		for val in values {
			acc |= val << bits_in_acc;
			bits_in_acc += w;

			if bits_in_acc >= 32 && pos + 4 <= buf.len() {
				buf[pos..pos + 4].copy_from_slice(&(acc as u32).to_le_bytes());
				pos += 4;
				acc >>= 32;
				bits_in_acc -= 32;
			}

			while bits_in_acc >= 8 {
				buf[pos] = acc as u8;
				pos += 1;
				acc >>= 8;
				bits_in_acc -= 8;
			}
		}

		if bits_in_acc > 0 {
			buf[pos] = acc as u8;
		}

		return;
	}

	let mut acc: u128 = 0;
	let mut bits_in_acc: u32 = 0;
	let mut pos: usize = 0;

	for val in values {
		acc |= u128::from(val) << bits_in_acc;
		bits_in_acc += w;

		while bits_in_acc >= 8 {
			buf[pos] = acc as u8;

			pos += 1;
			acc >>= 8;
			bits_in_acc -= 8;
		}
	}

	if bits_in_acc > 0 {
		buf[pos] = acc as u8;
	}
}

/// Compact non-monomorphized bit-packer for `wasm32`.
#[cfg(target_arch = "wasm32")]
pub fn pack_bits_iter(
	out: &mut Vec<u8>,
	count: usize,
	bit_width: u8,
	values: impl IntoIterator<Item = u64>,
) {
	let mut iter = values.into_iter();
	pack_bits_dyn(out, count, bit_width, &mut iter);
}

#[cfg(target_arch = "wasm32")]
#[inline(never)]
fn pack_bits_dyn(
	out: &mut Vec<u8>,
	count: usize,
	bit_width: u8,
	values: &mut dyn Iterator<Item = u64>,
) {
	if bit_width == 0 || count == 0 {
		return;
	}

	let byte_len = bitpack_byte_len(count, bit_width);
	let start = out.len();
	out.resize(start + byte_len, 0);
	let buf = &mut out[start..];
	let w = u32::from(bit_width);
	let mut acc: u128 = 0;

	let mut bits_in_acc: u32 = 0;
	let mut pos: usize = 0;

	for val in values {
		acc |= u128::from(val) << bits_in_acc;
		bits_in_acc += w;

		while bits_in_acc >= 8 {
			buf[pos] = acc as u8;
			pos += 1;
			acc >>= 8;
			bits_in_acc -= 8;
		}
	}

	if bits_in_acc > 0 {
		buf[pos] = acc as u8;
	}
}

/// Packs unsigned values (`0..2^bit_width`) LSB-first into `out`.
pub fn pack_bits_u64(out: &mut Vec<u8>, values: &[u64], bit_width: u8) {
	pack_bits_iter(out, values.len(), bit_width, values.iter().copied());
}

/// Streams `count` unpacked `bit_width`-bit unsigned values LSB-first from `bytes`
/// straight into `emit` with zero intermediate `Vec<u64>` allocation.
#[cfg(not(target_arch = "wasm32"))]
pub fn unpack_bits_iter(
	bytes: &[u8],
	count: usize,
	bit_width: u8,
	mut emit: impl FnMut(u64),
) -> Result<()> {
	if bit_width > 64 {
		return Err(Error::InvalidBitWidth(bit_width));
	}

	if bit_width == 0 {
		if !bytes.is_empty() {
			return Err(Error::TrailingBytes(bytes.len()));
		}

		for _ in 0..count {
			emit(0);
		}

		return Ok(());
	}

	let expected = bitpack_byte_len(count, bit_width);

	if bytes.len() < expected {
		return Err(Error::Truncated);
	}

	if bytes.len() > expected {
		return Err(Error::TrailingBytes(bytes.len() - expected));
	}

	match bit_width {
		8 => {
			for &b in bytes {
				emit(u64::from(b));
			}
			return Ok(());
		}
		16 => {
			for &chunk in bytes.as_chunks::<2>().0 {
				emit(u64::from(u16::from_le_bytes(chunk)));
			}
			return Ok(());
		}
		32 => {
			for &chunk in bytes.as_chunks::<4>().0 {
				emit(u64::from(u32::from_le_bytes(chunk)));
			}
			return Ok(());
		}
		64 => {
			for &chunk in bytes.as_chunks::<8>().0 {
				emit(u64::from_le_bytes(chunk));
			}
			return Ok(());
		}
		_ => {}
	}

	let w = u32::from(bit_width);

	if bit_width <= 56 {
		let mask: u64 = (1u64 << bit_width) - 1;
		let mut acc: u64 = 0;
		let mut bits_in_acc: u32 = 0;
		let mut pos: usize = 0;
		let len = bytes.len();

		for _ in 0..count {
			if bits_in_acc < w {
				if bits_in_acc <= 32 && pos + 4 <= len {
					let word = u32::from_le_bytes([
						bytes[pos],
						bytes[pos + 1],
						bytes[pos + 2],
						bytes[pos + 3],
					]);
					acc |= u64::from(word) << bits_in_acc;
					pos += 4;
					bits_in_acc += 32;
				}

				while bits_in_acc < w {
					acc |= u64::from(bytes[pos]) << bits_in_acc;
					pos += 1;
					bits_in_acc += 8;
				}
			}

			emit(acc & mask);
			acc >>= w;
			bits_in_acc -= w;
		}

		return Ok(());
	}

	let mask: u128 = if bit_width == 64 {
		u128::from(u64::MAX)
	} else {
		(1u128 << bit_width) - 1
	};

	let mut acc: u128 = 0;
	let mut bits_in_acc: u32 = 0;
	let mut pos: usize = 0;

	for _ in 0..count {
		while bits_in_acc < w {
			acc |= u128::from(bytes[pos]) << bits_in_acc;
			pos += 1;
			bits_in_acc += 8;
		}

		emit((acc & mask) as u64);

		acc >>= w;
		bits_in_acc -= w;
	}

	Ok(())
}

/// Compact non-monomorphized bit-unpacker for `wasm32`.
#[cfg(target_arch = "wasm32")]
pub fn unpack_bits_iter(
	bytes: &[u8],
	count: usize,
	bit_width: u8,
	mut emit: impl FnMut(u64),
) -> Result<()> {
	unpack_bits_dyn(bytes, count, bit_width, &mut emit)
}

#[cfg(target_arch = "wasm32")]
#[inline(never)]
fn unpack_bits_dyn(
	bytes: &[u8],
	count: usize,
	bit_width: u8,
	emit: &mut dyn FnMut(u64),
) -> Result<()> {
	if bit_width > 64 {
		return Err(Error::InvalidBitWidth(bit_width));
	}

	if bit_width == 0 {
		if !bytes.is_empty() {
			return Err(Error::TrailingBytes(bytes.len()));
		}

		for _ in 0..count {
			emit(0);
		}

		return Ok(());
	}

	let expected = bitpack_byte_len(count, bit_width);

	if bytes.len() < expected {
		return Err(Error::Truncated);
	}

	if bytes.len() > expected {
		return Err(Error::TrailingBytes(bytes.len() - expected));
	}

	let w = u32::from(bit_width);
	let mask: u128 = if bit_width == 64 {
		u128::from(u64::MAX)
	} else {
		(1u128 << bit_width) - 1
	};

	let mut acc: u128 = 0;
	let mut bits_in_acc: u32 = 0;
	let mut pos: usize = 0;

	for _ in 0..count {
		while bits_in_acc < w {
			acc |= u128::from(bytes[pos]) << bits_in_acc;
			pos += 1;
			bits_in_acc += 8;
		}

		emit((acc & mask) as u64);
		acc >>= w;
		bits_in_acc -= w;
	}

	Ok(())
}

/// Unpacks `count` unsigned values of `bit_width` bits LSB-first from `bytes`.
pub fn unpack_bits_u64(bytes: &[u8], count: usize, bit_width: u8) -> Result<Vec<u64>> {
	let mut out = Vec::with_capacity(count);
	unpack_bits_iter(bytes, count, bit_width, |v| out.push(v))?;
	Ok(out)
}

/// Bounds-checked little-endian byte reader over an input slice.
#[derive(Clone, Copy, Debug)]
pub struct Cursor<'a> {
	bytes: &'a [u8],
	pos: usize,
}

impl<'a> Cursor<'a> {
	/// Creates a new cursor at offset 0.
	#[inline]
	pub const fn new(bytes: &'a [u8]) -> Self {
		Self { bytes, pos: 0 }
	}

	/// Number of unread bytes remaining.
	#[inline]
	pub const fn remaining(&self) -> usize {
		self.bytes.len() - self.pos
	}

	/// Remaining unread slice.
	#[inline]
	pub fn rest(&self) -> &'a [u8] {
		&self.bytes[self.pos..]
	}

	/// Verifies there are no unread trailing bytes.
	#[inline]
	pub fn finish(self) -> Result<()> {
		let rem = self.remaining();

		if rem == 0 {
			Ok(())
		} else {
			Err(Error::TrailingBytes(rem))
		}
	}

	/// Reads a single byte.
	#[inline]
	pub fn read_u8(&mut self) -> Result<u8> {
		let byte = *self.bytes.get(self.pos).ok_or(Error::Truncated)?;
		self.pos += 1;
		Ok(byte)
	}

	/// Reads a strict boolean (`0` or `1`).
	#[inline]
	pub fn read_bool(&mut self) -> Result<bool> {
		match self.read_u8()? {
			0 => Ok(false),
			1 => Ok(true),
			other => Err(Error::InvalidBool(other)),
		}
	}

	/// Reads an exact slice of `len` bytes.
	#[inline]
	pub fn read_slice(&mut self, len: usize) -> Result<&'a [u8]> {
		let end = self.pos.checked_add(len).ok_or(Error::Truncated)?;

		if end > self.bytes.len() {
			return Err(Error::Truncated);
		}

		let slice = &self.bytes[self.pos..end];
		self.pos = end;
		Ok(slice)
	}

	/// Reads a fixed-size little-endian `f32`.
	#[inline]
	pub fn read_f32(&mut self) -> Result<f32> {
		let slice = self.read_slice(4)?;
		Ok(f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
	}

	/// Reads a fixed-size little-endian `f64`.
	#[inline]
	pub fn read_f64(&mut self) -> Result<f64> {
		let slice = self.read_slice(8)?;
		Ok(f64::from_le_bytes([
			slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
		]))
	}

	/// Reads a fixed-size little-endian `u64`.
	#[inline]
	pub fn read_u64_le(&mut self) -> Result<u64> {
		let slice = self.read_slice(8)?;
		Ok(u64::from_le_bytes([
			slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
		]))
	}

	/// Reads an unsigned LEB128 varint (`u64`), rejecting overflows.
	#[inline]
	pub fn read_uvarint(&mut self) -> Result<u64> {
		let first = self.read_u8()?;

		if first < 0x80 {
			return Ok(u64::from(first));
		}

		let mut value = u64::from(first & 0x7F);
		let mut shift = 7u32;

		for _ in 1..10 {
			let byte = self.read_u8()?;

			if shift == 63 && byte > 1 {
				return Err(Error::InvalidVarint);
			}

			value |= u64::from(byte & 0x7F) << shift;

			if byte < 0x80 {
				return Ok(value);
			}

			shift += 7;
		}

		Err(Error::InvalidVarint)
	}

	/// Reads an unsigned varint and converts it to `usize`.
	#[inline]
	pub fn read_usize(&mut self) -> Result<usize> {
		let raw = self.read_uvarint()?;
		usize::try_from(raw).map_err(|_| Error::InvalidVarint)
	}

	/// Reads a signed `ZigZag` LEB128 varint (`i64`).
	#[inline]
	pub fn read_svarint(&mut self) -> Result<i64> {
		Ok(zigzag_decode_i64(self.read_uvarint()?))
	}

	/// Reads an unsigned LEB128 varint (`u128`), rejecting overflows.
	pub fn read_uvarint128(&mut self) -> Result<u128> {
		let mut value = 0u128;
		let mut shift = 0u32;

		for _ in 0..19 {
			let byte = self.read_u8()?;

			if shift == 126 && byte > 3 {
				return Err(Error::InvalidVarint);
			}

			value |= u128::from(byte & 0x7F) << shift;

			if byte < 0x80 {
				return Ok(value);
			}

			shift += 7;
		}

		Err(Error::InvalidVarint)
	}

	/// Reads a signed `ZigZag` LEB128 varint (`i128`).
	pub fn read_svarint128(&mut self) -> Result<i128> {
		Ok(zigzag_decode_i128(self.read_uvarint128()?))
	}

	/// Reads a length-prefixed UTF-8 string checked against `max_bytes`.
	pub fn read_str(&mut self, max_bytes: usize) -> Result<&'a str> {
		let len = self.read_usize()?;

		if len > max_bytes {
			return Err(Error::LimitExceeded {
				limit: "max_string_bytes",
				actual: len,
				max: max_bytes,
			});
		}

		let slice = self.read_slice(len)?;
		core::str::from_utf8(slice).map_err(|_| Error::InvalidUtf8)
	}

	/// Reads a length-prefixed byte slice checked against `max_bytes`.
	pub fn read_bytes(&mut self, max_bytes: usize) -> Result<&'a [u8]> {
		let len = self.read_usize()?;

		if len > max_bytes {
			return Err(Error::LimitExceeded {
				limit: "max_string_bytes",
				actual: len,
				max: max_bytes,
			});
		}

		self.read_slice(len)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn varint_and_zigzag_roundtrip() {
		let unsigned = [
			0,
			1,
			127,
			128,
			16383,
			16384,
			(1u64 << 21) - 1,
			1u64 << 21,
			u64::from(u32::MAX),
			u64::MAX,
		];
		let mut buf = Vec::new();

		for &v in &unsigned {
			let start = buf.len();
			write_uvarint(&mut buf, v);
			assert_eq!(buf.len() - start, uvarint_len(v), "uvarint_len({v})");
		}

		let mut cur = Cursor::new(&buf);

		for &v in &unsigned {
			assert_eq!(cur.read_uvarint().unwrap(), v);
		}

		cur.finish().unwrap();

		let signed = [
			0,
			-1,
			1,
			-64,
			63,
			-65,
			64,
			i64::from(i32::MIN),
			i64::MIN,
			i64::MAX,
		];
		buf.clear();

		for &v in &signed {
			write_svarint(&mut buf, v);
		}

		let mut cur = Cursor::new(&buf);

		for &v in &signed {
			assert_eq!(cur.read_svarint().unwrap(), v);
		}

		cur.finish().unwrap();
	}

	#[test]
	fn bitpack_roundtrip_all_widths() {
		for width in [0u8, 1, 2, 3, 5, 7, 8, 9, 13, 16, 24, 32, 48, 63, 64] {
			let mask = if width == 64 {
				u64::MAX
			} else if width == 0 {
				0
			} else {
				(1u64 << width) - 1
			};

			let vals: Vec<u64> = (0u64..137)
				.map(|i| i.wrapping_mul(2_654_435_761) & mask)
				.collect();

			let mut out = Vec::new();
			pack_bits_u64(&mut out, &vals, width);
			let decoded = unpack_bits_u64(&out, vals.len(), width).unwrap();
			assert_eq!(decoded, vals, "width={width}");
		}
	}
}
