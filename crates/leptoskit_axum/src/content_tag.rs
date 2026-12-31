//! `ETag`s for static files, made from what is in them.
//!
//! A file's date can't tell a browser whether its copy is current. A build
//! that is older than the last one deployed, as after a rollback, has older
//! dates, and "not modified since" would keep the browser on the newer build.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::fs::Metadata;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::time::Duration;
use std::time::SystemTime;

use axum::http::HeaderValue;

use crate::spa_fallback::weak_etag;

/// How long a file has to be left alone before its tag is remembered. Two
/// writes closer together than the file system's clock can tell apart leave
/// the same stamp.
const SETTLED: Duration = Duration::from_secs(2);

/// The names of a release client's functions, at the top of the directory for
/// the app's server alone. No browser is sent them.
const FUNCTION_NAMES: &str = "function-names";

/// What `ServeDir` may answer with for a file: itself, or a copy compressed
/// ahead of time.
const VARIANTS: [&str; 3] = ["", ".br", ".gz"];

/// What the file system says about a file, which changes when the file does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileStamp {
	len: u64,
	modified: Option<SystemTime>,
	/// The inode and when it changed, which copying a file with its date
	/// doesn't keep.
	#[cfg(unix)]
	inode: (u64, i64, i64),
}

impl FileStamp {
	/// The stamp of a regular file.
	pub(crate) fn of(metadata: &Metadata) -> Option<Self> {
		#[cfg(unix)]
		use std::os::unix::fs::MetadataExt as _;

		metadata.is_file().then(|| Self {
			len: metadata.len(),
			modified: metadata.modified().ok(),
			#[cfg(unix)]
			inode: (metadata.ino(), metadata.ctime(), metadata.ctime_nsec()),
		})
	}

	fn is_settled(&self) -> bool {
		self.modified
			.and_then(|modified| modified.elapsed().ok())
			.is_none_or(|age| age > SETTLED)
	}
}

type Stamps = [Option<FileStamp>; VARIANTS.len()];

/// A file's last tag, and the stamps it was made at. Locked while the file is
/// read, so requests that arrive together read it once.
type KnownTag = Arc<tokio::sync::Mutex<Option<(Stamps, HeaderValue)>>>;

/// The tags of the files in a directory. Each file is read when it is first
/// asked for, and again only once it has changed.
#[derive(Clone)]
pub(crate) struct ContentTags {
	dir: Arc<Path>,
	known: Arc<Mutex<HashMap<PathBuf, KnownTag>>>,
}

impl ContentTags {
	pub(crate) fn new(dir: &Path) -> Self {
		Self {
			dir: dir.into(),
			known: Arc::default(),
		}
	}

	/// Whether `ServeDir` would answer `uri_path` with [`FUNCTION_NAMES`].
	/// Case doesn't matter, as on some file systems.
	pub(crate) fn is_private(&self, uri_path: &str) -> bool {
		requested_path(&self.dir, uri_path)
			.as_deref()
			.and_then(|path| path.strip_prefix(&self.dir).ok())
			.is_some_and(|path| path.as_os_str().eq_ignore_ascii_case(FUNCTION_NAMES))
	}

	/// The tag of the file `ServeDir` answers `uri_path` with, or `None` where
	/// there is no such file.
	///
	/// Ask before the file is opened to be sent. If it changes in between, the
	/// old tag goes out with the new contents, and the next request gets them
	/// again. The other way round would keep old contents under the new tag.
	pub(crate) async fn of(&self, uri_path: &str) -> Option<HeaderValue> {
		let mut path = requested_path(&self.dir, uri_path)?;
		let names_directory = uri_path.ends_with('/');
		let (path, stamps) = blocking(move || {
			if names_directory && path.is_dir() {
				path.push("index.html");
			}

			let stamps = stamps(&path)?;
			Some((path, stamps))
		})
		.await?;

		let known = Arc::clone(
			self.known
				.lock()
				.unwrap_or_else(PoisonError::into_inner)
				.entry(path.clone())
				.or_default(),
		);
		let mut known = known.lock().await;

		if let Some((at, tag)) = known.as_ref()
			&& *at == stamps
		{
			return Some(tag.clone());
		}

		let (at, tag) = blocking(move || read_tag(&path)).await?;
		*known = at.map(|stamps| (stamps, tag.clone()));
		Some(tag)
	}
}

async fn blocking<T: Send + 'static>(
	work: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
	tokio::task::spawn_blocking(work).await.ok().flatten()
}

/// Where `ServeDir` looks for a request path, or `None` for one it refuses.
fn requested_path(dir: &Path, uri_path: &str) -> Option<PathBuf> {
	let decoded = percent_decoded(uri_path.trim_start_matches('/'))?;
	let mut path = dir.to_path_buf();

	for component in Path::new(&decoded).components() {
		match component {
			// A name such as `c:` on its own is a drive.
			Component::Normal(name)
				if Path::new(name)
					.components()
					.all(|part| matches!(part, Component::Normal(_))) =>
			{
				path.push(name);
			}
			Component::CurDir => {}
			_ => return None,
		}
	}

	Some(path)
}

/// Decodes `%XX` as `ServeDir` does: anything else after a `%` stays.
fn percent_decoded(text: &str) -> Option<String> {
	let mut decoded = Vec::with_capacity(text.len());
	let mut rest = text.as_bytes();

	while let Some((&byte, after)) = rest.split_first() {
		let escaped = (byte == b'%')
			.then(|| after.split_at_checked(2))
			.flatten()
			.and_then(|(digits, after)| Some((hex_pair(digits)?, after)));
		let (byte, after) = escaped.unwrap_or((byte, after));
		decoded.push(byte);
		rest = after;
	}

	String::from_utf8(decoded).ok()
}

