//! Columnar in-memory representation (`Column`) and recursive encoder/decoder.
//!
//! Any Rust value tree serializes into a `Column` (flat contiguous typed arenas
//! with zero per-string or per-field heap AST nodes), extracts its canonical
//! `SchemaTable`, and encodes either in compact row mode (for single values /
//! small lists) or adaptive columnar `SoA` mode (for sequences of 4+ elements).

pub mod decode;
pub mod encode;
pub mod leaf;

use alloc::borrow::Cow;
use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use crate::schema::FieldDef;
use crate::schema::SchemaTable;
use crate::schema::TypeDef;
use crate::schema::TypeId;
use crate::schema::VariantDef;
use crate::schema::VariantKind;
use crate::schema::builtin;
use crate::value::DynValue;

use self::leaf::BytesArena;
use self::leaf::StrArena;

/// Sequence length threshold at which `Seq` automatically switches from compact
/// row mode to adaptive columnar Struct-of-Arrays mode.
pub const COLUMNAR_THRESHOLD: usize = 4;

/// Integer sub-width tag for unsigned integer columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UintKind {
	U16,
	U32,
	U64,
	Char,
}

impl UintKind {
	pub(crate) const fn type_id(self) -> TypeId {
		match self {
			Self::U16 => builtin::U16,
			Self::U32 => builtin::U32,
			Self::U64 => builtin::U64,
			Self::Char => builtin::CHAR,
		}
	}
}

/// Integer sub-width tag for signed integer columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntKind {
	I16,
	I32,
	I64,
}

impl IntKind {
	pub(crate) const fn type_id(self) -> TypeId {
		match self {
			Self::I16 => builtin::I16,
			Self::I32 => builtin::I32,
			Self::I64 => builtin::I64,
		}
	}
}

/// One field column inside a [`StructCol`].
#[derive(Clone, Debug)]
pub struct FieldCol {
	/// Wire field name.
	pub name: Cow<'static, str>,
	/// Optional presence flags when `skip_serializing_if` omitted this field on some rows.
	pub present: Option<Vec<bool>>,
	/// Column of present field values.
	pub col: Column,
}

/// Columnar storage for a struct type.
#[derive(Clone, Debug)]
pub struct StructCol {
	/// Number of struct rows stored.
	pub rows: usize,
	/// One [`FieldCol`] per struct field in declaration order.
	pub fields: Vec<FieldCol>,
}

/// Payload columns for one enum variant.
#[derive(Clone, Debug)]
pub enum VariantPayloadCol {
	Unit(usize),
	Newtype(Box<Column>),
	Tuple(Vec<Column>),
	Struct(StructCol),
}

/// One variant slot inside an [`EnumCol`].
#[derive(Clone, Debug)]
pub struct VariantCol {
	/// Rust/serde variant discriminant index.
	pub index: u32,
	/// Variant wire name.
	pub name: Cow<'static, str>,
	/// Payload column(s) for rows that took this variant.
	pub payload: VariantPayloadCol,
}

/// Columnar storage for an arbitrary Rust ADT enum.
#[derive(Clone, Debug)]
pub struct EnumCol {
	/// Variant slot index (`0..variants.len()`) for each row.
	pub slots: Vec<u64>,
	/// Per-variant payload columns.
	pub variants: Vec<VariantCol>,
}

/// Flat columnar accumulator and decoded value container for all LKW types.
#[derive(Clone, Debug)]
pub enum Column {
	/// Uninitialized slot (e.g. empty `Vec` element or all-`None` `Option` inner).
	Empty,
	/// `()` unit values.
	Unit(usize),
	Bool(Vec<bool>),
	U8(Vec<u8>),
	I8(Vec<u8>),
	Uint {
		kind: UintKind,
		vals: Vec<u64>,
	},
	Int {
		kind: IntKind,
		vals: Vec<i64>,
	},
	U128(Vec<u128>),
	I128(Vec<i128>),
	F32(Vec<f32>),
	F64(Vec<f64>),
	Str(StrArena),
	/// Decoded constant string column (avoids materializing `count` copies).
	StrConst {
		val: String,
		count: usize,
	},
	/// Decoded dictionary string column (avoids copying strings out of `dict`).
	StrDict {
		dict: StrArena,
		indices: Vec<u32>,
	},
	Bytes(BytesArena),
	FixedBytes {
		width: usize,
		data: Vec<u8>,
	},
	Option {
		present: Vec<bool>,
		inner: Box<Self>,
	},
	Seq {
		lens: Vec<u64>,
		elem: Box<Self>,
	},
	FixedArray {
		len: usize,
		elem: Box<Self>,
	},
	Tuple {
		rows: usize,
		elems: Vec<Self>,
	},
	Map {
		lens: Vec<u64>,
		keys: Box<Self>,
		values: Box<Self>,
	},
	Struct(StructCol),
	Enum(EnumCol),
	Dyn(Vec<DynValue>),
}

