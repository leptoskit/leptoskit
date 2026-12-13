//! Ultra-compact universal C-ABI linear-memory WASM bundle exposing the LKW v1
//! binary wire format (`application/vnd.leptoskit.wire.v1`) to any host runtime
//! (Browsers, Node, Deno, Bun, Python/wasmtime, Go/wazero, Ruby, PHP, etc.).
//!
//! Zero `serde_json`, zero `flate2`, zero `std::fmt`, and zero 21-variant
//! `Column` scaffolding: streams JSON directly to/from LKW v1 leaf codecs and
//! pure-Rust LZ4 compression.
//!
//! Exports:
//! - `lkw_alloc(len: usize) -> *mut u8`
//! - `lkw_dealloc(ptr: *mut u8, len: usize)`
//! - `lkw_last_len() -> usize`
//! - `lkw_wire_to_json(ptr: *const u8, len: usize) -> *mut u8` (returns null on error)
//! - `lkw_json_to_wire(ptr: *const u8, len: usize, compression: u32) -> *mut u8`
//!   (`compression`: 0 = None, 1 = LZ4)

#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

use alloc::alloc::Layout;
use alloc::alloc::alloc;
use alloc::alloc::dealloc;
use alloc::borrow::Cow;
use alloc::borrow::ToOwned;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ptr;
use core::slice;
use core::sync::atomic::AtomicUsize;
use core::sync::atomic::Ordering;

use leptoskit_wire::Error;
use leptoskit_wire::Limits;
use leptoskit_wire::MAGIC;
use leptoskit_wire::Result;
use leptoskit_wire::VERSION;
use leptoskit_wire::column::COLUMNAR_THRESHOLD;
use leptoskit_wire::column::leaf::DecodedStr;
use leptoskit_wire::column::leaf::StrArena;
use leptoskit_wire::column::leaf::decode_bool_col;
use leptoskit_wire::column::leaf::decode_bytes_col;
use leptoskit_wire::column::leaf::decode_f32_col;
use leptoskit_wire::column::leaf::decode_f64_col;
use leptoskit_wire::column::leaf::decode_fixed_bytes_col;
use leptoskit_wire::column::leaf::decode_i64_col;
use leptoskit_wire::column::leaf::decode_i128_col;
use leptoskit_wire::column::leaf::decode_str_col_lazy;
use leptoskit_wire::column::leaf::decode_u8_col;
use leptoskit_wire::column::leaf::decode_u64_col;
use leptoskit_wire::column::leaf::decode_u128_col;
use leptoskit_wire::column::leaf::encode_bool_col;
use leptoskit_wire::column::leaf::encode_f64_col;
use leptoskit_wire::column::leaf::encode_i64_col;
use leptoskit_wire::column::leaf::encode_str_col;
use leptoskit_wire::lz4;
use leptoskit_wire::schema::FieldDef;
use leptoskit_wire::schema::ResolvedType;
use leptoskit_wire::schema::SchemaTable;
use leptoskit_wire::schema::TypeDef;
use leptoskit_wire::schema::TypeId;
use leptoskit_wire::schema::VariantKind;
use leptoskit_wire::schema::builtin;
use leptoskit_wire::value::DynValue;
use leptoskit_wire::varint::Cursor;
use leptoskit_wire::varint::write_len_prefixed;
use leptoskit_wire::varint::write_svarint;
use leptoskit_wire::varint::write_uvarint;

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
	core::arch::wasm32::unreachable()
}

/// Minimal O(1) power-of-two segregated free-list allocator for single-threaded
/// `wasm32-unknown-unknown` (~400 bytes compiled vs ~14 KB for `dlmalloc`).
#[cfg(target_arch = "wasm32")]
mod wasm_alloc {
	use core::alloc::GlobalAlloc;
	use core::alloc::Layout;
	use core::arch::wasm32;
	use core::cell::UnsafeCell;
	use core::ptr;

	const PAGE_SIZE: usize = 65_536;
	const MIN_SHIFT: u32 = 4; // 16-byte minimum block & alignment
	const NUM_BUCKETS: usize = 24; // 16 B .. 128 MiB

	struct State {
		free: [*mut u8; NUM_BUCKETS],
		heap_pos: usize,
		heap_end: usize,
	}

	struct WasmAlloc(UnsafeCell<State>);

	// SAFETY: `wasm32-unknown-unknown` without atomics is single-threaded.
	unsafe impl Sync for WasmAlloc {}

	#[global_allocator]
	static ALLOCATOR: WasmAlloc = WasmAlloc(UnsafeCell::new(State {
		free: [ptr::null_mut(); NUM_BUCKETS],
		heap_pos: 0,
		heap_end: 0,
	}));

	#[inline]
	fn bucket_for(size: usize) -> Option<(usize, usize)> {
		let block = size.max(1 << MIN_SHIFT).checked_next_power_of_two()?;
		let idx = (block.trailing_zeros() - MIN_SHIFT) as usize;
		(idx < NUM_BUCKETS).then_some((idx, block))
	}

	impl State {
		unsafe fn bump(&mut self, size: usize, align: usize) -> *mut u8 {
			if self.heap_end == 0 {
				let cur = wasm32::memory_size(0) * PAGE_SIZE;
				self.heap_pos = cur;
				self.heap_end = cur;
			}

			let mask = align - 1;
			let Some(start) = self.heap_pos.checked_add(mask).map(|v| v & !mask) else {
				return ptr::null_mut();
			};
			let Some(end) = start.checked_add(size) else {
				return ptr::null_mut();
			};

			if end > self.heap_end {
				let pages = (end - self.heap_end).div_ceil(PAGE_SIZE);

				if wasm32::memory_grow(0, pages) == usize::MAX {
					return ptr::null_mut();
				}

				self.heap_end = wasm32::memory_size(0) * PAGE_SIZE;
			}

			self.heap_pos = end;
			start as *mut u8
		}
	}

	// SAFETY: single-threaded wasm32; bucketed blocks are >= 16 B and 16-byte aligned.
	unsafe impl GlobalAlloc for WasmAlloc {
		unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
			let st = unsafe { &mut *self.0.get() };

			if layout.align() <= 16
				&& let Some((idx, block)) = bucket_for(layout.size())
			{
				let head = st.free[idx];

				if !head.is_null() {
					st.free[idx] = unsafe { ptr::read(head.cast::<*mut u8>()) };

					return head;
				}

				return unsafe { st.bump(block, 16) };
			}

			unsafe { st.bump(layout.size().max(16), layout.align().max(16)) }
		}

		unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
			if ptr.is_null() || layout.align() > 16 {
				return;
			}

			if let Some((idx, _)) = bucket_for(layout.size()) {
				let st = unsafe { &mut *self.0.get() };
				unsafe { ptr::write(ptr.cast::<*mut u8>(), st.free[idx]) };
				st.free[idx] = ptr;
			}
		}

		unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
			if layout.align() <= 16
				&& let Some((old_idx, _)) = bucket_for(layout.size())
				&& let Some((new_idx, _)) = bucket_for(new_size)
				&& old_idx == new_idx
			{
				return ptr;
			}
			let Ok(new_layout) = Layout::from_size_align(new_size, layout.align()) else {
				return ptr::null_mut();
			};
			let dst = unsafe { self.alloc(new_layout) };

			if !dst.is_null() {
				unsafe {
					ptr::copy_nonoverlapping(ptr, dst, layout.size().min(new_size));
					self.dealloc(ptr, layout);
				}
			}

			dst
		}
	}
}

static LAST_LEN: AtomicUsize = AtomicUsize::new(0);

#[unsafe(no_mangle)]
pub extern "C" fn lkw_alloc(len: usize) -> *mut u8 {
	if len == 0 {
		return ptr::null_mut();
	}

	let Ok(layout) = Layout::from_size_align(len, 1) else {
		return ptr::null_mut();
	};
	// SAFETY: non-zero size, alignment 1.
	unsafe { alloc(layout) }
}

/// Frees a buffer previously allocated by [`lkw_alloc`].
///
/// # Safety
/// `ptr` must have been allocated by `lkw_alloc(len)` and not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lkw_dealloc(ptr: *mut u8, len: usize) {
	if ptr.is_null() || len == 0 {
		return;
	}

	if let Ok(layout) = Layout::from_size_align(len, 1) {
		// SAFETY: caller guarantees `(ptr, len)` came from `lkw_alloc`.
		unsafe { dealloc(ptr, layout) };
	}
}

