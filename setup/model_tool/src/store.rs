//! The folder a recipe evaluates into. Revisions are immutable folders named by what
//! produced them, `head.json` names the current one, and `cache` holds step results.
//!
//! Readers need no lock: every write lands under a temporary name first, and a revision
//! is one rename. Writers take turns. Whatever a writer that died left behind is out of
//! every reader's sight, and the next writer removes it.
//!
//! No writer removes what somebody else put here, whatever it is called. The lock file
//! holds the store's mark, which is random, and the name of everything temporary carries
//! it, so a leftover is known for the store's own. A step result is known by the digest
//! it starts with, a revision by its record and the digests in it, and a picture by its
//! stamp. What does not match stays, and so does everything beside it in a revision. What
//! comes to a revision that is on its way out goes back to where it was put. And nothing
//! is drawn or removed through a link in place of a folder for pictures, or written through
//! one in place of the lock.
//!
//! Paths are made of the names in `head.json` and in a record. One that no run writes there
//! could lead out of the store, so such a file is refused before anything uses it.
//!
//! The one folder that goes with all that is in it is the one that a run builds in.
use crate::{
	digest,
	evaluate::{IMAGE, MESH, Revision, SOLVE},
	failure::{Code, Failure, Result},
	recipe::TEXTURE_FILE,
	stamp,
};
#[cfg(unix)]
use rustix::fs::OFlags;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
	collections::BTreeSet,
	fmt::Display,
	fs::{self, File, Metadata},
	hash::{BuildHasher, RandomState},
	io::{self, Read, Write},
	ops::Deref,
	path::{Path, PathBuf},
	time::SystemTime,
};
#[cfg(unix)]
use std::{
	fs::Permissions,
	os::unix::fs::{OpenOptionsExt, PermissionsExt},
};
use tempfile::TempDir;

pub const RECORD: &str = "revision.json";
/// Raised when a folder written by this version could mislead an older or newer one, or
/// when a record takes another shape: a revision goes only while its record is one that
/// this version would write.
pub const FORMAT: u32 = 2;
const MARKER: &str = "store.json";
const HEAD: &str = "head.json";
const LAST_RUN: &str = "last-run.json";
/// Notes that spare a run the digest of a file: of the encoder, and of a recipe's inputs.
pub const ENCODER: &str = "encoder.json";
pub const INPUTS: &str = "inputs.json";
const LOCK: &str = "lock";
const REVISIONS: &str = "revisions";
const CACHE: &str = "cache";
const PICTURES: &str = "pictures";
/// What a texture was cached as before it was cached as a file. No run reads one any more,
/// and it goes when the cache is full like any other step result.
const EARLIER: &str = "texture";
// What a writer makes under a temporary name: a revision being built, a file being
// written, and what is being removed.
const STAGE: &str = "stage-";
const WRITE: &str = "write-";
const GONE: &str = "gone-";
/// What anyone may do with a file that revisions share.
#[cfg(unix)]
const READ_ONLY: u32 = 0o444;
const MARK_CHARS: usize = 32;
/// A revision is named by the start of a digest, this long.
pub const REVISION_CHARS: usize = 16;
/// A run starts by dropping step results beyond this, least recently used first.
pub const CACHE_BYTES: u64 = 256 << 20;
/// A store holds no more revisions than these. A run that adds one first drops the oldest,
/// but never one of the two that `head` names or one that holds anything of somebody
/// else's. When too few are left to drop, it is refused.
pub const REVISIONS_KEPT: usize = 16;

pub struct Store {
	root: PathBuf,
	pub cache_bytes: u64,
}

