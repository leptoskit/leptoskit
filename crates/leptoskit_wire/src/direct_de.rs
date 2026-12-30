//! Zero-column streaming `serde::Deserializer` reading directly from LKW v1
//! wire bytes without allocating intermediate [`Column`] or [`ColCursor`] trees
//! for row-mode values, while delegating columnar sequences to the fast adaptive
//! columnar decoder.

use alloc::borrow::Cow;
use alloc::borrow::ToOwned;
use alloc::vec::Vec;

use serde::Deserializer as _;
use serde::de;
use serde::de::Visitor;

use crate::Error;
use crate::Limits;
use crate::Result;
use crate::column::ColCursor;
use crate::column::decode::decode_column_into;
use crate::column::decode::empty_col_for_type;
use crate::column::leaf::byte_codec;
use crate::column::leaf::decode_u8_col;
use crate::de::ColMapAccess;
use crate::de::ColSeqAccess;
use crate::de::DynDeserializer;
use crate::de::I8SliceSeqAccess;
use crate::de::U8SliceSeqAccess;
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

// ---------------------------------------------------------------------------
// Zero-String-allocation borrowed schema table
// ---------------------------------------------------------------------------
mod tag {
	pub const FIXED_BYTES: u8 = 0x11;
	pub const OPTION: u8 = 0x12;
	pub const SEQ: u8 = 0x13;
	pub const FIXED_ARRAY: u8 = 0x14;
	pub const TUPLE: u8 = 0x15;
	pub const MAP: u8 = 0x16;
	pub const STRUCT: u8 = 0x17;
	pub const ENUM: u8 = 0x18;
}

pub(crate) struct FieldDefRef<'a> {
	pub name: &'a str,
	pub ty: TypeId,
	pub has_skips: bool,
}

pub(crate) enum VariantKindRef<'a> {
	Unit,
	Newtype(TypeId),
	Tuple(Vec<TypeId>),
	Struct(Vec<FieldDefRef<'a>>),
}

pub(crate) struct VariantDefRef<'a> {
	pub index: u32,
	pub name: &'a str,
	pub kind: VariantKindRef<'a>,
}

pub(crate) enum TypeDefRef<'a> {
	FixedBytes(u32),
	Option(TypeId),
	Seq(TypeId),
	FixedArray { elem: TypeId, len: u32 },
	Tuple(Vec<TypeId>),
	Map { key: TypeId, value: TypeId },
	Struct(Vec<FieldDefRef<'a>>),
	Enum(Vec<VariantDefRef<'a>>),
}

/// Borrowed schema table whose field and variant names slice directly into the
/// frame buffer with zero `String` allocations.
pub(crate) struct SchemaTableRef<'a> {
	types: Vec<TypeDefRef<'a>>,
}

impl<'a> SchemaTableRef<'a> {
	pub(crate) fn decode_with_root(
		cur: &mut Cursor<'a>,
		limits: &Limits,
	) -> Result<(Self, TypeId)> {
		let count = cur.read_usize()?;
		Limits::check("max_schema_types", count, limits.max_schema_types)?;
		let mut types = Vec::with_capacity(count.min(256));

		for _ in 0..count {
			types.push(decode_typedef_ref(cur, limits)?);
		}

		let table = Self { types };
		table.validate_refs()?;
		let root = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
		let empty_cache = core::cell::OnceCell::new();
		let _ = SchemaView::Borrowed(&table, &empty_cache).resolve(root)?;
		Ok((table, root))
	}

	fn validate_refs(&self) -> Result<()> {
		let max_id = builtin::FIRST_COMPOUND + (self.types.len() as u32);
		let check = |id: TypeId| {
			if id < max_id {
				Ok(())
			} else {
				Err(Error::UnknownTypeId(id))
			}
		};

		for def in &self.types {
			match def {
				TypeDefRef::FixedBytes(_) => {}
				TypeDefRef::Option(inner) | TypeDefRef::Seq(inner) => check(*inner)?,
				TypeDefRef::FixedArray { elem, .. } => check(*elem)?,
				TypeDefRef::Tuple(elems) => {
					for &id in elems {
						check(id)?;
					}
				}
				TypeDefRef::Map { key, value } => {
					check(*key)?;
					check(*value)?;
				}
				TypeDefRef::Struct(fields) => {
					for field in fields {
						check(field.ty)?;
					}
				}
				TypeDefRef::Enum(variants) => {
					for variant in variants {
						match &variant.kind {
							VariantKindRef::Unit => {}
							VariantKindRef::Newtype(id) => check(*id)?,
							VariantKindRef::Tuple(elems) => {
								elems.iter().try_for_each(|&id| check(id))?;
							}
							VariantKindRef::Struct(fields) => {
								fields.iter().try_for_each(|f| check(f.ty))?;
							}
						}
					}
				}
			}
		}

		Ok(())
	}

	fn to_owned_table(&self) -> SchemaTable {
		let types = self
			.types
			.iter()
			.map(|def| match def {
				TypeDefRef::FixedBytes(n) => TypeDef::FixedBytes(*n),
				TypeDefRef::Option(id) => TypeDef::Option(*id),
				TypeDefRef::Seq(id) => TypeDef::Seq(*id),
				TypeDefRef::FixedArray { elem, len } => TypeDef::FixedArray {
					elem: *elem,
					len: *len,
				},
				TypeDefRef::Tuple(v) => TypeDef::Tuple(v.clone()),
				TypeDefRef::Map { key, value } => TypeDef::Map {
					key: *key,
					value: *value,
				},
				TypeDefRef::Struct(fields) => TypeDef::Struct(
					fields
						.iter()
						.map(|f| FieldDef {
							name: Cow::Owned(f.name.to_owned()),
							ty: f.ty,
							has_skips: f.has_skips,
						})
						.collect(),
				),
				TypeDefRef::Enum(variants) => TypeDef::Enum(
					variants
						.iter()
						.map(|v| VariantDef {
							index: v.index,
							name: Cow::Owned(v.name.to_owned()),
							kind: match &v.kind {
								VariantKindRef::Unit => VariantKind::Unit,
								VariantKindRef::Newtype(id) => VariantKind::Newtype(*id),
								VariantKindRef::Tuple(v) => VariantKind::Tuple(v.clone()),
								VariantKindRef::Struct(fields) => VariantKind::Struct(
									fields
										.iter()
										.map(|f| FieldDef {
											name: Cow::Owned(f.name.to_owned()),
											ty: f.ty,
											has_skips: f.has_skips,
										})
										.collect(),
								),
							},
						})
						.collect(),
				),
			})
			.collect();
		SchemaTable { types }
	}
}

fn decode_fields_ref<'a>(cur: &mut Cursor<'a>, limits: &Limits) -> Result<Vec<FieldDefRef<'a>>> {
	let count = cur.read_usize()?;
	Limits::check("max_fields", count, limits.max_fields)?;
	let mut fields = Vec::with_capacity(count.min(64));

	for _ in 0..count {
		let name = cur.read_str(limits.max_string_bytes)?;
		let ty = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
		let has_skips = cur.read_bool()?;
		fields.push(FieldDefRef {
			name,
			ty,
			has_skips,
		});
	}

	Ok(fields)
}