fn hex_pair(digits: &[u8]) -> Option<u8> {
	let &[high, low] = digits else { return None };
	let value = |digit: u8| char::from(digit).to_digit(16);
	u8::try_from(value(high)? * 16 + value(low)?).ok()
}

fn variant(path: &Path, suffix: &str) -> PathBuf {
	let mut name = OsString::from(path);
	name.push(suffix);
	name.into()
}

/// The stamps of a file and its compressed copies, if there is such a file.
fn stamps(path: &Path) -> Option<Stamps> {
	let stamps = VARIANTS.map(|suffix| {
		std::fs::metadata(variant(path, suffix))
			.ok()
			.and_then(|metadata| FileStamp::of(&metadata))
	});
	stamps[0].is_some().then_some(stamps)
}

/// Makes a file's tag from what is in it and its compressed copies. One weak
/// tag stands for the file however it is compressed, on disk or on its way
/// out. The stamps are there when the tag can be remembered: the files were
/// settled, and stayed the same while they were read.
fn read_tag(path: &Path) -> Option<(Option<Stamps>, HeaderValue)> {
	let before = stamps(path)?;
	let settled = before.iter().flatten().all(FileStamp::is_settled);
	let mut digests = String::new();

	for (suffix, stamp) in VARIANTS.iter().zip(&before) {
		digests.push_str(suffix);

		if stamp.is_some() {
			let file = File::open(variant(path, suffix)).ok()?;
			digests.push_str(&leptoskit_codepush::hash_reader(file).ok()?);
		}
	}

	let unchanged = settled && stamps(path) == Some(before);
	Some((unchanged.then_some(before), weak_etag(digests.as_bytes())))
}

#[cfg(test)]
mod tests {
	use super::*;

	struct Site(PathBuf);

	impl Site {
		fn new(name: &str) -> Self {
			let dir = std::env::temp_dir()
				.join(format!("leptoskit-axum-tags-{name}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&dir);
			std::fs::create_dir_all(&dir).unwrap();
			Self(dir)
		}

		/// Writes a file that was last changed `age` ago.
		fn write(&self, name: &str, contents: &str, age: Duration) {
			let path = self.0.join(name);
			std::fs::write(&path, contents).unwrap();
			File::options()
				.write(true)
				.open(path)
				.unwrap()
				.set_modified(SystemTime::now() - age)
				.unwrap();
		}
	}

	impl Drop for Site {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	const DAY: Duration = Duration::from_hours(24);

	impl ContentTags {
		async fn remembered(&self, path: &Path) -> Option<HeaderValue> {
			let known = self.known.lock().unwrap().get(path).cloned()?;
			let known = known.lock().await;
			known.as_ref().map(|(_, tag)| tag.clone())
		}
	}

	#[tokio::test]
	async fn an_unchanged_file_is_read_once() {
		let site = Site::new("once");
		site.write("app.js", "one", DAY);
		let tags = ContentTags::new(&site.0);
		let path = site.0.join("app.js");
		let tag = tags.of("/app.js").await.unwrap();
		assert_eq!(tags.remembered(&path).await, Some(tag));

		// A tag no contents have, so reading the file again would show.
		let planted = HeaderValue::from_static("W/\"planted\"");
		let at = stamps(&path).unwrap();
		let known = Arc::clone(&tags.known.lock().unwrap()[&path]);
		*known.lock().await = Some((at, planted.clone()));
		assert_eq!(tags.of("/app.js").await, Some(planted));
	}

	#[tokio::test]
	async fn a_file_written_a_moment_ago_is_not_remembered() {
		let site = Site::new("moment");
		site.write("app.js", "one", Duration::ZERO);
		let tags = ContentTags::new(&site.0);
		let first = tags.of("/app.js").await.unwrap();
		assert_eq!(tags.remembered(&site.0.join("app.js")).await, None);

		site.write("app.js", "two", Duration::ZERO);
		assert_ne!(tags.of("/app.js").await, Some(first));
	}

	/// What `cp -p` and builds with fixed dates leave: another file of the same
	/// length and date.
	#[cfg(unix)]
	#[tokio::test]
	async fn a_change_that_keeps_the_length_and_the_date_is_seen() {
		let site = Site::new("same-date");
		site.write("app.js", "one", DAY);
		let path = site.0.join("app.js");
		let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
		let tags = ContentTags::new(&site.0);
		let first = tags.of("/app.js").await.unwrap();

		std::fs::write(site.0.join("next"), "two").unwrap();
		File::options()
			.write(true)
			.open(site.0.join("next"))
			.unwrap()
			.set_modified(modified)
			.unwrap();
		std::fs::rename(site.0.join("next"), &path).unwrap();

		assert_ne!(tags.of("/app.js").await, Some(first));
	}

	#[test]
	fn paths_are_found_where_serve_dir_finds_them() {
		let find = |path: &str| requested_path(Path::new("site"), path);
		assert_eq!(find("/pkg/app.js"), Some("site/pkg/app.js".into()));
		assert_eq!(find("//pkg/./app.js"), Some("site/pkg/app.js".into()));
		assert_eq!(find("/a%20b%C3%A9.js"), Some("site/a bé.js".into()));
		assert_eq!(find("/100%.js"), Some("site/100%.js".into()));
		assert_eq!(find("/%zz%4"), Some("site/%zz%4".into()));
		assert_eq!(find("/%+1"), Some("site/%+1".into()));

		assert_eq!(find("/../secret"), None);
		assert_eq!(find("/%2e%2e/secret"), None);
		assert_eq!(find("/%FF"), None);
	}
}
