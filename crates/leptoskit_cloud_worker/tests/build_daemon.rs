//! Builds that run in a container apart from the worker: `serve-builds` on
//! one side of a socket, and `build-app --daemon` on the other.
//!
//! Both are the worker's own binary. `rootlesskit`, which runs `BuildKit`,
//! and `buildctl` are stood in for by scripts.

#![cfg(target_os = "linux")]

use std::io::BufRead as _;
use std::io::BufReader;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

const WORKER: &str = env!("CARGO_BIN_EXE_leptoskit-cloud-worker");

/// Stands in for `rootlesskit buildkitd --config <toml> --addr unix://<path>`.
/// It leaves a process in a session of its own, as a build's step can, and
/// refuses state that holds a file named `broken`.
const ROOTLESSKIT: &str = r#"#!/bin/sh
while [ $# -gt 0 ]; do
	case "$1" in
	--config) config=$2; shift 2 ;;
	--addr) socket=${2#unix://}; shift 2 ;;
	*) shift ;;
	esac
done
root=$(sed -n 's/^root = "\(.*\)"$/\1/p' "$config")
[ ! -e "$root/broken" ] || exit 1
echo started >>"$root/log"
trap 'echo stopped >>"$root/log"; exit 0' TERM
setsid sh -c 'echo $$ >"$1"; exec sleep 600' sh "$root/left" >/dev/null 2>&1 &
: >"$socket"
while :; do sleep 0.05; done
"#;

/// Stands in for `buildctl debug workers` and `buildctl build`.
const BUILDCTL: &str = r#"#!/bin/sh
if [ "$1" = --addr ]; then
	[ -e "${2#unix://}" ]
	exit
fi
while [ $# -gt 0 ]; do
	case "$1" in
	--metadata-file) meta=$2; shift 2 ;;
	*) shift ;;
	esac
done
[ -e "${BUILDKIT_HOST#unix://}" ] || { echo "no daemon at $BUILDKIT_HOST"; exit 1; }
printf '{"containerimage.digest":"sha256:%064d"}' 7 >"$meta"
"#;

struct Fixture {
	directory: tempfile::TempDir,
	serving: Child,
}

impl Drop for Fixture {
	fn drop(&mut self) {
		// Told to stop, it first ends the daemon of a build that has gone.
		let _ = Command::new("kill")
			.arg(self.serving.id().to_string())
			.status();
		let stopped = self.serving.wait().unwrap();

		if !std::thread::panicking() {
			assert!(stopped.success(), "{stopped}");
		}
	}
}

impl Fixture {
	fn new() -> Self {
		let directory = tempfile::Builder::new()
			.prefix("lk-")
			.tempdir_in("/tmp")
			.unwrap();
		let bin = directory.path().join("bin");
		std::fs::create_dir(&bin).unwrap();

		for (name, script) in [("rootlesskit", ROOTLESSKIT), ("buildctl", BUILDCTL)] {
			std::fs::write(bin.join(name), script).unwrap();
			std::fs::set_permissions(bin.join(name), PermissionsExt::from_mode(0o755)).unwrap();
		}

		std::fs::create_dir(directory.path().join("sockets")).unwrap();
		let serving = command(directory.path())
			.args(["serve-builds", "--socket"])
			.arg(directory.path().join("sockets/builds.sock"))
			.arg("--cache-dir")
			.arg(directory.path().join("cache"))
			// However full the disk these tests run on is.
			.args(["--cache-max-used-percent", "100"])
			.spawn()
			.unwrap();

		Self { directory, serving }
	}

	fn socket(&self) -> PathBuf {
		self.directory.path().join("sockets/builds.sock")
	}

	fn state(&self, organization: &str, project: &str) -> PathBuf {
		self.directory
			.path()
			.join("cache/tenants")
			.join(organization)
			.join(project)
			.join("buildkitd")
	}

	/// Sends one line, and reads the answer.
	fn ask(&self, line: &str) -> (UnixStream, String) {
		let mut connection = None;
		until("the daemon to listen", || {
			connection = UnixStream::connect(self.socket()).ok();
			connection.is_some()
		});
		let mut connection = connection.unwrap();
		writeln!(connection, "{line}").unwrap();
		let mut answer = String::new();
		BufReader::new(connection.try_clone().unwrap())
			.read_line(&mut answer)
			.unwrap();

		(connection, answer)
	}
}

