//! <!-- {=p_filesystemSummary|trim|linePrefix:"//! ":true} -->
//!
//! Add `leptoskit_plugin_filesystem` as a direct dependency and select the
//! `filesystem` plugin in
//! `native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
//! Linux, Windows, and terminal hosts automatically register it where it has a Rust
//! implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
//! explicit registration in a custom host. Guests enable the `guest` feature and reuse
//! `guest::Filesystem` rather than resolving the plugin on every call. Every native path
//! stays inside the application-owned data directory; guests cannot select an arbitrary
//! filesystem root.
//!
//! <!-- {/p_filesystemSummary} -->
//!
//! Native hosts supply application-owned durable data and evictable cache
//! directories. Every native operation resolves relative to an open directory
//! capability; symlinks cannot escape it. The browser backend uses the
//! origin-private file system (OPFS).

use leptoskit_bridge::Bytes;
use leptoskit_bridge::Error;
use leptoskit_bridge::MethodId;
use leptoskit_bridge::codec::Decoder;
use leptoskit_bridge::codec::Encoder;

/// Stable plugin name.
pub const NAME: &str = "filesystem";
/// Read a file in [`StorageRoot::Data`]: length-prefixed path -> raw bytes.
pub const READ: MethodId = MethodId(0);
/// Atomically replace a file in [`StorageRoot::Data`]: length-prefixed path and bytes -> empty.
pub const WRITE: MethodId = MethodId(1);
/// List one directory in [`StorageRoot::Data`]: path -> count followed by length-prefixed UTF-8 names.
pub const LIST: MethodId = MethodId(2);
/// Create a directory in [`StorageRoot::Data`], including missing parents: path -> empty.
pub const MKDIR: MethodId = MethodId(3);
/// Remove a file or empty directory in [`StorageRoot::Data`]: path -> empty. Never recursive.
pub const REMOVE: MethodId = MethodId(4);
/// Query metadata in [`StorageRoot::Data`]: path -> kind u32 (1=file, 2=directory), byte size u64 LE.
pub const STAT: MethodId = MethodId(5);
/// Rename within [`StorageRoot::Data`]: source path, destination path -> empty.
pub const RENAME: MethodId = MethodId(6);
/// Read a file in a selected [`StorageRoot`]: root u32, path -> raw bytes.
pub const READ_IN: MethodId = MethodId(7);
/// Atomically replace a file in a selected [`StorageRoot`]: root u32, path, bytes -> empty.
pub const WRITE_IN: MethodId = MethodId(8);
/// List one directory in a selected [`StorageRoot`]: root u32, path -> count followed by names.
pub const LIST_IN: MethodId = MethodId(9);
/// Create a directory in a selected [`StorageRoot`], including missing parents: root u32, path -> empty.
pub const MKDIR_IN: MethodId = MethodId(10);
/// Remove a file or empty directory in a selected [`StorageRoot`]: root u32, path -> empty. Never recursive.
pub const REMOVE_IN: MethodId = MethodId(11);
/// Query metadata in a selected [`StorageRoot`]: root u32, path -> kind u32, byte size u64 LE.
pub const STAT_IN: MethodId = MethodId(12);
/// Rename within a selected [`StorageRoot`]: root u32, source path, destination path -> empty.
pub const RENAME_IN: MethodId = MethodId(13);
/// Supported methods.
pub const METHODS: &[MethodId] = &[
	READ, WRITE, LIST, MKDIR, REMOVE, STAT, RENAME, READ_IN, WRITE_IN, LIST_IN, MKDIR_IN,
	REMOVE_IN, STAT_IN, RENAME_IN,
];
/// Maximum single-file payload, deliberately below the default bridge limit.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
/// Maximum encoded path length in bytes.
pub const MAX_PATH_BYTES: usize = 4096;
/// Maximum entries returned by one list operation.
pub const MAX_ENTRIES: usize = 1024;
/// Maximum listing response, including names and framing.
pub const MAX_LIST_BYTES: usize = 64 * 1024;
const TEMP_PREFIX: &str = ".leptoskit-tmp-";

/// Which host-owned application storage directory a filesystem operation targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum StorageRoot {
	/// Durable application data directory (unsent outboxes, drafts, user files).
	#[default]
	Data = 0,
	/// Evictable OS cache directory (read caches, thumbnails).
	Cache = 1,
}

impl StorageRoot {
	/// Decodes a wire discriminant into a storage root.
	pub const fn from_code(code: u32) -> Option<Self> {
		match code {
			0 => Some(Self::Data),
			1 => Some(Self::Cache),
			_ => None,
		}
	}