/// A picture as it was written: where, and how many bytes.
pub struct Saved {
	pub file: PathBuf,
	pub bytes: usize,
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

// Whether a file in the cache has the name of a step result. Its bytes say if it is one.
fn names_step_result(path: &Path) -> bool {
	name(path).split_once('-').is_some_and(|(kind, key)| {
		[MESH, IMAGE, SOLVE, EARLIER].contains(&kind) && digest::is_hex(key, digest::CHARS)
	})
}

// Where the file of a step result is, for the kind that is published as it is. The entry
// beside it holds no more than the digest of it.
fn file_of(entry: &Path) -> Option<PathBuf> {
	let published = name(entry).split_once('-')?.0 == IMAGE;
	published.then(|| entry.with_file_name(format!("{}{TEXTURE_FILE}", name(entry))))
}

// Everything that a step result is made of, if its bytes say that it is one. A file goes
// before its entry does, so that none is ever there without what proves it.
fn step_result(entry: &Path) -> Result<Option<Vec<PathBuf>>> {
	let bytes = read(entry)?;
	let Some(held) = payload(&bytes) else {
		return Ok(None);
	};
	let file = match file_of(entry) {
		Some(file) if standing(&file)?.is_some() => file,
		_ => return Ok(Some(vec![entry.to_owned()])),
	};
	let sound = is_file(&file)? && digest::raw(&read(&file)?) == held;
	Ok(sound.then(|| vec![file, entry.to_owned()]))
}

// What a cache entry holds, if the digest before it is the digest of it.
fn payload(entry: &[u8]) -> Option<&[u8]> {
	let (stored, payload) = entry.split_at_checked(digest::BYTES)?;
	(stored == digest::raw(payload)).then_some(payload)
}

fn read(path: &Path) -> Result<Vec<u8>> {
	fs::read(path).map_err(|error| Failure::io("read", path, &error))
}

// What stands at a path itself, and not what a link there leads to. Nothing when nothing
// does. Any other answer is a failure: what cannot be looked at is not known to be gone.
fn standing(path: &Path) -> Result<Option<Metadata>> {
	match fs::symlink_metadata(path) {
		Ok(data) => Ok(Some(data)),
		Err(error) if absent(&error) => Ok(None),
		Err(error) => Err(Failure::io("read", path, &error)),
	}
}

fn is_file(path: &Path) -> Result<bool> {
	Ok(standing(path)?.is_some_and(|data| data.is_file()))
}

fn is_folder(path: &Path) -> Result<bool> {
	Ok(standing(path)?.is_some_and(|data| data.is_dir()))
}

fn remove(file: &Path) -> Result<()> {
	fs::remove_file(file).map_err(|error| Failure::io("remove", file, &error))
}

// Removes a folder that is empty, and says whether it was.
fn remove_empty(folder: &Path) -> Result<bool> {
	match fs::remove_dir(folder) {
		Ok(()) => Ok(true),
		Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(false),
		Err(error) => Err(Failure::io("remove", folder, &error)),
	}
}

fn used(path: &Path, data: &Metadata) -> Result<SystemTime> {
	data.modified()
		.map_err(|error| Failure::io("read", path, &error))
}

// The record in a folder, if it is one that a run wrote for a revision of that name, to the
// byte. A link to a folder is somebody's own, wherever it leads, and so is a link to a record.
fn recorded(folder: &Path) -> Result<Option<Revision>> {
	let as_written = |record: &Revision, bytes: &[u8]| {
		record.misnamed(name(folder)).is_none() && json!(record).to_string().as_bytes() == bytes
	};
	let at = folder.join(RECORD);

	if !is_folder(folder)? || !is_file(&at)? {
		return Ok(None);
	}

	let bytes = read(&at)?;
	Ok(serde_json::from_slice::<Revision>(&bytes)
		.ok()
		.filter(|record| as_written(record, &bytes)))
}

// Whether this is a file that the record lists, with the bytes that it lists. A link is not.
fn is_published(record: &Revision, path: &Path) -> Result<bool> {
	match record.files().find(|(file, _)| *file == name(path)) {
		Some((_, digest)) => Ok(is_file(path)? && digest::sha256(&read(path)?) == digest),
		None => Ok(false),
	}
}

// The first thing in a revision that is not as a run published it, or nothing when all of
// it is. The record has to be one that a run wrote for this folder.
fn foreign(revision: &Path) -> Result<Option<PathBuf>> {
	if !is_folder(revision)? {
		return Ok(Some(revision.to_owned()));
	}

	let at = revision.join(RECORD);
	let Some(record) = recorded(revision)? else {
		return Ok(Some(at));
	};

	for path in listed(revision)? {
		if path != at && !is_published(&record, &path)? {
			return Ok(Some(path));
		}
	}

	Ok(None)
}

// What to say of something in the cache that is not what its name promises.
fn damaged_at(path: &Path) -> Failure {
	Failure::new(
		Code::InvalidStore,
		format!("the cached result {} is damaged", path.display()),
		format!(
			"move {} out of the store and run again; it is rebuilt",
			path.display()
		),
	)
}

// Where a picture belongs, as its stamp has it.
fn place(revision: &str, picture: &str) -> String {
	format!("{revision}/{picture}")
}

// Whether a file among the pictures of a revision is one that a query drew of it, as it
// drew it.
fn is_drawn(revision: &str, path: &Path) -> Result<bool> {
	Ok(path.extension().is_some_and(|extension| extension == "png")
		&& is_file(path)?
		&& stamp::is_stamped(&read(path)?, &place(revision, name(path))))
}

impl Store {
	fn foreign(root: &Path, why: &str) -> Failure {
		Failure::new(
			Code::InvalidStore,
			format!("{} {why}", root.display()),
			"evaluate the recipe into a new folder: run RECIPE --out FOLDER; this one is left \
			 as it is",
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

	// The lock file, locked, and the mark in it. There is none before the first writer. A
	// link there could lead to any file, and the mark would go into that one.
	fn hold(&self) -> Result<(File, Option<String>)> {
		let path = self.root.join(LOCK);
		let foreign = |what: &str| {
			Failure::new(
				Code::InvalidStore,
				format!("{} {what}", path.display()),
				format!(
					"move {} away, or name a new folder; a run makes its own lock",
					path.display()
				),
			)
		};

		if standing(&path)?.is_some_and(|data| !data.is_file()) {
			return Err(foreign(
				"is where the lock goes, and it is a link or a folder",
			));
		}

		let take = || {
			let mut options = File::options();
			options.create(true).truncate(false).read(true).write(true);
			// Not even one that took the place of the file just now.
			#[cfg(unix)]
			options.custom_flags(OFlags::NOFOLLOW.bits().cast_signed());
			let lock = options.open(&path)?;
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
			_ => Err(foreign("holds something that no run wrote")),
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

	// A file of the store, and what to move away when it is damaged.
	fn read<T: DeserializeOwned>(path: &Path, away: &Path) -> Result<Option<T>> {
		let bytes = match fs::read(path) {
			Ok(bytes) => bytes,
			Err(error) if absent(&error) => return Ok(None),
			Err(error) => return Err(Failure::io("read", path, &error)),
		};
		serde_json::from_slice(&bytes)
			.map(Some)
			.map_err(|error| Self::spoilt(path, away, error))
	}

	fn spoilt(path: &Path, away: &Path, why: impl Display) -> Failure {
		Failure::new(
			Code::InvalidStore,
			format!("{} is damaged: {why}", path.display()),
			format!(
				"move {} out of the store and run the recipe again; a run writes it anew",
				away.display()
			),
		)
	}

	pub fn root(&self) -> &Path {
		&self.root
	}

	pub fn head(&self) -> Result<Option<Head>> {
		let path = self.root.join(HEAD);
		let head: Option<Head> = Self::read(&path, &path)?;
		let misnamed = head
			.iter()
			.flat_map(|head| [Some(&head.revision), head.previous.as_ref()])
			.flatten()
			.find(|revision| !digest::is_hex(revision, REVISION_CHARS));

		if let Some(other) = misnamed {
			let why = format!("`{other}` is not the name of a revision");
			return Err(Self::spoilt(&path, &path, why).measured(other.as_str()));
		}

		Ok(head)
	}

	pub fn folder(&self, revision: &str) -> PathBuf {
		self.root.join(REVISIONS).join(revision)
	}

	pub fn has(&self, revision: &str) -> bool {
		self.folder(revision).join(RECORD).is_file()
	}

	/// What a revision holds. Every path to its files and to its pictures is made of the
	/// names in here, so they are all ones that a run writes.
	pub fn record(&self, revision: &str) -> Result<Revision> {
		let folder = self.folder(revision);
		let path = folder.join(RECORD);
		let record: Revision = Self::read(&path, &folder)?.ok_or_else(|| self.unknown(revision))?;

		if let Some(other) = record.misnamed(revision) {
			let why = format!("no run writes the name `{other}` there");
			return Err(Self::spoilt(&path, &folder, why).measured(other));
		}

		Ok(record)
	}

	// Every folder under `revisions` with the name of a revision and a record in it, oldest
	// first. A revision comes and goes in one rename, so a folder without a record is no
	// half of one. Like anything else there, it is somebody else's. What cannot be
	// looked at may be a record, and then the count would be wrong, so that is a failure.
	fn revisions(&self) -> Result<Vec<PathBuf>> {
		let mut dated = Vec::new();

		for path in listed(&self.root.join(REVISIONS))? {
			if !digest::is_hex(name(&path), REVISION_CHARS) {
				continue;
			}

			let record = path.join(RECORD);

			match fs::metadata(&record) {
				Ok(data) if data.is_file() => dated.push((used(&record, &data)?, path)),
				Ok(_) => {}
				Err(error) if absent(&error) => {}
				// A file with the name of a revision.
				Err(error) if error.kind() == io::ErrorKind::NotADirectory => {}
				Err(error) => return Err(Failure::io("read", &record, &error)),
			}
		}

		dated.sort();
		Ok(dated.into_iter().map(|(_, path)| path).collect())
	}

	/// The names of every revision here, oldest first.
	pub fn known(&self) -> Result<Vec<String>> {
		Ok(self
			.revisions()?
			.iter()
			.filter_map(|path| Some(path.file_name()?.to_str()?.to_owned()))
			.collect())
	}

	fn unknown(&self, revision: &str) -> Failure {
		self.without(format!("no single revision matches `{revision}`"))
	}

	fn without(&self, message: String) -> Failure {
		Failure::new(
			Code::UnknownRevision,
			message,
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
				"move {} out of the store and run the recipe again; the revision is rebuilt",
				self.folder(revision).display()
			),
		)
		.measured(found.unwrap_or_else(|error| error.to_string()))
		.allowed(sha256))
	}

	fn entry(&self, kind: &str, key: &str) -> PathBuf {
		self.root.join(CACHE).join(format!("{kind}-{key}"))
	}

	/// What to say of a cached result that is not what its name promises.
	pub fn damaged(&self, kind: &str, key: &str) -> Failure {
		damaged_at(&self.entry(kind, key))
	}

	pub fn last_run(&self) -> Result<Option<Value>> {
		let path = self.root.join(LAST_RUN);
		Self::read(&path, &path)
	}

	/// What an earlier run left in one of the notes, for the next to hold to the files.
	pub fn noted<T: DeserializeOwned>(&self, note: &str) -> Result<Option<T>> {
		let path = self.root.join(note);
		Self::read(&path, &path)
	}
}

impl Writer<'_> {
	// Under a temporary name first, so that a reader finds all of it or nothing new.
	fn write(&self, path: &Path, bytes: &[u8]) -> Result<()> {
		self.write_with(path, bytes, |_| Ok(()))
	}

	fn write_with(
		&self,
		path: &Path,
		bytes: &[u8],
		finish: impl FnOnce(&File) -> io::Result<()>,
	) -> Result<()> {
		let save = || {
			let mut file = tempfile::Builder::new()
				.prefix(&temporary(WRITE, &self.mark))
				.tempfile_in(&self.root)?;
			file.write_all(bytes)?;
			finish(file.as_file())?;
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

		let target = self.folder(revision);

		if standing(&target)?.is_some() {
			return Err(Failure::new(
				Code::InvalidStore,
				format!(
					"{} is where revision {revision} goes, and it is not one that a run published",
					target.display()
				),
				format!("move {} away and run again", target.display()),
			));
		}

		self.write(
			&stage.path().join(RECORD),
			json!(record).to_string().as_bytes(),
		)?;
		self.make_room(|oldest| self.clear(&self.hide(oldest)?))?;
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

		if payload(&bytes).is_none() {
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

	/// Puts a step result that is published as it is at `to`. It is the cached file itself
	/// under a second name, or a copy where the filesystem has no such thing. Returns its
	/// bytes as they are at `to`, and their digest, which is the one it was stored with.
	pub fn cached_file(
		&self,
		kind: &str,
		key: &str,
		to: &Path,
	) -> Result<Option<(Vec<u8>, String)>> {
		let Some(stored) = self.cached(kind, key)? else {
			return Ok(None);
		};
		let entry = self.entry(kind, key);
		let file = file_of(&entry).ok_or_else(|| damaged_at(&entry))?;

		// A link there would be published as a link, which could lead to anything.
		match standing(&file)? {
			None => return Ok(None),
			Some(data) if data.is_file() => {}
			Some(_) => return Err(damaged_at(&file)),
		}

		fs::hard_link(&file, to)
			.or_else(|_| fs::copy(&file, to).map(drop))
			.map_err(|error| Failure::io("write", to, &error))?;
		// Read from its new place: what is proved is what is published.
		let bytes = read(to)?;
		let found = digest::raw(&bytes);

		if found != stored.as_slice() {
			return Err(damaged_at(&file));
		}

		Ok(Some((bytes, digest::text(&found))))
	}

	/// Keeps a step result that is published as it is. Revisions share the file, so nobody
	/// may write to it: one changed in place would change in all of them. The entry comes
	/// first, and without the file it stands for nothing.
	pub fn cache_file(&self, kind: &str, key: &str, bytes: &[u8]) -> Result<()> {
		let entry = self.entry(kind, key);
		let file = file_of(&entry).ok_or_else(|| damaged_at(&entry))?;

		let there = standing(&file)?;

		// Somebody else's, or what is left of one of ours.
		if let Some(data) = &there
			&& !(data.is_file() && read(&file)? == bytes)
		{
			return Err(damaged_at(&file));
		}

		self.cache(kind, key, &digest::raw(bytes))?;

		if there.is_some() {
			return Ok(());
		}

		self.write_with(&file, bytes, |file| {
			#[cfg(unix)]
			file.set_permissions(Permissions::from_mode(READ_ONLY))?;
			#[cfg(not(unix))]
			let _ = file;
			Ok(())
		})
	}

	// The folder for the pictures of a revision, made as far as it is not there. A link in
	// its place could lead anywhere, so nothing is made or written behind one.
	fn gallery(&self, revision: &str) -> Result<PathBuf> {
		let pictures = self.root.join(PICTURES);
		let folder = pictures.join(revision);

		for path in [&pictures, &folder] {
			match standing(path)? {
				Some(data) if data.is_dir() => {}
				Some(_) => {
					return Err(Failure::new(
						Code::InvalidStore,
						format!(
							"{} is where pictures go, and it is a link or a file",
							path.display()
						),
						format!("move {} away and ask again", path.display()),
					));
				}
				None => {
					fs::create_dir(path).map_err(|error| Failure::io("create", path, &error))?;
				}
			}
		}

		Ok(folder)
	}

	/// Writes a picture of a revision beside the store's revisions, never inside one: a
	/// revision's folder holds only what its recipe published. Drawing needs no lock, and
	/// only this last step takes its turn.
	///
	/// The file is stamped for its place, by which it is known when its revision goes. It
	/// takes the place of a picture that was drawn before, and of nothing else. A revision
	/// can go while it is drawn, and then nothing is written.
	pub fn save_picture(&self, revision: &str, name: &str, png: &[u8]) -> Result<Saved> {
		if !self.has(revision) {
			return Err(self.without(format!(
				"revision `{revision}` went before its picture was written"
			)));
		}

		let file = self.gallery(revision)?.join(name);

		if standing(&file)?.is_some() && !is_drawn(revision, &file)? {
			return Err(Failure::new(
				Code::InvalidStore,
				format!(
					"{} is where this picture goes, and it is not one that a query drew, or it \
					 changed since",
					file.display()
				),
				format!(
					"move {} away and ask again, or give the camera another `name`",
					file.display()
				),
			));
		}

		let stamped = stamp::stamped(png, &place(revision, name));
		self.write(&file, &stamped)?;
		Ok(Saved {
			file,
			bytes: stamped.len(),
		})
	}

	pub fn set_last_run(&self, report: &Value) -> Result<()> {
		self.write(&self.root.join(LAST_RUN), report.to_string().as_bytes())
	}

	pub fn note(&self, note: &str, seen: &impl Serialize) -> Result<()> {
		self.write(&self.root.join(note), json!(seen).to_string().as_bytes())
	}

	/// Takes a revision out of every reader's sight in one step, and says where it is now.
	/// `clear` does the rest: in this run, or in the next if this one dies.
	pub fn hide(&self, revision: &Path) -> Result<PathBuf> {
		let hide = || {
			// Kept from the start: a `TempDir` that is dropped deletes whatever is in it.
			let gone = tempfile::Builder::new()
				.prefix(&temporary(GONE, &self.mark))
				.tempdir_in(&self.root)?
				.keep();
			fs::rename(revision, gone.join(name(revision)))?;
			Ok(gone)
		};
		hide().map_err(|error| Failure::io("remove", revision, &error))
	}

	/// Removes what a run published from a revision that is out of sight, one file after
	/// another. The record goes last, so that it can be told at any moment which those are.
	/// A folder goes only when it is empty. So what somebody put there since the revision
	/// was chosen, or changed, is still there, and goes back to where they put it.
	pub fn clear(&self, gone: &Path) -> Result<()> {
		for hidden in listed(gone)? {
			if let Some(record) = recorded(&hidden)? {
				for path in listed(&hidden)? {
					if is_published(&record, &path)? {
						remove(&path)?;
					}
				}

				remove(&hidden.join(RECORD))?;
			}

			if !is_folder(&hidden)? || !remove_empty(&hidden)? {
				self.put_back(&hidden)?;
			}
		}

		remove_empty(gone)?;
		Ok(())
	}

	// Where something stands in its place by now it stays where it is, and the next run
	// tries again. So does one with a record that would be a revision too many.
	fn put_back(&self, hidden: &Path) -> Result<()> {
		let place = self.folder(name(hidden));
		let fits = digest::is_hex(name(hidden), REVISION_CHARS)
			&& standing(&place)?.is_none()
			&& (!hidden.join(RECORD).exists() || self.revisions()?.len() < REVISIONS_KEPT);

		if fits {
			fs::rename(hidden, &place).map_err(|error| Failure::io("put back", &place, &error))?;
		}

		Ok(())
	}

	/// Drops the oldest revisions until one more fits. Only a run that has a revision ready
	/// to publish comes here, so a failed edit takes none away. `let_go` hides one and clears
	/// it. A test can write to the revision before, between and after the two.
	pub fn make_room(&self, mut let_go: impl FnMut(&Path) -> Result<()>) -> Result<()> {
		loop {
			let leaving = self.leaving()?;

			if leaving.is_empty() {
				return Ok(());
			}

			for revision in leaving {
				let_go(&revision)?;
				self.drop_pictures(name(&revision), remove)?;
			}

			// One whose record somebody changed since it was chosen is there again, so
			// this looks for another.
		}
	}

	// The oldest revisions that have to go before one more fits. The two that `head` names
	// stay, and so does one that is not all as a run published it. When too few are left,
	// the run is refused before any goes.
	fn leaving(&self) -> Result<Vec<PathBuf>> {
		let head = self.head()?;
		let pinned: BTreeSet<_> = head
			.iter()
			.flat_map(|head| [Some(&head.revision), head.previous.as_ref()])
			.flatten()
			.map(|revision| self.folder(revision))
			.collect();
		let revisions = self.revisions()?;
		let wanted = revisions.len() + 1;
		let surplus = wanted.saturating_sub(REVISIONS_KEPT);
		let mut leaving = Vec::new();
		let mut staying = Vec::new();

		for path in revisions {
			if leaving.len() == surplus {
				break;
			}

			if pinned.contains(&path) {
				continue;
			}

			match foreign(&path)? {
				Some(found) => staying.push((path, found)),
				None => leaving.push(path),
			}
		}

		if leaving.len() < surplus {
			return Err(self.full(wanted, &staying));
		}

		Ok(leaving)
	}

	// Whether a revision is there no more. What somebody left in its place is none, but a
	// link may lead to one, even when nothing is there to follow it to now.
	fn is_gone(&self, revision: &str) -> Result<bool> {
		let folder = self.folder(revision);
		Ok(match standing(&folder)? {
			Some(data) => data.is_dir() && standing(&folder.join(RECORD))?.is_none(),
			None => true,
		})
	}

	/// Removes the pictures that queries drew of a revision that is gone, one after another,
	/// and then their folder if nothing else is in it. Whatever no query drew stays where
	/// it is, and so does a folder that held none of it. `take` removes one. A test can write
	/// beside it meanwhile, or die.
	pub fn drop_pictures(
		&self,
		revision: &str,
		mut take: impl FnMut(&Path) -> Result<()>,
	) -> Result<()> {
		let pictures = self.root.join(PICTURES);
		let folder = pictures.join(revision);

		if !self.is_gone(revision)? || !is_folder(&pictures)? || !is_folder(&folder)? {
			return Ok(());
		}

		let mut drew = false;

		for path in listed(&folder)? {
			if is_drawn(revision, &path)? {
				take(&path)?;
				drew = true;
			}
		}

		if drew {
			remove_empty(&folder)?;
		}

		Ok(())
	}

	// Names the oldest revision that would go and the first thing in it that keeps it.
	fn full(&self, wanted: usize, staying: &[(PathBuf, PathBuf)]) -> Failure {
		let next = staying.first().map_or_else(
			|| "name a new folder with `--out`".to_owned(),
			|(revision, found)| {
				format!(
					"move {} out of the store, with anything else of yours in {}, and run \
					 again; or name a new folder with `--out`",
					found.display(),
					revision.display()
				)
			},
		);
		Failure::new(
			Code::LimitExceeded,
			format!(
				"{} has no room for another revision, and too few of those in it can go: the \
				 rest are named by `head`, or hold a file that no run published or that \
				 changed since",
				self.root.display()
			),
			next,
		)
		.measured(wanted)
		.allowed(json!([0, REVISIONS_KEPT]))
	}

	// Drops the least recently used step results above the byte limit.
	fn trim(&self) -> Result<()> {
		let mut cached = Vec::new();

		for path in listed(&self.root.join(CACHE))? {
			if !names_step_result(&path) {
				continue;
			}

			let Some(data) = standing(&path)?.filter(Metadata::is_file) else {
				continue;
			};
			let file = file_of(&path).map_or(Ok(None), |file| standing(&file))?;
			let bytes = data.len() + file.map_or(0, |data| data.len());
			cached.push((used(&path, &data)?, bytes, path));
		}

		cached.sort();
		let mut total: u64 = cached.iter().map(|(_, bytes, _)| bytes).sum();

		for (_, bytes, path) in cached {
			if total <= self.cache_bytes {
				break;
			}

			// What is no step result after all is no part of the cache, so it stays and
			// its bytes do not count. Only what would go is read for that.
			for path in step_result(&path)?.into_iter().flatten() {
				remove(&path)?;
			}

			total -= bytes;
		}

		Ok(())
	}

	/// Removes what interrupted writers left, then the least recently used step results
	/// above the byte limit, then the pictures that queries drew of revisions that are
	/// gone. What neither a run nor a query wrote stays.
	pub fn sweep(&self) -> Result<()> {
		// No other writer is alive while this one holds the lock, so everything
		// temporary with the mark of this store belongs to one that died.
		for path in listed(&self.root)? {
			if !is_temporary(&path, &self.mark) {
				continue;
			}

			if name(&path).starts_with(GONE) {
				if is_folder(&path)? {
					self.clear(&path)?;
				}

				continue;
			}

			let removed = if path.is_dir() {
				fs::remove_dir_all(&path)
			} else {
				fs::remove_file(&path)
			};
			removed.map_err(|error| Failure::io("remove", &path, &error))?;
		}

		self.trim()?;

		// A run that died between the two left the pictures of a revision that it removed.
		let pictures = self.root.join(PICTURES);

		if is_folder(&pictures)? {
			for folder in listed(&pictures)? {
				if digest::is_hex(name(&folder), REVISION_CHARS) {
					self.drop_pictures(name(&folder), remove)?;
				}
			}
		}

		Ok(())
	}
}