#[unsafe(no_mangle)]
pub extern "C" fn lkw_last_len() -> usize {
	LAST_LEN.load(Ordering::Relaxed)
}

fn export_bytes(bytes: Vec<u8>) -> *mut u8 {
	let len = bytes.len();
	LAST_LEN.store(len, Ordering::Relaxed);

	if len == 0 {
		return ptr::null_mut();
	}

	let ptr = lkw_alloc(len);

	if ptr.is_null() {
		LAST_LEN.store(0, Ordering::Relaxed);

		return ptr::null_mut();
	}

	// SAFETY: freshly allocated buffer of `len` bytes.
	unsafe {
		ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, len);
	}
	ptr
}

/// Decodes any self-describing LKW v1 frame directly into UTF-8 JSON bytes.
///
/// # Safety
/// If `len > 0`, `ptr` must point to `len` readable bytes in WASM linear memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lkw_wire_to_json(ptr: *const u8, len: usize) -> *mut u8 {
	if ptr.is_null() && len > 0 {
		LAST_LEN.store(0, Ordering::Relaxed);

		return ptr::null_mut();
	}

	// SAFETY: caller passed valid linear-memory slice `(ptr, len)`.
	let input = if len == 0 {
		&[]
	} else {
		unsafe { slice::from_raw_parts(ptr, len) }
	};

	match wire_to_json(input) {
		Ok(out) => export_bytes(out),
		Err(_) => {
			LAST_LEN.store(0, Ordering::Relaxed);
			ptr::null_mut()
		}
	}
}

/// Encodes UTF-8 JSON bytes directly into a self-describing columnar LKW v1 frame.
/// `compression`: `0` = None, `1` = LZ4.
///
/// # Safety
/// If `len > 0`, `ptr` must point to `len` readable bytes in WASM linear memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lkw_json_to_wire(ptr: *const u8, len: usize, compression: u32) -> *mut u8 {
	if ptr.is_null() && len > 0 {
		LAST_LEN.store(0, Ordering::Relaxed);

		return ptr::null_mut();
	}

	// SAFETY: caller passed valid linear-memory slice `(ptr, len)`.
	let input = if len == 0 {
		&[]
	} else {
		unsafe { slice::from_raw_parts(ptr, len) }
	};

	match json_to_wire(input, compression) {
		Ok(wire) => export_bytes(wire),
		Err(()) => {
			LAST_LEN.store(0, Ordering::Relaxed);
			ptr::null_mut()
		}
	}
}

// ===========================================================================
// PART 1: Direct streaming LKW v1 -> UTF-8 JSON decoder (zero Column tree!)
// ===========================================================================

