//! Self-describing dynamic values (`DynValue`) and JSON inspection support.
//!
//! Used for open-ended dynamic fields (`serde_json::Value`, untagged enums,
//! heterogeneous sequences) and for zero-schema DevTools/CLI inspection of any
//! LKW frame via [`crate::to_json_value`].

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::string::String;
#[cfg(feature = "json")]
use alloc::string::ToString;
use alloc::vec::Vec;

use crate::Error;
use crate::Limits;
use crate::Result;
use crate::varint::Cursor;
use crate::varint::write_svarint;
use crate::varint::write_svarint128;
use crate::varint::write_uvarint;
use crate::varint::write_uvarint128;

mod dtag {
	pub const NULL: u8 = 0x00;
	pub const FALSE: u8 = 0x01;
	pub const TRUE: u8 = 0x02;
	pub const I64: u8 = 0x03;
	pub const U64: u8 = 0x04;
	pub const F64: u8 = 0x05;
	pub const F32: u8 = 0x06;
	pub const STR: u8 = 0x07;
	pub const BYTES: u8 = 0x08;
	pub const SEQ: u8 = 0x09;
	pub const MAP: u8 = 0x0A;
	pub const I128: u8 = 0x0B;
	pub const U128: u8 = 0x0C;
	pub const CHAR: u8 = 0x0D;
	pub const ENUM: u8 = 0x0E;
}

/// A dynamically typed LKW value.
#[derive(Clone, Debug, PartialEq)]
pub enum DynValue {
	Null,
	Bool(bool),
	I64(i64),
	U64(u64),
	I128(i128),
	U128(u128),
	F32(f32),
	F64(f64),
	Char(char),
	Str(String),
	Bytes(Vec<u8>),
	Seq(Vec<Self>),
	Map(Vec<(Self, Self)>),
	Enum {
		index: u32,
		name: String,
		payload: Box<Self>,
	},
}

impl DynValue {
	/// Encodes this dynamic value to `out`.
	pub fn encode(&self, out: &mut Vec<u8>) {
		match self {
			Self::Null => out.push(dtag::NULL),
			Self::Bool(false) => out.push(dtag::FALSE),
			Self::Bool(true) => out.push(dtag::TRUE),
			Self::I64(v) => {
				out.push(dtag::I64);
				write_svarint(out, *v);
			}
			Self::U64(v) => {
				out.push(dtag::U64);
				write_uvarint(out, *v);
			}
			Self::I128(v) => {
				out.push(dtag::I128);
				write_svarint128(out, *v);
			}
			Self::U128(v) => {
				out.push(dtag::U128);
				write_uvarint128(out, *v);
			}
			Self::F32(v) => {
				out.push(dtag::F32);
				out.extend_from_slice(&v.to_le_bytes());
			}
			Self::F64(v) => {
				out.push(dtag::F64);
				out.extend_from_slice(&v.to_le_bytes());
			}
			Self::Char(c) => {
				out.push(dtag::CHAR);
				write_uvarint(out, u64::from(*c as u32));
			}
			Self::Str(s) => {
				out.push(dtag::STR);
				write_uvarint(out, s.len() as u64);
				out.extend_from_slice(s.as_bytes());
			}
			Self::Bytes(b) => {
				out.push(dtag::BYTES);
				write_uvarint(out, b.len() as u64);
				out.extend_from_slice(b);
			}
			Self::Seq(items) => {
				out.push(dtag::SEQ);
				write_uvarint(out, items.len() as u64);
				for item in items {
					item.encode(out);
				}
			}
			Self::Map(entries) => {
				out.push(dtag::MAP);
				write_uvarint(out, entries.len() as u64);
				for (k, v) in entries {
					k.encode(out);
					v.encode(out);
				}
			}
			Self::Enum {
				index,
				name,
				payload,
			} => {
				out.push(dtag::ENUM);
				write_uvarint(out, u64::from(*index));
				write_uvarint(out, name.len() as u64);
				out.extend_from_slice(name.as_bytes());
				payload.encode(out);
			}
		}
	}

