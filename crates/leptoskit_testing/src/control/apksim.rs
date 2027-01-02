//! Android runtime selection and Google's experimental Android CLI simulator.

use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use serde::Deserialize;
use serde::Serialize;

use super::Error;
use super::remote::Remote;
use super::tools;

#[cfg(test)]
mod tests;
mod views;

const CONSOLE_PORTS: std::ops::RangeInclusive<u16> = 5554..=5682;
const REGISTRATION_INTERVAL: Duration = Duration::from_millis(250);

/// Which local Android process to start. Omission requests automatic selection.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Runtime {
	/// Google's single-app Android 17 simulator.
	Apksim,
	/// The full Android SDK emulator.
	Emulator,
}

impl std::str::FromStr for Runtime {
	type Err = Error;

	fn from_str(value: &str) -> Result<Self, Error> {
		match value {
			"apksim" => Ok(Self::Apksim),
			"emulator" => Ok(Self::Emulator),
			_ => Err(Error::Configuration(format!(
				"unknown Android runtime {value:?}, expected apksim or emulator"
			))),
		}
	}
}

/// Whether this host can run the Android CLI's apksim pack.
pub const SUPPORTED: bool = cfg!(any(
	all(target_os = "macos", target_arch = "aarch64"),
	all(target_os = "linux", target_arch = "x86_64")
));

/// Location of Google's CLI, without downloading a pack or sending metrics.
pub fn cli() -> Option<PathBuf> {
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;
		let path = std::env::var_os("PATH")?;
		std::env::split_paths(&path)
			.map(|dir| dir.join("android"))
			.find(|candidate| {
				candidate.metadata().is_ok_and(|metadata| {
					metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
				})
			})
	}
	#[cfg(not(unix))]
	tools::find_in_path("android")
}

/// Checks the CLI's command list without installing or running the pack.
pub fn advertised() -> bool {
	let mut help = Command::new("android");
	help.env("ANDROID_CLI_APKSIM", "1")
		.args(["--no-metrics", "--help"]);
	tools::run(&mut help, Duration::from_secs(10)).is_ok_and(|output| {
		output.success()
			&& output
				.stdout
				.lines()
				.any(|line| line.split_whitespace().next() == Some("apksim"))
	})
}

/// A requirement of a launch that the single-APK simulator cannot satisfy.
#[derive(Clone, Copy, Debug)]
pub enum Requirement {
	/// A named Android Virtual Device.
	Avd,
	/// Android Debug Bridge or SSH on a different machine.
	Remote,
	/// Firebase or another Google Play service.
	PlayServices,
	/// A Wear OS or Quest host.
	Specialized,
	/// Running a standalone test executable in a device shell.
	Shell,
}

impl Requirement {
	fn reason(self) -> &'static str {
		match self {
			Self::Avd => "an AVD was specified",
			Self::Remote => "the target is remote",
			Self::PlayServices => "the project needs Google Play services",
			Self::Specialized => "Wear OS and Quest require their own Android environment",
			Self::Shell => "standalone test binaries require an Android shell",
		}
	}
}

/// Reads the environment only if a command did not specify a runtime.
///
/// # Errors
/// Returns an error for an unknown runtime name.
pub fn preference(flag: Option<Runtime>) -> Result<Option<Runtime>, Error> {
	if flag.is_some() {
		return Ok(flag);
	}

	std::env::var_os("LEPTOSKIT_ANDROID_RUNTIME")
		.map(|value| value.to_string_lossy().parse())
		.transpose()
}

/// Chooses one runtime for a new launch and explains automatic fallback.
///
/// # Errors
/// An explicit apksim request cannot be satisfied.
pub fn select(flag: Option<Runtime>, requirement: Option<Requirement>) -> Result<Runtime, Error> {
	choose(
		preference(flag)?,
		requirement,
		SUPPORTED,
		cli().is_some(),
		advertised,
	)
}

