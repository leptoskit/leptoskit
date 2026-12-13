//! Zero-column streaming `serde::Serializer` writing row-mode LKW v1 payloads
//! directly into a byte buffer while building the canonical [`SchemaTable`],
//! delegating columnar sequences (`len >= 4`) to [`ColSerializer`] and using a
//! tight `Vec<u8>` fast path for raw byte sequences.

use alloc::borrow::Cow;
use alloc::vec;
use alloc::vec::Vec;

use serde::Serialize;
use serde::ser;

use crate::Error;
use crate::Limits;
use crate::Result;
use crate::column::COLUMNAR_THRESHOLD;
use crate::column::ColCursor;
use crate::column::Column;
use crate::column::decode::decode_row_into;
use crate::column::decode::empty_col_for_type;
use crate::column::encode::encode_column;
use crate::column::encode::encode_row;
use crate::column::leaf::encode_u8_col;
use crate::schema::FieldDef;
use crate::schema::SchemaTable;
use crate::schema::TypeDef;
use crate::schema::TypeId;
use crate::schema::VariantDef;
use crate::schema::VariantKind;
use crate::schema::builtin;
use crate::ser::serialize_into_column;
use crate::varint::Cursor;
use crate::varint::write_svarint;
use crate::varint::write_svarint128;
use crate::varint::write_uvarint;
use crate::varint::write_uvarint128;

/// Serializes one root value directly into `out` while populating `table`.
pub(crate) fn serialize_direct<T: Serialize + ?Sized>(
	value: &T,
	table: &mut SchemaTable,
	out: &mut Vec<u8>,
	human_readable: bool,
) -> Result<TypeId> {
	value.serialize(DirectSerializer {
		table,
		out,
		human_readable,
	})
}

// ---------------------------------------------------------------------------
// Stack-allocated struct header bitmask (0 heap allocs for <= 64 flag bits)
// ---------------------------------------------------------------------------

enum MaskBits {
	Inline { bits: u64, count: usize },
	Heap { bytes: Vec<u8>, count: usize },
}

impl MaskBits {
	#[inline]
	const fn new() -> Self {
		Self::Inline { bits: 0, count: 0 }
	}

	#[inline]
	fn push(&mut self, val: bool) {
		match self {
			Self::Inline { bits, count } => {
				if *count < 64 {
					if val {
						*bits |= 1u64 << *count;
					}
					*count += 1;
				} else {
					let mut bytes = Vec::with_capacity(16);
					bytes.extend_from_slice(&bits.to_le_bytes());
					bytes.push(u8::from(val));
					*self = Self::Heap { bytes, count: 65 };
				}
			}
			Self::Heap { bytes, count } => {
				let byte_idx = *count >> 3;
				if byte_idx >= bytes.len() {
					bytes.push(0);
				}
				if val {
					bytes[byte_idx] |= 1u8 << (*count & 7);
				}
				*count += 1;
			}
		}
	}

	#[inline]
	fn byte_len(&self) -> usize {
		match self {
			Self::Inline { count, .. } | Self::Heap { count, .. } => count.div_ceil(8),
		}
	}

	#[inline]
	fn insert_at(&self, out: &mut Vec<u8>, start_pos: usize) {
		let mlen = self.byte_len();

		if mlen == 0 {
			return;
		}

		let old_len = out.len();
		out.resize(old_len + mlen, 0);
		out.copy_within(start_pos..old_len, start_pos + mlen);

		match self {
			Self::Inline { bits, .. } => {
				let le = bits.to_le_bytes();
				out[start_pos..start_pos + mlen].copy_from_slice(&le[..mlen]);
			}
			Self::Heap { bytes, .. } => {
				out[start_pos..start_pos + mlen].copy_from_slice(&bytes[..mlen]);
			}
		}
	}
}

// ---------------------------------------------------------------------------
// Direct row-mode serializer
// ---------------------------------------------------------------------------

struct DirectSerializer<'a> {
	table: &'a mut SchemaTable,
	out: &'a mut Vec<u8>,
	human_readable: bool,
}

impl<'a> ser::Serializer for DirectSerializer<'a> {
	type Ok = TypeId;
	type Error = Error;

	type SerializeSeq = DirectSeqSer<'a>;
	type SerializeTuple = DirectTupleSer<'a>;
	type SerializeTupleStruct = DirectTupleSer<'a>;
	type SerializeTupleVariant = DirectTupleVariantSer<'a>;
	type SerializeMap = DirectMapSer<'a>;
	type SerializeStruct = DirectStructSer<'a>;
	type SerializeStructVariant = DirectStructVariantSer<'a>;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	#[inline]
	fn serialize_bool(self, v: bool) -> Result<TypeId> {
		self.out.push(u8::from(v));
		Ok(builtin::BOOL)
	}

	#[inline]
	fn serialize_i8(self, v: i8) -> Result<TypeId> {
		self.out.push(v as u8);
		Ok(builtin::I8)
	}

	#[inline]
	fn serialize_i16(self, v: i16) -> Result<TypeId> {
		write_svarint(self.out, i64::from(v));
		Ok(builtin::I16)
	}

	#[inline]
	fn serialize_i32(self, v: i32) -> Result<TypeId> {
		write_svarint(self.out, i64::from(v));
		Ok(builtin::I32)
	}

	#[inline]
	fn serialize_i64(self, v: i64) -> Result<TypeId> {
		write_svarint(self.out, v);
		Ok(builtin::I64)
	}

	fn serialize_i128(self, v: i128) -> Result<TypeId> {
		write_svarint128(self.out, v);
		Ok(builtin::I128)
	}

	#[inline]
	fn serialize_u8(self, v: u8) -> Result<TypeId> {
		self.out.push(v);
		Ok(builtin::U8)
	}

