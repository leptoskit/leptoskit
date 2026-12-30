//! The `<head>` fragment a web build writes from `[theme]`, read once and
//! kept until the build writes it again.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(any(not(debug_assertions), all(test, not(target_arch = "wasm32"))))]
use std::sync::OnceLock;
use std::time::SystemTime;

use crate::sync::Mutex;

/// A fragment as last read, with the file's time and size to tell whether it
/// has been written since.
struct Read {
	written: Option<SystemTime>,
	len: u64,
	html: Arc<str>,
}

static READ: Mutex<BTreeMap<PathBuf, Read>> = Mutex::new(BTreeMap::new());

/// Lock-free single-slot primary cache (with a read-once fallback map for
/// processes serving multiple distinct theme-head paths) used in release
/// builds unless hot-reload is explicitly enabled.
#[cfg(any(not(debug_assertions), all(test, not(target_arch = "wasm32"))))]
struct StaticCache {
	primary: OnceLock<(PathBuf, Option<Arc<str>>)>,
	extra: Mutex<BTreeMap<PathBuf, Option<Arc<str>>>>,
}

#[cfg(any(not(debug_assertions), all(test, not(target_arch = "wasm32"))))]
impl StaticCache {
	const fn new() -> Self {
		Self {
			primary: OnceLock::new(),
			extra: Mutex::new(BTreeMap::new()),
		}
	}

	fn read(&self, path: &Path) -> Option<Arc<str>> {
		let (cached_path, cached_html) = self
			.primary
			.get_or_init(|| (path.to_owned(), read_file(path)));

		if cached_path == path {
			return cached_html.clone();
		}

		if let Some(cached) = self.extra.lock().get(path) {
			return cached.clone();
		}

		let html = read_file(path);
		self.extra.lock().insert(path.to_owned(), html.clone());
		html
	}
}

#[cfg(any(not(debug_assertions), all(test, not(target_arch = "wasm32"))))]
fn read_file(path: &Path) -> Option<Arc<str>> {
	std::fs::read_to_string(path).ok().map(Arc::from)
}

#[cfg(not(debug_assertions))]
static STATIC_CACHE: StaticCache = StaticCache::new();

#[cfg(not(debug_assertions))]
fn hot_reload_enabled() -> bool {
	static ENABLED: OnceLock<bool> = OnceLock::new();
	*ENABLED.get_or_init(|| {
		std::env::var("LEPTOSKIT_THEME_HEAD_RELOAD")
			.is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
			|| std::env::var("LEPTOSKIT_ENV")
				.or_else(|_| std::env::var("LEPTOS_ENV"))
				.is_ok_and(|v| v.eq_ignore_ascii_case("dev"))
	})
}

/// The fragment at `path`, or `None` when the app declares no theme and the
/// build wrote none.
///
/// In release builds (unless `LEPTOSKIT_ENV=DEV`, `LEPTOS_ENV=DEV`, or
/// `LEPTOSKIT_THEME_HEAD_RELOAD=1` is set), the resolved fragment is cached
/// once in a [`std::sync::OnceLock`] so requests avoid per-request filesystem
/// `metadata` syscalls and global mutex contention on Tokio workers. In debug
/// builds and tests, the file is checked on change so `leptoskit dev` can
/// rewrite it on a `[theme]` edit without restarting the server.
pub(crate) fn read(path: &Path) -> Option<Arc<str>> {
	#[cfg(not(debug_assertions))]
	if !hot_reload_enabled() {
		return STATIC_CACHE.read(path);
	}

	read_hot_reload(path)
}

fn read_hot_reload(path: &Path) -> Option<Arc<str>> {
	let metadata = std::fs::metadata(path).ok()?;
	let written = metadata.modified().ok();
	let len = metadata.len();

	if let Some(read) = READ.lock().get(path)
		&& read.written == written
		&& read.len == len
	{
		return Some(Arc::clone(&read.html));
	}

	let html: Arc<str> = std::fs::read_to_string(path).ok()?.into();
	let read = Read {
		written,
		len,
		html: Arc::clone(&html),
	};
	READ.lock().insert(path.to_owned(), read);

	Some(html)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
	use super::*;

	struct TempDir(PathBuf);

	impl TempDir {
		fn new(name: &str) -> Self {
			let path = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
			std::fs::create_dir_all(&path).expect("create temp dir");
			Self(path)
		}
	}

	impl Drop for TempDir {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	#[test]
	fn static_cache_reads_once_without_restatting_primary_or_extra_paths() {
		let dir = TempDir::new("leptoskit-theme-head-static-cache");
		let primary = dir.0.join("primary.html");
		let secondary = dir.0.join("secondary.html");
		let missing = dir.0.join("missing.html");

		std::fs::write(&primary, "<style>:root{--a:1;}</style>").unwrap();
		std::fs::write(&secondary, "<style>:root{--b:2;}</style>").unwrap();

		let cache = StaticCache::new();
		let first = cache.read(&primary).expect("primary fragment");
		assert_eq!(&*first, "<style>:root{--a:1;}</style>");

		// Subsequent reads reuse the cached Arc even if the file changes or disappears.
		std::fs::write(&primary, "<style>:root{--a:999;}</style>").unwrap();
		let second = cache.read(&primary).expect("cached primary");
		assert!(Arc::ptr_eq(&first, &second));

		std::fs::remove_file(&primary).unwrap();
		let third = cache.read(&primary).expect("still cached after remove");
		assert!(Arc::ptr_eq(&first, &third));

		// Distinct secondary and missing paths are also cached without re-reading.
		let sec1 = cache.read(&secondary).expect("secondary fragment");
		std::fs::remove_file(&secondary).unwrap();
		let sec2 = cache.read(&secondary).expect("cached secondary");
		assert!(Arc::ptr_eq(&sec1, &sec2));

		assert!(cache.read(&missing).is_none());
		std::fs::write(&missing, "<style>:root{--c:3;}</style>").unwrap();
		assert!(cache.read(&missing).is_none());
	}
}
