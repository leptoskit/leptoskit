//! Zero-derive `serde::Serializer` that accumulates any Rust value directly
//! into a typed [`Column`] (automatically transposing `Vec<T>` into columnar
//! Struct-of-Arrays without intermediate `Value` trees).

use alloc::borrow::Cow;
use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use serde::Serialize;
use serde::ser;

use crate::Error;
use crate::Result;
use crate::column::ColCursor;
use crate::column::Column;
use crate::column::EnumCol;
use crate::column::FieldCol;
use crate::column::IntKind;
use crate::column::StructCol;
use crate::column::UintKind;
use crate::column::VariantCol;
use crate::column::VariantPayloadCol;
use crate::column::extract_dyn_row;
use crate::column::leaf::BytesArena;
use crate::column::leaf::StrArena;
use crate::value::DynValue;

/// Serializes `value` into a 1-row [`Column`].
pub fn serialize_to_column<T: Serialize + ?Sized>(
	value: &T,
	human_readable: bool,
) -> Result<Column> {
	let mut col = Column::Empty;
	value.serialize(ColSerializer {
		col: &mut col,
		human_readable,
		cap_hint: 1,
	})?;
	Ok(col)
}

/// Stack-allocated field presence tracker (zero heap allocations for structs with <= 64 fields).
enum SeenBits {
	Inline(u64),
	Heap(Vec<bool>),
}

impl SeenBits {
	#[inline]
	fn new(field_count: usize) -> Self {
		if field_count <= 64 {
			Self::Inline(0)
		} else {
			Self::Heap(vec![false; field_count])
		}
	}

	#[inline]
	fn mark(&mut self, idx: usize) {
		match self {
			Self::Inline(mask) => {
				if idx < 64 {
					*mask |= 1u64 << idx;
				} else {
					let mut v = vec![false; idx + 1];

					for (bit, slot) in v.iter_mut().enumerate().take(64) {
						*slot = ((*mask >> bit) & 1) != 0;
					}

					v[idx] = true;
					*self = Self::Heap(v);
				}
			}
			Self::Heap(v) => {
				if idx >= v.len() {
					v.resize(idx + 1, false);
				}

				v[idx] = true;
			}
		}
	}

	#[inline]
	fn is_seen(&self, idx: usize) -> bool {
		match self {
			Self::Inline(mask) => idx < 64 && ((*mask >> idx) & 1) != 0,
			Self::Heap(v) => v.get(idx).copied().unwrap_or(false),
		}
	}

	#[inline]
	fn all_seen(&self, field_count: usize) -> bool {
		match self {
			Self::Inline(mask) => {
				let expected = if field_count == 64 {
					u64::MAX
				} else {
					(1u64 << field_count) - 1
				};
				*mask == expected
			}

			Self::Heap(v) => v.len() >= field_count && v[..field_count].iter().all(|&b| b),
		}
	}
}

type DynStructVariant = (u32, String, Vec<(DynValue, DynValue)>);

/// Serializes `value` directly into an existing `col` with `cap_hint`.
#[inline]
pub(crate) fn serialize_into_column<T: Serialize + ?Sized>(
	value: &T,
	col: &mut Column,
	human_readable: bool,
	cap_hint: usize,
) -> Result<()> {
	value.serialize(ColSerializer {
		col,
		human_readable,
		cap_hint,
	})
}

struct ColSerializer<'a> {
	col: &'a mut Column,
	human_readable: bool,
	cap_hint: usize,
}

impl ColSerializer<'_> {
	fn push_dyn(self, dyn_val: DynValue) {
		self.col.promote_to_dyn();

		if let Column::Dyn(v) = self.col {
			v.push(dyn_val);
		}
	}

	#[inline]
	fn push_uint(self, kind: UintKind, v: u64) {
		match self.col {
			Column::Empty => {
				let mut vals = Vec::with_capacity(self.cap_hint);
				vals.push(v);
				*self.col = Column::Uint { kind, vals };
			}

			Column::Uint { kind: k, vals } if *k == kind => {
				vals.push(v);
			}

			Column::Uint { kind: k, vals } if *k != UintKind::Char && kind != UintKind::Char => {
				*k = UintKind::U64;
				vals.push(v);
			}
			_ => self.push_dyn(if kind == UintKind::Char {
				DynValue::Char(char::from_u32(v as u32).unwrap_or('\0'))
			} else {
				DynValue::U64(v)
			}),
		}
	}

	#[inline]
	fn push_int(self, kind: IntKind, v: i64) {
		match self.col {
			Column::Empty => {
				let mut vals = Vec::with_capacity(self.cap_hint);
				vals.push(v);
				*self.col = Column::Int { kind, vals };
			}

			Column::Int { kind: k, vals } if *k == kind => {
				vals.push(v);
			}

			Column::Int { kind: k, vals } => {
				*k = IntKind::I64;
				vals.push(v);
			}
			_ => self.push_dyn(DynValue::I64(v)),
		}
	}
}

impl<'a> ser::Serializer for ColSerializer<'a> {
	type Ok = ();
	type Error = Error;

