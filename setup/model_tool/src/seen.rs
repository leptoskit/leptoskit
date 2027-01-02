//! What a store notes about a file whose digest it took. Digests are most of the time of
//! a small edit, so one is taken again only when the file may have changed since.
//!
//! A note spares work and proves nothing by itself. It holds while the same file reports
//! the same size and times, and the time of the last change is one that no program can
//! set back. Where a system has no such time, nothing is noted.
use serde::{Deserialize, Serialize};
use std::{
	fs::Metadata,
	time::{Duration, SystemTime},
};

/// How long a file must have stood unchanged before its times are taken as proof.
const SETTLE: Duration = Duration::from_secs(2);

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
	fn of(data: &Metadata) -> Option<Self> {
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
	fn of(_: &Metadata) -> Option<Self> {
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

/// The digest of a file with what the filesystem said about it then.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Remembered {
	seen: Seen,
	pub identity: String,
}

impl Remembered {
	/// What to remember of a file that was looked at before and after it was read. Nothing
	/// when it moved meanwhile, or changed so lately that it could again without a trace.
	pub fn of(
		[before, after]: [&Metadata; 2],
		now: SystemTime,
		identity: impl Into<String>,
	) -> Option<Self> {
		let seen = Seen::of(before)?;
		let still = Seen::of(after).as_ref() == Some(&seen);
		(still && seen.settled(now)).then(|| Self {
			seen,
			identity: identity.into(),
		})
	}

	/// Whether the file is still the one that was read.
	pub fn is_of(&self, file: &Metadata) -> bool {
		Seen::of(file).as_ref() == Some(&self.seen)
	}
}
