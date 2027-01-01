//! The folder a recipe evaluates into. Revisions are immutable folders named by what
//! produced them, `head.json` names the current one, and `cache` holds step results.
//!
//! Readers need no lock: every write lands under a temporary name first, and a revision
//! is one rename. Writers take turns. Whatever a writer that died left behind is out of
//! every reader's sight, and the next writer removes it.
use crate::{
	digest,
	failure::{Code, Failure, Result},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
	collections::BTreeSet,
	fs::{self, File},
	io::{self, Write},
	ops::Deref,
	path::{Path, PathBuf},
	time::SystemTime,
};
use tempfile::TempDir;

pub const RECORD: &str = "revision.json";
/// Raised when a folder written by this version could mislead an older or newer one.
pub const FORMAT: u32 = 2;
const MARKER: &str = "store.json";
const HEAD: &str = "head.json";
const LAST_RUN: &str = "last-run.json";
const ENCODER: &str = "encoder.json";
const LOCK: &str = "lock";
const REVISIONS: &str = "revisions";
const CACHE: &str = "cache";
const PICTURES: &str = "pictures";
const TRASH: &str = "trash";
const STAGE: &str = "stage-";
const WRITE: &str = "write-";
/// A run starts by dropping step results beyond this, least recently used first.
pub const CACHE_BYTES: u64 = 256 << 20;
/// A run starts by dropping the revisions older than these, and then adds its own. The
/// current and previous ones always stay.
pub const REVISIONS_KEPT: usize = 16;

pub struct Store {
	root: PathBuf,
	pub cache_bytes: u64,
}

/// The one writer of a store, for as long as this value lives.
pub struct Writer<'a> {
	store: &'a Store,
	_lock: File,
}

