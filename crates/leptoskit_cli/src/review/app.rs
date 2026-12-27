//! Runs one version of the app under `leptoskit dev`, and tells the room how
//! its builds go.

use std::collections::VecDeque;
use std::fs::File;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Write as _;
use std::net::IpAddr;
use std::net::Ipv4Addr;
use std::net::SocketAddr;
use std::path::Path;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::Context;
use anyhow::Result;
use leptoskit_review::Action;
use leptoskit_review::BuildState;
use leptoskit_review::By;
use leptoskit_review::Side;

use super::phone::Guests;
use super::server::Shared;
use super::side::HUB;
use crate::dev::progress;
use crate::dev::progress::Progress;

/// How many of the newest lines are kept to say why a build failed.
const KEPT_LINES: usize = 400;

/// The longest reason shown, in characters.
const MAX_REASON: usize = 1_200;

/// How long the last of a build's output takes to come in.
const SETTLE: Duration = Duration::from_millis(100);

/// How long a version has to stop: it stops its server and database itself.
const GRACE: Duration = Duration::from_secs(8);

/// One version's process, stopped when this is dropped.
pub(super) struct App {
	child: Child,
	reader: Option<JoinHandle<()>>,
}

impl App {
	/// Asks it to stop, without waiting until it has: two versions stop as
	/// fast as one that way.
	pub(super) fn ask_to_stop(&mut self) {
		crate::server::terminate(&mut self.child);
	}
}

impl Drop for App {
	fn drop(&mut self) {
		crate::server::stop_gracefully(&mut [&mut self.child], GRACE);

		if let Some(reader) = self.reader.take() {
			let _ = reader.join();
		}
	}
}

/// How the versions are run.
#[derive(Clone, Copy)]
pub(super) struct Options {
	/// Build for phones as well.
	pub(super) phones: bool,
	/// Use the environment as it is, instead of the project's secrets.
	pub(super) no_secrets: bool,
}

/// Starts the version in `dir`, writing what it prints to `log`. The
/// receiver hears once, when the first build runs or has failed.
pub(super) fn start(
	shared: &Arc<Shared>,
	side: Side,
	dir: &Path,
	log: &Path,
	options: Options,
) -> Result<(App, mpsc::Receiver<()>)> {
	let port = free_port()?;
	let mut command = Command::new(
		std::env::current_exe().context("couldn't find this program to run the app with")?,
	);
	command
		.current_dir(dir)
		.args(["dev", "--platform", "web", "--progress"])
		.args(["--port", &port.to_string()])
		.args(["--devtools-hub", HUB])
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped());

	if !options.phones {
		command.arg("--no-phone-guests");
	}

	if options.no_secrets {
		command.arg("--no-secrets");
	}

	// One target directory for both versions would have each build replace
	// the other's files under the same names.
	if side == Side::Before
		&& let Some(target) = std::env::var_os("CARGO_TARGET_DIR").filter(|dir| !dir.is_empty())
	{
		command.env(
			"CARGO_TARGET_DIR",
			Path::new(&target).join("leptoskit-review-before"),
		);
	}

	let mut child = command
		.spawn()
		.with_context(|| format!("couldn't start the {side} version"))?;
	let stdout = child.stdout.take().context("the app has no output")?;
	let stderr = child.stderr.take().context("the app has no output")?;
	let output = Arc::new(Output::new(log)?);
	let errors = {
		let output = Arc::clone(&output);
		std::thread::spawn(move || {
			for line in lines(stderr) {
				output.write(&line);
			}
		})
	};
	let (first, heard) = mpsc::channel();
	let shared = Arc::clone(shared);
	report(&shared, side, BuildState::Building);
	let reader = std::thread::spawn(move || {
		let mut runs = false;

		for line in lines(stdout) {
			let Some(step) = progress::read(&line) else {
				output.write(&line);
				continue;
			};

			match step {
				Progress::Web { address } => {
					shared.served(side).answers_at(reachable(address));
				}
				Progress::Building => {
					output.start_over();
					report(&shared, side, BuildState::Building);
				}
				Progress::Ready => {
					runs = true;
					report(&shared, side, BuildState::Ready);
					let _ = first.send(());
				}
				Progress::Failed { reason } => {
					// The compiler's words come in on the other pipe.
					std::thread::sleep(SETTLE);
					report(
						&shared,
						side,
						BuildState::Failed {
							reason: output.error().unwrap_or_else(|| shorten(&reason)),
						},
					);
				}
				Progress::Guests { port, token, .. } => {
					shared.served(side).has_guests(Guests { port, token });
				}
			}
		}

		// The output ends when the process does. One that never ran the app
		// has said why.
		let _ = errors.join();

		if !runs {
			report(
				&shared,
				side,
				BuildState::Failed {
					reason: output.why(),
				},
			);
		}

		let _ = first.send(());
	});

	Ok((
		App {
			child,
			reader: Some(reader),
		},
		heard,
	))
}

/// Says that a version from before the review was started again is gone, so
/// nobody waits in front of an app that isn't there.
pub(super) fn forget(shared: &Shared) {
	for side in Side::ALL {
		if shared.room().build(side).runs() {
			report(shared, side, BuildState::Stopped);
		}
	}
}

