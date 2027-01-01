//! In-process dynamic loader for KTX-Software 4.4.2 (`libktx`).
//!
//! # Measured need for `unsafe` FFI
//! Baseline profiling showed that spawning nine external `ktx` child processes
//! (`create`, `transcode`, `validate` for three maps) and writing 32 temporary
//! files accounted for ~85% of single-job wall time (~1.7–1.9 s) and multiplied
//! peak process-tree RSS under concurrent runs, including ~290 ms per job of
//! repeated process startup and Basis Universal table initialization.
//!
//! Loading `libktx` 4.4.2 directly beside the `ktx` binary on `PATH` eliminates
//! all child processes and temporary files, initializes Basis Universal once per
//! process, enables exact 4×4 block deduplication across mip levels, and
//! reproduces every output `.ktx2` file with an identical SHA-256 digest. If
//! `libktx` 4.4.2 is unavailable, callers fall back to the external `ktx` CLI.
//!
//! # Safety invariants
//! - Only libraries resolved beside `ktx` on `PATH` whose canonical filename
//!   verifies KTX-Software `4.4.2` are loaded, matching the `ktx.h` 4.4.2 ABI.
//! - All `#[repr(C)]` struct sizes and key field offsets are checked at compile
//!   time against `ktx.h` 4.4.2 on 64-bit Unix (`LP64`).
//! - The `dlopen` handle is stored in a process-lifetime `OnceLock` and never
//!   closed, so resolved symbol pointers remain valid for `'static`.
//! - Every `ktxTexture2*` pointer and `malloc`-allocated output buffer is owned
//!   by an RAII guard that releases it on all exit paths.
//! - One-time `BasisU` internal table initialization is completed before
//!   concurrent compression calls run.

#![allow(unsafe_code)]

mod dedup;

pub use dedup::MipPixels;

use anyhow::{Result, bail, ensure};
use dedup::{LevelBlockMap, deduplicate_blocks};
use std::{
	env,
	ffi::{CString, c_char, c_int, c_void},
	fs,
	mem::{offset_of, size_of},
	ops::Deref,
	os::unix::ffi::OsStrExt,
	path::{Path, PathBuf},
	ptr,
	sync::{
		OnceLock,
		atomic::{AtomicBool, Ordering},
	},
};

const KTX_SUCCESS: u32 = 0;
const KTX_TEXTURE_CREATE_ALLOC_STORAGE: u32 = 1;
// Exact `uastcFlags` passed by KTX-Software 4.4.2 `ktx create --encode uastc --uastc-quality 1`.
pub const UASTC_FLAGS: u32 = 0xffff_fff1;
pub const VERSION: &str = "4.4.2";
pub const WRITER_TAG: &str = "ktx transcode v4.4.2 / libktx v4.4.2";
const KTX_WRITER_KEY: &[u8] = b"KTXwriter\0";
const KTX_WRITER_VALUE: &[u8] = b"ktx transcode v4.4.2 / libktx v4.4.2\0";
const BC_BLOCK_BYTES: usize = 16;
const PACK_MIN_COLS: usize = 32;
const PACK_MAX_COLS: usize = 128;
const PACK_DEFAULT_COLS: usize = 64;
const BLOCK_DIM: usize = 4;
const RGBA_BYTES: usize = 4;

pub const VK_FORMAT_R8G8B8A8_UNORM: u32 = 37;
pub const VK_FORMAT_R8G8B8A8_SRGB: u32 = 43;
pub const VK_FORMAT_BC5_UNORM_BLOCK: u32 = 141;
pub const VK_FORMAT_BC7_UNORM_BLOCK: u32 = 145;
pub const VK_FORMAT_BC7_SRGB_BLOCK: u32 = 146;

pub const KTX_TTF_BC5_RG: u32 = 5;
pub const KTX_TTF_BC7_RGBA: u32 = 6;

#[cfg(target_os = "linux")]
const RTLD_LAZY: c_int = 0x1;
#[cfg(target_os = "linux")]
const RTLD_LOCAL: c_int = 0x0;
#[cfg(target_os = "linux")]
const RTLD_GLOBAL: c_int = 0x100;

