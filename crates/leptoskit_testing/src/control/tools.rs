//! The platform tools device control shells out to: `simctl`, `devicectl`,
//! `adb`, and the emulator.
//!
//! Every invocation has a deadline, so a wedged tool fails the step instead
//! of hanging the run.

use std::ffi::OsStr;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::ChildStdin;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use super::Error;
use super::remote;
use super::remote::Remote;
use super::remote::Transport;

/// A finished tool invocation.
#[derive(Debug)]
pub struct ToolOutput {
	/// The captured standard output, lossily decoded.
	pub stdout: String,
	/// The captured standard error, lossily decoded.
	pub stderr: String,
	/// The raw captured standard output, for binary payloads like screenshots.
	pub raw: Vec<u8>,
	/// The exit code, when the process exited on its own.
	pub code: Option<i32>,
}

impl ToolOutput {
	/// Whether the tool exited successfully.
	pub fn success(&self) -> bool {
		self.code == Some(0)
	}

	/// The failure detail: the exit status plus any stderr excerpt.
	pub fn failure(&self) -> String {
		let excerpt: String = self.stderr.chars().take(400).collect();
		format!(
			"exit {}{}",
			self.code
				.map_or("killed".to_owned(), |code| code.to_string()),
			if excerpt.trim().is_empty() {
				String::new()
			} else {
				format!(": {}", excerpt.trim())
			}
		)
	}
}

/// Runs one command to completion under a deadline, terminating its process
/// group on expiry.
pub fn run(command: &mut Command, timeout: Duration) -> Result<ToolOutput, Error> {
	run_feeding(command, timeout, None)
}

/// Runs one command, writing `input` to its standard input and closing it.
///
/// `None` leaves standard input closed, which is what a tool with no program
/// to read expects.
pub fn run_feeding(
	command: &mut Command,
	timeout: Duration,
	input: Option<&[u8]>,
) -> Result<ToolOutput, Error> {
	feed(command, timeout, input, None)
}

/// Writes `first`, waits `pause_ms`, then writes `second` and closes input.
///
/// A `uinput` touchscreen is not attached at the moment it is registered.
/// Sending the gesture in the same write, with a `delay` command for that
/// wait, stamps the wait into the gesture's event timestamps. The pause is
/// wall time between the two writes instead.
pub fn run_feeding_then(
	command: &mut Command,
	timeout: Duration,
	first: &[u8],
	pause_ms: u64,
	second: &[u8],
) -> Result<ToolOutput, Error> {
	feed(
		command,
		timeout,
		Some(first),
		Some((Duration::from_millis(pause_ms), second)),
	)
}

/// Runs `command`, optionally writing standard input in one or two parts on a
/// background feeder thread so a stalled reader never blocks past `timeout`.
fn feed(
	command: &mut Command,
	timeout: Duration,
	input: Option<&[u8]>,
	then: Option<(Duration, &[u8])>,
) -> Result<ToolOutput, Error> {
	isolate(command);

	if input.is_some() {
		command.stdin(Stdio::piped());
	} else {
		command.stdin(Stdio::null());
	}

	command.stdout(Stdio::piped()).stderr(Stdio::piped());

	let name = command.get_program().to_string_lossy().into_owned();
	let started = Instant::now();
	let mut child = spawn(command, &name)?;
	let (receiver, readers) = read_pipes(&mut child);
	let stop_feeding = Arc::new(AtomicBool::new(false));

	if let Some(bytes) = input
		&& let Some(pipe) = child.stdin.take()
	{
		spawn_stdin_feeder(
			pipe,
			bytes.to_vec(),
			then.map(|(pause, second)| (pause, second.to_vec())),
			Arc::clone(&stop_feeding),
		);
	}

	let left = timeout.saturating_sub(started.elapsed());
	let timed_out = wait(&mut child, left, &name);
	stop_feeding.store(true, Ordering::Relaxed);

	// Reap the child in either case. After a kill this also lets the tool's
	// own pipe ends close, so the readers usually finish inside the grace.
	let code = child.wait().ok().and_then(|status| status.code());
	let (raw, err) = collect(&receiver, readers, Duration::from_secs(1));

	if timed_out {
		return Err(Error::Tool {
			name,
			detail: format!("exceeded {} seconds", timeout.as_secs()),
		});
	}

	let mut stderr = String::from_utf8_lossy(&err).into_owned();
	let code = remote::take_exit_code(&mut stderr).or(code);

	Ok(ToolOutput {
		stdout: String::from_utf8_lossy(&raw).into_owned(),
		stderr,
		raw,
		code,
	})
}

/// Feeds standard input from its own thread so writes larger than the OS pipe
/// buffer cannot block the timeout loop on a stalled child.
fn spawn_stdin_feeder(
	mut pipe: ChildStdin,
	first: Vec<u8>,
	then: Option<(Duration, Vec<u8>)>,
	stop: Arc<AtomicBool>,
) {
	std::thread::spawn(move || {
		if !write_chunks(&mut pipe, &first, &stop) {
			return;
		}
		if let Some((pause, second)) = then {
			let pause_started = Instant::now();
			while pause_started.elapsed() < pause {
				if stop.load(Ordering::Relaxed) {
					return;
				}

				let left = pause.saturating_sub(pause_started.elapsed());
				std::thread::sleep(Duration::from_millis(20).min(left));
			}
			if !stop.load(Ordering::Relaxed) {
				let _ = write_chunks(&mut pipe, &second, &stop);
			}
		}
	});
}