fn choose(
	preference: Option<Runtime>,
	requirement: Option<Requirement>,
	supported: bool,
	installed: bool,
	advertises_apksim: impl FnOnce() -> bool,
) -> Result<Runtime, Error> {
	if preference == Some(Runtime::Emulator) {
		return Ok(Runtime::Emulator);
	}

	let reason = if let Some(need) = requirement {
		need.reason()
	} else if !supported {
		"apksim needs Apple Silicon macOS or x86_64 Linux"
	} else if !installed {
		"Google's android CLI is missing from PATH"
	} else if !advertises_apksim() {
		"the Android CLI does not advertise apksim. Run `android update`"
	} else {
		return Ok(Runtime::Apksim);
	};

	if preference.is_some() {
		return Err(unsupported(reason));
	}

	eprintln!("Using the Android Emulator because {reason}.");
	Ok(Runtime::Emulator)
}

pub(super) fn unsupported(reason: &str) -> Error {
	Error::Configuration(format!(
		"apksim cannot do this because {reason}. Use `lk device boot --android-runtime emulator` instead."
	))
}

/// Starts a command through Google's flag-gated wrapper with analytics disabled.
pub fn command() -> Command {
	let mut command = Command::new("android");
	command
		.env("ANDROID_CLI_APKSIM", "1")
		.args(["--no-metrics", "apksim", "--"]);
	ensure_utf8_locale(&mut command);
	command
}

/// Ensures `android-cli` (a `GraalVM` native-image wrapper) uses a UTF-8 locale
/// on headless Linux/SSH hosts where `LANG`/`LC_CTYPE` default to `POSIX`,
/// which otherwise corrupts non-ASCII arguments and JSON output into `?`.
fn ensure_utf8_locale(command: &mut Command) {
	let active = std::env::var("LC_ALL")
		.ok()
		.filter(|value| !value.is_empty())
		.or_else(|| {
			std::env::var("LC_CTYPE")
				.ok()
				.filter(|value| !value.is_empty())
		})
		.or_else(|| std::env::var("LANG").ok().filter(|value| !value.is_empty()));

	if active.as_deref().is_some_and(is_utf8_locale) {
		return;
	}

	command.env("LC_CTYPE", "C.UTF-8").env("LANG", "C.UTF-8");

	if std::env::var_os("LC_ALL").is_some_and(|value| !value.is_empty()) {
		command.env("LC_ALL", "C.UTF-8");
	}
}

fn is_utf8_locale(locale: &str) -> bool {
	let lowered = locale.to_ascii_lowercase();
	lowered.contains("utf-8") || lowered.contains("utf8")
}

fn run(args: &[&str], timeout: Duration) -> Result<tools::ToolOutput, Error> {
	let output = tools::run(command().args(args), timeout)?;

	if output.success() {
		return Ok(output);
	}

	let needs_running_app = args
		.first()
		.is_some_and(|sub| matches!(*sub, "ctl" | "input" | "screenshot" | "rotate"));

	if output.code == Some(3) && needs_running_app {
		return Err(no_running_app_error());
	}

	Err(Error::Tool {
		name: "apksim".into(),
		detail: output.failure(),
	})
}

fn no_running_app_error() -> Error {
	Error::Configuration(
		"no app is running on apksim (apksim has no home screen); launch an installed app first \
		 with `lk device open <package> --device <serial>` (run `lk device apps` to list installed \
		 apps)"
			.into(),
	)
}

fn available(port: u16, devices: &str) -> bool {
	CONSOLE_PORTS.contains(&port)
		&& port.is_multiple_of(2)
		&& !devices
			.lines()
			.any(|line| line.split_whitespace().next() == Some(&format!("emulator-{port}")))
		&& TcpListener::bind(("127.0.0.1", port)).is_ok()
		&& TcpListener::bind(("127.0.0.1", port + 1)).is_ok()
}

fn state_file(serial: &str) -> Result<PathBuf, Error> {
	let port = serial
		.strip_prefix("emulator-")
		.and_then(|s| s.parse::<u16>().ok())
		.ok_or_else(|| Error::Configuration("invalid apksim serial".into()))?;
	let directory = std::env::home_dir()
		.ok_or_else(|| Error::Configuration("apksim needs a home directory".into()))?
		.join(".leptoskit/apksim");
	Ok(directory.join(format!("{port}.json")))
}

