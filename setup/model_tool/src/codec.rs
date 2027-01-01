//! Who turns pixels into a texture file. Two encoders, or one encoder at two settings,
//! give different bytes for the same pixels, so the encoder is part of every texture's
//! key. It is named by what it is, never by what it is expected to be.
use crate::{
	digest,
	failure::{Code, Failure, Result},
	texture::ENCODER,
};
use serde::{Deserialize, Serialize};
use std::{
	env,
	ffi::OsStr,
	fs,
	path::{Path, PathBuf},
	time::{Duration, SystemTime},
};

/// Larger than any encoder, and small enough to read whole.
const MAX_PROGRAM_BYTES: u64 = 256 << 20;
/// How long a file must have stood unchanged before its times are taken as proof.
const SETTLE: Duration = Duration::from_secs(2);

/// The encoder of an evaluation, as every texture key and revision record names it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Codec {
	/// The program, or the library built into this tool.
	pub encoder: String,
	/// What pins its behaviour: `sha256:` and the digest of a program's bytes, or the
	/// exact version of a built-in library.
	pub identity: String,
}

/// An encoder that is a program on this machine.
#[derive(Debug)]
pub struct Program {
	pub codec: Codec,
	/// The file that was digested, which is the file that gets started.
	pub path: PathBuf,
}

pub fn missing() -> Failure {
	Failure::new(
		Code::CodecFailed,
		format!("no `{ENCODER}` is on PATH, so textures can be neither named nor encoded"),
		format!(
			"install KTX-Software, which this tool is tested with at 4.4.2, and put its \
			 `{ENCODER}` on PATH"
		),
	)
}

#[cfg(unix)]
fn runs(path: &Path) -> bool {
	use std::os::unix::fs::PermissionsExt;
	fs::metadata(path).is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn runs(path: &Path) -> bool {
	path.is_file()
}

/// Everything the filesystem says that changes when a file's bytes do, short of the
/// bytes themselves.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Seen {
	device: u64,
	inode: u64,
	bytes: u64,
	/// Seconds and nanoseconds since 1970, as the file states them.
	modified: [i64; 2],
	/// When the file itself last changed. No program can set this one back.
	changed: [i64; 2],
}

impl Seen {
	#[cfg(unix)]
	#[expect(
		clippy::unnecessary_wraps,
		reason = "the other systems have no change time, and so nothing to return"
	)]
	fn of(data: &fs::Metadata) -> Option<Self> {
		use std::os::unix::fs::MetadataExt;
		Some(Self {
			device: data.dev(),
			inode: data.ino(),
			bytes: data.size(),
			modified: [data.mtime(), data.mtime_nsec()],
			changed: [data.ctime(), data.ctime_nsec()],
		})
	}

	// Without a change time there is nothing that a rewrite could not put back.
	#[cfg(not(unix))]
	fn of(_: &fs::Metadata) -> Option<Self> {
		None
	}

	// Times tick coarsely: a file written twice within one tick shows one time. A file
	// is remembered only once that can no longer be the case.
	fn settled(&self, now: SystemTime) -> bool {
		let [seconds, nanoseconds] = self.changed;
		let (Ok(seconds), Ok(nanoseconds)) = (u64::try_from(seconds), u32::try_from(nanoseconds))
		else {
			return false;
		};
		let changed = SystemTime::UNIX_EPOCH + Duration::new(seconds, nanoseconds);
		now.duration_since(changed).is_ok_and(|age| age >= SETTLE)
	}
}

/// The digest of a program with what the filesystem said about it then. Taking the
/// digest costs more than the smallest edit it names, and while the same file reports
/// the same size and times, its bytes have not changed.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Remembered {
	seen: Seen,
	identity: String,
}

impl Program {
	/// The encoder that `PATH` names first.
	pub fn find() -> Result<Self> {
		Self::find_in(&env::var_os("PATH").unwrap_or_default())
	}

	/// The encoder that a search path names first, pinned by the digest of its bytes.
	/// A version number would not do: two builds can share one, and a wrapper that
	/// changes the options has none.
	pub fn find_in(search: &OsStr) -> Result<Self> {
		Ok(Self::recall_in(search, None, SystemTime::now())?.0)
	}

	/// As `find`, sparing the digest when `remembered` is of the file that is there
	/// now. Also returns what to remember for the next time, if the file has settled.
	pub fn recall(remembered: Option<&Remembered>) -> Result<(Self, Option<Remembered>)> {
		let search = env::var_os("PATH").unwrap_or_default();
		Self::recall_in(&search, remembered, SystemTime::now())
	}

	pub fn recall_in(
		search: &OsStr,
		remembered: Option<&Remembered>,
		now: SystemTime,
	) -> Result<(Self, Option<Remembered>)> {
		let file = format!("{ENCODER}{}", env::consts::EXE_SUFFIX);
		let path = env::split_paths(search)
			.map(|folder| folder.join(&file))
			.find(|candidate| runs(candidate))
			.ok_or_else(missing)?;
		let look = || fs::metadata(&path).map_err(|error| Failure::io("read", &path, &error));
		let data = look()?;
		let length = data.len();

		if length > MAX_PROGRAM_BYTES {
			return Err(Failure::new(
				Code::CodecFailed,
				format!("{} is {length} bytes, too large to name", path.display()),
				format!("put the `{ENCODER}` of KTX-Software first on PATH"),
			)
			.measured(length)
			.allowed(MAX_PROGRAM_BYTES));
		}

		let seen = Seen::of(&data);
		let named = |identity: String| Codec {
			encoder: ENCODER.to_owned(),
			identity,
		};

		if let Some(known) = remembered
			&& seen.as_ref() == Some(&known.seen)
		{
			let codec = named(known.identity.clone());
			return Ok((Self { codec, path }, Some(known.clone())));
		}

		let bytes = fs::read(&path).map_err(|error| Failure::io("read", &path, &error))?;
		let identity = format!("sha256:{}", digest::sha256(&bytes));
		// Only a file that stood still while it was read is the file that was seen.
		let still = Seen::of(&look()?) == seen;
		let remembered = seen
			.filter(|seen| still && seen.settled(now))
			.map(|seen| Remembered {
				seen,
				identity: identity.clone(),
			});
		let codec = named(identity);
		Ok((Self { codec, path }, remembered))
	}
}