fn decode_typedef_ref<'a>(cur: &mut Cursor<'a>, limits: &Limits) -> Result<TypeDefRef<'a>> {
	let tag_byte = cur.read_u8()?;

	match tag_byte {
		tag::FIXED_BYTES => {
			let len = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			Limits::check("max_string_bytes", len as usize, limits.max_string_bytes)?;
			Ok(TypeDefRef::FixedBytes(len))
		}
		tag::OPTION => {
			let inner = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			Ok(TypeDefRef::Option(inner))
		}
		tag::SEQ => {
			let elem = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			Ok(TypeDefRef::Seq(elem))
		}
		tag::FIXED_ARRAY => {
			let elem = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			let len = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			Limits::check("max_elements", len as usize, limits.max_elements)?;
			Ok(TypeDefRef::FixedArray { elem, len })
		}
		tag::TUPLE => {
			let count = cur.read_usize()?;
			Limits::check("max_fields", count, limits.max_fields)?;
			let mut elems = Vec::with_capacity(count.min(64));
			for _ in 0..count {
				elems.push(u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?);
			}

			Ok(TypeDefRef::Tuple(elems))
		}
		tag::MAP => {
			let key = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			let value = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			Ok(TypeDefRef::Map { key, value })
		}
		tag::STRUCT => Ok(TypeDefRef::Struct(decode_fields_ref(cur, limits)?)),
		tag::ENUM => {
			let count = cur.read_usize()?;
			Limits::check("max_fields", count, limits.max_fields)?;
			let mut variants = Vec::with_capacity(count.min(64));
			for _ in 0..count {
				let index = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
				let name = cur.read_str(limits.max_string_bytes)?;
				let kind_tag = cur.read_u8()?;

				let kind = match kind_tag {
					0 => VariantKindRef::Unit,
					1 => {
						let inner =
							u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
						VariantKindRef::Newtype(inner)
					}
					2 => {
						let len = cur.read_usize()?;
						Limits::check("max_fields", len, limits.max_fields)?;
						let mut elems = Vec::with_capacity(len.min(64));
						for _ in 0..len {
							elems.push(
								u32::try_from(cur.read_uvarint()?)
									.map_err(|_| Error::InvalidVarint)?,
							);
						}

						VariantKindRef::Tuple(elems)
					}
					3 => VariantKindRef::Struct(decode_fields_ref(cur, limits)?),
					other => return Err(Error::InvalidTypeTag(other)),
				};

				variants.push(VariantDefRef { index, name, kind });
			}

			Ok(TypeDefRef::Enum(variants))
		}
		other => Err(Error::InvalidTypeTag(other)),
	}
}

// ---------------------------------------------------------------------------
// Unified view over Borrowed SchemaTableRef and Owned SchemaTable
// ---------------------------------------------------------------------------
#[derive(Clone, Copy)]
pub(crate) enum SchemaView<'a> {
	Borrowed(
		&'a SchemaTableRef<'a>,
		&'a core::cell::OnceCell<SchemaTable>,
	),
	Owned(&'a SchemaTable),
}

#[derive(Clone, Copy)]
enum FieldSlice<'a> {
	Ref(&'a [FieldDefRef<'a>]),
	Owned(&'a [FieldDef]),
}

impl<'a> FieldSlice<'a> {
	#[inline]
	fn len(self) -> usize {
		match self {
			Self::Ref(s) => s.len(),
			Self::Owned(s) => s.len(),
		}
	}

	#[inline]
	fn get(self, idx: usize) -> (&'a str, TypeId, bool) {
		match self {
			Self::Ref(s) => {
				let f = &s[idx];
				(f.name, f.ty, f.has_skips)
			}
			Self::Owned(s) => {
				let f = &s[idx];
				(f.name.as_ref(), f.ty, f.has_skips)
			}
		}
	}

	#[inline]
	fn matches_exact_order(self, expected: &[&str]) -> bool {
		if self.len() != expected.len() {
			return false;
		}

		for (i, &exp) in expected.iter().enumerate() {
			let (name, _, has_skips) = self.get(i);

			if has_skips || name != exp {
				return false;
			}
		}

		true
	}
}

#[derive(Clone, Copy)]
enum VariantKindView<'a> {
	Unit,
	Newtype(TypeId),
	Tuple(&'a [TypeId]),
	Struct(FieldSlice<'a>),
}

#[derive(Clone, Copy)]
enum VariantSlice<'a> {
	Ref(&'a [VariantDefRef<'a>]),
	Owned(&'a [VariantDef]),
}

impl<'a> VariantSlice<'a> {
	#[inline]
	fn len(self) -> usize {
		match self {
			Self::Ref(v) => v.len(),
			Self::Owned(v) => v.len(),
		}
	}

	#[inline]
	fn get(self, slot: usize) -> Option<(&'a str, VariantKindView<'a>)> {
		match self {
			Self::Ref(v) => v.get(slot).map(|vd| {
				let kind = match &vd.kind {
					VariantKindRef::Unit => VariantKindView::Unit,
					VariantKindRef::Newtype(id) => VariantKindView::Newtype(*id),
					VariantKindRef::Tuple(t) => VariantKindView::Tuple(t),
					VariantKindRef::Struct(f) => VariantKindView::Struct(FieldSlice::Ref(f)),
				};

				(vd.name, kind)
			}),
			Self::Owned(v) => v.get(slot).map(|vd| {
				let kind = match &vd.kind {
					VariantKind::Unit => VariantKindView::Unit,
					VariantKind::Newtype(id) => VariantKindView::Newtype(*id),
					VariantKind::Tuple(t) => VariantKindView::Tuple(t),
					VariantKind::Struct(f) => VariantKindView::Struct(FieldSlice::Owned(f)),
				};

				(vd.name.as_ref(), kind)
			}),
		}
	}
}

