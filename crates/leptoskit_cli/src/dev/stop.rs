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
	use std::os::unix::process::ExitStatusExt as _;
	use std::path::Path;
	use std::process::Child;
	use std::process::ChildStdin;
	use std::process::Command;
	use std::process::ExitStatus;
	use std::process::Stdio;
	use std::time::Duration;
	use std::time::Instant;

	use super::named_under;
	use super::terminate_named;

	/// How long a private root waits for a descendant to start or stop.
	const BOUND: Duration = Duration::from_secs(10);

	/// Set in the re-executed test binary that runs
	/// [`only_the_named_programs_under_the_root_are_stopped`] alone.
	const INNER: &str = "LEPTOSKIT_STOP_TEST_INNER";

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

	/// The descendants one private root starts: a `sleep` whose name the test
	/// stops, and a `cat` that blocks on its piped stdin so it runs on.
	struct Descendants {
		sleep: Child,
		cat: Child,
		/// Kept open so `cat` sees no end of input until the test ends.
		_hold: ChildStdin,
	}

	impl Descendants {
		fn start() -> Self {
			let sleep = ["/bin/sleep", "/usr/bin/sleep"]
				.into_iter()
				.find(|path| Path::new(path).is_file())
				.expect("a sleep binary");
			let mut cat = Command::new("cat")
				.stdin(Stdio::piped())
				.stdout(Stdio::null())
				.stderr(Stdio::null())
				.spawn()
				.expect("an unmatched descendant");
			let hold = cat.stdin.take().expect("piped stdin");

			Self {
				sleep: Command::new(sleep)
					.arg("60")
					.stdin(Stdio::null())
					.stdout(Stdio::null())
					.stderr(Stdio::null())
					.spawn()
					.expect("a matched descendant"),
				cat,
				_hold: hold,
			}
		}
	}

	impl Drop for Descendants {
		fn drop(&mut self) {
			// `kill` and `wait` are no-ops for a child that already exited.
			for child in [&mut self.sleep, &mut self.cat] {
				let _ = child.kill();
				let _ = child.wait();
			}
		}
	}

	/// Waits until `ps` reports `name` at `pid`. A process that has forked but
	/// not exec'd yet still runs the old program, so its name is why a pid file
	/// alone never proved a descendant was ready.
	fn ready(pid: u32, name: &str) {
		let deadline = Instant::now() + BOUND;

		loop {
			let output = Command::new("ps")
				.args(["-p", &pid.to_string(), "-o", "comm="])
				.output()
				.expect("ps");
			let output = String::from_utf8_lossy(&output.stdout);
			let program = Path::new(output.trim())
				.file_name()
				.and_then(|name| name.to_str())
				.unwrap_or("");

			if program == name {
				return;
			}

			assert!(
				Instant::now() < deadline,
				"pid {pid} never became {name}: {program:?}"
			);
			std::thread::sleep(Duration::from_millis(10));
		}
	}

	/// Waits for `child` to stop, without blocking past [`BOUND`].
	fn stopped(child: &mut Child) -> ExitStatus {
		let deadline = Instant::now() + BOUND;

		loop {
			if let Some(status) = child.try_wait().expect("the descendant's status") {
				return status;
			}

			assert!(
				Instant::now() < deadline,
				"the matched descendant never stopped"
			);
			std::thread::sleep(Duration::from_millis(20));
		}
	}

	/// Runs with only this test and its descendants below its own pid.
	fn below_private_root() {
		let mut descendants = Descendants::start();
		let sleep = descendants.sleep.id();
		let cat = descendants.cat.id();
		ready(sleep, "sleep");
		ready(cat, "cat");

		terminate_named(std::process::id(), &["sleep"]);

		let status = stopped(&mut descendants.sleep);
		assert_eq!(
			status.signal(),
			Some(rustix::process::Signal::TERM.as_raw()),
			"the matched descendant was not stopped by SIGTERM"
		);
		assert!(
			descendants.cat.try_wait().unwrap().is_none(),
			"the unmatched descendant runs on"
		);
	}

	/// Checks the body below in a re-executed test binary: its only test owns
	/// every process `terminate_named` can reach, so the matched descendant is
	/// never another test's. Its output count proves the test ran.
	#[test]
	fn only_the_named_programs_under_the_root_are_stopped() {
		if std::env::var_os(INNER).is_some() {
			below_private_root();

			return;
		}

		let module = module_path!().split_once("::").map_or("", |(_, rest)| rest);
		let filter = format!("{module}::only_the_named_programs_under_the_root_are_stopped");
		let output = Command::new(std::env::current_exe().expect("the test executable"))
			.args(["--exact", &filter, "--test-threads=1"])
			.env(INNER, "1")
			.output()
			.expect("the test executable runs");
		let stdout = String::from_utf8_lossy(&output.stdout);
		let stderr = String::from_utf8_lossy(&output.stderr);

		assert!(
			output.status.success() && stdout.contains("1 passed;"),
			"`{filter}` did not pass:\n{stdout}\n{stderr}"
		);
	}
}
