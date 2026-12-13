//! Bounded recursive row-mode and columnar-mode wire decoders into [`Column`].

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use crate::Error;
use crate::Limits;
use crate::Result;
use crate::column::Column;
use crate::column::EnumCol;
use crate::column::FieldCol;
use crate::column::IntKind;
use crate::column::StructCol;
use crate::column::UintKind;
use crate::column::VariantCol;
use crate::column::VariantPayloadCol;
use crate::column::leaf::BytesArena;
use crate::column::leaf::DecodedStr;
use crate::column::leaf::StrArena;
use crate::column::leaf::decode_bool_col;
use crate::column::leaf::decode_bytes_col;
use crate::column::leaf::decode_f32_col;
use crate::column::leaf::decode_f64_col;
use crate::column::leaf::decode_fixed_bytes_col;
use crate::column::leaf::decode_i64_col;
use crate::column::leaf::decode_i128_col;
use crate::column::leaf::decode_str_col_lazy;
use crate::column::leaf::decode_u8_col;
use crate::column::leaf::decode_u64_col;
use crate::column::leaf::decode_u128_col;
use crate::schema::FieldDef;
use crate::schema::ResolvedType;
use crate::schema::SchemaTable;
use crate::schema::TypeDef;
use crate::schema::TypeId;
use crate::schema::VariantDef;
use crate::schema::VariantKind;
use crate::schema::builtin;
use crate::value::DynValue;
use crate::varint::Cursor;

/// Creates an empty [`Column`] container matching `ty` in `table`.
pub fn empty_col_for_type(
	table: &SchemaTable,
	ty: TypeId,
	limits: &Limits,
	depth: usize,
) -> Result<Column> {
	Limits::check("max_depth", depth, limits.max_depth)?;

	match table.resolve(ty)? {
		ResolvedType::Unit => Ok(Column::Unit(0)),
		ResolvedType::Bool => Ok(Column::Bool(Vec::new())),
		ResolvedType::U8 => Ok(Column::U8(Vec::new())),
		ResolvedType::I8 => Ok(Column::I8(Vec::new())),
		ResolvedType::U16 => Ok(Column::Uint {
			kind: UintKind::U16,
			vals: Vec::new(),
		}),
		ResolvedType::U32 => Ok(Column::Uint {
			kind: UintKind::U32,
			vals: Vec::new(),
		}),
		ResolvedType::U64 => Ok(Column::Uint {
			kind: UintKind::U64,
			vals: Vec::new(),
		}),
		ResolvedType::Char => Ok(Column::Uint {
			kind: UintKind::Char,
			vals: Vec::new(),
		}),
		ResolvedType::I16 => Ok(Column::Int {
			kind: IntKind::I16,
			vals: Vec::new(),
		}),
		ResolvedType::I32 => Ok(Column::Int {
			kind: IntKind::I32,
			vals: Vec::new(),
		}),
		ResolvedType::I64 => Ok(Column::Int {
			kind: IntKind::I64,
			vals: Vec::new(),
		}),
		ResolvedType::U128 => Ok(Column::U128(Vec::new())),
		ResolvedType::I128 => Ok(Column::I128(Vec::new())),
		ResolvedType::F32 => Ok(Column::F32(Vec::new())),
		ResolvedType::F64 => Ok(Column::F64(Vec::new())),
		ResolvedType::Str => Ok(Column::Str(StrArena::new())),
		ResolvedType::Bytes => Ok(Column::Bytes(BytesArena::new())),
		ResolvedType::Dyn => Ok(Column::Dyn(Vec::new())),
		ResolvedType::Compound(def) => empty_col_for_compound(table, def, limits, depth),
	}
}

