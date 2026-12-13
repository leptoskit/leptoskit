//! Zero-AST `serde::Deserializer` reading directly out of a decoded [`Column`]
//! and [`ColCursor`] with borrowed `&str`/`&[u8]` slices from flat arenas.

use serde::Deserializer as _;
use serde::de;
use serde::de::Visitor;

use crate::Error;
use crate::Result;
use crate::column::ColCursor;
use crate::column::Column;
use crate::column::StructCol;
use crate::column::UintKind;
use crate::column::VariantCol;
use crate::column::VariantCursor;
use crate::column::VariantPayloadCol;
use crate::value::DynValue;

/// Deserializes `T` directly from row 0 of `col`.
pub fn deserialize_from_column<T: de::DeserializeOwned>(
	col: &Column,
	human_readable: bool,
) -> Result<T> {
	let mut cur = ColCursor::for_col(col);
	T::deserialize(ColDeserializer {
		col,
		cur: &mut cur,
		human_readable,
	})
}

pub(crate) struct ColDeserializer<'a, 'c> {
	pub(crate) col: &'a Column,
	pub(crate) cur: &'c mut ColCursor,
	pub(crate) human_readable: bool,
}

impl<'a> ColDeserializer<'a, '_> {
	fn next_dyn(&mut self) -> Result<&'a DynValue> {
		if let (Column::Dyn(v), ColCursor::Leaf(pos)) = (self.col, &mut *self.cur) {
			let val = v.get(*pos).ok_or(Error::Truncated)?;
			*pos += 1;
			Ok(val)
		} else {
			Err(Error::TypeMismatch {
				expected: "dyn",
				actual: "non-dyn",
			})
		}
	}

	fn deserialize_compound<'de, V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		match (self.col, &mut *self.cur) {
			(Column::Option { present, inner }, ColCursor::Option { pos, inner: icur }) => {
				let is_some = *present.get(*pos).ok_or(Error::Truncated)?;
				*pos += 1;
				if is_some {
					visitor.visit_some(ColDeserializer {
						col: inner,
						cur: icur,
						human_readable: self.human_readable,
					})
				} else {
					visitor.visit_none()
				}
			}
			(Column::Seq { lens, elem }, ColCursor::Seq { pos, elem: ecur }) => {
				let len = *lens.get(*pos).ok_or(Error::Truncated)? as usize;
				*pos += 1;
				visitor.visit_seq(ColSeqAccess {
					elem,
					cur: ecur,
					remaining: len,
					human_readable: self.human_readable,
				})
			}
			(Column::FixedArray { len, elem }, ColCursor::FixedArray { elem: ecur }) => visitor
				.visit_seq(ColSeqAccess {
					elem,
					cur: ecur,
					remaining: *len,
					human_readable: self.human_readable,
				}),
			(Column::Tuple { elems, .. }, ColCursor::Tuple(ecurs)) => {
				visitor.visit_seq(ColTupleAccess {
					elems,
					curs: ecurs,
					idx: 0,
					human_readable: self.human_readable,
				})
			}
			(
				Column::Map { lens, keys, values },
				ColCursor::Map {
					pos,
					keys: kcur,
					values: vcur,
				},
			) => {
				let len = *lens.get(*pos).ok_or(Error::Truncated)? as usize;
				*pos += 1;
				visitor.visit_map(ColMapAccess {
					keys,
					kcur,
					values,
					vcur,
					remaining: len,
					human_readable: self.human_readable,
				})
			}
			(
				Column::Struct(s),
				ColCursor::Struct {
					pos, fields: fcurs, ..
				},
			) => {
				let row_idx = *pos;
				*pos += 1;
				visitor.visit_map(StructMapAccess {
					s,
					row_idx,
					fcurs,
					next_field: 0,
					current_field: 0,
					human_readable: self.human_readable,
				})
			}
			(Column::Enum(e), ColCursor::Enum { pos, variants }) => {
				let slot = *e.slots.get(*pos).ok_or(Error::Truncated)? as usize;
				*pos += 1;
				let var = e.variants.get(slot).ok_or(Error::IndexOutOfBounds {
					what: "enum_variant",
					index: slot as u64,
					len: e.variants.len(),
				})?;
				let vcur = &mut variants[slot];
				visitor.visit_enum(ColEnumAccess {
					var,
					vcur,
					human_readable: self.human_readable,
				})
			}
			_ => Err(Error::TypeMismatch {
				expected: "valid column/cursor pair",
				actual: "mismatched cursor",
			}),
		}
	}
}