#[derive(Serialize, Deserialize)]
struct Owner {
	pid: u32,
	instance: String,
}

fn registered(listing: &str, serial: &str) -> bool {
	super::inventory::parse_android(listing)
		.iter()
		.any(|device| {
			device.id == serial
				&& device.state == "device"
				&& device.kind == super::inventory::DeviceKind::AndroidApksim
		})
}

fn launch(port: u16, instance: &str, headless: bool) -> Command {
	let mut command = command();
	command.args([
		"adbd",
		"--port",
		&(port + 1).to_string(),
		"--instance",
		instance,
	]);

	if headless {
		command.arg("--headless");
	}

	command
}

fn choose_port(requested: Option<u16>, timeout: Duration) -> Result<u16, Error> {
	let listing = tools::android_list(timeout)
		.ok_or_else(|| Error::Configuration("cannot list adb devices".into()))?;

	CONSOLE_PORTS
		.step_by(2)
		.find(|&port| requested.is_none_or(|wanted| wanted == port) && available(port, &listing))
		.ok_or_else(|| {
			Error::Configuration(
				"apksim needs a free even emulator port between 5554 and 5682".into(),
			)
		})
}

fn instance_name(port: u16) -> String {
	let nonce = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.unwrap_or_default()
		.as_nanos();

	format!("lk-{port}-{nonce:x}")
}

/// Boots a detached, separately named adbd and returns its verified serial.
///
/// # Errors
/// No free port, failed registration or failure to save shutdown identity.
pub fn boot(port: Option<u16>, headless: bool, timeout: Duration) -> Result<String, Error> {
	let port = choose_port(port, timeout)?;
	let serial = format!("emulator-{port}");
	let path = state_file(&serial)?;

	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent)?;
	}

	let instance = instance_name(port);
	let mut child = tools::spawn_detached_child(&mut launch(port, &instance, headless))?;
	let result = wait_for_registration(&mut child, &serial, &instance, timeout).and_then(|()| {
		let owner = Owner {
			pid: child.id(),
			instance,
		};
		fs::write(path, serde_json::to_vec(&owner)?)?;
		Ok(serial)
	});

	if result.is_err() && child.try_wait()?.is_none() {
		tools::terminate_child(&mut child)?;
		child.wait()?;
	}

	result
}

/// Check the instance name because a competing boot can register the same serial.
fn wait_for_registration(
	child: &mut std::process::Child,
	serial: &str,
	instance: &str,
	timeout: Duration,
) -> Result<(), Error> {
	let deadline = Instant::now() + timeout;

	loop {
		if let Some(status) = child.try_wait()? {
			return Err(Error::Tool {
				name: "apksim adbd".into(),
				detail: format!("exited ({status}) before {serial} was ready"),
			});
		}

		if let Some(listing) = tools::android_list(Duration::from_secs(3))
			&& registered(&listing, serial)
			&& pinned_instance(serial, Duration::from_secs(3))? == instance
		{
			return Ok(());
		}

		if Instant::now() >= deadline {
			return Err(Error::Timeout(format!("waiting for apksim {serial}")));
		}

		std::thread::sleep(REGISTRATION_INTERVAL);
	}
}

fn pinned_instance(serial: &str, timeout: Duration) -> Result<String, Error> {
	let mut command = tools::adb_shell_command(None, serial, &["getprop", "ro.droidsim.instance"])?;
	Ok(tools::run_checked(None, "adb", &mut command, timeout)?
		.stdout
		.trim()
		.to_owned())
}