impl Column {
	/// Number of rows/elements stored in this column.
	#[must_use]
	pub fn len(&self) -> usize {
		match self {
			Self::Empty => 0,
			Self::Unit(n) | Self::StrConst { count: n, .. } => *n,
			Self::Bool(v) => v.len(),
			Self::U8(v) | Self::I8(v) => v.len(),
			Self::Uint { vals, .. } => vals.len(),
			Self::Int { vals, .. } => vals.len(),
			Self::U128(v) => v.len(),
			Self::I128(v) => v.len(),
			Self::F32(v) => v.len(),
			Self::F64(v) => v.len(),
			Self::Str(a) => a.len(),
			Self::StrDict { indices, .. } => indices.len(),
			Self::Bytes(a) => a.len(),
			Self::FixedBytes { width, data } => data.len().checked_div(*width).unwrap_or(0),
			Self::Option { present, .. } => present.len(),
			Self::Seq { lens, .. } | Self::Map { lens, .. } => lens.len(),
			Self::FixedArray { len, elem } => elem.len().checked_div(*len).unwrap_or(0),
			Self::Tuple { rows, .. } => *rows,
			Self::Struct(s) => s.rows,
			Self::Enum(e) => e.slots.len(),
			Self::Dyn(v) => v.len(),
		}
	}

	/// Whether the column has zero rows.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.len() == 0
	}

	/// Registers this column's type structure in `table` and returns its [`TypeId`].
	pub fn infer_type(&self, table: &mut SchemaTable) -> TypeId {
		match self {
			Self::Empty | Self::Unit(_) => builtin::UNIT,
			Self::Bool(_) => builtin::BOOL,
			Self::U8(_) => builtin::U8,
			Self::I8(_) => builtin::I8,
			Self::Uint { kind, .. } => kind.type_id(),
			Self::Int { kind, .. } => kind.type_id(),
			Self::U128(_) => builtin::U128,
			Self::I128(_) => builtin::I128,
			Self::F32(_) => builtin::F32,
			Self::F64(_) => builtin::F64,
			Self::Str(_) | Self::StrConst { .. } | Self::StrDict { .. } => builtin::STR,
			Self::Bytes(_) => builtin::BYTES,
			Self::FixedBytes { width, .. } => table.intern(TypeDef::FixedBytes(*width as u32)),
			Self::Option { inner, .. } => {
				let id = inner.infer_type(table);
				table.intern(TypeDef::Option(id))
			}
			Self::Seq { elem, .. } => {
				let id = elem.infer_type(table);
				table.intern(TypeDef::Seq(id))
			}
			Self::FixedArray { len, elem } => {
				let id = elem.infer_type(table);
				table.intern(TypeDef::FixedArray {
					elem: id,
					len: *len as u32,
				})
			}
			Self::Tuple { elems, .. } => {
				let ids = elems.iter().map(|e| e.infer_type(table)).collect();
				table.intern(TypeDef::Tuple(ids))
			}
			Self::Map { keys, values, .. } => {
				let k = keys.infer_type(table);
				let v = values.infer_type(table);
				table.intern(TypeDef::Map { key: k, value: v })
			}
			Self::Struct(s) => {
				let fields = infer_struct_fields(s, table);
				table.intern(TypeDef::Struct(fields))
			}
			Self::Enum(e) => {
				let variants = e
					.variants
					.iter()
					.map(|v| {
						let kind = match &v.payload {
							VariantPayloadCol::Unit(_) => VariantKind::Unit,
							VariantPayloadCol::Newtype(inner) => {
								VariantKind::Newtype(inner.infer_type(table))
							}
							VariantPayloadCol::Tuple(elems) => VariantKind::Tuple(
								elems.iter().map(|c| c.infer_type(table)).collect(),
							),
							VariantPayloadCol::Struct(s) => {
								VariantKind::Struct(infer_struct_fields(s, table))
							}
						};

						VariantDef {
							index: v.index,
							name: v.name.clone(),
							kind,
						}
					})
					.collect();
				table.intern(TypeDef::Enum(variants))
			}
			Self::Dyn(_) => builtin::DYN,
		}
	}

	/// Promotes a typed column into `Column::Dyn` when heterogeneous values appear
	/// inside a single sequence (e.g., `Vec<serde_json::Value>` or untagged enums).
	pub fn promote_to_dyn(&mut self) {
		if matches!(self, Self::Dyn(_)) {
			return;
		}

		let n = self.len();
		let mut cursor = ColCursor::for_col(self);
		let mut out = Vec::with_capacity(n);

		for _ in 0..n {
			out.push(extract_dyn_row(self, &mut cursor));
		}
		*self = Self::Dyn(out);
	}
}

