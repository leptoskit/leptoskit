use std::io::Read as _;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::MutexGuard;

use cap_std::fs::Dir;
use leptoskit_bridge::Plugin;

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Usage {
	bytes: u64,
	entries: u64,
}

/// Directory capabilities retained for the lifetime of the plugin.
///
/// This is a synchronous native API. Schedule bulk filesystem work away from UI
/// event handling; each bridge operation is bounded but disk latency is not.
pub struct Filesystem {
	root: Dir,
	cache: Option<Dir>,
	quota: Quota,
	cache_quota: Quota,
	data_usage: Mutex<Option<Usage>>,
	cache_usage: Mutex<Option<Usage>>,
}

/// Persistent payload and entry budgets for one host-owned directory.
/// Files and directories both consume entries. Atomic replacement can briefly
/// use one extra entry and up to `MAX_FILE_BYTES` of temporary headroom.
#[derive(Debug, Clone, Copy)]
pub struct Quota {
	/// Maximum sum of regular-file lengths, including abandoned temporaries.
	pub max_bytes: u64,
	/// Maximum files and directories below the root (excluding the quota lock).
	pub max_entries: u64,
}

impl Default for Quota {
	fn default() -> Self {
		Self {
			max_bytes: 64 * 1024 * 1024,
			max_entries: 4096,
		}
	}
}

const QUOTA_LOCK: &str = ".leptoskit-tmp-quota-lock";

fn lock_usage(cache: &Mutex<Option<Usage>>) -> MutexGuard<'_, Option<Usage>> {
	match cache.lock() {
		Ok(guard) => guard,
		Err(poisoned) => {
			let mut guard = poisoned.into_inner();
			*guard = None;
			guard
		}
	}
}

/// Scans disk usage below `root`, stopping early once the budget is exceeded.
fn usage(root: &Dir, max_bytes: u64, max_entries: u64) -> Result<Usage, Error> {
	// Retain paths rather than handles: wide trees must not exhaust
	// descriptors.
	let mut directories = vec![PathBuf::new()];
	let mut bytes = 0_u64;
	let mut entries = 0_u64;

	while let Some(path) = directories.pop() {
		let directory = if path.as_os_str().is_empty() {
			root.try_clone()
		} else {
			root.open_dir(&path)
		}
		.map_err(failure)?;

		for entry in directory.entries().map_err(failure)? {
			let entry = entry.map_err(failure)?;

			if entry.file_name() == QUOTA_LOCK {
				continue;
			}

			let metadata = directory
				.symlink_metadata(entry.file_name())
				.map_err(failure)?;
			entries = entries.checked_add(1).ok_or(Error::TooLarge)?;
			bytes = bytes
				.checked_add(if metadata.is_file() {
					metadata.len()
				} else {
					0
				})
				.ok_or(Error::TooLarge)?;

			if bytes > max_bytes || entries > max_entries {
				return Err(Error::TooLarge);
			}

			if metadata.is_dir() && !metadata.file_type().is_symlink() {
				directories.push(path.join(entry.file_name()));
			}
		}
	}

	Ok(Usage { bytes, entries })
}

fn open_private_subdir(parent_dir: &Path, name: &str) -> Result<Dir, Error> {
	let parent =
		Dir::open_ambient_dir(parent_dir, cap_std::ambient_authority()).map_err(failure)?;
	let mut builder = cap_std::fs::DirBuilder::new();
	#[cfg(unix)]
	{
		use cap_std::fs::DirBuilderExt as _;
		builder.mode(0o700);
	}
	builder.recursive(true);
	parent.create_dir_with(name, &builder).map_err(failure)?;
	let root = parent.open_dir(name).map_err(failure)?;

	#[cfg(unix)]
	{
		use cap_std::fs::PermissionsExt as _;
		root.set_permissions(".", cap_std::fs::Permissions::from_mode(0o700))
			.map_err(failure)?;
	}
	Ok(root)
}

/// Opens the dedicated durable `files` subdirectory of `data_dir` and the
/// evictable `cache` subdirectory of `cache_dir`.
///
/// The two subdirectories use distinct names so durable application data and
/// evictable caches stay strictly isolated even if a caller passes the same
/// base path for both arguments.
pub fn from_app_dirs(data_dir: &Path, cache_dir: &Path) -> Result<Filesystem, Error> {
	let data = open_private_subdir(data_dir, "files")?;
	let cache = open_private_subdir(cache_dir, "cache")?;
	Ok(Filesystem::from_dirs(data, cache))
}

// Consumes the platform error at the intentionally small bridge error boundary.
#[allow(clippy::needless_pass_by_value)]
fn failure(error: std::io::Error) -> Error {
	match error.kind() {
		std::io::ErrorKind::PermissionDenied => Error::PermissionDenied,
		std::io::ErrorKind::InvalidInput | std::io::ErrorKind::InvalidData => {
			Error::InvalidArgument
		}
		_ => Error::Native,
	}
}

/// The OS lock serializes all plugin instances and processes using this
/// root. Guest paths cannot address, rename or remove its reserved name.
fn lock_dir(dir: &Dir) -> Result<std::fs::File, Error> {
	let mut options = cap_std::fs::OpenOptions::new();
	options.read(true).write(true).create_new(true);
	#[cfg(unix)]
	{
		use cap_std::fs::OpenOptionsExt as _;
		options
			.mode(0o600)
			.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
	}
	// Concurrent O_CREAT opens can fail with ENOENT on macOS. Create
	// atomically, then open the existing file when another writer won.
	let file = match dir.open_with(QUOTA_LOCK, &options) {
		Ok(file) => file,

		Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
			options.create_new(false);
			dir.open_with(QUOTA_LOCK, &options).map_err(failure)?
		}
		Err(error) => return Err(failure(error)),
	}
	.into_std();

	if !file.metadata().map_err(failure)?.is_file() {
		return Err(Error::PermissionDenied);
	}

	fs4::FileExt::lock(&file).map_err(failure)?;
	Ok(file)
}

fn project_usage(
	current: Usage,
	quota: Quota,
	added_bytes: u64,
	added_entries: u64,
	replaced_bytes: u64,
) -> Option<Usage> {
	let bytes = current
		.bytes
		.checked_sub(replaced_bytes)?
		.checked_add(added_bytes)?;
	let entries = current.entries.checked_add(added_entries)?;

	if bytes > quota.max_bytes || entries > quota.max_entries {
		return None;
	}

	Some(Usage { bytes, entries })
}

fn reserve_dir(
	dir: &Dir,
	quota: Quota,
	usage_cache: &mut Option<Usage>,
	added_bytes: u64,
	added_entries: u64,
	replaced_bytes: u64,
) -> Result<Usage, Error> {
	if let Some(cached) = *usage_cache
		&& let Some(projected) =
			project_usage(cached, quota, added_bytes, added_entries, replaced_bytes)
	{
		return Ok(projected);
	}

	let scanned = match usage(
		dir,
		quota.max_bytes.saturating_add(replaced_bytes),
		quota.max_entries,
	) {
		Ok(scanned) => {
			*usage_cache = Some(scanned);
			scanned
		}
		Err(error) => {
			*usage_cache = None;
			return Err(error);
		}
	};

	project_usage(scanned, quota, added_bytes, added_entries, replaced_bytes).ok_or(Error::TooLarge)
}

fn open_for_read(
	dir: &Dir,
	path: &str,
	options: &cap_std::fs::OpenOptions,
) -> Result<cap_std::fs::File, Error> {
	dir.open_with(path, options).map_err(|error| {
		if error.kind() == std::io::ErrorKind::IsADirectory
			|| (error.kind() == std::io::ErrorKind::PermissionDenied
				&& dir
					.symlink_metadata(path)
					.is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink()))
		{
			return Error::InvalidArgument;
		}

		#[cfg(unix)]
		if error.raw_os_error() == Some(libc::ELOOP) {
			return Error::PermissionDenied;
		}

		failure(error)
	})
}