/// Identifies a local endpoint by adb transport, never by serial prefix alone.
///
/// # Errors
/// An apksim transport is remote or its instance cannot be identified.
pub fn instance(
	remote: Option<&Remote>,
	serial: &str,
	timeout: Duration,
) -> Result<Option<String>, Error> {
	if !serial.starts_with("emulator-") {
		return Ok(None);
	}

	let listing = tools::android_list_on(remote, timeout)
		.ok_or_else(|| Error::Configuration(format!("cannot identify Android device {serial}")))?;

	if !super::inventory::parse_android(&listing)
		.iter()
		.any(|device| {
			device.id == serial && device.kind == super::inventory::DeviceKind::AndroidApksim
		}) {
		return Ok(None);
	}

	if remote.is_some() {
		return Err(unsupported("the apksim endpoint is remote"));
	}

	let pinned = pinned_instance(serial, timeout)?;

	if !pinned.is_empty() {
		return Ok(Some(pinned));
	}

	// An adbd started outside LeptosKit without --instance uses the package
	// name for its running app and the default store for installed packages.
	let mut command = tools::adb_shell_command(None, serial, &["dumpsys", "activity"])?;
	let output = tools::run_checked(None, "adb", &mut command, timeout)?;
	Ok(Some(
		running_package(&output.stdout)
			.unwrap_or("default")
			.to_owned(),
	))
}

fn running_package(activity: &str) -> Option<&str> {
	activity.lines().find_map(|line| {
		line.trim()
			.strip_prefix("realActivity=")?
			.split_once('/')
			.map(|(package, _)| package)
	})
}

/// Both the adb serial and the PID can be reused. Verify the instance name
/// and the wrapper's process group before sending a signal to the group.
#[cfg(unix)]
pub(super) fn shutdown(serial: &str, instance: &str, timeout: Duration) -> Result<(), Error> {
	use rustix::process::{Pid, Signal, kill_process_group};

	let path = state_file(serial)?;
	let bytes = fs::read(&path).map_err(|error| {
		Error::Configuration(format!(
			"cannot verify that LeptosKit started apksim {serial}: {error}"
		))
	})?;
	let owner: Owner = serde_json::from_slice(&bytes)?;

	if !instance.starts_with("lk-") || owner.instance != instance || owner.pid <= 1 {
		return Err(Error::Configuration(format!(
			"refusing to stop an unowned apksim instance on {serial}"
		)));
	}

	let pid = i32::try_from(owner.pid)
		.ok()
		.and_then(Pid::from_raw)
		.ok_or_else(|| Error::Configuration("invalid apksim PID".into()))?;

	let identity = tools::run_checked(
		None,
		"ps",
		Command::new("ps").args(["-ww", "-p", &owner.pid.to_string(), "-o", "pgid=,command="]),
		timeout,
	)?;

	let mut words = identity.stdout.split_whitespace();
	let group = words.next().and_then(|word| word.parse::<u32>().ok());
	let argv = words.collect::<Vec<_>>();

	if group != Some(owner.pid)
		|| !argv
			.windows(4)
			.any(|args| args == ["--no-metrics", "apksim", "--", "adbd"])
		|| !argv.windows(2).any(|pair| pair == ["--instance", instance])
	{
		return Err(Error::Configuration(
			"refusing to stop a different process at the recorded apksim PID".into(),
		));
	}

	// adbd handles TERM by closing its apps. The wrapper shares its private group.
	kill_process_group(pid, Signal::TERM).map_err(std::io::Error::from)?;
	let deadline = Instant::now() + timeout;

	loop {
		if let Some(listing) = tools::android_list(Duration::from_secs(3))
			&& !registered(&listing, serial)
		{
			break;
		}

		if Instant::now() >= deadline {
			return Err(Error::Timeout(format!(
				"waiting for apksim {serial} to stop"
			)));
		}

		std::thread::sleep(Duration::from_millis(100));
	}

	fs::remove_file(path)?;
	remove_sandbox(instance);
	Ok(())
}

/// Ephemeral per-boot sandboxes hold unpacked APKs and caches in `~/.apksim/run/`.
#[cfg(unix)]
fn remove_sandbox(instance: &str) {
	if let Some(home) = std::env::home_dir()
		&& instance.starts_with("lk-")
		&& !instance.contains(['/', '\\'])
	{
		let _ = fs::remove_dir_all(home.join(".apksim/run").join(instance));
	}
}

#[cfg(not(unix))]
pub(super) fn shutdown(_: &str, _: &str, _: Duration) -> Result<(), Error> {
	Err(unsupported("this host cannot run apksim"))
}