#[derive(Clone, Copy)]
enum ResolvedView<'a> {
	Unit,
	Bool,
	U8,
	U16,
	U32,
	U64,
	U128,
	I8,
	I16,
	I32,
	I64,
	I128,
	F32,
	F64,
	Char,
	Str,
	Bytes,
	Dyn,
	FixedBytes(u32),
	Option(TypeId),
	Seq(TypeId),
	FixedArray { elem: TypeId, len: u32 },
	Tuple(&'a [TypeId]),
	Map { key: TypeId, value: TypeId },
	Struct(FieldSlice<'a>),
	Enum(VariantSlice<'a>),
}

impl<'a> SchemaView<'a> {
	#[inline]
	fn resolve(self, id: TypeId) -> Result<ResolvedView<'a>> {
		match id {
			builtin::UNIT => Ok(ResolvedView::Unit),
			builtin::BOOL => Ok(ResolvedView::Bool),
			builtin::U8 => Ok(ResolvedView::U8),
			builtin::U16 => Ok(ResolvedView::U16),
			builtin::U32 => Ok(ResolvedView::U32),
			builtin::U64 => Ok(ResolvedView::U64),
			builtin::U128 => Ok(ResolvedView::U128),
			builtin::I8 => Ok(ResolvedView::I8),
			builtin::I16 => Ok(ResolvedView::I16),
			builtin::I32 => Ok(ResolvedView::I32),
			builtin::I64 => Ok(ResolvedView::I64),
			builtin::I128 => Ok(ResolvedView::I128),
			builtin::F32 => Ok(ResolvedView::F32),
			builtin::F64 => Ok(ResolvedView::F64),
			builtin::CHAR => Ok(ResolvedView::Char),
			builtin::STR => Ok(ResolvedView::Str),
			builtin::BYTES => Ok(ResolvedView::Bytes),
			builtin::DYN => Ok(ResolvedView::Dyn),
			other => {
				let idx = (other - builtin::FIRST_COMPOUND) as usize;
				match self {
					Self::Borrowed(t, _) => {
						match t.types.get(idx).ok_or(Error::UnknownTypeId(id))? {
							TypeDefRef::FixedBytes(n) => Ok(ResolvedView::FixedBytes(*n)),
							TypeDefRef::Option(inner) => Ok(ResolvedView::Option(*inner)),
							TypeDefRef::Seq(elem) => Ok(ResolvedView::Seq(*elem)),
							TypeDefRef::FixedArray { elem, len } => Ok(ResolvedView::FixedArray {
								elem: *elem,
								len: *len,
							}),
							TypeDefRef::Tuple(v) => Ok(ResolvedView::Tuple(v)),
							TypeDefRef::Map { key, value } => Ok(ResolvedView::Map {
								key: *key,
								value: *value,
							}),
							TypeDefRef::Struct(f) => Ok(ResolvedView::Struct(FieldSlice::Ref(f))),
							TypeDefRef::Enum(v) => Ok(ResolvedView::Enum(VariantSlice::Ref(v))),
						}
					}

					Self::Owned(t) => match t.resolve(id)? {
						ResolvedType::Compound(TypeDef::FixedBytes(n)) => {
							Ok(ResolvedView::FixedBytes(*n))
						}
						ResolvedType::Compound(TypeDef::Option(inner)) => {
							Ok(ResolvedView::Option(*inner))
						}
						ResolvedType::Compound(TypeDef::Seq(elem)) => Ok(ResolvedView::Seq(*elem)),
						ResolvedType::Compound(TypeDef::FixedArray { elem, len }) => {
							Ok(ResolvedView::FixedArray {
								elem: *elem,
								len: *len,
							})
						}
						ResolvedType::Compound(TypeDef::Tuple(v)) => Ok(ResolvedView::Tuple(v)),
						ResolvedType::Compound(TypeDef::Map { key, value }) => {
							Ok(ResolvedView::Map {
								key: *key,
								value: *value,
							})
						}
						ResolvedType::Compound(TypeDef::Struct(f)) => {
							Ok(ResolvedView::Struct(FieldSlice::Owned(f)))
						}
						ResolvedType::Compound(TypeDef::Enum(v)) => {
							Ok(ResolvedView::Enum(VariantSlice::Owned(v)))
						}
						_ => Err(Error::UnknownTypeId(id)),
					},
				}
			}
		}
	}

	#[inline]
	fn is_bool(id: TypeId) -> bool {
		id == builtin::BOOL
	}

	#[inline]
	fn option_inner(self, id: TypeId) -> Option<TypeId> {
		match self.resolve(id).ok()? {
			ResolvedView::Option(inner) => Some(inner),
			_ => None,
		}
	}

	fn as_owned_table(self) -> &'a SchemaTable {
		match self {
			Self::Owned(t) => t,
			Self::Borrowed(t, cache) => cache.get_or_init(|| t.to_owned_table()),
		}
	}
}

// ---------------------------------------------------------------------------
// Direct streaming entry point
// ---------------------------------------------------------------------------
pub(crate) fn deserialize_direct<T: de::DeserializeOwned>(
	schema: SchemaView<'_>,
	root: TypeId,
	cur: &mut Cursor<'_>,
	limits: &Limits,
	human_readable: bool,
) -> Result<T> {
	T::deserialize(DirectDeserializer {
		schema,
		ty: root,
		cur,
		limits,
		depth: 0,
		human_readable,
	})
}

struct DirectDeserializer<'a, 'b, 'c> {
	schema: SchemaView<'a>,
	ty: TypeId,
	cur: &'b mut Cursor<'c>,
	limits: &'a Limits,
	depth: usize,
	human_readable: bool,
}

impl<'a, 'c> DirectDeserializer<'a, '_, 'c> {
	#[inline]
	fn read_struct_mask(&mut self, fields: FieldSlice<'a>) -> Result<&'c [u8]> {
		let mut bit_count = 0usize;

		for i in 0..fields.len() {
			let (_, fty, has_skips) = fields.get(i);

			if has_skips {
				bit_count += 1;
			}

			if SchemaView::is_bool(fty) || self.schema.option_inner(fty).is_some() {
				bit_count += 1;
			}
		}

		self.cur.read_slice(bit_count.div_ceil(8))
	}

	fn visit_seq_col<'de, V: Visitor<'de>>(
		self,
		elem_ty: TypeId,
		visitor: V,
		as_bytes: bool,
	) -> Result<V::Value> {
		let header = self.cur.read_uvarint()?;

		if header == 0 {
			if as_bytes {
				return visitor.visit_bytes(&[]);
			}

			return visitor.visit_seq(U8SliceSeqAccess { slice: &[] });
		}

		let is_columnar = (header & 1) != 0;
		let len = usize::try_from(header >> 1).map_err(|_| Error::InvalidVarint)?;
		Limits::check("max_elements", len, self.limits.max_elements)?;

		if !is_columnar {
			if as_bytes && elem_ty == builtin::U8 {
				let slice = self.cur.read_slice(len)?;

				return visitor.visit_bytes(slice);
			}

			if elem_ty == builtin::U8 {
				let slice = self.cur.read_slice(len)?;

				return visitor.visit_seq(U8SliceSeqAccess { slice });
			}

			if elem_ty == builtin::I8 {
				let slice = self.cur.read_slice(len)?;

				return visitor.visit_seq(I8SliceSeqAccess { slice });
			}
			return visitor.visit_seq(DirectRowSeqAccess {
				schema: self.schema,
				elem_ty,
				cur: self.cur,
				remaining: len,
				limits: self.limits,
				depth: self.depth + 1,
				human_readable: self.human_readable,
			});
		}

		// Columnar fast path for raw u8 / i8 blobs (zero allocation for byte_codec::RAW!).
		if elem_ty == builtin::U8 || elem_ty == builtin::I8 {
			let saved = *self.cur;
			let codec = self.cur.read_u8()?;
			let byte_len = self.cur.read_usize()?;
			Limits::check(
				"max_uncompressed_bytes",
				byte_len,
				self.limits.max_uncompressed_bytes,
			)?;

			if codec == byte_codec::RAW && byte_len == len {
				let slice = self.cur.read_slice(len)?;

				if as_bytes {
					return visitor.visit_bytes(slice);
				}

				return if elem_ty == builtin::U8 {
					visitor.visit_seq(U8SliceSeqAccess { slice })
				} else {
					visitor.visit_seq(I8SliceSeqAccess { slice })
				};
			}
			*self.cur = saved;
			let bytes = decode_u8_col(self.cur, len, self.limits)?;

			if as_bytes {
				return visitor.visit_bytes(&bytes);
			}

			return if elem_ty == builtin::U8 {
				visitor.visit_seq(U8SliceSeqAccess { slice: &bytes })
			} else {
				visitor.visit_seq(I8SliceSeqAccess { slice: &bytes })
			};
		}

		// General columnar sequence: decode only this sequence into a Column and stream it out.
		let owned = self.schema.as_owned_table();
		let mut col = empty_col_for_type(owned, elem_ty, self.limits, self.depth + 1)?;
		decode_column_into(
			owned,
			elem_ty,
			self.cur,
			len,
			&mut col,
			self.limits,
			self.depth + 1,
		)?;
		let mut ccur = ColCursor::for_col(&col);
		visitor.visit_seq(ColSeqAccess {
			elem: &col,
			cur: &mut ccur,
			remaining: len,
			human_readable: self.human_readable,
		})
	}

	fn visit_map_col<'de, V: Visitor<'de>>(
		self,
		key_ty: TypeId,
		val_ty: TypeId,
		visitor: V,
	) -> Result<V::Value> {
		let header = self.cur.read_uvarint()?;

		if header == 0 {
			return visitor.visit_map(DirectRowMapAccess {
				schema: self.schema,
				key_ty,
				val_ty,
				cur: self.cur,
				remaining: 0,
				limits: self.limits,
				depth: self.depth + 1,
				human_readable: self.human_readable,
			});
		}

		let is_columnar = (header & 1) != 0;
		let len = usize::try_from(header >> 1).map_err(|_| Error::InvalidVarint)?;
		Limits::check("max_elements", len, self.limits.max_elements)?;

		if !is_columnar {
			return visitor.visit_map(DirectRowMapAccess {
				schema: self.schema,
				key_ty,
				val_ty,
				cur: self.cur,
				remaining: len,
				limits: self.limits,
				depth: self.depth + 1,
				human_readable: self.human_readable,
			});
		}

		let owned = self.schema.as_owned_table();
		let mut kcol = empty_col_for_type(owned, key_ty, self.limits, self.depth + 1)?;
		let mut vcol = empty_col_for_type(owned, val_ty, self.limits, self.depth + 1)?;
		decode_column_into(
			owned,
			key_ty,
			self.cur,
			len,
			&mut kcol,
			self.limits,
			self.depth + 1,
		)?;
		decode_column_into(
			owned,
			val_ty,
			self.cur,
			len,
			&mut vcol,
			self.limits,
			self.depth + 1,
		)?;
		let mut kcur = ColCursor::for_col(&kcol);
		let mut vcur = ColCursor::for_col(&vcol);
		visitor.visit_map(ColMapAccess {
			keys: &kcol,
			kcur: &mut kcur,
			values: &vcol,
			vcur: &mut vcur,
			remaining: len,
			human_readable: self.human_readable,
		})
	}
}