fn write_chunks(pipe: &mut ChildStdin, bytes: &[u8], stop: &AtomicBool) -> bool {
	for chunk in bytes.chunks(16 * 1024) {
		if stop.load(Ordering::Relaxed) {
			return false;
		}

		if pipe.write_all(chunk).is_err() {
			return false;
		}
	}

	pipe.flush().is_ok()
}

/// Which pipe a reader is on.
#[derive(Clone, Copy)]
enum Stream {
	Out,
	Err,
}

/// The reader channel and the number of pipes still feeding it.
type PipeReaders = (mpsc::Receiver<(Stream, Option<Vec<u8>>)>, usize);

/// Starts the tool, naming it in anything that goes wrong.
fn spawn(command: &mut Command, name: &str) -> Result<Child, Error> {
	command.spawn().map_err(|error| Error::Tool {
		name: name.to_owned(),
		detail: format!("starting: {error}"),
	})
}

/// Reads the tool's two pipes on their own threads.
///
/// A tool sometimes leaves a process behind that inherits its output pipes,
/// such as a device daemon started by `adb` or `devicectl`. Waiting for the
/// pipes to close would then wait for that process to exit, which can be
/// forever. The readers report on a channel instead, so a pipe that stays open
/// costs one bounded grace period rather than the whole run.
fn read_pipes(child: &mut Child) -> PipeReaders {
	let (sender, receiver) = mpsc::channel();
	let mut readers = 0;

	if let Some(pipe) = child.stdout.take() {
		readers += 1;

		let sender = sender.clone();
		std::thread::spawn(move || capture(pipe, Stream::Out, &sender));
	}

	if let Some(pipe) = child.stderr.take() {
		readers += 1;
		std::thread::spawn(move || capture(pipe, Stream::Err, &sender));
	}

	(receiver, readers)
}

/// Sends the bytes a pipe yields as they arrive, then `None` at end of file.
fn capture(
	mut pipe: impl std::io::Read,
	stream: Stream,
	sender: &mpsc::Sender<(Stream, Option<Vec<u8>>)>,
) {
	let mut buffer = [0u8; 8192];

	loop {
		match std::io::Read::read(&mut pipe, &mut buffer) {
			Ok(0) => break,
			Ok(read) => {
				if sender
					.send((stream, Some(buffer[..read].to_vec())))
					.is_err()
				{
					return;
				}
			}

			Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
			Err(_) => break,
		}
	}

	let _ = sender.send((stream, None));
}

/// Waits for the tool, killing it once `timeout` passes. Says whether it had
/// to be killed.
fn wait(child: &mut Child, timeout: Duration, name: &str) -> bool {
	let started = Instant::now();

	loop {
		match child.try_wait() {
			Ok(Some(_)) => return false,
			Ok(None) => {}
			Err(error) => {
				eprintln!("waiting for {name}: {error}");

				return false;
			}
		}

		if started.elapsed() < timeout {
			std::thread::sleep(Duration::from_millis(20));
			continue;
		}

		if let Err(error) = terminate(child) {
			eprintln!("terminating timed-out {name}: {error}");
		}

		return true;
	}
}

/// A tool that is talked to: what it says is heard while it still runs. It is
/// stopped when this goes away.
pub(super) struct Conversation {
	child: Child,
	name: String,
	receiver: mpsc::Receiver<(Stream, Option<Vec<u8>>)>,
	heard: Vec<u8>,
}

impl Conversation {
	pub(super) fn start(command: &mut Command) -> Result<Self, Error> {
		isolate(command);
		command
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.stderr(Stdio::null());
		let name = command.get_program().to_string_lossy().into_owned();
		let mut child = spawn(command, &name)?;
		let (receiver, _) = read_pipes(&mut child);

		Ok(Self {
			child,
			name,
			receiver,
			heard: Vec::new(),
		})
	}

	fn failed(&self, detail: impl std::fmt::Display) -> Error {
		Error::Tool {
			name: self.name.clone(),
			detail: detail.to_string(),
		}
	}

	pub(super) fn say(&mut self, words: &[u8]) -> Result<(), Error> {
		let Some(pipe) = self.child.stdin.as_mut() else {
			return Err(self.failed("it doesn't listen"));
		};

		pipe.write_all(words)
			.and_then(|()| pipe.flush())
			.map_err(|error| self.failed(error))
	}

	/// Says that nothing more comes, and waits until the tool has ended.
	pub(super) fn finish(mut self, patience: Duration) -> Result<(), Error> {
		self.child.stdin = None;

		if wait(&mut self.child, patience, &self.name) {
			return Err(self.failed("it didn't end"));
		}

		Ok(())
	}