fn write_atomic(parent: &Dir, name: &str, bytes: &[u8], sync: bool) -> Result<(), Error> {
	let mut nonce = [0_u8; 16];
	getrandom::fill(&mut nonce).map_err(|_| Error::Native)?;
	let temporary = format!("{TEMP_PREFIX}{:032x}", u128::from_le_bytes(nonce));
	let mut options = cap_std::fs::OpenOptions::new();
	options.write(true).create_new(true);
	#[cfg(unix)]
	{
		use cap_std::fs::OpenOptionsExt as _;

		options.mode(0o600);
	}
	let mut file = parent.open_with(&temporary, &options).map_err(failure)?;
	let result = if sync {
		file.write_all(bytes).and_then(|()| file.sync_all())
	} else {
		file.write_all(bytes)
	};
	drop(file);
	let result = result.and_then(|()| parent.rename(&temporary, parent, name));

	if let Err(error) = result {
		// Report the write failure itself. A temporary that cannot be
		// removed stays hidden from list() and is never
		// addressable by the guest.
		let _ = parent.remove_file(&temporary);

		return Err(failure(error));
	}

	Ok(())
}

fn metadata_in(dir: &Dir, path: &str) -> Result<Metadata, Error> {
	validate_path(path, true)?;
	let metadata = if path.is_empty() {
		dir.dir_metadata()
	} else {
		dir.symlink_metadata(path)
	}
	.map_err(failure)?;

	if metadata.is_file() {
		Ok(Metadata {
			kind: Kind::File,
			len: metadata.len(),
		})
	} else if metadata.is_dir() {
		Ok(Metadata {
			kind: Kind::Directory,
			len: 0,
		})
	} else {
		Err(Error::PermissionDenied)
	}
}

impl Filesystem {
	/// Consumes a single durable data directory capability selected by trusted
	/// host code. Operations targeting [`StorageRoot::Cache`] return
	/// [`Error::Unavailable`].
	pub fn from_dir(root: Dir) -> Self {
		Self {
			root,
			cache: None,
			quota: Quota::default(),
			cache_quota: Quota::default(),
			data_usage: Mutex::new(None),
			cache_usage: Mutex::new(None),
		}
	}

	/// Consumes separate durable data and evictable cache directory
	/// capabilities selected by trusted host code.
	pub fn from_dirs(data: Dir, cache: Dir) -> Self {
		Self {
			root: data,
			cache: Some(cache),
			quota: Quota::default(),
			cache_quota: Quota::default(),
			data_usage: Mutex::new(None),
			cache_usage: Mutex::new(None),
		}
	}

	/// Selects trusted host limits for [`StorageRoot::Data`]. Zero denies
	/// creation; read/delete remain usable.
	#[must_use]
	pub fn with_quota(mut self, quota: Quota) -> Self {
		self.quota = quota;
		self
	}

	/// Selects trusted host limits for [`StorageRoot::Cache`], independent of
	/// [`StorageRoot::Data`]. Zero denies creation; read/delete remain usable.
	#[must_use]
	pub fn with_cache_quota(mut self, quota: Quota) -> Self {
		self.cache_quota = quota;
		self
	}

	fn root_state(&self, root: StorageRoot) -> Result<(&Dir, Quota, &Mutex<Option<Usage>>), Error> {
		match root {
			StorageRoot::Data => Ok((&self.root, self.quota, &self.data_usage)),
			StorageRoot::Cache => self
				.cache
				.as_ref()
				.map(|dir| (dir, self.cache_quota, &self.cache_usage))
				.ok_or(Error::Unavailable),
		}
	}

	fn dir(&self, root: StorageRoot) -> Result<&Dir, Error> {
		self.root_state(root).map(|(dir, _, _)| dir)
	}

	/// Grants access to an existing directory selected by trusted host code.
	/// The guest can never replace or expand this root capability.
	pub fn open(root: &Path) -> Result<Self, Error> {
		Ok(Self::from_dir(
			Dir::open_ambient_dir(root, cap_std::ambient_authority()).map_err(failure)?,
		))
	}

	/// Reads a regular file from [`StorageRoot::Data`]. Reads are capped even
	/// if the file grows concurrently.
	pub fn read(&self, path: &str) -> Result<Bytes, Error> {
		self.read_in(StorageRoot::Data, path)
	}

	/// Reads a regular file from `root`. Reads are capped even if the file
	/// grows concurrently.
	pub fn read_in(&self, root: StorageRoot, path: &str) -> Result<Bytes, Error> {
		validate_path(path, false)?;
		let dir = self.dir(root)?;

		let mut options = cap_std::fs::OpenOptions::new();
		options.read(true);

		#[cfg(unix)]
		{
			use cap_std::fs::OpenOptionsExt as _;
			// Opening a concurrently substituted FIFO must not block the host,
			// and O_NOFOLLOW rejects final symlinks without a separate lstat.
			options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
		}
		let file = open_for_read(dir, path, &options)?;
		let metadata = file.metadata().map_err(failure)?;

		if metadata.is_dir() {
			return Err(Error::InvalidArgument);
		}

		if !metadata.is_file() {
			return Err(Error::PermissionDenied);
		}

		if metadata.len() > MAX_FILE_BYTES as u64 {
			return Err(Error::TooLarge);
		}

		let capacity = usize::try_from(metadata.len())
			.unwrap_or(MAX_FILE_BYTES)
			.min(MAX_FILE_BYTES);
		let mut bytes = Vec::with_capacity(capacity);
		file.take((MAX_FILE_BYTES + 1) as u64)
			.read_to_end(&mut bytes)
			.map_err(failure)?;

		if bytes.len() > MAX_FILE_BYTES {
			return Err(Error::TooLarge);
		}

		Ok(bytes.into())
	}

	/// Replaces contents in [`StorageRoot::Data`] by renaming a fully written
	/// temporary file in the same directory. Readers see old or new contents.
	/// Successful return means file data was synced; power-loss durability of
	/// the directory entry is not promised.
	pub fn write(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
		self.write_in(StorageRoot::Data, path, bytes)
	}

	/// Replaces contents in `root` by renaming a fully written temporary file
	/// in the same directory. [`StorageRoot::Data`] syncs file data before
	/// renaming; evictable [`StorageRoot::Cache`] skips `fsync` while keeping
	/// atomic replacement.
	pub fn write_in(&self, root: StorageRoot, path: &str, bytes: &[u8]) -> Result<(), Error> {
		validate_path(path, false)?;

		if bytes.len() > MAX_FILE_BYTES {
			return Err(Error::TooLarge);
		}

		let (dir, quota, usage_cache) = self.root_state(root)?;
		let _lock = lock_dir(dir)?;
		let mut cached_usage = lock_usage(usage_cache);
		let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
		let parent = if parent.is_empty() {
			dir.try_clone()
		} else {
			dir.open_dir(parent)
		}
		.map_err(failure)?;

		let (replaced_bytes, added_entries) = match parent.symlink_metadata(name) {
			Ok(meta) if !meta.is_file() => return Err(Error::PermissionDenied),
			Ok(meta) => (meta.len(), 0),

			Err(error) if error.kind() == std::io::ErrorKind::NotFound => (0, 1),
			Err(error) => return Err(failure(error)),
		};

		let projected = reserve_dir(
			dir,
			quota,
			&mut cached_usage,
			bytes.len() as u64,
			added_entries,
			replaced_bytes,
		)?;

		if let Err(error) = write_atomic(&parent, name, bytes, root == StorageRoot::Data) {
			*cached_usage = None;
			return Err(error);
		}

		*cached_usage = Some(projected);
		Ok(())
	}