impl<'de> de::Deserializer<'de> for ColDeserializer<'_, '_> {
	type Error = Error;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	fn deserialize_any<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value> {
		if matches!(self.col, Column::Dyn(_)) {
			let dv = self.next_dyn()?;

			return DynDeserializer {
				val: dv,
				human_readable: self.human_readable,
			}
			.deserialize_any(visitor);
		}

		match (self.col, &mut *self.cur) {
			(Column::Empty | Column::Unit(_), ColCursor::Leaf(pos)) => {
				*pos += 1;
				visitor.visit_unit()
			}
			(Column::Bool(v), ColCursor::Leaf(pos)) => {
				let b = *v.get(*pos).ok_or(Error::Truncated)?;
				*pos += 1;
				visitor.visit_bool(b)
			}
			(Column::U8(v), ColCursor::Leaf(pos)) => {
				let x = *v.get(*pos).ok_or(Error::Truncated)?;
				*pos += 1;
				visitor.visit_u8(x)
			}
			(Column::I8(v), ColCursor::Leaf(pos)) => {
				let x = *v.get(*pos).ok_or(Error::Truncated)? as i8;
				*pos += 1;
				visitor.visit_i8(x)
			}
			(Column::Uint { kind, vals }, ColCursor::Leaf(pos)) => {
				let raw = *vals.get(*pos).ok_or(Error::Truncated)?;
				*pos += 1;
				match kind {
					UintKind::U16 => visitor.visit_u16(raw as u16),
					UintKind::U32 => visitor.visit_u32(raw as u32),
					UintKind::U64 => visitor.visit_u64(raw),
					UintKind::Char => {
						let c = char::from_u32(raw as u32).ok_or(Error::InvalidChar(raw as u32))?;
						visitor.visit_char(c)
					}
				}
			}
			(Column::Int { vals, .. }, ColCursor::Leaf(pos)) => {
				let x = *vals.get(*pos).ok_or(Error::Truncated)?;
				*pos += 1;
				visitor.visit_i64(x)
			}
			(Column::U128(v), ColCursor::Leaf(pos)) => {
				let x = *v.get(*pos).ok_or(Error::Truncated)?;
				*pos += 1;
				visitor.visit_u128(x)
			}
			(Column::I128(v), ColCursor::Leaf(pos)) => {
				let x = *v.get(*pos).ok_or(Error::Truncated)?;
				*pos += 1;
				visitor.visit_i128(x)
			}
			(Column::F32(v), ColCursor::Leaf(pos)) => {
				let x = *v.get(*pos).ok_or(Error::Truncated)?;
				*pos += 1;
				visitor.visit_f32(x)
			}
			(Column::F64(v), ColCursor::Leaf(pos)) => {
				let x = *v.get(*pos).ok_or(Error::Truncated)?;
				*pos += 1;
				visitor.visit_f64(x)
			}
			(Column::Str(a), ColCursor::Leaf(pos)) => {
				if *pos >= a.len() {
					return Err(Error::Truncated);
				}

				let s = a.get(*pos);
				*pos += 1;
				visitor.visit_str(s)
			}
			(Column::StrConst { val, count }, ColCursor::Leaf(pos)) => {
				if *pos >= *count {
					return Err(Error::Truncated);
				}
				*pos += 1;
				visitor.visit_str(val)
			}

			(Column::StrDict { dict, indices }, ColCursor::Leaf(pos)) => {
				let idx = *indices.get(*pos).ok_or(Error::Truncated)? as usize;
				*pos += 1;
				visitor.visit_str(dict.get(idx))
			}
			(Column::Bytes(a), ColCursor::Leaf(pos)) => {
				if *pos >= a.len() {
					return Err(Error::Truncated);
				}

				let b = a.get(*pos);
				*pos += 1;
				visitor.visit_bytes(b)
			}
			(Column::FixedBytes { width, data }, ColCursor::Leaf(pos)) => {
				let start = *pos * *width;
				let end = start + *width;
				let slice = data.get(start..end).ok_or(Error::Truncated)?;
				*pos += 1;
				visitor.visit_bytes(slice)
			}
			_ => self.deserialize_compound(visitor),
		}
	}

	#[inline]
	fn deserialize_option<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value> {
		if matches!(self.col, Column::Dyn(_)) {
			let dv = self.next_dyn()?;

			return DynDeserializer {
				val: dv,
				human_readable: self.human_readable,
			}
			.deserialize_option(visitor);
		}

		if let (Column::Option { present, inner }, ColCursor::Option { pos, inner: icur }) =
			(self.col, &mut *self.cur)
		{
			let is_some = *present.get(*pos).ok_or(Error::Truncated)?;
			*pos += 1;

			if is_some {
				return visitor.visit_some(ColDeserializer {
					col: inner,
					cur: icur,
					human_readable: self.human_readable,
				});
			}

			return visitor.visit_none();
		}

		if let (Column::Unit(_) | Column::Empty, ColCursor::Leaf(pos)) = (self.col, &mut *self.cur)
		{
			*pos += 1;

			return visitor.visit_none();
		}
		// Allow non-Option column (e.g., from a non-nullable sender or evolved schema)
		// to populate an Option<T> as Some(val) seamlessly!
		visitor.visit_some(self)
	}

