//! Test execution on the current desktop, browser, or an explicitly selected
//! device.
//!
//! Every command has a deadline and writes stdout/stderr to an isolated
//! artifact directory. Device IDs are mandatory: a test must never land on an
//! arbitrary connected phone. Only simulators booted by this invocation are
//! shut down.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use anyhow::Context;
use anyhow::bail;
use clap::Args;
use clap::Subcommand;
use clap::ValueEnum;
use serde::Deserialize;
use serde::Serialize;

/// Testing commands.
#[derive(Debug, Subcommand)]
pub enum TestCommand {
	/// Runs real native UI/system-dialog scenarios through an OS driver.
	Native {
		/// JSON scenario containing the session and ordered actions/assertions.
		#[arg(long)]
		suite: PathBuf,
	},
	/// Runs a compiled test executable and retains its logs and JSON report.
	Run(RunArgs),
	/// Builds the browser extension and checks it in Chrome for Testing or
	/// Firefox: every page shows something, the worker runs, and each
	/// content script puts its frame on a page with a strict content
	/// security policy.
	Extension {
		/// Browser family to run.
		#[arg(long, value_enum, default_value = "chromium")]
		browser: crate::extension::browser::ExtensionBrowser,
	},
	/// Runs browser component tests through wasm-bindgen-test.
	Web {
		/// Cargo package containing browser tests.
		#[arg(long, default_value = "leptoskit_testing_library")]
		package: String,
		/// Browser driver to use.
		#[arg(long, value_enum, default_value = "chrome")]
		browser: Browser,
		/// Maximum build and test duration.
		#[arg(long, default_value_t = 600, value_parser = clap::value_parser!(u64).range(1..))]
		timeout: u64,
		/// Parent directory for a unique run's artifacts.
		#[arg(long, default_value = "target/leptoskit-tests")]
		artifacts: PathBuf,
	},
}

/// A desktop executable runs on the current OS; mobile binaries are
/// cross-compiled.
#[derive(Debug, Clone, Copy, ValueEnum, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestPlatform {
	/// The current host (macOS, Windows, or Linux).
	Host,
	/// An Apple simulator, selected by UDID.
	Ios,
	/// An Android device or emulator, selected by adb serial.
	Android,
}

/// Browser used by wasm-bindgen-test's `WebDriver` runner.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Browser {
	/// Chrome via chromedriver.
	Chrome,
	/// Firefox via geckodriver.
	Firefox,
}

/// Options for a compiled test executable.
#[derive(Debug, Args)]
pub struct RunArgs {
	/// Compiled executable, or a self-terminating Android test APK.
	#[arg(long)]
	pub binary: PathBuf,
	/// Execution platform.
	#[arg(long, value_enum, default_value = "host")]
	pub platform: TestPlatform,
	/// iOS simulator UDID or Android adb serial. Omit for an apksim test APK.
	#[arg(long)]
	pub device: Option<String>,
	/// Boot this installed Android AVD on the port in --device emulator-PORT.
	#[arg(long)]
	pub avd: Option<String>,
	/// Select apksim or the Android Emulator for a local Android launch.
	#[arg(long, value_name = "apksim|emulator")]
	pub android_runtime: Option<leptoskit_testing::control::apksim::Runtime>,
	/// Deadline per setup, execution, or cleanup command, in seconds.
	#[arg(long, default_value_t = 120, value_parser = clap::value_parser!(u64).range(1..))]
	pub timeout: u64,
	/// Parent directory for a unique run's logs and report.
	#[arg(long, default_value = "target/leptoskit-tests")]
	pub artifacts: PathBuf,
	/// Arguments passed literally to the test executable, after --.
	#[arg(last = true)]
	pub args: Vec<OsString>,
}

#[derive(Debug, Serialize)]
struct Step {
	name: String,
	exit_code: Option<i32>,
	timed_out: bool,
	elapsed_ms: u128,
	stdout: String,
	stderr: String,
}

#[derive(Debug, Serialize)]
struct Report {
	schema_version: u8,
	passed: bool,
	platform: String,
	device: Option<String>,
	error: Option<String>,
	steps: Vec<Step>,
}

struct Run {
	directory: PathBuf,
	timeout: Duration,
	report: Report,
}

static RUN_ID: AtomicU64 = AtomicU64::new(0);