impl Deref for Writer<'_> {
	type Target = Store;

	fn deref(&self) -> &Store {
		self.store
	}
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Head {
	pub revision: String,
	/// What `head` named before the last evaluation that changed it.
	pub previous: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Marker {
	format: u32,
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
	let folder = path.parent().unwrap_or(Path::new("."));
	let save = || {
		let mut file = tempfile::Builder::new().prefix(WRITE).tempfile_in(folder)?;
		file.write_all(bytes)?;
		file.persist(path).map_err(|error| error.error)?;
		Ok(())
	};
	save().map_err(|error| Failure::io("write", path, &error))
}

// Reading marks use, which is what eviction sorts by.
fn touch(path: &Path) -> Result<()> {
	File::options()
		.write(true)
		.open(path)
		.and_then(|file| file.set_modified(SystemTime::now()))
		.map_err(|error| Failure::io("mark as used", path, &error))
}

fn absent(error: &io::Error) -> bool {
	error.kind() == io::ErrorKind::NotFound
}

fn listed(folder: &Path) -> Result<Vec<PathBuf>> {
	let list = || {
		let mut found = Vec::new();

		for entry in fs::read_dir(folder)? {
			found.push(entry?.path());
		}

		found.sort();
		Ok(found)
	};
	list().map_err(|error: io::Error| Failure::io("list", folder, &error))
}

fn named(path: &Path, prefix: &str) -> bool {
	path.file_name()
		.is_some_and(|name| name.to_string_lossy().starts_with(prefix))
}

impl Store {
	fn foreign(root: &Path, why: &str) -> Failure {
		Failure::new(
			Code::InvalidStore,
			format!("{} {why}", root.display()),
			"name a new folder, or remove this one and evaluate the recipe again; everything \
			 in a store can be rebuilt",
		)
	}

	fn marked(root: &Path) -> Result<bool> {
		let path = root.join(MARKER);
		let bytes = match fs::read(&path) {
			Ok(bytes) => bytes,
			Err(error) if absent(&error) => return Ok(false),
			Err(error) => return Err(Failure::io("read", &path, &error)),
		};

		match serde_json::from_slice(&bytes) {
			Ok(Marker { format: FORMAT }) => Ok(true),
			_ => Err(Self::foreign(
				root,
				"was written by another version of this tool",
			)),
		}
	}

	/// Fails unless the folder holds nothing but what `create` leaves there before its
	/// marker: the lock, the two empty folders and a marker that was being written.
	fn unmade(&self) -> Result<()> {
		for path in listed(&self.root)? {
			let name = path.file_name().map(|name| name.to_string_lossy());
			let ours = match name.as_deref() {
				Some(LOCK) => path.is_file(),
				Some(REVISIONS | CACHE) => path.is_dir() && listed(&path)?.is_empty(),
				_ => named(&path, WRITE) && path.is_file(),
			};

			if !ours {
				return Err(Self::foreign(
					&self.root,
					"holds files that no evaluation wrote",
				));
			}
		}

		Ok(())
	}

	/// Opens the folder for evaluation, creating it when it is new. A folder that holds
	/// anything else is refused, because evaluation removes what it does not know.
	pub fn create(root: &Path) -> Result<Self> {
		let store = Self {
			root: root.to_owned(),
			cache_bytes: CACHE_BYTES,
		};

		if Self::marked(root)? {
			return Ok(store);
		}

		fs::create_dir_all(root).map_err(|error| Failure::io("create", root, &error))?;

		// Nothing is written into a folder that holds anything else. A store that
		// another writer finished meanwhile is no such folder, so its marker is asked
		// for once more before the folder is refused.
		if let Err(foreign) = store.unmade() {
			return if Self::marked(root)? {
				Ok(store)
			} else {
				Err(foreign)
			};
		}

		// Making a store is a write like any other: two first writers take turns, and
		// the second finds what the first made. One that died on the way left only
		// what `unmade` allows, which the next one finishes.
		let writer = store.lock()?;

		if !Self::marked(root)? {
			for folder in [REVISIONS, CACHE] {
				let path = root.join(folder);
				fs::create_dir_all(&path).map_err(|error| Failure::io("create", &path, &error))?;
			}

			let marker = json!(Marker { format: FORMAT }).to_string();
			write(&root.join(MARKER), marker.as_bytes())?;
		}

		drop(writer);
		Ok(store)
	}

	/// Opens a folder that an evaluation has written before.
	pub fn open(root: &Path) -> Result<Self> {
		if !Self::marked(root)? {
			return Err(Failure::new(
				Code::InvalidStore,
				format!("{} holds no evaluations", root.display()),
				"evaluate a recipe into it first: run RECIPE --out FOLDER",
			));
		}

		Ok(Self {
			root: root.to_owned(),
			cache_bytes: CACHE_BYTES,
		})
	}

	/// Waits for every other writer of this folder to finish, then holds it alone.
	pub fn lock(&self) -> Result<Writer<'_>> {
		let path = self.root.join(LOCK);
		let lock = File::options()
			.create(true)
			.truncate(false)
			.write(true)
			.open(&path)
			.and_then(|file| file.lock().map(|()| file))
			.map_err(|error| Failure::io("lock", &path, &error))?;
		Ok(Writer {
			store: self,
			_lock: lock,
		})
	}

	fn read<T: DeserializeOwned>(&self, path: &Path) -> Result<Option<T>> {
		let bytes = match fs::read(path) {
			Ok(bytes) => bytes,
			Err(error) if absent(&error) => return Ok(None),
			Err(error) => return Err(Failure::io("read", path, &error)),
		};
		serde_json::from_slice(&bytes).map(Some).map_err(|error| {
			Failure::new(
				Code::InvalidStore,
				format!("{} is damaged: {error}", path.display()),
				format!(
					"remove {} and evaluate the recipe again; everything in it can be rebuilt",
					self.root.display()
				),
			)
		})
	}

	pub fn root(&self) -> &Path {
		&self.root
	}

	pub fn head(&self) -> Result<Option<Head>> {
		self.read(&self.root.join(HEAD))
	}

	pub fn folder(&self, revision: &str) -> PathBuf {
		self.root.join(REVISIONS).join(revision)
	}

	pub fn has(&self, revision: &str) -> bool {
		self.folder(revision).join(RECORD).is_file()
	}

	pub fn record<T: DeserializeOwned>(&self, revision: &str) -> Result<T> {
		self.read(&self.folder(revision).join(RECORD))?
			.ok_or_else(|| self.unknown(revision))
	}

	// A folder under `revisions` is a revision once it holds its record. Anything else
	// there is what an interrupted writer left. Returns both, revisions oldest first.
	fn revisions(&self) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
		let mut dated = Vec::new();
		let mut debris = Vec::new();

		for path in listed(&self.root.join(REVISIONS))? {
			match fs::metadata(path.join(RECORD)).and_then(|record| record.modified()) {
				Ok(used) => dated.push((used, path)),
				Err(_) => debris.push(path),
			}
		}

		dated.sort();
		let revisions = dated.into_iter().map(|(_, path)| path).collect();
		Ok((revisions, debris))
	}

	/// The names of every revision here, oldest first.
	pub fn known(&self) -> Result<Vec<String>> {
		let (revisions, _) = self.revisions()?;
		Ok(revisions
			.iter()
			.filter_map(|path| Some(path.file_name()?.to_str()?.to_owned()))
			.collect())
	}

	fn unknown(&self, revision: &str) -> Failure {
		Failure::new(
			Code::UnknownRevision,
			format!("no single revision matches `{revision}`"),
			"leave `--revision` out for the current one, or name one of the allowed",
		)
		.allowed(self.known().unwrap_or_default())
	}

	/// The current revision, or the only one whose name starts with `wanted`.
	pub fn resolve(&self, wanted: Option<&str>) -> Result<String> {
		let Some(wanted) = wanted else {
			return self.head()?.map(|head| head.revision).ok_or_else(|| {
				Failure::new(
					Code::UnknownRevision,
					"no evaluation has succeeded here yet",
					"fix the failure that `query FOLDER status` reports, then run the recipe again",
				)
			});
		};
		let mut matches = self.known()?;
		matches.retain(|name| !wanted.is_empty() && name.starts_with(wanted));

		match matches.as_slice() {
			[only] => Ok(only.clone()),
			_ => Err(self.unknown(wanted)),
		}
	}

	/// Proves that a published file still holds the bytes its record names. A revision
	/// is only as immutable as the folder it sits in, so nothing reads one unchecked.
	pub fn verify(&self, revision: &str, file: &str, sha256: &str) -> Result<()> {
		let path = self.folder(revision).join(file);
		let found = fs::read(&path).map(|bytes| digest::sha256(&bytes));

		if found.as_deref().ok() == Some(sha256) {
			return Ok(());
		}

		Err(Failure::new(
			Code::InvalidStore,
			format!(
				"{} no longer holds what revision {revision} published",
				path.display()
			),
			format!(
				"remove {} and run the recipe again; the revision will be rebuilt",
				self.folder(revision).display()
			),
		)
		.measured(found.unwrap_or_else(|error| error.to_string()))
		.allowed(sha256))
	}

	fn entry(&self, kind: &str, key: &str) -> PathBuf {
		self.root.join(CACHE).join(format!("{kind}-{key}"))
	}

	fn damaged(&self, kind: &str, key: &str) -> Failure {
		let path = self.entry(kind, key);
		Failure::new(
			Code::InvalidStore,
			format!("the cached result {} is damaged", path.display()),
			format!(
				"remove {} and run again; it will be rebuilt",
				path.display()
			),
		)
	}

	pub fn last_run(&self) -> Result<Option<Value>> {
		self.read(&self.root.join(LAST_RUN))
	}

	/// What an earlier run noted about the encoder it found, for the next to prove.
	pub fn encoder<T: DeserializeOwned>(&self) -> Result<Option<T>> {
		self.read(&self.root.join(ENCODER))
	}
}

