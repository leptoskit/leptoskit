//! Recursive row-mode and columnar-mode wire encoders for [`Column`].

use alloc::vec::Vec;

use crate::column::COLUMNAR_THRESHOLD;
use crate::column::ColCursor;
use crate::column::Column;
use crate::column::StructCol;
use crate::column::VariantCursor;
use crate::column::VariantPayloadCol;
use crate::column::leaf::encode_bool_col;
use crate::column::leaf::encode_bytes_col;
use crate::column::leaf::encode_f32_col;
use crate::column::leaf::encode_f64_col;
use crate::column::leaf::encode_fixed_bytes_col;
use crate::column::leaf::encode_i64_col;
use crate::column::leaf::encode_i128_col;
use crate::column::leaf::encode_str_col;
use crate::column::leaf::encode_u8_col;
use crate::column::leaf::encode_u64_col;
use crate::column::leaf::encode_u128_col;
use crate::varint::write_svarint;
use crate::varint::write_svarint128;
use crate::varint::write_uvarint;
use crate::varint::write_uvarint128;

/// Decides whether a sequence of `len` elements should use columnar `SoA` encoding.
#[inline]
fn should_columnar(elem: &Column, len: usize) -> bool {
	if len < 2 {
		return false;
	}

	if matches!(elem, Column::U8(_) | Column::I8(_)) {
		return true;
	}

	len >= COLUMNAR_THRESHOLD
}

/// Encodes one root value (row 0) from `col` into `out`.
pub fn encode_root(out: &mut Vec<u8>, col: &Column) {
	let mut cur = ColCursor::for_col(col);
	encode_row(out, col, &mut cur);
}

/// Encodes the next single row from `col`, advancing `cur`.
pub fn encode_row(out: &mut Vec<u8>, col: &Column, cur: &mut ColCursor) {
	match (col, cur) {
		(Column::Empty | Column::Unit(_), ColCursor::Leaf(pos)) => {
			*pos += 1;
		}
		(Column::Bool(v), ColCursor::Leaf(pos)) => {
			out.push(u8::from(v[*pos]));
			*pos += 1;
		}
		(Column::U8(v) | Column::I8(v), ColCursor::Leaf(pos)) => {
			out.push(v[*pos]);
			*pos += 1;
		}
		(Column::Uint { vals, .. }, ColCursor::Leaf(pos)) => {
			write_uvarint(out, vals[*pos]);
			*pos += 1;
		}
		(Column::Int { vals, .. }, ColCursor::Leaf(pos)) => {
			write_svarint(out, vals[*pos]);
			*pos += 1;
		}
		(Column::U128(v), ColCursor::Leaf(pos)) => {
			write_uvarint128(out, v[*pos]);
			*pos += 1;
		}
		(Column::I128(v), ColCursor::Leaf(pos)) => {
			write_svarint128(out, v[*pos]);
			*pos += 1;
		}
		(Column::F32(v), ColCursor::Leaf(pos)) => {
			out.extend_from_slice(&v[*pos].to_le_bytes());
			*pos += 1;
		}
		(Column::F64(v), ColCursor::Leaf(pos)) => {
			out.extend_from_slice(&v[*pos].to_le_bytes());
			*pos += 1;
		}
		(Column::Str(a), ColCursor::Leaf(pos)) => {
			let s = a.get(*pos);
			write_uvarint(out, s.len() as u64);
			out.extend_from_slice(s.as_bytes());
			*pos += 1;
		}
		(Column::StrConst { val, .. }, ColCursor::Leaf(pos)) => {
			write_uvarint(out, val.len() as u64);
			out.extend_from_slice(val.as_bytes());
			*pos += 1;
		}
		(Column::StrDict { dict, indices }, ColCursor::Leaf(pos)) => {
			let s = dict.get(indices[*pos] as usize);
			write_uvarint(out, s.len() as u64);
			out.extend_from_slice(s.as_bytes());
			*pos += 1;
		}
		(Column::Bytes(a), ColCursor::Leaf(pos)) => {
			let b = a.get(*pos);
			write_uvarint(out, b.len() as u64);
			out.extend_from_slice(b);
			*pos += 1;
		}
		(Column::FixedBytes { width, data }, ColCursor::Leaf(pos)) => {
			let start = *pos * *width;
			out.extend_from_slice(&data[start..start + *width]);
			*pos += 1;
		}
		(Column::Option { present, inner }, ColCursor::Option { pos, inner: icur }) => {
			let is_some = present[*pos];
			*pos += 1;
			out.push(u8::from(is_some));
			if is_some {
				encode_row(out, inner, icur);
			}
		}
		(Column::Seq { lens, elem }, ColCursor::Seq { pos, elem: ecur }) => {
			let len = lens[*pos] as usize;
			*pos += 1;
			if len == 0 {
				out.push(0);
			} else if should_columnar(elem, len) {
				write_uvarint(out, ((len as u64) << 1) | 1);
				encode_column(out, elem, ecur, len);
			} else {
				write_uvarint(out, (len as u64) << 1);

				for _ in 0..len {
					encode_row(out, elem, ecur);
				}
			}
		}
		(Column::FixedArray { len, elem }, ColCursor::FixedArray { elem: ecur }) => {
			if let (Column::U8(v) | Column::I8(v), ColCursor::Leaf(pos)) =
				(elem.as_ref(), ecur.as_mut())
			{
				out.extend_from_slice(&v[*pos..*pos + *len]);
				*pos += *len;
			} else {
				for _ in 0..*len {
					encode_row(out, elem, ecur);
				}
			}
		}
		(Column::Tuple { elems, .. }, ColCursor::Tuple(ecurs)) => {
			for (c, cur) in elems.iter().zip(ecurs.iter_mut()) {
				encode_row(out, c, cur);
			}
		}
		(
			Column::Map { lens, keys, values },
			ColCursor::Map {
				pos,
				keys: kcur,
				values: vcur,
			},
		) => {
			let len = lens[*pos] as usize;
			*pos += 1;
			if len == 0 {
				out.push(0);
			} else if len >= COLUMNAR_THRESHOLD {
				write_uvarint(out, ((len as u64) << 1) | 1);
				encode_column(out, keys, kcur, len);
				encode_column(out, values, vcur, len);
			} else {
				write_uvarint(out, (len as u64) << 1);

				for _ in 0..len {
					encode_row(out, keys, kcur);
					encode_row(out, values, vcur);
				}
			}
		}
		(
			Column::Struct(s),
			ColCursor::Struct {
				pos, fields: fcurs, ..
			},
		) => {
			let row_idx = *pos;
			*pos += 1;
			encode_struct_row(out, s, row_idx, fcurs);
		}
		(Column::Enum(e), ColCursor::Enum { pos, variants }) => {
			let slot = e.slots[*pos] as usize;
			*pos += 1;
			encode_enum_row(out, e, slot, variants);
		}
		(Column::Dyn(v), ColCursor::Leaf(pos)) => {
			v[*pos].encode(out);
			*pos += 1;
		}
		_ => {}
	}
}

