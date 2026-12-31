use leptoskit_bridge::guest::Client;

use super::*;

/// Resolves the filesystem plugin once.
#[derive(Debug, Clone, Copy)]
pub struct Filesystem(Client);

impl Filesystem {
	/// Connects to the host's application-private filesystem.
	pub fn new() -> Result<Self, Error> {
		Client::new(NAME).map(Self)
	}

	/// Reads a regular file of at most [`MAX_FILE_BYTES`] from
	/// [`StorageRoot::Data`].
	pub async fn read(self, path: &str) -> Result<Bytes, Error> {
		self.read_in(StorageRoot::Data, path).await
	}

	/// Reads a regular file of at most [`MAX_FILE_BYTES`] from `root`.
	pub async fn read_in(self, root: StorageRoot, path: &str) -> Result<Bytes, Error> {
		let (method, payload) = encode_guest_path(root, READ, READ_IN, path, false)?;
		let response = self.0.call(method, &payload)?.await?;

		if response.len() > MAX_FILE_BYTES {
			return Err(Error::TooLarge);
		}

		Ok(response)
	}

	/// Atomically replaces file contents in [`StorageRoot::Data`]. Parent
	/// directories must exist.
	pub async fn write(self, path: &str, bytes: &[u8]) -> Result<(), Error> {
		self.write_in(StorageRoot::Data, path, bytes).await
	}

	/// Atomically replaces file contents in `root`. Parent directories must
	/// exist.
	pub async fn write_in(self, root: StorageRoot, path: &str, bytes: &[u8]) -> Result<(), Error> {
		let (method, payload) = encode_guest_write(root, path, bytes)?;
		Decoder::new(&self.0.call(method, &payload)?.await?).finish()
	}

	/// Returns sorted immediate names in [`StorageRoot::Data`]. Empty path
	/// lists the root.
	pub async fn list(self, path: &str) -> Result<Vec<String>, Error> {
		self.list_in(StorageRoot::Data, path).await
	}

	/// Returns sorted immediate names in `root`. Empty path lists that root.
	pub async fn list_in(self, root: StorageRoot, path: &str) -> Result<Vec<String>, Error> {
		let (method, payload) = encode_guest_path(root, LIST, LIST_IN, path, true)?;
		decode_names(&self.0.call(method, &payload)?.await?)
	}

	/// Creates directories recursively in [`StorageRoot::Data`], succeeding if
	/// already present.
	pub async fn mkdir(self, path: &str) -> Result<(), Error> {
		self.mkdir_in(StorageRoot::Data, path).await
	}

	/// Creates directories recursively in `root`, succeeding if already
	/// present.
	pub async fn mkdir_in(self, root: StorageRoot, path: &str) -> Result<(), Error> {
		let (method, payload) = encode_guest_path(root, MKDIR, MKDIR_IN, path, false)?;
		Decoder::new(&self.0.call(method, &payload)?.await?).finish()
	}

	/// Removes a file or empty directory in [`StorageRoot::Data`]. Missing
	/// paths fail.
	pub async fn remove(self, path: &str) -> Result<(), Error> {
		self.remove_in(StorageRoot::Data, path).await
	}

	/// Removes a file or empty directory in `root`. Missing paths fail.
	pub async fn remove_in(self, root: StorageRoot, path: &str) -> Result<(), Error> {
		let (method, payload) = encode_guest_path(root, REMOVE, REMOVE_IN, path, false)?;
		Decoder::new(&self.0.call(method, &payload)?.await?).finish()
	}

	/// Reads file type and length in [`StorageRoot::Data`]. Empty path queries
	/// the root.
	pub async fn stat(self, path: &str) -> Result<Metadata, Error> {
		self.stat_in(StorageRoot::Data, path).await
	}

	/// Reads file type and length in `root`. Empty path queries that root.
	pub async fn stat_in(self, root: StorageRoot, path: &str) -> Result<Metadata, Error> {
		let (method, payload) = encode_guest_path(root, STAT, STAT_IN, path, true)?;
		Metadata::decode(&self.0.call(method, &payload)?.await?)
	}

	/// Renames a path within [`StorageRoot::Data`].
	pub async fn rename(self, source: &str, destination: &str) -> Result<(), Error> {
		self.rename_in(StorageRoot::Data, source, destination).await
	}

	/// Renames a path within `root`.
	pub async fn rename_in(
		self,
		root: StorageRoot,
		source: &str,
		destination: &str,
	) -> Result<(), Error> {
		let (method, payload) = encode_guest_rename(root, source, destination)?;
		Decoder::new(&self.0.call(method, &payload)?.await?).finish()
	}
}