	type SerializeSeq = SeqSer<'a>;
	type SerializeTuple = TupleSer<'a>;
	type SerializeTupleStruct = TupleSer<'a>;
	type SerializeTupleVariant = TupleVariantSer<'a>;
	type SerializeMap = MapSer<'a>;
	type SerializeStruct = StructSer<'a>;
	type SerializeStructVariant = StructVariantSer<'a>;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	#[inline]
	fn serialize_bool(self, v: bool) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut vec = Vec::with_capacity(self.cap_hint);
				vec.push(v);
				*self.col = Column::Bool(vec);
			}
			Column::Bool(vec) => vec.push(v),
			_ => self.push_dyn(DynValue::Bool(v)),
		}

		Ok(())
	}

	#[inline]
	fn serialize_i8(self, v: i8) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut vec = Vec::with_capacity(self.cap_hint);
				vec.push(v as u8);
				*self.col = Column::I8(vec);
			}
			Column::I8(vec) => vec.push(v as u8),
			_ => self.push_dyn(DynValue::I64(i64::from(v))),
		}

		Ok(())
	}

	#[inline]
	fn serialize_i16(self, v: i16) -> Result<()> {
		self.push_int(IntKind::I16, i64::from(v));
		Ok(())
	}

	#[inline]
	fn serialize_i32(self, v: i32) -> Result<()> {
		self.push_int(IntKind::I32, i64::from(v));
		Ok(())
	}

	#[inline]
	fn serialize_i64(self, v: i64) -> Result<()> {
		self.push_int(IntKind::I64, v);
		Ok(())
	}

	fn serialize_i128(self, v: i128) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut vec = Vec::with_capacity(self.cap_hint);
				vec.push(v);
				*self.col = Column::I128(vec);
			}
			Column::I128(vec) => vec.push(v),
			_ => self.push_dyn(DynValue::I128(v)),
		}

		Ok(())
	}

	#[inline]
	fn serialize_u8(self, v: u8) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut vec = Vec::with_capacity(self.cap_hint);
				vec.push(v);
				*self.col = Column::U8(vec);
			}
			Column::U8(vec) => vec.push(v),
			_ => self.push_dyn(DynValue::U64(u64::from(v))),
		}

		Ok(())
	}

	#[inline]
	fn serialize_u16(self, v: u16) -> Result<()> {
		self.push_uint(UintKind::U16, u64::from(v));
		Ok(())
	}

	#[inline]
	fn serialize_u32(self, v: u32) -> Result<()> {
		self.push_uint(UintKind::U32, u64::from(v));
		Ok(())
	}

	#[inline]
	fn serialize_u64(self, v: u64) -> Result<()> {
		self.push_uint(UintKind::U64, v);
		Ok(())
	}

	fn serialize_u128(self, v: u128) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut vec = Vec::with_capacity(self.cap_hint);
				vec.push(v);
				*self.col = Column::U128(vec);
			}
			Column::U128(vec) => vec.push(v),
			_ => self.push_dyn(DynValue::U128(v)),
		}

		Ok(())
	}

	#[inline]
	fn serialize_f32(self, v: f32) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut vec = Vec::with_capacity(self.cap_hint);
				vec.push(v);
				*self.col = Column::F32(vec);
			}
			Column::F32(vec) => vec.push(v),
			_ => self.push_dyn(DynValue::F32(v)),
		}

		Ok(())
	}

	#[inline]
	fn serialize_f64(self, v: f64) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut vec = Vec::with_capacity(self.cap_hint);
				vec.push(v);
				*self.col = Column::F64(vec);
			}
			Column::F64(vec) => vec.push(v),
			_ => self.push_dyn(DynValue::F64(v)),
		}

		Ok(())
	}

	#[inline]
	fn serialize_char(self, v: char) -> Result<()> {
		self.push_uint(UintKind::Char, u64::from(v as u32));
		Ok(())
	}

	#[inline]
	fn serialize_str(self, v: &str) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut arena = StrArena::with_capacity(
					self.cap_hint,
					self.cap_hint.saturating_mul(v.len().max(8)),
				);
				arena.push(v);
				*self.col = Column::Str(arena);
			}
			Column::Str(arena) => arena.push(v),
			_ => self.push_dyn(DynValue::Str(v.to_owned())),
		}

		Ok(())
	}

	fn serialize_bytes(self, v: &[u8]) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut arena = BytesArena::new();
				arena.push(v);
				*self.col = Column::Bytes(arena);
			}
			Column::Bytes(arena) => arena.push(v),
			_ => self.push_dyn(DynValue::Bytes(v.to_vec())),
		}

		Ok(())
	}

	#[inline]
	fn serialize_none(self) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut present = Vec::with_capacity(self.cap_hint);
				present.push(false);
				*self.col = Column::Option {
					present,
					inner: Box::new(Column::Empty),
				};
			}
			Column::Option { present, .. } => present.push(false),
			_ => self.push_dyn(DynValue::Null),
		}

		Ok(())
	}

	#[inline]
	fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut inner = Column::Empty;
				value.serialize(ColSerializer {
					col: &mut inner,
					human_readable: self.human_readable,
					cap_hint: self.cap_hint.min(64),
				})?;
				let mut present = Vec::with_capacity(self.cap_hint);
				present.push(true);
				*self.col = Column::Option {
					present,
					inner: Box::new(inner),
				};
				Ok(())
			}
			Column::Option { present, inner } => {
				present.push(true);
				value.serialize(ColSerializer {
					col: inner,
					human_readable: self.human_readable,
					cap_hint: 1,
				})
			}
			_ => {
				let tmp = serialize_to_column(value, self.human_readable)?;
				let mut cur = ColCursor::for_col(&tmp);
				let dv = extract_dyn_row(&tmp, &mut cur);
				self.push_dyn(dv);
				Ok(())
			}
		}
	}

	#[inline]
	fn serialize_unit(self) -> Result<()> {
		match self.col {
			Column::Empty => *self.col = Column::Unit(1),
			Column::Unit(n) => *n += 1,
			_ => self.push_dyn(DynValue::Null),
		}

		Ok(())
	}

	fn serialize_unit_struct(self, _name: &'static str) -> Result<()> {
		self.serialize_unit()
	}

	#[inline]
	fn serialize_unit_variant(
		self,
		_name: &'static str,
		variant_index: u32,
		variant: &'static str,
	) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut slots = Vec::with_capacity(self.cap_hint);
				slots.push(0);
				*self.col = Column::Enum(EnumCol {
					slots,
					variants: vec![VariantCol {
						index: variant_index,
						name: Cow::Borrowed(variant),
						payload: VariantPayloadCol::Unit(1),
					}],
				});
			}
			Column::Enum(e) => {
				if let Some(slot) = e.variants.iter().position(|v| v.index == variant_index) {
					if let VariantPayloadCol::Unit(n) = &mut e.variants[slot].payload {
						*n += 1;
						e.slots.push(slot as u64);
						return Ok(());
					}

					self.push_dyn(DynValue::Enum {
						index: variant_index,
						name: variant.to_owned(),
						payload: Box::new(DynValue::Null),
					});
					return Ok(());
				}

				let slot = e.variants.len();
				e.variants.push(VariantCol {
					index: variant_index,
					name: Cow::Borrowed(variant),
					payload: VariantPayloadCol::Unit(1),
				});
				e.slots.push(slot as u64);
			}
			_ => self.push_dyn(DynValue::Enum {
				index: variant_index,
				name: variant.to_owned(),
				payload: Box::new(DynValue::Null),
			}),
		}

		Ok(())
	}

	#[inline]
	fn serialize_newtype_struct<T: Serialize + ?Sized>(
		self,
		_name: &'static str,
		value: &T,
	) -> Result<()> {
		value.serialize(self)
	}

	fn serialize_newtype_variant<T: Serialize + ?Sized>(
		self,
		_name: &'static str,
		variant_index: u32,
		variant: &'static str,
		value: &T,
	) -> Result<()> {
		match self.col {
			Column::Empty => {
				let mut inner = Column::Empty;
				value.serialize(ColSerializer {
					col: &mut inner,
					human_readable: self.human_readable,
					cap_hint: self.cap_hint.min(64),
				})?;
				let mut slots = Vec::with_capacity(self.cap_hint);
				slots.push(0);
				*self.col = Column::Enum(EnumCol {
					slots,
					variants: vec![VariantCol {
						index: variant_index,
						name: Cow::Borrowed(variant),
						payload: VariantPayloadCol::Newtype(Box::new(inner)),
					}],
				});
				Ok(())
			}
			Column::Enum(e) => {
				if let Some(slot) = e.variants.iter().position(|v| v.index == variant_index) {
					if let VariantPayloadCol::Newtype(inner) = &mut e.variants[slot].payload {
						e.slots.push(slot as u64);
						return value.serialize(ColSerializer {
							col: inner,
							human_readable: self.human_readable,
							cap_hint: 1,
						});
					}

					let tmp = serialize_to_column(value, self.human_readable)?;
					let mut cur = ColCursor::for_col(&tmp);
					self.push_dyn(DynValue::Enum {
						index: variant_index,
						name: variant.to_owned(),
						payload: Box::new(extract_dyn_row(&tmp, &mut cur)),
					});
					return Ok(());
				}

				let mut inner = Column::Empty;
				value.serialize(ColSerializer {
					col: &mut inner,
					human_readable: self.human_readable,
					cap_hint: 1,
				})?;
				let slot = e.variants.len();
				e.variants.push(VariantCol {
					index: variant_index,
					name: Cow::Borrowed(variant),
					payload: VariantPayloadCol::Newtype(Box::new(inner)),
				});
				e.slots.push(slot as u64);
				Ok(())
			}
			_ => {
				let tmp = serialize_to_column(value, self.human_readable)?;
				let mut cur = ColCursor::for_col(&tmp);
				self.push_dyn(DynValue::Enum {
					index: variant_index,
					name: variant.to_owned(),
					payload: Box::new(extract_dyn_row(&tmp, &mut cur)),
				});
				Ok(())
			}
		}
	}

	fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq> {
		let elem_hint = len.unwrap_or(1).max(1);

		if matches!(self.col, Column::Empty) {
			*self.col = Column::Seq {
				lens: Vec::with_capacity(self.cap_hint),
				elem: Box::new(Column::Empty),
			};
		}

		match self.col {
			Column::Seq { lens, elem } => Ok(SeqSer {
				target: SeqTarget::Col { lens, elem },
				human_readable: self.human_readable,
				count: 0,
				elem_hint,
			}),
			other => {
				other.promote_to_dyn();
				Ok(SeqSer {
					target: SeqTarget::Dyn {
						col: other,
						items: Vec::with_capacity(len.unwrap_or(0)),
					},
					human_readable: self.human_readable,
					count: 0,
					elem_hint: 1,
				})
			}
		}
	}

	fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple> {
		match self.col {
			Column::Empty => {
				*self.col = Column::Tuple {
					rows: 0,
					elems: (0..len).map(|_| Column::Empty).collect(),
				};
				Ok(TupleSer {
					col: self.col,
					human_readable: self.human_readable,
					cap_hint: self.cap_hint,
					index: 0,
					dyn_items: None,
				})
			}
			Column::Tuple { elems, .. } if elems.len() == len => Ok(TupleSer {
				col: self.col,
				human_readable: self.human_readable,
				cap_hint: 1,
				index: 0,
				dyn_items: None,
			}),

			_ => {
				self.col.promote_to_dyn();
				Ok(TupleSer {
					col: self.col,
					human_readable: self.human_readable,
					cap_hint: 1,
					index: 0,
					dyn_items: Some(Vec::with_capacity(len)),
				})
			}
		}
	}

	fn serialize_tuple_struct(
		self,
		_name: &'static str,
		len: usize,
	) -> Result<Self::SerializeTupleStruct> {
		self.serialize_tuple(len)
	}

	fn serialize_tuple_variant(
		self,
		_name: &'static str,
		variant_index: u32,
		variant: &'static str,
		len: usize,
	) -> Result<Self::SerializeTupleVariant> {
		match self.col {
			Column::Empty => {
				let mut slots = Vec::with_capacity(self.cap_hint);
				slots.push(0);
				*self.col = Column::Enum(EnumCol {
					slots,
					variants: vec![VariantCol {
						index: variant_index,
						name: Cow::Borrowed(variant),
						payload: VariantPayloadCol::Tuple(
							(0..len).map(|_| Column::Empty).collect(),
						),
					}],
				});
				Ok(TupleVariantSer {
					col: self.col,
					slot: 0,
					field_idx: 0,
					human_readable: self.human_readable,
					dyn_fallback: None,
				})
			}
			Column::Enum(e) => {
				if let Some(slot) = e.variants.iter().position(|v| v.index == variant_index) {
					if let VariantPayloadCol::Tuple(cols) = &e.variants[slot].payload
						&& cols.len() == len
					{
						e.slots.push(slot as u64);
						return Ok(TupleVariantSer {
							col: self.col,
							slot,
							field_idx: 0,
							human_readable: self.human_readable,
							dyn_fallback: None,
						});
					}
					self.col.promote_to_dyn();
					return Ok(TupleVariantSer {
						col: self.col,
						slot: 0,
						field_idx: 0,
						human_readable: self.human_readable,
						dyn_fallback: Some((variant_index, variant.to_owned(), Vec::new())),
					});
				}

				let slot = e.variants.len();
				e.variants.push(VariantCol {
					index: variant_index,
					name: Cow::Borrowed(variant),
					payload: VariantPayloadCol::Tuple((0..len).map(|_| Column::Empty).collect()),
				});
				e.slots.push(slot as u64);
				Ok(TupleVariantSer {
					col: self.col,
					slot,
					field_idx: 0,
					human_readable: self.human_readable,
					dyn_fallback: None,
				})
			}
			_ => {
				self.col.promote_to_dyn();
				Ok(TupleVariantSer {
					col: self.col,
					slot: 0,
					field_idx: 0,
					human_readable: self.human_readable,
					dyn_fallback: Some((variant_index, variant.to_owned(), Vec::new())),
				})
			}
		}
	}

	fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap> {
		let entry_hint = len.unwrap_or(1).max(1);

		match self.col {
			Column::Empty => {
				*self.col = Column::Map {
					lens: Vec::with_capacity(self.cap_hint),
					keys: Box::new(Column::Empty),
					values: Box::new(Column::Empty),
				};
				Ok(MapSer {
					col: self.col,
					human_readable: self.human_readable,
					count: 0,
					entry_hint,
					dyn_entries: None,
					pending_key: None,
				})
			}
			Column::Map { .. } => Ok(MapSer {
				col: self.col,
				human_readable: self.human_readable,
				count: 0,
				entry_hint,
				dyn_entries: None,
				pending_key: None,
			}),
			_ => {
				self.col.promote_to_dyn();
				Ok(MapSer {
					col: self.col,
					human_readable: self.human_readable,
					count: 0,
					entry_hint: 1,
					dyn_entries: Some(Vec::with_capacity(len.unwrap_or(0))),
					pending_key: None,
				})
			}
		}
	}

	#[inline]
	fn serialize_struct(self, _name: &'static str, len: usize) -> Result<Self::SerializeStruct> {
		let is_first = matches!(self.col, Column::Empty);

		if is_first {
			*self.col = Column::Struct(StructCol {
				rows: 0,
				fields: Vec::with_capacity(len),
			});
		}

		match self.col {
			Column::Struct(s) => {
				let field_count = s.fields.len();
				Ok(StructSer {
					target: StructTarget::Col(s),
					human_readable: self.human_readable,
					cap_hint: if is_first { self.cap_hint } else { 1 },
					cursor: 0,
					seen: if is_first {
						SeenBits::Inline(0)
					} else {
						SeenBits::new(field_count)
					},

					is_first,
				})
			}
			other => {
				other.promote_to_dyn();
				Ok(StructSer {
					target: StructTarget::Dyn {
						col: other,
						entries: Vec::with_capacity(len),
					},
					human_readable: self.human_readable,
					cap_hint: 1,
					cursor: 0,
					seen: SeenBits::Inline(0),
					is_first: false,
				})
			}
		}
	}

	fn serialize_struct_variant(
		self,
		_name: &'static str,
		variant_index: u32,
		variant: &'static str,
		len: usize,
	) -> Result<Self::SerializeStructVariant> {
		match self.col {
			Column::Empty => {
				let mut slots = Vec::with_capacity(self.cap_hint);
				slots.push(0);
				*self.col = Column::Enum(EnumCol {
					slots,
					variants: vec![VariantCol {
						index: variant_index,
						name: Cow::Borrowed(variant),
						payload: VariantPayloadCol::Struct(StructCol {
							rows: 0,
							fields: Vec::with_capacity(len),
						}),
					}],
				});
				Ok(StructVariantSer {
					col: self.col,
					slot: 0,
					human_readable: self.human_readable,
					cap_hint: self.cap_hint.min(64),
					cursor: 0,
					seen: SeenBits::Inline(0),
					is_first: true,
					dyn_fallback: None,
				})
			}
			Column::Enum(e) => {
				if let Some(slot) = e.variants.iter().position(|v| v.index == variant_index) {
					if let VariantPayloadCol::Struct(s) = &e.variants[slot].payload {
						let n = s.fields.len();
						e.slots.push(slot as u64);
						return Ok(StructVariantSer {
							col: self.col,
							slot,
							human_readable: self.human_readable,
							cap_hint: 1,
							cursor: 0,
							seen: SeenBits::new(n),
							is_first: false,
							dyn_fallback: None,
						});
					}

					self.col.promote_to_dyn();
					return Ok(StructVariantSer {
						col: self.col,
						slot: 0,
						human_readable: self.human_readable,
						cap_hint: 1,
						cursor: 0,
						seen: SeenBits::Inline(0),
						is_first: false,
						dyn_fallback: Some((variant_index, variant.to_owned(), Vec::new())),
					});
				}

				let slot = e.variants.len();
				e.variants.push(VariantCol {
					index: variant_index,
					name: Cow::Borrowed(variant),
					payload: VariantPayloadCol::Struct(StructCol {
						rows: 0,
						fields: Vec::with_capacity(len),
					}),
				});
				e.slots.push(slot as u64);
				Ok(StructVariantSer {
					col: self.col,
					slot,
					human_readable: self.human_readable,
					cap_hint: 1,
					cursor: 0,
					seen: SeenBits::Inline(0),
					is_first: true,
					dyn_fallback: None,
				})
			}
			_ => {
				self.col.promote_to_dyn();
				Ok(StructVariantSer {
					col: self.col,
					slot: 0,
					human_readable: self.human_readable,
					cap_hint: 1,
					cursor: 0,
					seen: SeenBits::Inline(0),
					is_first: false,
					dyn_fallback: Some((variant_index, variant.to_owned(), Vec::new())),
				})
			}
		}
	}
}