fn wire_to_json(bytes: &[u8]) -> Result<Vec<u8>> {
	let limits = Limits::default();
	Limits::check("max_frame_bytes", bytes.len(), limits.max_frame_bytes)?;
	let mut cur = Cursor::new(bytes);
	let magic = cur.read_u8()?;

	if magic != MAGIC {
		return Err(Error::InvalidMagic(magic));
	}

	let flags = cur.read_u8()?;

	if (flags & 0xC0) != 0 || (flags & 0x03) != VERSION {
		return Err(Error::UnsupportedVersion(flags));
	}

	if (flags & 0x04) == 0 {
		return Err(Error::MissingExternalSchema);
	}

	if (flags & 0x20) != 0 {
		let _ = cur.read_u64_le()?;
	}

	let owned_body: Vec<u8>;

	let body: &[u8] = match flags & 0x18 {
		0x00 => cur.rest(),
		0x08 => {
			let expected = cur.read_usize()?;
			Limits::check(
				"max_uncompressed_bytes",
				expected,
				limits.max_uncompressed_bytes,
			)?;
			owned_body = lz4::decompress_block(cur.rest(), expected)?;
			&owned_body
		}
		other => return Err(Error::UnsupportedCompression(other >> 3)),
	};

	let mut bcur = Cursor::new(body);
	let table = SchemaTable::decode(&mut bcur, &limits)?;
	let root = u32::try_from(bcur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
	let _ = table.resolve(root)?;
	let mut out = Vec::with_capacity(body.len().saturating_mul(2).max(64));
	decode_row_json(&table, root, &mut bcur, &limits, 0, &mut out)?;
	bcur.finish()?;
	Ok(out)
}

/// Compact flat buffer of `N` pre-serialized JSON fragments (only 2 Vecs total).
struct JsonArena {
	data: Vec<u8>,
	offsets: Vec<usize>,
}

impl JsonArena {
	fn with_capacity(count: usize, bytes: usize) -> Self {
		let mut offsets = Vec::with_capacity(count + 1);
		offsets.push(0);
		Self {
			data: Vec::with_capacity(bytes),
			offsets,
		}
	}

	#[inline]
	fn finish_item(&mut self) {
		self.offsets.push(self.data.len());
	}

	#[inline]
	fn get(&self, i: usize) -> &[u8] {
		&self.data[self.offsets[i]..self.offsets[i + 1]]
	}
}

/// Column of `N` decoded values; scalar columns format directly into output JSON
/// without allocating an intermediate `JsonArena`, while `CONST` and `DICT`
/// strings stay unmaterialized.
enum JsonCol {
	Flat(JsonArena),
	Const(Vec<u8>),
	Dict { dict: JsonArena, indices: Vec<u32> },
	Bool(Vec<bool>),
	U8(Vec<u8>),
	I8(Vec<u8>),
	U64(Vec<u64>),
	I64(Vec<i64>),
	F32(Vec<f32>),
	F64(Vec<f64>),
	Str(StrArena),
}

impl JsonCol {
	fn write_item(&self, i: usize, out: &mut Vec<u8>) {
		match self {
			Self::Flat(a) => out.extend_from_slice(a.get(i)),
			Self::Const(b) => out.extend_from_slice(b),
			Self::Dict { dict, indices } => out.extend_from_slice(dict.get(indices[i] as usize)),

			Self::Bool(v) => out.extend_from_slice(if v[i] { b"true" } else { b"false" }),
			Self::U8(v) => write_u64_dec(out, u64::from(v[i])),
			Self::I8(v) => write_i64_dec(out, i64::from(v[i] as i8)),
			Self::U64(v) => write_u64_dec(out, v[i]),
			Self::I64(v) => write_i64_dec(out, v[i]),
			Self::F32(v) => write_f64_json(out, f64::from(v[i])),
			Self::F64(v) => write_f64_json(out, v[i]),
			Self::Str(a) => write_json_str(out, a.get(i)),
		}
	}
}

fn decode_row_json(
	table: &SchemaTable,
	ty: TypeId,
	cur: &mut Cursor<'_>,
	limits: &Limits,
	depth: usize,
	out: &mut Vec<u8>,
) -> Result<()> {
	Limits::check("max_depth", depth, limits.max_depth)?;

	match table.resolve(ty)? {
		ResolvedType::Unit => out.extend_from_slice(b"null"),
		ResolvedType::Bool => {
			out.extend_from_slice(if cur.read_bool()? { b"true" } else { b"false" })
		}
		ResolvedType::U8 => write_u64_dec(out, u64::from(cur.read_u8()?)),
		ResolvedType::I8 => write_i64_dec(out, i64::from(cur.read_u8()? as i8)),
		ResolvedType::U16 | ResolvedType::U32 | ResolvedType::U64 => {
			write_u64_dec(out, cur.read_uvarint()?);
		}
		ResolvedType::Char => {
			let code = u32::try_from(cur.read_uvarint()?).map_err(|_| Error::InvalidVarint)?;
			let ch = char::from_u32(code).ok_or(Error::InvalidChar(code))?;
			let mut buf = [0u8; 4];
			write_json_str(out, ch.encode_utf8(&mut buf));
		}
		ResolvedType::I16 | ResolvedType::I32 | ResolvedType::I64 => {
			write_i64_dec(out, cur.read_svarint()?);
		}
		ResolvedType::U128 => write_u128_dec(out, cur.read_uvarint128()?),
		ResolvedType::I128 => write_i128_dec(out, cur.read_svarint128()?),
		ResolvedType::F32 => write_f64_json(out, f64::from(cur.read_f32()?)),
		ResolvedType::F64 => write_f64_json(out, cur.read_f64()?),
		ResolvedType::Str => write_json_str(out, cur.read_str(limits.max_string_bytes)?),
		ResolvedType::Bytes => write_byte_array_json(out, cur.read_bytes(limits.max_string_bytes)?),
		ResolvedType::Dyn => {
			let dv = DynValue::decode(cur, limits, depth + 1)?;
			write_dyn_json(&dv, out);
		}

		ResolvedType::Compound(def) => match def {
			TypeDef::FixedBytes(w) => write_byte_array_json(out, cur.read_slice(*w as usize)?),
			TypeDef::Option(inner) => {
				if cur.read_bool()? {
					decode_row_json(table, *inner, cur, limits, depth + 1, out)?;
				} else {
					out.extend_from_slice(b"null");
				}
			}
			TypeDef::Seq(elem_ty) => {
				let header = cur.read_uvarint()?;
				out.push(b'[');
				if header != 0 {
					let is_col = (header & 1) != 0;
					let len = usize::try_from(header >> 1).map_err(|_| Error::InvalidVarint)?;
					Limits::check("max_elements", len, limits.max_elements)?;

					if is_col
						&& let ResolvedType::Compound(TypeDef::Struct(fields)) =
							table.resolve(*elem_ty)?
					{
						// Stream columnar structs directly into `out` (zero intermediate row arena!).
						decode_struct_col_direct(table, fields, cur, len, limits, depth + 1, out)?;
					} else if is_col {
						let col = decode_col_json(table, *elem_ty, cur, len, limits, depth + 1)?;

						for i in 0..len {
							if i > 0 {
								out.push(b',');
							}

							col.write_item(i, out);
						}
					} else {
						for i in 0..len {
							if i > 0 {
								out.push(b',');
							}

							decode_row_json(table, *elem_ty, cur, limits, depth + 1, out)?;
						}
					}
				}

				out.push(b']');
			}
			TypeDef::FixedArray { elem, len } => {
				let k = *len as usize;
				out.push(b'[');
				if *elem == builtin::U8 {
					let slice = cur.read_slice(k)?;

					for (i, &b) in slice.iter().enumerate() {
						if i > 0 {
							out.push(b',');
						}

						write_u64_dec(out, u64::from(b));
					}
				} else if *elem == builtin::I8 {
					let slice = cur.read_slice(k)?;

					for (i, &b) in slice.iter().enumerate() {
						if i > 0 {
							out.push(b',');
						}

						write_i64_dec(out, i64::from(b as i8));
					}
				} else {
					for i in 0..k {
						if i > 0 {
							out.push(b',');
						}

						decode_row_json(table, *elem, cur, limits, depth + 1, out)?;
					}
				}

				out.push(b']');
			}
			TypeDef::Tuple(elems) => {
				out.push(b'[');
				for (i, &ety) in elems.iter().enumerate() {
					if i > 0 {
						out.push(b',');
					}

					decode_row_json(table, ety, cur, limits, depth + 1, out)?;
				}

				out.push(b']');
			}
			TypeDef::Map { key, value } => {
				let header = cur.read_uvarint()?;
				out.push(b'{');
				if header != 0 {
					let is_col = (header & 1) != 0;
					let len = usize::try_from(header >> 1).map_err(|_| Error::InvalidVarint)?;
					Limits::check("max_elements", len, limits.max_elements)?;

					if is_col {
						let ks = decode_col_json(table, *key, cur, len, limits, depth + 1)?;
						let vs = decode_col_json(table, *value, cur, len, limits, depth + 1)?;

						for i in 0..len {
							if i > 0 {
								out.push(b',');
							}

							ks.write_item(i, out);
							out.push(b':');
							vs.write_item(i, out);
						}
					} else {
						for i in 0..len {
							if i > 0 {
								out.push(b',');
							}

							decode_row_json(table, *key, cur, limits, depth + 1, out)?;
							out.push(b':');
							decode_row_json(table, *value, cur, limits, depth + 1, out)?;
						}
					}
				}

				out.push(b'}');
			}
			TypeDef::Struct(fields) => {
				decode_struct_row_json(table, fields, cur, limits, depth + 1, out)?;
			}
			TypeDef::Enum(variants) => {
				let slot = cur.read_usize()?;
				let vd = variants.get(slot).ok_or(Error::IndexOutOfBounds {
					what: "enum_variant",
					index: slot as u64,
					len: variants.len(),
				})?;
				match &vd.kind {
					VariantKind::Unit => write_json_str(out, &vd.name),
					VariantKind::Newtype(inner) => {
						out.push(b'{');
						write_json_str(out, &vd.name);
						out.push(b':');
						decode_row_json(table, *inner, cur, limits, depth + 1, out)?;
						out.push(b'}');
					}
					VariantKind::Tuple(elems) => {
						out.push(b'{');
						write_json_str(out, &vd.name);
						out.extend_from_slice(b":[");
						for (i, &ety) in elems.iter().enumerate() {
							if i > 0 {
								out.push(b',');
							}

							decode_row_json(table, ety, cur, limits, depth + 1, out)?;
						}

						out.extend_from_slice(b"]}");
					}
					VariantKind::Struct(fields) => {
						out.push(b'{');
						write_json_str(out, &vd.name);
						out.push(b':');
						decode_struct_row_json(table, fields, cur, limits, depth + 1, out)?;
						out.push(b'}');
					}
				}
			}
		},
	}

	Ok(())
}

fn decode_struct_row_json(
	table: &SchemaTable,
	fields: &[FieldDef],
	cur: &mut Cursor<'_>,
	limits: &Limits,
	depth: usize,
	out: &mut Vec<u8>,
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

	let mask = cur.read_slice(bit_count.div_ceil(8))?;
	let mut bit_idx = 0usize;
	let mut next_bit = || {
		let b = ((mask[bit_idx >> 3] >> (bit_idx & 7)) & 1) != 0;
		bit_idx += 1;
		b
	};
	out.push(b'{');
	let mut first = true;

	for f in fields {
		let present = if f.has_skips { next_bit() } else { true };
		let absorbed = if table.is_bool(f.ty) || table.option_inner(f.ty).is_some() {
			Some(next_bit())
		} else {
			None
		};

		if !present {
			continue;
		}

		if !first {
			out.push(b',');
		}

		first = false;
		write_json_str(out, &f.name);
		out.push(b':');

		if let Some(flag_val) = absorbed {
			if table.is_bool(f.ty) {
				out.extend_from_slice(if flag_val { b"true" } else { b"false" });
			} else if let Some(inner) = table.option_inner(f.ty) {
				if flag_val {
					decode_row_json(table, inner, cur, limits, depth, out)?;
				} else {
					out.extend_from_slice(b"null");
				}
			}
		} else {
			decode_row_json(table, f.ty, cur, limits, depth, out)?;
		}
	}

	out.push(b'}');
	Ok(())
}

fn decode_struct_fields_cols(
	table: &SchemaTable,
	fields: &[FieldDef],
	cur: &mut Cursor<'_>,
	count: usize,
	limits: &Limits,
	depth: usize,
) -> Result<DecodedFieldCols> {
	let wire_fields = cur.read_usize()?;
	Limits::check("max_fields", wire_fields, limits.max_fields)?;
	let mut cols = Vec::with_capacity(fields.len());

	for idx in 0..wire_fields {
		let flen = cur.read_usize()?;
		Limits::check(
			"max_uncompressed_bytes",
			flen,
			limits.max_uncompressed_bytes,
		)?;
		let slice = cur.read_slice(flen)?;

		if idx >= fields.len() {
			continue;
		}

		let fdef = &fields[idx];
		let mut fcur = Cursor::new(slice);
		let mut key_prefix = Vec::with_capacity(fdef.name.len() + 3);

		write_json_str(&mut key_prefix, &fdef.name);
		key_prefix.push(b':');

		if fdef.has_skips {
			let bits = decode_bool_col(&mut fcur, count, limits)?;
			let present_count = bits.iter().filter(|&&b| b).count();
			let jcol = if present_count > 0 {
				decode_col_json(table, fdef.ty, &mut fcur, present_count, limits, depth)?
			} else {
				JsonCol::Const(b"null".to_vec())
			};

			fcur.finish()?;
			cols.push((key_prefix, Some(bits), jcol));
		} else {
			let jcol = decode_col_json(table, fdef.ty, &mut fcur, count, limits, depth)?;
			fcur.finish()?;
			cols.push((key_prefix, None, jcol));
		}
	}

	for fdef in fields.iter().skip(wire_fields) {
		if !fdef.has_skips && table.option_inner(fdef.ty).is_some() {
			let mut key_prefix = Vec::with_capacity(fdef.name.len() + 3);
			write_json_str(&mut key_prefix, &fdef.name);
			key_prefix.push(b':');
			cols.push((key_prefix, None, JsonCol::Const(b"null".to_vec())));
		}
	}

	Ok(cols)
}

type DecodedFieldCols = Vec<(Vec<u8>, Option<Vec<bool>>, JsonCol)>;

fn write_struct_row_from_cols(
	cols: &DecodedFieldCols,
	cursors: &mut [usize],
	row: usize,
	out: &mut Vec<u8>,
) {
	out.push(b'{');
	let mut first = true;

	for (fi, (key_prefix, pres, jcol)) in cols.iter().enumerate() {
		if let Some(bits) = pres
			&& !bits[row]
		{
			continue;
		}

		if !first {
			out.push(b',');
		}

		first = false;
		out.extend_from_slice(key_prefix);
		let pos = cursors[fi];
		cursors[fi] += 1;
		jcol.write_item(pos, out);
	}

	out.push(b'}');
}

fn decode_struct_col_direct(
	table: &SchemaTable,
	fields: &[FieldDef],
	cur: &mut Cursor<'_>,
	count: usize,
	limits: &Limits,
	depth: usize,
	out: &mut Vec<u8>,
) -> Result<()> {
	let cols = decode_struct_fields_cols(table, fields, cur, count, limits, depth)?;
	out.reserve(count.saturating_mul(cols.len().saturating_mul(18).max(8)));
	let mut cursors = vec![0usize; cols.len()];

	for row in 0..count {
		if row > 0 {
			out.push(b',');
		}

		write_struct_row_from_cols(&cols, &mut cursors, row, out);
	}

	Ok(())
}

fn decode_struct_col_arena(
	table: &SchemaTable,
	fields: &[FieldDef],
	cur: &mut Cursor<'_>,
	count: usize,
	limits: &Limits,
	depth: usize,
) -> Result<JsonCol> {
	let cols = decode_struct_fields_cols(table, fields, cur, count, limits, depth)?;
	let mut cursors = vec![0usize; cols.len()];
	let mut a = JsonArena::with_capacity(count, count * 24);

	for row in 0..count {
		write_struct_row_from_cols(&cols, &mut cursors, row, &mut a.data);
		a.finish_item();
	}

	Ok(JsonCol::Flat(a))
}

fn decode_tuple_col_arena(
	table: &SchemaTable,
	elem_tys: &[TypeId],
	cur: &mut Cursor<'_>,
	count: usize,
	limits: &Limits,
	depth: usize,
) -> Result<JsonCol> {
	let mut ecols = Vec::with_capacity(elem_tys.len());

	for &ety in elem_tys {
		ecols.push(decode_col_json(table, ety, cur, count, limits, depth)?);
	}

	let mut a = JsonArena::with_capacity(count, count * 10);

	for row in 0..count {
		a.data.push(b'[');

		for (j, ec) in ecols.iter().enumerate() {
			if j > 0 {
				a.data.push(b',');
			}

			ec.write_item(row, &mut a.data);
		}

		a.data.push(b']');
		a.finish_item();
	}

	Ok(JsonCol::Flat(a))
}

fn decode_col_json(
	table: &SchemaTable,
	ty: TypeId,
	cur: &mut Cursor<'_>,
	count: usize,
	limits: &Limits,
	depth: usize,
) -> Result<JsonCol> {
	Limits::check("max_depth", depth, limits.max_depth)?;
	Limits::check("max_elements", count, limits.max_elements)?;

	if count == 0 {
		return Ok(JsonCol::Const(Vec::new()));
	}

	match table.resolve(ty)? {
		ResolvedType::Unit => Ok(JsonCol::Const(b"null".to_vec())),
		ResolvedType::Bool => Ok(JsonCol::Bool(decode_bool_col(cur, count, limits)?)),
		ResolvedType::U8 => Ok(JsonCol::U8(decode_u8_col(cur, count, limits)?)),
		ResolvedType::I8 => Ok(JsonCol::I8(decode_u8_col(cur, count, limits)?)),
		ResolvedType::U16 | ResolvedType::U32 | ResolvedType::U64 => {
			Ok(JsonCol::U64(decode_u64_col(cur, count, limits)?))
		}
		ResolvedType::Char => {
			let vals = decode_u64_col(cur, count, limits)?;
			let mut a = JsonArena::with_capacity(count, count * 4);
			for v in vals {
				let code = u32::try_from(v).map_err(|_| Error::InvalidVarint)?;
				let ch = char::from_u32(code).ok_or(Error::InvalidChar(code))?;
				let mut buf = [0u8; 4];
				write_json_str(&mut a.data, ch.encode_utf8(&mut buf));
				a.finish_item();
			}

			Ok(JsonCol::Flat(a))
		}
		ResolvedType::I16 | ResolvedType::I32 | ResolvedType::I64 => {
			Ok(JsonCol::I64(decode_i64_col(cur, count, limits)?))
		}
		ResolvedType::U128 => {
			let vals = decode_u128_col(cur, count, limits)?;
			let mut a = JsonArena::with_capacity(count, count * 12);
			for v in vals {
				write_u128_dec(&mut a.data, v);
				a.finish_item();
			}

			Ok(JsonCol::Flat(a))
		}
		ResolvedType::I128 => {
			let vals = decode_i128_col(cur, count, limits)?;
			let mut a = JsonArena::with_capacity(count, count * 12);
			for v in vals {
				write_i128_dec(&mut a.data, v);
				a.finish_item();
			}

			Ok(JsonCol::Flat(a))
		}
		ResolvedType::F32 => Ok(JsonCol::F32(decode_f32_col(cur, count, limits)?)),
		ResolvedType::F64 => Ok(JsonCol::F64(decode_f64_col(cur, count, limits)?)),

		ResolvedType::Str => match decode_str_col_lazy(cur, count, limits)? {
			DecodedStr::Flat(sa) => Ok(JsonCol::Str(sa)),
			DecodedStr::Const { val, .. } => {
				let mut q = Vec::with_capacity(val.len() + 2);
				write_json_str(&mut q, &val);
				Ok(JsonCol::Const(q))
			}
			DecodedStr::Dict { dict, indices } => {
				let mut da = JsonArena::with_capacity(dict.len(), dict.data.len() + dict.len() * 2);
				for i in 0..dict.len() {
					write_json_str(&mut da.data, dict.get(i));
					da.finish_item();
				}

				Ok(JsonCol::Dict { dict: da, indices })
			}
		},

		ResolvedType::Bytes => {
			let ba = decode_bytes_col(cur, count, limits)?;
			let mut a = JsonArena::with_capacity(count, ba.data.len() * 3);
			for i in 0..count {
				write_byte_array_json(&mut a.data, ba.get(i));
				a.finish_item();
			}

			Ok(JsonCol::Flat(a))
		}
		ResolvedType::Dyn => {
			let codec = cur.read_u8()?;
			if codec != 0 {
				return Err(Error::InvalidCodec { kind: "dyn", codec });
			}

			let blen = cur.read_usize()?;
			Limits::check(
				"max_uncompressed_bytes",
				blen,
				limits.max_uncompressed_bytes,
			)?;
			let mut p = Cursor::new(cur.read_slice(blen)?);
			let mut a = JsonArena::with_capacity(count, blen);
			for _ in 0..count {
				let dv = DynValue::decode(&mut p, limits, depth + 1)?;
				write_dyn_json(&dv, &mut a.data);
				a.finish_item();
			}

			p.finish()?;
			Ok(JsonCol::Flat(a))
		}

		ResolvedType::Compound(def) => match def {
			TypeDef::FixedBytes(w) => {
				let width = *w as usize;
				let data = decode_fixed_bytes_col(cur, width, count, limits)?;
				let mut a = JsonArena::with_capacity(count, data.len() * 3);
				for i in 0..count {
					write_byte_array_json(&mut a.data, &data[i * width..(i + 1) * width]);
					a.finish_item();
				}

				Ok(JsonCol::Flat(a))
			}
			TypeDef::Option(inner) => {
				let bits = decode_bool_col(cur, count, limits)?;
				let some_count = bits.iter().filter(|&&b| b).count();
				let inner_col = if some_count > 0 {
					decode_col_json(table, *inner, cur, some_count, limits, depth + 1)?
				} else {
					return Ok(JsonCol::Const(b"null".to_vec()));
				};

				let mut a = JsonArena::with_capacity(count, count * 8);
				let mut pos = 0usize;
				for is_some in bits {
					if is_some {
						inner_col.write_item(pos, &mut a.data);
						pos += 1;
					} else {
						a.data.extend_from_slice(b"null");
					}

					a.finish_item();
				}

				Ok(JsonCol::Flat(a))
			}
			TypeDef::Seq(elem_ty) => {
				let lens = decode_u64_col(cur, count, limits)?;
				let mut total = 0usize;
				for &l in &lens {
					let lu = usize::try_from(l).map_err(|_| Error::InvalidVarint)?;
					total = total.checked_add(lu).ok_or(Error::InvalidVarint)?;
					Limits::check("max_elements", total, limits.max_elements)?;
				}
				let elems = if total > 0 {
					Some(decode_col_json(
						table,
						*elem_ty,
						cur,
						total,
						limits,
						depth + 1,
					)?)
				} else {
					None
				};

				let mut a = JsonArena::with_capacity(count, count * 8);
				let mut pos = 0usize;
				for l in lens {
					a.data.push(b'[');

					if let Some(ec) = &elems {
						for j in 0..(l as usize) {
							if j > 0 {
								a.data.push(b',');
							}

							ec.write_item(pos, &mut a.data);
							pos += 1;
						}
					}

					a.data.push(b']');
					a.finish_item();
				}

				Ok(JsonCol::Flat(a))
			}
			TypeDef::FixedArray { elem, len } => {
				let k = *len as usize;
				let total = count.checked_mul(k).ok_or(Error::InvalidVarint)?;
				Limits::check("max_elements", total, limits.max_elements)?;
				let elems = if total > 0 {
					Some(decode_col_json(
						table,
						*elem,
						cur,
						total,
						limits,
						depth + 1,
					)?)
				} else {
					None
				};

				let mut a = JsonArena::with_capacity(count, count * 8);
				let mut pos = 0usize;
				for _ in 0..count {
					a.data.push(b'[');

					if let Some(ec) = &elems {
						for j in 0..k {
							if j > 0 {
								a.data.push(b',');
							}

							ec.write_item(pos, &mut a.data);
							pos += 1;
						}
					}

					a.data.push(b']');
					a.finish_item();
				}

				Ok(JsonCol::Flat(a))
			}
			TypeDef::Tuple(elem_tys) => {
				decode_tuple_col_arena(table, elem_tys, cur, count, limits, depth + 1)
			}
			TypeDef::Map { key, value } => {
				let lens = decode_u64_col(cur, count, limits)?;
				let mut total = 0usize;
				for &l in &lens {
					let lu = usize::try_from(l).map_err(|_| Error::InvalidVarint)?;
					total = total.checked_add(lu).ok_or(Error::InvalidVarint)?;
					Limits::check("max_elements", total, limits.max_elements)?;
				}
				let kv = if total > 0 {
					let ks = decode_col_json(table, *key, cur, total, limits, depth + 1)?;
					let vs = decode_col_json(table, *value, cur, total, limits, depth + 1)?;
					Some((ks, vs))
				} else {
					None
				};

				let mut a = JsonArena::with_capacity(count, count * 16);
				let mut pos = 0usize;
				for l in lens {
					a.data.push(b'{');

					if let Some((ks, vs)) = &kv {
						for j in 0..(l as usize) {
							if j > 0 {
								a.data.push(b',');
							}

							ks.write_item(pos, &mut a.data);
							a.data.push(b':');
							vs.write_item(pos, &mut a.data);
							pos += 1;
						}
					}

					a.data.push(b'}');
					a.finish_item();
				}

				Ok(JsonCol::Flat(a))
			}
			TypeDef::Struct(fields) => {
				decode_struct_col_arena(table, fields, cur, count, limits, depth + 1)
			}
			TypeDef::Enum(variants) => {
				let slots = decode_u64_col(cur, count, limits)?;
				let mut counts = vec![0usize; variants.len()];
				for &s in &slots {
					let idx = s as usize;

					if idx >= variants.len() {
						return Err(Error::IndexOutOfBounds {
							what: "enum_variant",
							index: s,
							len: variants.len(),
						});
					}

					counts[idx] += 1;
				}

				let mut payloads: Vec<Option<JsonCol>> = Vec::with_capacity(variants.len());
				for (vd, &vcnt) in variants.iter().zip(counts.iter()) {
					if vcnt == 0 {
						payloads.push(None);
						continue;
					}

					let jc = match &vd.kind {
						VariantKind::Unit => None,
						VariantKind::Newtype(inner) => Some(decode_col_json(
							table,
							*inner,
							cur,
							vcnt,
							limits,
							depth + 1,
						)?),
						VariantKind::Tuple(elems) => Some(decode_tuple_col_arena(
							table,
							elems,
							cur,
							vcnt,
							limits,
							depth + 1,
						)?),
						VariantKind::Struct(fields) => Some(decode_struct_col_arena(
							table,
							fields,
							cur,
							vcnt,
							limits,
							depth + 1,
						)?),
					};

					payloads.push(jc);
				}

				let mut vpos = vec![0usize; variants.len()];
				let mut a = JsonArena::with_capacity(count, count * 12);
				for s in slots {
					let idx = s as usize;
					let vd = &variants[idx];

					if let Some(pc) = &payloads[idx] {
						let p = vpos[idx];
						vpos[idx] += 1;
						a.data.push(b'{');
						write_json_str(&mut a.data, &vd.name);
						a.data.push(b':');
						pc.write_item(p, &mut a.data);
						a.data.push(b'}');
					} else {
						write_json_str(&mut a.data, &vd.name);
					}

					a.finish_item();
				}

				Ok(JsonCol::Flat(a))
			}
		},
	}
}

// ===========================================================================
// PART 2: Compact JSON -> columnar LKW v1 encoder
// ===========================================================================

fn encode_dyn_col(vals: &[&DynValue], table: &mut SchemaTable, out: &mut Vec<u8>) -> TypeId {
	if vals.is_empty() {
		return builtin::UNIT;
	}

	if vals.iter().any(|v| matches!(v, DynValue::Null)) {
		let mut present = Vec::with_capacity(vals.len());
		let mut somes = Vec::with_capacity(vals.len());

		for &v in vals {
			if matches!(v, DynValue::Null) {
				present.push(false);
			} else {
				present.push(true);
				somes.push(v);
			}
		}

		if somes.is_empty() {
			return builtin::UNIT;
		}

		encode_bool_col(out, &present);
		let inner = encode_dyn_col(&somes, table, out);

		return table.intern(TypeDef::Option(inner));
	}

	if vals.iter().all(|v| matches!(v, DynValue::Bool(_))) {
		let col: Vec<bool> = vals
			.iter()
			.map(|v| matches!(v, DynValue::Bool(true)))
			.collect();
		encode_bool_col(out, &col);

		return builtin::BOOL;
	}

	if vals.iter().all(|v| matches!(v, DynValue::I64(_))) {
		let col: Vec<i64> = vals
			.iter()
			.map(|v| match v {
				DynValue::I64(x) => *x,
				_ => 0,
			})
			.collect();
		encode_i64_col(out, &col);

		return builtin::I64;
	}

	if vals.iter().all(|v| match v {
		DynValue::F64(_) => true,
		DynValue::I64(x) => (-MAX_SAFE_F64_INT..=MAX_SAFE_F64_INT).contains(x),
		DynValue::U64(x) => *x <= MAX_SAFE_F64_INT as u64,
		_ => false,
	}) {
		let col: Vec<f64> = vals
			.iter()
			.map(|v| match v {
				DynValue::F64(x) => *x,
				DynValue::I64(x) => *x as f64,
				DynValue::U64(x) => *x as f64,
				_ => 0.0,
			})
			.collect();
		encode_f64_col(out, &col);
		return builtin::F64;
	}

	if vals.iter().all(|v| matches!(v, DynValue::Str(_))) {
		let total_bytes: usize = vals
			.iter()
			.map(|v| match v {
				DynValue::Str(s) => s.len(),
				_ => 0,
			})
			.sum();
		let mut arena = StrArena::with_capacity(vals.len(), total_bytes);

		for v in vals {
			if let DynValue::Str(s) = v {
				arena.push(s);
			}
		}

		encode_str_col(out, &arena, 0, vals.len());

		return builtin::STR;
	}

	if vals.iter().all(|v| matches!(v, DynValue::Seq(_))) {
		let mut lens = Vec::with_capacity(vals.len());
		let mut flat = Vec::new();

		for v in vals {
			if let DynValue::Seq(items) = v {
				lens.push(items.len() as u64);
				flat.extend(items.iter());
			}
		}

		out.push(0); // int_codec::RAW_VARINT
		write_len_prefixed(out, |p| {
			for &n in &lens {
				write_uvarint(p, n);
			}
		});
		let elem = if flat.is_empty() {
			builtin::UNIT
		} else {
			encode_dyn_col(&flat, table, out)
		};

		return table.intern(TypeDef::Seq(elem));
	}

	if vals.iter().all(|v| matches!(v, DynValue::Map(_))) {
		let mut names: Vec<&str> = Vec::new();
		let mut present: Vec<Option<Vec<bool>>> = Vec::new();
		let mut cols: Vec<Vec<&DynValue>> = Vec::new();
		let mut seen: Vec<bool> = Vec::new();
		let mut too_many = false;

		for (row_idx, row) in vals.iter().enumerate() {
			let DynValue::Map(entries) = row else {
				too_many = true;
				break;
			};
			seen.fill(false);
			let mut cursor = 0usize;

			for (k, v) in entries {
				let DynValue::Str(ks) = k else {
					too_many = true;
					break;
				};
				let idx = if names.get(cursor).copied() == Some(ks.as_str()) {
					let i = cursor;
					cursor += 1;
					Some(i)
				} else if let Some(i) = names.iter().position(|&n| n == ks.as_str()) {
					cursor = i + 1;
					Some(i)
				} else {
					None
				};

				if let Some(i) = idx {
					if !seen[i] {
						seen[i] = true;
						present[i].iter_mut().for_each(|pr| pr.push(true));
						cols[i].push(v);
					}
				} else {
					if names.len() >= MAX_JSON_STRUCT_FIELDS {
						too_many = true;
						break;
					}

					names.push(ks.as_str());

					if row_idx > 0 {
						let mut pr = vec![false; row_idx];
						pr.push(true);
						present.push(Some(pr));
					} else {
						present.push(None);
					}

					let mut col = Vec::with_capacity(vals.len().saturating_sub(row_idx));
					col.push(v);
					cols.push(col);
					seen.push(true);
					cursor = names.len();
				}
			}

			if too_many {
				break;
			}

			for (i, &is_seen) in seen.iter().enumerate() {
				if !is_seen {
					let pr = present[i].get_or_insert_with(|| vec![true; row_idx]);
					pr.push(false);
				}
			}
		}

		if !too_many {
			write_uvarint(out, names.len() as u64);
			let mut fields = Vec::with_capacity(names.len());

			for ((name, pres), col) in names.into_iter().zip(present).zip(cols) {
				let mut fty = builtin::UNIT;
				write_len_prefixed(out, |buf| {
					if let Some(pr) = &pres {
						encode_bool_col(buf, pr);
					}
					if !col.is_empty() {
						fty = encode_dyn_col(&col, table, buf);
					}
				});
				fields.push(FieldDef {
					name: Cow::Owned(name.to_owned()),
					ty: fty,
					has_skips: pres.is_some(),
				});
			}

			return table.intern(TypeDef::Struct(fields));
		}
	}

	out.push(0); // raw Dyn column
	write_len_prefixed(out, |buf| {
		for v in vals {
			v.encode(buf);
		}
	});
	builtin::DYN
}

fn encode_dyn_node(val: &DynValue, table: &mut SchemaTable, out: &mut Vec<u8>) -> TypeId {
	match val {
		DynValue::Null => builtin::UNIT,
		DynValue::Bool(b) => {
			out.push(u8::from(*b));
			builtin::BOOL
		}
		DynValue::I64(v) => {
			write_svarint(out, *v);
			builtin::I64
		}
		DynValue::U64(v) => {
			write_uvarint(out, *v);
			builtin::U64
		}
		DynValue::F64(v) => {
			out.extend_from_slice(&v.to_le_bytes());
			builtin::F64
		}
		DynValue::Str(s) => {
			write_uvarint(out, s.len() as u64);
			out.extend_from_slice(s.as_bytes());
			builtin::STR
		}

		DynValue::Seq(items) if items.len() >= COLUMNAR_THRESHOLD => {
			write_uvarint(out, ((items.len() as u64) << 1) | 1);
			let refs: Vec<&DynValue> = items.iter().collect();
			let elem = encode_dyn_col(&refs, table, out);
			table.intern(TypeDef::Seq(elem))
		}

		DynValue::Map(entries) if entries.len() <= MAX_JSON_STRUCT_FIELDS => {
			let bool_count = entries
				.iter()
				.filter(|(_, v)| matches!(v, DynValue::Bool(_)))
				.count();
			if bool_count > 0 {
				let start = out.len();
				out.resize(start + bool_count.div_ceil(8), 0);
				let mut bi = 0usize;

				for (_, v) in entries {
					if let DynValue::Bool(b) = v {
						if *b {
							out[start + (bi >> 3)] |= 1u8 << (bi & 7);
						}

						bi += 1;
					}
				}
			}

			let mut fields = Vec::with_capacity(entries.len());
			for (k, v) in entries {
				let name = match k {
					DynValue::Str(s) => s.clone(),
					_ => String::new(),
				};
				let ty = if matches!(v, DynValue::Bool(_)) {
					builtin::BOOL
				} else {
					encode_dyn_node(v, table, out)
				};

				fields.push(FieldDef {
					name: Cow::Owned(name),
					ty,
					has_skips: false,
				});
			}

			table.intern(TypeDef::Struct(fields))
		}

		_ => {
			val.encode(out);
			builtin::DYN
		}
	}
}

fn json_to_wire(input: &[u8], compression: u32) -> core::result::Result<Vec<u8>, ()> {
	let mut parser = JsonParser {
		bytes: input,
		pos: 0,
	};
	let root_val = parser.parse_dyn(0)?;
	parser.skip_ws();

	if parser.pos != parser.bytes.len() {
		return Err(());
	}

	let mut table = SchemaTable::new();
	let mut payload = Vec::with_capacity(64);
	let root = encode_dyn_node(&root_val, &mut table, &mut payload);

	let mut buf = Vec::with_capacity(payload.len() + 64);
	buf.push(MAGIC);
	buf.push(VERSION | 0x04); // SELF_DESCRIBING
	table.encode(&mut buf);
	write_uvarint(&mut buf, u64::from(root));
	buf.extend_from_slice(&payload);

	let body = &buf[2..];

	if compression == 1 && body.len() >= 384 {
		let comp = lz4::compress_block(body);

		if comp.len() + 8 < body.len() {
			let mut out = Vec::with_capacity(8 + comp.len());
			out.push(MAGIC);
			out.push(VERSION | 0x04 | 0x08); // SELF_DESCRIBING | LZ4
			write_uvarint(&mut out, body.len() as u64);

			out.extend_from_slice(&comp);

			return Ok(out);
		}
	}

	Ok(buf)
}

// ---------------------------------------------------------------------------
// Direct zero-serde_json JSON -> DynValue parser
// ---------------------------------------------------------------------------

const MAX_JSON_DEPTH: usize = 64;
const MAX_JSON_STRUCT_FIELDS: usize = 256;
const MAX_SAFE_F64_INT: i64 = (1i64 << 53) - 1;

struct JsonParser<'a> {
	bytes: &'a [u8],
	pos: usize,
}