impl Run {
	fn new(
		parent: &Path,
		timeout: u64,
		platform: String,
		device: Option<String>,
	) -> anyhow::Result<Self> {
		let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
		let directory = parent.join(format!(
			"{}-{stamp}-{}",
			std::process::id(),
			RUN_ID.fetch_add(1, Ordering::Relaxed)
		));
		fs::create_dir_all(parent)?;
		fs::create_dir(&directory)?;
		Ok(Self {
			directory,
			timeout: Duration::from_secs(timeout),
			report: Report {
				schema_version: 1,
				passed: false,
				platform,
				device,
				error: None,
				steps: Vec::new(),
			},
		})
	}

	fn command(&mut self, name: &str, command: &mut Command) -> anyhow::Result<PathBuf> {
		self.command_observing(name, command, None)
	}

	fn command_observing(
		&mut self,
		name: &str,
		command: &mut Command,
		mut companion: Option<&mut std::process::Child>,
	) -> anyhow::Result<PathBuf> {
		let prefix = format!("{:02}-{name}", self.report.steps.len());
		let stdout = format!("{prefix}.stdout.log");
		let stderr = format!("{prefix}.stderr.log");
		let output = self.directory.join(&stdout);
		command
			.stdin(Stdio::null())
			.stdout(fs::File::create(&output)?)
			.stderr(fs::File::create(self.directory.join(&stderr))?);
		isolate(command);
		let started = Instant::now();
		let mut child = command
			.spawn()
			.with_context(|| format!("starting {name}; check that its tool is installed"))?;
		let mut companion_failure = None;

		let (status, timed_out) = loop {
			if let Some(companion) = companion.as_mut()
				&& let Some(status) = companion.try_wait()?
			{
				companion_failure = Some(format!(
					"emulator exited during {name} ({status}); see emulator logs"
				));
				terminate(&mut child)?;
				break (child.wait()?, false);
			}

			if let Some(status) = child.try_wait()? {
				break (status, false);
			}

			if started.elapsed() >= self.timeout {
				terminate(&mut child).with_context(|| format!("terminating timed-out {name}"))?;
				break (child.wait()?, true);
			}

			std::thread::sleep(Duration::from_millis(20));
		};

		self.report.steps.push(Step {
			name: name.to_owned(),
			exit_code: status.code(),
			timed_out,
			elapsed_ms: started.elapsed().as_millis(),
			stdout,
			stderr,
		});

		if let Some(error) = companion_failure {
			bail!("{error}");
		}

		if timed_out {
			bail!(
				"{name} exceeded {} seconds; logs: {}",
				self.timeout.as_secs(),
				self.directory.display()
			);
		}

		if !status.success() {
			bail!(
				"{name} failed ({status}); logs: {}",
				self.directory.display()
			);
		}

		Ok(output)
	}

	fn finish(mut self, result: anyhow::Result<()>) -> anyhow::Result<()> {
		self.report.passed = result.is_ok();
		self.report.error = result.as_ref().err().map(|error| format!("{error:#}"));
		let path = self.directory.join("report.json");
		fs::write(&path, serde_json::to_vec_pretty(&self.report)?)?;
		println!("Test report: {}", path.display());
		result
	}
}

pub(crate) fn isolate(command: &mut Command) {
	#[cfg(unix)]
	{
		use std::os::unix::process::CommandExt;
		command.process_group(0);
	}
	#[cfg(not(unix))]
	let _ = command;
}

pub(crate) fn terminate(child: &mut std::process::Child) -> anyhow::Result<()> {
	#[cfg(unix)]
	{
		use rustix::process::Pid;
		use rustix::process::Signal;
		use rustix::process::kill_process_group;
		let pid = Pid::from_raw(i32::try_from(child.id())?).context("invalid process ID")?;

		match kill_process_group(pid, Signal::KILL) {
			Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
			Err(error) => Err(error.into()),
		}
	}
	#[cfg(windows)]
	{
		let status = Command::new("taskkill")
			.args(["/F", "/T", "/PID", &child.id().to_string()])
			.stdout(Stdio::null())
			.stderr(Stdio::null())
			.status()?;

		if !status.success() && child.try_wait()?.is_none() {
			bail!("taskkill could not terminate the test process tree");
		}

		Ok(())
	}
	#[cfg(not(any(unix, windows)))]
	{
		child.kill()?;
		Ok(())
	}
}