	#[inline]
	fn serialize_u16(self, v: u16) -> Result<TypeId> {
		write_uvarint(self.out, u64::from(v));
		Ok(builtin::U16)
	}

	#[inline]
	fn serialize_u32(self, v: u32) -> Result<TypeId> {
		write_uvarint(self.out, u64::from(v));
		Ok(builtin::U32)
	}

	#[inline]
	fn serialize_u64(self, v: u64) -> Result<TypeId> {
		write_uvarint(self.out, v);
		Ok(builtin::U64)
	}

	fn serialize_u128(self, v: u128) -> Result<TypeId> {
		write_uvarint128(self.out, v);
		Ok(builtin::U128)
	}

	#[inline]
	fn serialize_f32(self, v: f32) -> Result<TypeId> {
		self.out.extend_from_slice(&v.to_le_bytes());
		Ok(builtin::F32)
	}

	#[inline]
	fn serialize_f64(self, v: f64) -> Result<TypeId> {
		self.out.extend_from_slice(&v.to_le_bytes());
		Ok(builtin::F64)
	}

	#[inline]
	fn serialize_char(self, v: char) -> Result<TypeId> {
		write_uvarint(self.out, u64::from(v as u32));
		Ok(builtin::CHAR)
	}

	#[inline]
	fn serialize_str(self, v: &str) -> Result<TypeId> {
		write_uvarint(self.out, v.len() as u64);
		self.out.extend_from_slice(v.as_bytes());
		Ok(builtin::STR)
	}

	fn serialize_bytes(self, v: &[u8]) -> Result<TypeId> {
		write_uvarint(self.out, v.len() as u64);
		self.out.extend_from_slice(v);
		Ok(builtin::BYTES)
	}

	#[inline]
	fn serialize_none(self) -> Result<TypeId> {
		self.out.push(0);
		Ok(self.table.intern(TypeDef::Option(builtin::UNIT)))
	}

	#[inline]
	fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<TypeId> {
		self.out.push(1);
		let inner = value.serialize(DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		})?;
		Ok(self.table.intern(TypeDef::Option(inner)))
	}

	#[inline]
	fn serialize_unit(self) -> Result<TypeId> {
		Ok(builtin::UNIT)
	}

	fn serialize_unit_struct(self, _name: &'static str) -> Result<TypeId> {
		Ok(builtin::UNIT)
	}

	#[inline]
	fn serialize_unit_variant(
		self,
		_name: &'static str,
		variant_index: u32,
		variant: &'static str,
	) -> Result<TypeId> {
		self.out.push(0); // slot 0
		Ok(self.table.intern(TypeDef::Enum(vec![VariantDef {
			index: variant_index,
			name: Cow::Borrowed(variant),
			kind: VariantKind::Unit,
		}])))
	}

	#[inline]
	fn serialize_newtype_struct<T: Serialize + ?Sized>(
		self,
		_name: &'static str,
		value: &T,
	) -> Result<TypeId> {
		value.serialize(self)
	}

	fn serialize_newtype_variant<T: Serialize + ?Sized>(
		self,
		_name: &'static str,
		variant_index: u32,
		variant: &'static str,
		value: &T,
	) -> Result<TypeId> {
		self.out.push(0); // slot 0
		let inner = value.serialize(DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		})?;
		Ok(self.table.intern(TypeDef::Enum(vec![VariantDef {
			index: variant_index,
			name: Cow::Borrowed(variant),
			kind: VariantKind::Newtype(inner),
		}])))
	}

	fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq> {
		let state = match len {
			Some(0) => SeqState::Empty,
			Some(1) => {
				self.out.push(2); // (1 << 1) | 0
				SeqState::Single {
					elem_ty: builtin::UNIT,
				}
			}

			Some(n) if n < COLUMNAR_THRESHOLD => SeqState::SmallWaitFirst { expected: n },
			Some(n) => SeqState::ColWaitFirst { hint: n },
			None => SeqState::Col {
				col: Column::Empty,
				count: 0,
				hint: 1,
			},
		};

		Ok(DirectSeqSer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
			state,
		})
	}

	fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple> {
		Ok(DirectTupleSer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
			elem_tys: Vec::with_capacity(len),
		})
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
		self.out.push(0); // slot 0
		Ok(DirectTupleVariantSer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
			variant_index,
			variant,
			elem_tys: Vec::with_capacity(len),
		})
	}

	fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap> {
		let state = match len {
			Some(0) => MapState::Empty,
			Some(1) => {
				self.out.push(2); // (1 << 1) | 0
				MapState::Single {
					key_ty: builtin::UNIT,
					val_ty: builtin::UNIT,
				}
			}
			other => MapState::Col {
				keys: Column::Empty,
				values: Column::Empty,
				count: 0,
				hint: other.unwrap_or(1).max(1),
			},
		};

		Ok(DirectMapSer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
			state,
		})
	}

	#[inline]
	fn serialize_struct(self, _name: &'static str, len: usize) -> Result<Self::SerializeStruct> {
		let start_pos = self.out.len();
		Ok(DirectStructSer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
			start_pos,
			mask: MaskBits::new(),
			fields: Vec::with_capacity(len),
		})
	}

	fn serialize_struct_variant(
		self,
		_name: &'static str,
		variant_index: u32,
		variant: &'static str,
		len: usize,
	) -> Result<Self::SerializeStructVariant> {
		self.out.push(0); // slot 0
		let start_pos = self.out.len();
		Ok(DirectStructVariantSer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
			variant_index,
			variant,
			start_pos,
			mask: MaskBits::new(),
			fields: Vec::with_capacity(len),
		})
	}
}

// ---------------------------------------------------------------------------
// Struct field serializer (absorbs Bool and Option flags into MaskBits)
// ---------------------------------------------------------------------------

