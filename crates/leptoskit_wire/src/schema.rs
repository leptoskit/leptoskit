//! Portable, platform-independent type descriptors (`SchemaTable`) and
//! canonical 64-bit structural fingerprinting (`xxh3`).
//!
//! Built-in primitive types occupy `TypeId`s `0..=17` so `SchemaTable` only
//! serializes compound types (`Option`, `Seq`, `Struct`, `Enum`, `Map`,
//! `Tuple`, `FixedBytes`, `FixedArray`), keeping headers tiny even in
//! self-describing mode.

use alloc::borrow::Cow;
use alloc::borrow::ToOwned;
use alloc::vec::Vec;

use xxhash_rust::xxh3::xxh3_64;

use crate::Error;
use crate::Limits;
use crate::Result;
use crate::varint::Cursor;
use crate::varint::write_uvarint;

/// Index into built-in primitives (`0..=17`) or a [`SchemaTable`]'s compound types (`18..`).
pub type TypeId = u32;

/// Built-in primitive `TypeId` constants.
pub mod builtin {
	use super::TypeId;

	pub const UNIT: TypeId = 0;
	pub const BOOL: TypeId = 1;
	pub const U8: TypeId = 2;
	pub const U16: TypeId = 3;
	pub const U32: TypeId = 4;
	pub const U64: TypeId = 5;
	pub const U128: TypeId = 6;
	pub const I8: TypeId = 7;
	pub const I16: TypeId = 8;
	pub const I32: TypeId = 9;
	pub const I64: TypeId = 10;
	pub const I128: TypeId = 11;
	pub const F32: TypeId = 12;
	pub const F64: TypeId = 13;
	pub const CHAR: TypeId = 14;
	pub const STR: TypeId = 15;
	pub const BYTES: TypeId = 16;
	pub const DYN: TypeId = 17;
	/// First `TypeId` assigned to user/compound definitions in [`super::SchemaTable`].
	pub const FIRST_COMPOUND: TypeId = 18;
}

/// Wire tag byte for compound `TypeDef` entries in `SchemaTable`.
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

/// One field inside a [`TypeDef::Struct`] or struct enum variant.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FieldDef {
	/// Field wire name.
	pub name: Cow<'static, str>,
	/// Field value type.
	pub ty: TypeId,
	/// Whether this field may be omitted on individual rows (`skip_serializing_if`).
	pub has_skips: bool,
}

/// Payload shape of a Rust enum variant.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum VariantKind {
	/// Unit variant (`Foo::Bar`).
	Unit,
	/// Newtype variant (`Foo::Bar(T)`).
	Newtype(TypeId),
	/// Tuple variant (`Foo::Bar(A, B)`).
	Tuple(Vec<TypeId>),
	/// Struct variant (`Foo::Bar { a: A, b: B }`).
	Struct(Vec<FieldDef>),
}

/// One variant inside a [`TypeDef::Enum`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VariantDef {
	/// Rust/serde variant discriminant index.
	pub index: u32,
	/// Variant wire name.
	pub name: Cow<'static, str>,
	/// Variant payload shape.
	pub kind: VariantKind,
}

/// Compound type descriptor stored in a [`SchemaTable`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TypeDef {
	/// Fixed-length raw byte sequence (`[u8; N]`, e.g., UUID = 16).
	FixedBytes(u32),
	/// `Option<T>`.
	Option(TypeId),
	/// Variable-length sequence (`Vec<T>`).
	Seq(TypeId),
	/// Fixed-length homogeneous array (`[T; N]`).
	FixedArray {
		/// Element type.
		elem: TypeId,
		/// Exact element count.
		len: u32,
	},
	/// Fixed-length heterogeneous tuple (`(A, B, ...)`).
	Tuple(Vec<TypeId>),
	/// Key-value map (`HashMap<K, V>`, `BTreeMap<K, V>`).
	Map {
		/// Key type.
		key: TypeId,
		/// Value type.
		value: TypeId,
	},
	/// Named-field struct.
	Struct(Vec<FieldDef>),
	/// Full Rust algebraic data type enum.
	Enum(Vec<VariantDef>),
}

/// Resolved view of any `TypeId` (built-in primitive or compound entry).
#[derive(Clone, Copy, Debug)]
pub enum ResolvedType<'a> {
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
	Compound(&'a TypeDef),
}

