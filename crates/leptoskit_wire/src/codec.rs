//! LKW v1 frame envelope, compression negotiation, schema caching, and
//! high-level encode/decode entry points.

use alloc::collections::BTreeMap;
use alloc::collections::VecDeque;
use alloc::collections::btree_map::Entry;
#[cfg(feature = "deflate")]
use alloc::string::ToString;
use alloc::vec::Vec;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::Error;
use crate::Limits;
use crate::Result;
use crate::column::Column;
use crate::column::decode::decode_root;
use crate::column::encode::encode_root;
use crate::lz4;
use crate::schema::Schema;
use crate::schema::SchemaTable;
use crate::ser::serialize_to_column;
use crate::varint::Cursor;
use crate::varint::write_uvarint;

/// HTTP `Content-Type` / `Accept` media type for LKW v1 binary RPC frames.
pub const CONTENT_TYPE: &str = "application/vnd.leptoskit.wire.v1";

/// WebSocket subprotocol name for binary LKW v1 live frames.
pub const LIVE_SUBPROTOCOL: &str = "leptoskit.live.v1.wire";

/// Leading magic byte (`'L'`).
pub const MAGIC: u8 = 0x4C;

/// Current wire format version stored in bits `0..2` of the flags byte.
pub const VERSION: u8 = 1;

mod flag {
	pub const VERSION_MASK: u8 = 0x03;
	pub const SELF_DESCRIBING: u8 = 0x04;
	pub const COMPRESSION_MASK: u8 = 0x18;
	pub const COMPRESSION_NONE: u8 = 0x00;
	pub const COMPRESSION_LZ4: u8 = 0x08;
	pub const COMPRESSION_DEFLATE: u8 = 0x10;
	pub const HAS_SCHEMA_HASH: u8 = 0x20;
	pub const RESERVED_MASK: u8 = 0xC0;
}

/// Optional frame-level payload compression applied *after* columnar encoding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compression {
	/// No frame-level compression (fastest; relies purely on columnar & typed codecs).
	#[default]
	None,
	/// Pure-Rust dependency-free LZ4 raw block compression (ultra-fast, ~35-line decoder in any language).
	Lz4,
	/// Raw Deflate (RFC 1951 — stdlib support in browsers, Node, Python, Go, Dart, and Rust).
	#[cfg(feature = "deflate")]
	Deflate,
}

/// Encoding options controlling schema embedding, compression, and serde human-readability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
	/// Frame-level compression codec (skipped automatically if payload < `compression_threshold`
	/// or if compression does not reduce size).
	pub compression: Compression,
	/// Minimum uncompressed body size in bytes before frame compression is attempted (default: 384).
	pub compression_threshold: usize,
	/// Whether to include the 8-byte schema fingerprint in compiled/external-schema frames.
	pub include_schema_hash: bool,
	/// Whether `serde::Serializer::is_human_readable()` returns `true`.
	///
	/// Default is `false` so `Uuid` (16B raw vs 36B string) and binary types use compact forms.
	/// Set to `true` when interoperating with JSON-shaped string types (e.g., ISO timestamps or UUID strings).
	pub human_readable: bool,
}

impl Default for Options {
	fn default() -> Self {
		Self {
			compression: Compression::None,
			compression_threshold: 384,
			include_schema_hash: false,
			human_readable: false,
		}
	}
}

impl Options {
	/// Fastest uncompressed mode with compact binary serde (`is_human_readable = false`).
	#[must_use]
	pub const fn fast() -> Self {
		Self {
			compression: Compression::None,
			compression_threshold: 384,
			include_schema_hash: false,
			human_readable: false,
		}
	}

	/// Balanced high-speed mode: columnar binary + LZ4 for payloads >= 384 bytes.
	#[must_use]
	pub const fn lz4() -> Self {
		Self {
			compression: Compression::Lz4,
			compression_threshold: 384,
			include_schema_hash: false,
			human_readable: false,
		}
	}

	/// Smallest wire mode: columnar binary + Raw Deflate for payloads >= 192 bytes.
	#[cfg(feature = "deflate")]
	#[must_use]
	pub const fn compact() -> Self {
		Self {
			compression: Compression::Deflate,
			compression_threshold: 192,
			include_schema_hash: false,
			human_readable: false,
		}
	}