fn infer_struct_fields(s: &StructCol, table: &mut SchemaTable) -> Vec<FieldDef> {
	s.fields
		.iter()
		.map(|f| FieldDef {
			name: f.name.clone(),
			ty: f.col.infer_type(table),
			has_skips: f.present.is_some(),
		})
		.collect()
}

/// Forward-only sequential cursor tree matching a [`Column`] structure.
///
/// Enables O(1)-amortized sequential traversal across nested `Option`, `Seq`,
/// `Map`, `Struct`, and `Enum` columns without random-access index tables.
#[derive(Clone, Debug)]
pub enum ColCursor {
	Leaf(usize),
	Option {
		pos: usize,
		inner: Box<Self>,
	},
	Seq {
		pos: usize,
		elem: Box<Self>,
	},
	FixedArray {
		elem: Box<Self>,
	},
	Tuple(Vec<Self>),
	Map {
		pos: usize,
		keys: Box<Self>,
		values: Box<Self>,
	},
	Struct {
		pos: usize,
		fields: Vec<Self>,
		fast_fields_ptr: usize,
	},
	Enum {
		pos: usize,
		variants: Vec<VariantCursor>,
	},
}

/// Cursor for a single enum variant's payload.
#[derive(Clone, Debug)]
pub enum VariantCursor {
	Unit,
	Newtype(Box<ColCursor>),
	Tuple(Vec<ColCursor>),
	Struct {
		pos: usize,
		fields: Vec<ColCursor>,
		fast_fields_ptr: usize,
	},
}

impl ColCursor {
	/// Builds a fresh cursor at row 0 matching `col`.
	#[must_use]
	pub fn for_col(col: &Column) -> Self {
		match col {
			Column::Option { inner, .. } => Self::Option {
				pos: 0,
				inner: Box::new(Self::for_col(inner)),
			},
			Column::Seq { elem, .. } => Self::Seq {
				pos: 0,
				elem: Box::new(Self::for_col(elem)),
			},
			Column::FixedArray { elem, .. } => Self::FixedArray {
				elem: Box::new(Self::for_col(elem)),
			},
			Column::Tuple { elems, .. } => Self::Tuple(elems.iter().map(Self::for_col).collect()),
			Column::Map { keys, values, .. } => Self::Map {
				pos: 0,
				keys: Box::new(Self::for_col(keys)),
				values: Box::new(Self::for_col(values)),
			},
			Column::Struct(s) => Self::Struct {
				pos: 0,
				fields: s.fields.iter().map(|f| Self::for_col(&f.col)).collect(),
				fast_fields_ptr: 0,
			},
			Column::Enum(e) => Self::Enum {
				pos: 0,
				variants: e
					.variants
					.iter()
					.map(|v| match &v.payload {
						VariantPayloadCol::Unit(_) => VariantCursor::Unit,
						VariantPayloadCol::Newtype(c) => {
							VariantCursor::Newtype(Box::new(Self::for_col(c)))
						}
						VariantPayloadCol::Tuple(cs) => {
							VariantCursor::Tuple(cs.iter().map(Self::for_col).collect())
						}
						VariantPayloadCol::Struct(s) => VariantCursor::Struct {
							pos: 0,
							fields: s.fields.iter().map(|f| Self::for_col(&f.col)).collect(),
							fast_fields_ptr: 0,
						},
					})
					.collect(),
			},

			_ => Self::Leaf(0),
		}
	}
}