fn empty_col_for_compound(
	table: &SchemaTable,
	def: &TypeDef,
	limits: &Limits,
	depth: usize,
) -> Result<Column> {
	match def {
		TypeDef::FixedBytes(w) => Ok(Column::FixedBytes {
			width: *w as usize,
			data: Vec::new(),
		}),
		TypeDef::Option(inner) => Ok(Column::Option {
			present: Vec::new(),
			inner: Box::new(empty_col_for_type(table, *inner, limits, depth + 1)?),
		}),
		TypeDef::Seq(elem) => Ok(Column::Seq {
			lens: Vec::new(),
			elem: Box::new(empty_col_for_type(table, *elem, limits, depth + 1)?),
		}),
		TypeDef::FixedArray { elem, len } => Ok(Column::FixedArray {
			len: *len as usize,
			elem: Box::new(empty_col_for_type(table, *elem, limits, depth + 1)?),
		}),
		TypeDef::Tuple(elems) => {
			let mut cols = Vec::with_capacity(elems.len());
			for &id in elems {
				cols.push(empty_col_for_type(table, id, limits, depth + 1)?);
			}

			Ok(Column::Tuple {
				rows: 0,
				elems: cols,
			})
		}
		TypeDef::Map { key, value } => Ok(Column::Map {
			lens: Vec::new(),
			keys: Box::new(empty_col_for_type(table, *key, limits, depth + 1)?),
			values: Box::new(empty_col_for_type(table, *value, limits, depth + 1)?),
		}),
		TypeDef::Struct(fields) => Ok(Column::Struct(empty_struct_col(
			table,
			fields,
			limits,
			depth + 1,
		)?)),
		TypeDef::Enum(variants) => Ok(Column::Enum(empty_enum_col(
			table,
			variants,
			limits,
			depth + 1,
		)?)),
	}
}

fn empty_struct_col(
	table: &SchemaTable,
	fields: &[FieldDef],
	limits: &Limits,
	depth: usize,
) -> Result<StructCol> {
	let mut cols = Vec::with_capacity(fields.len());

	for f in fields {
		cols.push(FieldCol {
			name: f.name.clone(),
			present: f.has_skips.then(Vec::new),
			col: empty_col_for_type(table, f.ty, limits, depth)?,
		});
	}

	Ok(StructCol {
		rows: 0,
		fields: cols,
	})
}

fn empty_enum_col(
	table: &SchemaTable,
	variants: &[VariantDef],
	limits: &Limits,
	depth: usize,
) -> Result<EnumCol> {
	let mut out = Vec::with_capacity(variants.len());

	for v in variants {
		let payload = match &v.kind {
			VariantKind::Unit => VariantPayloadCol::Unit(0),
			VariantKind::Newtype(inner) => VariantPayloadCol::Newtype(Box::new(
				empty_col_for_type(table, *inner, limits, depth)?,
			)),
			VariantKind::Tuple(elems) => {
				let mut cols = Vec::with_capacity(elems.len());
				for &id in elems {
					cols.push(empty_col_for_type(table, id, limits, depth)?);
				}

				VariantPayloadCol::Tuple(cols)
			}
			VariantKind::Struct(fields) => {
				VariantPayloadCol::Struct(empty_struct_col(table, fields, limits, depth)?)
			}
		};

		out.push(VariantCol {
			index: v.index,
			name: v.name.clone(),
			payload,
		});
	}

	Ok(EnumCol {
		slots: Vec::new(),
		variants: out,
	})
}

/// Decodes one root value into a 1-row [`Column`].
pub fn decode_root(
	table: &SchemaTable,
	root: TypeId,
	cur: &mut Cursor<'_>,
	limits: &Limits,
) -> Result<Column> {
	let mut col = empty_col_for_type(table, root, limits, 0)?;
	decode_row_into(table, root, cur, &mut col, limits, 0)?;
	Ok(col)
}