	/// Sets `human_readable` (for string UUIDs/timestamps interop with JSON schemas).
	#[must_use]
	pub const fn human_readable(mut self, yes: bool) -> Self {
		self.human_readable = yes;
		self
	}

	/// Sets whether compiled-mode frames include the 8-byte schema fingerprint.
	#[must_use]
	pub const fn with_schema_hash(mut self, yes: bool) -> Self {
		self.include_schema_hash = yes;
		self
	}
}

/// Extracts the canonical [`Schema`] for a Rust value without writing a full frame.
pub fn extract_schema<T: Serialize + ?Sized>(value: &T, human_readable: bool) -> Result<Schema> {
	let col = serialize_to_column(value, human_readable)?;
	let mut table = SchemaTable::new();
	let root = col.infer_type(&mut table);
	Schema::new(table, root)
}

/// Encodes `value` into a self-describing LKW v1 frame using default [`Options`].
pub fn to_bytes<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>> {
	to_bytes_with(value, Options::default())
}

/// Encodes `value` into a self-describing LKW v1 frame using `options`.
pub fn to_bytes_with<T: Serialize + ?Sized>(value: &T, options: Options) -> Result<Vec<u8>> {
	let mut table = SchemaTable::new();
	let mut payload = Vec::with_capacity(64);
	let root = crate::direct_ser::serialize_direct(
		value,
		&mut table,
		&mut payload,
		options.human_readable,
	)?;

	let header_len = if options.include_schema_hash { 10 } else { 2 };
	let mut buf = Vec::with_capacity(header_len + table.types.len() * 24 + payload.len() + 16);
	buf.resize(header_len, 0);
	table.encode(&mut buf);
	write_uvarint(&mut buf, u64::from(root));
	let fingerprint = if options.include_schema_hash {
		Some(xxhash_rust::xxh3::xxh3_64(&buf[header_len..]))
	} else {
		None
	};

	buf.extend_from_slice(&payload);

	finish_frame_in_place(buf, header_len, true, fingerprint, options)
}

/// Encodes an already-built 1-row [`Column`] into a self-describing LKW v1 frame.
pub fn encode_column_self_describing(col: &Column, options: Options) -> Result<Vec<u8>> {
	let mut table = SchemaTable::new();
	let root = col.infer_type(&mut table);

	let header_len = if options.include_schema_hash { 10 } else { 2 };
	let mut buf = Vec::with_capacity(64 + header_len);
	buf.resize(header_len, 0);
	table.encode(&mut buf);
	write_uvarint(&mut buf, u64::from(root));
	let fingerprint = if options.include_schema_hash {
		Some(xxhash_rust::xxh3::xxh3_64(&buf[header_len..]))
	} else {
		None
	};

	encode_root(&mut buf, col);

	finish_frame_in_place(buf, header_len, true, fingerprint, options)
}

/// Encodes `value` in compiled/schema-negotiated mode (`SELF_DESCRIBING = 0`),
/// omitting the schema table from the wire frame completely.
///
/// Returns `(frame_bytes, schema)`. Tiny payloads shrink down to 3+ bytes.
pub fn to_bytes_compiled<T: Serialize + ?Sized>(
	value: &T,
	options: Options,
) -> Result<(Vec<u8>, Schema)> {
	let header_len = if options.include_schema_hash { 10 } else { 2 };
	let mut table = SchemaTable::new();
	let mut buf = Vec::with_capacity(32 + header_len);
	buf.resize(header_len, 0);
	let root =
		crate::direct_ser::serialize_direct(value, &mut table, &mut buf, options.human_readable)?;
	let schema = Schema::new(table, root)?;

	let frame = finish_frame_in_place(buf, header_len, false, Some(schema.fingerprint), options)?;
	Ok((frame, schema))
}

/// Encodes `value` using an already-known [`Schema`]; verifies the value's
/// inferred schema matches `expected` before omitting the schema table.
pub fn to_bytes_with_schema<T: Serialize + ?Sized>(
	value: &T,
	expected: &Schema,
	options: Options,
) -> Result<Vec<u8>> {
	let (frame, actual) = to_bytes_compiled(value, options)?;

	if actual.fingerprint != expected.fingerprint {
		return Err(Error::SchemaMismatch {
			expected: expected.fingerprint,
			actual: actual.fingerprint,
		});
	}

	Ok(frame)
}