struct StructFieldDirectSer<'a> {
	table: &'a mut SchemaTable,
	out: &'a mut Vec<u8>,
	mask: &'a mut MaskBits,
	human_readable: bool,
}

impl<'a> ser::Serializer for StructFieldDirectSer<'a> {
	type Ok = TypeId;
	type Error = Error;

	type SerializeSeq = DirectSeqSer<'a>;
	type SerializeTuple = DirectTupleSer<'a>;
	type SerializeTupleStruct = DirectTupleSer<'a>;
	type SerializeTupleVariant = DirectTupleVariantSer<'a>;
	type SerializeMap = DirectMapSer<'a>;
	type SerializeStruct = DirectStructSer<'a>;
	type SerializeStructVariant = DirectStructVariantSer<'a>;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	#[inline]
	fn serialize_bool(self, v: bool) -> Result<TypeId> {
		self.mask.push(v);
		Ok(builtin::BOOL)
	}

	#[inline]
	fn serialize_none(self) -> Result<TypeId> {
		self.mask.push(false);
		Ok(self.table.intern(TypeDef::Option(builtin::UNIT)))
	}

	#[inline]
	fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<TypeId> {
		self.mask.push(true);
		let inner = value.serialize(DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		})?;
		Ok(self.table.intern(TypeDef::Option(inner)))
	}

	#[inline]
	fn serialize_newtype_struct<T: Serialize + ?Sized>(
		self,
		_name: &'static str,
		value: &T,
	) -> Result<TypeId> {
		value.serialize(self)
	}

	#[inline]
	fn serialize_i8(self, v: i8) -> Result<TypeId> {
		self.out.push(v as u8);
		Ok(builtin::I8)
	}

	#[inline]
	fn serialize_i16(self, v: i16) -> Result<TypeId> {
		write_svarint(self.out, i64::from(v));
		Ok(builtin::I16)
	}

	#[inline]
	fn serialize_i32(self, v: i32) -> Result<TypeId> {
		write_svarint(self.out, i64::from(v));
		Ok(builtin::I32)
	}

	#[inline]
	fn serialize_i64(self, v: i64) -> Result<TypeId> {
		write_svarint(self.out, v);
		Ok(builtin::I64)
	}

	fn serialize_i128(self, v: i128) -> Result<TypeId> {
		write_svarint128(self.out, v);
		Ok(builtin::I128)
	}

	#[inline]
	fn serialize_u8(self, v: u8) -> Result<TypeId> {
		self.out.push(v);
		Ok(builtin::U8)
	}

	#[inline]
	fn serialize_u16(self, v: u16) -> Result<TypeId> {
		write_uvarint(self.out, u64::from(v));
		Ok(builtin::U16)
	}

	#[inline]
	fn serialize_u32(self, v: u32) -> Result<TypeId> {
		write_uvarint(self.out, u64::from(v));
		Ok(builtin::U32)
	}

	#[inline]
	fn serialize_u64(self, v: u64) -> Result<TypeId> {
		write_uvarint(self.out, v);
		Ok(builtin::U64)
	}

	fn serialize_u128(self, v: u128) -> Result<TypeId> {
		write_uvarint128(self.out, v);
		Ok(builtin::U128)
	}

	#[inline]
	fn serialize_f32(self, v: f32) -> Result<TypeId> {
		self.out.extend_from_slice(&v.to_le_bytes());
		Ok(builtin::F32)
	}

	#[inline]
	fn serialize_f64(self, v: f64) -> Result<TypeId> {
		self.out.extend_from_slice(&v.to_le_bytes());
		Ok(builtin::F64)
	}

	#[inline]
	fn serialize_char(self, v: char) -> Result<TypeId> {
		write_uvarint(self.out, u64::from(v as u32));
		Ok(builtin::CHAR)
	}

	#[inline]
	fn serialize_str(self, v: &str) -> Result<TypeId> {
		write_uvarint(self.out, v.len() as u64);
		self.out.extend_from_slice(v.as_bytes());
		Ok(builtin::STR)
	}

	fn serialize_bytes(self, v: &[u8]) -> Result<TypeId> {
		write_uvarint(self.out, v.len() as u64);
		self.out.extend_from_slice(v);
		Ok(builtin::BYTES)
	}

	#[inline]
	fn serialize_unit(self) -> Result<TypeId> {
		Ok(builtin::UNIT)
	}

	fn serialize_unit_struct(self, _name: &'static str) -> Result<TypeId> {
		Ok(builtin::UNIT)
	}

	#[inline]
	fn serialize_unit_variant(
		self,
		name: &'static str,
		variant_index: u32,
		variant: &'static str,
	) -> Result<TypeId> {
		DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		}
		.serialize_unit_variant(name, variant_index, variant)
	}

	fn serialize_newtype_variant<T: Serialize + ?Sized>(
		self,
		name: &'static str,
		variant_index: u32,
		variant: &'static str,
		value: &T,
	) -> Result<TypeId> {
		DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		}
		.serialize_newtype_variant(name, variant_index, variant, value)
	}

	fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq> {
		DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		}
		.serialize_seq(len)
	}

	fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple> {
		DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		}
		.serialize_tuple(len)
	}

	fn serialize_tuple_struct(
		self,
		name: &'static str,
		len: usize,
	) -> Result<Self::SerializeTupleStruct> {
		DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		}
		.serialize_tuple_struct(name, len)
	}

	fn serialize_tuple_variant(
		self,
		name: &'static str,
		variant_index: u32,
		variant: &'static str,
		len: usize,
	) -> Result<Self::SerializeTupleVariant> {
		DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		}
		.serialize_tuple_variant(name, variant_index, variant, len)
	}

	fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap> {
		DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		}
		.serialize_map(len)
	}

	fn serialize_struct(self, name: &'static str, len: usize) -> Result<Self::SerializeStruct> {
		DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		}
		.serialize_struct(name, len)
	}

	fn serialize_struct_variant(
		self,
		name: &'static str,
		variant_index: u32,
		variant: &'static str,
		len: usize,
	) -> Result<Self::SerializeStructVariant> {
		DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		}
		.serialize_struct_variant(name, variant_index, variant, len)
	}
}