enum SeqTarget<'a> {
	Col {
		lens: &'a mut Vec<u64>,
		elem: &'a mut Column,
	},
	Dyn {
		col: &'a mut Column,
		items: Vec<DynValue>,
	},
}

struct SeqSer<'a> {
	target: SeqTarget<'a>,
	human_readable: bool,
	count: u64,
	elem_hint: usize,
}

impl ser::SerializeSeq for SeqSer<'_> {
	type Ok = ();
	type Error = Error;

	#[inline]
	fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		match &mut self.target {
			SeqTarget::Col { elem, .. } => {
				let hint = if self.count == 0 { self.elem_hint } else { 1 };
				value.serialize(ColSerializer {
					col: elem,
					human_readable: self.human_readable,
					cap_hint: hint,
				})?;
				self.count += 1;
				Ok(())
			}
			SeqTarget::Dyn { items, .. } => {
				let tmp = serialize_to_column(value, self.human_readable)?;
				let mut cur = ColCursor::for_col(&tmp);
				items.push(extract_dyn_row(&tmp, &mut cur));
				Ok(())
			}
		}
	}

	#[inline]
	fn end(self) -> Result<()> {
		match self.target {
			SeqTarget::Col { lens, .. } => {
				lens.push(self.count);
			}
			SeqTarget::Dyn { col, items } => {
				if let Column::Dyn(v) = col {
					v.push(DynValue::Seq(items));
				}
			}
		}

		Ok(())
	}
}

