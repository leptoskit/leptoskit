//! Keep generated registrants and platform inputs stable through native builds.

use std::fs::File;
use std::fs::OpenOptions;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use fs4::FileExt;

/// The native build lock of one application, released when the guard drops
/// rather than when the last inherited descriptor closes.
#[derive(Debug)]
pub(super) struct BuildLock {
	file: File,
}

impl Drop for BuildLock {
	fn drop(&mut self) {
		// On Unix, `flock` belongs to the open file description. A child forked
		// by a concurrent spawn shares it until it execs or exits, so closing
		// the file alone can leave the lock held for a moment longer.
		let _ = FileExt::unlock(&self.file);
	}
}

pub(super) fn acquire(root: &Path) -> Result<BuildLock> {
	let directory = root
		.canonicalize()
		.context("canonicalize native application directory")?
		.join(".leptoskit");
	std::fs::create_dir_all(&directory).context("create native output directory")?;
	let file = OpenOptions::new()
		.create(true)
		.truncate(false)
		.read(true)
		.write(true)
		.open(directory.join("native.lock"))
		.context("open native application build lock")?;

	match FileExt::try_lock(&file) {
		Ok(()) => {}
		Err(fs4::TryLockError::WouldBlock) => {
			anyhow::bail!(
				"another native prepare or build is running for this application; wait for it to \
				 finish"
			)
		}
		Err(fs4::TryLockError::Error(error)) => {
			return Err(error).context("lock native application build");
		}
	}

	// Retain the lock through platform bundling. Never unlink the file: a
	// waiter could otherwise hold a different inode and bypass mutual exclusion.
	Ok(BuildLock { file })
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn competing_builds_fail_and_release_allows_retry() {
		let app = tempfile::tempdir().unwrap();
		let other_app = tempfile::tempdir().unwrap();
		let guard = acquire(app.path()).unwrap();
		let error = acquire(app.path()).unwrap_err();
		assert!(
			error
				.to_string()
				.contains("another native prepare or build")
		);
		let _independent = acquire(other_app.path()).unwrap();
		drop(guard);

		let _retry = acquire(app.path()).unwrap();
	}

	/// A child forked while the lock is held shares its open file description
	/// until it execs, as this second descriptor does.
	#[cfg(unix)]
	#[test]
	fn a_dropped_lock_is_free_while_a_child_still_shares_it() {
		let app = tempfile::tempdir().unwrap();
		let guard = acquire(app.path()).unwrap();
		let shared = guard.file.try_clone().unwrap();
		drop(guard);

		let _retry = acquire(app.path()).unwrap();
		drop(shared);
	}

	#[test]
	fn separate_process_cannot_acquire_an_active_build_lock() {
		const APP_PATH: &str = "LEPTOSKIT_TEST_NATIVE_LOCK_APP";

		if let Some(path) = std::env::var_os(APP_PATH) {
			assert!(
				acquire(Path::new(&path))
					.unwrap_err()
					.to_string()
					.contains("another native prepare or build")
			);

			return;
		}

		let app = tempfile::tempdir().unwrap();
		let _guard = acquire(app.path()).unwrap();
		let output = std::process::Command::new(std::env::current_exe().unwrap())
			.args([
				"--exact",
				"native::lock::tests::separate_process_cannot_acquire_an_active_build_lock",
			])
			.env(APP_PATH, app.path())
			.output()
			.unwrap();

		assert!(
			output.status.success(),
			"{}",
			String::from_utf8_lossy(&output.stdout)
		);
	}

	#[cfg(any(unix, windows))]
	#[test]
	fn directory_aliases_contend_for_the_same_lock() {
		let directory = tempfile::tempdir().unwrap();
		let app = directory.path().join("app");
		let alias = directory.path().join("alias");
		std::fs::create_dir(&app).unwrap();
		directory_alias(&app, &alias);
		let guard = acquire(&app).unwrap();
		assert!(acquire(&alias).is_err());

		drop(guard);
		let _retry = acquire(&alias).unwrap();
	}

	/// A directory alias: a symlink on Unix, a junction (which needs no
	/// privilege) on Windows.
	fn directory_alias(target: &Path, alias: &Path) {
		#[cfg(unix)]
		std::os::unix::fs::symlink(target, alias).unwrap();
		#[cfg(windows)]
		assert!(
			std::process::Command::new("cmd")
				.args(["/C", "mklink", "/J"])
				.arg(alias)
				.arg(target)
				.status()
				.unwrap()
				.success()
		);
	}
}
