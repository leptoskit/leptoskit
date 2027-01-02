//! Who turns pixels into a texture file. Two encoders, or one encoder at two settings,
//! give different bytes for the same pixels, so the encoder is part of every texture's
//! key. It is named by what it is, never by what it is expected to be.
//!
//! This tool has one of its own, which is what a run uses. The one of KTX-Software stays
//! for whoever asks for it, to hold the two against each other.
use crate::{
	digest,
	failure::{Code, Failure, Result},
	pins,
	texture::ENCODER,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
	env,
	ffi::OsStr,
	fs,
	path::{Path, PathBuf},
	process::Command,
	str::FromStr,
	time::{Duration, SystemTime},
};

/// What a record calls the encoder in this tool.
const DIRECT: &str = "direct";
const LIBKTX: &str = "libktx";
/// Where a system looks for the libraries of a program, before its own folders.
const LIBRARY_PATH: &str = "LD_LIBRARY_PATH";

/// Larger than any encoder, and small enough to read whole.
const MAX_PROGRAM_BYTES: u64 = 256 << 20;
/// How long a file must have stood unchanged before its times are taken as proof.
const SETTLE: Duration = Duration::from_secs(2);

/// The encoder of an evaluation, as every texture key and revision record names it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Codec {
	/// The program, or `direct` for the encoder in this tool.
	pub encoder: String,
	/// What pins its behaviour: `sha256:` and the digest of a program's bytes, or of the
	/// pin that says what the encoder in this tool writes.
	pub identity: String,
}

/// Which encoder a command asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Choice {
	/// The one in this tool.
	#[default]
	Direct,
	/// The `ktx` of KTX-Software, by way of UASTC.
	Libktx,
}

impl Choice {
	/// The word for it on a command line.
	pub fn name(self) -> &'static str {
		match self {
			Self::Direct => DIRECT,
			Self::Libktx => LIBKTX,
		}
	}
}

impl FromStr for Choice {
	type Err = ();

	fn from_str(text: &str) -> std::result::Result<Self, ()> {
		match text {
			DIRECT => Ok(Self::Direct),
			LIBKTX => Ok(Self::Libktx),
			_ => Err(()),
		}
	}
}

/// An encoder that is there and is named.
#[derive(Debug)]
pub struct Encoder {
	pub codec: Codec,
	/// The file that was digested, which is the file that gets started. None for the
	/// encoder in this tool.
	pub program: Option<PathBuf>,
}

pub fn missing() -> Failure {
	Failure::new(
		Code::CodecFailed,
		format!("no `{ENCODER}` is on PATH, so it can neither name a texture nor encode one"),
		format!(
			"install KTX-Software, which this tool is tested with at 4.4.2, and put its \
			 `{ENCODER}` on PATH; or leave `--encoder` out for the encoder in this tool"
		),
	)
}

// The folders beside a program that hold its `libktx`. An unpacked release and a Nix
// profile keep it in `lib`, where a system does not look by itself.
fn library_folders(program: &Path) -> Vec<PathBuf> {
	let holds = |folder: &PathBuf| {
		fs::read_dir(folder).is_ok_and(|files| {
			files
				.flatten()
				.any(|file| file.file_name().to_string_lossy().starts_with("libktx"))
		})
	};
	let real = program.canonicalize().ok();
	let places = [Some(program), real.as_deref()].into_iter().flatten();
	let mut folders: Vec<_> = places
		.filter_map(Path::parent)
		.flat_map(|bin| [".", "../lib", "../lib64"].map(|name| bin.join(name)))
		.filter(holds)
		.collect();
	folders.dedup();
	folders
}

/// A command that starts `program` and finds the `libktx` that came with it. What the
/// caller set comes first, so that it still decides.
pub fn start(program: &Path) -> Command {
	let mut command = Command::new(program);
	let set = env::var_os(LIBRARY_PATH).unwrap_or_default();
	let beside = library_folders(program);

	if !beside.is_empty()
		&& let Ok(folders) = env::join_paths(
			env::split_paths(&set)
				.filter(|folder| !folder.as_os_str().is_empty())
				.chain(beside),
		) {
		command.env(LIBRARY_PATH, folders);
	}

	command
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

impl Encoder {
	/// The encoder in this tool. What it writes for the fixtures is its name, so one that
	/// writes something else is another encoder.
	pub fn direct() -> Self {
		let pin = json!(pins::DIRECT).to_string();
		Self {
			codec: Codec {
				encoder: DIRECT.to_owned(),
				identity: format!("sha256:{}", digest::sha256(pin.as_bytes())),
			},
			program: None,
		}
	}

	/// The encoder that a caller chose, found and named.
	pub fn of(choice: Choice) -> Result<Self> {
		match choice {
			Choice::Direct => Ok(Self::direct()),
			Choice::Libktx => Self::find(),
		}
	}

	/// The program that `PATH` names first.
	pub fn find() -> Result<Self> {
		Self::find_in(&env::var_os("PATH").unwrap_or_default())
	}

	/// The program that a search path names first, pinned by the digest of its bytes.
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
			let encoder = Self {
				codec: named(known.identity.clone()),
				program: Some(path),
			};
			return Ok((encoder, Some(known.clone())));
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
		let encoder = Self {
			codec: named(identity),
			program: Some(path),
		};
		Ok((encoder, remembered))
	}
}