/// Dispatches testing commands and returns an error on any failed phase.
pub fn run(command: TestCommand) -> anyhow::Result<()> {
	match command {
		TestCommand::Native { suite } => {
			let scenario: leptoskit_testing::native::suite::Suite = serde_json::from_slice(
				&fs::read(&suite).with_context(|| format!("reading {}", suite.display()))?,
			)?;
			let artifacts = scenario.run()?;
			println!(
				"Native test report: {}",
				artifacts.join("index.html").display()
			);
			Ok(())
		}
		TestCommand::Run(args) => run_binary(&args),
		TestCommand::Extension { browser } => crate::extension::test::run(browser),
		TestCommand::Web {
			package,
			browser,
			timeout,
			artifacts,
		} => {
			let mut run = Run::new(&artifacts, timeout, "web".to_owned(), None)?;
			let mut command = Command::new("cargo");
			command
				.args([
					"test",
					"--target",
					"wasm32-unknown-unknown",
					"--package",
					&package,
				])
				.env("WASM_BINDGEN_USE_BROWSER", "1")
				.env("WASM_BINDGEN_TEST_ONLY_WEB", "1")
				.env_remove("NO_HEADLESS")
				.env_remove("CHROMEDRIVER")
				.env_remove("GECKODRIVER")
				.env_remove("SAFARIDRIVER");

			match browser {
				Browser::Chrome => command.env(
					"CHROMEDRIVER",
					std::env::var_os("CHROMEDRIVER").unwrap_or_else(|| "chromedriver".into()),
				),
				Browser::Firefox => command.env(
					"GECKODRIVER",
					std::env::var_os("GECKODRIVER").unwrap_or_else(|| "geckodriver".into()),
				),
			};

			let result = run.command("browser", &mut command).map(|_| ());
			run.finish(result)
		}
	}
}

fn run_binary(args: &RunArgs) -> anyhow::Result<()> {
	let mut run = Run::new(
		&args.artifacts,
		args.timeout,
		format!("{:?}", args.platform).to_lowercase(),
		args.device.clone(),
	)?;
	let result = (|| {
		let binary = fs::canonicalize(&args.binary).context("test executable does not exist")?;
		if !binary.is_file() {
			bail!("--binary must be a file");
		}
		match args.platform {
			TestPlatform::Host => {
				if args.device.is_some() || args.avd.is_some() {
					bail!("--device and --avd require a mobile platform");
				}

				run.command("test", Command::new(binary).args(&args.args))?;
				Ok(())
			}
			TestPlatform::Ios => ios(&mut run, args, &binary),
			TestPlatform::Android => android(&mut run, args, &binary),
		}
	})();
	run.finish(result)
}

#[derive(Deserialize)]
struct Simulators {
	devices: std::collections::BTreeMap<String, Vec<Simulator>>,
}

#[derive(Deserialize)]
struct Simulator {
	udid: String,
	state: String,
	#[serde(rename = "isAvailable")]
	available: bool,
}

fn device(args: &RunArgs) -> anyhow::Result<&str> {
	let id = args
		.device
		.as_deref()
		.context("--device is required for mobile tests")?;

	if id.is_empty() || id.starts_with('-') || id.chars().any(char::is_whitespace) {
		bail!("invalid device identifier");
	}

	Ok(id)
}

fn ios(run: &mut Run, args: &RunArgs, binary: &Path) -> anyhow::Result<()> {
	if !cfg!(target_os = "macos") {
		bail!("iOS simulators require a macOS host with Xcode");
	}

	if args.avd.is_some() {
		bail!("--avd is only supported for Android");
	}

	let id = device(args)?;
	let path = run.command(
		"devices",
		Command::new("xcrun").args(["simctl", "list", "devices", "available", "--json"]),
	)?;
	let devices: Simulators = serde_json::from_slice(&fs::read(path)?)?;
	let simulator = devices
		.devices
		.iter()
		.filter(|(runtime, _)| runtime.starts_with("com.apple.CoreSimulator.SimRuntime.iOS-"))
		.flat_map(|(_, devices)| devices)
		.find(|sim| sim.udid == id && sim.available)
		.context("selected simulator is not installed or available")?;

	let owned = match simulator.state.as_str() {
		"Booted" => false,
		"Shutdown" => true,
		state => bail!("simulator is {state}; wait for it to finish transitioning"),
	};

	if owned {
		run.command("boot", Command::new("xcrun").args(["simctl", "boot", id]))?;
	}

	let result = (|| {
		run.command(
			"boot-ready",
			Command::new("xcrun").args(["simctl", "bootstatus", id, "-b"]),
		)?;
		run.command(
			"test",
			Command::new("xcrun")
				.args(["simctl", "spawn", id])
				.arg(binary)
				.args(&args.args),
		)?;
		Ok(())
	})();
	let cleanup = if owned {
		run.command(
			"shutdown",
			Command::new("xcrun").args(["simctl", "shutdown", id]),
		)
		.map(|_| ())
	} else {
		Ok(())
	};

	combine(result, cleanup)
}