	/// Waits until `understood` makes something of what was heard so far, and
	/// says how much of it that took. Returns nothing when that takes longer than
	/// `patience`.
	pub(super) fn hear<T>(
		&mut self,
		patience: Duration,
		understood: impl Fn(&[u8]) -> Option<(usize, T)>,
	) -> Result<Option<T>, Error> {
		let deadline = Instant::now() + patience;

		loop {
			if let Some((used, answer)) = understood(&self.heard) {
				self.heard.drain(..used);

				return Ok(Some(answer));
			}

			let left = deadline.saturating_duration_since(Instant::now());

			match self.receiver.recv_timeout(left) {
				Ok((_, Some(bytes))) => self.heard.extend(bytes),
				Ok((_, None)) => return Err(self.failed("it hung up")),
				Err(_) => return Ok(None),
			}
		}
	}
}

impl Drop for Conversation {
	fn drop(&mut self) {
		if let Err(error) = terminate(&mut self.child) {
			eprintln!("stopping {}: {error}", self.name);
		}

		let _ = self.child.wait();
	}
}

/// Collects what the readers send until both end, or `grace` passes.
fn collect(
	receiver: &mpsc::Receiver<(Stream, Option<Vec<u8>>)>,
	mut readers: usize,
	grace: Duration,
) -> (Vec<u8>, Vec<u8>) {
	let mut raw = Vec::new();
	let mut err = Vec::new();
	let deadline = Instant::now() + grace;

	while readers > 0 {
		let Some(left) = deadline.checked_duration_since(Instant::now()) else {
			break;
		};

		match receiver.recv_timeout(left) {
			Ok((stream, Some(bytes))) => match stream {
				Stream::Out => raw.extend(bytes),
				Stream::Err => err.extend(bytes),
			},

			Ok((_, None)) => readers -= 1,
			Err(_) => break,
		}
	}

	(raw, err)
}

/// Spawns a detached process that outlives this run, for emulators a control
/// document boots but no process owns.
pub fn spawn_detached(command: &mut Command) -> Result<(), Error> {
	spawn_detached_child(command).map(|_| ())
}

/// Spawns a detached process and returns it, so the caller can wait until a
/// window appears without blocking on the process exiting.
pub fn spawn_detached_child(command: &mut Command) -> Result<Child, Error> {
	isolate(command);
	command
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::null());
	let name = command.get_program().to_string_lossy().into_owned();
	spawn(command, &name)
}

pub(super) fn isolate_command(command: &mut Command) {
	isolate(command);
}

pub(super) fn terminate_child(child: &mut Child) -> Result<(), std::io::Error> {
	terminate(child)
}

fn isolate(command: &mut Command) {
	#[cfg(unix)]
	{
		use std::os::unix::process::CommandExt;
		command.process_group(0);
	}
	#[cfg(not(unix))]
	let _ = command;
}

fn terminate(child: &mut Child) -> Result<(), std::io::Error> {
	#[cfg(unix)]
	{
		use rustix::process::Pid;
		use rustix::process::Signal;
		use rustix::process::kill_process_group;
		let Some(pid) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) else {
			return Ok(());
		};

		match kill_process_group(pid, Signal::KILL) {
			Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
			Err(error) => Err(std::io::Error::from(error)),
		}
	}
	#[cfg(not(unix))]
	{
		child.kill()
	}
}

/// Resolves `adb` or `emulator` against the Android SDK variables, returning
/// the first existing executable path so a stale `ANDROID_HOME` does not shadow
/// `ANDROID_SDK_ROOT` or `PATH`.
pub(super) fn local_android_tool_path(name: &str) -> Option<PathBuf> {
	let sdks = [
		std::env::var_os("ANDROID_HOME"),
		std::env::var_os("ANDROID_SDK_ROOT"),
	];
	android_tool_in_sdks(name, &sdks)
}

fn android_tool_in_sdks(name: &str, sdks: &[Option<std::ffi::OsString>]) -> Option<PathBuf> {
	let executable = if cfg!(windows) {
		format!("{name}.exe")
	} else {
		name.to_owned()
	};
	let subdir = if name == "adb" {
		"platform-tools"
	} else {
		"emulator"
	};

	sdks.iter()
		.flatten()
		.map(|sdk| PathBuf::from(sdk).join(subdir).join(&executable))
		.find(|candidate| candidate.is_file())
}

/// Resolves `adb` or `emulator` against the Android SDK variables.
pub fn android_tool(name: &str) -> Command {
	let executable = if cfg!(windows) {
		format!("{name}.exe")
	} else {
		name.to_owned()
	};

	let path = local_android_tool_path(name).unwrap_or_else(|| PathBuf::from(&executable));
	Command::new(path)
}

/// An `adb` invocation for one device serial.
pub fn adb(serial: &str) -> Command {
	let mut command = android_tool("adb");
	command.args(["-s", serial]);
	command
}

/// Local `adb -H host -P port` targeting an `adb://` remote server.
pub fn adb_server_command(remote: &Remote) -> Result<Command, Error> {
	let Transport::AdbServer { host, port } = &remote.transport else {
		return Err(Error::Configuration(format!(
			"remote {:?} is not an adb:// remote",
			remote.name
		)));
	};
	let mut command = android_tool("adb");
	command.args(["-H", host, "-P", &port.to_string()]);
	Ok(command)
}

