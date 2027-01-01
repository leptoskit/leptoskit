//! The folder a recipe evaluates into. Revisions are immutable folders named by what
//! produced them, `head.json` names the current one, and `cache` holds step results.
//! Every write lands under a temporary name first, so a reader never sees half of one.
use crate::failure::{Code, Failure, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
	collections::BTreeSet,
	fs::{self, File},
	io::Write,
	path::{Path, PathBuf},
	time::SystemTime,
};
use tempfile::{NamedTempFile, TempDir};

pub const RECORD: &str = "revision.json";
const HEAD: &str = "head.json";
const LAST_RUN: &str = "last-run.json";
const REVISIONS: &str = "revisions";
const CACHE: &str = "cache";
/// Step results beyond this are dropped, least recently used first.
pub const CACHE_BYTES: u64 = 256 << 20;
/// Older revisions are dropped. The current and previous ones always stay.
pub const REVISIONS_KEPT: usize = 16;

pub struct Store {
	root: PathBuf,
	pub cache_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Head {
	pub revision: String,
	/// What `head` named before the last evaluation that changed it.
	pub previous: Option<String>,
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
	let folder = path.parent().unwrap_or(Path::new("."));
	let save = || {
		let mut file = NamedTempFile::new_in(folder)?;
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

fn entries(folder: &Path) -> Result<Vec<(SystemTime, u64, PathBuf)>> {
	let list = || {
		let mut found = Vec::new();

		for entry in fs::read_dir(folder)? {
			let path = entry?.path();
			let marker = if path.is_dir() {
				path.join(RECORD)
			} else {
				path.clone()
			};
			let data = fs::metadata(marker)?;
			found.push((data.modified()?, data.len(), path));
		}

		found.sort();
		Ok(found)
	};
	list().map_err(|error| Failure::io("list", folder, &error))
}

impl Store {
	/// Opens the folder for evaluation, creating it when it is new.
	pub fn create(root: &Path) -> Result<Self> {
		for folder in [REVISIONS, CACHE] {
			let path = root.join(folder);
			fs::create_dir_all(&path).map_err(|error| Failure::io("create", &path, &error))?;
		}

		Ok(Self {
			root: root.to_owned(),
			cache_bytes: CACHE_BYTES,
		})
	}

	/// Opens a folder that an evaluation has written before.
	pub fn open(root: &Path) -> Result<Self> {
		if !root.join(REVISIONS).is_dir() {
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

	fn read<T: DeserializeOwned>(&self, path: &Path) -> Result<Option<T>> {
		let bytes = match fs::read(path) {
			Ok(bytes) => bytes,
			Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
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

	pub fn head(&self) -> Result<Option<Head>> {
		self.read(&self.root.join(HEAD))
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
		write(&self.root.join(HEAD), json!(head).to_string().as_bytes())?;
		Ok(head)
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

	fn unknown(&self, revision: &str) -> Failure {
		let known: Vec<_> = entries(&self.root.join(REVISIONS))
			.unwrap_or_default()
			.into_iter()
			.filter_map(|(_, _, path)| Some(path.file_name()?.to_string_lossy().into_owned()))
			.collect();
		Failure::new(
			Code::UnknownRevision,
			format!("no single revision matches `{revision}`"),
			"leave `--revision` out for the current one, or name one of the allowed",
		)
		.allowed(known)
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
		let matches: Vec<_> = entries(&self.root.join(REVISIONS))?
			.into_iter()
			.filter_map(|(_, _, path)| Some(path.file_name()?.to_str()?.to_owned()))
			.filter(|name| !wanted.is_empty() && name.starts_with(wanted))
			.collect();

		match matches.as_slice() {
			[only] => Ok(only.clone()),
			_ => Err(self.unknown(wanted)),
		}
	}

	/// A private folder on the same filesystem, so that publishing is one rename.
	pub fn stage(&self) -> Result<TempDir> {
		TempDir::with_prefix_in("stage-", &self.root)
			.map_err(|error| Failure::io("stage in", &self.root, &error))
	}

	/// Makes a staged folder the immutable revision. `head` does not move here.
	pub fn publish(&self, stage: TempDir, revision: &str, record: &impl Serialize) -> Result<()> {
		write(
			&stage.path().join(RECORD),
			json!(record).to_string().as_bytes(),
		)?;
		let target = self.folder(revision);
		let staged = stage.keep();
		fs::rename(&staged, &target).map_err(|error| Failure::io("publish", &target, &error))
	}

	fn entry(&self, kind: &str, key: &str) -> PathBuf {
		self.root.join(CACHE).join(format!("{kind}-{key}"))
	}

	pub fn cached(&self, kind: &str, key: &str) -> Result<Option<Vec<u8>>> {
		let path = self.entry(kind, key);

		match fs::read(&path) {
			Ok(bytes) => touch(&path).map(|()| Some(bytes)),
			Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
			Err(error) => Err(Failure::io("read", &path, &error)),
		}
	}

	pub fn cache(&self, kind: &str, key: &str, bytes: &[u8]) -> Result<()> {
		write(&self.entry(kind, key), bytes)
	}

	pub fn damaged(&self, kind: &str, key: &str) -> Failure {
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

	pub fn set_last_run(&self, report: &Value) -> Result<()> {
		write(&self.root.join(LAST_RUN), report.to_string().as_bytes())
	}

	/// Drops the least recently used step results above the byte limit and the oldest
	/// revisions above the count, never one that `head` names.
	pub fn sweep(&self) -> Result<()> {
		let remove = |path: &Path| {
			let gone = if path.is_dir() {
				fs::remove_dir_all(path)
			} else {
				fs::remove_file(path)
			};
			gone.map_err(|error| Failure::io("remove", path, &error))
		};
		let cached = entries(&self.root.join(CACHE))?;
		let mut total: u64 = cached.iter().map(|(_, bytes, _)| bytes).sum();

		for (_, bytes, path) in cached {
			if total <= self.cache_bytes {
				break;
			}

			remove(&path)?;
			total -= bytes;
		}

		let head = self.head()?;
		let pinned: BTreeSet<_> = head
			.iter()
			.flat_map(|head| [Some(&head.revision), head.previous.as_ref()])
			.flatten()
			.map(|revision| self.folder(revision))
			.collect();
		let revisions = entries(&self.root.join(REVISIONS))?;
		let surplus = revisions.len().saturating_sub(REVISIONS_KEPT);

		for (_, _, path) in revisions.into_iter().take(surplus) {
			if !pinned.contains(&path) {
				remove(&path)?;
			}
		}

		Ok(())
	}
}