fn finish_frame_in_place(
	mut buf: Vec<u8>,
	header_len: usize,
	self_describing: bool,
	fingerprint: Option<u64>,
	options: Options,
) -> Result<Vec<u8>> {
	let mut flags = VERSION;

	if self_describing {
		flags |= flag::SELF_DESCRIBING;
	}

	if options.include_schema_hash && fingerprint.is_some() {
		flags |= flag::HAS_SCHEMA_HASH;
	}

	let body = &buf[header_len..];
	let compressed: Option<(u8, Vec<u8>)> = if body.len() >= options.compression_threshold {
		try_compress(body, options.compression)?
	} else {
		None
	};

	if let Some((comp_flag, comp_bytes)) = compressed {
		flags |= comp_flag;
		let body_len = body.len() as u64;
		let mut out = Vec::with_capacity(header_len + 5 + comp_bytes.len());
		out.push(MAGIC);
		out.push(flags);

		if options.include_schema_hash
			&& let Some(fp) = fingerprint
		{
			out.extend_from_slice(&fp.to_le_bytes());
		}

		write_uvarint(&mut out, body_len);
		out.extend_from_slice(&comp_bytes);

		return Ok(out);
	}

	buf[0] = MAGIC;
	buf[1] = flags;

	if options.include_schema_hash
		&& let Some(fp) = fingerprint
	{
		buf[2..10].copy_from_slice(&fp.to_le_bytes());
	}
	Ok(buf)
}

#[cfg_attr(not(feature = "deflate"), allow(clippy::unnecessary_wraps))]
fn try_compress(body: &[u8], mode: Compression) -> Result<Option<(u8, Vec<u8>)>> {
	match mode {
		Compression::None => Ok(None),
		Compression::Lz4 => {
			let c = lz4::compress_block(body);
			// Only emit compressed if it saves at least 5% + framing overhead.
			if c.len() + 8 < body.len() {
				Ok(Some((flag::COMPRESSION_LZ4, c)))
			} else {
				Ok(None)
			}
		}
		#[cfg(feature = "deflate")]
		Compression::Deflate => {
			use std::io::Write;
			let mut encoder = flate2::write::DeflateEncoder::new(
				Vec::with_capacity(body.len() / 2),
				flate2::Compression::fast(),
			);
			encoder
				.write_all(body)
				.map_err(|e| Error::DecompressFailed(e.to_string()))?;
			let c = encoder
				.finish()
				.map_err(|e| Error::DecompressFailed(e.to_string()))?;
			if c.len() + 8 < body.len() {
				Ok(Some((flag::COMPRESSION_DEFLATE, c)))
			} else {
				Ok(None)
			}
		}
	}
}

/// Decoded frame envelope and root [`Column`].
#[derive(Clone, Debug)]
pub struct DecodedFrame {
	/// Schema used to decode the frame (embedded or external).
	pub schema: Schema,
	/// Decoded 1-row root [`Column`].
	pub root: Column,
}

/// Decodes a self-describing LKW v1 frame into `T` using default [`Limits`].
pub fn from_bytes<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
	from_bytes_with(bytes, None, &Limits::default(), false)
}

struct FrameHeader {
	self_describing: bool,
	wire_hash: Option<u64>,
}

enum FrameBody<'a> {
	Borrowed(&'a [u8]),
	Owned(Vec<u8>),
}

impl FrameBody<'_> {
	#[inline]
	fn as_slice(&self) -> &[u8] {
		match self {
			Self::Borrowed(s) => s,
			Self::Owned(v) => v,
		}
	}
}

