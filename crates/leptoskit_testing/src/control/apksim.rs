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
	command
}

fn run(args: &[&str], timeout: Duration) -> Result<tools::ToolOutput, Error> {
	tools::run_checked(None, "apksim", command().args(args), timeout)
}

fn available(port: u16, devices: &str) -> bool {
	(5554..=5682).contains(&port)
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

/// Boots a detached, separately named adbd and returns its verified serial.
///
/// # Errors
/// No free port, failed registration or failure to save shutdown identity.
pub fn boot(port: Option<u16>, headless: bool, timeout: Duration) -> Result<String, Error> {
	let listing = tools::android_list(timeout)
		.ok_or_else(|| Error::Configuration("cannot list adb devices".into()))?;
	let port = (5554..=5682)
		.step_by(2)
		.find(|&p| port.is_none_or(|wanted| wanted == p) && available(p, &listing))
		.ok_or_else(|| {
			Error::Configuration(
				"apksim needs a free even emulator port between 5554 and 5682".into(),
			)
		})?;
	let serial = format!("emulator-{port}");
	let path = state_file(&serial)?;
	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent)?;
	}
	let nonce = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.unwrap_or_default()
		.as_nanos();
	let instance = format!("lk-{port}-{nonce:x}");
	let mut child = tools::spawn_detached_child(&mut launch(port, &instance, headless))?;
	let deadline = Instant::now() + timeout;
	let result = (|| {
		loop {
			if let Some(status) = child.try_wait()? {
				return Err(Error::Tool {
					name: "apksim adbd".into(),
					detail: format!("exited ({status}) before {serial} was ready"),
				});
			}
			if let Some(listing) = tools::android_list(Duration::from_secs(3))
				&& registered(&listing, &serial)
				&& pinned_instance(&serial, Duration::from_secs(3))? == instance
			{
				let owner = Owner {
					pid: child.id(),
					instance,
				};
				fs::write(path, serde_json::to_vec(&owner)?)?;
				return Ok(serial);
			}
			if Instant::now() >= deadline {
				return Err(Error::Timeout(format!("waiting for apksim {serial}")));
			}
			std::thread::sleep(Duration::from_millis(250));
		}
	})();
	if result.is_err() && child.try_wait()?.is_none() {
		tools::terminate_child(&mut child)?;
		child.wait()?;
	}
	result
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
	Ok(())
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
						.is_some_and(|s| s.split_once('/').is_some_and(|(p, _)| p == package))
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
		.find_map(|(i, _)| serde_json::from_str::<Vec<Package>>(&text[i..]).ok())
		.ok_or_else(|| Error::Response("missing apksim package list".into()))?;
	let activity = packages
		.into_iter()
		.find(|p| p.name == package)
		.and_then(|p| {
			p.activities
				.into_iter()
				.find(|a| a.main && a.launcher && a.exported)
		})
		.ok_or_else(|| {
			Error::Configuration(format!("no launcher activity for {package} on apksim"))
		})?;
	Ok(format!("{package}/{}", activity.name))
}

// adbd can block for 30 seconds stopping an app during a reinstall.
pub(super) fn stop_running(instance: &str, timeout: Duration) -> Result<(), Error> {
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
	views(&output.stdout)
}