impl<'a> JsonParser<'a> {
	#[inline]
	fn skip_ws(&mut self) {
		while self.pos < self.bytes.len() {
			match self.bytes[self.pos] {
				b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
				_ => break,
			}
		}
	}

	#[inline]
	fn peek(&mut self) -> Option<u8> {
		self.skip_ws();
		self.bytes.get(self.pos).copied()
	}

	fn parse_string_cow(&mut self) -> core::result::Result<Cow<'a, str>, ()> {
		self.skip_ws();

		if self.bytes.get(self.pos) != Some(&b'"') {
			return Err(());
		}

		self.pos += 1;
		let start = self.pos;

		while self.pos < self.bytes.len() {
			let b = self.bytes[self.pos];

			if b == b'"' {
				let s = core::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| ())?;
				self.pos += 1;

				return Ok(Cow::Borrowed(s));
			}

			if b == b'\\' {
				break;
			}

			if b < 0x20 {
				return Err(());
			}

			self.pos += 1;
		}

		let mut out = String::from_utf8(self.bytes[start..self.pos].to_vec()).map_err(|_| ())?;

		while self.pos < self.bytes.len() {
			let b = self.bytes[self.pos];
			self.pos += 1;

			match b {
				b'"' => return Ok(Cow::Owned(out)),
				b'\\' => {
					let esc = *self.bytes.get(self.pos).ok_or(())?;
					self.pos += 1;
					match esc {
						b'"' => out.push('"'),
						b'\\' => out.push('\\'),
						b'/' => out.push('/'),
						b'b' => out.push('\u{0008}'),
						b'f' => out.push('\u{000C}'),
						b'n' => out.push('\n'),
						b'r' => out.push('\r'),
						b't' => out.push('\t'),
						b'u' => {
							let code = self.parse_hex4()?;
							let cp = if (0xD800..=0xDBFF).contains(&code) {
								(self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u"))
									.then_some(())
									.ok_or(())?;
								self.pos += 2;
								let low = self.parse_hex4()?;
								(0xDC00..=0xDFFF).contains(&low).then_some(()).ok_or(())?;
								0x10000
									+ (((u32::from(code) - 0xD800) << 10)
										| (u32::from(low) - 0xDC00))
							} else {
								u32::from(code)
							};

							out.push(char::from_u32(cp).ok_or(())?);
						}
						_ => return Err(()),
					}
				}

				c if c < 0x20 => return Err(()),
				_ => {
					let ch_start = self.pos - 1;
					while self.pos < self.bytes.len()
						&& self.bytes[self.pos] != b'"'
						&& self.bytes[self.pos] != b'\\'
						&& self.bytes[self.pos] >= 0x20
					{
						self.pos += 1;
					}
					let chunk =
						core::str::from_utf8(&self.bytes[ch_start..self.pos]).map_err(|_| ())?;
					out.push_str(chunk);
				}
			}
		}

		Err(())
	}

	fn parse_hex4(&mut self) -> core::result::Result<u16, ()> {
		let slice = self.bytes.get(self.pos..self.pos + 4).ok_or(())?;
		self.pos += 4;
		let mut val = 0u16;

		for &b in slice {
			let d = match b {
				b'0'..=b'9' => b - b'0',
				b'a'..=b'f' => b - b'a' + 10,
				b'A'..=b'F' => b - b'A' + 10,
				_ => return Err(()),
			};

			val = (val << 4) | u16::from(d);
		}

		Ok(val)
	}

	fn parse_dyn(&mut self, depth: usize) -> core::result::Result<DynValue, ()> {
		if depth > MAX_JSON_DEPTH {
			return Err(());
		}

		match self.peek().ok_or(())? {
			b'n' if self.bytes.get(self.pos..self.pos + 4) == Some(b"null") => {
				self.pos += 4;
				Ok(DynValue::Null)
			}

			b't' if self.bytes.get(self.pos..self.pos + 4) == Some(b"true") => {
				self.pos += 4;
				Ok(DynValue::Bool(true))
			}

			b'f' if self.bytes.get(self.pos..self.pos + 5) == Some(b"false") => {
				self.pos += 5;
				Ok(DynValue::Bool(false))
			}
			b'"' => Ok(DynValue::Str(self.parse_string_cow()?.into_owned())),
			b'[' => {
				self.pos += 1;
				let mut items = Vec::new();
				if self.peek() == Some(b']') {
					self.pos += 1;
					return Ok(DynValue::Seq(items));
				}
				loop {
					items.push(self.parse_dyn(depth + 1)?);

					match self.peek() {
						Some(b',') => self.pos += 1,
						Some(b']') => {
							self.pos += 1;
							return Ok(DynValue::Seq(items));
						}
						_ => return Err(()),
					}
				}
			}
			b'{' => {
				self.pos += 1;
				let mut entries = Vec::new();
				if self.peek() == Some(b'}') {
					self.pos += 1;
					return Ok(DynValue::Map(entries));
				}
				loop {
					let k = self.parse_string_cow()?.into_owned();

					if self.peek() != Some(b':') {
						return Err(());
					}

					self.pos += 1;
					let v = self.parse_dyn(depth + 1)?;
					entries.push((DynValue::Str(k), v));

					match self.peek() {
						Some(b',') => self.pos += 1,
						Some(b'}') => {
							self.pos += 1;
							return Ok(DynValue::Map(entries));
						}
						_ => return Err(()),
					}
				}
			}

			_ => match self.parse_number()? {
				JsonNum::I64(v) => Ok(DynValue::I64(v)),
				JsonNum::U64(v) => Ok(DynValue::U64(v)),
				JsonNum::F64(v) => Ok(DynValue::F64(v)),
			},
		}
	}

	fn parse_number(&mut self) -> core::result::Result<JsonNum, ()> {
		self.skip_ws();
		let mut neg = false;

		if self.bytes.get(self.pos) == Some(&b'-') {
			neg = true;
			self.pos += 1;
		}

		let mut mantissa: u64 = 0;
		let mut digits: usize = 0;
		let mut extra_exp: i32 = 0;

		let mut int_overflow = false;
		let digits_start = self.pos;

		while let Some(&b) = self.bytes.get(self.pos)
			&& b.is_ascii_digit()
		{
			let d = u64::from(b - b'0');

			if digits < 19
				&& let Some(next) = mantissa.checked_mul(10).and_then(|m| m.checked_add(d))
			{
				mantissa = next;
				digits += usize::from(mantissa != 0);
			} else {
				int_overflow = true;
				extra_exp += 1;
			}
			self.pos += 1;
		}

		if self.pos == digits_start {
			return Err(());
		}

		let mut is_float = false;
		let mut frac_digits: i32 = 0;

		if self.bytes.get(self.pos) == Some(&b'.') {
			is_float = true;
			self.pos += 1;
			let fstart = self.pos;

			while let Some(&b) = self.bytes.get(self.pos)
				&& b.is_ascii_digit()
			{
				let d = u64::from(b - b'0');

				if digits < 19
					&& let Some(next) = mantissa.checked_mul(10).and_then(|m| m.checked_add(d))
				{
					mantissa = next;
					digits += usize::from(mantissa != 0);
					frac_digits += 1;
				}
				self.pos += 1;
			}

			if self.pos == fstart {
				return Err(());
			}
		}

		let mut exp: i32 = 0;

		if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
			is_float = true;
			self.pos += 1;
			let mut exp_neg = false;

			if let Some(&sign) = self.bytes.get(self.pos)
				&& (sign == b'+' || sign == b'-')
			{
				exp_neg = sign == b'-';
				self.pos += 1;
			}
			let estart = self.pos;

			while let Some(&b) = self.bytes.get(self.pos) {
				if b.is_ascii_digit() {
					exp = exp.saturating_mul(10).saturating_add(i32::from(b - b'0'));
					self.pos += 1;
				} else {
					break;
				}
			}

			if self.pos == estart {
				return Err(());
			}

			if exp_neg {
				exp = -exp;
			}
		}

		if !is_float && !int_overflow {
			if neg {
				if mantissa == (i64::MAX as u64) + 1 {
					return Ok(JsonNum::I64(i64::MIN));
				}

				if mantissa <= i64::MAX as u64 {
					return Ok(JsonNum::I64(-(mantissa as i64)));
				}
			} else {
				if mantissa <= i64::MAX as u64 {
					return Ok(JsonNum::I64(mantissa as i64));
				}

				return Ok(JsonNum::U64(mantissa));
			}
		}

		let total_exp = exp.saturating_add(extra_exp).saturating_sub(frac_digits);
		let mut f = scale_pow10(mantissa as f64, total_exp);

		if neg {
			f = -f;
		}

		if !f.is_finite() {
			return Err(());
		}

		Ok(JsonNum::F64(f))
	}
}

