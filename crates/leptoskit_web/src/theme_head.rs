//! The `<head>` fragment a web build writes from `[theme]`, read once and
//! kept until the build writes it again.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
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

/// The fragment at `path`, or `None` when the app declares no theme and the
/// build wrote none.
///
/// Every document a server renders asks for it, so the file is read only when
/// it has changed: `leptoskit dev` rewrites it on a `[theme]` edit without
/// restarting the server.
pub(crate) fn read(path: &Path) -> Option<Arc<str>> {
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