fn decode_header_and_body<'a>(
	bytes: &'a [u8],
	limits: &Limits,
) -> Result<(FrameHeader, FrameBody<'a>)> {
	Limits::check("max_frame_bytes", bytes.len(), limits.max_frame_bytes)?;
	let mut cur = Cursor::new(bytes);
	let magic = cur.read_u8()?;

	if magic != MAGIC {
		return Err(Error::InvalidMagic(magic));
	}

	let flags = cur.read_u8()?;

	if (flags & flag::RESERVED_MASK) != 0 {
		return Err(Error::UnsupportedVersion(flags));
	}

	let version = flags & flag::VERSION_MASK;

	if version != VERSION {
		return Err(Error::UnsupportedVersion(version));
	}

	let self_describing = (flags & flag::SELF_DESCRIBING) != 0;
	let has_hash = (flags & flag::HAS_SCHEMA_HASH) != 0;
	let comp = flags & flag::COMPRESSION_MASK;
	let wire_hash = if has_hash {
		Some(cur.read_u64_le()?)
	} else {
		None
	};

	let body = match comp {
		flag::COMPRESSION_NONE => FrameBody::Borrowed(cur.rest()),
		flag::COMPRESSION_LZ4 => {
			let expected = cur.read_usize()?;
			Limits::check(
				"max_uncompressed_bytes",
				expected,
				limits.max_uncompressed_bytes,
			)?;
			FrameBody::Owned(lz4::decompress_block(cur.rest(), expected)?)
		}
		flag::COMPRESSION_DEFLATE => {
			let expected = cur.read_usize()?;
			Limits::check(
				"max_uncompressed_bytes",
				expected,
				limits.max_uncompressed_bytes,
			)?;
			FrameBody::Owned(decompress_deflate(cur.rest(), expected)?)
		}
		other => return Err(Error::UnsupportedCompression(other >> 3)),
	};

	Ok((
		FrameHeader {
			self_describing,
			wire_hash,
		},
		body,
	))
}

/// Decodes an LKW v1 frame into `T` with explicit external schema, [`Limits`],
/// and `human_readable` setting.
pub fn from_bytes_with<T: DeserializeOwned>(
	bytes: &[u8],
	external_schema: Option<&Schema>,
	limits: &Limits,
	human_readable: bool,
) -> Result<T> {
	let (hdr, body) = decode_header_and_body(bytes, limits)?;
	let mut bcur = Cursor::new(body.as_slice());
	let value = if hdr.self_describing {
		if let Some(expected) = hdr.wire_hash {
			let embedded = Schema::decode(&mut bcur, limits)?;

			if embedded.fingerprint != expected {
				return Err(Error::SchemaMismatch {
					expected,
					actual: embedded.fingerprint,
				});
			}

			crate::direct_de::deserialize_direct(
				crate::direct_de::SchemaView::Owned(&embedded.table),
				embedded.root,
				&mut bcur,
				limits,
				human_readable,
			)?
		} else {
			let (table, root_ty) =
				crate::direct_de::SchemaTableRef::decode_with_root(&mut bcur, limits)?;
			let owned_cache = core::cell::OnceCell::new();

			crate::direct_de::deserialize_direct(
				crate::direct_de::SchemaView::Borrowed(&table, &owned_cache),
				root_ty,
				&mut bcur,
				limits,
				human_readable,
			)?
		}
	} else {
		let ext = external_schema.ok_or(Error::MissingExternalSchema)?;

		if let Some(actual) = hdr.wire_hash
			&& ext.fingerprint != actual
		{
			return Err(Error::SchemaMismatch {
				expected: ext.fingerprint,
				actual,
			});
		}
		crate::direct_de::deserialize_direct(
			crate::direct_de::SchemaView::Owned(&ext.table),
			ext.root,
			&mut bcur,
			limits,
			human_readable,
		)?
	};

	bcur.finish()?;
	Ok(value)
}

/// Decodes a frame into its [`Schema`] and [`Column`] tree (useful for
/// inspection, schema caching, or JSON transcoding).
pub fn decode_frame(
	bytes: &[u8],
	external_schema: Option<&Schema>,
	limits: &Limits,
) -> Result<DecodedFrame> {
	let (hdr, body) = decode_header_and_body(bytes, limits)?;
	let mut bcur = Cursor::new(body.as_slice());
	let schema = if hdr.self_describing {
		let embedded = Schema::decode(&mut bcur, limits)?;

		if let Some(expected) = hdr.wire_hash
			&& embedded.fingerprint != expected
		{
			return Err(Error::SchemaMismatch {
				expected,
				actual: embedded.fingerprint,
			});
		}
		embedded
	} else {
		let ext = external_schema.ok_or(Error::MissingExternalSchema)?;

		if let Some(actual) = hdr.wire_hash
			&& ext.fingerprint != actual
		{
			return Err(Error::SchemaMismatch {
				expected: ext.fingerprint,
				actual,
			});
		}
		ext.clone()
	};

	let root = decode_root(&schema.table, schema.root, &mut bcur, limits)?;
	bcur.finish()?;
	Ok(DecodedFrame { schema, root })
}