/// Table of compound types referenced by a wire frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SchemaTable {
	/// Compound types; `types[i]` has `TypeId = builtin::FIRST_COMPOUND + i`.
	pub types: Vec<TypeDef>,
}

impl SchemaTable {
	/// Empty table (only built-in primitives).
	#[must_use]
	pub const fn new() -> Self {
		Self { types: Vec::new() }
	}

	/// Interns a compound [`TypeDef`], returning its [`TypeId`].
	pub fn intern(&mut self, def: TypeDef) -> TypeId {
		if let Some(pos) = self.types.iter().position(|existing| existing == &def) {
			return builtin::FIRST_COMPOUND + (pos as u32);
		}

		let id = builtin::FIRST_COMPOUND + (self.types.len() as u32);
		self.types.push(def);
		id
	}

	/// Resolves a `TypeId` to a built-in primitive or compound [`TypeDef`].
	pub fn resolve(&self, id: TypeId) -> Result<ResolvedType<'_>> {
		match id {
			builtin::UNIT => Ok(ResolvedType::Unit),
			builtin::BOOL => Ok(ResolvedType::Bool),
			builtin::U8 => Ok(ResolvedType::U8),
			builtin::U16 => Ok(ResolvedType::U16),
			builtin::U32 => Ok(ResolvedType::U32),
			builtin::U64 => Ok(ResolvedType::U64),
			builtin::U128 => Ok(ResolvedType::U128),
			builtin::I8 => Ok(ResolvedType::I8),
			builtin::I16 => Ok(ResolvedType::I16),
			builtin::I32 => Ok(ResolvedType::I32),
			builtin::I64 => Ok(ResolvedType::I64),
			builtin::I128 => Ok(ResolvedType::I128),
			builtin::F32 => Ok(ResolvedType::F32),
			builtin::F64 => Ok(ResolvedType::F64),
			builtin::CHAR => Ok(ResolvedType::Char),
			builtin::STR => Ok(ResolvedType::Str),
			builtin::BYTES => Ok(ResolvedType::Bytes),
			builtin::DYN => Ok(ResolvedType::Dyn),
			other => {
				let idx = (other - builtin::FIRST_COMPOUND) as usize;
				self.types
					.get(idx)
					.map(ResolvedType::Compound)
					.ok_or(Error::UnknownTypeId(id))
			}
		}
	}

	/// Returns true when `id` resolves to `Bool`.
	pub fn is_bool(&self, id: TypeId) -> bool {
		id == builtin::BOOL
	}

	/// Returns the inner `TypeId` when `id` resolves to `Option(inner)`.
	pub fn option_inner(&self, id: TypeId) -> Option<TypeId> {
		match self.resolve(id).ok()? {
			ResolvedType::Compound(TypeDef::Option(inner)) => Some(*inner),
			_ => None,
		}
	}

	/// Encodes this table into canonical binary form.
	pub fn encode(&self, out: &mut Vec<u8>) {
		write_uvarint(out, self.types.len() as u64);

		for def in &self.types {
			encode_typedef(out, def);
		}
	}

	/// Decodes a `SchemaTable` under `limits` and validates all `TypeId` references.
	pub fn decode(cur: &mut Cursor<'_>, limits: &Limits) -> Result<Self> {
		let count = cur.read_usize()?;
		Limits::check("max_schema_types", count, limits.max_schema_types)?;
		let mut types = Vec::with_capacity(count.min(256));

		for _ in 0..count {
			types.push(decode_typedef(cur, limits)?);
		}

		let table = Self { types };
		table.validate_refs()?;
		Ok(table)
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
				TypeDef::FixedBytes(_) => {}
				TypeDef::Option(inner) | TypeDef::Seq(inner) => check(*inner)?,
				TypeDef::FixedArray { elem, .. } => check(*elem)?,
				TypeDef::Tuple(elems) => {
					for &id in elems {
						check(id)?;
					}
				}
				TypeDef::Map { key, value } => {
					check(*key)?;
					check(*value)?;
				}
				TypeDef::Struct(fields) => {
					for field in fields {
						check(field.ty)?;
					}
				}
				TypeDef::Enum(variants) => {
					for variant in variants {
						validate_variant_refs(variant, check)?;
					}
				}
			}
		}

		Ok(())
	}
}