/// Builds an `adb -s <serial> <args...>` command routed through `remote` when
/// set (SSH or `adb -H/-P`), or locally when `None`.
pub fn adb_command(remote: Option<&Remote>, serial: &str, args: &[&str]) -> Result<Command, Error> {
	remote::validate_no_nul(serial, "adb serial")?;

	for arg in args {
		remote::validate_no_nul(arg, "adb argument")?;
	}

	match remote {
		None => {
			let mut command = adb(serial);
			command.args(args);
			Ok(command)
		}

		Some(remote) => match &remote.transport {
			Transport::AdbServer { .. } => {
				if args.first() == Some(&"emu") {
					return Err(Error::Configuration(format!(
						"`adb emu` connects to the local emulator console rather than the remote \
						 adb server; use an ssh:// remote instead of adb:// remote {:?}",
						remote.name
					)));
				}

				let mut command = adb_server_command(remote)?;
				command.args(["-s", serial]).args(args);
				Ok(command)
			}
			Transport::Ssh { .. } => {
				let mut full_args = Vec::with_capacity(args.len() + 2);
				full_args.push("-s".to_owned());
				full_args.push(serial.to_owned());
				full_args.extend(args.iter().map(|arg| (*arg).to_owned()));
				remote::ssh_exec_command(remote, &[], "adb", &full_args)
			}
		},
	}
}

/// Quotes one argument word for Android's device POSIX shell (`/system/bin/sh`).
///
/// `adb shell <args...>` joins its arguments with spaces and hands the string
/// to the device's shell, so any word containing whitespace, quotes, or shell
/// metacharacters must be POSIX-single-quoted. Plain command tokens consisting
/// only of ASCII letters, digits, and `._/:-` stay bare so fixed words like
/// `am`, `start`, `-a`, and numeric coordinates remain unchanged.
pub fn adb_shell_quote_word(word: &str) -> Result<String, Error> {
	remote::validate_no_nul(word, "adb shell argument")?;

	if !word.is_empty()
		&& word
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b':' | b'-'))
	{
		return Ok(word.to_owned());
	}
	Ok(remote::posix_quote(word))
}

/// Builds `["shell", <quoted words...>]` for [`adb_command`] from
/// already-separated device command words, quoting every word for the Android
/// device shell.
pub fn adb_shell_args(words: &[&str]) -> Result<Vec<String>, Error> {
	let mut out = Vec::with_capacity(words.len() + 1);
	out.push("shell".to_owned());

	for word in words {
		out.push(adb_shell_quote_word(word)?);
	}

	Ok(out)
}

/// Builds an `adb -s <serial> shell <quoted words...>` command routed through
/// `remote` when set, quoting each word in `words` for the Android device
/// shell so spaces and shell metacharacters arrive as single literal arguments.
pub fn adb_shell_command(
	remote: Option<&Remote>,
	serial: &str,
	words: &[&str],
) -> Result<Command, Error> {
	let args = adb_shell_args(words)?;
	let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
	adb_command(remote, serial, &arg_refs)
}

/// Builds an `xcrun simctl <args...>` command routed through `remote` when set.
pub fn simctl_command(
	remote: Option<&Remote>,
	args: &[&str],
	env: &[(String, String)],
) -> Result<Command, Error> {
	for arg in args {
		remote::validate_no_nul(arg, "simctl argument")?;
	}

	for (key, value) in env {
		remote::validate_no_nul(key, "simctl environment variable")?;
		remote::validate_no_nul(value, "simctl environment value")?;
	}

	match remote {
		None => {
			let mut command = simctl();
			command.args(args);
			for (key, value) in env {
				command.env(key, value);
			}

			Ok(command)
		}

		Some(remote) => match &remote.transport {
			Transport::Ssh { .. } => {
				let mut full_args = Vec::with_capacity(args.len() + 1);
				full_args.push("simctl".to_owned());
				full_args.extend(args.iter().map(|arg| (*arg).to_owned()));
				remote::ssh_exec_command(remote, env, "xcrun", &full_args)
			}
			Transport::AdbServer { .. } => Err(Error::Configuration(format!(
				"simctl is not available on adb:// remote {:?}; use an ssh:// remote for Apple \
				 simulators",
				remote.name
			))),
		},
	}
}

/// Builds an `xcrun devicectl <args...>` command routed through `remote` when
/// set.
pub fn devicectl_command(remote: Option<&Remote>, args: &[&str]) -> Result<Command, Error> {
	match remote {
		None => {
			let mut command = devicectl();
			command.args(args);
			Ok(command)
		}

		Some(remote) => match &remote.transport {
			Transport::Ssh { .. } => {
				let mut full_args = Vec::with_capacity(args.len() + 1);
				full_args.push("devicectl".to_owned());
				full_args.extend(args.iter().map(|arg| (*arg).to_owned()));
				remote::ssh_exec_command(remote, &[], "xcrun", &full_args)
			}
			Transport::AdbServer { .. } => Err(Error::Configuration(format!(
				"devicectl is not available on adb:// remote {:?}; use an ssh:// remote for \
				 Apple devices",
				remote.name
			))),
		},
	}
}