/// Decodes a single row of type `ty` from `cur`, appending into `dst`.
pub fn decode_row_into(
	table: &SchemaTable,
	ty: TypeId,
	cur: &mut Cursor<'_>,
	dst: &mut Column,
	limits: &Limits,
	depth: usize,
) -> Result<()> {
	Limits::check("max_depth", depth, limits.max_depth)?;

	match (table.resolve(ty)?, dst) {
		(ResolvedType::Unit, Column::Unit(n)) => *n += 1,
		(ResolvedType::Bool, Column::Bool(v)) => v.push(cur.read_bool()?),
		(ResolvedType::U8, Column::U8(v)) | (ResolvedType::I8, Column::I8(v)) => {
			v.push(cur.read_u8()?);
		}
		(
			ResolvedType::U16 | ResolvedType::U32 | ResolvedType::U64 | ResolvedType::Char,
			Column::Uint { kind, vals },
		) => {
			let raw = cur.read_uvarint()?;
			validate_uint(*kind, raw)?;
			vals.push(raw);
		}
		(ResolvedType::I16 | ResolvedType::I32 | ResolvedType::I64, Column::Int { kind, vals }) => {
			let raw = cur.read_svarint()?;
			validate_int(*kind, raw)?;
			vals.push(raw);
		}
		(ResolvedType::U128, Column::U128(v)) => v.push(cur.read_uvarint128()?),
		(ResolvedType::I128, Column::I128(v)) => v.push(cur.read_svarint128()?),
		(ResolvedType::F32, Column::F32(v)) => v.push(cur.read_f32()?),
		(ResolvedType::F64, Column::F64(v)) => v.push(cur.read_f64()?),
		(ResolvedType::Str, dst)
			if matches!(
				dst,
				Column::Str(_) | Column::StrConst { .. } | Column::StrDict { .. }
			) =>
		{
			let s = cur.read_str(limits.max_string_bytes)?;
			materialize_str_col(dst).push(s);
		}
		(ResolvedType::Bytes, Column::Bytes(a)) => {
			a.push(cur.read_bytes(limits.max_string_bytes)?);
		}
		(ResolvedType::Dyn, Column::Dyn(v)) => v.push(DynValue::decode(cur, limits, depth + 1)?),
		(ResolvedType::Compound(def), dst) => {
			decode_compound_row_into(table, def, cur, dst, limits, depth)?;
		}
		_ => {
			return Err(Error::TypeMismatch {
				expected: "matching column type",
				actual: "mismatched column container",
			});
		}
	}

	Ok(())
}

fn validate_uint(kind: UintKind, raw: u64) -> Result<()> {
	match kind {
		UintKind::U16 if raw > u64::from(u16::MAX) => Err(Error::InvalidVarint),

		UintKind::U32 if raw > u64::from(u32::MAX) => Err(Error::InvalidVarint),
		UintKind::Char => {
			let code = u32::try_from(raw).map_err(|_| Error::InvalidVarint)?;
			char::from_u32(code).ok_or(Error::InvalidChar(code))?;
			Ok(())
		}
		_ => Ok(()),
	}
}

fn validate_int(kind: IntKind, raw: i64) -> Result<()> {
	match kind {
		IntKind::I16 if raw < i64::from(i16::MIN) || raw > i64::from(i16::MAX) => {
			Err(Error::InvalidVarint)
		}

		IntKind::I32 if raw < i64::from(i32::MIN) || raw > i64::from(i32::MAX) => {
			Err(Error::InvalidVarint)
		}

		_ => Ok(()),
	}
}