struct TupleSer<'a> {
	col: &'a mut Column,
	human_readable: bool,
	cap_hint: usize,
	index: usize,
	dyn_items: Option<Vec<DynValue>>,
}

impl ser::SerializeTuple for TupleSer<'_> {
	type Ok = ();
	type Error = Error;

	#[inline]
	fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		if let Some(items) = &mut self.dyn_items {
			let tmp = serialize_to_column(value, self.human_readable)?;
			let mut cur = ColCursor::for_col(&tmp);
			items.push(extract_dyn_row(&tmp, &mut cur));

			return Ok(());
		}

		if let Column::Tuple { elems, .. } = self.col {
			value.serialize(ColSerializer {
				col: &mut elems[self.index],
				human_readable: self.human_readable,
				cap_hint: self.cap_hint,
			})?;
			self.index += 1;
		}

		Ok(())
	}

	fn end(self) -> Result<()> {
		if let Some(items) = self.dyn_items {
			if let Column::Dyn(v) = self.col {
				v.push(DynValue::Seq(items));
			}

			return Ok(());
		}

		if let Column::Tuple { rows, .. } = self.col {
			*rows += 1;
		}

		Ok(())
	}
}

impl ser::SerializeTupleStruct for TupleSer<'_> {
	type Ok = ();
	type Error = Error;

	fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		ser::SerializeTuple::serialize_element(self, value)
	}

	fn end(self) -> Result<()> {
		ser::SerializeTuple::end(self)
	}
}