	/// Decodes a dynamic value from `cur` under `limits`.
	pub fn decode(cur: &mut Cursor<'_>, limits: &Limits, depth: usize) -> Result<Self> {
		Limits::check("max_depth", depth, limits.max_depth)?;

		match cur.read_u8()? {
			dtag::NULL => Ok(Self::Null),
			dtag::FALSE => Ok(Self::Bool(false)),
			dtag::TRUE => Ok(Self::Bool(true)),
			dtag::I64 => Ok(Self::I64(cur.read_svarint()?)),
			dtag::U64 => Ok(Self::U64(cur.read_uvarint()?)),
			dtag::I128 => Ok(Self::I128(cur.read_svarint128()?)),
			dtag::U128 => Ok(Self::U128(cur.read_uvarint128()?)),
			dtag::F32 => Ok(Self::F32(cur.read_f32()?)),
			dtag::F64 => Ok(Self::F64(cur.read_f64()?)),
			dtag::CHAR => {
				let raw = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
				let c = char::from_u32(raw).ok_or(Error::InvalidChar(raw))?;
				Ok(Self::Char(c))
			}
			dtag::STR => Ok(Self::Str(cur.read_str(limits.max_string_bytes)?.to_owned())),
			dtag::BYTES => Ok(Self::Bytes(
				cur.read_bytes(limits.max_string_bytes)?.to_vec(),
			)),
			dtag::SEQ => {
				let len = cur.read_usize()?;
				Limits::check("max_elements", len, limits.max_elements)?;
				let mut items = Vec::with_capacity(len.min(64));
				for _ in 0..len {
					items.push(Self::decode(cur, limits, depth + 1)?);
				}

				Ok(Self::Seq(items))
			}
			dtag::MAP => {
				let len = cur.read_usize()?;
				Limits::check("max_elements", len, limits.max_elements)?;
				let mut entries = Vec::with_capacity(len.min(64));
				for _ in 0..len {
					let k = Self::decode(cur, limits, depth + 1)?;
					let v = Self::decode(cur, limits, depth + 1)?;
					entries.push((k, v));
				}

				Ok(Self::Map(entries))
			}
			dtag::ENUM => {
				let index = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
				let name = cur.read_str(limits.max_string_bytes)?.to_owned();
				let payload = Self::decode(cur, limits, depth + 1)?;
				Ok(Self::Enum {
					index,
					name,
					payload: Box::new(payload),
				})
			}
			other => Err(Error::InvalidDynTag(other)),
		}
	}

	/// Converts this value into a `serde_json::Value` for human inspection.
	#[cfg(feature = "json")]
	#[must_use]
	pub fn to_json(&self) -> serde_json::Value {
		use serde_json::Map;
		use serde_json::Number;
		use serde_json::Value;

		match self {
			Self::Null => Value::Null,
			Self::Bool(b) => Value::Bool(*b),
			Self::I64(v) => Value::Number((*v).into()),
			Self::U64(v) => Value::Number((*v).into()),
			Self::I128(v) => i64::try_from(*v).map_or_else(
				|_| Value::String(v.to_string()),
				|n| Value::Number(n.into()),
			),
			Self::U128(v) => u64::try_from(*v).map_or_else(
				|_| Value::String(v.to_string()),
				|n| Value::Number(n.into()),
			),
			Self::F32(v) => Number::from_f64(f64::from(*v)).map_or(Value::Null, Value::Number),
			Self::F64(v) => Number::from_f64(*v).map_or(Value::Null, Value::Number),
			Self::Char(c) => Value::String(c.to_string()),
			Self::Str(s) => Value::String(s.clone()),
			Self::Bytes(b) => Value::Array(b.iter().map(|&x| Value::Number(x.into())).collect()),
			Self::Seq(items) => Value::Array(items.iter().map(Self::to_json).collect()),
			Self::Map(entries) => {
				let mut map = Map::with_capacity(entries.len());
				for (k, v) in entries {
					let key = match k {
						Self::Str(s) => s.clone(),
						other => other.to_json().to_string(),
					};

					map.insert(key, v.to_json());
				}

				Value::Object(map)
			}
			Self::Enum { name, payload, .. } => {
				if matches!(payload.as_ref(), Self::Null) {
					Value::String(name.clone())
				} else {
					let mut map = Map::new();
					map.insert(name.clone(), payload.to_json());
					Value::Object(map)
				}
			}
		}
	}

	/// Converts a `serde_json::Value` into a [`DynValue`].
	#[cfg(feature = "json")]
	#[must_use]
	pub fn from_json(value: &serde_json::Value) -> Self {
		use serde_json::Value;

		match value {
			Value::Null => Self::Null,
			Value::Bool(b) => Self::Bool(*b),
			Value::Number(n) => {
				if let Some(i) = n.as_i64() {
					Self::I64(i)
				} else if let Some(u) = n.as_u64() {
					Self::U64(u)
				} else {
					Self::F64(n.as_f64().unwrap_or(0.0))
				}
			}
			Value::String(s) => Self::Str(s.clone()),
			Value::Array(arr) => Self::Seq(arr.iter().map(Self::from_json).collect()),
			Value::Object(map) => Self::Map(
				map.iter()
					.map(|(k, v)| (Self::Str(k.clone()), Self::from_json(v)))
					.collect(),
			),
		}
	}
}