fn decode_compound_row_into(
	table: &SchemaTable,
	def: &TypeDef,
	cur: &mut Cursor<'_>,
	dst: &mut Column,
	limits: &Limits,
	depth: usize,
) -> Result<()> {
	match (def, dst) {
		(TypeDef::FixedBytes(w), Column::FixedBytes { data, .. }) => {
			data.extend_from_slice(cur.read_slice(*w as usize)?);
		}
		(TypeDef::Option(inner_ty), Column::Option { present, inner }) => {
			let is_some = cur.read_bool()?;
			present.push(is_some);
			if is_some {
				decode_row_into(table, *inner_ty, cur, inner, limits, depth + 1)?;
			}
		}
		(TypeDef::Seq(elem_ty), Column::Seq { lens, elem }) => {
			let header = cur.read_uvarint()?;
			if header == 0 {
				lens.push(0);
			} else {
				let is_columnar = (header & 1) != 0;
				let len = usize::try_from(header >> 1).map_err(|_| Error::InvalidVarint)?;
				Limits::check("max_elements", len, limits.max_elements)?;
				lens.push(len as u64);

				if is_columnar {
					decode_column_into(table, *elem_ty, cur, len, elem, limits, depth + 1)?;
				} else {
					for _ in 0..len {
						decode_row_into(table, *elem_ty, cur, elem, limits, depth + 1)?;
					}
				}
			}
		}
		(TypeDef::FixedArray { elem: elem_ty, len }, Column::FixedArray { elem, .. }) => {
			let k = *len as usize;
			if *elem_ty == builtin::U8 || *elem_ty == builtin::I8 {
				let slice = cur.read_slice(k)?;

				match elem.as_mut() {
					Column::U8(v) | Column::I8(v) => v.extend_from_slice(slice),
					_ => {}
				}
			} else {
				for _ in 0..k {
					decode_row_into(table, *elem_ty, cur, elem, limits, depth + 1)?;
				}
			}
		}
		(TypeDef::Tuple(elem_tys), Column::Tuple { rows, elems }) => {
			for (&ety, ecol) in elem_tys.iter().zip(elems.iter_mut()) {
				decode_row_into(table, ety, cur, ecol, limits, depth + 1)?;
			}
			*rows += 1;
		}

		(
			TypeDef::Map {
				key: key_ty,
				value: val_ty,
			},
			Column::Map { lens, keys, values },
		) => {
			let header = cur.read_uvarint()?;
			if header == 0 {
				lens.push(0);
			} else {
				let is_columnar = (header & 1) != 0;
				let len = usize::try_from(header >> 1).map_err(|_| Error::InvalidVarint)?;
				Limits::check("max_elements", len, limits.max_elements)?;
				lens.push(len as u64);

				if is_columnar {
					decode_column_into(table, *key_ty, cur, len, keys, limits, depth + 1)?;

					decode_column_into(table, *val_ty, cur, len, values, limits, depth + 1)?;
				} else {
					for _ in 0..len {
						decode_row_into(table, *key_ty, cur, keys, limits, depth + 1)?;
						decode_row_into(table, *val_ty, cur, values, limits, depth + 1)?;
					}
				}
			}
		}
		(TypeDef::Struct(fields), Column::Struct(s)) => {
			decode_struct_row_into(table, fields, cur, s, limits, depth + 1)?;
		}
		(TypeDef::Enum(variants), Column::Enum(e)) => {
			let slot = cur.read_usize()?;
			let var_def = variants.get(slot).ok_or(Error::IndexOutOfBounds {
				what: "enum_variant",
				index: slot as u64,
				len: variants.len(),
			})?;
			e.slots.push(slot as u64);
			match (&var_def.kind, &mut e.variants[slot].payload) {
				(VariantKind::Unit, VariantPayloadCol::Unit(n)) => *n += 1,
				(VariantKind::Newtype(inner_ty), VariantPayloadCol::Newtype(col)) => {
					decode_row_into(table, *inner_ty, cur, col, limits, depth + 1)?;
				}
				(VariantKind::Tuple(elem_tys), VariantPayloadCol::Tuple(cols)) => {
					for (&ety, col) in elem_tys.iter().zip(cols.iter_mut()) {
						decode_row_into(table, ety, cur, col, limits, depth + 1)?;
					}
				}
				(VariantKind::Struct(fields), VariantPayloadCol::Struct(s)) => {
					decode_struct_row_into(table, fields, cur, s, limits, depth + 1)?;
				}
				_ => {}
			}
		}
		_ => {}
	}

	Ok(())
}