/// Decodes a self-describing frame directly into its 1-row root [`Column`]
/// without computing a schema fingerprint when no wire hash is present.
pub fn decode_self_describing_column(bytes: &[u8], limits: &Limits) -> Result<Column> {
	let (hdr, body) = decode_header_and_body(bytes, limits)?;

	if !hdr.self_describing {
		return Err(Error::MissingExternalSchema);
	}

	let mut bcur = Cursor::new(body.as_slice());
	let table = SchemaTable::decode(&mut bcur, limits)?;
	let root_ty = u32::try_from(bcur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
	let _ = table.resolve(root_ty)?;
	let root = decode_root(&table, root_ty, &mut bcur, limits)?;

	bcur.finish()?;
	Ok(root)
}

#[cfg(feature = "deflate")]
fn decompress_deflate(input: &[u8], expected: usize) -> Result<Vec<u8>> {
	use std::io::Read;
	let mut decoder = flate2::read::DeflateDecoder::new(input);
	let mut out = Vec::with_capacity(expected.min(65_536));
	let mut limited = decoder.by_ref().take((expected as u64).saturating_add(1));
	limited
		.read_to_end(&mut out)
		.map_err(|e| Error::DecompressFailed(e.to_string()))?;

	if out.len() != expected {
		return Err(Error::DecompressFailed(alloc::format!(
			"deflate decoded {} bytes, expected {expected}",
			out.len()
		)));
	}

	Ok(out)
}

#[cfg(not(feature = "deflate"))]
fn decompress_deflate(_input: &[u8], _expected: usize) -> Result<Vec<u8>> {
	Err(Error::UnsupportedCompression(2))
}

/// Converts any self-describing LKW v1 frame directly into a `serde_json::Value`
/// without needing any Rust types or schemas (for `DevTools`, CLI inspection, and debugging).
#[cfg(feature = "json")]
pub fn to_json_value(bytes: &[u8]) -> Result<serde_json::Value> {
	to_json_value_with(bytes, None, &Limits::default())
}

/// Converts an LKW v1 frame into a `serde_json::Value` with optional external schema and limits.
#[cfg(feature = "json")]
pub fn to_json_value_with(
	bytes: &[u8],
	external_schema: Option<&Schema>,
	limits: &Limits,
) -> Result<serde_json::Value> {
	let frame = decode_frame(bytes, external_schema, limits)?;
	let mut cur = crate::column::ColCursor::for_col(&frame.root);
	Ok(crate::column::extract_json_row(&frame.root, &mut cur))
}

/// Encodes an untyped `serde_json::Value` into a self-describing LKW v1 frame
/// using full columnar Struct-of-Arrays encoding for JSON objects and arrays of
/// objects (ideal for JSON gateways, WASM bridges, and dynamic payloads).
#[cfg(feature = "json")]
pub fn from_json_value(value: &serde_json::Value, options: Options) -> Result<Vec<u8>> {
	let col = crate::ser::json_value_to_column(value);
	encode_column_self_describing(&col, options)
}

/// Default maximum number of schemas retained by a [`SchemaCache`].
pub const DEFAULT_SCHEMA_CACHE_ENTRIES: usize = 512;

/// Connection-scoped schema cache for persistent transports (`WebSockets`, streams, IPC).
///
/// The first frame with a given schema sends `SELF_DESCRIBING = 1` + `HAS_SCHEMA_HASH`;
/// every subsequent frame with the same schema omits the `SchemaTable` completely
/// and carries only the 8-byte fingerprint (or connection-local schema lookup).
///
/// Retains at most [`Self::max_entries`] schemas (defaulting to
/// [`DEFAULT_SCHEMA_CACHE_ENTRIES`]) using least-recently-used eviction so long-lived
/// connections emitting dynamic schemas cannot grow memory without bound. When an
/// evicted schema is encoded again later, [`Self::encode`] automatically re-emits it
/// as self-describing so peers stay synchronized.
#[derive(Clone, Debug)]
pub struct SchemaCache {
	by_fingerprint: BTreeMap<u64, Schema>,
	order: VecDeque<u64>,
	max_entries: usize,
	scratch: Vec<u8>,
}

impl Default for SchemaCache {
	fn default() -> Self {
		Self::with_max_entries(DEFAULT_SCHEMA_CACHE_ENTRIES)
	}
}

impl SchemaCache {
	/// Default maximum number of cached schemas.
	pub const DEFAULT_MAX_ENTRIES: usize = DEFAULT_SCHEMA_CACHE_ENTRIES;

	/// Creates an empty schema cache with the default capacity
	/// ([`DEFAULT_SCHEMA_CACHE_ENTRIES`]).
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Creates an empty schema cache retaining at most `max_entries` schemas
	/// (clamped to at least `1`).
	#[must_use]
	pub fn with_max_entries(max_entries: usize) -> Self {
		Self {
			by_fingerprint: BTreeMap::new(),
			order: VecDeque::new(),
			max_entries: max_entries.max(1),
			scratch: Vec::new(),
		}
	}

	/// Maximum number of cached schemas retained before eviction.
	#[must_use]
	pub const fn max_entries(&self) -> usize {
		self.max_entries
	}

	/// Number of cached schemas.
	#[must_use]
	pub fn len(&self) -> usize {
		self.by_fingerprint.len()
	}

	/// Whether the cache is empty.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.by_fingerprint.is_empty()
	}

	/// Removes all cached schemas while preserving the configured capacity.
	pub fn clear(&mut self) {
		self.by_fingerprint.clear();
		self.order.clear();
	}

	/// Registers a schema explicitly, evicting the least-recently-used entry if at capacity.
	pub fn insert(&mut self, schema: Schema) {
		self.insert_entry(schema);
	}

	fn touch(&mut self, fingerprint: u64) {
		if self.order.back() == Some(&fingerprint) {
			return;
		}
		self.order.retain(|&fp| fp != fingerprint);
		self.order.push_back(fingerprint);
	}

	fn insert_entry(&mut self, schema: Schema) {
		let fp = schema.fingerprint;
		if let Entry::Occupied(mut entry) = self.by_fingerprint.entry(fp) {
			entry.insert(schema);
			self.touch(fp);
			return;
		}

		while self.by_fingerprint.len() >= self.max_entries {
			let Some(evicted) = self.order.pop_front() else {
				break;
			};
			self.by_fingerprint.remove(&evicted);
		}

		self.by_fingerprint.insert(fp, schema);
		self.order.push_back(fp);
	}

	/// Encodes `value`, sending the full schema table only on first sight and
	/// omitting it on every subsequent call for the same schema.
	pub fn encode<T: Serialize + ?Sized>(
		&mut self,
		value: &T,
		mut options: Options,
	) -> Result<Vec<u8>> {
		let header_len = 10usize;
		let mut table = SchemaTable::new();
		let mut buf = Vec::with_capacity(header_len + 64);
		buf.resize(header_len, 0);
		let root = crate::direct_ser::serialize_direct(
			value,
			&mut table,
			&mut buf,
			options.human_readable,
		)?;

		self.scratch.clear();
		table.encode(&mut self.scratch);
		write_uvarint(&mut self.scratch, u64::from(root));
		let fingerprint = xxhash_rust::xxh3::xxh3_64(&self.scratch);
		options.include_schema_hash = true;

		if self.by_fingerprint.contains_key(&fingerprint) {
			let frame = finish_frame_in_place(buf, header_len, false, Some(fingerprint), options)?;
			self.touch(fingerprint);
			return Ok(frame);
		}

		let schema = Schema::from_fingerprint(table, root, fingerprint);
		let mut full =
			Vec::with_capacity(header_len + self.scratch.len() + (buf.len() - header_len));
		full.resize(header_len, 0);
		full.extend_from_slice(&self.scratch);
		full.extend_from_slice(&buf[header_len..]);
		let frame = finish_frame_in_place(full, header_len, true, Some(fingerprint), options)?;
		self.insert_entry(schema);
		Ok(frame)
	}

	/// Decodes a frame produced by [`Self::encode`], caching newly observed schemas.
	pub fn decode<T: DeserializeOwned>(
		&mut self,
		bytes: &[u8],
		limits: &Limits,
		human_readable: bool,
	) -> Result<T> {
		let (hdr, body) = decode_header_and_body(bytes, limits)?;
		let mut bcur = Cursor::new(body.as_slice());

		if !hdr.self_describing {
			let hash = hdr.wire_hash.ok_or(Error::MissingExternalSchema)?;
			let value = {
				let ext = self
					.by_fingerprint
					.get(&hash)
					.ok_or(Error::MissingExternalSchema)?;
				let value = crate::direct_de::deserialize_direct(
					crate::direct_de::SchemaView::Owned(&ext.table),
					ext.root,
					&mut bcur,
					limits,
					human_readable,
				)?;
				bcur.finish()?;
				value
			};
			self.touch(hash);

			return Ok(value);
		}

		let embedded = Schema::decode(&mut bcur, limits)?;

		if let Some(expected) = hdr.wire_hash
			&& embedded.fingerprint != expected
		{
			return Err(Error::SchemaMismatch {
				expected,
				actual: embedded.fingerprint,
			});
		}
		let value = crate::direct_de::deserialize_direct(
			crate::direct_de::SchemaView::Owned(&embedded.table),
			embedded.root,
			&mut bcur,
			limits,
			human_readable,
		)?;
		bcur.finish()?;
		self.insert_entry(embedded);
		Ok(value)
	}

	/// Encodes a `serde_json::Value` using full columnar Struct-of-Arrays
	/// encoding, embedding the `SchemaTable` only on first sight and omitting
	/// it on every subsequent frame with the same schema fingerprint.
	#[cfg(feature = "json")]
	pub fn encode_json_value(
		&mut self,
		value: &serde_json::Value,
		mut options: Options,
	) -> Result<Vec<u8>> {
		let col = crate::ser::json_value_to_column(value);
		let mut table = SchemaTable::new();
		let root = col.infer_type(&mut table);

		self.scratch.clear();
		table.encode(&mut self.scratch);
		write_uvarint(&mut self.scratch, u64::from(root));
		let fingerprint = xxhash_rust::xxh3::xxh3_64(&self.scratch);
		options.include_schema_hash = true;

		let header_len = 10usize;
		if self.by_fingerprint.contains_key(&fingerprint) {
			let mut buf = Vec::with_capacity(header_len + 64);
			buf.resize(header_len, 0);
			encode_root(&mut buf, &col);
			let frame = finish_frame_in_place(buf, header_len, false, Some(fingerprint), options)?;
			self.touch(fingerprint);
			return Ok(frame);
		}

		let schema = Schema::from_fingerprint(table, root, fingerprint);
		let mut buf = Vec::with_capacity(header_len + self.scratch.len() + 64);
		buf.resize(header_len, 0);
		buf.extend_from_slice(&self.scratch);
		encode_root(&mut buf, &col);
		let frame = finish_frame_in_place(buf, header_len, true, Some(fingerprint), options)?;
		self.insert_entry(schema);
		Ok(frame)
	}

	/// Decodes a frame produced by [`Self::encode_json_value`] or
	/// [`from_json_value`] directly into a `serde_json::Value`, caching newly
	/// observed schemas for subsequent schema-reference frames.
	#[cfg(feature = "json")]
	pub fn decode_json_value(
		&mut self,
		bytes: &[u8],
		limits: &Limits,
	) -> Result<serde_json::Value> {
		let (hdr, body) = decode_header_and_body(bytes, limits)?;
		let mut bcur = Cursor::new(body.as_slice());

		if !hdr.self_describing {
			let hash = hdr.wire_hash.ok_or(Error::MissingExternalSchema)?;
			let root = {
				let ext = self
					.by_fingerprint
					.get(&hash)
					.ok_or(Error::MissingExternalSchema)?;
				let root = decode_root(&ext.table, ext.root, &mut bcur, limits)?;
				bcur.finish()?;
				root
			};
			self.touch(hash);
			let mut cur = crate::column::ColCursor::for_col(&root);
			return Ok(crate::column::extract_json_row(&root, &mut cur));
		}

		let embedded = Schema::decode(&mut bcur, limits)?;
		if let Some(expected) = hdr.wire_hash
			&& embedded.fingerprint != expected
		{
			return Err(Error::SchemaMismatch {
				expected,
				actual: embedded.fingerprint,
			});
		}
		let root = decode_root(&embedded.table, embedded.root, &mut bcur, limits)?;
		bcur.finish()?;
		self.insert_entry(embedded);
		let mut cur = crate::column::ColCursor::for_col(&root);
		Ok(crate::column::extract_json_row(&root, &mut cur))
	}
}