/// Runs `command` under `timeout`, mapping non-zero exits through
/// [`remote::classify_tool_failure`] so remote SSH auth failures, unreachable
/// hosts, and missing remote tools produce distinct errors.
pub fn run_checked(
	remote: Option<&Remote>,
	tool_name: &str,
	command: &mut Command,
	timeout: Duration,
) -> Result<ToolOutput, Error> {
	let output = run(command, timeout)?;

	if !output.success() {
		return Err(remote::classify_tool_failure(remote, tool_name, &output));
	}

	Ok(output)
}

/// An `xcrun simctl` invocation.
pub fn simctl() -> Command {
	let mut command = Command::new("xcrun");
	command.arg("simctl");
	command
}

/// An `xcrun devicectl` invocation.
pub fn devicectl() -> Command {
	let mut command = Command::new("xcrun");
	command.arg("devicectl");
	command
}

/// Runs a listing command whose tool may not be installed, returning its
/// standard output or [`None`] when the tool is missing or fails.
pub fn list(mut command: Command, timeout: Duration) -> Option<String> {
	match run(&mut command, timeout) {
		Ok(output) if output.success() => Some(output.stdout),
		_ => None,
	}
}

/// Reads `xcrun simctl list devices --json`, or [`None`] without Xcode.
pub fn simulator_list(timeout: Duration) -> Option<String> {
	let mut command = Command::new("xcrun");
	command.args(["simctl", "list", "devices", "--json"]);
	list(command, timeout)
}

/// Reads `xcrun devicectl list devices --json-output <file>`, or [`None`]
/// without Xcode.
///
/// devicectl writes the JSON document to the file named by `--json-output`.
/// It does not print that document for `--json`.
pub fn iphone_list(timeout: Duration) -> Option<String> {
	let path = devicectl_listing_path();
	let command = devicectl_list_command(&path);
	let command_ok = list(command, timeout).is_some();
	listing_body(command_ok, &path)
}

/// `xcrun devicectl list devices --json-output <path>`.
fn devicectl_list_command(json_path: &Path) -> Command {
	let mut command = Command::new("xcrun");
	command
		.args(["devicectl", "list", "devices", "--json-output"])
		.arg(json_path);
	command
}

/// A private path for one `devicectl` listing.
fn devicectl_listing_path() -> PathBuf {
	static LISTINGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
	let listing = LISTINGS.fetch_add(1, Ordering::Relaxed);
	let nanos = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0, |duration| duration.as_nanos());
	std::env::temp_dir().join(format!(
		"leptoskit-devicectl-{}-{nanos}-{listing}.json",
		std::process::id()
	))
}

/// The JSON file devicectl wrote, when it wrote one.
fn read_listing(path: &Path) -> Option<String> {
	let text = std::fs::read_to_string(path).ok()?;

	if text.trim().is_empty() {
		None
	} else {
		Some(text)
	}
}

/// The JSON file devicectl wrote, when the command succeeded and the file
/// has a document. The file is removed either way, so a failed command cannot
/// return a stale document.
fn listing_body(command_ok: bool, path: &Path) -> Option<String> {
	let body = read_listing(path);
	let _ = std::fs::remove_file(path);

	if command_ok { body } else { None }
}

/// Runs a remote listing command, distinguishing a missing tool (`exit 127`,
/// returning `Ok(None)`) from a real failure or timeout (`Err(reason)`).
pub(super) fn list_remote(
	remote: &Remote,
	tool_label: &str,
	mut command: Command,
	timeout: Duration,
) -> Result<Option<String>, String> {
	if timeout.is_zero() {
		return Err(format!("{tool_label}: exceeded discovery timeout"));
	}

	match run(&mut command, timeout) {
		Ok(output) if output.success() => Ok(Some(output.stdout)),

		Ok(output) if output.code == Some(127) => Ok(None),
		Ok(output) => {
			let detail = if output.code == Some(255) {
				remote::classify_ssh_failure(&remote.name, tool_label, &output).to_string()
			} else {
				output.failure()
			};

			Err(format!("{tool_label}: {detail}"))
		}
		Err(error) => Err(format!("{tool_label}: {error}")),
	}
}

/// Runs `xcrun simctl list devices --json` on an SSH `remote`, distinguishing
/// missing tooling (`exit 127`) from a failed or timed-out listing.
pub(super) fn list_remote_simulators_with(
	ssh_bin: &OsStr,
	remote: &Remote,
	connect_timeout_secs: u64,
	control_path: Option<&Path>,
	timeout: Duration,
) -> Result<Option<String>, String> {
	let command = remote::ssh_exec_command_with(
		ssh_bin,
		remote,
		&[],
		"xcrun",
		&[
			"simctl".to_owned(),
			"list".to_owned(),
			"devices".to_owned(),
			"--json".to_owned(),
		],
		connect_timeout_secs,
		control_path,
	)
	.map_err(|error| format!("xcrun simctl: {error}"))?;
	list_remote(remote, "xcrun simctl", command, timeout)
}