fn validate_variant_refs(variant: &VariantDef, check: impl Fn(TypeId) -> Result<()>) -> Result<()> {
	match &variant.kind {
		VariantKind::Unit => Ok(()),
		VariantKind::Newtype(id) => check(*id),
		VariantKind::Tuple(elems) => {
			for &id in elems {
				check(id)?;
			}

			Ok(())
		}
		VariantKind::Struct(fields) => {
			for field in fields {
				check(field.ty)?;
			}

			Ok(())
		}
	}
}

/// A complete compiled/negotiated wire schema (`SchemaTable` + root `TypeId`).
///
/// Can be cached per endpoint or per WebSocket connection so frames omit the
/// schema table completely (`SELF_DESCRIBING = 0`), reducing tiny RPC payloads
/// down to as few as 3 bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schema {
	/// Compound type definitions.
	pub table: SchemaTable,
	/// Root value type.
	pub root: TypeId,
	/// Deterministic 64-bit `xxh3` fingerprint of `(table, root)`.
	pub fingerprint: u64,
}

impl Schema {
	/// Constructs a schema and computes its canonical 64-bit fingerprint.
	pub fn new(table: SchemaTable, root: TypeId) -> Result<Self> {
		let _ = table.resolve(root)?;
		let mut buf = Vec::new();
		table.encode(&mut buf);
		write_uvarint(&mut buf, u64::from(root));
		let fingerprint = xxh3_64(&buf);
		Ok(Self {
			table,
			root,
			fingerprint,
		})
	}

	/// Constructs a schema directly from pre-encoded bytes (avoids double encoding).
	pub(crate) fn from_encoded(table: SchemaTable, root: TypeId, encoded: &[u8]) -> Self {
		Self {
			table,
			root,
			fingerprint: xxh3_64(encoded),
		}
	}

	/// Constructs a schema directly from a precomputed fingerprint.
	pub(crate) const fn from_fingerprint(
		table: SchemaTable,
		root: TypeId,
		fingerprint: u64,
	) -> Self {
		Self {
			table,
			root,
			fingerprint,
		}
	}

	/// Encodes `(table, root)` to bytes.
	pub fn encode(&self, out: &mut Vec<u8>) {
		self.table.encode(out);
		write_uvarint(out, u64::from(self.root));
	}

	/// Decodes `(table, root)` from bytes under `limits`.
	pub fn decode(cur: &mut Cursor<'_>, limits: &Limits) -> Result<Self> {
		let start_rest = cur.rest();
		let table = SchemaTable::decode(cur, limits)?;
		let root = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
		let _ = table.resolve(root)?;
		let consumed = start_rest.len() - cur.rest().len();
		Ok(Self::from_encoded(table, root, &start_rest[..consumed]))
	}
}

fn encode_fields(out: &mut Vec<u8>, fields: &[FieldDef]) {
	write_uvarint(out, fields.len() as u64);

	for field in fields {
		write_uvarint(out, field.name.len() as u64);
		out.extend_from_slice(field.name.as_bytes());
		write_uvarint(out, u64::from(field.ty));
		out.push(u8::from(field.has_skips));
	}
}

fn decode_fields(cur: &mut Cursor<'_>, limits: &Limits) -> Result<Vec<FieldDef>> {
	let count = cur.read_usize()?;
	Limits::check("max_fields", count, limits.max_fields)?;
	let mut fields = Vec::with_capacity(count.min(64));

	for _ in 0..count {
		let name = Cow::Owned(cur.read_str(limits.max_string_bytes)?.to_owned());
		let ty = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
		let has_skips = cur.read_bool()?;
		fields.push(FieldDef {
			name,
			ty,
			has_skips,
		});
	}

	Ok(fields)
}

