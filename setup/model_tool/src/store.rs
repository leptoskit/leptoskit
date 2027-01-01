//! The folder a recipe evaluates into. Revisions are immutable folders named by what
//! produced them, `head.json` names the current one, and `cache` holds step results.
//!
//! Readers need no lock: every write lands under a temporary name first, and a revision
//! is one rename. Writers take turns. Whatever a writer that died left behind is out of
//! every reader's sight, and the next writer removes it.
//!
//! No writer removes what somebody else put here, whatever it is called. The lock file
//! holds the store's mark, which is random, and the name of everything temporary carries
//! it, so a leftover is known for the store's own. Step results and revisions are known
//! by the digest in their name, and a revision that holds anything else stays.
use crate::{
	digest,
	failure::{Code, Failure, Result},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
	collections::BTreeSet,
	fs::{self, File},
	hash::{BuildHasher, RandomState},
	io::{self, Read, Write},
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
// What a writer makes under a temporary name: a revision being built, a file being
// written, and what is being removed.
const STAGE: &str = "stage-";
const WRITE: &str = "write-";
const GONE: &str = "gone-";
const MARK_CHARS: usize = 32;
/// A revision is named by the start of a digest, this long.
pub const REVISION_CHARS: usize = 16;
/// A run starts by dropping step results beyond this, least recently used first.
pub const CACHE_BYTES: u64 = 256 << 20;
/// A store holds no more revisions than these. A run that adds one first drops the oldest,
/// but never one of the two that `head` names.
pub const REVISIONS_KEPT: usize = 16;

pub struct Store {
	root: PathBuf,
	pub cache_bytes: u64,
}

/// The one writer of a store, for as long as this value lives.
pub struct Writer<'a> {
	store: &'a Store,
	_lock: File,
	mark: String,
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

// The name of a file, or nothing for one that is not text: no run gives such a name.
fn name(path: &Path) -> &str {
	path.file_name()
		.and_then(|name| name.to_str())
		.unwrap_or_default()
}

// The start of every temporary name that a writer of the store with this mark gives.
fn temporary(kind: &str, mark: &str) -> String {
	format!("{kind}{mark}-")
}

fn is_temporary(path: &Path, mark: &str) -> bool {
	[STAGE, WRITE, GONE]
		.iter()
		.any(|kind| name(path).starts_with(&temporary(kind, mark)))
}

fn is_step_result(path: &Path) -> bool {
	name(path)
		.rsplit_once('-')
		.is_some_and(|(_, key)| digest::is_hex(key, digest::CHARS))
}

// Whether a revision's folder holds only what a run publishes. Notes that somebody left
// beside a model make the folder theirs too.
fn is_untouched(revision: &Path) -> Result<bool> {
	Ok(listed(revision)?.iter().all(|file| {
		let extension = file.extension().and_then(|extension| extension.to_str());
		name(file) == RECORD || matches!(extension, Some("glb" | "ktx2"))
	}))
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

	fn occupied(root: &Path) -> Failure {
		Self::foreign(root, "holds files that no evaluation wrote")
	}

	/// Fails unless the folder holds nothing but what `create` leaves there before its
	/// marker: the lock, the two empty folders and a marker that was being written.
	fn unmade(&self, mark: Option<&str>) -> Result<()> {
		for path in listed(&self.root)? {
			let ours = match name(&path) {
				LOCK => true,
				REVISIONS | CACHE => path.is_dir() && listed(&path)?.is_empty(),
				_ => mark.is_some_and(|mark| is_temporary(&path, mark)),
			};

			if !ours {
				return Err(Self::occupied(&self.root));
			}
		}

		Ok(())
	}

	/// Opens the folder for evaluation, creating it when it is new. A new folder that
	/// holds anything else is refused before anything is written there.
	pub fn create(root: &Path) -> Result<Self> {
		let store = Self {
			root: root.to_owned(),
			cache_bytes: CACHE_BYTES,
		};

		if Self::marked(root)? {
			return Ok(store);
		}

		fs::create_dir_all(root).map_err(|error| Failure::io("create", root, &error))?;

		// The lock is the first thing that a writer makes, so without one whatever is
		// here is somebody else's. The folder is listed before the lock is looked for:
		// in the other order, a writer that starts in between would be refused.
		if !listed(root)?.is_empty() && !root.join(LOCK).exists() {
			return Err(Self::occupied(root));
		}

		// Making a store is a write like any other: two first writers take turns, and
		// the second finds what the first made. One that died on the way left only
		// what `unmade` allows, which the next one finishes.
		let (lock, mark) = store.hold()?;

		if Self::marked(root)? {
			return Ok(store);
		}

		store.unmade(mark.as_deref())?;
		let writer = store.writer(lock, mark)?;

		for folder in [REVISIONS, CACHE] {
			let path = root.join(folder);
			fs::create_dir_all(&path).map_err(|error| Failure::io("create", &path, &error))?;
		}

		let marker = json!(Marker { format: FORMAT }).to_string();
		writer.write(&root.join(MARKER), marker.as_bytes())?;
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
		let (lock, mark) = self.hold()?;
		self.writer(lock, mark)
	}

	// The lock file, locked, and the mark in it. There is none before the first writer.
	fn hold(&self) -> Result<(File, Option<String>)> {
		let path = self.root.join(LOCK);
		let take = || {
			let lock = File::options()
				.create(true)
				.truncate(false)
				.read(true)
				.write(true)
				.open(&path)?;
			lock.lock()?;
			let mut held = Vec::new();
			// One more than a mark, to tell a longer file from one.
			(&lock).take(MARK_CHARS as u64 + 1).read_to_end(&mut held)?;
			Ok((lock, held))
		};
		let (lock, held) = take().map_err(|error: io::Error| Failure::io("lock", &path, &error))?;

		match std::str::from_utf8(&held) {
			Ok("") => Ok((lock, None)),
			Ok(mark) if digest::is_hex(mark, MARK_CHARS) => Ok((lock, Some(mark.to_owned()))),
			_ => Err(Failure::new(
				Code::InvalidStore,
				format!("{} holds something that no run wrote", path.display()),
				"move that file away, or name a new folder; a run makes its own lock",
			)),
		}
	}

	// Takes the store for writing. Its mark is in the lock before anything carries it.
	fn writer(&self, mut lock: File, mark: Option<String>) -> Result<Writer<'_>> {
		let mark = if let Some(mark) = mark {
			mark
		} else {
			// Its keys are random, and so is what they make of a constant.
			let random = RandomState::new();
			let mark = format!("{:016x}{:016x}", random.hash_one(0), random.hash_one(1));
			lock.write_all(mark.as_bytes())
				.map_err(|error| Failure::io("write", &self.root.join(LOCK), &error))?;
			mark
		};
		Ok(Writer {
			store: self,
			_lock: lock,
			mark,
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

	// A folder under `revisions` with a revision's name is one once it holds its record,
	// and half of one until then. Anything else there is nobody's business here. Returns
	// both, revisions oldest first.
	fn revisions(&self) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
		let mut dated = Vec::new();
		let mut debris = Vec::new();

		for path in listed(&self.root.join(REVISIONS))? {
			if !(digest::is_hex(name(&path), REVISION_CHARS) && path.is_dir()) {
				continue;
			}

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
	// Under a temporary name first, so that a reader finds all of it or nothing new.
	fn write(&self, path: &Path, bytes: &[u8]) -> Result<()> {
		let save = || {
			let mut file = tempfile::Builder::new()
				.prefix(&temporary(WRITE, &self.mark))
				.tempfile_in(&self.root)?;
			file.write_all(bytes)?;
			file.persist(path).map_err(|error| error.error)?;
			Ok(())
		};
		save().map_err(|error| Failure::io("write", path, &error))
	}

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
		self.write(&self.root.join(HEAD), json!(head).to_string().as_bytes())?;
		Ok(head)
	}

	/// A private folder on the same filesystem, so that publishing is one rename.
	pub fn stage(&self) -> Result<TempDir> {
		tempfile::Builder::new()
			.prefix(&temporary(STAGE, &self.mark))
			.tempdir_in(&self.root)
			.map_err(|error| Failure::io("stage in", &self.root, &error))
	}

	/// Makes a staged folder the immutable revision. `head` does not move here. Equal
	/// names are equal bytes, so a revision that is already there is this one.
	pub fn publish(&self, stage: TempDir, revision: &str, record: &impl Serialize) -> Result<()> {
		if self.has(revision) {
			return Ok(());
		}

		self.write(
			&stage.path().join(RECORD),
			json!(record).to_string().as_bytes(),
		)?;
		self.make_room()?;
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
		self.write(&self.entry(kind, key), &entry)
	}

	pub fn set_last_run(&self, report: &Value) -> Result<()> {
		self.write(&self.root.join(LAST_RUN), report.to_string().as_bytes())
	}

	pub fn set_encoder(&self, noted: &impl Serialize) -> Result<()> {
		self.write(
			&self.root.join(ENCODER),
			json!(noted).to_string().as_bytes(),
		)
	}

	// Out of sight in one step, then deleted. A writer that dies halfway leaves nothing
	// that a reader or a later writer could take for a revision or a result.
	fn discard(&self, path: &Path) -> Result<()> {
		let remove = || {
			let gone = tempfile::Builder::new()
				.prefix(&temporary(GONE, &self.mark))
				.tempdir_in(&self.root)?;
			fs::rename(path, gone.path().join("gone"))?;
			gone.close()
		};
		remove().map_err(|error| Failure::io("remove", path, &error))
	}

	// Drops the oldest revisions until one more fits. The two that `head` names stay, and
	// so does one that holds a file of somebody else's. Only a run that has a revision
	// ready to publish comes here, so a failed edit takes none away.
	fn make_room(&self) -> Result<()> {
		let head = self.head()?;
		let pinned: BTreeSet<_> = head
			.iter()
			.flat_map(|head| [Some(&head.revision), head.previous.as_ref()])
			.flatten()
			.map(|revision| self.folder(revision))
			.collect();
		let (revisions, _) = self.revisions()?;
		let mut surplus = (revisions.len() + 1).saturating_sub(REVISIONS_KEPT);

		for path in revisions {
			if surplus == 0 {
				break;
			}

			if !pinned.contains(&path) && is_untouched(&path)? {
				self.discard(&path)?;
				surplus -= 1;
			}
		}

		Ok(())
	}

	/// Removes what interrupted writers left, then the least recently used step results
	/// above the byte limit. What no run wrote stays.
	pub fn sweep(&self) -> Result<()> {
		// No other writer is alive while this one holds the lock, so everything
		// temporary with the mark of this store belongs to one that died.
		for path in listed(&self.root)? {
			if !is_temporary(&path, &self.mark) {
				continue;
			}

			let removed = if path.is_dir() {
				fs::remove_dir_all(&path)
			} else {
				fs::remove_file(&path)
			};
			removed.map_err(|error| Failure::io("remove", &path, &error))?;
		}

		let mut cached = Vec::new();

		for path in listed(&self.root.join(CACHE))? {
			if !is_step_result(&path) {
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

		let (_, debris) = self.revisions()?;

		for path in debris {
			if is_untouched(&path)? {
				self.discard(&path)?;
			}
		}

		Ok(())
	}
}