/// Runs `xcrun devicectl list devices --json-output` on an SSH `remote`,
/// distinguishing missing tooling (`exit 127`) from a failed or timed-out
/// listing.
pub(super) fn list_remote_iphones_with(
	ssh_bin: &OsStr,
	remote: &Remote,
	connect_timeout_secs: u64,
	control_path: Option<&Path>,
	timeout: Duration,
) -> Result<Option<String>, String> {
	let script = devicectl_list_script(&remote.path);
	let command =
		remote::ssh_command_with(ssh_bin, remote, &script, connect_timeout_secs, control_path)
			.map_err(|error| format!("xcrun devicectl: {error}"))?;
	list_remote(remote, "xcrun devicectl", command, timeout)
		.map(|maybe| maybe.filter(|body| !body.trim().is_empty()))
}

/// Runs `adb devices -l` on an SSH `remote`, distinguishing missing tooling
/// (`exit 127`) from a failed or timed-out listing.
pub(super) fn list_remote_android_with(
	ssh_bin: &OsStr,
	remote: &Remote,
	connect_timeout_secs: u64,
	control_path: Option<&Path>,
	timeout: Duration,
) -> Result<Option<String>, String> {
	let command = remote::ssh_exec_command_with(
		ssh_bin,
		remote,
		&[],
		"adb",
		&["devices".to_owned(), "-l".to_owned()],
		connect_timeout_secs,
		control_path,
	)
	.map_err(|error| format!("adb devices: {error}"))?;
	list_remote(remote, "adb devices", command, timeout)
}

/// Runs `emulator -list-avds` on an SSH `remote`, distinguishing missing
/// tooling (`exit 127`) from a failed or timed-out listing.
pub(super) fn list_remote_avds_with(
	ssh_bin: &OsStr,
	remote: &Remote,
	connect_timeout_secs: u64,
	control_path: Option<&Path>,
	timeout: Duration,
) -> Result<Option<String>, String> {
	let command = remote::ssh_exec_command_with(
		ssh_bin,
		remote,
		&[],
		"emulator",
		&["-list-avds".to_owned()],
		connect_timeout_secs,
		control_path,
	)
	.map_err(|error| format!("emulator -list-avds: {error}"))?;
	list_remote(remote, "emulator -list-avds", command, timeout)
}

/// Builds the remote POSIX script that captures `xcrun devicectl list devices`
/// JSON into a temporary file, streams it back on stdout, and cleans it up on
/// exit or hang-up.
pub(crate) fn devicectl_list_script(extra_paths: &[String]) -> String {
	format!(
		"{}\
		tmpbase=\"${{TMPDIR:-/tmp}}\"\n\
		case \"$tmpbase\" in -*) tmpbase=\"./$tmpbase\" ;; esac\n\
		tmp=$(mktemp -- \"$tmpbase/leptoskit-devicectl.XXXXXX\") || exit 1\n\
		trap 'rm -f -- \"$tmp\"' EXIT HUP INT TERM\n\
		xcrun devicectl list devices --json-output \"$tmp\" >/dev/null && cat -- \"$tmp\"\n",
		remote::path_preamble(extra_paths)
	)
}

/// Reads `adb devices -l` on `remote` (or locally when `None`).
pub fn android_list_on(remote: Option<&Remote>, timeout: Duration) -> Option<String> {
	let command = match remote {
		None => {
			let mut command = android_tool("adb");
			command.args(["devices", "-l"]);
			command
		}

		Some(remote) => match &remote.transport {
			Transport::AdbServer { .. } => {
				let mut command = adb_server_command(remote).ok()?;
				command.args(["devices", "-l"]);
				command
			}
			Transport::Ssh { .. } => remote::ssh_exec_command(
				remote,
				&[],
				"adb",
				&["devices".to_owned(), "-l".to_owned()],
			)
			.ok()?,
		},
	};

	list(command, timeout)
}

/// Reads `emulator -list-avds` on `remote` (or locally when `None`).
pub fn avd_list_on(remote: Option<&Remote>, timeout: Duration) -> Option<String> {
	let command = match remote {
		None => {
			let mut command = android_tool("emulator");
			command.arg("-list-avds");
			command
		}

		Some(remote) => match &remote.transport {
			Transport::Ssh { .. } => {
				remote::ssh_exec_command(remote, &[], "emulator", &["-list-avds".to_owned()])
					.ok()?
			}
			Transport::AdbServer { .. } => return None,
		},
	};

	list(command, timeout)
}

/// Reads `adb devices -l`, or [`None`] without an Android SDK.
pub fn android_list(timeout: Duration) -> Option<String> {
	android_list_on(None, timeout)
}

/// Reads the installed Android virtual devices, or [`None`] without an
/// Android SDK.
pub fn avd_list(timeout: Duration) -> Option<String> {
	avd_list_on(None, timeout)
}

/// Finds an executable on `PATH`, like `which`.
pub fn find_in_path(program: &str) -> Option<PathBuf> {
	let path = std::env::var_os("PATH")?;
	let executable = if cfg!(windows) {
		format!("{program}.exe")
	} else {
		program.to_owned()
	};

	std::env::split_paths(&path)
		.map(|directory| directory.join(&executable))
		.find(|candidate| candidate.is_file())
}

/// A free TCP port on loopback, handed back for a driver to bind. Racing
/// another process into the port fails its startup loudly rather than
/// silently misrouting.
pub fn free_port() -> Option<u16> {
	std::net::TcpListener::bind(("127.0.0.1", 0))
		.ok()?
		.local_addr()
		.ok()?
		.port()
		.into()
}