impl<'de> de::Deserializer<'de> for DirectDeserializer<'_, '_, '_> {
	type Error = Error;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	fn deserialize_any<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value> {
		Limits::check("max_depth", self.depth, self.limits.max_depth)?;

		match self.schema.resolve(self.ty)? {
			ResolvedView::Unit => visitor.visit_unit(),
			ResolvedView::Bool => visitor.visit_bool(self.cur.read_bool()?),
			ResolvedView::U8 => visitor.visit_u8(self.cur.read_u8()?),
			ResolvedView::I8 => visitor.visit_i8(self.cur.read_u8()? as i8),
			ResolvedView::U16 => {
				let raw = self.cur.read_uvarint()?;
				let v = u16::try_from(raw).map_err(|_| Error::InvalidVarint)?;
				visitor.visit_u16(v)
			}
			ResolvedView::U32 => {
				let raw = self.cur.read_uvarint()?;
				let v = u32::try_from(raw).map_err(|_| Error::InvalidVarint)?;
				visitor.visit_u32(v)
			}
			ResolvedView::U64 => visitor.visit_u64(self.cur.read_uvarint()?),
			ResolvedView::Char => {
				let raw = self.cur.read_uvarint()?;
				let code = u32::try_from(raw).map_err(|_| Error::InvalidVarint)?;
				let ch = char::from_u32(code).ok_or(Error::InvalidChar(code))?;
				visitor.visit_char(ch)
			}
			ResolvedView::I16 => {
				let raw = self.cur.read_svarint()?;
				let v = i16::try_from(raw).map_err(|_| Error::InvalidVarint)?;
				visitor.visit_i16(v)
			}
			ResolvedView::I32 => {
				let raw = self.cur.read_svarint()?;
				let v = i32::try_from(raw).map_err(|_| Error::InvalidVarint)?;
				visitor.visit_i32(v)
			}
			ResolvedView::I64 => visitor.visit_i64(self.cur.read_svarint()?),
			ResolvedView::U128 => visitor.visit_u128(self.cur.read_uvarint128()?),
			ResolvedView::I128 => visitor.visit_i128(self.cur.read_svarint128()?),
			ResolvedView::F32 => visitor.visit_f32(self.cur.read_f32()?),
			ResolvedView::F64 => visitor.visit_f64(self.cur.read_f64()?),
			ResolvedView::Str => {
				visitor.visit_str(self.cur.read_str(self.limits.max_string_bytes)?)
			}
			ResolvedView::Bytes => {
				visitor.visit_bytes(self.cur.read_bytes(self.limits.max_string_bytes)?)
			}
			ResolvedView::Dyn => {
				let dv = DynValue::decode(self.cur, self.limits, self.depth + 1)?;
				DynDeserializer {
					val: &dv,
					human_readable: self.human_readable,
				}
				.deserialize_any(visitor)
			}
			ResolvedView::FixedBytes(w) => visitor.visit_bytes(self.cur.read_slice(w as usize)?),
			ResolvedView::Option(inner) => {
				if self.cur.read_bool()? {
					visitor.visit_some(DirectDeserializer {
						schema: self.schema,
						ty: inner,
						cur: self.cur,
						limits: self.limits,
						depth: self.depth + 1,
						human_readable: self.human_readable,
					})
				} else {
					visitor.visit_none()
				}
			}
			ResolvedView::Seq(elem_ty) => self.visit_seq_col(elem_ty, visitor, false),
			ResolvedView::FixedArray { elem, len } => {
				let k = len as usize;
				if elem == builtin::U8 {
					let slice = self.cur.read_slice(k)?;
					visitor.visit_seq(U8SliceSeqAccess { slice })
				} else if elem == builtin::I8 {
					let slice = self.cur.read_slice(k)?;
					visitor.visit_seq(I8SliceSeqAccess { slice })
				} else {
					visitor.visit_seq(DirectRowSeqAccess {
						schema: self.schema,
						elem_ty: elem,
						cur: self.cur,
						remaining: k,
						limits: self.limits,
						depth: self.depth + 1,
						human_readable: self.human_readable,
					})
				}
			}
			ResolvedView::Tuple(elems) => visitor.visit_seq(DirectTupleAccess {
				schema: self.schema,
				elems,
				idx: 0,
				cur: self.cur,
				limits: self.limits,
				depth: self.depth + 1,
				human_readable: self.human_readable,
			}),
			ResolvedView::Map { key, value } => self.visit_map_col(key, value, visitor),
			ResolvedView::Struct(fields) => {
				let mask_bytes = self.read_struct_mask(fields)?;
				visitor.visit_map(DirectStructMapAccess {
					schema: self.schema,
					fields,
					mask_bytes,
					bit_idx: 0,
					next_field: 0,
					current: CurrentField::Normal(builtin::UNIT),
					cur: self.cur,
					limits: self.limits,
					depth: self.depth + 1,
					human_readable: self.human_readable,
				})
			}
			ResolvedView::Enum(variants) => {
				let slot = self.cur.read_usize()?;
				let (vname, vkind) = variants.get(slot).ok_or(Error::IndexOutOfBounds {
					what: "enum_variant",
					index: slot as u64,
					len: variants.len(),
				})?;
				visitor.visit_enum(DirectEnumAccess {
					schema: self.schema,
					vname,
					vkind,
					cur: self.cur,
					limits: self.limits,
					depth: self.depth + 1,
					human_readable: self.human_readable,
				})
			}
		}
	}

	fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		Limits::check("max_depth", self.depth, self.limits.max_depth)?;

		match self.schema.resolve(self.ty)? {
			ResolvedView::Dyn => {
				let dv = DynValue::decode(self.cur, self.limits, self.depth + 1)?;
				DynDeserializer {
					val: &dv,
					human_readable: self.human_readable,
				}
				.deserialize_option(visitor)
			}
			ResolvedView::Option(inner) => {
				if self.cur.read_bool()? {
					visitor.visit_some(DirectDeserializer {
						schema: self.schema,
						ty: inner,
						cur: self.cur,
						limits: self.limits,
						depth: self.depth + 1,
						human_readable: self.human_readable,
					})
				} else {
					visitor.visit_none()
				}
			}
			ResolvedView::Unit => visitor.visit_none(),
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

	fn deserialize_struct<V: Visitor<'de>>(
		mut self,
		_name: &'static str,
		expected_fields: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value> {
		Limits::check("max_depth", self.depth, self.limits.max_depth)?;

		if let ResolvedView::Struct(fields) = self.schema.resolve(self.ty)?
			&& fields.matches_exact_order(expected_fields)
		{
			let mask_bytes = self.read_struct_mask(fields)?;
			return visitor.visit_seq(DirectStructSeqAccess {
				schema: self.schema,
				fields,
				mask_bytes,
				bit_idx: 0,
				next_field: 0,
				cur: self.cur,
				limits: self.limits,
				depth: self.depth + 1,
				human_readable: self.human_readable,
			});
		}
		self.deserialize_any(visitor)
	}

	fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		Limits::check("max_depth", self.depth, self.limits.max_depth)?;

		match self.schema.resolve(self.ty)? {
			ResolvedView::Seq(builtin::U8) => self.visit_seq_col(builtin::U8, visitor, true),
			ResolvedView::FixedArray {
				elem: builtin::U8,
				len,
			} => visitor.visit_bytes(self.cur.read_slice(len as usize)?),
			_ => self.deserialize_any(visitor),
		}
	}

	fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		self.deserialize_bytes(visitor)
	}

	fn deserialize_enum<V: Visitor<'de>>(
		mut self,
		name: &'static str,
		variants: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value> {
		Limits::check("max_depth", self.depth, self.limits.max_depth)?;

		match self.schema.resolve(self.ty)? {
			ResolvedView::Dyn => {
				let dv = DynValue::decode(self.cur, self.limits, self.depth + 1)?;
				DynDeserializer {
					val: &dv,
					human_readable: self.human_readable,
				}
				.deserialize_enum(name, variants, visitor)
			}
			ResolvedView::Enum(vslice) => {
				let slot = self.cur.read_usize()?;
				let (vname, vkind) = vslice.get(slot).ok_or(Error::IndexOutOfBounds {
					what: "enum_variant",
					index: slot as u64,
					len: vslice.len(),
				})?;
				visitor.visit_enum(DirectEnumAccess {
					schema: self.schema,
					vname,
					vkind,
					cur: self.cur,
					limits: self.limits,
					depth: self.depth + 1,
					human_readable: self.human_readable,
				})
			}
			ResolvedView::Str => {
				let s = self.cur.read_str(self.limits.max_string_bytes)?;
				visitor.visit_enum(de::value::StrDeserializer::<Error>::new(s))
			}
			ResolvedView::Struct(fields) => {
				let mask_bytes = self.read_struct_mask(fields)?;
				visitor.visit_enum(de::value::MapAccessDeserializer::new(
					DirectStructMapAccess {
						schema: self.schema,
						fields,
						mask_bytes,
						bit_idx: 0,
						next_field: 0,
						current: CurrentField::Normal(builtin::UNIT),
						cur: self.cur,
						limits: self.limits,
						depth: self.depth + 1,
						human_readable: self.human_readable,
					},
				))
			}
			ResolvedView::Map { key, value } => {
				let header = self.cur.read_uvarint()?;
				if header == 0 {
					return visitor.visit_enum(de::value::MapAccessDeserializer::new(
						DirectRowMapAccess {
							schema: self.schema,
							key_ty: key,
							val_ty: value,
							cur: self.cur,
							remaining: 0,
							limits: self.limits,
							depth: self.depth + 1,
							human_readable: self.human_readable,
						},
					));
				}

				let is_columnar = (header & 1) != 0;
				let len = usize::try_from(header >> 1).map_err(|_| Error::InvalidVarint)?;
				Limits::check("max_elements", len, self.limits.max_elements)?;
				if !is_columnar {
					return visitor.visit_enum(de::value::MapAccessDeserializer::new(
						DirectRowMapAccess {
							schema: self.schema,
							key_ty: key,
							val_ty: value,
							cur: self.cur,
							remaining: len,
							limits: self.limits,
							depth: self.depth + 1,
							human_readable: self.human_readable,
						},
					));
				}

				let owned = self.schema.as_owned_table();
				let mut kcol = empty_col_for_type(owned, key, self.limits, self.depth + 1)?;
				let mut vcol = empty_col_for_type(owned, value, self.limits, self.depth + 1)?;
				decode_column_into(
					owned,
					key,
					self.cur,
					len,
					&mut kcol,
					self.limits,
					self.depth + 1,
				)?;
				decode_column_into(
					owned,
					value,
					self.cur,
					len,
					&mut vcol,
					self.limits,
					self.depth + 1,
				)?;
				let mut kcur = ColCursor::for_col(&kcol);
				let mut vcur = ColCursor::for_col(&vcol);
				visitor.visit_enum(de::value::MapAccessDeserializer::new(ColMapAccess {
					keys: &kcol,
					kcur: &mut kcur,
					values: &vcol,
					vcur: &mut vcur,
					remaining: len,
					human_readable: self.human_readable,
				}))
			}
			_ => self.deserialize_any(visitor),
		}
	}

	fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		skip_row(self.schema, self.ty, self.cur, self.limits, self.depth)?;
		visitor.visit_unit()
	}

	#[inline]
	fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.ty == builtin::BOOL {
			return visitor.visit_bool(self.cur.read_bool()?);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.ty == builtin::U8 {
			return visitor.visit_u8(self.cur.read_u8()?);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.ty == builtin::I8 {
			return visitor.visit_i8(self.cur.read_u8()? as i8);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.ty == builtin::U16 {
			let v = u16::try_from(self.cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;

			return visitor.visit_u16(v);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.ty == builtin::U32 {
			let v = u32::try_from(self.cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;

			return visitor.visit_u32(v);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.ty == builtin::U64 {
			return visitor.visit_u64(self.cur.read_uvarint()?);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.ty == builtin::I16 {
			let v = i16::try_from(self.cur.read_svarint()?).map_err(|_| Error::InvalidVarint)?;

			return visitor.visit_i16(v);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.ty == builtin::I32 {
			let v = i32::try_from(self.cur.read_svarint()?).map_err(|_| Error::InvalidVarint)?;

			return visitor.visit_i32(v);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.ty == builtin::I64 {
			return visitor.visit_i64(self.cur.read_svarint()?);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.ty == builtin::F32 {
			return visitor.visit_f32(self.cur.read_f32()?);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.ty == builtin::F64 {
			return visitor.visit_f64(self.cur.read_f64()?);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.ty == builtin::STR {
			return visitor.visit_str(self.cur.read_str(self.limits.max_string_bytes)?);
		}

		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		self.deserialize_str(visitor)
	}

	serde::forward_to_deserialize_any! {
		i128 u128 char unit unit_struct seq tuple tuple_struct map identifier
	}
}

// ---------------------------------------------------------------------------
// Absorbed struct-field deserializers (Bool & Option stored in struct bitmask)
// ---------------------------------------------------------------------------
struct AbsorbedBoolDe(bool);

impl<'de> de::Deserializer<'de> for AbsorbedBoolDe {
	type Error = Error;

	#[inline]
	fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		visitor.visit_bool(self.0)
	}

	#[inline]
	fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		visitor.visit_some(self)
	}

	#[inline]
	fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		visitor.visit_unit()
	}

	serde::forward_to_deserialize_any! {
		bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
		bytes byte_buf unit unit_struct newtype_struct seq tuple tuple_struct
		map struct enum identifier
	}
}

struct AbsorbedOptionDe<'a, 'b, 'c> {
	is_some: bool,
	inner: TypeId,
	schema: SchemaView<'a>,
	cur: &'b mut Cursor<'c>,
	limits: &'a Limits,
	depth: usize,
	human_readable: bool,
}

impl<'de> de::Deserializer<'de> for AbsorbedOptionDe<'_, '_, '_> {
	type Error = Error;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	#[inline]
	fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.is_some {
			visitor.visit_some(DirectDeserializer {
				schema: self.schema,
				ty: self.inner,
				cur: self.cur,
				limits: self.limits,
				depth: self.depth,
				human_readable: self.human_readable,
			})
		} else {
			visitor.visit_none()
		}
	}

	#[inline]
	fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		self.deserialize_any(visitor)
	}

	#[inline]
	fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		if self.is_some {
			skip_row(self.schema, self.inner, self.cur, self.limits, self.depth)?;
		}

		visitor.visit_unit()
	}

	serde::forward_to_deserialize_any! {
		bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
		bytes byte_buf unit unit_struct newtype_struct seq tuple tuple_struct
		map struct enum identifier
	}
}

// ---------------------------------------------------------------------------
// Access adapters
// ---------------------------------------------------------------------------
#[derive(Clone, Copy)]
enum CurrentField {
	AbsorbedBool(bool),
	AbsorbedOption(bool, TypeId),
	Normal(TypeId),
}

struct DirectStructSeqAccess<'a, 'b, 'c> {
	schema: SchemaView<'a>,
	fields: FieldSlice<'a>,
	mask_bytes: &'c [u8],
	bit_idx: usize,
	next_field: usize,
	cur: &'b mut Cursor<'c>,
	limits: &'a Limits,
	depth: usize,
	human_readable: bool,
}

impl DirectStructSeqAccess<'_, '_, '_> {
	#[inline]
	fn next_bit(&mut self) -> bool {
		let b = ((self.mask_bytes[self.bit_idx >> 3] >> (self.bit_idx & 7)) & 1) != 0;
		self.bit_idx += 1;
		b
	}
}

impl<'de> de::SeqAccess<'de> for DirectStructSeqAccess<'_, '_, '_> {
	type Error = Error;

	#[inline]
	fn next_element_seed<T: de::DeserializeSeed<'de>>(
		&mut self,
		seed: T,
	) -> Result<Option<T::Value>> {
		if self.next_field >= self.fields.len() {
			return Ok(None);
		}

		let idx = self.next_field;
		self.next_field += 1;
		let (_, fty, _) = self.fields.get(idx);

		if SchemaView::is_bool(fty) {
			let b = self.next_bit();

			return seed.deserialize(AbsorbedBoolDe(b)).map(Some);
		}

		if let Some(inner) = self.schema.option_inner(fty) {
			let is_some = self.next_bit();

			return seed
				.deserialize(AbsorbedOptionDe {
					is_some,
					inner,
					schema: self.schema,
					cur: self.cur,
					limits: self.limits,
					depth: self.depth,
					human_readable: self.human_readable,
				})
				.map(Some);
		}

		seed.deserialize(DirectDeserializer {
			schema: self.schema,
			ty: fty,
			cur: self.cur,
			limits: self.limits,
			depth: self.depth,
			human_readable: self.human_readable,
		})
		.map(Some)
	}

	#[inline]
	fn size_hint(&self) -> Option<usize> {
		Some(self.fields.len() - self.next_field)
	}
}