pub(crate) fn android_tool(name: &str) -> PathBuf {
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

	["ANDROID_HOME", "ANDROID_SDK_ROOT"]
		.into_iter()
		.filter_map(std::env::var_os)
		.map(|sdk| PathBuf::from(sdk).join(subdir).join(&executable))
		.find(|candidate| candidate.is_file())
		.unwrap_or_else(|| PathBuf::from(&executable))
}

fn adb(id: &str) -> Command {
	let mut command = Command::new(android_tool("adb"));
	command.args(["-s", id]);
	command
}

/// Quote a single argument for Android's remote POSIX shell. adb does not
/// preserve argv boundaries across `shell`, even when Command does locally.
pub(crate) fn shell_quote(value: &str) -> String {
	format!("'{}'", value.replace('\'', "'\\''"))
}

pub(crate) fn android_requirement()
-> anyhow::Result<Option<leptoskit_testing::control::apksim::Requirement>> {
	use leptoskit_config::{ConfigError, LeptoskitConfig, Platform};
	use leptoskit_testing::control::apksim::Requirement;

	let config = match LeptoskitConfig::load() {
		Ok((config, _)) => config,
		Err(ConfigError::NotFound) => return Ok(None),
		Err(error) => return Err(error.into()),
	};

	Ok(if config.native.android.push {
		Some(Requirement::PlayServices)
	} else if matches!(
		config.app.default_platform,
		Platform::Quest | Platform::Wearos
	) {
		Some(Requirement::Specialized)
	} else {
		None
	})
}

/// A test APK gets its own simulator instance. A standalone binary needs
/// an Android shell, and a named device or AVD already selects that target.
fn android(run: &mut Run, args: &RunArgs, binary: &Path) -> anyhow::Result<()> {
	use leptoskit_testing::control::apksim::{self, Requirement, Runtime};

	let apk = binary.extension().is_some_and(|ext| ext == "apk");
	let need = if args.avd.is_some() {
		Some(Requirement::Avd)
	} else if !apk {
		Some(Requirement::Shell)
	} else {
		android_requirement()?
	};

	let preference = apksim::preference(args.android_runtime)?;
	let runtime = if preference.is_none() && (args.avd.is_some() || (!apk && args.device.is_some()))
	{
		Runtime::Emulator
	} else {
		apksim::select(preference, need)?
	};

	if !apk {
		return android_executable(run, args, binary);
	}

	if runtime != Runtime::Apksim {
		bail!(
			"a test APK requires apksim. For the emulator pass a standalone test binary and --device"
		);
	}

	android_apk(run, args, binary)
}

fn android_apk(run: &mut Run, args: &RunArgs, binary: &Path) -> anyhow::Result<()> {
	use leptoskit_testing::control::apksim;

	if args.device.is_some() || !args.args.is_empty() {
		bail!(
			"apksim runs a test APK in its own instance without --device or executable arguments"
		);
	}

	let instance = format!(
		"lk-test-{}-{}",
		std::process::id(),
		SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
	);

	run.report.device = Some(instance.clone());
	run.command(
		"test",
		apksim::command().arg(binary).args([
			"--headless",
			"--instance",
			&instance,
			"--timeout",
			&args.timeout.to_string(),
		]),
	)?;
	Ok(())
}