struct TupleVariantSer<'a> {
	col: &'a mut Column,
	slot: usize,
	field_idx: usize,
	human_readable: bool,
	dyn_fallback: Option<(u32, String, Vec<DynValue>)>,
}

impl ser::SerializeTupleVariant for TupleVariantSer<'_> {
	type Ok = ();
	type Error = Error;

	fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		if let Some((_, _, items)) = &mut self.dyn_fallback {
			let tmp = serialize_to_column(value, self.human_readable)?;
			let mut cur = ColCursor::for_col(&tmp);
			items.push(extract_dyn_row(&tmp, &mut cur));

			return Ok(());
		}

		if let Column::Enum(e) = self.col
			&& let VariantPayloadCol::Tuple(cols) = &mut e.variants[self.slot].payload
		{
			value.serialize(ColSerializer {
				col: &mut cols[self.field_idx],
				human_readable: self.human_readable,
				cap_hint: 1,
			})?;

			self.field_idx += 1;
		}
		Ok(())
	}

	fn end(self) -> Result<()> {
		if let Some((index, name, items)) = self.dyn_fallback
			&& let Column::Dyn(v) = self.col
		{
			v.push(DynValue::Enum {
				index,
				name,
				payload: Box::new(DynValue::Seq(items)),
			});
		}
		Ok(())
	}
}

struct MapSer<'a> {
	col: &'a mut Column,
	human_readable: bool,
	count: u64,
	entry_hint: usize,
	dyn_entries: Option<Vec<(DynValue, DynValue)>>,
	pending_key: Option<DynValue>,
}

impl ser::SerializeMap for MapSer<'_> {
	type Ok = ();
	type Error = Error;

	fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<()> {
		if self.dyn_entries.is_some() {
			let tmp = serialize_to_column(key, self.human_readable)?;
			let mut cur = ColCursor::for_col(&tmp);
			self.pending_key = Some(extract_dyn_row(&tmp, &mut cur));

			return Ok(());
		}

		if let Column::Map { keys, .. } = self.col {
			let hint = if self.count == 0 { self.entry_hint } else { 1 };
			key.serialize(ColSerializer {
				col: keys,
				human_readable: self.human_readable,
				cap_hint: hint,
			})?;
		}

		Ok(())
	}

	fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		if let Some(entries) = &mut self.dyn_entries {
			let tmp = serialize_to_column(value, self.human_readable)?;
			let mut cur = ColCursor::for_col(&tmp);
			let k = self.pending_key.take().unwrap_or(DynValue::Null);
			entries.push((k, extract_dyn_row(&tmp, &mut cur)));

			return Ok(());
		}

		if let Column::Map { values, .. } = self.col {
			let hint = if self.count == 0 { self.entry_hint } else { 1 };

			value.serialize(ColSerializer {
				col: values,
				human_readable: self.human_readable,
				cap_hint: hint,
			})?;
			self.count += 1;
		}

		Ok(())
	}

	fn end(self) -> Result<()> {
		if let Some(entries) = self.dyn_entries {
			if let Column::Dyn(v) = self.col {
				v.push(DynValue::Map(entries));
			}

			return Ok(());
		}

		if let Column::Map { lens, .. } = self.col {
			lens.push(self.count);
		}

		Ok(())
	}
}