struct DirectStructMapAccess<'a, 'b, 'c> {
	schema: SchemaView<'a>,
	fields: FieldSlice<'a>,
	mask_bytes: &'c [u8],
	bit_idx: usize,
	next_field: usize,
	current: CurrentField,
	cur: &'b mut Cursor<'c>,
	limits: &'a Limits,
	depth: usize,
	human_readable: bool,
}

impl DirectStructMapAccess<'_, '_, '_> {
	#[inline]
	fn next_bit(&mut self) -> bool {
		let b = ((self.mask_bytes[self.bit_idx >> 3] >> (self.bit_idx & 7)) & 1) != 0;
		self.bit_idx += 1;
		b
	}
}

impl<'de> de::MapAccess<'de> for DirectStructMapAccess<'_, '_, '_> {
	type Error = Error;

	fn next_key_seed<K: de::DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
		while self.next_field < self.fields.len() {
			let idx = self.next_field;
			self.next_field += 1;
			let (name, fty, has_skips) = self.fields.get(idx);
			let present = if has_skips { self.next_bit() } else { true };
			let absorbed = if SchemaView::is_bool(fty) {
				CurrentField::AbsorbedBool(self.next_bit())
			} else if let Some(inner) = self.schema.option_inner(fty) {
				CurrentField::AbsorbedOption(self.next_bit(), inner)
			} else {
				CurrentField::Normal(fty)
			};

			if !present {
				continue;
			}

			self.current = absorbed;

			return seed
				.deserialize(de::value::StrDeserializer::<Error>::new(name))
				.map(Some);
		}

		Ok(None)
	}

	fn next_value_seed<V: de::DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
		match self.current {
			CurrentField::AbsorbedBool(b) => seed.deserialize(AbsorbedBoolDe(b)),
			CurrentField::AbsorbedOption(is_some, inner) => seed.deserialize(AbsorbedOptionDe {
				is_some,
				inner,
				schema: self.schema,
				cur: self.cur,
				limits: self.limits,
				depth: self.depth,
				human_readable: self.human_readable,
			}),
			CurrentField::Normal(fty) => seed.deserialize(DirectDeserializer {
				schema: self.schema,
				ty: fty,
				cur: self.cur,
				limits: self.limits,
				depth: self.depth,
				human_readable: self.human_readable,
			}),
		}
	}
}