	/// Encodes this storage root as its wire discriminant.
	pub const fn code(self) -> u32 {
		self as u32
	}
}

/// Only regular files and directories are exposed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
	/// A regular file.
	File,
	/// A directory.
	Directory,
}

/// File metadata. Directory sizes are always zero for portability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metadata {
	/// Node type.
	pub kind: Kind,
	/// File length in bytes.
	pub len: u64,
}

impl Metadata {
	/// Encodes the fixed-width metadata response.
	pub fn encode(self) -> Bytes {
		let mut bytes = Vec::with_capacity(12);

		bytes.extend_from_slice(&(if self.kind == Kind::File { 1_u32 } else { 2 }).to_le_bytes());
		bytes.extend_from_slice(&self.len.to_le_bytes());
		bytes.into()
	}

	/// Validates the fixed-width metadata response.
	pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
		let mut decoder = Decoder::new(bytes);

		let kind = match decoder.u32()? {
			1 => Kind::File,
			2 => Kind::Directory,
			_ => return Err(Error::InvalidArgument),
		};

		let len = u64::from(decoder.u32()?) | (u64::from(decoder.u32()?) << 32);
		decoder.finish()?;

		if kind == Kind::Directory && len != 0 {
			return Err(Error::InvalidArgument);
		}

		Ok(Self { kind, len })
	}
}

/// Validates portable relative paths. Empty paths denote the root only for
/// `list` and `stat`. Dot segments, alternate separators, drive prefixes and
/// Windows device names and reserved temporary names are rejected before
/// platform APIs see them.
pub fn validate_path(path: &str, allow_root: bool) -> Result<(), Error> {
	if path.len() > MAX_PATH_BYTES {
		return Err(Error::TooLarge);
	}

	if path.is_empty() {
		return if allow_root {
			Ok(())
		} else {
			Err(Error::InvalidArgument)
		};
	}

	if path
		.chars()
		.any(|ch| ch.is_control() || ['\\', ':', '<', '>', '"', '|', '?', '*'].contains(&ch))
		|| path.split('/').any(|part| {
			let basename = part
				.split('.')
				.next()
				.unwrap_or_default()
				.to_ascii_uppercase();
			let device = matches!(basename.as_str(), "CON" | "PRN" | "AUX" | "NUL")
				|| (basename.len() == 4
					&& (basename.starts_with("COM") || basename.starts_with("LPT"))
					&& matches!(basename.as_bytes()[3], b'1'..=b'9'));
			part.is_empty()
				|| part == "."
				|| part == ".."
				|| part.ends_with(['.', ' '])
				|| part.starts_with(TEMP_PREFIX)
				|| device
		}) {
		return Err(Error::InvalidArgument);
	}

	Ok(())
}

/// Encodes a root-prefixed path payload for [`READ_IN`], [`LIST_IN`],
/// [`MKDIR_IN`], [`REMOVE_IN`], or [`STAT_IN`].
pub fn encode_root_path(root: StorageRoot, path: &str, allow_root: bool) -> Result<Bytes, Error> {
	validate_path(path, allow_root)?;
	let mut encoder = Encoder::with_capacity(8 + path.len());
	encoder.u32(root.code());
	encoder.bytes(path.as_bytes())?;
	Ok(encoder.finish())
}

/// Decodes and validates a root-prefixed path payload.
pub fn decode_root_path(bytes: &[u8], allow_root: bool) -> Result<(StorageRoot, &str), Error> {
	if bytes.len() > MAX_PATH_BYTES + 8 {
		return Err(Error::TooLarge);
	}

	let mut decoder = Decoder::new(bytes);
	let root = StorageRoot::from_code(decoder.u32()?).ok_or(Error::InvalidArgument)?;
	let path = decoder.string()?;
	decoder.finish()?;
	validate_path(path, allow_root)?;
	Ok((root, path))
}

/// Encodes a root-prefixed write payload for [`WRITE_IN`].
pub fn encode_root_write(root: StorageRoot, path: &str, bytes: &[u8]) -> Result<Bytes, Error> {
	validate_path(path, false)?;

	if bytes.len() > MAX_FILE_BYTES {
		return Err(Error::TooLarge);
	}

	let mut encoder = Encoder::with_capacity(12 + path.len() + bytes.len());
	encoder.u32(root.code());
	encoder.bytes(path.as_bytes())?;
	encoder.bytes(bytes)?;
	Ok(encoder.finish())
}