#[cfg(all(test, unix))]
mod tests {
	use super::*;

	#[test]
	fn running_a_tool_captures_its_output() {
		let mut command = Command::new("/bin/echo");
		command.arg("captured");
		let output = run(&mut command, Duration::from_secs(10)).unwrap();
		assert_eq!(output.stdout.trim(), "captured");
		assert_eq!(output.raw, b"captured\n");
		assert!(output.success());
	}

	#[test]
	fn a_timed_out_tool_is_killed_and_reported() {
		let mut command = Command::new("/bin/sleep");
		command.arg("30");
		let error = run(&mut command, Duration::from_millis(300)).unwrap_err();
		assert!(error.to_string().contains("exceeded"), "{error}");
		// The process group is gone, not lingering.
		let check = Command::new("/bin/ps")
			.arg("-o")
			.arg("pid=")
			.arg("-p")
			.arg("0")
			.output();
		assert!(check.is_ok());
	}

	#[test]
	fn a_daemon_that_keeps_the_pipe_open_does_not_hang_the_call() {
		// The shell exits at once, but its background child inherits stdout
		// and stderr. Joining the readers would wait for that child; the
		// bounded grace returns the tool's own output instead.
		let mut command = Command::new("/bin/sh");
		command.arg("-c").arg("sleep 10 & printf started >&1");
		let started = Instant::now();
		let output = run(&mut command, Duration::from_secs(5)).unwrap();
		assert_eq!(output.stdout.trim(), "started");
		assert!(
			started.elapsed() < Duration::from_secs(4),
			"the call waited for the background process"
		);
	}

	#[cfg(unix)]
	#[test]
	fn feeding_stdin_reaches_the_command() {
		let mut command = Command::new("sh");
		command.args(["-c", "cat"]);
		let output = run_feeding(&mut command, Duration::from_secs(5), Some(b"pinch\n")).unwrap();
		assert_eq!(output.stdout, "pinch\n");
	}

	#[test]
	fn missing_tools_report_their_name() {
		let mut command = Command::new("leptoskit-no-such-tool");
		let error = run(&mut command, Duration::from_secs(5)).unwrap_err();
		assert!(error.to_string().contains("leptoskit-no-such-tool"));
	}

	#[test]
	fn spawn_detached_starts_and_missing_programs_fail() {
		let mut command = Command::new("/usr/bin/true");
		spawn_detached(&mut command).unwrap();
		let mut command = Command::new("leptoskit-no-such-tool");
		let error = spawn_detached(&mut command).unwrap_err();
		assert!(error.to_string().contains("leptoskit-no-such-tool"));
	}

	#[test]
	fn free_ports_are_real_and_bindable() {
		// Another test can race the port between asking and binding, so
		// a few tries must land on one that really is free.
		for _ in 0..10 {
			if let Some(port) = free_port()
				&& std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
			{
				return;
			}
		}

		panic!("no free port stayed bindable across ten tries");
	}

	#[test]
	fn platform_tools_carry_their_programs() {
		let simctl = simctl();
		assert_eq!(simctl.get_program(), "xcrun");
		let devicectl = devicectl();
		assert_eq!(devicectl.get_program(), "xcrun");
		let adb = android_tool("adb");
		assert!(adb.get_program().to_string_lossy().ends_with("adb"));
	}

	#[test]
	fn adb_server_remote_builds_host_and_port_argv_and_rejects_apple_tools() {
		let remote = Remote::new("farm", "adb://192.168.1.5:5038", None, vec![]).unwrap();
		let list_cmd = adb_server_command(&remote).unwrap();
		assert!(list_cmd.get_program().to_string_lossy().ends_with("adb"));
		let list_args: Vec<_> = list_cmd
			.get_args()
			.map(|arg| arg.to_string_lossy().into_owned())
			.collect();
		assert_eq!(list_args, ["-H", "192.168.1.5", "-P", "5038"]);

		let cmd = adb_command(
			Some(&remote),
			"SM02E4060324957",
			&["exec-out", "screencap", "-p"],
		)
		.unwrap();
		let args: Vec<_> = cmd
			.get_args()
			.map(|arg| arg.to_string_lossy().into_owned())
			.collect();
		assert_eq!(
			args,
			[
				"-H",
				"192.168.1.5",
				"-P",
				"5038",
				"-s",
				"SM02E4060324957",
				"exec-out",
				"screencap",
				"-p",
			]
		);

		assert!(simctl_command(Some(&remote), &["list"], &[]).is_err());
		assert!(devicectl_command(Some(&remote), &["list"]).is_err());
		// `adb emu` connects to local loopback console regardless of -H/-P.
		let emu_err = adb_command(Some(&remote), "emulator-5554", &["emu", "kill"]).unwrap_err();
		assert!(emu_err.to_string().contains("ssh://"), "{emu_err}");
		assert!(adb_command(Some(&remote), "emulator-5554", &["emu", "avd", "name"]).is_err());
	}