fn decode_struct_row_into(
	table: &SchemaTable,
	fields: &[FieldDef],
	cur: &mut Cursor<'_>,
	dst: &mut StructCol,
	limits: &Limits,
	depth: usize,
) -> Result<()> {
	let mut bit_count = 0usize;

	for f in fields {
		if f.has_skips {
			bit_count += 1;
		}

		if table.is_bool(f.ty) || table.option_inner(f.ty).is_some() {
			bit_count += 1;
		}
	}

	let mask_bytes = cur.read_slice(bit_count.div_ceil(8))?;
	let mut bit_idx = 0usize;
	let mut next_bit = || {
		let b = ((mask_bytes[bit_idx >> 3] >> (bit_idx & 7)) & 1) != 0;
		bit_idx += 1;
		b
	};

	for (fdef, fcol) in fields.iter().zip(dst.fields.iter_mut()) {
		let present = if fdef.has_skips { next_bit() } else { true };
		let absorbed = if table.is_bool(fdef.ty) || table.option_inner(fdef.ty).is_some() {
			Some(next_bit())
		} else {
			None
		};

		if let Some(pres_vec) = &mut fcol.present {
			pres_vec.push(present);
		}

		if !present {
			continue;
		}

		if let Some(flag_val) = absorbed {
			if let Column::Bool(v) = &mut fcol.col {
				v.push(flag_val);
			} else if let (Some(inner_ty), Column::Option { present: op, inner }) =
				(table.option_inner(fdef.ty), &mut fcol.col)
			{
				op.push(flag_val);

				if flag_val {
					decode_row_into(table, inner_ty, cur, inner, limits, depth)?;
				}
			}
		} else {
			decode_row_into(table, fdef.ty, cur, &mut fcol.col, limits, depth)?;
		}
	}

	dst.rows += 1;
	Ok(())
}

/// Decodes `count` elements in adaptive columnar mode from `cur`, appending into `dst`.
pub fn decode_column_into(
	table: &SchemaTable,
	ty: TypeId,
	cur: &mut Cursor<'_>,
	count: usize,
	dst: &mut Column,
	limits: &Limits,
	depth: usize,
) -> Result<()> {
	Limits::check("max_depth", depth, limits.max_depth)?;
	Limits::check("max_elements", count, limits.max_elements)?;

	if count == 0 {
		return Ok(());
	}

	match (table.resolve(ty)?, dst) {
		(ResolvedType::Unit, Column::Unit(n)) => *n += count,
		(ResolvedType::Bool, Column::Bool(v)) => {
			let decoded = decode_bool_col(cur, count, limits)?;
			if v.is_empty() {
				*v = decoded;
			} else {
				v.extend(decoded);
			}
		}
		(ResolvedType::U8, Column::U8(v)) | (ResolvedType::I8, Column::I8(v)) => {
			let decoded = decode_u8_col(cur, count, limits)?;
			if v.is_empty() {
				*v = decoded;
			} else {
				v.extend(decoded);
			}
		}
		(
			ResolvedType::U16 | ResolvedType::U32 | ResolvedType::U64 | ResolvedType::Char,
			Column::Uint { kind, vals },
		) => {
			let decoded = decode_u64_col(cur, count, limits)?;
			if *kind != UintKind::U64 {
				for &raw in &decoded {
					validate_uint(*kind, raw)?;
				}
			}
			if vals.is_empty() {
				*vals = decoded;
			} else {
				vals.extend(decoded);
			}
		}
		(ResolvedType::I16 | ResolvedType::I32 | ResolvedType::I64, Column::Int { kind, vals }) => {
			let decoded = decode_i64_col(cur, count, limits)?;
			if *kind != IntKind::I64 {
				for &raw in &decoded {
					validate_int(*kind, raw)?;
				}
			}
			if vals.is_empty() {
				*vals = decoded;
			} else {
				vals.extend(decoded);
			}
		}
		(ResolvedType::U128, Column::U128(v)) => {
			let decoded = decode_u128_col(cur, count, limits)?;
			if v.is_empty() {
				*v = decoded;
			} else {
				v.extend(decoded);
			}
		}
		(ResolvedType::I128, Column::I128(v)) => {
			let decoded = decode_i128_col(cur, count, limits)?;
			if v.is_empty() {
				*v = decoded;
			} else {
				v.extend(decoded);
			}
		}
		(ResolvedType::F32, Column::F32(v)) => {
			let decoded = decode_f32_col(cur, count, limits)?;
			if v.is_empty() {
				*v = decoded;
			} else {
				v.extend(decoded);
			}
		}
		(ResolvedType::F64, Column::F64(v)) => {
			let decoded = decode_f64_col(cur, count, limits)?;
			if v.is_empty() {
				*v = decoded;
			} else {
				v.extend(decoded);
			}
		}
		(ResolvedType::Str, dst)
			if matches!(
				dst,
				Column::Str(_) | Column::StrConst { .. } | Column::StrDict { .. }
			) =>
		{
			decode_str_into_column(cur, count, dst, limits)?;
		}
		(ResolvedType::Bytes, Column::Bytes(a)) => {
			let decoded = decode_bytes_col(cur, count, limits)?;
			if a.is_empty() {
				*a = decoded;
			} else {
				let base = a.data.len();
				a.data.extend_from_slice(&decoded.data);

				for &off in &decoded.offsets[1..] {
					a.offsets.push(base + off);
				}
			}
		}
		(ResolvedType::Dyn, Column::Dyn(v)) => {
			let codec = cur.read_u8()?;
			if codec != 0 {
				return Err(Error::InvalidCodec { kind: "dyn", codec });
			}

			let byte_len = cur.read_usize()?;
			Limits::check(
				"max_uncompressed_bytes",
				byte_len,
				limits.max_uncompressed_bytes,
			)?;
			let mut p = Cursor::new(cur.read_slice(byte_len)?);
			for _ in 0..count {
				v.push(DynValue::decode(&mut p, limits, depth + 1)?);
			}

			p.finish()?;
		}
		(ResolvedType::Compound(def), dst) => {
			decode_compound_column_into(table, def, cur, count, dst, limits, depth)?;
		}
		_ => {
			return Err(Error::TypeMismatch {
				expected: "matching column type",
				actual: "mismatched column container",
			});
		}
	}

	Ok(())
}

