//! `leptoskit dev` asked to stop, by Ctrl-C or `SIGTERM`, while it builds.
//!
//! The rebuild loop hears the request as soon as it waits for changes, but
//! startup runs first: the first build, then the phone guests, each a cargo
//! build that can take minutes. So [`request`] stops the cargo and rustc
//! already running under `dev`, and startup checks [`requested`] between its
//! steps instead of starting the next build.

use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

/// The programs a build runs that [`request`] stops. A build script or
/// linker they started ends with them.
#[cfg(unix)]
const BUILDS: [&str; 2] = ["cargo", "rustc"];

static REQUESTED: AtomicBool = AtomicBool::new(false);

/// Whether `dev` was asked to stop.
pub(super) fn requested() -> bool {
	REQUESTED.load(Ordering::SeqCst)
}

/// Notes that `dev` was asked to stop, and stops the builds running under it.
/// The app server and services aren't touched: `dev` stops them in order as
/// it exits.
pub(super) fn request() {
	REQUESTED.store(true, Ordering::SeqCst);
	#[cfg(unix)]
	terminate_named(std::process::id(), &BUILDS);
}

/// Sends `SIGTERM` to each process under `root`, at any depth, whose
/// program is one of `names`. Without `ps`, it does nothing.
#[cfg(unix)]
fn terminate_named(root: u32, names: &[&str]) {
	let Ok(output) = std::process::Command::new("ps")
		.args(["-A", "-o", "pid=,ppid=,comm="])
		.output()
	else {
		return;
	};

	for pid in named_under(root, &String::from_utf8_lossy(&output.stdout), names) {
		if let Some(pid) = i32::try_from(pid)
			.ok()
			.and_then(rustix::process::Pid::from_raw)
		{
			let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
		}
	}
}

/// The processes under `root`, at any depth, whose program is one of
/// `names`, from `ps -o pid=,ppid=,comm=` output. `comm` is a full path on
/// macOS and a bare name on Linux, so only its last component is compared.
#[cfg(unix)]
fn named_under(root: u32, table: &str, names: &[&str]) -> Vec<u32> {
	let rows: Vec<(u32, u32, &str)> = table
		.lines()
		.filter_map(|line| {
			let (pid, rest) = line.trim_start().split_once(char::is_whitespace)?;
			let (parent, program) = rest.trim_start().split_once(char::is_whitespace)?;
			Some((pid.parse().ok()?, parent.parse().ok()?, program.trim()))
		})
		.collect();
	let mut under = vec![root];
	let mut found = Vec::new();
	let mut index = 0;

	while let Some(&parent) = under.get(index) {
		index += 1;

		for &(pid, _, program) in rows.iter().filter(|(_, ppid, _)| *ppid == parent) {
			if under.contains(&pid) {
				continue;
			}

			under.push(pid);
			let name = std::path::Path::new(program)
				.file_name()
				.and_then(|name| name.to_str())
				.unwrap_or(program);

			if names.contains(&name) {
				found.push(pid);
			}
		}
	}

	found
}

#[cfg(all(test, unix))]
mod tests {
	use super::named_under;
	use super::terminate_named;

	#[test]
	fn the_builds_under_dev_are_found_at_any_depth() {
		let table = "\
			    1     0 init
			  100     1 leptoskit
			  101   100 cargo
			  102   101 rustc
			  103   102 cc
			  104   100 notes
			  105   100 /Users/me/.rustup/toolchains/nightly/bin/cargo
			  200     1 cargo
			  201   200 rustc
		";

		assert_eq!(
			named_under(100, table, &["cargo", "rustc"]),
			[101, 105, 102]
		);
		assert_eq!(named_under(104, table, &["cargo", "rustc"]), [] as [u32; 0]);
	}

	#[test]
	fn only_the_named_programs_under_the_root_are_stopped() {
		let directory = tempfile::tempdir().unwrap();
		let sleep = ["/bin/sleep", "/usr/bin/sleep"]
			.into_iter()
			.find(|path| std::path::Path::new(path).is_file())
			.expect("a sleep binary");
		// A name nothing else in this test process runs.
		let named = directory.path().join("lkstopbuild");
		std::fs::copy(sleep, &named).unwrap();
		let mut build = std::process::Command::new(&named)
			.arg("60")
			.spawn()
			.unwrap();
		let mut other = std::process::Command::new(sleep).arg("60").spawn().unwrap();
		let started = std::time::Instant::now();

		// `ps` may not list a process the moment it starts.
		let status = loop {
			terminate_named(std::process::id(), &["lkstopbuild"]);

			if let Some(status) = build.try_wait().unwrap() {
				break status;
			}

			assert!(
				started.elapsed() < std::time::Duration::from_secs(10),
				"the named process never stopped"
			);
			std::thread::sleep(std::time::Duration::from_millis(50));
		};

		assert!(!status.success());
		assert!(other.try_wait().unwrap().is_none(), "the other one runs on");
		other.kill().unwrap();
		other.wait().unwrap();
	}
}