// ---------------------------------------------------------------------------
// Struct & StructVariant serializers
// ---------------------------------------------------------------------------

struct DirectStructSer<'a> {
	table: &'a mut SchemaTable,
	out: &'a mut Vec<u8>,
	human_readable: bool,
	start_pos: usize,
	mask: MaskBits,
	fields: Vec<FieldDef>,
}

impl ser::SerializeStruct for DirectStructSer<'_> {
	type Ok = TypeId;
	type Error = Error;

	#[inline]
	fn serialize_field<T: Serialize + ?Sized>(
		&mut self,
		key: &'static str,
		value: &T,
	) -> Result<()> {
		let ty = value.serialize(StructFieldDirectSer {
			table: self.table,
			out: self.out,
			mask: &mut self.mask,
			human_readable: self.human_readable,
		})?;
		self.fields.push(FieldDef {
			name: Cow::Borrowed(key),
			ty,
			has_skips: false,
		});
		Ok(())
	}

	fn skip_field(&mut self, key: &'static str) -> Result<()> {
		self.mask.push(false);
		self.fields.push(FieldDef {
			name: Cow::Borrowed(key),
			ty: builtin::UNIT,
			has_skips: true,
		});
		Ok(())
	}

	#[inline]
	fn end(self) -> Result<TypeId> {
		self.mask.insert_at(self.out, self.start_pos);
		Ok(self.table.intern(TypeDef::Struct(self.fields)))
	}
}

struct DirectStructVariantSer<'a> {
	table: &'a mut SchemaTable,
	out: &'a mut Vec<u8>,
	human_readable: bool,
	variant_index: u32,
	variant: &'static str,
	start_pos: usize,
	mask: MaskBits,
	fields: Vec<FieldDef>,
}

impl ser::SerializeStructVariant for DirectStructVariantSer<'_> {
	type Ok = TypeId;
	type Error = Error;

	#[inline]
	fn serialize_field<T: Serialize + ?Sized>(
		&mut self,
		key: &'static str,
		value: &T,
	) -> Result<()> {
		let ty = value.serialize(StructFieldDirectSer {
			table: self.table,
			out: self.out,
			mask: &mut self.mask,
			human_readable: self.human_readable,
		})?;
		self.fields.push(FieldDef {
			name: Cow::Borrowed(key),
			ty,
			has_skips: false,
		});
		Ok(())
	}

	fn skip_field(&mut self, key: &'static str) -> Result<()> {
		self.mask.push(false);
		self.fields.push(FieldDef {
			name: Cow::Borrowed(key),
			ty: builtin::UNIT,
			has_skips: true,
		});
		Ok(())
	}

	fn end(self) -> Result<TypeId> {
		self.mask.insert_at(self.out, self.start_pos);
		Ok(self.table.intern(TypeDef::Enum(vec![VariantDef {
			index: self.variant_index,
			name: Cow::Borrowed(self.variant),
			kind: VariantKind::Struct(self.fields),
		}])))
	}
}

// ---------------------------------------------------------------------------
// Tuple & TupleVariant serializers
// ---------------------------------------------------------------------------

struct DirectTupleSer<'a> {
	table: &'a mut SchemaTable,
	out: &'a mut Vec<u8>,
	human_readable: bool,
	elem_tys: Vec<TypeId>,
}

impl ser::SerializeTuple for DirectTupleSer<'_> {
	type Ok = TypeId;
	type Error = Error;

	#[inline]
	fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		let ty = value.serialize(DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		})?;
		self.elem_tys.push(ty);
		Ok(())
	}

	fn end(self) -> Result<TypeId> {
		Ok(self.table.intern(TypeDef::Tuple(self.elem_tys)))
	}
}

impl ser::SerializeTupleStruct for DirectTupleSer<'_> {
	type Ok = TypeId;
	type Error = Error;

	fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		ser::SerializeTuple::serialize_element(self, value)
	}

	fn end(self) -> Result<TypeId> {
		ser::SerializeTuple::end(self)
	}
}

struct DirectTupleVariantSer<'a> {
	table: &'a mut SchemaTable,
	out: &'a mut Vec<u8>,
	human_readable: bool,
	variant_index: u32,
	variant: &'static str,
	elem_tys: Vec<TypeId>,
}

impl ser::SerializeTupleVariant for DirectTupleVariantSer<'_> {
	type Ok = TypeId;
	type Error = Error;

	fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		let ty = value.serialize(DirectSerializer {
			table: self.table,
			out: self.out,
			human_readable: self.human_readable,
		})?;
		self.elem_tys.push(ty);
		Ok(())
	}

	fn end(self) -> Result<TypeId> {
		Ok(self.table.intern(TypeDef::Enum(vec![VariantDef {
			index: self.variant_index,
			name: Cow::Borrowed(self.variant),
			kind: VariantKind::Tuple(self.elem_tys),
		}])))
	}
}

// ---------------------------------------------------------------------------
// Sequence serializer (zero-alloc small seqs, ultra-fast Vec<u8>, SoA >= 4)
// ---------------------------------------------------------------------------

enum SeqState {
	Empty,
	Single {
		elem_ty: TypeId,
	},
	SmallWaitFirst {
		expected: usize,
	},
	SmallPrim {
		header_pos: usize,
		items_start: usize,
		prim_ty: TypeId,
		count: usize,
	},
	SmallBytes {
		buf: [u8; 3],
		count: usize,
		is_i8: bool,
	},
	ColWaitFirst {
		hint: usize,
	},
	U8Fast(Vec<u8>),
	Col {
		col: Column,
		count: usize,
		hint: usize,
	},
}