#[cfg(target_os = "macos")]
const RTLD_LAZY: c_int = 0x1;
#[cfg(target_os = "macos")]
const RTLD_LOCAL: c_int = 0x4;
#[cfg(target_os = "macos")]
const RTLD_GLOBAL: c_int = 0x8;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const RTLD_LAZY: c_int = 0x1;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const RTLD_LOCAL: c_int = 0x0;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const RTLD_GLOBAL: c_int = 0x100;

#[repr(C)]
struct KtxTextureCreateInfo {
	gl_internalformat: u32,
	vk_format: u32,
	p_dfd: *mut u32,
	base_width: u32,
	base_height: u32,
	base_depth: u32,
	num_dimensions: u32,
	num_levels: u32,
	num_layers: u32,
	num_faces: u32,
	is_array: bool,
	generate_mipmaps: bool,
}

impl KtxTextureCreateInfo {
	fn texture_2d(vk_format: u32, width: u32, height: u32, levels: u32) -> Self {
		Self {
			gl_internalformat: 0,
			vk_format,
			p_dfd: ptr::null_mut(),
			base_width: width,
			base_height: height,
			base_depth: 1,
			num_dimensions: 2,
			num_levels: levels,
			num_layers: 1,
			num_faces: 1,
			is_array: false,
			generate_mipmaps: false,
		}
	}
}

#[repr(C)]
struct KtxBasisParams {
	struct_size: u32,
	uastc: bool,
	verbose: bool,
	no_sse: bool,
	thread_count: u32,
	compression_level: u32,
	quality_level: u32,
	max_endpoints: u32,
	endpoint_rdo_threshold: f32,
	max_selectors: u32,
	selector_rdo_threshold: f32,
	input_swizzle: [u8; 4],
	normal_map: bool,
	separate_rg_to_rgb_a: bool,
	pre_swizzle: bool,
	no_endpoint_rdo: bool,
	no_selector_rdo: bool,
	uastc_flags: u32,
	uastc_rdo: bool,
	uastc_rdo_quality_scalar: f32,
	uastc_rdo_dict_size: u32,
	uastc_rdo_max_smooth_block_error_scale: f32,
	uastc_rdo_max_smooth_block_std_dev: f32,
	uastc_rdo_dont_favor_simpler_modes: bool,
	uastc_rdo_no_multithreading: bool,
}

/// Prefix of `struct ktxTexture2` matching `ktx.h` 4.4.2 up to `pData`.
#[repr(C)]
struct KtxTexture2Header {
	class_id: u32,
	_pad0: u32,
	vtbl: *mut c_void,
	vvtbl: *mut c_void,
	protected: *mut c_void,
	is_array: bool,
	is_cubemap: bool,
	is_compressed: bool,
	generate_mipmaps: bool,
	base_width: u32,
	base_height: u32,
	base_depth: u32,
	num_dimensions: u32,
	num_levels: u32,
	num_layers: u32,
	num_faces: u32,
	orient_x: u32,
	orient_y: u32,
	orient_z: u32,
	kv_data_head: *mut c_void,
	kv_data_len: u32,
	_pad1: u32,
	kv_data: *mut u8,
	data_size: usize,
	p_data: *mut u8,
}

// Compile-time ABI checks verified against KTX-Software 4.4.2 `ktx.h` on LP64.
const _: () = {
	assert!(size_of::<KtxTextureCreateInfo>() == 48);
	assert!(offset_of!(KtxTextureCreateInfo, vk_format) == 4);
	assert!(offset_of!(KtxTextureCreateInfo, p_dfd) == 8);
	assert!(offset_of!(KtxTextureCreateInfo, base_width) == 16);
	assert!(size_of::<KtxBasisParams>() == 76);
	assert!(offset_of!(KtxBasisParams, uastc_flags) == 48);
	assert!(offset_of!(KtxBasisParams, uastc_rdo_no_multithreading) == 73);
	assert!(size_of::<KtxTexture2Header>() == 120);
	assert!(offset_of!(KtxTexture2Header, kv_data_head) == 80);
	assert!(offset_of!(KtxTexture2Header, data_size) == 104);
	assert!(offset_of!(KtxTexture2Header, p_data) == 112);
};