#[inline]
fn find_field_idx(fields: &[FieldCol], cursor: &mut usize, key: &'static str) -> Option<usize> {
	// Fast path (99.99% of Rust structs): fields arrive in exact declaration order.
	let c = *cursor;

	if let Some(f) = fields.get(c)
		&& (f.name.as_ptr() == key.as_ptr() || f.name.as_ref() == key)
	{
		*cursor = c + 1;

		return Some(c);
	}
	let found = fields
		.iter()
		.position(|f| f.name.as_ptr() == key.as_ptr() || f.name.as_ref() == key)?;
	*cursor = found + 1;
	Some(found)
}

struct StructRowState<'a> {
	cursor: &'a mut usize,
	seen: &'a mut SeenBits,
	is_first: bool,
	cap_hint: usize,
	human_readable: bool,
}

#[inline]
fn struct_push_field<T: Serialize + ?Sized>(
	s: &mut StructCol,
	state: &mut StructRowState<'_>,
	key: &'static str,
	value: &T,
) -> Result<()> {
	if state.is_first {
		let mut col = Column::Empty;
		value.serialize(ColSerializer {
			col: &mut col,
			human_readable: state.human_readable,
			cap_hint: state.cap_hint,
		})?;
		let idx = s.fields.len();
		s.fields.push(FieldCol {
			name: Cow::Borrowed(key),
			present: None,
			col,
		});
		state.seen.mark(idx);
		*state.cursor = idx + 1;

		return Ok(());
	}

	if let Some(idx) = find_field_idx(&s.fields, state.cursor, key) {
		state.seen.mark(idx);
		let field = &mut s.fields[idx];

		if let Some(pres) = &mut field.present {
			pres.push(true);
		}
		return value.serialize(ColSerializer {
			col: &mut field.col,
			human_readable: state.human_readable,
			cap_hint: 1,
		});
	}

	// Late-appearing field (e.g. untagged enum of differing structs or dynamic skip).
	let mut pres = vec![false; s.rows];
	pres.push(true);
	let mut col = Column::Empty;
	value.serialize(ColSerializer {
		col: &mut col,
		human_readable: state.human_readable,
		cap_hint: 1,
	})?;
	let idx = s.fields.len();
	s.fields.push(FieldCol {
		name: Cow::Borrowed(key),
		present: Some(pres),
		col,
	});
	state.seen.mark(idx);
	*state.cursor = idx + 1;
	Ok(())
}

fn struct_skip_field(
	s: &mut StructCol,
	cursor: &mut usize,
	seen: &mut SeenBits,
	is_first: bool,
	cap_hint: usize,
	key: &'static str,
) {
	if is_first {
		let mut pres = Vec::with_capacity(cap_hint);
		pres.push(false);
		let idx = s.fields.len();
		s.fields.push(FieldCol {
			name: Cow::Borrowed(key),
			present: Some(pres),
			col: Column::Empty,
		});
		seen.mark(idx);
		*cursor = idx + 1;

		return;
	}

	if let Some(idx) = find_field_idx(&s.fields, cursor, key) {
		seen.mark(idx);
		let field = &mut s.fields[idx];
		let pres = field.present.get_or_insert_with(|| vec![true; s.rows]);
		pres.push(false);
	} else {
		let pres = vec![false; s.rows + 1];
		let idx = s.fields.len();

		s.fields.push(FieldCol {
			name: Cow::Borrowed(key),
			present: Some(pres),
			col: Column::Empty,
		});
		seen.mark(idx);
		*cursor = idx + 1;
	}
}

#[inline]
fn struct_finish_row(s: &mut StructCol, seen: &SeenBits, is_first: bool) {
	if !is_first && !seen.all_seen(s.fields.len()) {
		for (idx, field) in s.fields.iter_mut().enumerate() {
			if !seen.is_seen(idx) {
				let pres = field.present.get_or_insert_with(|| vec![true; s.rows]);
				pres.push(false);
			}
		}
	}

	s.rows += 1;
}

enum StructTarget<'a> {
	Col(&'a mut StructCol),
	Dyn {
		col: &'a mut Column,
		entries: Vec<(DynValue, DynValue)>,
	},
}

struct StructSer<'a> {
	target: StructTarget<'a>,
	human_readable: bool,
	cap_hint: usize,
	cursor: usize,
	seen: SeenBits,
	is_first: bool,
}

impl ser::SerializeStruct for StructSer<'_> {
	type Ok = ();
	type Error = Error;

	#[inline]
	fn serialize_field<T: Serialize + ?Sized>(
		&mut self,
		key: &'static str,
		value: &T,
	) -> Result<()> {
		match &mut self.target {
			StructTarget::Col(s) => struct_push_field(
				s,
				&mut StructRowState {
					cursor: &mut self.cursor,
					seen: &mut self.seen,
					is_first: self.is_first,
					cap_hint: self.cap_hint,
					human_readable: self.human_readable,
				},
				key,
				value,
			),
			StructTarget::Dyn { entries, .. } => {
				let tmp = serialize_to_column(value, self.human_readable)?;
				let mut cur = ColCursor::for_col(&tmp);
				entries.push((
					DynValue::Str(key.to_owned()),
					extract_dyn_row(&tmp, &mut cur),
				));
				Ok(())
			}
		}
	}

	fn skip_field(&mut self, key: &'static str) -> Result<()> {
		if let StructTarget::Col(s) = &mut self.target {
			struct_skip_field(
				s,
				&mut self.cursor,
				&mut self.seen,
				self.is_first,
				self.cap_hint,
				key,
			);
		}

		Ok(())
	}

	#[inline]
	fn end(self) -> Result<()> {
		match self.target {
			StructTarget::Col(s) => struct_finish_row(s, &self.seen, self.is_first),
			StructTarget::Dyn { col, entries } => {
				if let Column::Dyn(v) = col {
					v.push(DynValue::Map(entries));
				}
			}
		}

		Ok(())
	}
}