/// Wait for the real activity, rather than adbd's permanent idle window.
///
/// # Errors
/// The window failed to appear or droidsim could not be reached.
pub fn wait_for_focus(instance: &str, package: &str, timeout: Duration) -> Result<(), Error> {
	let deadline = Instant::now() + timeout;

	loop {
		let output = tools::run(
			command().args(["dumpsys", "--instance", instance, "window"]),
			deadline.saturating_duration_since(Instant::now()),
		)?;

		if output.success()
			&& output.stdout.lines().any(|line| {
				line.trim().starts_with("mCurrentFocus=Window{")
					&& line
						.split_whitespace()
						.last()
						.is_some_and(|s| s.split_once('/').is_some_and(|(name, _)| name == package))
			}) {
			return Ok(());
		}

		if !output.success() && output.code != Some(3) {
			return Err(Error::Tool {
				name: "apksim dumpsys".into(),
				detail: output.failure(),
			});
		}

		if Instant::now() >= deadline {
			return Err(Error::Timeout(format!(
				"waiting for {package} to take focus in apksim"
			)));
		}

		std::thread::sleep(Duration::from_millis(100));
	}
}

pub(super) fn activity(instance: &str, package: &str, timeout: Duration) -> Result<String, Error> {
	if package.contains('/') {
		return Ok(package.to_owned());
	}
	let store = if instance == package {
		"default"
	} else {
		instance
	};

	let output = run(&["list", "--instance", store, "--json"], timeout)?;
	launcher(&output.stdout, package)
}

fn launcher(text: &str, package: &str) -> Result<String, Error> {
	#[derive(Deserialize)]
	struct Package {
		#[serde(rename = "packageName")]
		name: String,
		activities: Vec<Activity>,
	}
	#[derive(Deserialize)]
	struct Activity {
		name: String,
		main: bool,
		launcher: bool,
		exported: bool,
	}
	// Engine diagnostics can precede the JSON, including bracketed log tags.
	let packages = text
		.match_indices('[')
		.find_map(|(start, _)| serde_json::from_str::<Vec<Package>>(&text[start..]).ok())
		.ok_or_else(|| Error::Response("missing apksim package list".into()))?;
	let activity = packages
		.into_iter()
		.find(|entry| entry.name == package)
		.and_then(|entry| {
			entry
				.activities
				.into_iter()
				.find(|activity| activity.main && activity.launcher && activity.exported)
		})
		.ok_or_else(|| {
			Error::Configuration(format!("no launcher activity for {package} on apksim"))
		})?;
	Ok(format!("{package}/{}", activity.name))
}

/// Free the instance for an install or launch. A normal open keeps the
/// requested app alive, but a reinstall or forced restart must stop it too.
/// Otherwise adbd can block for 30 seconds or refuse to switch packages.
///
/// # Errors
/// The running package could not be identified or stopped.
pub fn stop_running(instance: &str, keep: Option<&str>, timeout: Duration) -> Result<(), Error> {
	let output = tools::run(
		command().args(["dumpsys", "--instance", instance, "activity"]),
		timeout,
	)?;

	if output.code == Some(3) {
		return Ok(());
	}

	if !output.success() {
		return Err(Error::Tool {
			name: "apksim dumpsys".into(),
			detail: output.failure(),
		});
	}

	let package = running_package(&output.stdout)
		.ok_or_else(|| Error::Response("missing realActivity in apksim dumpsys activity".into()))?;

	if keep == Some(package) {
		return Ok(());
	}

	stop(instance, package, timeout)
}

/// Stop the package through its activity manager. An idle instance is already stopped.
///
/// # Errors
/// The Android CLI failed to stop the app.
pub fn stop(instance: &str, package: &str, timeout: Duration) -> Result<(), Error> {
	let output = tools::run(
		command().args(["am", "--instance", instance, "force-stop", package]),
		timeout,
	)?;

	if output.success() || output.code == Some(3) {
		return Ok(());
	}

	Err(Error::Tool {
		name: "apksim am force-stop".into(),
		detail: output.failure(),
	})
}

pub(super) fn screenshot(instance: &str, timeout: Duration) -> Result<Vec<u8>, Error> {
	Ok(run(&["screenshot", instance, "-"], timeout)?.raw)
}