struct DirectRowSeqAccess<'a, 'b, 'c> {
	schema: SchemaView<'a>,
	elem_ty: TypeId,
	cur: &'b mut Cursor<'c>,
	remaining: usize,
	limits: &'a Limits,
	depth: usize,
	human_readable: bool,
}

impl<'de> de::SeqAccess<'de> for DirectRowSeqAccess<'_, '_, '_> {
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
		seed.deserialize(DirectDeserializer {
			schema: self.schema,
			ty: self.elem_ty,
			cur: self.cur,
			limits: self.limits,
			depth: self.depth,
			human_readable: self.human_readable,
		})
		.map(Some)
	}

	#[inline]
	fn size_hint(&self) -> Option<usize> {
		Some(self.remaining)
	}
}

struct DirectTupleAccess<'a, 'b, 'c> {
	schema: SchemaView<'a>,
	elems: &'a [TypeId],
	idx: usize,
	cur: &'b mut Cursor<'c>,
	limits: &'a Limits,
	depth: usize,
	human_readable: bool,
}

impl<'de> de::SeqAccess<'de> for DirectTupleAccess<'_, '_, '_> {
	type Error = Error;

	fn next_element_seed<T: de::DeserializeSeed<'de>>(
		&mut self,
		seed: T,
	) -> Result<Option<T::Value>> {
		if self.idx >= self.elems.len() {
			return Ok(None);
		}

		let ty = self.elems[self.idx];
		self.idx += 1;
		seed.deserialize(DirectDeserializer {
			schema: self.schema,
			ty,
			cur: self.cur,
			limits: self.limits,
			depth: self.depth,
			human_readable: self.human_readable,
		})
		.map(Some)
	}

	fn size_hint(&self) -> Option<usize> {
		Some(self.elems.len() - self.idx)
	}
}