/// Extracts the next row from `col` as a [`DynValue`], advancing `cur`.
pub fn extract_dyn_row(col: &Column, cur: &mut ColCursor) -> DynValue {
	let bump = |pos: &mut usize| {
		let i = *pos;
		*pos += 1;
		i
	};

	match (col, cur) {
		(Column::Empty | Column::Unit(_), ColCursor::Leaf(pos)) => {
			bump(pos);
			DynValue::Null
		}
		(Column::Bool(v), ColCursor::Leaf(pos)) => DynValue::Bool(v[bump(pos)]),
		(Column::U8(v), ColCursor::Leaf(pos)) => DynValue::U64(u64::from(v[bump(pos)])),
		(Column::I8(v), ColCursor::Leaf(pos)) => DynValue::I64(i64::from(v[bump(pos)] as i8)),
		(Column::Uint { kind, vals }, ColCursor::Leaf(pos)) => {
			let raw = vals[bump(pos)];
			if *kind == UintKind::Char {
				DynValue::Char(char::from_u32(raw as u32).unwrap_or('\0'))
			} else {
				DynValue::U64(raw)
			}
		}
		(Column::Int { vals, .. }, ColCursor::Leaf(pos)) => DynValue::I64(vals[bump(pos)]),
		(Column::U128(v), ColCursor::Leaf(pos)) => DynValue::U128(v[bump(pos)]),
		(Column::I128(v), ColCursor::Leaf(pos)) => DynValue::I128(v[bump(pos)]),
		(Column::F32(v), ColCursor::Leaf(pos)) => {
			let out = DynValue::F32(v[*pos]);
			*pos += 1;
			out
		}
		(Column::F64(v), ColCursor::Leaf(pos)) => {
			let out = DynValue::F64(v[*pos]);
			*pos += 1;
			out
		}
		(Column::Str(a), ColCursor::Leaf(pos)) => {
			let out = DynValue::Str(a.get(*pos).to_owned());
			*pos += 1;
			out
		}
		(Column::StrConst { val, .. }, ColCursor::Leaf(pos)) => {
			*pos += 1;
			DynValue::Str(val.clone())
		}
		(Column::StrDict { dict, indices }, ColCursor::Leaf(pos)) => {
			let out = DynValue::Str(dict.get(indices[*pos] as usize).to_owned());
			*pos += 1;
			out
		}
		(Column::Bytes(a), ColCursor::Leaf(pos)) => {
			let out = DynValue::Bytes(a.get(*pos).to_vec());
			*pos += 1;
			out
		}
		(Column::FixedBytes { width, data }, ColCursor::Leaf(pos)) => {
			let start = *pos * *width;
			*pos += 1;
			DynValue::Bytes(data[start..start + *width].to_vec())
		}
		(Column::Option { present, inner }, ColCursor::Option { pos, inner: icur }) => {
			let is_some = present[*pos];
			*pos += 1;
			if is_some {
				extract_dyn_row(inner, icur)
			} else {
				DynValue::Null
			}
		}
		(Column::Seq { lens, elem }, ColCursor::Seq { pos, elem: ecur }) => {
			let len = lens[*pos] as usize;
			*pos += 1;
			let mut items = Vec::with_capacity(len);
			for _ in 0..len {
				items.push(extract_dyn_row(elem, ecur));
			}

			DynValue::Seq(items)
		}
		(Column::FixedArray { len, elem }, ColCursor::FixedArray { elem: ecur }) => {
			let mut items = Vec::with_capacity(*len);
			for _ in 0..*len {
				items.push(extract_dyn_row(elem, ecur));
			}

			DynValue::Seq(items)
		}
		(Column::Tuple { elems, .. }, ColCursor::Tuple(ecurs)) => {
			let items = elems
				.iter()
				.zip(ecurs.iter_mut())
				.map(|(c, cur)| extract_dyn_row(c, cur))
				.collect();
			DynValue::Seq(items)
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
			let mut entries = Vec::with_capacity(len);
			for _ in 0..len {
				let k = extract_dyn_row(keys, kcur);
				let v = extract_dyn_row(values, vcur);
				entries.push((k, v));
			}

			DynValue::Map(entries)
		}
		(
			Column::Struct(s),
			ColCursor::Struct {
				pos, fields: fcurs, ..
			},
		) => {
			let row_idx = *pos;
			*pos += 1;
			extract_dyn_struct(s, row_idx, fcurs)
		}
		(Column::Enum(e), ColCursor::Enum { pos, variants }) => {
			let slot = e.slots[*pos] as usize;
			*pos += 1;
			extract_dyn_enum(e, slot, variants)
		}
		(Column::Dyn(v), ColCursor::Leaf(pos)) => {
			let out = v[*pos].clone();
			*pos += 1;
			out
		}
		_ => DynValue::Null,
	}
}