	/// Returns sorted immediate names in [`StorageRoot::Data`]. Unsupported
	/// special files and symlinks are not listed; excessive results fail
	/// instead of truncating silently.
	pub fn list(&self, path: &str) -> Result<Vec<String>, Error> {
		self.list_in(StorageRoot::Data, path)
	}

	/// Returns sorted immediate names in `root`. Unsupported special files and
	/// symlinks are not listed; excessive results fail instead of truncating
	/// silently.
	pub fn list_in(&self, root: StorageRoot, path: &str) -> Result<Vec<String>, Error> {
		validate_path(path, true)?;
		let dir = self.dir(root)?;
		let directory = if path.is_empty() {
			dir.try_clone()
		} else {
			dir.open_dir(path)
		}
		.map_err(failure)?;
		let mut names = Vec::new();
		let mut size = 4;

		for entry in directory.entries().map_err(failure)? {
			let entry = entry.map_err(failure)?;
			let kind = entry.file_type().map_err(failure)?;

			if !kind.is_file() && !kind.is_dir() {
				continue;
			}

			// Names the guest could not address (non-UTF-8, reserved, or
			// in-flight temporaries) are skipped like special
			// files, not reported as errors.
			let Ok(name) = entry.file_name().into_string() else {
				continue;
			};

			if validate_path(&name, false).is_err() {
				continue;
			}

			size += 4 + name.len();

			if names.len() >= MAX_ENTRIES || size > MAX_LIST_BYTES {
				return Err(Error::TooLarge);
			}

			names.push(name);
		}

		names.sort_unstable();
		Ok(names)
	}

	/// Creates parent directories as needed in [`StorageRoot::Data`]; existing
	/// directories succeed.
	pub fn mkdir(&self, path: &str) -> Result<(), Error> {
		self.mkdir_in(StorageRoot::Data, path)
	}

	/// Creates parent directories as needed in `root`; existing directories
	/// succeed.
	pub fn mkdir_in(&self, root: StorageRoot, path: &str) -> Result<(), Error> {
		validate_path(path, false)?;
		let (dir, quota, usage_cache) = self.root_state(root)?;
		let _lock = lock_dir(dir)?;
		let mut cached_usage = lock_usage(usage_cache);
		let mut added = 0;
		let mut prefix = String::new();

		for part in path.split('/') {
			if !prefix.is_empty() {
				prefix.push('/');
			}

			prefix.push_str(part);

			match dir.symlink_metadata(&prefix) {
				Ok(metadata) if !metadata.is_dir() || metadata.file_type().is_symlink() => {
					return Err(Error::PermissionDenied);
				}

				Ok(_) => (),

				Err(error) if error.kind() == std::io::ErrorKind::NotFound => added += 1,
				Err(error) => return Err(failure(error)),
			}
		}

		let projected = reserve_dir(dir, quota, &mut cached_usage, 0, added, 0)?;

		if let Err(error) = dir.create_dir_all(path) {
			*cached_usage = None;
			return Err(failure(error));
		}

		*cached_usage = Some(projected);
		Ok(())
	}

	/// Removes one file or empty directory in [`StorageRoot::Data`], never a
	/// subtree or the root.
	pub fn remove(&self, path: &str) -> Result<(), Error> {
		self.remove_in(StorageRoot::Data, path)
	}

	/// Removes one file or empty directory in `root`, never a subtree or the
	/// root.
	pub fn remove_in(&self, root: StorageRoot, path: &str) -> Result<(), Error> {
		validate_path(path, false)?;
		let (dir, _, usage_cache) = self.root_state(root)?;
		let _lock = lock_dir(dir)?;
		let mut cached_usage = lock_usage(usage_cache);
		let meta = metadata_in(dir, path)?;

		let result = match meta.kind {
			Kind::File => dir.remove_file(path),
			Kind::Directory => dir.remove_dir(path),
		};

		if let Err(error) = result {
			*cached_usage = None;
			return Err(failure(error));
		}

		if let Some(current) = *cached_usage {
			*cached_usage = current
				.bytes
				.checked_sub(meta.len)
				.zip(current.entries.checked_sub(1))
				.map(|(bytes, entries)| Usage { bytes, entries });
		}

		Ok(())
	}

	/// Reads file type and byte length in [`StorageRoot::Data`].
	pub fn stat(&self, path: &str) -> Result<Metadata, Error> {
		self.stat_in(StorageRoot::Data, path)
	}

	/// Reads file type and byte length in `root`.
	pub fn stat_in(&self, root: StorageRoot, path: &str) -> Result<Metadata, Error> {
		validate_path(path, true)?;
		metadata_in(self.dir(root)?, path)
	}

	/// Renames within [`StorageRoot::Data`]. Existing destinations follow
	/// native rename semantics; use a fresh destination for portable behavior
	/// across platforms.
	pub fn rename(&self, source: &str, destination: &str) -> Result<(), Error> {
		self.rename_in(StorageRoot::Data, source, destination)
	}

	/// Renames within `root`. Existing destinations follow native rename
	/// semantics; use a fresh destination for portable behavior across
	/// platforms.
	pub fn rename_in(
		&self,
		root: StorageRoot,
		source: &str,
		destination: &str,
	) -> Result<(), Error> {
		validate_path(source, false)?;
		validate_path(destination, false)?;
		let (dir, _, usage_cache) = self.root_state(root)?;
		let _lock = lock_dir(dir)?;
		let mut cached_usage = lock_usage(usage_cache);
		metadata_in(dir, source)?;
		let destination_existed = cached_usage.is_some()
			&& source != destination
			&& !matches!(
				dir.symlink_metadata(destination),
				Err(error) if error.kind() == std::io::ErrorKind::NotFound
			);

		if let Err(error) = dir.rename(source, dir, destination) {
			*cached_usage = None;
			return Err(failure(error));
		}

		if destination_existed {
			// Overwriting an existing destination can reduce usage or be a
			// no-op (hardlinks, case-only renames on case-insensitive volumes).
			*cached_usage = None;
		}

		Ok(())
	}

	fn invoke_legacy(&self, method: MethodId, payload: &[u8]) -> Result<Bytes, Error> {
		if payload.len() > MAX_FILE_BYTES + MAX_PATH_BYTES + 8 {
			return Err(Error::TooLarge);
		}

		let mut input = Decoder::new(payload);
		let path = input.string()?;
		let second = if method == WRITE || method == RENAME {
			Some(input.bytes()?)
		} else {
			None
		};

		input.finish()?;

		match method {
			READ => self.read(path),
			WRITE => {
				self.write(path, second.ok_or(Error::InvalidArgument)?)?;
				Ok(Bytes::new())
			}
			LIST => encode_names(&self.list(path)?),
			MKDIR => {
				self.mkdir(path)?;
				Ok(Bytes::new())
			}
			REMOVE => {
				self.remove(path)?;
				Ok(Bytes::new())
			}
			STAT => Ok(self.stat(path)?.encode()),
			RENAME => {
				self.rename(
					path,
					std::str::from_utf8(second.ok_or(Error::InvalidArgument)?)
						.map_err(|_| Error::InvalidArgument)?,
				)?;
				Ok(Bytes::new())
			}
			_ => Err(Error::Unavailable),
		}
	}