fn decode_compound_column_into(
	table: &SchemaTable,
	def: &TypeDef,
	cur: &mut Cursor<'_>,
	count: usize,
	dst: &mut Column,
	limits: &Limits,
	depth: usize,
) -> Result<()> {
	match (def, dst) {
		(TypeDef::FixedBytes(w), Column::FixedBytes { data, .. }) => {
			let decoded = decode_fixed_bytes_col(cur, *w as usize, count, limits)?;
			if data.is_empty() {
				*data = decoded;
			} else {
				data.extend(decoded);
			}
		}
		(TypeDef::Option(inner_ty), Column::Option { present, inner }) => {
			let bits = decode_bool_col(cur, count, limits)?;
			let some_count = bits.iter().filter(|&&b| b).count();
			if present.is_empty() {
				*present = bits;
			} else {
				present.extend(bits);
			}
			if some_count > 0 {
				decode_column_into(table, *inner_ty, cur, some_count, inner, limits, depth + 1)?;
			}
		}
		(TypeDef::Seq(elem_ty), Column::Seq { lens, elem }) => {
			let decoded_lens = decode_u64_col(cur, count, limits)?;
			let mut total = 0usize;
			for &l in &decoded_lens {
				let l_us = usize::try_from(l).map_err(|_| Error::InvalidVarint)?;
				total = total.checked_add(l_us).ok_or(Error::InvalidVarint)?;
				Limits::check("max_elements", total, limits.max_elements)?;
			}
			if lens.is_empty() {
				*lens = decoded_lens;
			} else {
				lens.extend(decoded_lens);
			}
			if total > 0 {
				decode_column_into(table, *elem_ty, cur, total, elem, limits, depth + 1)?;
			}
		}
		(TypeDef::FixedArray { elem: elem_ty, len }, Column::FixedArray { elem, .. }) => {
			let k = *len as usize;
			let total = count.checked_mul(k).ok_or(Error::InvalidVarint)?;
			Limits::check("max_elements", total, limits.max_elements)?;
			if total > 0 {
				decode_column_into(table, *elem_ty, cur, total, elem, limits, depth + 1)?;
			}
		}
		(TypeDef::Tuple(elem_tys), Column::Tuple { rows, elems }) => {
			for (&ety, ecol) in elem_tys.iter().zip(elems.iter_mut()) {
				decode_column_into(table, ety, cur, count, ecol, limits, depth + 1)?;
			}
			*rows += count;
		}

		(
			TypeDef::Map {
				key: key_ty,
				value: val_ty,
			},
			Column::Map { lens, keys, values },
		) => {
			let decoded_lens = decode_u64_col(cur, count, limits)?;
			let mut total = 0usize;
			for &l in &decoded_lens {
				let l_us = usize::try_from(l).map_err(|_| Error::InvalidVarint)?;
				total = total.checked_add(l_us).ok_or(Error::InvalidVarint)?;
				Limits::check("max_elements", total, limits.max_elements)?;
			}
			if lens.is_empty() {
				*lens = decoded_lens;
			} else {
				lens.extend(decoded_lens);
			}
			if total > 0 {
				decode_column_into(table, *key_ty, cur, total, keys, limits, depth + 1)?;
				decode_column_into(table, *val_ty, cur, total, values, limits, depth + 1)?;
			}
		}
		(TypeDef::Struct(fields), Column::Struct(s)) => {
			decode_struct_column_into(table, fields, cur, count, s, limits, depth + 1)?;
		}
		(TypeDef::Enum(variants), Column::Enum(e)) => {
			let slots = decode_u64_col(cur, count, limits)?;
			let mut counts = vec![0usize; variants.len()];
			for &slot in &slots {
				let idx = slot as usize;

				if idx >= variants.len() {
					return Err(Error::IndexOutOfBounds {
						what: "enum_variant",
						index: slot,
						len: variants.len(),
					});
				}

				counts[idx] += 1;
			}
			if e.slots.is_empty() {
				e.slots = slots;
			} else {
				e.slots.extend(slots);
			}
			for ((vdef, vcol), &vcnt) in variants
				.iter()
				.zip(e.variants.iter_mut())
				.zip(counts.iter())
			{
				if vcnt == 0 {
					continue;
				}

				match (&vdef.kind, &mut vcol.payload) {
					(VariantKind::Unit, VariantPayloadCol::Unit(n)) => *n += vcnt,
					(VariantKind::Newtype(inner_ty), VariantPayloadCol::Newtype(col)) => {
						decode_column_into(table, *inner_ty, cur, vcnt, col, limits, depth + 1)?;
					}
					(VariantKind::Tuple(elem_tys), VariantPayloadCol::Tuple(cols)) => {
						for (&ety, col) in elem_tys.iter().zip(cols.iter_mut()) {
							decode_column_into(table, ety, cur, vcnt, col, limits, depth + 1)?;
						}
					}
					(VariantKind::Struct(fields), VariantPayloadCol::Struct(s)) => {
						decode_struct_column_into(table, fields, cur, vcnt, s, limits, depth + 1)?;
					}
					_ => {}
				}
			}
		}
		_ => {}
	}

	Ok(())
}