/// Decodes and validates a root-prefixed write payload for [`WRITE_IN`].
pub fn decode_root_write(bytes: &[u8]) -> Result<(StorageRoot, &str, &[u8]), Error> {
	if bytes.len() > MAX_FILE_BYTES + MAX_PATH_BYTES + 12 {
		return Err(Error::TooLarge);
	}

	let mut decoder = Decoder::new(bytes);
	let root = StorageRoot::from_code(decoder.u32()?).ok_or(Error::InvalidArgument)?;
	let path = decoder.string()?;
	let contents = decoder.bytes()?;
	decoder.finish()?;
	validate_path(path, false)?;

	if contents.len() > MAX_FILE_BYTES {
		return Err(Error::TooLarge);
	}

	Ok((root, path, contents))
}

/// Encodes a root-prefixed rename payload for [`RENAME_IN`].
pub fn encode_root_rename(
	root: StorageRoot,
	source: &str,
	destination: &str,
) -> Result<Bytes, Error> {
	validate_path(source, false)?;
	validate_path(destination, false)?;
	let mut encoder = Encoder::with_capacity(12 + source.len() + destination.len());
	encoder.u32(root.code());
	encoder.bytes(source.as_bytes())?;
	encoder.bytes(destination.as_bytes())?;
	Ok(encoder.finish())
}

/// Decodes and validates a root-prefixed rename payload for [`RENAME_IN`].
pub fn decode_root_rename(bytes: &[u8]) -> Result<(StorageRoot, &str, &str), Error> {
	if bytes.len() > 2 * MAX_PATH_BYTES + 12 {
		return Err(Error::TooLarge);
	}

	let mut decoder = Decoder::new(bytes);
	let root = StorageRoot::from_code(decoder.u32()?).ok_or(Error::InvalidArgument)?;
	let source = decoder.string()?;
	let destination = decoder.string()?;
	decoder.finish()?;
	validate_path(source, false)?;
	validate_path(destination, false)?;
	Ok((root, source, destination))
}

#[cfg(any(
	all(test, not(target_arch = "wasm32")),
	all(target_arch = "wasm32", feature = "guest")
))]
fn request(path: &str, allow_root: bool) -> Result<Encoder, Error> {
	validate_path(path, allow_root)?;
	let mut encoder = Encoder::with_capacity(path.len() + 4);
	encoder.bytes(path.as_bytes())?;
	Ok(encoder)
}

#[cfg(any(
	all(test, not(target_arch = "wasm32")),
	all(target_arch = "wasm32", feature = "guest")
))]
fn encode_guest_path(
	root: StorageRoot,
	legacy_method: MethodId,
	root_method: MethodId,
	path: &str,
	allow_root: bool,
) -> Result<(MethodId, Bytes), Error> {
	match root {
		StorageRoot::Data => Ok((legacy_method, request(path, allow_root)?.finish())),
		StorageRoot::Cache => Ok((root_method, encode_root_path(root, path, allow_root)?)),
	}
}

#[cfg(any(
	all(test, not(target_arch = "wasm32")),
	all(target_arch = "wasm32", feature = "guest")
))]
fn encode_guest_write(
	root: StorageRoot,
	path: &str,
	bytes: &[u8],
) -> Result<(MethodId, Bytes), Error> {
	match root {
		StorageRoot::Data => {
			validate_path(path, false)?;

			if bytes.len() > MAX_FILE_BYTES {
				return Err(Error::TooLarge);
			}

			let mut input = Encoder::with_capacity(path.len() + bytes.len() + 16);
			input.bytes(path.as_bytes())?;
			input.bytes(bytes)?;
			Ok((WRITE, input.finish()))
		}
		StorageRoot::Cache => Ok((WRITE_IN, encode_root_write(root, path, bytes)?)),
	}
}

#[cfg(any(
	all(test, not(target_arch = "wasm32")),
	all(target_arch = "wasm32", feature = "guest")
))]
fn encode_guest_rename(
	root: StorageRoot,
	source: &str,
	destination: &str,
) -> Result<(MethodId, Bytes), Error> {
	match root {
		StorageRoot::Data => {
			validate_path(source, false)?;
			validate_path(destination, false)?;
			let mut input = Encoder::with_capacity(source.len() + destination.len() + 8);
			input.bytes(source.as_bytes())?;
			input.bytes(destination.as_bytes())?;
			Ok((RENAME, input.finish()))
		}
		StorageRoot::Cache => Ok((RENAME_IN, encode_root_rename(root, source, destination)?)),
	}
}