	fn deserialize_newtype_struct<V: Visitor<'de>>(
		self,
		_name: &'static str,
		visitor: V,
	) -> Result<V::Value> {
		visitor.visit_newtype_struct(self)
	}

	#[inline]
	fn deserialize_struct<V: Visitor<'de>>(
		self,
		_name: &'static str,
		expected_fields: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value> {
		if let (
			Column::Struct(s),
			ColCursor::Struct {
				pos,
				fields: fcurs,
				fast_fields_ptr,
			},
		) = (self.col, &mut *self.cur)
		{
			let target_ptr = expected_fields.as_ptr() as usize;
			let is_fast = if *fast_fields_ptr == target_ptr {
				true
			} else if *fast_fields_ptr == 0 {
				let ok = s.fields.len() == expected_fields.len()
					&& s.fields
						.iter()
						.zip(expected_fields)
						.all(|(f, &name)| f.present.is_none() && f.name.as_ref() == name);
				*fast_fields_ptr = if ok { target_ptr } else { 1 };
				ok
			} else {
				false
			};

			if is_fast {
				*pos += 1;
				return visitor.visit_seq(StructSeqAccess {
					s,
					fcurs,
					next_field: 0,
					human_readable: self.human_readable,
				});
			}
		}
		self.deserialize_any(visitor)
	}

	fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::Seq { lens, elem }, ColCursor::Seq { pos, elem: ecur }) =
			(self.col, &mut *self.cur)
			&& let (Column::U8(bytes), ColCursor::Leaf(bpos)) = (elem.as_ref(), ecur.as_mut())
		{
			let len = *lens.get(*pos).ok_or(Error::Truncated)? as usize;
			*pos += 1;
			let slice = bytes.get(*bpos..*bpos + len).ok_or(Error::Truncated)?;
			*bpos += len;

			return visitor.visit_seq(U8SliceSeqAccess { slice });
		}
		self.deserialize_any(visitor)
	}

	fn deserialize_enum<V: Visitor<'de>>(
		mut self,
		name: &'static str,
		variants: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value> {
		if matches!(self.col, Column::Dyn(_)) {
			let dv = self.next_dyn()?;

			return DynDeserializer {
				val: dv,
				human_readable: self.human_readable,
			}
			.deserialize_enum(name, variants, visitor);
		}

		match (self.col, &mut *self.cur) {
			(Column::Enum(e), ColCursor::Enum { pos, variants }) => {
				let slot = *e.slots.get(*pos).ok_or(Error::Truncated)? as usize;
				*pos += 1;
				let var = e.variants.get(slot).ok_or(Error::IndexOutOfBounds {
					what: "enum_variant",
					index: slot as u64,
					len: e.variants.len(),
				})?;
				let vcur = &mut variants[slot];
				visitor.visit_enum(ColEnumAccess {
					var,
					vcur,
					human_readable: self.human_readable,
				})
			}
			// Also accept string unit variants (e.g. from external SDK encoders).
			(Column::Str(a), ColCursor::Leaf(pos)) => {
				let s = a.get(*pos);
				*pos += 1;
				visitor.visit_enum(de::value::StrDeserializer::<Error>::new(s))
			}
			(Column::StrConst { val, count }, ColCursor::Leaf(pos)) => {
				if *pos >= *count {
					return Err(Error::Truncated);
				}
				*pos += 1;
				visitor.visit_enum(de::value::StrDeserializer::<Error>::new(val))
			}

			(Column::StrDict { dict, indices }, ColCursor::Leaf(pos)) => {
				let idx = *indices.get(*pos).ok_or(Error::Truncated)? as usize;
				*pos += 1;
				visitor.visit_enum(de::value::StrDeserializer::<Error>::new(dict.get(idx)))
			}
			// Accept externally-tagged enum sent as a single-key Struct/Map from JS/Python/Go/Dart SDKs.
			(
				Column::Struct(s),
				ColCursor::Struct {
					pos, fields: fcurs, ..
				},
			) => {
				let row_idx = *pos;
				*pos += 1;
				visitor.visit_enum(de::value::MapAccessDeserializer::new(StructMapAccess {
					s,
					row_idx,
					fcurs,
					next_field: 0,
					current_field: 0,
					human_readable: self.human_readable,
				}))
			}
			(
				Column::Map { lens, keys, values },
				ColCursor::Map {
					pos,
					keys: kcur,
					values: vcur,
				},
			) => {
				let len = *lens.get(*pos).ok_or(Error::Truncated)? as usize;
				*pos += 1;
				visitor.visit_enum(de::value::MapAccessDeserializer::new(ColMapAccess {
					keys,
					kcur,
					values,
					vcur,
					remaining: len,
					human_readable: self.human_readable,
				}))
			}
			_ => self.deserialize_any(visitor),
		}
	}

	fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::Seq { lens, elem }, ColCursor::Seq { pos, elem: ecur }) =
			(self.col, &mut *self.cur)
			&& let (Column::U8(bytes), ColCursor::Leaf(bpos)) = (elem.as_ref(), ecur.as_mut())
		{
			let len = *lens.get(*pos).ok_or(Error::Truncated)? as usize;
			*pos += 1;
			let slice = bytes.get(*bpos..*bpos + len).ok_or(Error::Truncated)?;
			*bpos += len;

			return visitor.visit_bytes(slice);
		}
		self.deserialize_any(visitor)
	}

	fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		self.deserialize_bytes(visitor)
	}

	#[inline]
	fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::Bool(v), ColCursor::Leaf(pos)) = (self.col, &mut *self.cur) {
			let b = *v.get(*pos).ok_or(Error::Truncated)?;
			*pos += 1;

			return visitor.visit_bool(b);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::U8(v), ColCursor::Leaf(pos)) = (self.col, &mut *self.cur) {
			let x = *v.get(*pos).ok_or(Error::Truncated)?;
			*pos += 1;

			return visitor.visit_u8(x);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::I8(v), ColCursor::Leaf(pos)) = (self.col, &mut *self.cur) {
			let x = *v.get(*pos).ok_or(Error::Truncated)? as i8;
			*pos += 1;

			return visitor.visit_i8(x);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::Uint { vals, .. }, ColCursor::Leaf(pos)) = (self.col, &mut *self.cur) {
			let raw = *vals.get(*pos).ok_or(Error::Truncated)?;
			*pos += 1;

			return visitor.visit_u16(raw as u16);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::Uint { vals, .. }, ColCursor::Leaf(pos)) = (self.col, &mut *self.cur) {
			let raw = *vals.get(*pos).ok_or(Error::Truncated)?;
			*pos += 1;

			return visitor.visit_u32(raw as u32);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::Uint { vals, .. }, ColCursor::Leaf(pos)) = (self.col, &mut *self.cur) {
			let raw = *vals.get(*pos).ok_or(Error::Truncated)?;
			*pos += 1;

			return visitor.visit_u64(raw);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::Int { vals, .. }, ColCursor::Leaf(pos)) = (self.col, &mut *self.cur) {
			let x = *vals.get(*pos).ok_or(Error::Truncated)?;
			*pos += 1;

			return visitor.visit_i64(x);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::Int { vals, .. }, ColCursor::Leaf(pos)) = (self.col, &mut *self.cur) {
			let x = *vals.get(*pos).ok_or(Error::Truncated)?;
			*pos += 1;

			return visitor.visit_i64(x);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::Int { vals, .. }, ColCursor::Leaf(pos)) = (self.col, &mut *self.cur) {
			let x = *vals.get(*pos).ok_or(Error::Truncated)?;
			*pos += 1;

			return visitor.visit_i64(x);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::F32(v), ColCursor::Leaf(pos)) = (self.col, &mut *self.cur) {
			let x = *v.get(*pos).ok_or(Error::Truncated)?;
			*pos += 1;

			return visitor.visit_f32(x);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if let (Column::F64(v), ColCursor::Leaf(pos)) = (self.col, &mut *self.cur) {
			let x = *v.get(*pos).ok_or(Error::Truncated)?;
			*pos += 1;

			return visitor.visit_f64(x);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		match (self.col, &mut *self.cur) {
			(Column::Str(a), ColCursor::Leaf(pos)) => {
				if *pos >= a.len() {
					return Err(Error::Truncated);
				}

				let s = a.get(*pos);
				*pos += 1;
				visitor.visit_str(s)
			}
			(Column::StrConst { val, count }, ColCursor::Leaf(pos)) => {
				if *pos >= *count {
					return Err(Error::Truncated);
				}
				*pos += 1;
				visitor.visit_str(val)
			}

			(Column::StrDict { dict, indices }, ColCursor::Leaf(pos)) => {
				let idx = *indices.get(*pos).ok_or(Error::Truncated)? as usize;
				*pos += 1;
				visitor.visit_str(dict.get(idx))
			}
			_ => self.deserialize_any(visitor),
		}
	}

	#[inline]
	fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		self.deserialize_str(visitor)
	}

	serde::forward_to_deserialize_any! {
		i128 u128 char unit unit_struct tuple tuple_struct map identifier ignored_any
	}
}