/// Converts a lazy string column (`StrConst` or `StrDict`) into a flat [`StrArena`]
/// in place when appending mixed chunks, and returns a mutable reference to it.
fn materialize_str_col(dst: &mut Column) -> &mut StrArena {
	if !matches!(dst, Column::Str(_)) {
		let prev = core::mem::replace(dst, Column::Str(StrArena::new()));

		let arena = match prev {
			Column::StrConst { val, count } => {
				let mut a = StrArena::with_capacity(count, val.len() * count);
				for _ in 0..count {
					a.push(&val);
				}

				a
			}
			Column::StrDict { dict, indices } => {
				let mut a = StrArena::with_capacity(indices.len(), indices.len() * 8);
				for idx in indices {
					a.push(dict.get(idx as usize));
				}

				a
			}
			_ => StrArena::new(),
		};
		*dst = Column::Str(arena);
	}

	match dst {
		Column::Str(a) => a,
		_ => unreachable!(),
	}
}

/// Decodes `count` strings into `dst`, keeping `CONST` and `DICT` unmaterialized
/// when `dst` is currently empty.
fn decode_str_into_column(
	cur: &mut Cursor<'_>,
	count: usize,
	dst: &mut Column,
	limits: &Limits,
) -> Result<()> {
	let decoded = decode_str_col_lazy(cur, count, limits)?;

	if matches!(dst, Column::Str(a) if a.is_empty()) {
		*dst = match decoded {
			DecodedStr::Flat(arena) => Column::Str(arena),
			DecodedStr::Const { val, count } => Column::StrConst { val, count },
			DecodedStr::Dict { dict, indices } => Column::StrDict { dict, indices },
		};

		return Ok(());
	}

	let a = materialize_str_col(dst);

	match decoded {
		DecodedStr::Flat(flat) => {
			let base = a.data.len();
			a.data.push_str(&flat.data);
			for &off in &flat.offsets[1..] {
				a.offsets.push(base + off);
			}
		}
		DecodedStr::Const { val, count } => {
			a.data.reserve(val.len() * count);
			a.offsets.reserve(count);
			for _ in 0..count {
				a.push(&val);
			}
		}
		DecodedStr::Dict { dict, indices } => {
			a.offsets.reserve(indices.len());
			for idx in indices {
				a.push(dict.get(idx as usize));
			}
		}
	}

	Ok(())
}