	fn invoke_in(&self, method: MethodId, payload: &[u8]) -> Result<Bytes, Error> {
		if payload.len() > MAX_FILE_BYTES + MAX_PATH_BYTES + 12 {
			return Err(Error::TooLarge);
		}

		match method {
			READ_IN => {
				let (root, path) = decode_root_path(payload, false)?;
				self.read_in(root, path)
			}
			WRITE_IN => {
				let (root, path, bytes) = decode_root_write(payload)?;
				self.write_in(root, path, bytes)?;
				Ok(Bytes::new())
			}
			LIST_IN => {
				let (root, path) = decode_root_path(payload, true)?;
				encode_names(&self.list_in(root, path)?)
			}
			MKDIR_IN => {
				let (root, path) = decode_root_path(payload, false)?;
				self.mkdir_in(root, path)?;
				Ok(Bytes::new())
			}
			REMOVE_IN => {
				let (root, path) = decode_root_path(payload, false)?;
				self.remove_in(root, path)?;
				Ok(Bytes::new())
			}
			STAT_IN => {
				let (root, path) = decode_root_path(payload, true)?;
				Ok(self.stat_in(root, path)?.encode())
			}
			RENAME_IN => {
				let (root, source, destination) = decode_root_rename(payload)?;
				self.rename_in(root, source, destination)?;
				Ok(Bytes::new())
			}
			_ => Err(Error::Unavailable),
		}
	}
}