fn report(shared: &Shared, side: Side, state: BuildState) {
	match &state {
		BuildState::Ready => crate::ui::success(format_args!("the {side} version runs")),
		BuildState::Failed { reason } => crate::ui::tagged_error(
			side,
			format_args!("the {side} version didn't build: {reason}"),
		),
		BuildState::Building => {
			crate::ui::tagged(side, format_args!("building the {side} version"));
		}
		BuildState::Stopped => {}
	}

	// Only a review with ten thousand entries refuses.
	if let Err(refused) = shared.act(By::System, Action::Build { side, state }) {
		crate::ui::warning(refused);
	}
}

/// Lines of output, with anything that isn't text replaced.
fn lines(output: impl std::io::Read) -> impl Iterator<Item = String> {
	BufReader::new(output)
		.split(b'\n')
		.map_while(Result::ok)
		.map(|line| String::from_utf8_lossy(&line).trim_end().to_owned())
}

/// What a version printed: all of it in a file, and the end of it here.
struct Output {
	file: Mutex<File>,
	recent: Mutex<VecDeque<String>>,
}

impl Output {
	fn new(path: &Path) -> Result<Self> {
		if let Some(parent) = path.parent() {
			std::fs::create_dir_all(parent)?;
		}

		let file =
			File::create(path).with_context(|| format!("couldn't write {}", path.display()))?;
		Ok(Self {
			file: Mutex::new(file),
			recent: Mutex::new(VecDeque::new()),
		})
	}

	fn write(&self, line: &str) {
		// A full disk shouldn't stop the review.
		let _ = writeln!(
			self.file.lock().unwrap_or_else(PoisonError::into_inner),
			"{line}"
		);
		let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);

		if recent.len() == KEPT_LINES {
			recent.pop_front();
		}

		recent.push_back(line.to_owned());
	}

	/// Forgets what an earlier build said.
	fn start_over(&self) {
		self.recent
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.clear();
	}

	/// The first error and what follows it. The last one only says that there
	/// were others.
	fn error(&self) -> Option<String> {
		let recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
		let from = recent
			.iter()
			.position(|line| line.trim_start().to_lowercase().starts_with("error"))?;
		Some(joined(recent.iter().skip(from)))
	}

	/// Why it ended: its first error, or the last few lines.
	fn why(&self) -> String {
		if let Some(error) = self.error() {
			return error;
		}

		let recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);

		if recent.is_empty() {
			"it stopped without saying why".to_owned()
		} else {
			joined(recent.iter().skip(recent.len().saturating_sub(8)))
		}
	}
}

/// Lines as one text, without the ones about what was built meanwhile.
fn joined<'line>(lines: impl Iterator<Item = &'line String>) -> String {
	let text = lines
		.filter(|line| !line.trim_start().starts_with("Compiling "))
		.cloned()
		.collect::<Vec<_>>()
		.join("\n");
	shorten(text.trim_end())
}

fn shorten(reason: &str) -> String {
	if reason.chars().count() <= MAX_REASON {
		return reason.to_owned();
	}

	let start: String = reason.chars().take(MAX_REASON - 1).collect();
	format!("{start}…")
}

/// Where this machine reaches a server that listens on `address`.
fn reachable(address: SocketAddr) -> SocketAddr {
	match address.ip() {
		IpAddr::V4(ip) if ip.is_unspecified() => {
			SocketAddr::from((Ipv4Addr::LOCALHOST, address.port()))
		}
		IpAddr::V6(ip) if ip.is_unspecified() => {
			SocketAddr::from((Ipv4Addr::LOCALHOST, address.port()))
		}
		_ => address,
	}
}

fn free_port() -> Result<u16> {
	let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
		.context("couldn't find a free port for the app")?;
	Ok(listener.local_addr()?.port())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_failed_build_is_explained_by_its_first_error() {
		let dir = tempfile::tempdir().unwrap();
		let output = Output::new(&dir.path().join("logs/after.log")).unwrap();
		assert_eq!(output.why(), "it stopped without saying why");

		for line in [
			"   Compiling shop v0.1.0",
			"error[E0425]: cannot find value `pin`",
			"  --> src/lib.rs:4:2",
			"",
			"error: could not compile `shop`",
			"see the lines above",
		] {
			output.write(line);
		}

		assert_eq!(
			output.why(),
			"error[E0425]: cannot find value `pin`\n  --> src/lib.rs:4:2\n\nerror: could not \
			 compile `shop`\nsee the lines above"
		);
		let log = std::fs::read_to_string(dir.path().join("logs/after.log")).unwrap();
		assert_eq!(log.lines().count(), 6);

		output.start_over();
		output.write("stopped by the system");
		assert_eq!(output.error(), None);
		assert_eq!(output.why(), "stopped by the system");
	}

	#[test]
	fn a_server_on_every_address_is_reached_on_this_one() {
		let every: SocketAddr = "0.0.0.0:3000".parse().unwrap();
		assert_eq!(reachable(every), "127.0.0.1:3000".parse().unwrap());
		let one: SocketAddr = "192.168.1.4:3000".parse().unwrap();
		assert_eq!(reachable(one), one);
	}
}