#[cfg(any(test, not(target_arch = "wasm32")))]
fn encode_names(names: &[String]) -> Result<Bytes, Error> {
	if names.len() > MAX_ENTRIES {
		return Err(Error::TooLarge);
	}

	let size = names.iter().try_fold(4_usize, |size, name| {
		size.checked_add(4 + name.len()).ok_or(Error::TooLarge)
	})?;

	if size > MAX_LIST_BYTES {
		return Err(Error::TooLarge);
	}

	let mut encoder = Encoder::with_capacity(size);
	encoder.u32(u32::try_from(names.len()).map_err(|_| Error::TooLarge)?);

	for name in names {
		encoder.bytes(name.as_bytes())?;
	}

	Ok(encoder.finish())
}

#[cfg(any(test, all(target_arch = "wasm32", feature = "guest")))]
fn decode_names(bytes: &[u8]) -> Result<Vec<String>, Error> {
	if bytes.len() > MAX_LIST_BYTES {
		return Err(Error::TooLarge);
	}

	let mut decoder = Decoder::new(bytes);
	let count = decoder.u32()? as usize;

	if count > MAX_ENTRIES {
		return Err(Error::TooLarge);
	}

	let mut names = Vec::with_capacity(count);

	for _ in 0..count {
		let name = decoder.string()?;
		validate_path(name, false)?;

		if name.contains('/') {
			return Err(Error::InvalidArgument);
		}

		names.push(name.to_owned());
	}

	decoder.finish()?;
	Ok(names)
}

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub use native::Filesystem;
#[cfg(not(target_arch = "wasm32"))]
pub use native::Quota;
#[cfg(not(target_arch = "wasm32"))]
pub use native::from_app_dirs;

/// Browser OPFS adapter, available only in secure contexts supporting OPFS.
#[cfg(all(target_arch = "wasm32", target_os = "unknown", not(feature = "guest")))]
pub mod web;