fn encode_typedef(out: &mut Vec<u8>, def: &TypeDef) {
	match def {
		TypeDef::FixedBytes(len) => {
			out.push(tag::FIXED_BYTES);
			write_uvarint(out, u64::from(*len));
		}
		TypeDef::Option(inner) => {
			out.push(tag::OPTION);
			write_uvarint(out, u64::from(*inner));
		}
		TypeDef::Seq(elem) => {
			out.push(tag::SEQ);
			write_uvarint(out, u64::from(*elem));
		}
		TypeDef::FixedArray { elem, len } => {
			out.push(tag::FIXED_ARRAY);
			write_uvarint(out, u64::from(*elem));
			write_uvarint(out, u64::from(*len));
		}
		TypeDef::Tuple(elems) => {
			out.push(tag::TUPLE);
			write_uvarint(out, elems.len() as u64);
			for &id in elems {
				write_uvarint(out, u64::from(id));
			}
		}
		TypeDef::Map { key, value } => {
			out.push(tag::MAP);
			write_uvarint(out, u64::from(*key));
			write_uvarint(out, u64::from(*value));
		}
		TypeDef::Struct(fields) => {
			out.push(tag::STRUCT);
			encode_fields(out, fields);
		}
		TypeDef::Enum(variants) => {
			out.push(tag::ENUM);
			write_uvarint(out, variants.len() as u64);
			for variant in variants {
				write_uvarint(out, u64::from(variant.index));
				write_uvarint(out, variant.name.len() as u64);
				out.extend_from_slice(variant.name.as_bytes());

				match &variant.kind {
					VariantKind::Unit => out.push(0),
					VariantKind::Newtype(inner) => {
						out.push(1);
						write_uvarint(out, u64::from(*inner));
					}
					VariantKind::Tuple(elems) => {
						out.push(2);
						write_uvarint(out, elems.len() as u64);
						for &id in elems {
							write_uvarint(out, u64::from(id));
						}
					}
					VariantKind::Struct(fields) => {
						out.push(3);
						encode_fields(out, fields);
					}
				}
			}
		}
	}
}

fn decode_typedef(cur: &mut Cursor<'_>, limits: &Limits) -> Result<TypeDef> {
	let tag_byte = cur.read_u8()?;

	match tag_byte {
		tag::FIXED_BYTES => {
			let len = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			Limits::check("max_string_bytes", len as usize, limits.max_string_bytes)?;
			Ok(TypeDef::FixedBytes(len))
		}
		tag::OPTION => {
			let inner = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			Ok(TypeDef::Option(inner))
		}
		tag::SEQ => {
			let elem = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			Ok(TypeDef::Seq(elem))
		}
		tag::FIXED_ARRAY => {
			let elem = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			let len = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			Limits::check("max_elements", len as usize, limits.max_elements)?;
			Ok(TypeDef::FixedArray { elem, len })
		}
		tag::TUPLE => {
			let count = cur.read_usize()?;
			Limits::check("max_fields", count, limits.max_fields)?;
			let mut elems = Vec::with_capacity(count.min(64));
			for _ in 0..count {
				elems.push(u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?);
			}

			Ok(TypeDef::Tuple(elems))
		}
		tag::MAP => {
			let key = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			let value = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			Ok(TypeDef::Map { key, value })
		}
		tag::STRUCT => Ok(TypeDef::Struct(decode_fields(cur, limits)?)),
		tag::ENUM => decode_enum_def(cur, limits),
		other => Err(Error::InvalidTypeTag(other)),
	}
}

fn decode_enum_def(cur: &mut Cursor<'_>, limits: &Limits) -> Result<TypeDef> {
	let count = cur.read_usize()?;
	Limits::check("max_fields", count, limits.max_fields)?;
	let mut variants = Vec::with_capacity(count.min(64));

	for _ in 0..count {
		let index = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
		let name = Cow::Owned(cur.read_str(limits.max_string_bytes)?.to_owned());
		let kind_tag = cur.read_u8()?;

		let kind = match kind_tag {
			0 => VariantKind::Unit,
			1 => {
				let inner = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
				VariantKind::Newtype(inner)
			}
			2 => {
				let len = cur.read_usize()?;
				Limits::check("max_fields", len, limits.max_fields)?;
				let mut elems = Vec::with_capacity(len.min(64));
				for _ in 0..len {
					elems.push(
						u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?,
					);
				}

				VariantKind::Tuple(elems)
			}
			3 => VariantKind::Struct(decode_fields(cur, limits)?),
			other => return Err(Error::InvalidTypeTag(other)),
		};

		variants.push(VariantDef { index, name, kind });
	}

	Ok(TypeDef::Enum(variants))
}