pub(crate) struct U8SliceSeqAccess<'a> {
	pub(crate) slice: &'a [u8],
}

impl<'de> de::SeqAccess<'de> for U8SliceSeqAccess<'_> {
	type Error = Error;

	#[inline]
	fn next_element_seed<T: de::DeserializeSeed<'de>>(
		&mut self,
		seed: T,
	) -> Result<Option<T::Value>> {
		let Some((&b, rest)) = self.slice.split_first() else {
			return Ok(None);
		};
		self.slice = rest;
		seed.deserialize(de::value::U8Deserializer::<Error>::new(b))
			.map(Some)
	}

	#[inline]
	fn size_hint(&self) -> Option<usize> {
		Some(self.slice.len())
	}
}

pub(crate) struct I8SliceSeqAccess<'a> {
	pub(crate) slice: &'a [u8],
}

impl<'de> de::SeqAccess<'de> for I8SliceSeqAccess<'_> {
	type Error = Error;

	#[inline]
	fn next_element_seed<T: de::DeserializeSeed<'de>>(
		&mut self,
		seed: T,
	) -> Result<Option<T::Value>> {
		let Some((&b, rest)) = self.slice.split_first() else {
			return Ok(None);
		};
		self.slice = rest;
		seed.deserialize(de::value::I8Deserializer::<Error>::new(b as i8))
			.map(Some)
	}

	#[inline]
	fn size_hint(&self) -> Option<usize> {
		Some(self.slice.len())
	}
}