fn encode_enum_row(
	out: &mut Vec<u8>,
	e: &crate::column::EnumCol,
	slot: usize,
	variants: &mut [VariantCursor],
) {
	write_uvarint(out, slot as u64);
	let var = &e.variants[slot];

	match (&var.payload, &mut variants[slot]) {
		(VariantPayloadCol::Newtype(c), VariantCursor::Newtype(icur)) => {
			encode_row(out, c, icur);
		}
		(VariantPayloadCol::Tuple(cs), VariantCursor::Tuple(icurs)) => {
			for (c, cur) in cs.iter().zip(icurs.iter_mut()) {
				encode_row(out, c, cur);
			}
		}
		(
			VariantPayloadCol::Struct(s),
			VariantCursor::Struct {
				pos: spos,
				fields: fcurs,
				..
			},
		) => {
			let row_idx = *spos;
			*spos += 1;
			encode_struct_row(out, s, row_idx, fcurs);
		}
		_ => {}
	}
}

/// Encodes one struct row with a compact leading bitmask for `has_skips`,
/// `Bool`, and `Option` fields.
fn encode_struct_row(out: &mut Vec<u8>, s: &StructCol, row_idx: usize, fcurs: &mut [ColCursor]) {
	// Count total flag bits without allocating.
	let mut bit_count = 0usize;

	for field in &s.fields {
		if field.present.is_some() {
			bit_count += 1;
		}

		if matches!(field.col, Column::Bool(_) | Column::Option { .. }) {
			bit_count += 1;
		}
	}

	if bit_count > 0 {
		let byte_len = bit_count.div_ceil(8);
		let start = out.len();
		out.resize(start + byte_len, 0);
		let mut bit_idx = 0usize;
		let mut push_bit = |val: bool| {
			if val {
				out[start + (bit_idx >> 3)] |= 1u8 << (bit_idx & 7);
			}

			bit_idx += 1;
		};

		for (field, fcur) in s.fields.iter().zip(fcurs.iter()) {
			let is_present = field.present.as_ref().is_none_or(|p| p[row_idx]);

			if field.present.is_some() {
				push_bit(is_present);
			}

			match (&field.col, fcur) {
				(Column::Bool(v), ColCursor::Leaf(pos)) => {
					push_bit(is_present && v[*pos]);
				}
				(Column::Option { present, .. }, ColCursor::Option { pos, .. }) => {
					push_bit(is_present && present[*pos]);
				}
				_ => {}
			}
		}
	}

	// Write non-absorbed field payloads and advance cursors.
	for (field, fcur) in s.fields.iter().zip(fcurs.iter_mut()) {
		let is_present = field.present.as_ref().is_none_or(|p| p[row_idx]);

		if !is_present {
			continue;
		}

		match (&field.col, fcur) {
			(Column::Bool(_), ColCursor::Leaf(pos)) => {
				*pos += 1;
			}
			(Column::Option { present, inner }, ColCursor::Option { pos, inner: icur }) => {
				let is_some = present[*pos];
				*pos += 1;
				if is_some {
					encode_row(out, inner, icur);
				}
			}
			(col, cur) => encode_row(out, col, cur),
		}
	}
}