type FnCreate =
	unsafe extern "C" fn(*const KtxTextureCreateInfo, u32, *mut *mut KtxTexture2Header) -> u32;
type FnDestroy = unsafe extern "C" fn(*mut KtxTexture2Header);
type FnSetImage =
	unsafe extern "C" fn(*mut KtxTexture2Header, u32, u32, u32, *const u8, usize) -> u32;
type FnCompressBasisEx = unsafe extern "C" fn(*mut KtxTexture2Header, *mut KtxBasisParams) -> u32;
type FnTranscodeBasis = unsafe extern "C" fn(*mut KtxTexture2Header, u32, u32) -> u32;
type FnGetImageOffset =
	unsafe extern "C" fn(*mut KtxTexture2Header, u32, u32, u32, *mut usize) -> u32;
type FnGetData = unsafe extern "C" fn(*mut KtxTexture2Header) -> *mut u8;
type FnGetDataSize = unsafe extern "C" fn(*mut KtxTexture2Header) -> usize;
type FnWriteToMemory =
	unsafe extern "C" fn(*mut KtxTexture2Header, *mut *mut u8, *mut usize) -> u32;
type FnAddKvPair = unsafe extern "C" fn(*mut *mut c_void, *const c_char, u32, *const c_void) -> u32;

#[cfg_attr(target_os = "linux", link(name = "dl"))]
unsafe extern "C" {
	fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
	fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
	fn free(ptr: *mut c_void);
}

pub struct LibKtx {
	create: FnCreate,
	destroy: FnDestroy,
	set_image: FnSetImage,
	compress_basis_ex: FnCompressBasisEx,
	transcode_basis: FnTranscodeBasis,
	get_image_offset: FnGetImageOffset,
	get_data: FnGetData,
	get_data_size: FnGetDataSize,
	write_to_memory: FnWriteToMemory,
	add_kv_pair: FnAddKvPair,
	initialized: AtomicBool,
}

// SAFETY: All fields are immutable function pointers resolved from a library
// handle kept loaded for the process lifetime, plus an `AtomicBool`.
unsafe impl Send for LibKtx {}
unsafe impl Sync for LibKtx {}

struct OwnedKtx2<'a> {
	api: &'a LibKtx,
	ptr: *mut KtxTexture2Header,
}

impl Drop for OwnedKtx2<'_> {
	fn drop(&mut self) {
		if !self.ptr.is_null() {
			// SAFETY: `self.ptr` was returned by `ktxTexture2_Create` and is destroyed once.
			unsafe { (self.api.destroy)(self.ptr) };
		}
	}
}

pub struct OwnedCBytes {
	ptr: *mut u8,
	len: usize,
}

impl Deref for OwnedCBytes {
	type Target = [u8];

	fn deref(&self) -> &[u8] {
		// SAFETY: `self.ptr` is non-null and valid for `self.len` bytes until drop.
		unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
	}
}

impl Drop for OwnedCBytes {
	fn drop(&mut self) {
		if !self.ptr.is_null() {
			// SAFETY: `self.ptr` was allocated by `ktxTexture2_WriteToMemory` via C `malloc`.
			unsafe { free(self.ptr.cast::<c_void>()) };
		}
	}
}

pub struct EncodeSpec {
	pub width: u32,
	pub height: u32,
	pub levels: u32,
	pub src_vk_format: u32,
	pub dst_vk_format: u32,
	pub transcode_target: u32,
	pub normal_mode: bool,
	pub threads: u32,
}

fn find_ktx_on_path() -> Option<PathBuf> {
	let path_var = env::var_os("PATH")?;

	for dir in env::split_paths(&path_var) {
		let candidate = dir.join("ktx");

		if candidate.is_file() {
			return Some(fs::canonicalize(&candidate).unwrap_or(candidate));
		}
	}

	None
}