struct StructVariantSer<'a> {
	col: &'a mut Column,
	slot: usize,
	human_readable: bool,
	cap_hint: usize,
	cursor: usize,
	seen: SeenBits,
	is_first: bool,
	dyn_fallback: Option<DynStructVariant>,
}

impl ser::SerializeStructVariant for StructVariantSer<'_> {
	type Ok = ();
	type Error = Error;

	#[inline]
	fn serialize_field<T: Serialize + ?Sized>(
		&mut self,
		key: &'static str,
		value: &T,
	) -> Result<()> {
		if let Some((_, _, entries)) = &mut self.dyn_fallback {
			let tmp = serialize_to_column(value, self.human_readable)?;
			let mut cur = ColCursor::for_col(&tmp);
			entries.push((
				DynValue::Str(key.to_owned()),
				extract_dyn_row(&tmp, &mut cur),
			));

			return Ok(());
		}

		if let Column::Enum(e) = self.col
			&& let VariantPayloadCol::Struct(s) = &mut e.variants[self.slot].payload
		{
			struct_push_field(
				s,
				&mut StructRowState {
					cursor: &mut self.cursor,
					seen: &mut self.seen,
					is_first: self.is_first,
					cap_hint: self.cap_hint,
					human_readable: self.human_readable,
				},
				key,
				value,
			)?;
		}
		Ok(())
	}

	fn skip_field(&mut self, key: &'static str) -> Result<()> {
		if self.dyn_fallback.is_some() {
			return Ok(());
		}

		if let Column::Enum(e) = self.col
			&& let VariantPayloadCol::Struct(s) = &mut e.variants[self.slot].payload
		{
			struct_skip_field(
				s,
				&mut self.cursor,
				&mut self.seen,
				self.is_first,
				self.cap_hint,
				key,
			);
		}
		Ok(())
	}

	#[inline]
	fn end(self) -> Result<()> {
		if let Some((index, name, entries)) = self.dyn_fallback {
			if let Column::Dyn(v) = self.col {
				v.push(DynValue::Enum {
					index,
					name,
					payload: Box::new(DynValue::Map(entries)),
				});
			}

			return Ok(());
		}

		if let Column::Enum(e) = self.col
			&& let VariantPayloadCol::Struct(s) = &mut e.variants[self.slot].payload
		{
			struct_finish_row(s, &self.seen, self.is_first);
		}
		Ok(())
	}
}

/// Accumulates an untyped `serde_json::Value` directly into a typed columnar
/// [`Column`] where JSON objects become [`Column::Struct`] (so arrays of JSON
/// objects receive full adaptive Struct-of-Arrays columnar encoding instead of
/// repeating field keys per row as `Map<Str, Dyn>`).
#[cfg(feature = "json")]
#[must_use]
pub fn json_value_to_column(value: &serde_json::Value) -> Column {
	let mut col = Column::Empty;
	push_json_value(&mut col, value, 1);
	col
}

#[cfg(feature = "json")]
const MAX_JSON_STRUCT_FIELDS: usize = 256;
#[cfg(feature = "json")]
const MAX_SAFE_F64_INT: i64 = 9_007_199_254_740_992; // 2^53

#[cfg(feature = "json")]
fn push_json_value(col: &mut Column, value: &serde_json::Value, cap_hint: usize) {
	use serde_json::Value;

	if let Column::Dyn(v) = col {
		v.push(DynValue::from_json(value));

		return;
	}

	if matches!(value, Value::Null) {
		match col {
			Column::Empty => {
				let mut present = Vec::with_capacity(cap_hint);
				present.push(false);
				*col = Column::Option {
					present,
					inner: Box::new(Column::Empty),
				};
			}
			Column::Option { present, .. } => present.push(false),
			_ => {
				let n = col.len();
				let prev = core::mem::replace(col, Column::Empty);
				let mut present = Vec::with_capacity(n + 1);
				present.resize(n, true);
				present.push(false);
				*col = Column::Option {
					present,
					inner: Box::new(prev),
				};
			}
		}

		return;
	}

	if let Column::Option { present, inner } = col {
		present.push(true);
		push_json_value(inner, value, 1);

		return;
	}

	match value {
		Value::Null => unreachable!(),

		Value::Bool(b) => match col {
			Column::Empty => {
				let mut v = Vec::with_capacity(cap_hint);
				v.push(*b);
				*col = Column::Bool(v);
			}
			Column::Bool(v) => v.push(*b),
			_ => push_json_dyn(col, value),
		},

		Value::Number(num) => push_json_number(col, num, cap_hint),

		Value::String(s) => match col {
			Column::Empty => {
				let mut arena = StrArena::with_capacity(cap_hint, cap_hint.saturating_mul(16));
				arena.push(s);
				*col = Column::Str(arena);
			}
			Column::Str(arena) => arena.push(s),
			_ => push_json_dyn(col, value),
		},

		Value::Array(items) => push_json_array(col, items, cap_hint),
		Value::Object(map) => push_json_object(col, map, cap_hint),
	}
}

#[cfg(feature = "json")]
fn push_json_dyn(col: &mut Column, value: &serde_json::Value) {
	col.promote_to_dyn();

	if let Column::Dyn(v) = col {
		v.push(DynValue::from_json(value));
	}
}