/// Encodes `count` consecutive elements from `col` in adaptive columnar mode,
/// advancing `cur`.
pub fn encode_column(out: &mut Vec<u8>, col: &Column, cur: &mut ColCursor, count: usize) {
	if count == 0 {
		return;
	}

	match (col, cur) {
		(Column::Empty | Column::Unit(_), ColCursor::Leaf(pos)) => {
			*pos += count;
		}
		(Column::Bool(v), ColCursor::Leaf(pos)) => {
			encode_bool_col(out, &v[*pos..*pos + count]);
			*pos += count;
		}
		(Column::U8(v) | Column::I8(v), ColCursor::Leaf(pos)) => {
			encode_u8_col(out, &v[*pos..*pos + count]);
			*pos += count;
		}
		(Column::Uint { vals, .. }, ColCursor::Leaf(pos)) => {
			encode_u64_col(out, &vals[*pos..*pos + count]);
			*pos += count;
		}
		(Column::Int { vals, .. }, ColCursor::Leaf(pos)) => {
			encode_i64_col(out, &vals[*pos..*pos + count]);
			*pos += count;
		}
		(Column::U128(v), ColCursor::Leaf(pos)) => {
			encode_u128_col(out, &v[*pos..*pos + count]);
			*pos += count;
		}
		(Column::I128(v), ColCursor::Leaf(pos)) => {
			encode_i128_col(out, &v[*pos..*pos + count]);
			*pos += count;
		}
		(Column::F32(v), ColCursor::Leaf(pos)) => {
			encode_f32_col(out, &v[*pos..*pos + count]);
			*pos += count;
		}
		(Column::F64(v), ColCursor::Leaf(pos)) => {
			encode_f64_col(out, &v[*pos..*pos + count]);
			*pos += count;
		}
		(Column::Str(a), ColCursor::Leaf(pos)) => {
			encode_str_col(out, a, *pos, count);
			*pos += count;
		}
		(Column::StrConst { val, .. }, ColCursor::Leaf(pos)) => {
			let mut p = Vec::with_capacity(val.len() + 5);
			write_uvarint(&mut p, val.len() as u64);
			p.extend_from_slice(val.as_bytes());
			out.push(1); // str_codec::CONST
			write_uvarint(out, p.len() as u64);
			out.extend_from_slice(&p);
			*pos += count;
		}
		(Column::StrDict { dict, indices }, ColCursor::Leaf(pos)) => {
			let mut arena = crate::column::leaf::StrArena::with_capacity(count, count * 8);
			for &idx in &indices[*pos..*pos + count] {
				arena.push(dict.get(idx as usize));
			}

			encode_str_col(out, &arena, 0, count);
			*pos += count;
		}
		(Column::Bytes(a), ColCursor::Leaf(pos)) => {
			encode_bytes_col(out, a, *pos, count);
			*pos += count;
		}
		(Column::FixedBytes { width, data }, ColCursor::Leaf(pos)) => {
			let start = *pos * *width;
			let end = (*pos + count) * *width;
			encode_fixed_bytes_col(out, &data[start..end], *width, count);
			*pos += count;
		}
		(Column::Option { present, inner }, ColCursor::Option { pos, inner: icur }) => {
			let slice = &present[*pos..*pos + count];
			encode_bool_col(out, slice);
			let some_count = slice.iter().filter(|&&b| b).count();
			*pos += count;
			if some_count > 0 {
				encode_column(out, inner, icur, some_count);
			}
		}
		(Column::Seq { lens, elem }, ColCursor::Seq { pos, elem: ecur }) => {
			let slice = &lens[*pos..*pos + count];
			encode_u64_col(out, slice);
			let total: usize = slice.iter().map(|&n| n as usize).sum();
			*pos += count;
			if total > 0 {
				encode_column(out, elem, ecur, total);
			}
		}
		(Column::FixedArray { len, elem }, ColCursor::FixedArray { elem: ecur }) => {
			if *len > 0 {
				encode_column(out, elem, ecur, count * *len);
			}
		}
		(Column::Tuple { elems, .. }, ColCursor::Tuple(ecurs)) => {
			for (c, cur) in elems.iter().zip(ecurs.iter_mut()) {
				encode_column(out, c, cur, count);
			}
		}
		(
			Column::Map { lens, keys, values },
			ColCursor::Map {
				pos,
				keys: kcur,
				values: vcur,
			},
		) => {
			let slice = &lens[*pos..*pos + count];
			encode_u64_col(out, slice);
			let total: usize = slice.iter().map(|&n| n as usize).sum();
			*pos += count;
			if total > 0 {
				encode_column(out, keys, kcur, total);
				encode_column(out, values, vcur, total);
			}
		}
		(
			Column::Struct(s),
			ColCursor::Struct {
				pos, fields: fcurs, ..
			},
		) => {
			encode_struct_column(out, s, *pos, fcurs, count);
			*pos += count;
		}
		(Column::Enum(e), ColCursor::Enum { pos, variants }) => {
			encode_enum_column(out, e, pos, variants, count);
		}
		(Column::Dyn(v), ColCursor::Leaf(pos)) => {
			let mut payload = Vec::new();
			for item in &v[*pos..*pos + count] {
				item.encode(&mut payload);
			}

			out.push(0); // codec = 0 (raw dyn)
			write_uvarint(out, payload.len() as u64);
			out.extend_from_slice(&payload);
			*pos += count;
		}
		_ => {}
	}
}