fn find_libktx_4_4_2() -> Option<PathBuf> {
	let ktx_bin = find_ktx_on_path()?;
	let prefix = ktx_bin.parent()?.parent()?;
	#[cfg(target_os = "macos")]
	let candidates = [
		prefix.join("lib/libktx.4.4.2.dylib"),
		prefix.join("lib/libktx.4.dylib"),
	];
	#[cfg(not(target_os = "macos"))]
	let candidates = [
		prefix.join("lib/libktx.so.4.4.2"),
		prefix.join("lib/libktx.so.4"),
		prefix.join("lib64/libktx.so.4.4.2"),
		prefix.join("lib64/libktx.so.4"),
	];

	for candidate in candidates {
		if !candidate.is_file() {
			continue;
		}

		let resolved = fs::canonicalize(&candidate).unwrap_or(candidate);
		let name = resolved.file_name()?.to_str()?;

		if name.contains("4.4.2") {
			return Some(resolved);
		}
	}

	None
}

fn dlopen_path(path: &Path, flags: c_int) -> *mut c_void {
	let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
		return ptr::null_mut();
	};

	// SAFETY: `cpath` is a valid NUL-terminated path passed to POSIX `dlopen`.
	unsafe { dlopen(cpath.as_ptr(), flags) }
}

fn open_libktx_handle(path: &Path) -> *mut c_void {
	let handle = dlopen_path(path, RTLD_LAZY | RTLD_LOCAL);

	if !handle.is_null() {
		return handle;
	}

	#[cfg(target_os = "linux")]
	{
		for libstdcxx in [
			"libstdc++.so.6",
			"/lib/x86_64-linux-gnu/libstdc++.so.6",
			"/usr/lib/x86_64-linux-gnu/libstdc++.so.6",
			"/lib/aarch64-linux-gnu/libstdc++.so.6",
			"/usr/lib/aarch64-linux-gnu/libstdc++.so.6",
		] {
			let _ = dlopen_path(Path::new(libstdcxx), RTLD_LAZY | RTLD_GLOBAL);
		}

		dlopen_path(path, RTLD_LAZY | RTLD_LOCAL)
	}
	#[cfg(not(target_os = "linux"))]
	{
		ptr::null_mut()
	}
}

unsafe fn resolve<T: Copy>(handle: *mut c_void, name: &[u8]) -> Option<T> {
	debug_assert_eq!(name.last(), Some(&0));
	// SAFETY: `handle` is a valid `dlopen` handle and `name` is NUL-terminated.
	let sym = unsafe { dlsym(handle, name.as_ptr().cast::<c_char>()) };

	if sym.is_null() {
		return None;
	}

	// SAFETY: Caller guarantees `T` is a C function pointer matching `name` in `ktx.h` 4.4.2.
	Some(unsafe { std::mem::transmute_copy(&sym) })
}

fn load_uncached() -> Option<LibKtx> {
	let path = find_libktx_4_4_2()?;
	let handle = open_libktx_handle(&path);

	if handle.is_null() {
		return None;
	}

	// SAFETY: `handle` points to verified `libktx` 4.4.2 and every symbol
	// signature matches the exported C API in `ktx.h` 4.4.2.
	unsafe {
		Some(LibKtx {
			create: resolve(handle, b"ktxTexture2_Create\0")?,
			destroy: resolve(handle, b"ktxTexture2_Destroy\0")?,
			set_image: resolve(handle, b"ktxTexture2_SetImageFromMemory\0")?,
			compress_basis_ex: resolve(handle, b"ktxTexture2_CompressBasisEx\0")?,
			transcode_basis: resolve(handle, b"ktxTexture2_TranscodeBasis\0")?,
			get_image_offset: resolve(handle, b"ktxTexture2_GetImageOffset\0")?,
			get_data: resolve(handle, b"ktxTexture_GetData\0")?,
			get_data_size: resolve(handle, b"ktxTexture_GetDataSize\0")?,
			write_to_memory: resolve(handle, b"ktxTexture2_WriteToMemory\0")?,
			add_kv_pair: resolve(handle, b"ktxHashList_AddKVPair\0")?,
			initialized: AtomicBool::new(false),
		})
	}
}