struct StructSeqAccess<'a, 'c> {
	s: &'a StructCol,
	fcurs: &'c mut [ColCursor],
	next_field: usize,
	human_readable: bool,
}

impl<'de> de::SeqAccess<'de> for StructSeqAccess<'_, '_> {
	type Error = Error;

	#[inline]
	fn next_element_seed<T: de::DeserializeSeed<'de>>(
		&mut self,
		seed: T,
	) -> Result<Option<T::Value>> {
		if self.next_field >= self.s.fields.len() {
			return Ok(None);
		}

		let idx = self.next_field;
		self.next_field += 1;
		seed.deserialize(ColDeserializer {
			col: &self.s.fields[idx].col,
			cur: &mut self.fcurs[idx],
			human_readable: self.human_readable,
		})
		.map(Some)
	}

	#[inline]
	fn size_hint(&self) -> Option<usize> {
		Some(self.s.fields.len() - self.next_field)
	}
}

pub(crate) struct ColSeqAccess<'a, 'c> {
	pub(crate) elem: &'a Column,
	pub(crate) cur: &'c mut ColCursor,
	pub(crate) remaining: usize,
	pub(crate) human_readable: bool,
}

impl<'de> de::SeqAccess<'de> for ColSeqAccess<'_, '_> {
	type Error = Error;

	#[inline]
	fn next_element_seed<T: de::DeserializeSeed<'de>>(
		&mut self,
		seed: T,
	) -> Result<Option<T::Value>> {
		if self.remaining == 0 {
			return Ok(None);
		}

		self.remaining -= 1;
		seed.deserialize(ColDeserializer {
			col: self.elem,
			cur: self.cur,
			human_readable: self.human_readable,
		})
		.map(Some)
	}

	#[inline]
	fn size_hint(&self) -> Option<usize> {
		Some(self.remaining)
	}
}

struct ColTupleAccess<'a, 'c> {
	elems: &'a [Column],
	curs: &'c mut [ColCursor],
	idx: usize,
	human_readable: bool,
}

impl<'de> de::SeqAccess<'de> for ColTupleAccess<'_, '_> {
	type Error = Error;

	fn next_element_seed<T: de::DeserializeSeed<'de>>(
		&mut self,
		seed: T,
	) -> Result<Option<T::Value>> {
		if self.idx >= self.elems.len() {
			return Ok(None);
		}

		let i = self.idx;
		self.idx += 1;
		seed.deserialize(ColDeserializer {
			col: &self.elems[i],
			cur: &mut self.curs[i],
			human_readable: self.human_readable,
		})
		.map(Some)
	}

	fn size_hint(&self) -> Option<usize> {
		Some(self.elems.len() - self.idx)
	}
}

pub(crate) struct ColMapAccess<'a, 'c> {
	pub(crate) keys: &'a Column,
	pub(crate) kcur: &'c mut ColCursor,
	pub(crate) values: &'a Column,
	pub(crate) vcur: &'c mut ColCursor,
	pub(crate) remaining: usize,
	pub(crate) human_readable: bool,
}

impl<'de> de::MapAccess<'de> for ColMapAccess<'_, '_> {
	type Error = Error;

	fn next_key_seed<K: de::DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
		if self.remaining == 0 {
			return Ok(None);
		}

		self.remaining -= 1;
		seed.deserialize(ColDeserializer {
			col: self.keys,
			cur: self.kcur,
			human_readable: self.human_readable,
		})
		.map(Some)
	}

	fn next_value_seed<V: de::DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
		seed.deserialize(ColDeserializer {
			col: self.values,
			cur: self.vcur,
			human_readable: self.human_readable,
		})
	}

	fn size_hint(&self) -> Option<usize> {
		Some(self.remaining)
	}
}