struct DirectRowMapAccess<'a, 'b, 'c> {
	schema: SchemaView<'a>,
	key_ty: TypeId,
	val_ty: TypeId,
	cur: &'b mut Cursor<'c>,
	remaining: usize,
	limits: &'a Limits,
	depth: usize,
	human_readable: bool,
}

impl<'de> de::MapAccess<'de> for DirectRowMapAccess<'_, '_, '_> {
	type Error = Error;

	fn next_key_seed<K: de::DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
		if self.remaining == 0 {
			return Ok(None);
		}

		self.remaining -= 1;
		seed.deserialize(DirectDeserializer {
			schema: self.schema,
			ty: self.key_ty,
			cur: self.cur,
			limits: self.limits,
			depth: self.depth,
			human_readable: self.human_readable,
		})
		.map(Some)
	}

	fn next_value_seed<V: de::DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
		seed.deserialize(DirectDeserializer {
			schema: self.schema,
			ty: self.val_ty,
			cur: self.cur,
			limits: self.limits,
			depth: self.depth,
			human_readable: self.human_readable,
		})
	}

	fn size_hint(&self) -> Option<usize> {
		Some(self.remaining)
	}
}

struct DirectEnumAccess<'a, 'b, 'c> {
	schema: SchemaView<'a>,
	vname: &'a str,
	vkind: VariantKindView<'a>,
	cur: &'b mut Cursor<'c>,
	limits: &'a Limits,
	depth: usize,
	human_readable: bool,
}

impl<'de, 'a, 'b, 'c> de::EnumAccess<'de> for DirectEnumAccess<'a, 'b, 'c> {
	type Error = Error;
	type Variant = DirectVariantAccess<'a, 'b, 'c>;

	fn variant_seed<V: de::DeserializeSeed<'de>>(
		self,
		seed: V,
	) -> Result<(V::Value, Self::Variant)> {
		let val = seed.deserialize(de::value::StrDeserializer::<Error>::new(self.vname))?;
		Ok((
			val,
			DirectVariantAccess {
				schema: self.schema,
				vkind: self.vkind,
				cur: self.cur,
				limits: self.limits,
				depth: self.depth,
				human_readable: self.human_readable,
			},
		))
	}
}

struct DirectVariantAccess<'a, 'b, 'c> {
	schema: SchemaView<'a>,
	vkind: VariantKindView<'a>,
	cur: &'b mut Cursor<'c>,
	limits: &'a Limits,
	depth: usize,
	human_readable: bool,
}