struct DirectSeqSer<'a> {
	table: &'a mut SchemaTable,
	out: &'a mut Vec<u8>,
	human_readable: bool,
	state: SeqState,
}

/// Fast zero-enum-match serializer used inside `SeqState::U8Fast` for `Vec<u8>`.
struct U8PushSer<'a> {
	buf: &'a mut Vec<u8>,
	human_readable: bool,
}

enum U8PushResult {
	Pushed,
	Fallback,
}

impl ser::Serializer for U8PushSer<'_> {
	type Ok = U8PushResult;
	type Error = Error;

	type SerializeSeq = ser::Impossible<U8PushResult, Error>;
	type SerializeTuple = ser::Impossible<U8PushResult, Error>;
	type SerializeTupleStruct = ser::Impossible<U8PushResult, Error>;
	type SerializeTupleVariant = ser::Impossible<U8PushResult, Error>;
	type SerializeMap = ser::Impossible<U8PushResult, Error>;
	type SerializeStruct = ser::Impossible<U8PushResult, Error>;
	type SerializeStructVariant = ser::Impossible<U8PushResult, Error>;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	#[inline]
	fn serialize_u8(self, v: u8) -> Result<U8PushResult> {
		self.buf.push(v);
		Ok(U8PushResult::Pushed)
	}

	fn serialize_bool(self, _: bool) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_i8(self, _: i8) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_i16(self, _: i16) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_i32(self, _: i32) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_i64(self, _: i64) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_i128(self, _: i128) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_u16(self, _: u16) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_u32(self, _: u32) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_u64(self, _: u64) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_u128(self, _: u128) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_f32(self, _: f32) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_f64(self, _: f64) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_char(self, _: char) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_str(self, _: &str) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_bytes(self, _: &[u8]) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_none(self) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_some<T: Serialize + ?Sized>(self, _: &T) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_unit(self) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_unit_struct(self, _: &'static str) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_unit_variant(
		self,
		_: &'static str,
		_: u32,
		_: &'static str,
	) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_newtype_struct<T: Serialize + ?Sized>(
		self,
		_: &'static str,
		v: &T,
	) -> Result<U8PushResult> {
		v.serialize(self)
	}
	fn serialize_newtype_variant<T: Serialize + ?Sized>(
		self,
		_: &'static str,
		_: u32,
		_: &'static str,
		_: &T,
	) -> Result<U8PushResult> {
		Ok(U8PushResult::Fallback)
	}
	fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq> {
		Err(Error::Truncated)
	}
	fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple> {
		Err(Error::Truncated)
	}
	fn serialize_tuple_struct(
		self,
		_: &'static str,
		_: usize,
	) -> Result<Self::SerializeTupleStruct> {
		Err(Error::Truncated)
	}
	fn serialize_tuple_variant(
		self,
		_: &'static str,
		_: u32,
		_: &'static str,
		_: usize,
	) -> Result<Self::SerializeTupleVariant> {
		Err(Error::Truncated)
	}
	fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap> {
		Err(Error::Truncated)
	}
	fn serialize_struct(self, _: &'static str, _: usize) -> Result<Self::SerializeStruct> {
		Err(Error::Truncated)
	}
	fn serialize_struct_variant(
		self,
		_: &'static str,
		_: u32,
		_: &'static str,
		_: usize,
	) -> Result<Self::SerializeStructVariant> {
		Err(Error::Truncated)
	}
}

/// Probes whether a single element is a primitive (and writes it directly to `out`),
/// returning `None` without mutating `out` or `SchemaTable` if compound.
struct PrimOnlySer<'a> {
	out: &'a mut Vec<u8>,
	human_readable: bool,
	expected_ty: Option<TypeId>,
}

enum PrimProbe {
	Matched(u8),
	Byte(u8, bool),
	NotPrimitive,
}