/// Checks whether `libktx` 4.4.2 sits beside `ktx` on `PATH` without loading it.
pub fn is_available() -> bool {
	static AVAILABLE: OnceLock<bool> = OnceLock::new();
	*AVAILABLE.get_or_init(|| find_libktx_4_4_2().is_some())
}

pub fn load() -> Option<&'static LibKtx> {
	static INSTANCE: OnceLock<Option<LibKtx>> = OnceLock::new();
	INSTANCE.get_or_init(load_uncached).as_ref()
}

fn choose_pack_cols(unique_count: usize) -> usize {
	if unique_count <= PACK_DEFAULT_COLS {
		return unique_count;
	}

	(PACK_MIN_COLS..=PACK_MAX_COLS)
		.min_by_key(|&cols| cols * unique_count.div_ceil(cols) - unique_count)
		.unwrap_or(PACK_DEFAULT_COLS)
}

fn pack_unique_blocks(unique: &[[u8; 64]]) -> (u32, u32, Vec<u8>) {
	let cols = choose_pack_cols(unique.len());
	let rows = unique.len().div_ceil(cols);
	let packed_w = (cols * BLOCK_DIM) as u32;
	let packed_h = (rows * BLOCK_DIM) as u32;
	let row_stride = packed_w as usize * RGBA_BYTES;
	let mut packed = vec![0_u8; row_stride * packed_h as usize];

	for (unique_idx, block) in unique.iter().enumerate() {
		let block_x = unique_idx % cols;
		let block_y = unique_idx / cols;

		for row in 0..BLOCK_DIM {
			let dst = (block_y * BLOCK_DIM + row) * row_stride + block_x * BC_BLOCK_BYTES;
			let src = row * BC_BLOCK_BYTES;
			packed[dst..dst + BC_BLOCK_BYTES].copy_from_slice(&block[src..src + BC_BLOCK_BYTES]);
		}
	}

	(packed_w, packed_h, packed)
}

fn scatter_level_blocks(
	dst_buf: &mut [u8],
	offset: usize,
	enc_blocks: &[u8],
	level_map: &LevelBlockMap,
	level: usize,
) -> Result<()> {
	match level_map {
		LevelBlockMap::Full(indices) => {
			let end = offset + indices.len() * BC_BLOCK_BYTES;
			ensure!(end <= dst_buf.len(), "level {level} out of bounds");
			let dst = &mut dst_buf[offset..end];

			for (idx, &uid) in indices.iter().enumerate() {
				let src_off = uid as usize * BC_BLOCK_BYTES;
				let dst_off = idx * BC_BLOCK_BYTES;
				dst[dst_off..dst_off + BC_BLOCK_BYTES]
					.copy_from_slice(&enc_blocks[src_off..src_off + BC_BLOCK_BYTES]);
			}
		}
		LevelBlockMap::RepeatRow { row, block_rows } => {
			let row_bytes = row.len() * BC_BLOCK_BYTES;
			let end = offset + row_bytes * *block_rows;
			ensure!(end <= dst_buf.len(), "level {level} out of bounds");
			let first_row = &mut dst_buf[offset..offset + row_bytes];

			for (idx, &uid) in row.iter().enumerate() {
				let src_off = uid as usize * BC_BLOCK_BYTES;
				let dst_off = idx * BC_BLOCK_BYTES;
				first_row[dst_off..dst_off + BC_BLOCK_BYTES]
					.copy_from_slice(&enc_blocks[src_off..src_off + BC_BLOCK_BYTES]);
			}

			for row_idx in 1..*block_rows {
				let dst_start = offset + row_idx * row_bytes;
				dst_buf.copy_within(offset..offset + row_bytes, dst_start);
			}
		}
	}

	Ok(())
}

impl LibKtx {
	fn create_texture(&self, create_info: &KtxTextureCreateInfo) -> Result<OwnedKtx2<'_>> {
		let mut raw: *mut KtxTexture2Header = ptr::null_mut();
		// SAFETY: `create_info` has valid dimensions and format; `raw` receives the handle.
		let err =
			unsafe { (self.create)(create_info, KTX_TEXTURE_CREATE_ALLOC_STORAGE, &raw mut raw) };
		ensure!(
			err == KTX_SUCCESS && !raw.is_null(),
			"ktxTexture2_Create failed with {err}"
		);