#[cfg(feature = "json")]
fn push_json_number(col: &mut Column, num: &serde_json::Number, cap_hint: usize) {
	if let Some(i) = num.as_i64() {
		match col {
			Column::Empty => {
				let mut vals = Vec::with_capacity(cap_hint);
				vals.push(i);
				*col = Column::Int {
					kind: IntKind::I64,
					vals,
				};
			}
			Column::Int { vals, .. } => vals.push(i),

			Column::Uint { vals, .. } if i >= 0 => vals.push(i as u64),

			Column::Uint { vals, .. } if vals.iter().all(|&u| i64::try_from(u).is_ok()) => {
				let mut signed: Vec<i64> = vals.iter().map(|&u| u as i64).collect();
				signed.push(i);
				*col = Column::Int {
					kind: IntKind::I64,
					vals: signed,
				};
			}

			Column::F64(vals) if (-MAX_SAFE_F64_INT..=MAX_SAFE_F64_INT).contains(&i) => {
				vals.push(i as f64);
			}

			_ => push_json_dyn(col, &serde_json::Value::Number(num.clone())),
		}

		return;
	}

	if let Some(u) = num.as_u64() {
		match col {
			Column::Empty => {
				let mut vals = Vec::with_capacity(cap_hint);
				vals.push(u);
				*col = Column::Uint {
					kind: UintKind::U64,
					vals,
				};
			}
			Column::Uint { vals, .. } => vals.push(u),

			Column::Int { vals, .. } if vals.iter().all(|&x| x >= 0) => {
				let mut unsigned: Vec<u64> = vals.iter().map(|&x| x as u64).collect();
				unsigned.push(u);
				*col = Column::Uint {
					kind: UintKind::U64,
					vals: unsigned,
				};
			}

			_ => push_json_dyn(col, &serde_json::Value::Number(num.clone())),
		}

		return;
	}

	let f = num.as_f64().unwrap_or(0.0);

	match col {
		Column::Empty => {
			let mut vals = Vec::with_capacity(cap_hint);
			vals.push(f);
			*col = Column::F64(vals);
		}
		Column::F64(vals) => vals.push(f),
		Column::Int { vals, .. }
			if vals
				.iter()
				.all(|&x| (-MAX_SAFE_F64_INT..=MAX_SAFE_F64_INT).contains(&x)) =>
		{
			let mut floats: Vec<f64> = vals.iter().map(|&x| x as f64).collect();
			floats.push(f);
			*col = Column::F64(floats);
		}

		Column::Uint { vals, .. } if vals.iter().all(|&x| x <= MAX_SAFE_F64_INT as u64) => {
			let mut floats: Vec<f64> = vals.iter().map(|&x| x as f64).collect();
			floats.push(f);
			*col = Column::F64(floats);
		}

		_ => push_json_dyn(col, &serde_json::Value::Number(num.clone())),
	}
}

#[cfg(feature = "json")]
fn push_json_array(col: &mut Column, items: &[serde_json::Value], cap_hint: usize) {
	if matches!(col, Column::Empty) {
		let mut lens = Vec::with_capacity(cap_hint);
		lens.push(items.len() as u64);
		let mut elem = Column::Empty;

		for item in items {
			push_json_value(&mut elem, item, items.len().max(1));
		}
		*col = Column::Seq {
			lens,
			elem: Box::new(elem),
		};

		return;
	}

	if let Column::Seq { lens, elem } = col {
		lens.push(items.len() as u64);

		for item in items {
			push_json_value(elem, item, 1);
		}

		return;
	}

	push_json_dyn(col, &serde_json::Value::Array(items.to_vec()));
}

#[cfg(feature = "json")]
fn push_json_object(
	col: &mut Column,
	map: &serde_json::Map<String, serde_json::Value>,
	cap_hint: usize,
) {
	if matches!(col, Column::Empty) {
		if map.len() > MAX_JSON_STRUCT_FIELDS {
			push_json_dyn(col, &serde_json::Value::Object(map.clone()));

			return;
		}

		let mut fields = Vec::with_capacity(map.len());

		for (k, v) in map {
			let mut fcol = Column::Empty;
			push_json_value(&mut fcol, v, cap_hint);

			fields.push(FieldCol {
				name: Cow::Owned(k.clone()),
				present: None,
				col: fcol,
			});
		}
		*col = Column::Struct(StructCol { rows: 1, fields });

		return;
	}

	if let Column::Struct(s) = col {
		// Guard against pathological arrays of dynamic maps with disjoint random keys.
		let cap_bound = if s.fields.len() + map.len() <= MAX_JSON_STRUCT_FIELDS {
			s.fields.len() + map.len()
		} else {
			let mut new_keys = 0usize;
			let mut check_cursor = 0usize;

			for k in map.keys() {
				if let Some(f) = s.fields.get(check_cursor)
					&& f.name.as_ref() == k.as_str()
				{
					check_cursor += 1;
				} else if let Some(idx) =
					s.fields.iter().position(|f| f.name.as_ref() == k.as_str())
				{
					check_cursor = idx + 1;
				} else {
					new_keys += 1;
				}
			}

			if s.fields.len() + new_keys > MAX_JSON_STRUCT_FIELDS {
				push_json_dyn(col, &serde_json::Value::Object(map.clone()));

				return;
			}
			s.fields.len() + new_keys
		};

		let mut seen = SeenBits::new(cap_bound);
		let mut cursor = 0usize;

		for (k, v) in map {
			let found = if let Some(f) = s.fields.get(cursor)
				&& f.name.as_ref() == k.as_str()
			{
				let idx = cursor;
				cursor += 1;
				Some(idx)
			} else if let Some(idx) = s.fields.iter().position(|f| f.name.as_ref() == k.as_str()) {
				cursor = idx + 1;

				Some(idx)
			} else {
				None
			};

			if let Some(idx) = found {
				seen.mark(idx);
				let field = &mut s.fields[idx];

				if let Some(pres) = &mut field.present {
					pres.push(true);
				}

				push_json_value(&mut field.col, v, 1);
			} else {
				let mut pres = vec![false; s.rows];

				pres.push(true);
				let mut fcol = Column::Empty;
				push_json_value(&mut fcol, v, 1);
				let idx = s.fields.len();
				s.fields.push(FieldCol {
					name: Cow::Owned(k.clone()),
					present: Some(pres),
					col: fcol,
				});
				seen.mark(idx);
				cursor = idx + 1;
			}
		}

		struct_finish_row(s, &seen, false);

		return;
	}

	push_json_dyn(col, &serde_json::Value::Object(map.clone()));
}