impl ser::Serializer for PrimOnlySer<'_> {
	type Ok = PrimProbe;
	type Error = Error;

	type SerializeSeq = ser::Impossible<PrimProbe, Error>;
	type SerializeTuple = ser::Impossible<PrimProbe, Error>;
	type SerializeTupleStruct = ser::Impossible<PrimProbe, Error>;
	type SerializeTupleVariant = ser::Impossible<PrimProbe, Error>;
	type SerializeMap = ser::Impossible<PrimProbe, Error>;
	type SerializeStruct = ser::Impossible<PrimProbe, Error>;
	type SerializeStructVariant = ser::Impossible<PrimProbe, Error>;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	#[inline]
	fn serialize_bool(self, v: bool) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::BOOL) {
			return Ok(PrimProbe::NotPrimitive);
		}

		self.out.push(u8::from(v));
		Ok(PrimProbe::Matched(builtin::BOOL as u8))
	}

	#[inline]
	fn serialize_u8(self, v: u8) -> Result<PrimProbe> {
		if self.expected_ty.is_some() {
			return Ok(PrimProbe::NotPrimitive);
		}

		Ok(PrimProbe::Byte(v, false))
	}

	#[inline]
	fn serialize_i8(self, v: i8) -> Result<PrimProbe> {
		if self.expected_ty.is_some() {
			return Ok(PrimProbe::NotPrimitive);
		}

		Ok(PrimProbe::Byte(v as u8, true))
	}

	#[inline]
	fn serialize_u16(self, v: u16) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::U16) {
			return Ok(PrimProbe::NotPrimitive);
		}

		write_uvarint(self.out, u64::from(v));
		Ok(PrimProbe::Matched(builtin::U16 as u8))
	}

	#[inline]
	fn serialize_u32(self, v: u32) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::U32) {
			return Ok(PrimProbe::NotPrimitive);
		}

		write_uvarint(self.out, u64::from(v));
		Ok(PrimProbe::Matched(builtin::U32 as u8))
	}

	#[inline]
	fn serialize_u64(self, v: u64) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::U64) {
			return Ok(PrimProbe::NotPrimitive);
		}

		write_uvarint(self.out, v);
		Ok(PrimProbe::Matched(builtin::U64 as u8))
	}

	fn serialize_u128(self, v: u128) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::U128) {
			return Ok(PrimProbe::NotPrimitive);
		}

		write_uvarint128(self.out, v);
		Ok(PrimProbe::Matched(builtin::U128 as u8))
	}

	#[inline]
	fn serialize_i16(self, v: i16) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::I16) {
			return Ok(PrimProbe::NotPrimitive);
		}

		write_svarint(self.out, i64::from(v));
		Ok(PrimProbe::Matched(builtin::I16 as u8))
	}

	#[inline]
	fn serialize_i32(self, v: i32) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::I32) {
			return Ok(PrimProbe::NotPrimitive);
		}

		write_svarint(self.out, i64::from(v));
		Ok(PrimProbe::Matched(builtin::I32 as u8))
	}

	#[inline]
	fn serialize_i64(self, v: i64) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::I64) {
			return Ok(PrimProbe::NotPrimitive);
		}

		write_svarint(self.out, v);
		Ok(PrimProbe::Matched(builtin::I64 as u8))
	}

	fn serialize_i128(self, v: i128) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::I128) {
			return Ok(PrimProbe::NotPrimitive);
		}

		write_svarint128(self.out, v);
		Ok(PrimProbe::Matched(builtin::I128 as u8))
	}

	#[inline]
	fn serialize_f32(self, v: f32) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::F32) {
			return Ok(PrimProbe::NotPrimitive);
		}

		self.out.extend_from_slice(&v.to_le_bytes());
		Ok(PrimProbe::Matched(builtin::F32 as u8))
	}

	#[inline]
	fn serialize_f64(self, v: f64) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::F64) {
			return Ok(PrimProbe::NotPrimitive);
		}

		self.out.extend_from_slice(&v.to_le_bytes());
		Ok(PrimProbe::Matched(builtin::F64 as u8))
	}

	#[inline]
	fn serialize_char(self, v: char) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::CHAR) {
			return Ok(PrimProbe::NotPrimitive);
		}

		write_uvarint(self.out, u64::from(v as u32));
		Ok(PrimProbe::Matched(builtin::CHAR as u8))
	}

	#[inline]
	fn serialize_str(self, v: &str) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::STR) {
			return Ok(PrimProbe::NotPrimitive);
		}

		write_uvarint(self.out, v.len() as u64);
		self.out.extend_from_slice(v.as_bytes());
		Ok(PrimProbe::Matched(builtin::STR as u8))
	}

	fn serialize_bytes(self, v: &[u8]) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::BYTES) {
			return Ok(PrimProbe::NotPrimitive);
		}

		write_uvarint(self.out, v.len() as u64);
		self.out.extend_from_slice(v);
		Ok(PrimProbe::Matched(builtin::BYTES as u8))
	}

	#[inline]
	fn serialize_unit(self) -> Result<PrimProbe> {
		if self.expected_ty.is_some_and(|e| e != builtin::UNIT) {
			return Ok(PrimProbe::NotPrimitive);
		}

		Ok(PrimProbe::Matched(builtin::UNIT as u8))
	}

	fn serialize_unit_struct(self, _: &'static str) -> Result<PrimProbe> {
		self.serialize_unit()
	}

	fn serialize_none(self) -> Result<PrimProbe> {
		Ok(PrimProbe::NotPrimitive)
	}
	fn serialize_some<T: Serialize + ?Sized>(self, _: &T) -> Result<PrimProbe> {
		Ok(PrimProbe::NotPrimitive)
	}
	fn serialize_unit_variant(self, _: &'static str, _: u32, _: &'static str) -> Result<PrimProbe> {
		Ok(PrimProbe::NotPrimitive)
	}
	fn serialize_newtype_struct<T: Serialize + ?Sized>(
		self,
		_: &'static str,
		v: &T,
	) -> Result<PrimProbe> {
		v.serialize(self)
	}
	fn serialize_newtype_variant<T: Serialize + ?Sized>(
		self,
		_: &'static str,
		_: u32,
		_: &'static str,
		_: &T,
	) -> Result<PrimProbe> {
		Ok(PrimProbe::NotPrimitive)
	}
	fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq> {
		Err(Error::Truncated)
	}
	fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple> {
		Err(Error::Truncated)
	}
	fn serialize_tuple_struct(
		self,
		_: &'static str,
		_: usize,
	) -> Result<Self::SerializeTupleStruct> {
		Err(Error::Truncated)
	}
	fn serialize_tuple_variant(
		self,
		_: &'static str,
		_: u32,
		_: &'static str,
		_: usize,
	) -> Result<Self::SerializeTupleVariant> {
		Err(Error::Truncated)
	}
	fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap> {
		Err(Error::Truncated)
	}
	fn serialize_struct(self, _: &'static str, _: usize) -> Result<Self::SerializeStruct> {
		Err(Error::Truncated)
	}
	fn serialize_struct_variant(
		self,
		_: &'static str,
		_: u32,
		_: &'static str,
		_: usize,
	) -> Result<Self::SerializeStructVariant> {
		Err(Error::Truncated)
	}
}

