//! A throwaway NATS server with `JetStream`, for the live relay's tests:
//! `LEPTOSKIT_NATS_SERVER`, or `nats-server` on the path (devenv has it).
//! Without one the tests that need it are skipped, unless
//! `LEPTOSKIT_REQUIRE_NATS` is set.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

use tempfile::TempDir;

pub struct NatsServer {
	binary: PathBuf,
	store: TempDir,
	port: Option<u16>,
	child: Option<Child>,
	token: Option<String>,
}

impl NatsServer {
	/// Starts one on a free port, with `JetStream` storing into a temporary
	/// directory.
	pub fn start() -> Option<Self> {
		Self::configured(None)
	}

	#[allow(dead_code, reason = "the auth suite also imports this shared fixture")]
	pub fn start_with_token(token: &str) -> Option<Self> {
		Self::configured(Some(token.into()))
	}

	fn configured(token: Option<String>) -> Option<Self> {
		let Some(binary) = find() else {
			assert!(
				env::var_os("LEPTOSKIT_REQUIRE_NATS").is_none(),
				"LEPTOSKIT_REQUIRE_NATS is set, but no nats-server was found: run the tests in \
				 `devenv shell`, or set LEPTOSKIT_NATS_SERVER"
			);
			eprintln!(
				"skipping: no nats-server found (run in `devenv shell`, or set \
				 LEPTOSKIT_NATS_SERVER)"
			);

			return None;
		};

		let mut server = Self {
			binary,
			store: tempfile::tempdir().unwrap(),
			port: None,
			child: None,
			token,
		};
		server.restart();
		Some(server)
	}

	/// Where clients connect.
	pub fn url(&self) -> String {
		format!("nats://127.0.0.1:{}", self.port.expect("it was started"))
	}

	/// Stops the server, as a crash would, keeping what `JetStream` stored.
	pub fn stop(&mut self) {
		if let Some(mut child) = self.child.take() {
			let _ = child.kill();
			let _ = child.wait();
		}
	}

	/// Starts it again on the same port and store, and returns once it
	/// accepts connections.
	///
	/// The first time the server picks its port and says which. A free one
	/// picked here could go to two servers at once: the second would stop, and
	/// its test would use the first's until that ended.
	pub fn restart(&mut self) {
		self.stop();
		let mut command = Command::new(&self.binary);

		if let Some(token) = &self.token {
			command.args(["--auth", token]);
		}

		let port = self.port.map_or("-1".to_owned(), |port| port.to_string());
		let child = command
			.args(["-js", "-a", "127.0.0.1", "-p", &port, "-sd"])
			.arg(self.store.path())
			.arg("--ports_file_dir")
			.arg(self.store.path())
			.stdin(Stdio::null())
			.stdout(Stdio::null())
			.stderr(Stdio::null())
			.spawn()
			.expect("run nats-server");
		let said = self.store.path().join(format!(
			"{}_{}.ports",
			self.binary.file_name().unwrap().display(),
			child.id()
		));
		self.child = Some(child);
		let deadline = Instant::now() + Duration::from_secs(20);

		self.port = Some(loop {
			if let Some(port) = fs::read_to_string(&said)
				.ok()
				.as_deref()
				.and_then(client_port)
			{
				break port;
			}

			assert!(Instant::now() < deadline, "nats-server didn't start");
			std::thread::sleep(Duration::from_millis(20));
		});
	}
}

/// The port in a server's own list, such as `{"nats":["nats://127.0.0.1:4222"]}`.
/// `None` for one it hasn't finished writing.
fn client_port(list: &str) -> Option<u16> {
	let list: serde_json::Value = serde_json::from_str(list).ok()?;
	list["nats"][0].as_str()?.rsplit_once(':')?.1.parse().ok()
}

impl Drop for NatsServer {
	fn drop(&mut self) {
		self.stop();
	}
}

fn find() -> Option<PathBuf> {
	if let Some(binary) = env::var_os("LEPTOSKIT_NATS_SERVER") {
		return Some(PathBuf::from(binary));
	}

	env::split_paths(&env::var_os("PATH")?)
		.map(|directory| directory.join("nats-server"))
		.find(|binary| binary.exists())
}