pub(super) fn input(instance: &str, words: &[&str], timeout: Duration) -> Result<(), Error> {
	let mut args = vec!["input", instance];
	args.extend_from_slice(words);
	run(&args, timeout).map(|_| ())
}

/// Clears the focused input in one apksim invocation.
pub(super) fn clear_text(instance: &str, timeout: Duration) -> Result<(), Error> {
	input(instance, &["key", "CTRL+A", "DEL"], timeout)
}

/// Types UTF-8 text into the focused apksim input, sending Enter for newlines.
///
/// Non-ASCII lines are sent through `ctl <instance> input text` as an
/// ASCII-only JSON string (`\uXXXX` / surrogate pairs) so Unicode and emoji
/// survive even on hosts without a UTF-8 locale installed.
pub(super) fn input_text(instance: &str, text: &str, timeout: Duration) -> Result<(), Error> {
	super::remote::validate_no_nul(text, "device text input")?;

	if text.contains('\r') {
		return Err(Error::Configuration(
			"device text input cannot contain carriage return characters".to_owned(),
		));
	}

	if text.is_empty() {
		return Ok(());
	}

	let lines: Vec<&str> = text.split('\n').collect();

	for (index, line) in lines.iter().enumerate() {
		send_text_line(instance, line, timeout)?;

		if index + 1 < lines.len() {
			input(instance, &["key", "ENTER"], timeout)?;
		}
	}

	Ok(())
}

fn send_text_line(instance: &str, line: &str, timeout: Duration) -> Result<(), Error> {
	if line.is_empty() {
		return Ok(());
	}

	if line.is_ascii() {
		return input(instance, &["text", line], timeout);
	}

	let encoded = ascii_json_string(line);
	let args = ["ctl", instance, "input", "text", &encoded];

	run(&args, timeout).map(|_| ())
}

/// Encodes `text` as a pure-ASCII JSON string literal using UTF-16 `\uXXXX`
/// escapes for every non-ASCII code unit.
fn ascii_json_string(text: &str) -> String {
	let mut out = String::with_capacity(text.len() + 2);
	out.push('"');

	for ch in text.chars() {
		push_json_char(ch, &mut out);
	}

	out.push('"');
	out
}

fn push_json_char(ch: char, out: &mut String) {
	use std::fmt::Write as _;

	match ch {
		'"' => out.push_str(r#"\""#),
		'\\' => out.push_str(r"\\"),
		'\t' => out.push_str(r"\t"),
		'\n' => out.push_str(r"\n"),
		'\r' => out.push_str(r"\r"),
		ascii if ascii.is_ascii() && !ascii.is_ascii_control() => out.push(ascii),
		non_ascii => {
			let mut units = [0u16; 2];

			for unit in non_ascii.encode_utf16(&mut units) {
				let _ = write!(out, "\\u{unit:04x}");
			}
		}
	}
}

pub(super) fn display(instance: &str, timeout: Duration) -> Result<(i64, i64), Error> {
	#[derive(Deserialize)]
	struct Display {
		width: i64,
		height: i64,
	}
	let output = run(&["ctl", instance, "display"], timeout)?;
	let display: Display = serde_json::from_str(&output.stdout)?;
	Ok((display.width, display.height))
}

pub(super) fn rotate(
	instance: &str,
	orientation: super::Orientation,
	timeout: Duration,
) -> Result<(), Error> {
	let degrees = match orientation {
		super::Orientation::Portrait => "0",
		super::Orientation::Landscape => "90",
	};

	run(&["rotate", instance, degrees], timeout).map(|_| ())
}

pub(super) fn appearance(
	instance: &str,
	mode: super::Appearance,
	timeout: Duration,
) -> Result<(), Error> {
	let night = match mode {
		super::Appearance::Dark => "yes",
		super::Appearance::Light => "no",
	};

	run(&["ctl", instance, "night", night], timeout).map(|_| ())
}

pub(super) fn screen(instance: &str, timeout: Duration) -> Result<String, Error> {
	let output = run(&["ctl", instance, "dump-views"], timeout)?;
	views::hierarchy(&output.stdout)
}