fn extract_dyn_enum(e: &EnumCol, slot: usize, variants: &mut [VariantCursor]) -> DynValue {
	let var = &e.variants[slot];

	let payload = match (&var.payload, &mut variants[slot]) {
		(VariantPayloadCol::Newtype(c), VariantCursor::Newtype(icur)) => extract_dyn_row(c, icur),
		(VariantPayloadCol::Tuple(cs), VariantCursor::Tuple(icurs)) => DynValue::Seq(
			cs.iter()
				.zip(icurs.iter_mut())
				.map(|(c, cur)| extract_dyn_row(c, cur))
				.collect(),
		),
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
			extract_dyn_struct(s, row_idx, fcurs)
		}
		_ => DynValue::Null,
	};

	DynValue::Enum {
		index: var.index,
		name: var.name.clone().into_owned(),
		payload: Box::new(payload),
	}
}

fn extract_dyn_struct(s: &StructCol, row_idx: usize, fcurs: &mut [ColCursor]) -> DynValue {
	let mut entries = Vec::with_capacity(s.fields.len());

	for (field, fcur) in s.fields.iter().zip(fcurs.iter_mut()) {
		if let Some(present) = &field.present
			&& !present[row_idx]
		{
			continue;
		}
		entries.push((
			DynValue::Str(field.name.clone().into_owned()),
			extract_dyn_row(&field.col, fcur),
		));
	}

	DynValue::Map(entries)
}

/// Extracts the next row from `col` directly into a `serde_json::Value`,
/// advancing `cur` without allocating an intermediate [`DynValue`] tree.
#[cfg(feature = "json")]
pub fn extract_json_row(col: &Column, cur: &mut ColCursor) -> serde_json::Value {
	use alloc::string::ToString;
	use serde_json::Map;
	use serde_json::Number;
	use serde_json::Value;

	let bump = |pos: &mut usize| {
		let i = *pos;
		*pos += 1;
		i
	};

	match (col, cur) {
		(Column::Empty | Column::Unit(_), ColCursor::Leaf(pos)) => {
			bump(pos);
			Value::Null
		}
		(Column::Bool(v), ColCursor::Leaf(pos)) => Value::Bool(v[bump(pos)]),
		(Column::U8(v), ColCursor::Leaf(pos)) => Value::Number(u64::from(v[bump(pos)]).into()),
		(Column::I8(v), ColCursor::Leaf(pos)) => {
			Value::Number(i64::from(v[bump(pos)] as i8).into())
		}
		(Column::Uint { kind, vals }, ColCursor::Leaf(pos)) => {
			let raw = vals[bump(pos)];
			if *kind == UintKind::Char {
				Value::String(char::from_u32(raw as u32).unwrap_or('\0').to_string())
			} else {
				Value::Number(raw.into())
			}
		}
		(Column::Int { vals, .. }, ColCursor::Leaf(pos)) => Value::Number(vals[bump(pos)].into()),
		(Column::U128(v), ColCursor::Leaf(pos)) => {
			let n = v[bump(pos)];
			u64::try_from(n).map_or_else(
				|_| Value::String(n.to_string()),
				|u| Value::Number(u.into()),
			)
		}
		(Column::I128(v), ColCursor::Leaf(pos)) => {
			let n = v[bump(pos)];
			i64::try_from(n).map_or_else(
				|_| Value::String(n.to_string()),
				|i| Value::Number(i.into()),
			)
		}
		(Column::F32(v), ColCursor::Leaf(pos)) => {
			let n = v[bump(pos)];
			Number::from_f64(f64::from(n)).map_or(Value::Null, Value::Number)
		}
		(Column::F64(v), ColCursor::Leaf(pos)) => {
			let n = v[bump(pos)];
			Number::from_f64(n).map_or(Value::Null, Value::Number)
		}
		(Column::Str(a), ColCursor::Leaf(pos)) => Value::String(a.get(bump(pos)).to_owned()),
		(Column::StrConst { val, .. }, ColCursor::Leaf(pos)) => {
			*pos += 1;
			Value::String(val.clone())
		}
		(Column::StrDict { dict, indices }, ColCursor::Leaf(pos)) => {
			let idx = indices[bump(pos)] as usize;
			Value::String(dict.get(idx).to_owned())
		}
		(Column::Bytes(a), ColCursor::Leaf(pos)) => Value::Array(
			a.get(bump(pos))
				.iter()
				.map(|&x| Value::Number(x.into()))
				.collect(),
		),
		(Column::FixedBytes { width, data }, ColCursor::Leaf(pos)) => {
			let start = bump(pos) * *width;
			Value::Array(
				data[start..start + *width]
					.iter()
					.map(|&x| Value::Number(x.into()))
					.collect(),
			)
		}
		(Column::Option { present, inner }, ColCursor::Option { pos, inner: icur }) => {
			let is_some = present[bump(pos)];
			if is_some {
				extract_json_row(inner, icur)
			} else {
				Value::Null
			}
		}
		(Column::Seq { lens, elem }, ColCursor::Seq { pos, elem: ecur }) => {
			let len = lens[bump(pos)] as usize;
			let mut items = Vec::with_capacity(len);
			for _ in 0..len {
				items.push(extract_json_row(elem, ecur));
			}
			Value::Array(items)
		}
		(Column::FixedArray { len, elem }, ColCursor::FixedArray { elem: ecur }) => {
			let mut items = Vec::with_capacity(*len);
			for _ in 0..*len {
				items.push(extract_json_row(elem, ecur));
			}
			Value::Array(items)
		}
		(Column::Tuple { elems, .. }, ColCursor::Tuple(ecurs)) => Value::Array(
			elems
				.iter()
				.zip(ecurs.iter_mut())
				.map(|(c, cur)| extract_json_row(c, cur))
				.collect(),
		),
		(
			Column::Map { lens, keys, values },
			ColCursor::Map {
				pos,
				keys: kcur,
				values: vcur,
			},
		) => {
			let len = lens[bump(pos)] as usize;
			let mut map = Map::with_capacity(len);
			for _ in 0..len {
				let key = match extract_json_row(keys, kcur) {
					Value::String(s) => s,
					other => other.to_string(),
				};
				let val = extract_json_row(values, vcur);
				map.insert(key, val);
			}
			Value::Object(map)
		}
		(
			Column::Struct(s),
			ColCursor::Struct {
				pos, fields: fcurs, ..
			},
		) => {
			let row_idx = bump(pos);
			extract_json_struct(s, row_idx, fcurs)
		}
		(Column::Enum(e), ColCursor::Enum { pos, variants }) => {
			let slot = e.slots[bump(pos)] as usize;
			extract_json_enum(e, slot, variants)
		}
		(Column::Dyn(v), ColCursor::Leaf(pos)) => v[bump(pos)].to_json(),
		_ => Value::Null,
	}
}