enum JsonNum {
	I64(i64),
	U64(u64),
	F64(f64),
}

// ===========================================================================
// PART 3: Zero-core::fmt JSON primitive writers
// ===========================================================================

fn write_u64_dec(out: &mut Vec<u8>, mut v: u64) {
	if v == 0 {
		out.push(b'0');

		return;
	}

	let mut buf = [0u8; 20];
	let mut i = 20;

	while v > 0 {
		i -= 1;
		buf[i] = b'0' + (v % 10) as u8;

		v /= 10;
	}

	out.extend_from_slice(&buf[i..]);
}

fn write_i64_dec(out: &mut Vec<u8>, v: i64) {
	if v < 0 {
		out.push(b'-');
		write_u64_dec(out, v.unsigned_abs());
	} else {
		write_u64_dec(out, v as u64);
	}
}

/// Formats `u128` using 32-bit limbs + `u64` division by 10^9 so LLVM never
/// pulls in `compiler_builtins::u128_div_rem` (~1.1 KB in WASM).
fn write_u128_dec(out: &mut Vec<u8>, v: u128) {
	if v == 0 {
		out.push(b'0');

		return;
	}

	let mut limbs = [
		(v >> 96) as u32,
		(v >> 64) as u32,
		(v >> 32) as u32,
		v as u32,
	];
	let mut buf = [0u8; 45];
	let mut i = buf.len();

	while limbs != [0; 4] {
		let mut rem = 0u64;

		for limb in &mut limbs {
			let cur = (rem << 32) | u64::from(*limb);
			*limb = (cur / 1_000_000_000) as u32;
			rem = cur % 1_000_000_000;
		}

		if limbs != [0; 4] {
			for _ in 0..9 {
				i -= 1;
				buf[i] = b'0' + (rem % 10) as u8;
				rem /= 10;
			}
		} else {
			while rem > 0 {
				i -= 1;
				buf[i] = b'0' + (rem % 10) as u8;
				rem /= 10;
			}
		}
	}

	out.extend_from_slice(&buf[i..]);
}