/// Cached numeric-ID client for native-hosted applications.
#[cfg(all(target_arch = "wasm32", feature = "guest"))]
pub mod guest;

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn storage_root_codes_round_trip_and_reject_unknown() {
		assert_eq!(StorageRoot::default(), StorageRoot::Data);
		assert_eq!(StorageRoot::Data.code(), 0);
		assert_eq!(StorageRoot::Cache.code(), 1);
		assert_eq!(StorageRoot::from_code(0), Some(StorageRoot::Data));
		assert_eq!(StorageRoot::from_code(1), Some(StorageRoot::Cache));
		assert_eq!(StorageRoot::from_code(2), None);
		assert_eq!(StorageRoot::from_code(u32::MAX), None);
	}

	#[test]
	fn rejects_ambiguous_paths_and_root_mutation() {
		for path in [
			"",
			"/etc/passwd",
			"a/../b",
			"a/./b",
			"a//b",
			"a/",
			"C:hello",
			"a\\b",
			"\0",
			"con",
			"NUL.txt",
			"a/LPT9",
			"name.",
			"name ",
			"a?",
		] {
			assert_eq!(
				validate_path(path, false),
				Err(Error::InvalidArgument),
				"{path:?}"
			);
		}
		assert!(validate_path("", true).is_ok());
		assert!(validate_path("notes/hello.txt", false).is_ok());
	}

	#[test]
	fn metadata_and_listing_reject_malformed_messages() {
		let meta = Metadata {
			kind: Kind::File,
			len: u64::MAX,
		};
		assert_eq!(Metadata::decode(&meta.encode()), Ok(meta));
		assert!(Metadata::decode(&[0; 12]).is_err());

		assert!(Metadata::decode(&meta.encode()[..11]).is_err());
		assert_eq!(
			decode_names(&encode_names(&["a".into(), "b".into()]).unwrap()).unwrap(),
			["a", "b"]
		);
		assert!(decode_names(&encode_names(&["../escape".into()]).unwrap()).is_err());
	}

	#[test]
	fn root_codecs_round_trip_and_validate() {
		for root in [StorageRoot::Data, StorageRoot::Cache] {
			let encoded = encode_root_path(root, "cache/item.bin", false).unwrap();
			assert_eq!(
				decode_root_path(&encoded, false),
				Ok((root, "cache/item.bin"))
			);

			let root_encoded = encode_root_path(root, "", true).unwrap();
			assert_eq!(decode_root_path(&root_encoded, true), Ok((root, "")));
			assert_eq!(
				decode_root_path(&root_encoded, false),
				Err(Error::InvalidArgument)
			);

			let write_encoded = encode_root_write(root, "a/b", b"hello\0world").unwrap();
			assert_eq!(
				decode_root_write(&write_encoded),
				Ok((root, "a/b", b"hello\0world".as_slice()))
			);

			let rename_encoded = encode_root_rename(root, "a/old", "a/new").unwrap();
			assert_eq!(
				decode_root_rename(&rename_encoded),
				Ok((root, "a/old", "a/new"))
			);
		}

		// Reject unknown root code.
		let mut bad_root = Encoder::with_capacity(16);
		bad_root.u32(2);
		bad_root.bytes(b"ok").unwrap();
		assert_eq!(
			decode_root_path(&bad_root.finish(), false),
			Err(Error::InvalidArgument)
		);

		// Reject trailing bytes.
		let mut trailing = Encoder::with_capacity(16);
		trailing.u32(StorageRoot::Cache.code());
		trailing.bytes(b"ok").unwrap();
		trailing.u32(99);
		assert_eq!(
			decode_root_path(&trailing.finish(), false),
			Err(Error::InvalidArgument)
		);

		// Enforce size limits.
		let max_path = "a".repeat(MAX_PATH_BYTES);
		let encoded_max = encode_root_path(StorageRoot::Cache, &max_path, false).unwrap();
		assert_eq!(
			decode_root_path(&encoded_max, false),
			Ok((StorageRoot::Cache, max_path.as_str()))
		);
		let oversized_path = "a".repeat(MAX_PATH_BYTES + 1);
		assert_eq!(
			encode_root_path(StorageRoot::Cache, &oversized_path, false),
			Err(Error::TooLarge)
		);
		assert_eq!(
			encode_root_write(StorageRoot::Cache, "a", &vec![0; MAX_FILE_BYTES + 1]),
			Err(Error::TooLarge)
		);
		assert_eq!(
			decode_root_write(&vec![0; MAX_FILE_BYTES + MAX_PATH_BYTES + 13]),
			Err(Error::TooLarge)
		);
		assert_eq!(
			decode_root_rename(&vec![0; 2 * MAX_PATH_BYTES + 13]),
			Err(Error::TooLarge)
		);

		// Reject invalid rename destination UTF-8.
		let mut bad_rename = Encoder::with_capacity(16);
		bad_rename.u32(StorageRoot::Cache.code());
		bad_rename.bytes(b"src").unwrap();
		bad_rename.bytes(&[0xff]).unwrap();
		assert_eq!(
			decode_root_rename(&bad_rename.finish()),
			Err(Error::InvalidArgument)
		);
	}

	#[test]
	fn guest_routing_uses_legacy_methods_for_data_and_root_methods_for_cache() {
		let (method, payload) =
			encode_guest_path(StorageRoot::Data, READ, READ_IN, "outbox/1", false).unwrap();
		assert_eq!(method, READ);
		let mut decoder = Decoder::new(&payload);
		assert_eq!(decoder.string(), Ok("outbox/1"));
		assert_eq!(decoder.finish(), Ok(()));

		let (method, payload) =
			encode_guest_path(StorageRoot::Cache, READ, READ_IN, "query/1", false).unwrap();
		assert_eq!(method, READ_IN);
		assert_eq!(
			decode_root_path(&payload, false),
			Ok((StorageRoot::Cache, "query/1"))
		);

		let (method, payload) = encode_guest_write(StorageRoot::Data, "a", b"123").unwrap();
		assert_eq!(method, WRITE);
		let mut decoder = Decoder::new(&payload);
		assert_eq!(decoder.string(), Ok("a"));
		assert_eq!(decoder.bytes(), Ok(b"123".as_slice()));
		assert_eq!(decoder.finish(), Ok(()));

		let (method, payload) = encode_guest_write(StorageRoot::Cache, "a", b"123").unwrap();
		assert_eq!(method, WRITE_IN);
		assert_eq!(
			decode_root_write(&payload),
			Ok((StorageRoot::Cache, "a", b"123".as_slice()))
		);

		let (method, payload) = encode_guest_rename(StorageRoot::Data, "a", "b").unwrap();
		assert_eq!(method, RENAME);
		let mut decoder = Decoder::new(&payload);
		assert_eq!(decoder.string(), Ok("a"));
		assert_eq!(decoder.string(), Ok("b"));
		assert_eq!(decoder.finish(), Ok(()));

		let (method, payload) = encode_guest_rename(StorageRoot::Cache, "a", "b").unwrap();
		assert_eq!(method, RENAME_IN);
		assert_eq!(
			decode_root_rename(&payload),
			Ok((StorageRoot::Cache, "a", "b"))
		);
	}
}