struct StructMapAccess<'a, 'c> {
	s: &'a StructCol,
	row_idx: usize,
	fcurs: &'c mut [ColCursor],
	next_field: usize,
	current_field: usize,
	human_readable: bool,
}

impl<'de> de::MapAccess<'de> for StructMapAccess<'_, '_> {
	type Error = Error;

	fn next_key_seed<K: de::DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
		while self.next_field < self.s.fields.len() {
			let idx = self.next_field;
			self.next_field += 1;
			let field = &self.s.fields[idx];

			if let Some(pres) = &field.present
				&& !pres.get(self.row_idx).copied().unwrap_or(false)
			{
				continue;
			}
			self.current_field = idx;

			return seed
				.deserialize(de::value::StrDeserializer::<Error>::new(&field.name))
				.map(Some);
		}

		Ok(None)
	}

	fn next_value_seed<V: de::DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
		let idx = self.current_field;
		seed.deserialize(ColDeserializer {
			col: &self.s.fields[idx].col,
			cur: &mut self.fcurs[idx],
			human_readable: self.human_readable,
		})
	}
}

struct ColEnumAccess<'a, 'c> {
	var: &'a VariantCol,
	vcur: &'c mut VariantCursor,
	human_readable: bool,
}

impl<'de, 'a, 'c> de::EnumAccess<'de> for ColEnumAccess<'a, 'c> {
	type Error = Error;
	type Variant = ColVariantAccess<'a, 'c>;

	fn variant_seed<V: de::DeserializeSeed<'de>>(
		self,
		seed: V,
	) -> Result<(V::Value, Self::Variant)> {
		let val = seed.deserialize(de::value::StrDeserializer::<Error>::new(&self.var.name))?;
		Ok((
			val,
			ColVariantAccess {
				payload: &self.var.payload,
				vcur: self.vcur,
				human_readable: self.human_readable,
			},
		))
	}
}

struct ColVariantAccess<'a, 'c> {
	payload: &'a VariantPayloadCol,
	vcur: &'c mut VariantCursor,
	human_readable: bool,
}

impl<'de> de::VariantAccess<'de> for ColVariantAccess<'_, '_> {
	type Error = Error;

	fn unit_variant(self) -> Result<()> {
		match self.payload {
			VariantPayloadCol::Unit(_) => Ok(()),
			_ => Err(Error::TypeMismatch {
				expected: "unit variant",
				actual: "payload variant",
			}),
		}
	}

	fn newtype_variant_seed<T: de::DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value> {
		match (self.payload, self.vcur) {
			(VariantPayloadCol::Newtype(col), VariantCursor::Newtype(cur)) => {
				seed.deserialize(ColDeserializer {
					col,
					cur,
					human_readable: self.human_readable,
				})
			}
			(VariantPayloadCol::Tuple(elems), VariantCursor::Tuple(curs)) => {
				seed.deserialize(ColTupleDeserializer {
					elems,
					curs,
					human_readable: self.human_readable,
				})
			}
			(
				VariantPayloadCol::Struct(s),
				VariantCursor::Struct {
					pos,
					fields,
					fast_fields_ptr,
				},
			) => seed.deserialize(ColStructDeserializer {
				s,
				pos,
				fields,
				fast_fields_ptr,
				human_readable: self.human_readable,
			}),
			_ => Err(Error::TypeMismatch {
				expected: "newtype variant",
				actual: "other variant kind",
			}),
		}
	}

	fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value> {
		match (self.payload, self.vcur) {
			(VariantPayloadCol::Tuple(elems), VariantCursor::Tuple(curs)) => {
				visitor.visit_seq(ColTupleAccess {
					elems,
					curs,
					idx: 0,
					human_readable: self.human_readable,
				})
			}
			(VariantPayloadCol::Newtype(col), VariantCursor::Newtype(cur)) => ColDeserializer {
				col,
				cur,
				human_readable: self.human_readable,
			}
			.deserialize_tuple(len, visitor),
			_ => Err(Error::TypeMismatch {
				expected: "tuple variant",
				actual: "other variant kind",
			}),
		}
	}

	fn struct_variant<V: Visitor<'de>>(
		self,
		expected_fields: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value> {
		match (self.payload, self.vcur) {
			(
				VariantPayloadCol::Struct(s),
				VariantCursor::Struct {
					pos,
					fields: fcurs,
					fast_fields_ptr,
				},
			) => decode_col_struct_fields(
				s,
				pos,
				fcurs,
				fast_fields_ptr,
				expected_fields,
				self.human_readable,
				visitor,
			),
			(VariantPayloadCol::Newtype(col), VariantCursor::Newtype(cur)) => ColDeserializer {
				col,
				cur,
				human_readable: self.human_readable,
			}
			.deserialize_struct("", expected_fields, visitor),
			_ => Err(Error::TypeMismatch {
				expected: "struct variant",
				actual: "other variant kind",
			}),
		}
	}
}