impl DirectSeqSer<'_> {
	#[cold]
	fn promote_u8_fast<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		let SeqState::U8Fast(buf) = &mut self.state else {
			unreachable!()
		};
		let prev = core::mem::take(buf);
		let count = prev.len();
		let mut col = Column::U8(prev);
		serialize_into_column(value, &mut col, self.human_readable, 1)?;
		self.state = SeqState::Col {
			col,
			count: count + 1,
			hint: 1,
		};
		Ok(())
	}

	fn serialize_col_first<T: Serialize + ?Sized>(&mut self, value: &T, cap: usize) -> Result<()> {
		let mut u8_probe = Vec::new();
		if let Ok(U8PushResult::Pushed) = value.serialize(U8PushSer {
			buf: &mut u8_probe,
			human_readable: self.human_readable,
		}) {
			let first = u8_probe[0];
			let mut buf = Vec::with_capacity(cap);
			buf.push(first);
			self.state = SeqState::U8Fast(buf);

			return Ok(());
		}

		let mut col = Column::Empty;

		serialize_into_column(value, &mut col, self.human_readable, cap)?;
		self.state = SeqState::Col {
			col,
			count: 1,
			hint: cap,
		};
		Ok(())
	}

	#[cold]
	fn promote_small_prim<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		let SeqState::SmallPrim {
			header_pos,
			items_start,
			prim_ty,
			count,
		} = self.state
		else {
			unreachable!()
		};
		let empty_table = SchemaTable::new();
		let limits = Limits::default();
		let mut col = empty_col_for_type(&empty_table, prim_ty, &limits, 0)?;
		{
			let mut rcur = Cursor::new(&self.out[items_start..]);

			for _ in 0..count {
				decode_row_into(&empty_table, prim_ty, &mut rcur, &mut col, &limits, 0)?;
			}
		}
		self.out.truncate(header_pos);
		serialize_into_column(value, &mut col, self.human_readable, 1)?;
		self.state = SeqState::Col {
			col,
			count: count + 1,
			hint: 1,
		};
		Ok(())
	}

	fn serialize_small_bytes<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		let SeqState::SmallBytes { buf, count, is_i8 } = &mut self.state else {
			unreachable!()
		};
		let mut scratch = Vec::new();
		if let Ok(PrimProbe::Byte(b, elem_i8)) = value.serialize(PrimOnlySer {
			out: &mut scratch,
			human_readable: self.human_readable,
			expected_ty: None,
		}) && elem_i8 == *is_i8
			&& *count < 3
		{
			buf[*count] = b;
			*count += 1;

			return Ok(());
		}

		let prev = buf[..*count].to_vec();

		let prev_count = *count;
		let mut col = if *is_i8 {
			Column::I8(prev)
		} else {
			Column::U8(prev)
		};

		serialize_into_column(value, &mut col, self.human_readable, 1)?;
		self.state = SeqState::Col {
			col,
			count: prev_count + 1,
			hint: 1,
		};
		Ok(())
	}

	fn serialize_small_first<T: Serialize + ?Sized>(
		&mut self,
		value: &T,
		exp: usize,
	) -> Result<()> {
		let header_pos = self.out.len();
		self.out.push((exp as u8) << 1);
		let items_start = self.out.len();
		match value.serialize(PrimOnlySer {
			out: self.out,
			human_readable: self.human_readable,
			expected_ty: None,
		}) {
			Ok(PrimProbe::Matched(prim_ty)) => {
				self.state = SeqState::SmallPrim {
					header_pos,
					items_start,
					prim_ty: u32::from(prim_ty),
					count: 1,
				};
				return Ok(());
			}
			Ok(PrimProbe::Byte(b, is_i8)) => {
				self.out.truncate(header_pos);
				self.state = SeqState::SmallBytes {
					buf: [b, 0, 0],
					count: 1,
					is_i8,
				};
				return Ok(());
			}
			Ok(PrimProbe::NotPrimitive) | Err(_) => {
				self.out.truncate(header_pos);
			}
		}

		let mut col = Column::Empty;
		serialize_into_column(value, &mut col, self.human_readable, exp)?;
		self.state = SeqState::Col {
			col,
			count: 1,
			hint: exp,
		};
		Ok(())
	}
}