#[cfg(feature = "json")]
fn extract_json_enum(
	e: &EnumCol,
	slot: usize,
	variants: &mut [VariantCursor],
) -> serde_json::Value {
	use serde_json::Map;
	use serde_json::Value;

	let var = &e.variants[slot];
	let payload = match (&var.payload, &mut variants[slot]) {
		(VariantPayloadCol::Newtype(c), VariantCursor::Newtype(icur)) => {
			Some(extract_json_row(c, icur))
		}
		(VariantPayloadCol::Tuple(cs), VariantCursor::Tuple(icurs)) => Some(Value::Array(
			cs.iter()
				.zip(icurs.iter_mut())
				.map(|(c, cur)| extract_json_row(c, cur))
				.collect(),
		)),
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
			Some(extract_json_struct(s, row_idx, fcurs))
		}
		_ => None,
	};

	match payload {
		None | Some(Value::Null) => Value::String(var.name.clone().into_owned()),
		Some(val) => {
			let mut map = Map::new();
			map.insert(var.name.clone().into_owned(), val);
			Value::Object(map)
		}
	}
}

#[cfg(feature = "json")]
fn extract_json_struct(
	s: &StructCol,
	row_idx: usize,
	fcurs: &mut [ColCursor],
) -> serde_json::Value {
	let mut map = serde_json::Map::with_capacity(s.fields.len());

	for (field, fcur) in s.fields.iter().zip(fcurs.iter_mut()) {
		if let Some(present) = &field.present
			&& !present[row_idx]
		{
			continue;
		}
		map.insert(
			field.name.clone().into_owned(),
			extract_json_row(&field.col, fcur),
		);
	}

	serde_json::Value::Object(map)
}