fn write_i128_dec(out: &mut Vec<u8>, v: i128) {
	if v < 0 {
		out.push(b'-');
		write_u128_dec(out, v.unsigned_abs());
	} else {
		write_u128_dec(out, v as u128);
	}
}

fn write_json_str(out: &mut Vec<u8>, s: &str) {
	out.push(b'"');
	let bytes = s.as_bytes();
	let mut start = 0usize;

	for (i, &b) in bytes.iter().enumerate() {
		if b < 0x20 || b == b'"' || b == b'\\' {
			if start < i {
				out.extend_from_slice(&bytes[start..i]);
			}

			match b {
				b'"' => out.extend_from_slice(b"\\\""),
				b'\\' => out.extend_from_slice(b"\\\\"),
				0x08 => out.extend_from_slice(b"\\b"),
				0x0C => out.extend_from_slice(b"\\f"),
				b'\n' => out.extend_from_slice(b"\\n"),
				b'\r' => out.extend_from_slice(b"\\r"),
				b'\t' => out.extend_from_slice(b"\\t"),
				other => {
					const HEX: &[u8; 16] = b"0123456789abcdef";
					out.extend_from_slice(&[
						b'\\',
						b'u',
						b'0',
						b'0',
						HEX[(other >> 4) as usize],
						HEX[(other & 0x0F) as usize],
					]);
				}
			}

			start = i + 1;
		}
	}

	if start < bytes.len() {
		out.extend_from_slice(&bytes[start..]);
	}

	out.push(b'"');
}