fn decode_col_struct_fields<'de, V: Visitor<'de>>(
	s: &StructCol,
	pos: &mut usize,
	fcurs: &mut [ColCursor],
	fast_fields_ptr: &mut usize,
	expected_fields: &'static [&'static str],
	human_readable: bool,
	visitor: V,
) -> Result<V::Value> {
	let row_idx = *pos;
	*pos += 1;
	let target_ptr = expected_fields.as_ptr() as usize;
	let is_fast = if *fast_fields_ptr == target_ptr {
		true
	} else if *fast_fields_ptr == 0 {
		let ok = s.fields.len() == expected_fields.len()
			&& s.fields
				.iter()
				.zip(expected_fields)
				.all(|(f, &name)| f.present.is_none() && f.name.as_ref() == name);
		*fast_fields_ptr = if ok { target_ptr } else { 1 };
		ok
	} else {
		false
	};

	if is_fast {
		return visitor.visit_seq(StructSeqAccess {
			s,
			fcurs,
			next_field: 0,
			human_readable,
		});
	}

	visitor.visit_map(StructMapAccess {
		s,
		row_idx,
		fcurs,
		next_field: 0,
		current_field: 0,
		human_readable,
	})
}

struct ColTupleDeserializer<'a, 'c> {
	elems: &'a [Column],
	curs: &'c mut [ColCursor],
	human_readable: bool,
}

impl<'de> de::Deserializer<'de> for ColTupleDeserializer<'_, '_> {
	type Error = Error;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		visitor.visit_seq(ColTupleAccess {
			elems: self.elems,
			curs: self.curs,
			idx: 0,
			human_readable: self.human_readable,
		})
	}

	fn deserialize_newtype_struct<V: Visitor<'de>>(
		self,
		_name: &'static str,
		visitor: V,
	) -> Result<V::Value> {
		visitor.visit_newtype_struct(self)
	}

	serde::forward_to_deserialize_any! {
		bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
		bytes byte_buf option unit unit_struct seq tuple tuple_struct map
		struct enum identifier ignored_any
	}
}

struct ColStructDeserializer<'a, 'c> {
	s: &'a StructCol,
	pos: &'c mut usize,
	fields: &'c mut [ColCursor],
	fast_fields_ptr: &'c mut usize,
	human_readable: bool,
}

impl<'de> de::Deserializer<'de> for ColStructDeserializer<'_, '_> {
	type Error = Error;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		let row_idx = *self.pos;
		*self.pos += 1;
		visitor.visit_map(StructMapAccess {
			s: self.s,
			row_idx,
			fcurs: self.fields,
			next_field: 0,
			current_field: 0,
			human_readable: self.human_readable,
		})
	}

	fn deserialize_struct<V: Visitor<'de>>(
		self,
		_name: &'static str,
		fields: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value> {
		decode_col_struct_fields(
			self.s,
			self.pos,
			self.fields,
			self.fast_fields_ptr,
			fields,
			self.human_readable,
			visitor,
		)
	}

	fn deserialize_newtype_struct<V: Visitor<'de>>(
		self,
		_name: &'static str,
		visitor: V,
	) -> Result<V::Value> {
		visitor.visit_newtype_struct(self)
	}

	serde::forward_to_deserialize_any! {
		bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
		bytes byte_buf option unit unit_struct seq tuple tuple_struct map
		enum identifier ignored_any
	}
}

// ---------------------------------------------------------------------------
// DynValue deserializer (for serde_json::Value, untagged enums, mixed Vecs)
// ---------------------------------------------------------------------------

pub(crate) struct DynDeserializer<'a> {
	pub(crate) val: &'a DynValue,
	pub(crate) human_readable: bool,
}