fn android_executable(run: &mut Run, args: &RunArgs, binary: &Path) -> anyhow::Result<()> {
	use leptoskit_testing::control::apksim;

	let id = device(args)?;

	if args.avd.is_none() && apksim::instance(None, id, run.timeout)?.is_some() {
		bail!(
			"apksim cannot execute standalone test binaries. Use lk device boot --android-runtime emulator and select its serial"
		);
	}

	let mut emulator = None;

	if let Some(avd) = &args.avd {
		let port: u16 = id
			.strip_prefix("emulator-")
			.context("--avd requires --device emulator-PORT")?
			.parse()?;

		if !(5554..=5682).contains(&port) || !port.is_multiple_of(2) {
			bail!("emulator port must be even and between 5554 and 5682");
		}

		let devices = run.command("devices", Command::new(android_tool("adb")).arg("devices"))?;

		if fs::read_to_string(devices)?
			.lines()
			.any(|line| line.split_whitespace().next() == Some(id))
		{
			bail!("device {id} already exists; omit --avd to use it");
		}
		let mut launch = Command::new(android_tool("emulator"));
		isolate(&mut launch);
		emulator = Some(
			launch
				.args(["-avd", avd, "-port", &port.to_string()])
				.args(leptoskit_testing::control::headless_emulator_args(None))
				.arg("-no-snapshot-save")
				.stdin(Stdio::null())
				.stdout(fs::File::create(run.directory.join("emulator.stdout.log"))?)
				.stderr(fs::File::create(run.directory.join("emulator.stderr.log"))?)
				.spawn()
				.context("starting Android emulator")?,
		);
	}

	let remote = format!(
		"/data/local/tmp/leptoskit-{}",
		run.directory
			.file_name()
			.context("run directory")?
			.to_string_lossy()
	);
	let mut installed = false;
	let result = (|| {
		run.command_observing(
			"device-ready",
			adb(id).arg("wait-for-device"),
			emulator.as_mut(),
		)?;
		let boot = format!(
			"timeout {} sh -c 'until [ \"$(getprop sys.boot_completed)\" = 1 ]; do sleep 1; done'",
			args.timeout
		);
		run.command_observing(
			"boot-ready",
			adb(id).args(["shell", &boot]),
			emulator.as_mut(),
		)?;
		if let Some(child) = &mut emulator
			&& let Some(status) = child.try_wait()?
		{
			bail!("the emulator launched for this run exited ({status})");
		}
		run.command(
			"install-directory",
			adb(id).args(["shell", &format!("mkdir {}", shell_quote(&remote))]),
		)?;
		installed = true;
		let executable = format!("{remote}/test");
		run.command("install", adb(id).arg("push").arg(binary).arg(&executable))?;
		run.command(
			"permissions",
			adb(id).args(["shell", &format!("chmod 700 {}", shell_quote(&executable))]),
		)?;
		let mut command = format!(
			"timeout -s KILL {} {}",
			args.timeout,
			shell_quote(&executable)
		);
		for argument in &args.args {
			let argument = argument
				.to_str()
				.context("Android test arguments must be UTF-8")?;
			if argument.contains('\0') {
				bail!("test arguments cannot contain NUL");
			}

			command.push(' ');
			command.push_str(&shell_quote(argument));
		}

		run.command("test", adb(id).args(["shell", &command]))?;
		Ok(())
	})();
	let cleanup = if installed {
		run.command(
			"remove-test",
			adb(id).args(["shell", &format!("rm -rf {}", shell_quote(&remote))]),
		)
		.map(|_| ())
	} else {
		Ok(())
	};

	let result = combine(result, cleanup);

	if let Some(mut child) = emulator {
		// Terminate only the process tree we own. A serial can be reused by a
		// concurrent runner after an emulator exits, so adb emu kill is unsafe.
		let reaped = (|| -> anyhow::Result<()> {
			if child.try_wait()?.is_none() {
				terminate(&mut child)?;
			}

			child.wait()?;
			Ok(())
		})();

		return combine(result, reaped);
	}

	result
}