// Reuse the Android snapshot, selector and ref machinery. Preserve bounds in
// physical pixels and discard hidden subtrees before assigning refs.
fn views(json: &str) -> Result<String, Error> {
	#[derive(Deserialize)]
	struct Dump {
		windows: Vec<Window>,
	}
	#[derive(Deserialize)]
	struct Window {
		root: View,
	}
	#[derive(Deserialize)]
	#[serde(rename_all = "camelCase")]
	#[expect(
		clippy::struct_excessive_bools,
		reason = "dump-views supplies independent Android view flags"
	)]
	struct View {
		class: String,
		resource_id: Option<String>,
		id: Option<String>,
		text: Option<String>,
		content_description: Option<String>,
		bounds: [i64; 4],
		shown: bool,
		visibility: String,
		enabled: bool,
		clickable: bool,
		focused: bool,
		focusable: bool,
		#[serde(default)]
		children: Vec<View>,
	}
	fn escaped(value: &str) -> String {
		value
			.replace('&', "&amp;")
			.replace('<', "&lt;")
			.replace('"', "&quot;")
			.replace('\n', "&#10;")
			.replace('\r', "&#13;")
			.replace('\t', "&#9;")
	}
	fn append(view: View, xml: &mut String) {
		use std::fmt::Write as _;
		if !view.shown || view.visibility != "VISIBLE" {
			return;
		}
		let [l, t, r, b] = view.bounds;
		write!(
            xml,
            r#"<node class="{}" resource-id="{}" text="{}" content-desc="{}" bounds="[{l},{t}][{r},{b}]" enabled="{}" clickable="{}" focused="{}" focusable="{}">"#,
            escaped(&view.class),
            escaped(&view.resource_id.or(view.id).unwrap_or_default()),
            escaped(&view.text.unwrap_or_default()),
            escaped(&view.content_description.unwrap_or_default()),
            view.enabled, view.clickable, view.focused, view.focusable,
        ).expect("writing a String");
		for child in view.children {
			append(child, xml);
		}
		xml.push_str("</node>");
	}
	let dump: Dump = serde_json::from_str(json)?;
	let mut xml = String::from("<hierarchy>");
	for window in dump.windows {
		append(window.root, &mut xml);
	}
	xml.push_str("</hierarchy>");
	Ok(xml)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn automatic_and_explicit_runtime_requirements() {
		let unexpected_probe = || panic!("runtime already decided");
		assert_eq!(
			choose(None, None, true, true, || true).unwrap(),
			Runtime::Apksim
		);
		assert_eq!(
			choose(Some(Runtime::Apksim), None, true, true, || true).unwrap(),
			Runtime::Apksim
		);
		assert_eq!(
			choose(Some(Runtime::Emulator), None, true, true, unexpected_probe).unwrap(),
			Runtime::Emulator
		);
		assert_eq!(
			choose(None, None, true, true, || false).unwrap(),
			Runtime::Emulator
		);
		assert!(
			choose(Some(Runtime::Apksim), None, true, true, || false)
				.unwrap_err()
				.to_string()
				.contains("android update")
		);
		for (need, supported, installed, reason) in [
			(Some(Requirement::Remote), true, true, "remote"),
			(Some(Requirement::Avd), true, true, "AVD"),
			(Some(Requirement::PlayServices), true, true, "Play services"),
			(Some(Requirement::Specialized), true, true, "Wear OS"),
			(Some(Requirement::Shell), true, true, "shell"),
			(None, false, true, "Apple Silicon"),
			(None, true, false, "PATH"),
		] {
			assert_eq!(
				choose(None, need, supported, installed, unexpected_probe).unwrap(),
				Runtime::Emulator
			);
			assert!(
				choose(
					Some(Runtime::Apksim),
					need,
					supported,
					installed,
					unexpected_probe
				)
				.unwrap_err()
				.to_string()
				.contains(reason)
			);
		}
		assert!("unknown".parse::<Runtime>().is_err());
	}

	#[test]
	fn adbd_registers_the_preceding_even_port() {
		let headless = launch(5560, "lk-test", true);
		assert_eq!(
			headless.get_args().collect::<Vec<_>>(),
			[
				"--no-metrics",
				"apksim",
				"--",
				"adbd",
				"--port",
				"5561",
				"--instance",
				"lk-test",
				"--headless"
			]
		);
		assert!(
			headless
				.get_envs()
				.any(|(k, v)| k == "ANDROID_CLI_APKSIM" && v == Some("1".as_ref()))
		);
		assert!(
			!launch(5554, "lk-test", false)
				.get_args()
				.any(|arg| arg == "--headless")
		);
		let listing = "emulator-5554 device device:emu transport_id:2\nemulator-5560 device model:droidsim device:droidsim transport_id:3";
		assert!(!registered(listing, "emulator-5554"));
		assert!(registered(listing, "emulator-5560"));
		assert!(!registered(
			"emulator-5560 offline device:droidsim",
			"emulator-5560"
		));
		assert!(!available(5554, listing));
		assert!(!available(5555, ""));
		assert_eq!(
			super::super::inventory::parse_android(listing)[1].kind,
			super::super::inventory::DeviceKind::AndroidApksim
		);
	}

	#[test]
	fn real_android_17_views_keep_text_and_tappable_bounds() {
		use super::super::snapshot::{SnapshotOptions, render_snapshot};

		let xml = views(include_str!("apksim-views.json")).unwrap();
		let snapshot = render_snapshot(&xml, &SnapshotOptions::default()).unwrap();
		assert!(xml.contains("Tap &amp; count"));
		assert!(xml.contains("bounds=\"[0,0][1080,126]\""));
		assert_eq!(snapshot.refs.len(), 2);
		assert!(views("{}").is_err());
	}

	#[test]
	fn package_list_ignores_engine_output() {
		let listing = r#"W [engine] warning
[{"packageName":"dev.example.probe","activities":[{"name":"dev.example.probe.Demo","main":true,"launcher":true,"exported":true}]}]"#;
		assert_eq!(
			launcher(listing, "dev.example.probe").unwrap(),
			"dev.example.probe/dev.example.probe.Demo"
		);
		assert!(launcher(listing, "dev.other").is_err());
	}
}