fn encode_enum_column(
	out: &mut Vec<u8>,
	e: &crate::column::EnumCol,
	pos: &mut usize,
	variants: &mut [VariantCursor],
	count: usize,
) {
	let slot_slice = &e.slots[*pos..*pos + count];
	encode_u64_col(out, slot_slice);
	let mut counts = alloc::vec![0usize; e.variants.len()];

	for &slot in slot_slice {
		counts[slot as usize] += 1;
	}
	*pos += count;

	for ((var, vcur), &vcnt) in e
		.variants
		.iter()
		.zip(variants.iter_mut())
		.zip(counts.iter())
	{
		if vcnt == 0 {
			continue;
		}

		match (&var.payload, vcur) {
			(VariantPayloadCol::Newtype(c), VariantCursor::Newtype(icur)) => {
				encode_column(out, c, icur, vcnt);
			}
			(VariantPayloadCol::Tuple(cs), VariantCursor::Tuple(icurs)) => {
				for (c, cur) in cs.iter().zip(icurs.iter_mut()) {
					encode_column(out, c, cur, vcnt);
				}
			}
			(
				VariantPayloadCol::Struct(s),
				VariantCursor::Struct {
					pos: spos,
					fields: fcurs,
					..
				},
			) => {
				encode_struct_column(out, s, *spos, fcurs, vcnt);
				*spos += vcnt;
			}
			_ => {}
		}
	}
}

/// Encodes `count` struct rows as length-delimited per-field columns.
fn encode_struct_column(
	out: &mut Vec<u8>,
	s: &StructCol,
	start: usize,
	fcurs: &mut [ColCursor],
	count: usize,
) {
	write_uvarint(out, s.fields.len() as u64);

	for (field, fcur) in s.fields.iter().zip(fcurs.iter_mut()) {
		crate::varint::write_len_prefixed(out, |buf| {
			if let Some(pres) = &field.present {
				let slice = &pres[start..start + count];
				encode_bool_col(buf, slice);
				let present_count = slice.iter().filter(|&&b| b).count();
				if present_count > 0 {
					encode_column(buf, &field.col, fcur, present_count);
				}
			} else {
				encode_column(buf, &field.col, fcur, count);
			}
		});
	}
}