impl ser::SerializeSeq for DirectSeqSer<'_> {
	type Ok = TypeId;
	type Error = Error;

	#[inline]
	fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		match &mut self.state {
			SeqState::U8Fast(buf) => {
				if let Ok(U8PushResult::Pushed) = value.serialize(U8PushSer {
					buf,
					human_readable: self.human_readable,
				}) {
					return Ok(());
				}

				self.promote_u8_fast(value)
			}
			SeqState::Col { col, count, hint } => {
				let cap = if *count == 0 { *hint } else { 1 };
				serialize_into_column(value, col, self.human_readable, cap)?;
				*count += 1;
				Ok(())
			}
			SeqState::ColWaitFirst { hint } => {
				let cap = *hint;
				self.serialize_col_first(value, cap)
			}
			SeqState::SmallPrim { prim_ty, count, .. } => {
				let expected_ty = *prim_ty;
				if let Ok(PrimProbe::Matched(_)) = value.serialize(PrimOnlySer {
					out: self.out,
					human_readable: self.human_readable,
					expected_ty: Some(expected_ty),
				}) {
					*count += 1;
					return Ok(());
				}

				self.promote_small_prim(value)
			}
			SeqState::SmallBytes { .. } => self.serialize_small_bytes(value),
			SeqState::SmallWaitFirst { expected } => {
				let exp = *expected;
				self.serialize_small_first(value, exp)
			}
			SeqState::Single { elem_ty } => {
				*elem_ty = value.serialize(DirectSerializer {
					table: self.table,
					out: self.out,
					human_readable: self.human_readable,
				})?;
				Ok(())
			}
			SeqState::Empty => {
				// Defensive: if a Serialize lied about len=0, promote cleanly to Col.
				let mut col = Column::Empty;
				serialize_into_column(value, &mut col, self.human_readable, 1)?;
				self.state = SeqState::Col {
					col,
					count: 1,
					hint: 1,
				};
				Ok(())
			}
		}
	}

	#[inline]
	fn end(self) -> Result<TypeId> {
		match self.state {
			SeqState::Empty | SeqState::SmallWaitFirst { .. } | SeqState::ColWaitFirst { .. } => {
				self.out.push(0);
				Ok(self.table.intern(TypeDef::Seq(builtin::UNIT)))
			}
			SeqState::Single { elem_ty } => Ok(self.table.intern(TypeDef::Seq(elem_ty))),
			SeqState::SmallPrim {
				header_pos,
				prim_ty,
				count,
				..
			} => {
				// Patch header if actual count differed from hint.
				self.out[header_pos] = (count as u8) << 1;
				Ok(self.table.intern(TypeDef::Seq(prim_ty)))
			}
			SeqState::SmallBytes { buf, count, is_i8 } => {
				if count >= 2 {
					write_uvarint(self.out, ((count as u64) << 1) | 1);
					encode_u8_col(self.out, &buf[..count]);
				} else if count == 1 {
					self.out.push(2);
					self.out.push(buf[0]);
				} else {
					self.out.push(0);
				}
				let ety = if is_i8 { builtin::I8 } else { builtin::U8 };
				Ok(self.table.intern(TypeDef::Seq(ety)))
			}
			SeqState::U8Fast(buf) => {
				let count = buf.len();
				if count == 0 {
					self.out.push(0);
				} else if count >= 2 {
					write_uvarint(self.out, ((count as u64) << 1) | 1);
					encode_u8_col(self.out, &buf);
				} else {
					self.out.push(2);
					self.out.push(buf[0]);
				}

				Ok(self.table.intern(TypeDef::Seq(builtin::U8)))
			}
			SeqState::Col { col, count, .. } => {
				let ety = col.infer_type(self.table);
				if count == 0 {
					self.out.push(0);
				} else if count >= COLUMNAR_THRESHOLD
					|| (count >= 2 && matches!(col, Column::U8(_) | Column::I8(_)))
				{
					write_uvarint(self.out, ((count as u64) << 1) | 1);
					let mut ccur = ColCursor::for_col(&col);
					encode_column(self.out, &col, &mut ccur, count);
				} else {
					write_uvarint(self.out, (count as u64) << 1);
					let mut ccur = ColCursor::for_col(&col);

					for _ in 0..count {
						encode_row(self.out, &col, &mut ccur);
					}
				}

				Ok(self.table.intern(TypeDef::Seq(ety)))
			}
		}
	}
}

// ---------------------------------------------------------------------------
// Map serializer
// ---------------------------------------------------------------------------

enum MapState {
	Empty,
	Single {
		key_ty: TypeId,
		val_ty: TypeId,
	},
	Col {
		keys: Column,
		values: Column,
		count: usize,
		hint: usize,
	},
}

struct DirectMapSer<'a> {
	table: &'a mut SchemaTable,
	out: &'a mut Vec<u8>,
	human_readable: bool,
	state: MapState,
}

impl ser::SerializeMap for DirectMapSer<'_> {
	type Ok = TypeId;
	type Error = Error;

	fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<()> {
		match &mut self.state {
			MapState::Single { key_ty, .. } => {
				*key_ty = key.serialize(DirectSerializer {
					table: self.table,
					out: self.out,
					human_readable: self.human_readable,
				})?;
				Ok(())
			}
			MapState::Col {
				keys, count, hint, ..
			} => {
				let cap = if *count == 0 { *hint } else { 1 };
				serialize_into_column(key, keys, self.human_readable, cap)
			}
			MapState::Empty => {
				let mut keys = Column::Empty;
				serialize_into_column(key, &mut keys, self.human_readable, 1)?;
				self.state = MapState::Col {
					keys,
					values: Column::Empty,
					count: 0,
					hint: 1,
				};
				Ok(())
			}
		}
	}

	fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
		match &mut self.state {
			MapState::Single { val_ty, .. } => {
				*val_ty = value.serialize(DirectSerializer {
					table: self.table,
					out: self.out,
					human_readable: self.human_readable,
				})?;
				Ok(())
			}
			MapState::Col {
				values,
				count,
				hint,
				..
			} => {
				let cap = if *count == 0 { *hint } else { 1 };
				serialize_into_column(value, values, self.human_readable, cap)?;
				*count += 1;
				Ok(())
			}
			MapState::Empty => Ok(()),
		}
	}

	fn end(self) -> Result<TypeId> {
		match self.state {
			MapState::Empty => {
				self.out.push(0);
				Ok(self.table.intern(TypeDef::Map {
					key: builtin::UNIT,
					value: builtin::UNIT,
				}))
			}
			MapState::Single { key_ty, val_ty } => Ok(self.table.intern(TypeDef::Map {
				key: key_ty,
				value: val_ty,
			})),
			MapState::Col {
				keys,
				values,
				count,
				..
			} => {
				let kty = keys.infer_type(self.table);
				let vty = values.infer_type(self.table);
				if count == 0 {
					self.out.push(0);
				} else if count >= COLUMNAR_THRESHOLD {
					write_uvarint(self.out, ((count as u64) << 1) | 1);
					let mut kcur = ColCursor::for_col(&keys);
					let mut vcur = ColCursor::for_col(&values);
					encode_column(self.out, &keys, &mut kcur, count);
					encode_column(self.out, &values, &mut vcur, count);
				} else {
					write_uvarint(self.out, (count as u64) << 1);
					let mut kcur = ColCursor::for_col(&keys);
					let mut vcur = ColCursor::for_col(&values);

					for _ in 0..count {
						encode_row(self.out, &keys, &mut kcur);
						encode_row(self.out, &values, &mut vcur);
					}
				}

				Ok(self.table.intern(TypeDef::Map {
					key: kty,
					value: vty,
				}))
			}
		}
	}
}