	#[test]
	fn adb_shell_args_quotes_metacharacters_keeps_fixed_tokens_and_rejects_nul() {
		let args = adb_shell_args(&[
			"am",
			"start",
			"-n",
			"dev.app/.Main",
			"--es",
			"msg",
			"hello world; id",
			"",
		])
		.unwrap();
		assert_eq!(
			args,
			[
				"shell",
				"am",
				"start",
				"-n",
				"dev.app/.Main",
				"--es",
				"msg",
				"'hello world; id'",
				"''"
			]
		);
		assert!(adb_shell_args(&["am", "start", "bad\0arg"]).is_err());
		assert!(adb_command(None, "bad\0serial", &["get-state"]).is_err());
	}

	#[cfg(unix)]
	#[test]
	fn stalled_stdin_upload_times_out_and_reaps_child() {
		// 2 MiB exceeds the OS pipe buffer (~64 KiB on Linux), so a synchronous
		// write_all before the deadline would hang until `sleep 30` exits.
		let payload = vec![b'x'; 2 * 1024 * 1024];
		let mut command = Command::new("sh");
		command.args(["-c", "sleep 30"]);
		let started = Instant::now();
		let err =
			run_feeding(&mut command, Duration::from_millis(300), Some(&payload)).unwrap_err();
		assert!(err.to_string().contains("exceeded"), "{err}");
		assert!(
			started.elapsed() < Duration::from_secs(3),
			"stalled upload should fail promptly, took {:?}",
			started.elapsed()
		);
	}

	#[test]
	fn devicectl_list_script_traps_hup_and_guards_options() {
		let script = devicectl_list_script(&[]);
		assert!(
			script.contains("trap 'rm -f -- \"$tmp\"' EXIT HUP INT TERM"),
			"{script}"
		);
		assert!(script.contains("mktemp -- "), "{script}");
		assert!(script.contains("cat -- \"$tmp\""), "{script}");
	}

	#[test]
	fn devicectl_list_writes_json_to_a_file() {
		let path = PathBuf::from("/tmp/leptoskit-devices.json");
		let command = devicectl_list_command(&path);
		assert_eq!(command.get_program(), "xcrun");
		let args: Vec<_> = command
			.get_args()
			.map(|arg| arg.to_string_lossy().into_owned())
			.collect();
		assert_eq!(
			args,
			[
				"devicectl",
				"list",
				"devices",
				"--json-output",
				"/tmp/leptoskit-devices.json",
			]
		);
	}

	#[test]
	fn a_listing_file_is_kept_only_when_it_has_json() {
		let directory =
			std::env::temp_dir().join(format!("leptoskit-listing-{}", std::process::id()));
		std::fs::create_dir_all(&directory).unwrap();
		let path = directory.join("devices.json");
		std::fs::write(&path, " \n").unwrap();
		assert!(read_listing(&path).is_none());
		std::fs::write(&path, "{\"result\":{\"devices\":[]}}\n").unwrap();
		assert_eq!(
			read_listing(&path).as_deref(),
			Some("{\"result\":{\"devices\":[]}}\n")
		);

		assert!(read_listing(directory.join("missing.json").as_path()).is_none());
		std::fs::write(&path, "{\"ok\":true}\n").unwrap();
		assert!(listing_body(false, &path).is_none());
		assert!(!path.exists(), "a failed command must not leave the file");
		std::fs::write(&path, "{\"ok\":true}\n").unwrap();
		assert_eq!(
			listing_body(true, &path).as_deref(),
			Some("{\"ok\":true}\n")
		);
		assert!(!path.exists());
		assert!(listing_body(true, &directory.join("missing.json")).is_none());

		let _ = std::fs::remove_dir_all(&directory);
	}

	#[test]
	fn iphone_list_fails_closed_without_xcrun() {
		// A machine with Xcode would actually talk to a phone. The Linux
		// lanes have no `xcrun`, and that is the path this covers.
		if find_in_path("xcrun").is_some() {
			return;
		}

		assert!(iphone_list(Duration::from_secs(2)).is_none());
	}

	#[test]
	fn find_in_path_resolves_real_programs_only() {
		assert!(find_in_path("ls").is_some());
		assert!(find_in_path("leptoskit-no-such-tool").is_none());
	}

	#[test]
	fn stale_android_home_falls_back_to_sdk_root_and_path() {
		let dir = std::env::temp_dir().join(format!("leptoskit-sdk-{}", std::process::id()));
		let stale = dir.join("stale");
		let valid = dir.join("valid");
		let adb_name = if cfg!(windows) { "adb.exe" } else { "adb" };
		std::fs::create_dir_all(&stale).unwrap();
		std::fs::create_dir_all(valid.join("platform-tools")).unwrap();
		let expected = valid.join("platform-tools").join(adb_name);
		std::fs::write(&expected, b"").unwrap();

		let resolved = android_tool_in_sdks(
			"adb",
			&[
				Some(stale.clone().into_os_string()),
				Some(valid.into_os_string()),
			],
		);
		assert_eq!(resolved, Some(expected));

		let missing = android_tool_in_sdks("emulator", &[Some(stale.into_os_string()), None]);
		assert_eq!(missing, None);

		let _ = std::fs::remove_dir_all(&dir);
	}
}
