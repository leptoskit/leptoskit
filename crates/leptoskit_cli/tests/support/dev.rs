//! A running `leptoskit dev`, for the tests that drive one, and requests to
//! the server it starts.

use std::path::Path;
use std::process::Command;

/// A running `leptoskit dev`, read line by line.
pub struct DevSession {
	child: std::process::Child,
	/// Every line `dev` prints, from stdout and stderr in one channel.
	pub output: std::sync::mpsc::Receiver<String>,
	seen: Vec<String>,
}

impl DevSession {
	pub fn start(project: &Path, args: &[&str]) -> Self {
		let mut command = Command::new(env!("CARGO_BIN_EXE_leptoskit"));
		command.current_dir(project).args(args).arg("--no-secrets");
		Self::from_command(command)
	}

	pub fn from_command(mut command: Command) -> Self {
		use std::io::BufRead as _;
		use std::os::unix::process::CommandExt as _;
		use std::process::Stdio;

		let mut child = command
			.process_group(0)
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.spawn()
			.expect("start leptoskit dev");
		// Both streams feed one channel, so a failure shows the build's
		// errors beside `dev`'s own lines.
		let (lines, output) = std::sync::mpsc::channel();
		let streams: [Box<dyn std::io::Read + Send>; 2] = [
			Box::new(child.stdout.take().expect("piped stdout")),
			Box::new(child.stderr.take().expect("piped stderr")),
		];

		for stream in streams {
			let lines = lines.clone();
			std::thread::spawn(move || {
				for line in std::io::BufReader::new(stream)
					.lines()
					.map_while(Result::ok)
				{
					let _ = lines.send(line);
				}
			});
		}

		Self {
			child,
			output,
			seen: Vec::new(),
		}
	}

	/// The web server can start before cold phone guests finish building.
	/// Both readiness markers share one budget for the complete startup.
	/// `watching` is printed when the watcher starts, which is before that
	/// build, so a line read while waiting for the other marker still counts.
	pub fn ready(&mut self, within: std::time::Duration) {
		let started = std::time::Instant::now();
		self.expect_seen("[web] app server at", within);
		self.expect_seen("watching", within.saturating_sub(started.elapsed()));
	}

	/// `prefix` may already have been read while waiting for another line.
	pub fn expect_seen(&mut self, prefix: &str, within: std::time::Duration) {
		if let Some(index) = self.seen.iter().position(|line| line.starts_with(prefix)) {
			self.seen.remove(index);

			return;
		}

		self.expect(prefix, within);
	}

	/// Waits for a line starting with `prefix`.
	pub fn expect(&mut self, prefix: &str, within: std::time::Duration) {
		let deadline = std::time::Instant::now() + within;

		while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
			match self.output.recv_timeout(left) {
				Ok(line) if line.starts_with(prefix) => return,
				Ok(line) => self.seen.push(line),
				Err(_) => break,
			}
		}

		panic!(
			"`leptoskit dev` never printed `{prefix}`; it printed:\n{}",
			self.seen.join("\n")
		);
	}

	/// Everything `dev` has printed so far, for a failure's message.
	pub fn printed(&mut self) -> String {
		self.seen.extend(self.output.try_iter());
		self.seen.join("\n")
	}

	/// What keeps `dev` from stopping: the processes still in its group, and
	/// what each of its own threads waits on, where `ps` can say.
	fn still_running(&self) -> String {
		let group = self.child.id().to_string();
		let ps = |args: &[&str]| {
			Command::new("ps").args(args).output().map_or_else(
				|error| format!("(ps failed: {error})"),
				|output| String::from_utf8_lossy(&output.stdout).into_owned(),
			)
		};
		let processes: Vec<String> = ps(&["-eo", "pgid=,pid=,ppid=,stat=,etime=,args="])
			.lines()
			.filter(|line| line.split_whitespace().next() == Some(group.as_str()))
			.map(str::to_owned)
			.collect();
		let threads = ps(&["-L", "-o", "tid,stat,wchan:32,comm", "-p", &group]);

		format!(
			"Still running in its group (pgid pid ppid stat elapsed command):\n{}\n\nIts \
			 threads:\n{threads}",
			processes.join("\n")
		)
	}

	/// Sends `SIGTERM` and requires a clean exit.
	pub fn stop(mut self) {
		let terminated = Command::new("kill")
			.args(["-TERM", &self.child.id().to_string()])
			.status()
			.expect("run kill");
		assert!(terminated.success());
		let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);

		let status = loop {
			if let Some(status) = self.child.try_wait().expect("wait for leptoskit dev") {
				break status;
			}

			if std::time::Instant::now() >= deadline {
				let left = self.still_running();
				panic!(
					"`leptoskit dev` did not stop within 15 seconds after \
					 SIGTERM.\n\n{left}\n\nIt printed:\n{}",
					self.printed()
				);
			}

			std::thread::sleep(std::time::Duration::from_millis(20));
		};

		self.seen.extend(self.output.try_iter());
		assert!(
			status.success(),
			"`leptoskit dev` exits cleanly on SIGTERM: {status}\n{}",
			self.seen.join("\n")
		);
	}
}

impl Drop for DevSession {
	fn drop(&mut self) {
		if let Ok(None) = self.child.try_wait() {
			// Only this session's isolated group, including unfinished builds
			// and the app server, is stopped when a test fails or abandons it.
			if let Ok(raw) = i32::try_from(self.child.id())
				&& let Some(pid) = rustix::process::Pid::from_raw(raw)
			{
				let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
			}
			let _ = self.child.kill();
			let _ = self.child.wait();
		}
	}
}

/// `GET path` from the dev server on `port`, retried until it answers
/// 200 while the server starts: the whole response, headers first.
pub fn get(port: &str, path: &str) -> String {
	use std::io::Read as _;
	use std::io::Write as _;
	use std::time::Duration;
	use std::time::Instant;

	let deadline = Instant::now() + Duration::from_mins(1);

	loop {
		let response =
			std::net::TcpStream::connect(format!("127.0.0.1:{port}")).and_then(|mut stream| {
				stream.write_all(
					format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
						.as_bytes(),
				)?;
				let mut response = String::new();
				stream.read_to_string(&mut response)?;
				Ok(response)
			});

		match response {
			Ok(response) if response.starts_with("HTTP/1.1 200") => return response,

			_ if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(200)),
			other => panic!("the dev server never answered `GET {path}` with 200: {other:?}"),
		}
	}
}