fn command(directory: &Path) -> Command {
	let mut command = Command::new(WORKER);
	let path = std::env::var("PATH").unwrap();
	command
		.env(
			"PATH",
			format!("{}:{path}", directory.join("bin").display()),
		)
		.env("HOME", directory)
		.stdin(Stdio::null());
	command
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
	let started = Instant::now();

	while !done() {
		assert!(
			started.elapsed() < Duration::from_secs(30),
			"waited too long for {what}"
		);
		std::thread::sleep(Duration::from_millis(20));
	}
}

fn log(state: &Path) -> String {
	std::fs::read_to_string(state.join("log")).unwrap_or_default()
}

#[test]
fn each_build_gets_a_daemon_that_ends_with_it_and_all_it_left() {
	let fixture = Fixture::new();
	let ana = fixture.state("org_a", "project_a");
	let (connection, answer) = fixture.ask(r#"{"cache":["org_a","project_a"],"max_mib":64}"#);
	assert!(answer.starts_with(r#"{"ready":"build-"#), "{answer}");
	assert_eq!(log(&ana), "started\n");

	let left = ana.join("left");
	until("the build to leave a process", || {
		std::fs::read_to_string(&left).is_ok_and(|id| id.ends_with('\n'))
	});
	let left = std::fs::read_to_string(&left).unwrap();
	let alive = || {
		Command::new("kill")
			.args(["-0", left.trim()])
			.stderr(Stdio::null())
			.status()
			.unwrap()
			.success()
	};
	assert!(alive());

	// The build goes, however it went: its connection closes.
	drop(connection);

	// The next is answered only once the first one's daemon has written its
	// state down, and it is given its own project's.
	let (_connection, answer) = fixture.ask(r#"{"cache":["org_b","project_b"],"max_mib":64}"#);
	assert!(answer.starts_with(r#"{"ready":"build-"#), "{answer}");
	assert_eq!(log(&ana), "started\nstopped\n");
	assert_eq!(log(&fixture.state("org_b", "project_b")), "started\n");

	assert!(!alive(), "what the first build left still runs");
}

#[test]
fn a_cache_that_no_longer_opens_is_built_without() {
	let fixture = Fixture::new();
	let state = fixture.state("org_a", "project_a");
	std::fs::create_dir_all(&state).unwrap();
	std::fs::write(state.join("broken"), "").unwrap();
	let (_connection, answer) = fixture.ask(r#"{"cache":["org_a","project_a"],"max_mib":64}"#);
	assert!(answer.starts_with(r#"{"ready":"build-"#), "{answer}");
	assert!(!state.join("broken").exists());
}

#[test]
fn a_cache_is_named_inside_the_cache_directory_or_refused() {
	let fixture = Fixture::new();

	for asked in [
		r#"{"cache":["..","project_a"],"max_mib":64}"#,
		r#"{"cache":["org_a","/etc"],"max_mib":64}"#,
		r#"{"cache":["org_a",""],"max_mib":64}"#,
		"not json",
	] {
		let (_connection, answer) = fixture.ask(asked);
		assert!(answer.starts_with(r#"{"refused":"#), "{asked}: {answer}");
	}
}

#[test]
fn build_app_builds_with_the_daemon_beside_it() {
	let fixture = Fixture::new();
	let work = fixture.directory.path();
	std::fs::create_dir(work.join("source")).unwrap();
	std::fs::write(work.join("source/Dockerfile"), "FROM scratch\n").unwrap();
	let request = serde_json::json!({
		"deployment": {
			"organization": "ana",
			"project": "notes",
			"environment": "production",
			"number": 1,
		},
		"digest": format!("sha256:{:064}", 0),
		"toolchain": "stable",
		"targets": ["server"],
		"image_repository": "registry.example.test/ana/notes",
		"app": {},
	});
	std::fs::write(work.join("input.json"), request.to_string()).unwrap();
	let built = command(work)
		.args(["build-app", "--backend", "buildctl", "--input"])
		.arg(work.join("input.json"))
		.arg("--output")
		.arg(work.join("output.json"))
		.arg("--source")
		.arg(work.join("source"))
		.arg("--daemon")
		.arg(fixture.socket())
		.status()
		.unwrap();
	let output = std::fs::read_to_string(work.join("output.json")).unwrap();

	assert!(built.success(), "{output}");
	assert!(output.contains(&format!("sha256:{:064}", 7)), "{output}");

	let state = fixture.state("ana", "notes");
	until("the daemon to stop", || log(&state) == "started\nstopped\n");
}