impl Writer<'_> {
	/// Points `head` at a published revision and remembers what it replaced.
	pub fn advance(&self, revision: &str) -> Result<Head> {
		let head = match self.head()? {
			Some(head) if head.revision == revision => return Ok(head),
			earlier => Head {
				revision: revision.to_owned(),
				previous: earlier.map(|head| head.revision),
			},
		};
		touch(&self.folder(revision).join(RECORD))?;
		write(&self.root.join(HEAD), json!(head).to_string().as_bytes())?;
		Ok(head)
	}

	/// A private folder on the same filesystem, so that publishing is one rename.
	pub fn stage(&self) -> Result<TempDir> {
		tempfile::Builder::new()
			.prefix(STAGE)
			.tempdir_in(&self.root)
			.map_err(|error| Failure::io("stage in", &self.root, &error))
	}

	/// Makes a staged folder the immutable revision. `head` does not move here. Equal
	/// names are equal bytes, so a revision that is already there is this one.
	pub fn publish(&self, stage: TempDir, revision: &str, record: &impl Serialize) -> Result<()> {
		if self.has(revision) {
			return Ok(());
		}

		write(
			&stage.path().join(RECORD),
			json!(record).to_string().as_bytes(),
		)?;
		let target = self.folder(revision);
		let staged = stage.keep();
		fs::rename(&staged, &target).map_err(|error| Failure::io("publish", &target, &error))
	}

	/// A step result, proved against the digest it was stored with.
	pub fn cached(&self, kind: &str, key: &str) -> Result<Option<Vec<u8>>> {
		let path = self.entry(kind, key);
		let mut bytes = match fs::read(&path) {
			Ok(bytes) => bytes,
			Err(error) if absent(&error) => return Ok(None),
			Err(error) => return Err(Failure::io("read", &path, &error)),
		};
		let sound = bytes
			.split_at_checked(digest::BYTES)
			.is_some_and(|(stored, payload)| stored == digest::raw(payload));

		if !sound {
			return Err(self.damaged(kind, key));
		}

		touch(&path)?;
		bytes.drain(..digest::BYTES);
		Ok(Some(bytes))
	}

	pub fn cache(&self, kind: &str, key: &str, bytes: &[u8]) -> Result<()> {
		let mut entry = digest::raw(bytes).to_vec();
		entry.extend(bytes);
		write(&self.entry(kind, key), &entry)
	}

	/// Writes a picture of a revision beside the store's revisions, never inside one: a
	/// revision's folder holds only what its recipe published. Drawing needs no lock, and
	/// only this last step takes its turn, so that a sweep never meets half a picture
	/// whose writer is alive.
	pub fn save_picture(&self, revision: &str, name: &str, png: &[u8]) -> Result<PathBuf> {
		let folder = self.root.join(PICTURES).join(revision);
		fs::create_dir_all(&folder).map_err(|error| Failure::io("create", &folder, &error))?;
		let path = folder.join(name);
		write(&path, png)?;
		Ok(path)
	}

	pub fn set_last_run(&self, report: &Value) -> Result<()> {
		write(&self.root.join(LAST_RUN), report.to_string().as_bytes())
	}

	pub fn set_encoder(&self, noted: &impl Serialize) -> Result<()> {
		write(
			&self.root.join(ENCODER),
			json!(noted).to_string().as_bytes(),
		)
	}

	// Out of sight in one step, then deleted. A writer that dies halfway leaves nothing
	// that a reader or a later writer could take for a revision or a result.
	fn discard(&self, path: &Path) -> Result<()> {
		let trash = self.root.join(TRASH);
		let remove = || {
			fs::create_dir_all(&trash)?;
			let gone = tempfile::tempdir_in(&trash)?;
			fs::rename(path, gone.path().join("gone"))?;
			gone.close()
		};
		remove().map_err(|error| Failure::io("remove", path, &error))
	}

	/// Removes what interrupted writers left, then the least recently used step results
	/// above the byte limit and the oldest revisions above the count, never one that
	/// `head` names, and the pictures of revisions that are gone.
	pub fn sweep(&self) -> Result<()> {
		let trash = self.root.join(TRASH);

		match fs::remove_dir_all(&trash) {
			Err(error) if !absent(&error) => return Err(Failure::io("empty", &trash, &error)),
			_ => {}
		}

		// No other writer is alive while this one holds the lock, so every staged
		// folder and half-written file here belongs to one that died.
		for path in listed(&self.root)? {
			if named(&path, STAGE) || named(&path, WRITE) {
				self.discard(&path)?;
			}
		}

		let mut cached = Vec::new();

		for path in listed(&self.root.join(CACHE))? {
			if named(&path, WRITE) {
				self.discard(&path)?;
				continue;
			}

			let data = fs::metadata(&path).map_err(|error| Failure::io("read", &path, &error))?;
			let used = data
				.modified()
				.map_err(|error| Failure::io("read", &path, &error))?;
			cached.push((used, data.len(), path));
		}

		cached.sort();
		let mut total: u64 = cached.iter().map(|(_, bytes, _)| bytes).sum();

		for (_, bytes, path) in cached {
			if total <= self.cache_bytes {
				break;
			}

			self.discard(&path)?;
			total -= bytes;
		}

		let head = self.head()?;
		let pinned: BTreeSet<_> = head
			.iter()
			.flat_map(|head| [Some(&head.revision), head.previous.as_ref()])
			.flatten()
			.map(|revision| self.folder(revision))
			.collect();
		let (revisions, debris) = self.revisions()?;
		let surplus = revisions.len().saturating_sub(REVISIONS_KEPT);
		let old = revisions.into_iter().take(surplus);

		for path in old.filter(|path| !pinned.contains(path)).chain(debris) {
			self.discard(&path)?;
		}

		// Pictures go with the revision they show, and so does what a picture that was
		// never finished left behind.
		let pictures = self.root.join(PICTURES);

		if !pictures.is_dir() {
			return Ok(());
		}

		for folder in listed(&pictures)? {
			let shown = folder
				.file_name()
				.is_some_and(|revision| self.root.join(REVISIONS).join(revision).is_dir());

			if !shown {
				self.discard(&folder)?;
				continue;
			}

			for path in listed(&folder)? {
				if named(&path, WRITE) {
					self.discard(&path)?;
				}
			}
		}

		Ok(())
	}
}