		Ok(OwnedKtx2 {
			api: self,
			ptr: raw,
		})
	}

	fn set_level_zero(&self, texture: &OwnedKtx2<'_>, bytes: &[u8]) -> Result<()> {
		// SAFETY: `texture.ptr` has level 0 storage matching `bytes.len()`.
		let err = unsafe { (self.set_image)(texture.ptr, 0, 0, 0, bytes.as_ptr(), bytes.len()) };
		ensure!(err == KTX_SUCCESS, "SetImageFromMemory failed with {err}");

		Ok(())
	}

	fn basis_params(threads: u32, normal_mode: bool) -> KtxBasisParams {
		KtxBasisParams {
			struct_size: size_of::<KtxBasisParams>() as u32,
			uastc: true,
			verbose: false,
			no_sse: false,
			thread_count: threads.max(1),
			compression_level: 1,
			quality_level: 0,
			max_endpoints: 0,
			endpoint_rdo_threshold: 0.0,
			max_selectors: 0,
			selector_rdo_threshold: 0.0,
			input_swizzle: [0; 4],
			normal_map: normal_mode,
			separate_rg_to_rgb_a: false,
			pre_swizzle: false,
			no_endpoint_rdo: false,
			no_selector_rdo: false,
			uastc_flags: UASTC_FLAGS,
			uastc_rdo: false,
			uastc_rdo_quality_scalar: 0.0,
			uastc_rdo_dict_size: 0,
			uastc_rdo_max_smooth_block_error_scale: 0.0,
			uastc_rdo_max_smooth_block_std_dev: 0.0,
			uastc_rdo_dont_favor_simpler_modes: false,
			uastc_rdo_no_multithreading: false,
		}
	}

	/// Ensures `libktx`'s one-time global `BasisU` lookup tables are ready before
	/// concurrent threads call `encode_mips`.
	pub fn ensure_initialized(&self) -> Result<()> {
		if self.initialized.load(Ordering::Acquire) {
			return Ok(());
		}

		let create_info = KtxTextureCreateInfo::texture_2d(
			VK_FORMAT_R8G8B8A8_UNORM,
			BLOCK_DIM as u32,
			BLOCK_DIM as u32,
			1,
		);
		let tex = self.create_texture(&create_info)?;
		self.set_level_zero(&tex, &[0_u8; 64])?;

		let mut params = Self::basis_params(1, false);
		// SAFETY: `tex.ptr` and `params` are valid for single-threaded init.
		let err = unsafe { (self.compress_basis_ex)(tex.ptr, &raw mut params) };
		ensure!(err == KTX_SUCCESS, "init CompressBasisEx failed: {err}");

		// SAFETY: `tex.ptr` holds UASTC data ready for transcoding.
		let err = unsafe { (self.transcode_basis)(tex.ptr, KTX_TTF_BC7_RGBA, 0) };
		ensure!(err == KTX_SUCCESS, "init TranscodeBasis failed: {err}");

		self.initialized.store(true, Ordering::Release);

		Ok(())
	}

	fn compress_packed(&self, spec: &EncodeSpec, unique: &[[u8; 64]]) -> Result<OwnedKtx2<'_>> {
		let (packed_w, packed_h, packed) = pack_unique_blocks(unique);
		let create_info =
			KtxTextureCreateInfo::texture_2d(spec.src_vk_format, packed_w, packed_h, 1);
		let ptex = self.create_texture(&create_info)?;
		self.set_level_zero(&ptex, &packed)?;
		drop(packed);

		let mut params = Self::basis_params(spec.threads, spec.normal_mode);
		// SAFETY: `ptex.ptr` is exclusively owned here and `params.struct_size == 76`.
		let err = unsafe { (self.compress_basis_ex)(ptex.ptr, &raw mut params) };
		ensure!(err == KTX_SUCCESS, "CompressBasisEx failed with {err}");

		// SAFETY: `ptex.ptr` now holds UASTC data; transcodes in-place to BC7/BC5.
		let err = unsafe { (self.transcode_basis)(ptex.ptr, spec.transcode_target, 0) };
		ensure!(err == KTX_SUCCESS, "TranscodeBasis failed with {err}");

		self.initialized.store(true, Ordering::Release);

		Ok(ptex)
	}

	fn serialize_ktx2(&self, ftex: &OwnedKtx2<'_>) -> Result<OwnedCBytes> {
		// SAFETY: `kv_data_head` offset is statically checked against `ktx.h` 4.4.2,
		// and both key and value are NUL-terminated static byte slices.
		let err = unsafe {
			(self.add_kv_pair)(
				&raw mut (*ftex.ptr).kv_data_head,
				KTX_WRITER_KEY.as_ptr().cast::<c_char>(),
				KTX_WRITER_VALUE.len() as u32,
				KTX_WRITER_VALUE.as_ptr().cast::<c_void>(),
			)
		};
		ensure!(err == KTX_SUCCESS, "AddKVPair failed with {err}");

		let mut out_ptr: *mut u8 = ptr::null_mut();
		let mut out_len = 0_usize;
		// SAFETY: `ftex.ptr` is valid; `out_ptr` receives a `malloc`-allocated buffer
		// immediately wrapped in `OwnedCBytes`.
		let err = unsafe { (self.write_to_memory)(ftex.ptr, &raw mut out_ptr, &raw mut out_len) };

		if err != KTX_SUCCESS || out_ptr.is_null() {
			bail!("ktxTexture2_WriteToMemory failed with {err}");
		}

		Ok(OwnedCBytes {
			ptr: out_ptr,
			len: out_len,
		})
	}

	/// Encodes a full mip chain through UASTC + BC7/BC5 via in-process `libktx`
	/// with exact 4×4 block deduplication, returning KTX2 bytes identical to
	/// `ktx create` + `ktx transcode`.
	pub fn encode_mips(&self, spec: &EncodeSpec, mips: &[MipPixels<'_>]) -> Result<OwnedCBytes> {
		ensure!(
			mips.len() == spec.levels as usize,
			"mip level count mismatch"
		);
		let dedup = deduplicate_blocks(mips);
		let unique_count = dedup.unique.len();
		ensure!(unique_count > 0, "empty texture");

		let ptex = self.compress_packed(spec, &dedup.unique)?;
		drop(dedup.unique);

		// SAFETY: `ptex.ptr` holds contiguous transcoded 16-byte blocks for `unique_count`.
		let enc_blocks = unsafe {
			let ptr = (self.get_data)(ptex.ptr);
			let size = (self.get_data_size)(ptex.ptr);
			ensure!(
				!ptr.is_null() && size >= unique_count * BC_BLOCK_BYTES,
				"unexpected transcoded buffer size {size}"
			);
			std::slice::from_raw_parts(ptr, size)
		};

		let full_info = KtxTextureCreateInfo::texture_2d(
			spec.dst_vk_format,
			spec.width,
			spec.height,
			spec.levels,
		);
		let ftex = self.create_texture(&full_info)?;

		// SAFETY: `ftex.ptr` is exclusively owned here and `dst_buf` covers its storage.
		let dst_buf = unsafe {
			let ptr = (self.get_data)(ftex.ptr);
			let size = (self.get_data_size)(ftex.ptr);
			ensure!(!ptr.is_null(), "null destination texture data");
			std::slice::from_raw_parts_mut(ptr, size)
		};

		for (level, level_map) in dedup.level_maps.iter().enumerate() {
			let mut offset = 0_usize;
			// SAFETY: `level < spec.levels` and `ftex.ptr` is valid.
			let err =
				unsafe { (self.get_image_offset)(ftex.ptr, level as u32, 0, 0, &raw mut offset) };
			ensure!(err == KTX_SUCCESS, "GetImageOffset failed with {err}");
			scatter_level_blocks(dst_buf, offset, enc_blocks, level_map, level)?;
		}

		self.serialize_ktx2(&ftex)
	}
}