impl<'de> de::VariantAccess<'de> for DirectVariantAccess<'_, '_, '_> {
	type Error = Error;

	fn unit_variant(self) -> Result<()> {
		match self.vkind {
			VariantKindView::Unit => Ok(()),
			_ => Err(Error::TypeMismatch {
				expected: "unit variant",
				actual: "payload variant",
			}),
		}
	}

	fn newtype_variant_seed<T: de::DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value> {
		match self.vkind {
			VariantKindView::Newtype(ty) => seed.deserialize(DirectDeserializer {
				schema: self.schema,
				ty,
				cur: self.cur,
				limits: self.limits,
				depth: self.depth,
				human_readable: self.human_readable,
			}),
			VariantKindView::Tuple(elems) => seed.deserialize(DirectTupleDeserializer {
				schema: self.schema,
				elems,
				cur: self.cur,
				limits: self.limits,
				depth: self.depth,
				human_readable: self.human_readable,
			}),
			VariantKindView::Struct(fields) => seed.deserialize(DirectStructDeserializer {
				schema: self.schema,
				fields,
				cur: self.cur,
				limits: self.limits,
				depth: self.depth,
				human_readable: self.human_readable,
			}),
			VariantKindView::Unit => Err(Error::TypeMismatch {
				expected: "newtype variant",
				actual: "unit variant",
			}),
		}
	}

	fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value> {
		match self.vkind {
			VariantKindView::Tuple(elems) => visitor.visit_seq(DirectTupleAccess {
				schema: self.schema,
				elems,
				idx: 0,
				cur: self.cur,
				limits: self.limits,
				depth: self.depth,
				human_readable: self.human_readable,
			}),
			VariantKindView::Newtype(ty) => DirectDeserializer {
				schema: self.schema,
				ty,
				cur: self.cur,
				limits: self.limits,
				depth: self.depth,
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
		match self.vkind {
			VariantKindView::Struct(fields) => decode_direct_struct_fields(
				self.schema,
				fields,
				self.cur,
				self.limits,
				self.depth,
				self.human_readable,
				Some(expected_fields),
				visitor,
			),
			VariantKindView::Newtype(ty) => DirectDeserializer {
				schema: self.schema,
				ty,
				cur: self.cur,
				limits: self.limits,
				depth: self.depth,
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

#[allow(clippy::too_many_arguments)]
fn decode_direct_struct_fields<'de, V: Visitor<'de>>(
	schema: SchemaView<'_>,
	fields: FieldSlice<'_>,
	cur: &mut Cursor<'_>,
	limits: &Limits,
	depth: usize,
	human_readable: bool,
	expected_fields: Option<&'static [&'static str]>,
	visitor: V,
) -> Result<V::Value> {
	let mut bit_count = 0usize;

	for i in 0..fields.len() {
		let (_, fty, has_skips) = fields.get(i);

		if has_skips {
			bit_count += 1;
		}

		if SchemaView::is_bool(fty) || schema.option_inner(fty).is_some() {
			bit_count += 1;
		}
	}

	let mask_bytes = cur.read_slice(bit_count.div_ceil(8))?;

	if expected_fields.is_some_and(|exp| fields.matches_exact_order(exp)) {
		return visitor.visit_seq(DirectStructSeqAccess {
			schema,
			fields,
			mask_bytes,
			bit_idx: 0,
			next_field: 0,
			cur,
			limits,
			depth,
			human_readable,
		});
	}

	visitor.visit_map(DirectStructMapAccess {
		schema,
		fields,
		mask_bytes,
		bit_idx: 0,
		next_field: 0,
		current: CurrentField::Normal(builtin::UNIT),
		cur,
		limits,
		depth,
		human_readable,
	})
}

struct DirectTupleDeserializer<'a, 'b, 'c> {
	schema: SchemaView<'a>,
	elems: &'a [TypeId],
	cur: &'b mut Cursor<'c>,
	limits: &'a Limits,
	depth: usize,
	human_readable: bool,
}

impl<'de> de::Deserializer<'de> for DirectTupleDeserializer<'_, '_, '_> {
	type Error = Error;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		visitor.visit_seq(DirectTupleAccess {
			schema: self.schema,
			elems: self.elems,
			idx: 0,
			cur: self.cur,
			limits: self.limits,
			depth: self.depth,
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

struct DirectStructDeserializer<'a, 'b, 'c> {
	schema: SchemaView<'a>,
	fields: FieldSlice<'a>,
	cur: &'b mut Cursor<'c>,
	limits: &'a Limits,
	depth: usize,
	human_readable: bool,
}

impl<'de> de::Deserializer<'de> for DirectStructDeserializer<'_, '_, '_> {
	type Error = Error;

	fn is_human_readable(&self) -> bool {
		self.human_readable
	}

	fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
		decode_direct_struct_fields(
			self.schema,
			self.fields,
			self.cur,
			self.limits,
			self.depth,
			self.human_readable,
			None,
			visitor,
		)
	}

	fn deserialize_struct<V: Visitor<'de>>(
		self,
		_name: &'static str,
		expected_fields: &'static [&'static str],
		visitor: V,
	) -> Result<V::Value> {
		decode_direct_struct_fields(
			self.schema,
			self.fields,
			self.cur,
			self.limits,
			self.depth,
			self.human_readable,
			Some(expected_fields),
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
// Zero-allocation wire skipper for unknown/ignored fields (schema evolution)
// ---------------------------------------------------------------------------
fn skip_row(
	schema: SchemaView<'_>,
	ty: TypeId,
	cur: &mut Cursor<'_>,
	limits: &Limits,
	depth: usize,
) -> Result<()> {
	Limits::check("max_depth", depth, limits.max_depth)?;

	match schema.resolve(ty)? {
		ResolvedView::Unit => {}
		ResolvedView::Bool => {
			let _ = cur.read_bool()?;
		}
		ResolvedView::U8 | ResolvedView::I8 => {
			let _ = cur.read_u8()?;
		}
		ResolvedView::U16 | ResolvedView::U32 | ResolvedView::U64 | ResolvedView::Char => {
			let _ = cur.read_uvarint()?;
		}
		ResolvedView::I16 | ResolvedView::I32 | ResolvedView::I64 => {
			let _ = cur.read_svarint()?;
		}
		ResolvedView::U128 => {
			let _ = cur.read_uvarint128()?;
		}
		ResolvedView::I128 => {
			let _ = cur.read_svarint128()?;
		}
		ResolvedView::F32 => {
			let _ = cur.read_f32()?;
		}
		ResolvedView::F64 => {
			let _ = cur.read_f64()?;
		}
		ResolvedView::Str => {
			let _ = cur.read_str(limits.max_string_bytes)?;
		}
		ResolvedView::Bytes => {
			let _ = cur.read_bytes(limits.max_string_bytes)?;
		}
		ResolvedView::Dyn => {
			let _ = DynValue::decode(cur, limits, depth + 1)?;
		}
		ResolvedView::FixedBytes(w) => {
			let _ = cur.read_slice(w as usize)?;
		}
		ResolvedView::Option(inner) => {
			if cur.read_bool()? {
				skip_row(schema, inner, cur, limits, depth + 1)?;
			}
		}
		ResolvedView::Seq(elem_ty) => {
			let header = cur.read_uvarint()?;
			if header != 0 {
				let is_columnar = (header & 1) != 0;
				let len = usize::try_from(header >> 1).map_err(|_| Error::InvalidVarint)?;
				Limits::check("max_elements", len, limits.max_elements)?;

				if is_columnar {
					let owned = schema.as_owned_table();
					let mut col = empty_col_for_type(owned, elem_ty, limits, depth + 1)?;
					decode_column_into(owned, elem_ty, cur, len, &mut col, limits, depth + 1)?;
				} else {
					for _ in 0..len {
						skip_row(schema, elem_ty, cur, limits, depth + 1)?;
					}
				}
			}
		}
		ResolvedView::FixedArray { elem, len } => {
			let k = len as usize;
			if elem == builtin::U8 || elem == builtin::I8 {
				let _ = cur.read_slice(k)?;
			} else {
				for _ in 0..k {
					skip_row(schema, elem, cur, limits, depth + 1)?;
				}
			}
		}
		ResolvedView::Tuple(elems) => {
			for &ety in elems {
				skip_row(schema, ety, cur, limits, depth + 1)?;
			}
		}
		ResolvedView::Map { key, value } => {
			let header = cur.read_uvarint()?;
			if header != 0 {
				let is_columnar = (header & 1) != 0;
				let len = usize::try_from(header >> 1).map_err(|_| Error::InvalidVarint)?;
				Limits::check("max_elements", len, limits.max_elements)?;

				if is_columnar {
					let owned = schema.as_owned_table();
					let mut kcol = empty_col_for_type(owned, key, limits, depth + 1)?;
					let mut vcol = empty_col_for_type(owned, value, limits, depth + 1)?;
					decode_column_into(owned, key, cur, len, &mut kcol, limits, depth + 1)?;
					decode_column_into(owned, value, cur, len, &mut vcol, limits, depth + 1)?;
				} else {
					for _ in 0..len {
						skip_row(schema, key, cur, limits, depth + 1)?;
						skip_row(schema, value, cur, limits, depth + 1)?;
					}
				}
			}
		}
		ResolvedView::Struct(fields) => {
			skip_struct_row(schema, fields, cur, limits, depth + 1)?;
		}
		ResolvedView::Enum(variants) => {
			let slot = cur.read_usize()?;
			let (_, vkind) = variants.get(slot).ok_or(Error::IndexOutOfBounds {
				what: "enum_variant",
				index: slot as u64,
				len: variants.len(),
			})?;
			match vkind {
				VariantKindView::Unit => {}
				VariantKindView::Newtype(inner) => skip_row(schema, inner, cur, limits, depth + 1)?,
				VariantKindView::Tuple(elems) => {
					for &ety in elems {
						skip_row(schema, ety, cur, limits, depth + 1)?;
					}
				}
				VariantKindView::Struct(fields) => {
					skip_struct_row(schema, fields, cur, limits, depth + 1)?;
				}
			}
		}
	}

	Ok(())
}

fn skip_struct_row(
	schema: SchemaView<'_>,
	fields: FieldSlice<'_>,
	cur: &mut Cursor<'_>,
	limits: &Limits,
	depth: usize,
) -> Result<()> {
	let mut bit_count = 0usize;

	for i in 0..fields.len() {
		let (_, fty, has_skips) = fields.get(i);

		if has_skips {
			bit_count += 1;
		}

		if SchemaView::is_bool(fty) || schema.option_inner(fty).is_some() {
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

	for i in 0..fields.len() {
		let (_, fty, has_skips) = fields.get(i);
		let present = if has_skips { next_bit() } else { true };
		let absorbed = if SchemaView::is_bool(fty) || schema.option_inner(fty).is_some() {
			Some(next_bit())
		} else {
			None
		};

		if !present {
			continue;
		}

		if let Some(flag_val) = absorbed {
			if let Some(inner) = schema.option_inner(fty)
				&& flag_val
			{
				skip_row(schema, inner, cur, limits, depth)?;
			}
		} else {
			skip_row(schema, fty, cur, limits, depth)?;
		}
	}

	Ok(())
}
