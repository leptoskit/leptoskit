use std::net::TcpListener;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

/// A private Postgres for this test run, on the loopback interface, with
/// trust authentication and a data directory that dies with it.
pub struct Postgres {
	binaries: PathBuf,
	directory: tempfile::TempDir,
	port: u16,
}

impl Postgres {
	pub fn start() -> Option<Self> {
		let Some((binaries, server)) = find_binaries() else {
			assert!(
				std::env::var_os("LEPTOSKIT_REQUIRE_POSTGRES").is_none(),
				"LEPTOSKIT_REQUIRE_POSTGRES is set, but no Postgres binaries were found"
			);
			eprintln!("skipping: no Postgres binaries (initdb, pg_ctl, psql) found");

			return None;
		};

		let directory = tempfile::tempdir().unwrap();
		let data = directory.path().join("data");

		run(Command::new(binaries.join("initdb")).args([
			"-D",
			data.to_string_lossy().as_ref(),
			"-U",
			"postgres",
			"-A",
			"trust",
			"-E",
			"UTF8",
			"--locale=C",
			"--no-sync",
		]));

		// A free port can be taken by another test between asking for it and
		// Postgres binding it, so a start that loses that race tries a new one.
		let log = directory.path().join("log");
		let mut attempts = 0;

		let port = loop {
			attempts += 1;
			let port = free_port();
			let started = Command::new(binaries.join("pg_ctl"))
				.arg("-D")
				.arg(&data)
				.arg("-p")
				.arg(&server)
				.arg("-l")
				.arg(&log)
				.arg("-o")
				.arg(format!(
					"-p {port} -c listen_addresses=127.0.0.1 -F -c unix_socket_directories=''"
				))
				.args(["-w", "start"])
				.stdin(Stdio::null())
				.stdout(Stdio::null())
				.stderr(Stdio::null())
				.status()
				.expect("run pg_ctl");

			if started.success() {
				break port;
			}

			let logged = std::fs::read_to_string(&log).unwrap_or_default();
			assert!(
				attempts < 5 && port_taken(&logged),
				"pg_ctl couldn't start Postgres:\n{logged}"
			);
			std::fs::remove_file(&log).ok();
		};

		Some(Self {
			binaries,
			directory,
			port,
		})
	}

	/// A new, empty database on it, as a connection URL.
	pub fn database(&self) -> String {
		static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

		let name = format!(
			"cloud_{}_{}",
			std::process::id(),
			NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
		);
		run(Command::new(self.binaries.join("psql")).args([
			"-X",
			"-q",
			"-v",
			"ON_ERROR_STOP=1",
			"-h",
			"127.0.0.1",
			"-U",
			"postgres",
			"-d",
			"postgres",
			"-p",
			self.port.to_string().as_ref(),
			"-c",
			&format!("DROP DATABASE IF EXISTS {name}"),
		]));
		run(Command::new(self.binaries.join("psql")).args([
			"-X",
			"-q",
			"-v",
			"ON_ERROR_STOP=1",
			"-h",
			"127.0.0.1",
			"-U",
			"postgres",
			"-d",
			"postgres",
			"-p",
			self.port.to_string().as_ref(),
			"-c",
			&format!("CREATE DATABASE {name}"),
		]));

		format!(
			"postgres://postgres@127.0.0.1:{}/{name}?sslmode=disable",
			self.port
		)
	}
}

impl Drop for Postgres {
	fn drop(&mut self) {
		let _ = Command::new(self.binaries.join("pg_ctl"))
			.arg("-D")
			.arg(self.directory.path().join("data"))
			.args(["-m", "immediate", "-w", "stop"])
			.stdin(Stdio::null())
			.stdout(Stdio::null())
			.stderr(Stdio::null())
			.status();
	}
}

fn find_binaries() -> Option<(PathBuf, PathBuf)> {
	let has_initdb = |directory: &Path| directory.join("initdb").exists();
	let from_env = ["LEPTOSKIT_POSTGRES_BIN", "PGBIN"]
		.into_iter()
		.filter_map(std::env::var_os)
		.map(PathBuf::from);
	let from_path = std::env::var_os("PATH")
		.into_iter()
		.flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>());
	// Debian and Ubuntu, CI's runners among them, keep each version's
	// binaries off `PATH`, in `/usr/lib/postgresql/<version>/bin`: the
	// newest is used.
	let mut debian: Vec<PathBuf> = std::fs::read_dir("/usr/lib/postgresql")
		.into_iter()
		.flatten()
		.filter_map(|entry| Some(entry.ok()?.path().join("bin")))
		.collect();
	debian.sort_by_key(|path| {
		path.parent()
			.and_then(|version| version.file_name()?.to_str()?.parse::<u32>().ok())
			.unwrap_or(0)
	});
	debian.reverse();

	let directory = from_env
		.chain(from_path)
		.chain(debian)
		.find(|directory| has_initdb(directory))?;
	let server = std::fs::canonicalize(directory.join("postgres")).ok()?;
	let binaries = std::fs::canonicalize(directory.join("initdb"))
		.ok()?
		.parent()
		.map(Path::to_path_buf)?;

	Some((binaries, server))
}

fn run(command: &mut Command) -> String {
	let output = command
		.output()
		.unwrap_or_else(|error| panic!("couldn't run {command:?}: {error}"));
	assert!(
		output.status.success(),
		"{command:?} failed:\n{}",
		String::from_utf8_lossy(&output.stderr)
	);
	String::from_utf8(output.stdout).unwrap()
}

/// A port nothing listens on just now.
fn free_port() -> u16 {
	TcpListener::bind("127.0.0.1:0")
		.unwrap()
		.local_addr()
		.unwrap()
		.port()
}

/// Whether Postgres's log says another process took its port. Windows words
/// the bind error its own way, but the line after it is the same.
fn port_taken(log: &str) -> bool {
	log.contains("Address already in use") || log.contains("could not create any TCP/IP sockets")
}