/// Decodes `count` struct rows from length-delimited per-field columns.
///
/// Any trailing fields beyond `fields.len()` are skipped in O(1) for forward
/// compatibility when an older reader decodes a newer schema's columnar block.
fn decode_struct_column_into(
	table: &SchemaTable,
	fields: &[FieldDef],
	cur: &mut Cursor<'_>,
	count: usize,
	dst: &mut StructCol,
	limits: &Limits,
	depth: usize,
) -> Result<()> {
	let wire_fields = cur.read_usize()?;
	Limits::check("max_fields", wire_fields, limits.max_fields)?;

	for idx in 0..wire_fields {
		let field_byte_len = cur.read_usize()?;
		Limits::check(
			"max_uncompressed_bytes",
			field_byte_len,
			limits.max_uncompressed_bytes,
		)?;
		let slice = cur.read_slice(field_byte_len)?;

		if idx >= fields.len() {
			// Forward compatibility: O(1) skip of trailing unknown field column.
			continue;
		}

		let fdef = &fields[idx];
		let fcol = &mut dst.fields[idx];
		let mut fcur = Cursor::new(slice);

		if let Some(pres) = &mut fcol.present {
			let bits = decode_bool_col(&mut fcur, count, limits)?;
			let present_count = bits.iter().filter(|&&b| b).count();

			if pres.is_empty() {
				*pres = bits;
			} else {
				pres.extend(bits);
			}

			if present_count > 0 {
				decode_column_into(
					table,
					fdef.ty,
					&mut fcur,
					present_count,
					&mut fcol.col,
					limits,
					depth,
				)?;
			}
		} else {
			decode_column_into(
				table,
				fdef.ty,
				&mut fcur,
				count,
				&mut fcol.col,
				limits,
				depth,
			)?;
		}

		fcur.finish()?;
	}

	// If the wire payload had fewer fields than the local schema (backward compat),
	// mark missing trailing skippable or Option fields as absent/None.
	for idx in wire_fields..fields.len() {
		if let Some(pres) = &mut dst.fields[idx].present {
			pres.resize(pres.len() + count, false);
		} else if let Column::Option { present, .. } = &mut dst.fields[idx].col {
			present.resize(present.len() + count, false);
		}
	}

	dst.rows += count;
	Ok(())
}