impl Plugin for Filesystem {
	fn name(&self) -> &'static str {
		NAME
	}

	fn methods(&self) -> &'static [MethodId] {
		METHODS
	}

	fn invoke(&mut self, method: MethodId, payload: Bytes) -> Result<Bytes, Error> {
		match method {
			READ | WRITE | LIST | MKDIR | REMOVE | STAT | RENAME => {
				self.invoke_legacy(method, &payload)
			}
			READ_IN | WRITE_IN | LIST_IN | MKDIR_IN | REMOVE_IN | STAT_IN | RENAME_IN => {
				self.invoke_in(method, &payload)
			}
			_ => Err(Error::Unavailable),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn quota_reconciles_overwrite_rename_delete_and_restart() {
		let root = tempfile::tempdir().unwrap();
		let quota = Quota {
			max_bytes: 8,
			max_entries: 3,
		};
		let fs = Filesystem::open(root.path()).unwrap().with_quota(quota);
		fs.mkdir("dir").unwrap();
		fs.write("a", b"1234").unwrap();
		fs.write("b", b"5678").unwrap();
		assert_eq!(fs.write("c", b""), Err(Error::TooLarge));
		assert_eq!(fs.write("a", b"12345"), Err(Error::TooLarge));

		assert_eq!(fs.read("a").unwrap().as_ref(), b"1234");
		fs.write("a", b"12").unwrap();
		fs.rename("a", "dir/a").unwrap();
		fs.write("b", b"123456").unwrap();
		drop(fs);
		let fs = Filesystem::open(root.path()).unwrap().with_quota(quota);
		assert_eq!(fs.mkdir("dir/new/deeper"), Err(Error::TooLarge));
		assert!(fs.stat("dir/new").is_err());

		fs.remove("dir/a").unwrap();
		fs.write("c", b"12").unwrap();
		fs.rename("c", "b").unwrap();
		fs.write("d", b"123456").unwrap();
		assert!(fs.write("missing/file", b"1").is_err());
		assert_eq!(fs.write("d", b"1234567"), Err(Error::TooLarge));
	}

	#[test]
	fn abandoned_temporaries_count_and_over_quota_stores_can_be_cleaned() {
		let root = tempfile::tempdir().unwrap();
		std::fs::write(root.path().join(format!("{TEMP_PREFIX}abandoned")), b"1234").unwrap();
		let fs = Filesystem::open(root.path()).unwrap().with_quota(Quota {
			max_bytes: 4,
			max_entries: 2,
		});
		assert_eq!(fs.write("a", b"1"), Err(Error::TooLarge));
		fs.write("a", b"").unwrap();
		assert_eq!(fs.mkdir("b"), Err(Error::TooLarge));
		let fs = fs.with_quota(Quota {
			max_bytes: 0,
			max_entries: 0,
		});
		fs.remove("a").unwrap();

		assert_eq!(fs.list("").unwrap(), [] as [String; 0]);
	}

	#[test]
	fn separate_instances_reserve_under_the_same_os_lock() {
		let root = tempfile::tempdir().unwrap();
		let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
		let workers: Vec<_> = (0..8)
			.map(|index| {
				let barrier = std::sync::Arc::clone(&barrier);
				let fs = Filesystem::open(root.path()).unwrap().with_quota(Quota {
					max_bytes: 4,
					max_entries: 4,
				});
				std::thread::spawn(move || {
					barrier.wait();
					fs.write(&index.to_string(), b"12")
				})
			})
			.collect();
		let successes = workers
			.into_iter()
			.map(|worker| worker.join().unwrap())
			.collect::<Vec<_>>()
			.into_iter()
			.inspect(|result| {
				assert!(
					matches!(result, Ok(()) | Err(Error::TooLarge)),
					"{result:?}"
				);
			})
			.flatten()
			.count();
		assert_eq!(successes, 2);
	}
	#[test]
	fn atomic_replacements_never_expose_partial_contents() {
		use std::sync::Arc;
		use std::sync::atomic::AtomicBool;
		use std::sync::atomic::Ordering;
		let root = tempfile::tempdir().unwrap();
		let fs = Arc::new(Filesystem::open(root.path()).unwrap());
		let stop = Arc::new(AtomicBool::new(false));

		let old = vec![1; 4096];
		let new = vec![2; 8192];
		fs.write("item", &old).unwrap();
		let reader = {
			let fs = Arc::clone(&fs);
			let stop = Arc::clone(&stop);
			let old = old.clone();
			let new = new.clone();
			std::thread::spawn(move || {
				while !stop.load(Ordering::Acquire) {
					let contents = fs.read("item").unwrap();
					assert!(contents.as_ref() == old || contents.as_ref() == new);
				}
			})
		};

		for _ in 0..20 {
			fs.write("item", &new).unwrap();
			fs.write("item", &old).unwrap();
		}

		stop.store(true, Ordering::Release);
		reader.join().unwrap();
		assert_eq!(fs.list("").unwrap(), ["item"]);
	}

	#[test]
	fn application_factory_uses_a_dedicated_private_subdirectory() {
		let root = tempfile::tempdir().unwrap();
		let cache = tempfile::tempdir().unwrap();
		let fs = from_app_dirs(root.path(), cache.path()).unwrap();
		fs.write("owned", b"private").unwrap();
		assert!(root.path().join("files/owned").is_file());
		assert!(!cache.path().join("owned").exists());
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt as _;

			assert_eq!(
				std::fs::metadata(root.path().join("files"))
					.unwrap()
					.permissions()
					.mode() & 0o777,
				0o700
			);
		}
	}
	#[test]
	fn lifecycle_and_failed_atomic_write_preserve_existing_contents() {
		let root = tempfile::tempdir().unwrap();
		let fs = Filesystem::open(root.path()).unwrap();
		fs.mkdir("notes/drafts").unwrap();
		fs.write("notes/item", b"old").unwrap();
		assert_eq!(
			fs.write("notes/item", &vec![1; MAX_FILE_BYTES + 1]),
			Err(Error::TooLarge)
		);
		assert_eq!(fs.read("notes/item").unwrap().as_ref(), b"old");
		fs.write("notes/item", b"new\0binary").unwrap();

		fs.rename("notes/item", "notes/drafts/item").unwrap();
		assert_eq!(
			fs.stat("notes/drafts/item").unwrap(),
			Metadata {
				kind: Kind::File,
				len: 10
			}
		);
		assert_eq!(fs.list("notes/drafts").unwrap(), ["item"]);
		assert!(fs.remove("notes").is_err());
		fs.remove("notes/drafts/item").unwrap();
		fs.remove("notes/drafts").unwrap();
		fs.remove("notes").unwrap();
		assert_eq!(fs.list("").unwrap(), [] as [String; 0]);

		assert!(fs.read("missing").is_err());
	}
	// Unix symlinks; the Windows equivalent is the junction test below.
	#[cfg(unix)]
	#[test]
	fn symlinks_cannot_read_write_or_rename_outside_root() {
		let root = tempfile::tempdir().unwrap();
		let outside = tempfile::tempdir().unwrap();
		std::fs::write(outside.path().join("secret"), b"private").unwrap();
		std::os::unix::fs::symlink(outside.path(), root.path().join("escape")).unwrap();
		std::os::unix::fs::symlink(outside.path().join("secret"), root.path().join("link"))
			.unwrap();
		let fs = Filesystem::open(root.path()).unwrap();
		assert!(fs.read("escape/secret").is_err());
		assert!(fs.read("link").is_err());
		assert!(fs.write("escape/secret", b"bad").is_err());
		assert!(fs.write("link", b"bad").is_err());
		fs.write("local", b"data").unwrap();
		assert!(fs.rename("local", "escape/new").is_err());
		assert_eq!(
			std::fs::read(outside.path().join("secret")).unwrap(),
			b"private"
		);
		assert_eq!(fs.list("").unwrap(), ["local"]);
	}
	// Windows creates directory junctions without the symlink privilege, so
	// they are the escape an unprivileged process can plant there.
	#[cfg(windows)]
	#[test]
	fn junctions_cannot_read_write_or_rename_outside_root() {
		let root = tempfile::tempdir().unwrap();
		let outside = tempfile::tempdir().unwrap();
		std::fs::write(outside.path().join("secret"), b"private").unwrap();
		let status = std::process::Command::new("cmd")
			.args(["/C", "mklink", "/J"])
			.arg(root.path().join("escape"))
			.arg(outside.path())
			.status()
			.unwrap();
		assert!(status.success(), "create a directory junction");
		let fs = Filesystem::open(root.path()).unwrap();
		assert!(fs.read("escape/secret").is_err());
		assert!(fs.write("escape/secret", b"bad").is_err());
		fs.write("local", b"data").unwrap();
		assert!(fs.rename("local", "escape/new").is_err());
		assert_eq!(
			std::fs::read(outside.path().join("secret")).unwrap(),
			b"private"
		);
		assert!(!outside.path().join("new").exists());
		assert_eq!(fs.list("").unwrap(), ["local"]);
	}
	#[test]
	fn list_skips_in_flight_temporaries_on_every_platform() {
		let root = tempfile::tempdir().unwrap();
		let fs = Filesystem::open(root.path()).unwrap();
		fs.write("kept", b"data").unwrap();
		std::fs::write(
			root.path().join(format!("{TEMP_PREFIX}pending")),
			b"partial",
		)
		.unwrap();
		assert_eq!(fs.list("").unwrap(), ["kept"]);
	}
	// These names exist only on Unix: Windows strips trailing spaces, treats
	// `:` as an alternate data stream and maps `CON` to a device, so it cannot
	// create them. The Windows equivalent is the test below.
	#[cfg(unix)]
	#[test]
	fn list_skips_names_the_guest_cannot_address() {
		let root = tempfile::tempdir().unwrap();
		let fs = Filesystem::open(root.path()).unwrap();
		fs.write("kept", b"data").unwrap();

		for name in ["trailing ", "CON.log", "report:1.txt"] {
			std::fs::write(root.path().join(name), b"host").unwrap();
		}

		// Linux filesystems accept arbitrary bytes; APFS rejects non-UTF-8.
		#[cfg(target_os = "linux")]
		{
			use std::os::unix::ffi::OsStringExt as _;
			let name = std::ffi::OsString::from_vec(vec![b'a', 0xff]);
			std::fs::write(root.path().join(name), b"host").unwrap();
		}
		assert_eq!(fs.list("").unwrap(), ["kept"]);
	}
	// NTFS stores UTF-16 code units without validating them, so a host can
	// create a name with an unpaired surrogate that no guest string can name.
	#[cfg(windows)]
	#[test]
	fn list_skips_names_that_are_not_unicode_on_windows() {
		use std::os::windows::ffi::OsStringExt as _;
		let root = tempfile::tempdir().unwrap();
		let fs = Filesystem::open(root.path()).unwrap();
		fs.write("kept", b"data").unwrap();

		let name = std::ffi::OsString::from_wide(&[u16::from(b'a'), 0xD800]);
		std::fs::write(root.path().join(name), b"host").unwrap();
		assert_eq!(fs.list("").unwrap(), ["kept"]);
	}

	#[test]
	fn dispatch_rejects_trailing_bytes_before_mutation() {
		let root = tempfile::tempdir().unwrap();
		let mut fs = Filesystem::open(root.path()).unwrap();
		let mut input = request("item", false).unwrap();
		input.bytes(b"contents").unwrap();
		input.u32(123);
		assert_eq!(
			fs.invoke(WRITE, input.finish()),
			Err(Error::InvalidArgument)
		);
		assert_eq!(fs.list("").unwrap(), [] as [String; 0]);
		std::fs::write(root.path().join("large"), vec![0; MAX_FILE_BYTES + 1]).unwrap();

		assert_eq!(fs.read("large"), Err(Error::TooLarge));
	}

	#[test]
	fn every_method_round_trips_through_the_bridge_adapter() {
		let root = tempfile::tempdir().unwrap();
		let mut fs = Filesystem::open(root.path()).unwrap();
		assert_eq!(fs.name(), NAME);
		assert_eq!(fs.methods(), METHODS);
		let path = |path: &str| request(path, true).unwrap().finish();
		let with_second = |path: &str, second: &[u8]| {
			let mut input = request(path, false).unwrap();
			input.bytes(second).unwrap();
			input.finish()
		};

		assert_eq!(fs.invoke(MKDIR, path("notes")), Ok(Bytes::new()));
		assert_eq!(
			fs.invoke(WRITE, with_second("notes/a", b"alpha")),
			Ok(Bytes::new())
		);
		assert_eq!(fs.invoke(READ, path("notes/a")).unwrap().as_ref(), b"alpha");
		assert_eq!(
			Metadata::decode(&fs.invoke(STAT, path("notes/a")).unwrap()),
			Ok(Metadata {
				kind: Kind::File,
				len: 5
			})
		);
		assert_eq!(
			fs.invoke(RENAME, with_second("notes/a", b"notes/b")),
			Ok(Bytes::new())
		);
		assert_eq!(
			decode_names(&fs.invoke(LIST, path("notes")).unwrap()),
			Ok(vec!["b".to_owned()])
		);
		assert_eq!(fs.invoke(REMOVE, path("notes/b")), Ok(Bytes::new()));

		assert_eq!(fs.invoke(MethodId(99), path("")), Err(Error::Unavailable));
		assert_eq!(
			fs.invoke(RENAME, with_second("notes", &[0xff])),
			Err(Error::InvalidArgument)
		);
		assert_eq!(
			fs.invoke(
				READ,
				Bytes::from(vec![0; MAX_FILE_BYTES + MAX_PATH_BYTES + 9])
			),
			Err(Error::TooLarge)
		);
		assert_eq!(fs.read("notes"), Err(Error::InvalidArgument));
	}

	#[test]
	fn platform_errors_map_to_bridge_errors() {
		use std::io::ErrorKind;
		for (kind, expected) in [
			(ErrorKind::PermissionDenied, Error::PermissionDenied),
			(ErrorKind::InvalidInput, Error::InvalidArgument),
			(ErrorKind::InvalidData, Error::InvalidArgument),
			(ErrorKind::NotFound, Error::Native),
		] {
			assert_eq!(failure(std::io::Error::from(kind)), expected);
		}
	}

	#[test]
	fn from_app_dirs_isolates_data_and_cache_in_separate_dirs() {
		let data = tempfile::tempdir().unwrap();
		let cache = tempfile::tempdir().unwrap();
		let fs = from_app_dirs(data.path(), cache.path()).unwrap();

		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt as _;
			for dir in [data.path().join("files"), cache.path().join("cache")] {
				assert_eq!(
					std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
					0o700
				);
			}
		}

		fs.mkdir_in(StorageRoot::Data, "outbox").unwrap();
		fs.mkdir_in(StorageRoot::Cache, "queries").unwrap();
		fs.write_in(StorageRoot::Data, "outbox/msg", b"durable")
			.unwrap();
		fs.write_in(StorageRoot::Cache, "queries/item", b"evictable")
			.unwrap();
		// Identical relative path in both roots stays isolated.
		fs.write_in(StorageRoot::Data, "shared", b"from-data")
			.unwrap();
		fs.write_in(StorageRoot::Cache, "shared", b"from-cache")
			.unwrap();

		assert!(data.path().join("files/outbox/msg").is_file());
		assert!(cache.path().join("cache/queries/item").is_file());
		assert!(!data.path().join("files/queries").exists());
		assert!(!cache.path().join("cache/outbox").exists());

		assert_eq!(
			fs.list_in(StorageRoot::Data, "").unwrap(),
			["outbox", "shared"]
		);
		assert_eq!(
			fs.list_in(StorageRoot::Cache, "").unwrap(),
			["queries", "shared"]
		);
		assert_eq!(
			fs.read_in(StorageRoot::Data, "shared").unwrap().as_ref(),
			b"from-data"
		);
		assert_eq!(
			fs.read_in(StorageRoot::Cache, "shared").unwrap().as_ref(),
			b"from-cache"
		);
		assert_eq!(
			fs.stat_in(StorageRoot::Cache, "queries/item").unwrap(),
			Metadata {
				kind: Kind::File,
				len: 9,
			}
		);
		assert_eq!(
			fs.stat_in(StorageRoot::Cache, "").unwrap(),
			Metadata {
				kind: Kind::Directory,
				len: 0,
			}
		);

		fs.rename_in(StorageRoot::Cache, "shared", "queries/moved")
			.unwrap();
		assert_eq!(
			fs.read_in(StorageRoot::Cache, "queries/moved")
				.unwrap()
				.as_ref(),
			b"from-cache"
		);
		assert_eq!(
			fs.read_in(StorageRoot::Data, "shared").unwrap().as_ref(),
			b"from-data"
		);

		fs.remove_in(StorageRoot::Cache, "queries/moved").unwrap();
		assert_eq!(fs.list_in(StorageRoot::Cache, "").unwrap(), ["queries"]);
		assert_eq!(
			fs.list_in(StorageRoot::Data, "").unwrap(),
			["outbox", "shared"]
		);

		// Reopening preserves both roots.
		drop(fs);
		let reopened = from_app_dirs(data.path(), cache.path()).unwrap();
		assert_eq!(
			reopened
				.read_in(StorageRoot::Data, "outbox/msg")
				.unwrap()
				.as_ref(),
			b"durable"
		);
		assert_eq!(
			reopened
				.read_in(StorageRoot::Cache, "queries/item")
				.unwrap()
				.as_ref(),
			b"evictable"
		);
	}

	#[test]
	fn from_app_dirs_with_same_base_dir_keeps_data_and_cache_isolated() {
		let base = tempfile::tempdir().unwrap();
		let fs = from_app_dirs(base.path(), base.path()).unwrap();

		fs.mkdir_in(StorageRoot::Data, "ns").unwrap();
		fs.mkdir_in(StorageRoot::Cache, "ns").unwrap();
		fs.write_in(StorageRoot::Data, "ns/doc", b"durable-payload")
			.unwrap();
		fs.write_in(StorageRoot::Cache, "ns/doc", b"cached-payload")
			.unwrap();
		fs.write_in(StorageRoot::Data, "only-data", b"d").unwrap();
		fs.write_in(StorageRoot::Cache, "only-cache", b"c").unwrap();

		assert!(base.path().join("files/ns/doc").is_file());
		assert!(base.path().join("cache/ns/doc").is_file());
		assert_eq!(
			fs.list_in(StorageRoot::Data, "").unwrap(),
			["ns", "only-data"]
		);
		assert_eq!(
			fs.list_in(StorageRoot::Cache, "").unwrap(),
			["ns", "only-cache"]
		);
		assert_eq!(
			fs.read_in(StorageRoot::Data, "ns/doc").unwrap().as_ref(),
			b"durable-payload"
		);
		assert_eq!(
			fs.read_in(StorageRoot::Cache, "ns/doc").unwrap().as_ref(),
			b"cached-payload"
		);

		fs.rename_in(StorageRoot::Cache, "only-cache", "renamed-cache")
			.unwrap();
		fs.remove_in(StorageRoot::Cache, "ns/doc").unwrap();
		assert_eq!(
			fs.read_in(StorageRoot::Data, "ns/doc").unwrap().as_ref(),
			b"durable-payload"
		);
		assert_eq!(
			fs.list_in(StorageRoot::Cache, "").unwrap(),
			["ns", "renamed-cache"]
		);
	}

	#[test]
	fn independent_quotas_isolate_cache_pressure_from_durable_data() {
		let data = tempfile::tempdir().unwrap();
		let cache = tempfile::tempdir().unwrap();
		let data_dir = Dir::open_ambient_dir(data.path(), cap_std::ambient_authority()).unwrap();
		let cache_dir = Dir::open_ambient_dir(cache.path(), cap_std::ambient_authority()).unwrap();

		let fs = Filesystem::from_dirs(data_dir, cache_dir)
			.with_quota(Quota {
				max_bytes: 16,
				max_entries: 4,
			})
			.with_cache_quota(Quota {
				max_bytes: 6,
				max_entries: 2,
			});

		// Fill cache bytes and entries to capacity.
		fs.write_in(StorageRoot::Cache, "c1", b"1234").unwrap();
		fs.write_in(StorageRoot::Cache, "c2", b"56").unwrap();
		assert_eq!(
			fs.write_in(StorageRoot::Cache, "c3", b""),
			Err(Error::TooLarge)
		);
		assert_eq!(
			fs.write_in(StorageRoot::Cache, "c1", b"12345"),
			Err(Error::TooLarge)
		);
		assert_eq!(fs.mkdir_in(StorageRoot::Cache, "dir"), Err(Error::TooLarge));

		// Durable data writes and directories remain completely unaffected.
		fs.mkdir_in(StorageRoot::Data, "outbox").unwrap();
		fs.write_in(StorageRoot::Data, "outbox/a", b"12345678")
			.unwrap();
		fs.write_in(StorageRoot::Data, "outbox/b", b"abcdefgh")
			.unwrap();
		assert_eq!(
			fs.write_in(StorageRoot::Data, "outbox/c", b"1"),
			Err(Error::TooLarge)
		);

		// Freeing cache space unlocks cache writes even while data is full.
		fs.remove_in(StorageRoot::Cache, "c2").unwrap();
		fs.write_in(StorageRoot::Cache, "c2", b"ok").unwrap();
		assert_eq!(
			fs.read_in(StorageRoot::Cache, "c2").unwrap().as_ref(),
			b"ok"
		);
		assert_eq!(
			fs.read_in(StorageRoot::Data, "outbox/a").unwrap().as_ref(),
			b"12345678"
		);
	}

	#[test]
	fn single_root_from_dir_returns_unavailable_for_cache_and_keeps_data_working() {
		let root = tempfile::tempdir().unwrap();
		let dir = Dir::open_ambient_dir(root.path(), cap_std::ambient_authority()).unwrap();
		let mut fs = Filesystem::from_dir(dir);

		// Direct Rust API rejects every Cache operation with Unavailable.
		assert_eq!(
			fs.mkdir_in(StorageRoot::Cache, "c"),
			Err(Error::Unavailable)
		);
		assert_eq!(
			fs.write_in(StorageRoot::Cache, "a", b"1"),
			Err(Error::Unavailable)
		);
		assert_eq!(fs.read_in(StorageRoot::Cache, "a"), Err(Error::Unavailable));
		assert_eq!(fs.list_in(StorageRoot::Cache, ""), Err(Error::Unavailable));
		assert_eq!(fs.stat_in(StorageRoot::Cache, ""), Err(Error::Unavailable));
		assert_eq!(
			fs.rename_in(StorageRoot::Cache, "a", "b"),
			Err(Error::Unavailable)
		);
		assert_eq!(
			fs.remove_in(StorageRoot::Cache, "a"),
			Err(Error::Unavailable)
		);

		// Bridge dispatch rejects every Cache MethodId(7..=13) with Unavailable.
		assert_eq!(
			fs.invoke(
				MKDIR_IN,
				encode_root_path(StorageRoot::Cache, "c", false).unwrap()
			),
			Err(Error::Unavailable)
		);
		assert_eq!(
			fs.invoke(
				WRITE_IN,
				encode_root_write(StorageRoot::Cache, "a", b"1").unwrap()
			),
			Err(Error::Unavailable)
		);
		assert_eq!(
			fs.invoke(
				READ_IN,
				encode_root_path(StorageRoot::Cache, "a", false).unwrap()
			),
			Err(Error::Unavailable)
		);
		assert_eq!(
			fs.invoke(
				LIST_IN,
				encode_root_path(StorageRoot::Cache, "", true).unwrap()
			),
			Err(Error::Unavailable)
		);
		assert_eq!(
			fs.invoke(
				STAT_IN,
				encode_root_path(StorageRoot::Cache, "", true).unwrap()
			),
			Err(Error::Unavailable)
		);
		assert_eq!(
			fs.invoke(
				RENAME_IN,
				encode_root_rename(StorageRoot::Cache, "a", "b").unwrap()
			),
			Err(Error::Unavailable)
		);
		assert_eq!(
			fs.invoke(
				REMOVE_IN,
				encode_root_path(StorageRoot::Cache, "a", false).unwrap()
			),
			Err(Error::Unavailable)
		);

		// StorageRoot::Data works seamlessly via both legacy 0..=6 and 7..=13.
		assert_eq!(
			fs.invoke(MKDIR, request("notes", false).unwrap().finish()),
			Ok(Bytes::new())
		);
		assert_eq!(
			fs.invoke(
				WRITE_IN,
				encode_root_write(StorageRoot::Data, "notes/one", b"via-in").unwrap()
			),
			Ok(Bytes::new())
		);
		assert_eq!(
			fs.invoke(READ, request("notes/one", false).unwrap().finish())
				.unwrap()
				.as_ref(),
			b"via-in"
		);
		let mut legacy_write = request("notes/two", false).unwrap();
		legacy_write.bytes(b"via-legacy").unwrap();
		assert_eq!(fs.invoke(WRITE, legacy_write.finish()), Ok(Bytes::new()));
		assert_eq!(
			fs.invoke(
				READ_IN,
				encode_root_path(StorageRoot::Data, "notes/two", false).unwrap()
			)
			.unwrap()
			.as_ref(),
			b"via-legacy"
		);
		assert_eq!(
			decode_names(
				&fs.invoke(
					LIST_IN,
					encode_root_path(StorageRoot::Data, "notes", true).unwrap()
				)
				.unwrap()
			),
			Ok(vec!["one".to_owned(), "two".to_owned()])
		);
		assert_eq!(
			fs.invoke(
				RENAME_IN,
				encode_root_rename(StorageRoot::Data, "notes/two", "notes/three").unwrap()
			),
			Ok(Bytes::new())
		);
		assert_eq!(
			Metadata::decode(
				&fs.invoke(
					STAT_IN,
					encode_root_path(StorageRoot::Data, "notes/three", true).unwrap()
				)
				.unwrap()
			),
			Ok(Metadata {
				kind: Kind::File,
				len: 10,
			})
		);
		assert_eq!(
			fs.invoke(
				REMOVE_IN,
				encode_root_path(StorageRoot::Data, "notes/three", false).unwrap()
			),
			Ok(Bytes::new())
		);
	}

	#[test]
	fn root_aware_bridge_methods_round_trip_and_reject_invalid_frames() {
		let data = tempfile::tempdir().unwrap();
		let cache = tempfile::tempdir().unwrap();
		let mut fs = from_app_dirs(data.path(), cache.path()).unwrap();

		// Exercise guest routing helper for both roots end-to-end against Plugin::invoke.
		for (root, content) in [
			(StorageRoot::Data, b"outbox".as_slice()),
			(StorageRoot::Cache, b"cached".as_slice()),
		] {
			let (m, p) = encode_guest_path(root, MKDIR, MKDIR_IN, "bucket", false).unwrap();
			assert_eq!(fs.invoke(m, p), Ok(Bytes::new()));

			let (m, p) = encode_guest_write(root, "bucket/a", content).unwrap();
			assert_eq!(fs.invoke(m, p), Ok(Bytes::new()));

			let (m, p) = encode_guest_path(root, READ, READ_IN, "bucket/a", false).unwrap();
			assert_eq!(fs.invoke(m, p).unwrap().as_ref(), content);

			let (m, p) = encode_guest_path(root, STAT, STAT_IN, "bucket/a", true).unwrap();
			assert_eq!(
				Metadata::decode(&fs.invoke(m, p).unwrap()),
				Ok(Metadata {
					kind: Kind::File,
					len: content.len() as u64,
				})
			);

			let (m, p) = encode_guest_rename(root, "bucket/a", "bucket/b").unwrap();
			assert_eq!(fs.invoke(m, p), Ok(Bytes::new()));

			let (m, p) = encode_guest_path(root, LIST, LIST_IN, "bucket", true).unwrap();
			assert_eq!(
				decode_names(&fs.invoke(m, p).unwrap()),
				Ok(vec!["b".to_owned()])
			);
		}

		// Legacy READ sees Data, never Cache.
		assert_eq!(
			fs.invoke(READ, request("bucket/b", false).unwrap().finish())
				.unwrap()
				.as_ref(),
			b"outbox"
		);

		let (m, p) =
			encode_guest_path(StorageRoot::Cache, REMOVE, REMOVE_IN, "bucket/b", false).unwrap();
		assert_eq!(fs.invoke(m, p), Ok(Bytes::new()));
		assert_eq!(
			fs.read_in(StorageRoot::Data, "bucket/b").unwrap().as_ref(),
			b"outbox"
		);

		// Reject unknown StorageRoot code.
		let mut unknown_root = Encoder::with_capacity(16);
		unknown_root.u32(7);
		unknown_root.bytes(b"bucket/b").unwrap();
		assert_eq!(
			fs.invoke(READ_IN, unknown_root.finish()),
			Err(Error::InvalidArgument)
		);

		// Reject trailing bytes on WRITE_IN before mutation.
		let mut trailing_write = Encoder::with_capacity(32);
		trailing_write.u32(StorageRoot::Cache.code());
		trailing_write.bytes(b"trailing").unwrap();
		trailing_write.bytes(b"data").unwrap();
		trailing_write.u32(42);
		assert_eq!(
			fs.invoke(WRITE_IN, trailing_write.finish()),
			Err(Error::InvalidArgument)
		);
		assert!(fs.read_in(StorageRoot::Cache, "trailing").is_err());

		// Reject oversized root-aware frame.
		assert_eq!(
			fs.invoke(
				WRITE_IN,
				Bytes::from(vec![0; MAX_FILE_BYTES + MAX_PATH_BYTES + 13])
			),
			Err(Error::TooLarge)
		);
	}

	#[cfg(unix)]
	#[test]
	fn cache_symlinks_cannot_escape_into_data_root() {
		let data = tempfile::tempdir().unwrap();
		let cache = tempfile::tempdir().unwrap();
		let fs = from_app_dirs(data.path(), cache.path()).unwrap();
		fs.write_in(StorageRoot::Data, "secret", b"durable-secret")
			.unwrap();

		std::os::unix::fs::symlink(
			data.path().join("files/secret"),
			cache.path().join("cache/link"),
		)
		.unwrap();
		std::os::unix::fs::symlink(data.path().join("files"), cache.path().join("cache/escape"))
			.unwrap();

		assert!(fs.read_in(StorageRoot::Cache, "link").is_err());
		assert!(fs.read_in(StorageRoot::Cache, "escape/secret").is_err());
		assert!(fs.write_in(StorageRoot::Cache, "link", b"pwn").is_err());
		assert!(
			fs.write_in(StorageRoot::Cache, "escape/secret", b"pwn")
				.is_err()
		);
		assert_eq!(
			fs.read_in(StorageRoot::Data, "secret").unwrap().as_ref(),
			b"durable-secret"
		);
		assert_eq!(
			fs.list_in(StorageRoot::Cache, "").unwrap(),
			[] as [String; 0]
		);
	}

	#[test]
	fn cached_usage_detects_external_deletions_and_enforces_tight_quotas() {
		let root = tempfile::tempdir().unwrap();
		let fs = Filesystem::open(root.path()).unwrap().with_quota(Quota {
			max_bytes: 10,
			max_entries: 3,
		});

		assert_eq!(*fs.data_usage.lock().unwrap(), None);
		fs.write("a", b"1234").unwrap();
		assert_eq!(
			*fs.data_usage.lock().unwrap(),
			Some(Usage {
				bytes: 4,
				entries: 1,
			})
		);
		fs.write("b", b"567890").unwrap();
		assert_eq!(
			*fs.data_usage.lock().unwrap(),
			Some(Usage {
				bytes: 10,
				entries: 2,
			})
		);

		assert_eq!(fs.write("c", b"1"), Err(Error::TooLarge));
		fs.write("a", b"wxyz").unwrap();
		assert_eq!(fs.write("a", b"12345"), Err(Error::TooLarge));
		assert_eq!(fs.read("a").unwrap().as_ref(), b"wxyz");

		// External deletion frees bytes; projected overflow triggers a re-scan.
		std::fs::remove_file(root.path().join("b")).unwrap();
		fs.write("c", b"abcdef").unwrap();
		assert_eq!(fs.read("c").unwrap().as_ref(), b"abcdef");
		assert_eq!(
			*fs.data_usage.lock().unwrap(),
			Some(Usage {
				bytes: 10,
				entries: 2,
			})
		);
		assert_eq!(fs.write("d", b"1"), Err(Error::TooLarge));

		// External deletion frees an entry slot for mkdir after hitting max_entries.
		fs.write("d", b"").unwrap();
		assert_eq!(fs.write("e", b""), Err(Error::TooLarge));
		assert_eq!(fs.mkdir("sub"), Err(Error::TooLarge));
		std::fs::remove_file(root.path().join("d")).unwrap();
		fs.mkdir("sub").unwrap();
		assert_eq!(
			*fs.data_usage.lock().unwrap(),
			Some(Usage {
				bytes: 10,
				entries: 3,
			})
		);

		// Fresh rename keeps cache warm; remove updates it; overwrite rename invalidates it.
		fs.rename("c", "sub/c").unwrap();
		assert_eq!(
			*fs.data_usage.lock().unwrap(),
			Some(Usage {
				bytes: 10,
				entries: 3,
			})
		);
		fs.remove("sub/c").unwrap();
		assert_eq!(
			*fs.data_usage.lock().unwrap(),
			Some(Usage {
				bytes: 4,
				entries: 2,
			})
		);
		fs.write("e", b"123456").unwrap();
		fs.rename("a", "e").unwrap();
		assert_eq!(*fs.data_usage.lock().unwrap(), None);
		fs.write("f", b"123456").unwrap();
		assert_eq!(
			*fs.data_usage.lock().unwrap(),
			Some(Usage {
				bytes: 10,
				entries: 3,
			})
		);
		assert_eq!(fs.write("g", b""), Err(Error::TooLarge));

		// External file growth past cached bytes rescans instead of underflowing on overwrite.
		fs.remove("f").unwrap();
		std::fs::write(root.path().join("e"), b"0123456789ab").unwrap();
		fs.write("e", b"1234567890").unwrap();
		assert_eq!(fs.read("e").unwrap().as_ref(), b"1234567890");
		assert_eq!(
			*fs.data_usage.lock().unwrap(),
			Some(Usage {
				bytes: 10,
				entries: 2,
			})
		);
	}

	#[test]
	fn cache_root_atomic_replacement_reads_and_quotas() {
		use std::sync::Arc;
		use std::sync::atomic::AtomicBool;
		use std::sync::atomic::Ordering;

		let data = tempfile::tempdir().unwrap();
		let cache = tempfile::tempdir().unwrap();
		let fs = from_app_dirs(data.path(), cache.path())
			.unwrap()
			.with_quota(Quota {
				max_bytes: 32,
				max_entries: 4,
			})
			.with_cache_quota(Quota {
				max_bytes: 16,
				max_entries: 3,
			});

		fs.write_in(StorageRoot::Cache, "empty", b"").unwrap();
		assert_eq!(
			fs.read_in(StorageRoot::Cache, "empty").unwrap().as_ref(),
			b""
		);
		fs.write_in(StorageRoot::Cache, "a", b"12345678").unwrap();
		fs.write_in(StorageRoot::Cache, "b", b"abcdefgh").unwrap();
		assert_eq!(
			fs.write_in(StorageRoot::Cache, "c", b"1"),
			Err(Error::TooLarge)
		);
		assert_eq!(*fs.data_usage.lock().unwrap(), None);

		// Simulate OS eviction of a cache entry and verify quota re-scans cleanly.
		std::fs::remove_file(cache.path().join("cache/b")).unwrap();
		fs.write_in(StorageRoot::Cache, "c", b"ABCDEFGH").unwrap();
		assert_eq!(
			fs.read_in(StorageRoot::Cache, "c").unwrap().as_ref(),
			b"ABCDEFGH"
		);
		assert_eq!(
			fs.write_in(StorageRoot::Cache, "d", b""),
			Err(Error::TooLarge)
		);

		// Concurrent readers on StorageRoot::Cache never observe partial writes.
		let data_atomic = tempfile::tempdir().unwrap();
		let cache_atomic = tempfile::tempdir().unwrap();
		let fs = Arc::new(from_app_dirs(data_atomic.path(), cache_atomic.path()).unwrap());
		let stop = Arc::new(AtomicBool::new(false));
		let old = vec![3_u8; 4096];
		let new = vec![7_u8; 16384];
		fs.write_in(StorageRoot::Cache, "blob", &old).unwrap();

		let reader = {
			let fs = Arc::clone(&fs);
			let stop = Arc::clone(&stop);
			let old = old.clone();
			let new = new.clone();
			std::thread::spawn(move || {
				while !stop.load(Ordering::Acquire) {
					let contents = fs.read_in(StorageRoot::Cache, "blob").unwrap();
					assert!(contents.as_ref() == old || contents.as_ref() == new);
				}
			})
		};

		for _ in 0..20 {
			fs.write_in(StorageRoot::Cache, "blob", &new).unwrap();
			fs.write_in(StorageRoot::Cache, "blob", &old).unwrap();
		}

		stop.store(true, Ordering::Release);
		reader.join().unwrap();
		assert_eq!(fs.list_in(StorageRoot::Cache, "").unwrap(), ["blob"]);
	}
}