fn combine(result: anyhow::Result<()>, cleanup: anyhow::Result<()>) -> anyhow::Result<()> {
	match (result, cleanup) {
		(Ok(()), result) | (result, Ok(())) => result,
		(Err(error), Err(cleanup)) => {
			Err(error.context(format!("cleanup also failed: {cleanup:#}")))
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn android_arguments_are_shell_literals() {
		assert_eq!(
			shell_quote("a 'quote'; $(touch /bad)"),
			"'a '\\''quote'\\''; $(touch /bad)'"
		);
		assert_eq!(shell_quote(""), "''");
	}

	#[test]
	fn an_exited_emulator_cancels_the_readiness_command() {
		let parent =
			std::env::temp_dir().join(format!("leptoskit-companion-{}", std::process::id()));
		let mut run = Run::new(&parent, 10, "test".to_owned(), None).unwrap();
		let exe = std::env::current_exe().unwrap();
		let mut companion = Command::new(&exe)
			.args(["--ignored", "--exact", "testing::tests::companion_exit"])
			.stdout(Stdio::null())
			.spawn()
			.unwrap();
		companion.wait().unwrap();
		let result = run.command_observing(
			"ready",
			Command::new(exe).args(["--ignored", "--exact", "testing::tests::companion_wait"]),
			Some(&mut companion),
		);
		assert!(result.unwrap_err().to_string().contains("emulator exited"));

		assert!(!run.report.steps[0].timed_out);
		assert_ne!(run.report.steps[0].exit_code, Some(0));
		fs::remove_dir_all(parent).unwrap();
	}

	#[test]
	#[ignore = "subprocess fixture: an_exited_emulator_cancels_the_readiness_command runs it"]
	fn companion_exit() {}

	#[test]
	#[ignore = "subprocess fixture: an_exited_emulator_cancels_the_readiness_command runs it"]
	fn companion_wait() {
		std::thread::sleep(Duration::from_secs(30));
	}

	#[test]
	#[ignore = "subprocess fixture: a_failing_command_is_an_error_naming_the_logs runs it"]
	fn companion_fail() {
		panic!("fixture failure");
	}

	/// Arguments that make the current test binary run one ignored fixture,
	/// so command steps are real processes without depending on a shell.
	fn fixture(name: &str) -> Vec<OsString> {
		vec![
			OsString::from("--ignored"),
			OsString::from("--exact"),
			OsString::from(format!("testing::tests::{name}")),
			OsString::from("--test-threads=1"),
		]
	}

	fn arguments(names: &[&str]) -> Vec<OsString> {
		names.iter().flat_map(|name| fixture(name)).collect()
	}

	fn host_args(artifacts: &Path, names: &[&str]) -> RunArgs {
		RunArgs {
			binary: std::env::current_exe().unwrap(),
			platform: TestPlatform::Host,
			device: None,
			avd: None,
			android_runtime: None,
			timeout: 60,
			artifacts: artifacts.to_path_buf(),
			args: arguments(names),
		}
	}

	fn report(directory: &Path) -> serde_json::Value {
		serde_json::from_slice(&fs::read(directory.join("report.json")).unwrap()).unwrap()
	}

	#[test]
	fn a_successful_command_records_its_step_and_keeps_its_logs() {
		let parent = tempfile::tempdir().unwrap();
		let mut run = Run::new(parent.path(), 60, "host".to_owned(), None).unwrap();
		let exe = std::env::current_exe().unwrap();
		let stdout = run
			.command("test", Command::new(exe).args(fixture("companion_exit")))
			.unwrap();

		assert!(stdout.is_file());
		assert_eq!(run.report.steps.len(), 1);
		let step = &run.report.steps[0];
		assert_eq!(step.name, "test");
		assert_eq!(step.exit_code, Some(0));
		assert!(!step.timed_out);
		assert!(run.directory.join(&step.stderr).is_file());
		assert!(step.stdout.starts_with("00-test.stdout.log"));

		let directory = run.directory.clone();
		run.finish(Ok(())).unwrap();
		let report = report(&directory);
		assert_eq!(report["schema_version"], 1);
		assert_eq!(report["passed"], true);
		assert_eq!(report["platform"], "host");
		assert!(report["error"].is_null());
		assert_eq!(report["steps"][0]["name"], "test");

		assert_eq!(report["steps"][0]["exit_code"], 0);
	}

	#[test]
	fn a_failing_command_is_an_error_naming_the_logs() {
		let parent = tempfile::tempdir().unwrap();
		let mut run = Run::new(parent.path(), 60, "host".to_owned(), None).unwrap();
		let exe = std::env::current_exe().unwrap();
		let error = run
			.command("test", Command::new(exe).args(fixture("companion_fail")))
			.unwrap_err()
			.to_string();

		assert!(error.contains("test failed"), "{error}");
		assert!(error.contains("logs:"), "{error}");
		assert_ne!(run.report.steps[0].exit_code, Some(0));
		assert!(run.report.steps[0].stderr.ends_with(".stderr.log"));

		let error = run.finish(Err(anyhow::anyhow!("boom"))).unwrap_err();
		assert_eq!(error.to_string(), "boom");
	}

	#[test]
	fn a_command_that_cannot_start_names_the_tool_to_install() {
		let parent = tempfile::tempdir().unwrap();
		let mut run = Run::new(parent.path(), 60, "host".to_owned(), None).unwrap();
		let error = run
			.command(
				"missing",
				&mut Command::new("/nonexistent/leptoskit-test-tool"),
			)
			.unwrap_err()
			.to_string();

		assert!(error.contains("starting missing"), "{error}");
		assert!(
			error.contains("check that its tool is installed"),
			"{error}"
		);
		assert!(run.report.steps.is_empty());
	}

	#[test]
	fn a_timed_out_command_is_terminated_and_reported() {
		let parent = tempfile::tempdir().unwrap();
		let mut run = Run::new(
			parent.path(),
			1,
			"host".to_owned(),
			Some("emulator-1".into()),
		)
		.unwrap();
		let exe = std::env::current_exe().unwrap();
		let error = run
			.command_observing(
				"slow",
				Command::new(exe).args(fixture("companion_wait")),
				None,
			)
			.unwrap_err()
			.to_string();

		assert!(error.contains("slow exceeded 1 seconds"), "{error}");
		assert!(run.report.steps[0].timed_out);
		assert_ne!(run.report.steps[0].exit_code, Some(0));
	}

	#[test]
	fn a_running_companion_does_not_fail_the_command() {
		let parent = tempfile::tempdir().unwrap();
		let mut run = Run::new(parent.path(), 60, "host".to_owned(), None).unwrap();
		let exe = std::env::current_exe().unwrap();
		let mut companion = Command::new(&exe)
			.args(fixture("companion_wait"))
			.stdout(Stdio::null())
			.spawn()
			.unwrap();
		let result = run.command_observing(
			"quick",
			Command::new(exe).args(fixture("companion_exit")),
			Some(&mut companion),
		);

		let _ = companion.kill();
		let _ = companion.wait();
		result.unwrap();
		assert_eq!(run.report.steps[0].exit_code, Some(0));
	}

	#[test]
	fn a_host_binary_runs_with_its_literal_arguments() {
		let parent = tempfile::tempdir().unwrap();
		let artifacts = parent.path().join("artifacts");
		run_binary(&host_args(&artifacts, &["companion_exit"])).unwrap();

		let runs = fs::read_dir(&artifacts).unwrap().count();
		assert_eq!(runs, 1, "each run gets its own artifact directory");
		let directory = fs::read_dir(&artifacts)
			.unwrap()
			.next()
			.unwrap()
			.unwrap()
			.path();
		let report: serde_json::Value =
			serde_json::from_slice(&fs::read(directory.join("report.json")).unwrap()).unwrap();
		assert_eq!(report["passed"], true);
		assert_eq!(report["platform"], "host");
		assert_eq!(report["steps"][0]["name"], "test");
	}

	#[test]
	fn a_failing_host_binary_is_reported_as_a_failed_run() {
		let parent = tempfile::tempdir().unwrap();
		let artifacts = parent.path().join("artifacts");
		let error = run_binary(&host_args(&artifacts, &["companion_fail"]))
			.unwrap_err()
			.to_string();

		assert!(error.contains("test failed"), "{error}");
		let directory = fs::read_dir(&artifacts)
			.unwrap()
			.next()
			.unwrap()
			.unwrap()
			.path();
		let report: serde_json::Value =
			serde_json::from_slice(&fs::read(directory.join("report.json")).unwrap()).unwrap();
		assert_eq!(report["passed"], false);
		assert!(report["error"].as_str().unwrap().contains("test failed"));
	}

	#[test]
	fn a_missing_or_directory_binary_is_refused() {
		let parent = tempfile::tempdir().unwrap();
		let mut args = host_args(&parent.path().join("artifacts"), &[]);
		args.binary = parent.path().join("missing");
		let error = run_binary(&args).unwrap_err().to_string();
		assert!(error.contains("test executable does not exist"), "{error}");

		args.binary = parent.path().to_path_buf();
		let error = run_binary(&args).unwrap_err().to_string();
		assert!(error.contains("--binary must be a file"), "{error}");
	}

	#[test]
	fn host_runs_refuse_device_selection() {
		let parent = tempfile::tempdir().unwrap();
		let mut args = host_args(&parent.path().join("artifacts"), &["companion_exit"]);
		args.device = Some("emulator-5554".into());
		let error = run_binary(&args).unwrap_err().to_string();
		assert!(
			error.contains("--device and --avd require a mobile platform"),
			"{error}"
		);

		args.device = None;
		args.avd = Some("pixel".into());
		let error = run_binary(&args).unwrap_err().to_string();
		assert!(
			error.contains("--device and --avd require a mobile platform"),
			"{error}"
		);
	}

	#[test]
	fn device_identifiers_are_validated_before_use() {
		let parent = tempfile::tempdir().unwrap();
		let mut args = host_args(&parent.path().join("artifacts"), &[]);
		let error = device(&args).unwrap_err().to_string();
		assert!(error.contains("--device is required"), "{error}");

		for invalid in ["", "-oops", "pixel 7"] {
			args.device = Some(invalid.into());
			let error = device(&args).unwrap_err().to_string();
			assert!(error.contains("invalid device identifier"), "{error}");
		}

		args.device = Some("emulator-5554".into());
		assert_eq!(device(&args).unwrap(), "emulator-5554");
	}

	#[test]
	fn mobile_runs_require_a_device_and_android_emulator_flags() {
		let parent = tempfile::tempdir().unwrap();
		let artifacts = parent.path().join("artifacts");
		let mut args = host_args(&artifacts, &[]);
		args.platform = TestPlatform::Android;
		let error = run_binary(&args).unwrap_err().to_string();
		assert!(error.contains("--device is required"), "{error}");

		args.device = Some("R58M1234".into());
		args.avd = Some("pixel".into());
		let error = run_binary(&args).unwrap_err().to_string();
		assert!(
			error.contains("--avd requires --device emulator-PORT"),
			"{error}"
		);

		args.device = Some("emulator-5555".into());
		let error = run_binary(&args).unwrap_err().to_string();
		assert!(error.contains("port must be even"), "{error}");

		args.device = Some("emulator-6000".into());
		let error = run_binary(&args).unwrap_err().to_string();
		assert!(error.contains("between 5554 and 5682"), "{error}");

		args.platform = TestPlatform::Ios;
		args.device = Some("some-udid".into());
		let error = run_binary(&args).unwrap_err().to_string();

		if cfg!(target_os = "macos") {
			assert!(
				error.contains("--avd is only supported for Android"),
				"{error}"
			);
		} else {
			assert!(error.contains("macOS host"), "{error}");
		}
	}

	#[test]
	fn ios_requires_a_selected_simulator() {
		let parent = tempfile::tempdir().unwrap();
		let mut args = host_args(&parent.path().join("artifacts"), &[]);
		args.platform = TestPlatform::Ios;
		let error = run_binary(&args).unwrap_err().to_string();

		if cfg!(target_os = "macos") {
			assert!(error.contains("--device is required"), "{error}");
		} else {
			assert!(error.contains("macOS host"), "{error}");
		}
	}

	#[test]
	fn cleanup_errors_do_not_hide_the_primary_failure() {
		assert!(combine(Ok(()), Ok(())).is_ok());
		assert_eq!(
			combine(Err(anyhow::anyhow!("run")), Ok(()))
				.unwrap_err()
				.to_string(),
			"run"
		);
		assert_eq!(
			combine(Ok(()), Err(anyhow::anyhow!("cleanup")))
				.unwrap_err()
				.to_string(),
			"cleanup"
		);
		let error =
			combine(Err(anyhow::anyhow!("run")), Err(anyhow::anyhow!("cleanup"))).unwrap_err();
		let chain = format!("{error:#}");
		assert!(chain.contains("run"), "{chain}");
		assert!(chain.contains("cleanup also failed: cleanup"), "{chain}");
	}

	#[test]
	fn a_missing_native_suite_is_an_error_naming_the_file() {
		let parent = tempfile::tempdir().unwrap();
		let error = run(TestCommand::Native {
			suite: parent.path().join("missing.json"),
		})
		.unwrap_err()
		.to_string();
		assert!(error.contains("reading"), "{error}");
		assert!(error.contains("missing.json"), "{error}");
	}

	#[test]
	fn a_malformed_native_suite_is_refused() {
		let parent = tempfile::tempdir().unwrap();
		let suite = parent.path().join("suite.json");
		fs::write(&suite, "not json").unwrap();
		let error = run(TestCommand::Native { suite }).unwrap_err().to_string();
		assert_ne!(error, "");
	}

	#[test]
	fn run_commands_dispatch_to_the_binary_runner() {
		let parent = tempfile::tempdir().unwrap();
		let mut args = host_args(&parent.path().join("artifacts"), &["companion_exit"]);
		args.binary = parent.path().join("missing");
		let error = run(TestCommand::Run(args)).unwrap_err().to_string();
		assert!(error.contains("test executable does not exist"), "{error}");
	}
}