fn write_byte_array_json(out: &mut Vec<u8>, bytes: &[u8]) {
	out.push(b'[');

	for (i, &b) in bytes.iter().enumerate() {
		if i > 0 {
			out.push(b',');
		}

		write_u64_dec(out, u64::from(b));
	}

	out.push(b']');
}

const POW10: [f64; 23] = [
	1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
	1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];

fn scale_pow10(mut v: f64, exp: i32) -> f64 {
	if v == 0.0 || exp == 0 {
		return v;
	}

	if exp > 0 {
		let mut e = exp as u32;

		while e > 22 {
			v *= 1e22;
			e -= 22;
		}

		v * POW10[e as usize]
	} else {
		let mut e = exp.unsigned_abs();

		while e > 22 {
			v /= 1e22;
			e -= 22;
		}

		v / POW10[e as usize]
	}
}

fn write_f64_json(out: &mut Vec<u8>, mut v: f64) {
	if !v.is_finite() {
		out.extend_from_slice(b"null");

		return;
	}

	if v == 0.0 {
		if v.is_sign_negative() {
			out.extend_from_slice(b"-0");
		} else {
			out.push(b'0');
		}

		return;
	}

	if v < 0.0 {
		out.push(b'-');
		v = -v;
	}

	if (1e-4..1e15).contains(&v) {
		const IPOW10: [u64; 10] = [
			1,
			10,
			100,
			1_000,
			10_000,
			100_000,
			1_000_000,
			10_000_000,
			100_000_000,
			1_000_000_000,
		];

		for s in 0..=9usize {
			let scaled_f = v * POW10[s];

			if scaled_f > 9_007_199_254_740_991.0 {
				continue;
			}

			let scaled = (scaled_f + 0.5) as u64;

			if (scaled as f64) / POW10[s] != v {
				continue;
			}

			let int_part = scaled / IPOW10[s];
			let frac_part = scaled % IPOW10[s];
			write_u64_dec(out, int_part);

			if s > 0 && frac_part != 0 {
				out.push(b'.');
				let mut f = frac_part;
				let mut buf = [b'0'; 9];

				for slot in buf[..s].iter_mut().rev() {
					*slot = b'0' + (f % 10) as u8;
					f /= 10;
				}

				let mut end = s;

				while end > 0 && buf[end - 1] == b'0' {
					end -= 1;
				}

				out.extend_from_slice(&buf[..end]);
			}

			return;
		}
	}

	let mut exp: i32 = 0;
	let mut norm = v;

	if norm >= 10.0 {
		for &(step_e, step_f) in &[
			(256, 1e256),
			(128, 1e128),
			(64, 1e64),
			(32, 1e32),
			(16, 1e16),
			(8, 1e8),
			(4, 1e4),
			(2, 1e2),
			(1, 1e1),
		] {
			if norm >= step_f {
				norm /= step_f;
				exp += step_e;
			}
		}
	} else if norm < 1.0 {
		for &(step_e, step_f) in &[
			(256, 1e-256),
			(128, 1e-128),
			(64, 1e-64),
			(32, 1e-32),
			(16, 1e-16),
			(8, 1e-8),
			(4, 1e-4),
			(2, 1e-2),
			(1, 1e-1),
		] {
			if norm < step_f {
				norm /= step_f;
				exp -= step_e;
			}
		}

		if norm < 1.0 {
			norm *= 10.0;
			exp -= 1;
		}
	}

	let mut sig = (norm * 1e15 + 0.5) as u64;

	if sig >= 10_000_000_000_000_000 {
		sig /= 10;
		exp += 1;
	}

	let mut digits = [b'0'; 16];
	let mut x = sig;

	for slot in digits.iter_mut().rev() {
		*slot = b'0' + (x % 10) as u8;
		x /= 10;
	}

	let mut end = 16;

	while end > 1 && digits[end - 1] == b'0' {
		end -= 1;
	}

	out.push(digits[0]);

	if end > 1 {
		out.push(b'.');
		out.extend_from_slice(&digits[1..end]);
	}

	out.push(b'e');

	if exp >= 0 {
		out.push(b'+');
		write_u64_dec(out, exp as u64);
	} else {
		out.push(b'-');
		write_u64_dec(out, exp.unsigned_abs() as u64);
	}
}