impl<'de> de::Deserializer<'de> for DynDeserializer<'_> {
	type Error = Error;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		match self.val {
			DynValue::Null => visitor.visit_unit(),
			DynValue::Bool(b) => visitor.visit_bool(*b),
			DynValue::I64(v) => visitor.visit_i64(*v),
			DynValue::U64(v) => visitor.visit_u64(*v),
			DynValue::I128(v) => visitor.visit_i128(*v),
			DynValue::U128(v) => visitor.visit_u128(*v),
			DynValue::F32(v) => visitor.visit_f32(*v),
			DynValue::F64(v) => visitor.visit_f64(*v),
			DynValue::Char(c) => visitor.visit_char(*c),
			DynValue::Str(s) => visitor.visit_str(s),
			DynValue::Bytes(b) => visitor.visit_bytes(b),
			DynValue::Seq(items) => visitor.visit_seq(DynSeqAccess {
				iter: items.iter(),
				human_readable: self.human_readable,
			}),
			DynValue::Map(entries) => visitor.visit_map(DynMapAccess {
				iter: entries.iter(),
				pending: None,
				human_readable: self.human_readable,
			}),
			DynValue::Enum { name, payload, .. } => visitor.visit_enum(DynEnumAccess {
				name,
				payload,
				human_readable: self.human_readable,
			}),
		}
	}

	fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		match self.val {
			DynValue::Null => visitor.visit_none(),
			_ => visitor.visit_some(self),
		}
	}

	fn deserialize_newtype_struct<V: Visitor<'de>>(
		self,
		_name: &'static str,
		visitor: V,
	) -> Result<V::Value> {
		visitor.visit_newtype_struct(self)
	}

	fn deserialize_enum<V: Visitor<'de>>(
		self,
		_name: &'static str,
		_variants: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value> {
		match self.val {
			DynValue::Enum { name, payload, .. } => visitor.visit_enum(DynEnumAccess {
				name,
				payload,
				human_readable: self.human_readable,
			}),
			DynValue::Str(s) => visitor.visit_enum(de::value::StrDeserializer::<Error>::new(s)),
			DynValue::Map(entries) => {
				visitor.visit_enum(de::value::MapAccessDeserializer::new(DynMapAccess {
					iter: entries.iter(),
					pending: None,
					human_readable: self.human_readable,
				}))
			}
			_ => self.deserialize_any(visitor),
		}
	}

	serde::forward_to_deserialize_any! {
		bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
		bytes byte_buf unit unit_struct seq tuple tuple_struct map struct
		identifier ignored_any
	}
}

struct DynSeqAccess<'a> {
	iter: core::slice::Iter<'a, DynValue>,
	human_readable: bool,
}

impl<'de> de::SeqAccess<'de> for DynSeqAccess<'_> {
	type Error = Error;

	fn next_element_seed<T: de::DeserializeSeed<'de>>(
		&mut self,
		seed: T,
	) -> Result<Option<T::Value>> {
		match self.iter.next() {
			Some(val) => seed
				.deserialize(DynDeserializer {
					val,
					human_readable: self.human_readable,
				})
				.map(Some),
			None => Ok(None),
		}
	}
}

struct DynMapAccess<'a> {
	iter: core::slice::Iter<'a, (DynValue, DynValue)>,
	pending: Option<&'a DynValue>,
	human_readable: bool,
}

impl<'de> de::MapAccess<'de> for DynMapAccess<'_> {
	type Error = Error;

	fn next_key_seed<K: de::DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
		match self.iter.next() {
			Some((k, v)) => {
				self.pending = Some(v);
				seed.deserialize(DynDeserializer {
					val: k,
					human_readable: self.human_readable,
				})
				.map(Some)
			}
			None => Ok(None),
		}
	}

	fn next_value_seed<V: de::DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
		let val = self.pending.take().ok_or(Error::Truncated)?;
		seed.deserialize(DynDeserializer {
			val,
			human_readable: self.human_readable,
		})
	}
}

struct DynEnumAccess<'a> {
	name: &'a str,
	payload: &'a DynValue,
	human_readable: bool,
}

impl<'de, 'a> de::EnumAccess<'de> for DynEnumAccess<'a> {
	type Error = Error;
	type Variant = DynVariantAccess<'a>;

	fn variant_seed<V: de::DeserializeSeed<'de>>(
		self,
		seed: V,
	) -> Result<(V::Value, Self::Variant)> {
		let val = seed.deserialize(de::value::StrDeserializer::<Error>::new(self.name))?;
		Ok((
			val,
			DynVariantAccess {
				payload: self.payload,
				human_readable: self.human_readable,
			},
		))
	}
}

struct DynVariantAccess<'a> {
	payload: &'a DynValue,
	human_readable: bool,
}

impl<'de> de::VariantAccess<'de> for DynVariantAccess<'_> {
	type Error = Error;

	fn unit_variant(self) -> Result<()> {
		Ok(())
	}

	fn newtype_variant_seed<T: de::DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value> {
		seed.deserialize(DynDeserializer {
			val: self.payload,
			human_readable: self.human_readable,
		})
	}

	fn tuple_variant<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value> {
		DynDeserializer {
			val: self.payload,
			human_readable: self.human_readable,
		}
		.deserialize_seq(visitor)
	}

	fn struct_variant<V: Visitor<'de>>(
		self,
		_fields: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value> {
		DynDeserializer {
			val: self.payload,
			human_readable: self.human_readable,
		}
		.deserialize_map(visitor)
	}
}