fn write_dyn_json(v: &DynValue, out: &mut Vec<u8>) {
	match v {
		DynValue::Null => out.extend_from_slice(b"null"),

		DynValue::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
		DynValue::I64(x) => write_i64_dec(out, *x),
		DynValue::U64(x) => write_u64_dec(out, *x),
		DynValue::I128(x) => write_i128_dec(out, *x),
		DynValue::U128(x) => write_u128_dec(out, *x),
		DynValue::F32(x) => write_f64_json(out, f64::from(*x)),
		DynValue::F64(x) => write_f64_json(out, *x),
		DynValue::Char(c) => {
			let mut buf = [0u8; 4];
			write_json_str(out, c.encode_utf8(&mut buf));
		}
		DynValue::Str(s) => write_json_str(out, s),
		DynValue::Bytes(b) => write_byte_array_json(out, b),
		DynValue::Seq(items) => {
			out.push(b'[');
			for (i, it) in items.iter().enumerate() {
				if i > 0 {
					out.push(b',');
				}

				write_dyn_json(it, out);
			}

			out.push(b']');
		}
		DynValue::Map(entries) => {
			out.push(b'{');
			for (i, (k, val)) in entries.iter().enumerate() {
				if i > 0 {
					out.push(b',');
				}

				match k {
					DynValue::Str(s) => write_json_str(out, s),
					other => write_dyn_json(other, out),
				}

				out.push(b':');
				write_dyn_json(val, out);
			}

			out.push(b'}');
		}
		DynValue::Enum { name, payload, .. } => {
			if matches!(payload.as_ref(), DynValue::Null) {
				write_json_str(out, name);
			} else {
				out.push(b'{');
				write_json_str(out, name);
				out.push(b':');
				write_dyn_json(payload, out);
				out.push(b'}');
			}
		}
	}
}
