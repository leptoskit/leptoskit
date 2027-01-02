//! Device steps: what `simctl`, `devicectl`, and `adb` can do with no driver
//! session at all.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Child;
use std::process::Command;
use std::thread;
use std::time::Duration;
use std::time::Instant;

use super::Appearance;
use super::Error;
use super::Orientation;
use super::Point;
use super::Target;
use super::TargetKind;
use super::android;
use super::apksim;
use super::remote;
use super::remote::Remote;
use super::snapshot;
use super::tools;
use crate::capture::Screenshot;
use crate::native::Application;

/// Per-run cache for resolved Android device transport metadata so multi-step
/// journeys do not re-query `adb devices`, `ro.droidsim.instance`, or display
/// dimensions before every gesture.
#[derive(Debug, Default)]
pub(super) struct AndroidCache {
	apksim_instance: Option<(String, Option<String>)>,
	display_size: Option<(String, (i64, i64))>,
}

impl AndroidCache {
	pub(super) fn instance(
		&mut self,
		remote: Option<&Remote>,
		serial: &str,
		timeout: Duration,
	) -> Result<Option<String>, Error> {
		if let Some((cached_serial, cached)) = &self.apksim_instance
			&& cached_serial == serial
		{
			return Ok(cached.clone());
		}

		let resolved = apksim::instance(remote, serial, timeout)?;
		self.apksim_instance = Some((serial.to_owned(), resolved.clone()));
		Ok(resolved)
	}

	pub(super) fn is_apksim(&self, serial: &str) -> bool {
		self.apksim_instance
			.as_ref()
			.is_some_and(|(cached_serial, instance)| cached_serial == serial && instance.is_some())
	}

	pub(super) fn set_display_size(&mut self, serial: &str, size: (i64, i64)) {
		if size.0 >= 2 && size.1 >= 2 {
			self.display_size = Some((serial.to_owned(), size));
		}
	}

	pub(super) fn display_size(
		&mut self,
		remote: Option<&Remote>,
		serial: &str,
		timeout: Duration,
	) -> Result<(i64, i64), Error> {
		if let Some((cached_serial, size)) = &self.display_size
			&& cached_serial == serial
		{
			return Ok(*size);
		}

		let size = if let Some(instance) = self.instance(remote, serial, timeout)? {
			apksim::display(&instance, timeout)?
		} else {
			let mut command = tools::adb_shell_command(remote, serial, &["wm", "size"])?;
			let output = tools::run_checked(remote, "adb", &mut command, timeout)?;
			parse_display_size(&output.stdout).ok_or_else(|| {
				Error::Configuration(format!(
					"could not read the display size from {:?}",
					output.stdout.trim()
				))
			})?
		};

		self.set_display_size(serial, size);
		Ok(size)
	}

	pub(super) fn clear_display(&mut self) {
		self.display_size = None;
	}

	pub(super) fn clear(&mut self) {
		self.apksim_instance = None;
		self.display_size = None;
	}
}

fn device_id(target: &Target) -> Result<&str, Error> {
	target
		.device
		.as_deref()
		.filter(|id| !id.trim().is_empty())
		.ok_or_else(|| {
			Error::Configuration(format!(
				"{:?} device steps require target.device",
				target.kind
			))
		})
}

fn only(target: &Target, kind: TargetKind, what: &str) -> Result<(), Error> {
	if target.kind == kind {
		Ok(())
	} else {
		Err(Error::Configuration(format!(
			"{what} needs a {kind:?} target"
		)))
	}
}

/// The Xcode 27 Device Hub link for a particular simulator window.
pub fn device_hub_url(udid: &str) -> String {
	let mut url = reqwest::Url::parse("devices://device/open").expect("valid Device Hub URL");
	url.query_pairs_mut().append_pair("id", udid);
	url.into()
}

/// Boots the target simulator and waits for it to finish booting.
pub fn boot(target: &Target, remote: Option<&Remote>, timeout: Duration) -> Result<(), Error> {
	only(target, TargetKind::IosSimulator, "booting")?;
	let id = device_id(target)?;
	let mut command = tools::simctl_command(remote, &["boot", id], &[])?;

	// An already-booted simulator answers "Unable to boot device in state
	// Booted"; waiting for it below is still the right outcome.
	let started = match tools::run_checked(remote, "simctl", &mut command, timeout) {
		Ok(_) => true,
		Err(error) if error.to_string().contains("Booted") => false,
		Err(error) => return Err(error),
	};

	let mut status = tools::simctl_command(remote, &["bootstatus", id, "-b"], &[])?;
	tools::run_checked(remote, "simctl", &mut status, timeout)?;

	if started && !target.headless {
		let open = |args| super::gestures::ToolPlan::Command {
			program: "open".to_owned(),
			args,
			detach: false,
		};

		// Xcode 27 moved simulator windows to Device Hub.
		let simulator = open(vec!["-a".to_owned(), "Simulator".to_owned()]);
		run_plan(remote, &simulator, timeout)
			.or_else(|_| run_plan(remote, &open(vec![device_hub_url(id)]), timeout))?;
	}

	Ok(())
}

/// Shuts the target simulator down, or stops the emulator behind an
/// `emulator-PORT` serial.
pub(super) fn shutdown_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	let id = device_id(target)?;

	match target.kind {
		TargetKind::IosSimulator => {
			let mut command = tools::simctl_command(remote, &["shutdown", id], &[])?;
			if let Err(error) = tools::run_checked(remote, "simctl", &mut command, timeout)
				&& !error.to_string().contains("Shutdown")
			{
				return Err(error);
			}
			Ok(())
		}

		TargetKind::Android if id.starts_with("emulator-") => {
			if let Some(remote) = remote
				&& remote.is_adb_server()
			{
				return Err(Error::Configuration(format!(
					"stopping an Android emulator requires an ssh:// remote; adb:// remote {:?} \
					 cannot stop a remote emulator because `adb emu kill` connects to the local \
					 emulator console",
					remote.name
				)));
			}

			if let Some(instance) = cache.instance(remote, id, timeout)? {
				let result = apksim::shutdown(id, &instance, timeout);
				cache.clear();
				return result;
			}

			let mut command = tools::adb_command(remote, id, &["emu", "kill"])?;
			tools::run_checked(remote, "adb", &mut command, timeout)?;
			cache.clear();
			Ok(())
		}

		TargetKind::Android => Err(Error::Configuration(
			"shutting down a physical Android device is not a thing; stop the app instead"
				.to_owned(),
		)),
		kind => Err(Error::Configuration(format!(
			"shutdown needs an ios_simulator or android emulator target, not {kind:?}"
		))),
	}
}

fn first_avd(remote: Option<&Remote>, timeout: Duration) -> Result<String, Error> {
	tools::avd_list_on(remote, timeout)
		.unwrap_or_default()
		.lines()
		.map(str::trim)
		.find(|name| !name.is_empty() && !name.starts_with("INFO"))
		.map(str::to_owned)
		.ok_or_else(|| {
			Error::Configuration("no Android AVD installed, create one in Android Studio".into())
		})
}

/// Starts an emulator detached — it outlives this run — and waits for it to
/// finish booting.
pub fn start_emulator(
	target: &Target,
	remote: Option<&Remote>,
	avd: &str,
	port: Option<u16>,
	runtime: Option<apksim::Runtime>,
	timeout: Duration,
) -> Result<String, Error> {
	only(target, TargetKind::Android, "starting an emulator")?;
	let need = if remote.is_some() {
		Some(apksim::Requirement::Remote)
	} else {
		(!avd.is_empty()).then_some(apksim::Requirement::Avd)
	};
	let preference = apksim::preference(runtime)?;
	let mut apksim_fallback_error = None;

	if apksim::select(preference, need)? == apksim::Runtime::Apksim {
		match apksim::boot(port, target.headless, timeout) {
			Ok(serial) => return Ok(serial),
			Err(error) if preference.is_some() => return Err(error),
			Err(error) => {
				eprintln!("Using the Android Emulator because apksim failed to start ({error}).");
				apksim_fallback_error = Some(error);
			}
		}
	}

	let result = start_sdk_emulator(target, remote, avd, port, timeout);

	match (result, apksim_fallback_error) {
		(Ok(serial), _) => Ok(serial),
		(Err(emu_error), Some(apksim_error)) => Err(Error::Tool {
			name: "android".to_owned(),
			detail: format!(
				"apksim failed to start ({apksim_error}), and fallback to the Android Emulator \
				 also failed ({emu_error})"
			),
		}),
		(Err(emu_error), None) => Err(emu_error),
	}
}

fn start_sdk_emulator(
	target: &Target,
	remote: Option<&Remote>,
	avd: &str,
	port: Option<u16>,
	timeout: Duration,
) -> Result<String, Error> {
	if let Some(remote) = remote
		&& remote.is_adb_server()
	{
		return Err(Error::Configuration(format!(
			"starting an emulator requires an ssh:// remote; adb:// remote {:?} only forwards adb \
			 commands",
			remote.name
		)));
	}

	let installed;
	let avd = if avd.is_empty() {
		installed = first_avd(remote, timeout)?;
		installed.as_str()
	} else {
		avd
	};

	let (port, serial) = emulator_address(remote, avd, port, timeout)?;
	let mut command = emulator_command(remote, avd, port, target.headless)?;

	if let Some(remote) = remote {
		tools::run_checked(Some(remote), "emulator", &mut command, timeout)?;
		wait_for_remote_emulator(remote, &serial, timeout)?;
	} else {
		let mut child = tools::spawn_detached_child(&mut command)?;

		// `adb wait-for-device` blocks for the whole deadline even when the
		// emulator process has already exited, which is how a locked AVD turns
		// into a five-minute hang.
		wait_for_emulator(&serial, &mut child, timeout)?;
	}

	let boot = "until [ \"$(getprop sys.boot_completed)\" = 1 ]; do sleep 1; done";
	let wait_cmd = format!("timeout {} sh -c '{boot}'", timeout.as_secs());
	let mut completed = tools::adb_command(remote, &serial, &["shell", &wait_cmd])?;
	tools::run_checked(remote, "adb", &mut completed, timeout)?;
	Ok(serial)
}

// Check both the port and the AVD before starting another emulator.
fn emulator_address(
	remote: Option<&Remote>,
	avd: &str,
	port: Option<u16>,
	timeout: Duration,
) -> Result<(u16, String), Error> {
	let listing = tools::android_list_on(remote, timeout).unwrap_or_default();
	let serials = listing
		.lines()
		.filter_map(|line| line.split_whitespace().next().map(str::to_owned))
		.collect::<Vec<_>>();

	let port = match port {
		Some(port) => port,
		None => (5554..=5682)
			.step_by(2)
			.find(|candidate| {
				!serials
					.iter()
					.any(|serial| serial == &format!("emulator-{candidate}"))
			})
			.ok_or_else(|| {
				Error::Configuration("no free emulator port between 5554 and 5682".to_owned())
			})?,
	};

	if !(5554..=5682).contains(&port) || !port.is_multiple_of(2) {
		return Err(Error::Configuration(
			"emulator port must be even and between 5554 and 5682".to_owned(),
		));
	}

	let serial = format!("emulator-{port}");

	if serials.iter().any(|existing| existing == &serial) {
		return Err(Error::Configuration(format!(
			"device {serial} already exists"
		)));
	}

	for existing in super::inventory::parse_android(&listing)
		.iter()
		.filter(|device| device.kind == super::inventory::DeviceKind::AndroidEmulator)
		.map(|device| &device.id)
	{
		if emulator_avd_name(remote, existing).as_deref() == Some(avd) {
			return Err(Error::Configuration(format!(
				"{avd} is already running as {existing}"
			)));
		}
	}

	Ok((port, serial))
}

/// Flags for a headless Android emulator. On a local Apple Silicon Mac,
/// `LEPTOSKIT_EMULATOR_PROFILE=full` keeps the AVD's renderer and refresh rate.
/// Each caller chooses its own snapshot and process lifetime policy.
pub fn headless_emulator_args(remote: Option<&Remote>) -> Vec<&'static str> {
	headless_flags(
		cfg!(all(target_os = "macos", target_arch = "aarch64")),
		remote,
		std::env::var("LEPTOSKIT_EMULATOR_PROFILE").ok().as_deref(),
	)
}

fn headless_flags(
	apple_silicon: bool,
	remote: Option<&Remote>,
	profile: Option<&str>,
) -> Vec<&'static str> {
	let mut flags = vec!["-no-window", "-no-audio", "-no-boot-anim"];

	// Without a window, auto can fall back to software rendering on Apple
	// Silicon. Only the local host is known to have the same GPU access.
	if apple_silicon && remote.is_none() && profile != Some("full") {
		flags.extend(["-gpu", "host", "-vsync-rate", "30"]);
	}

	flags
}

fn emulator_command(
	remote: Option<&Remote>,
	avd: &str,
	port: u16,
	headless: bool,
) -> Result<Command, Error> {
	let mut args = vec![
		"-avd".to_owned(),
		avd.to_owned(),
		"-port".to_owned(),
		port.to_string(),
	];

	if headless {
		args.extend(
			headless_emulator_args(remote)
				.into_iter()
				.map(str::to_owned),
		);
	} else {
		args.push("-no-audio".to_owned());
	}

	// Full snapshots would make two runs of one journey diverge.
	args.push("-no-snapshot-save".to_owned());

	if let Some(remote) = remote {
		let script = remote::posix_detached_script(&remote.path, "emulator", &args)?;
		remote::ssh_command(remote, &script)
	} else {
		let mut command = tools::android_tool("emulator");
		command.args(args);
		Ok(command)
	}
}

/// How long to wait for an Android activity to take focus after `am start`. The
/// first start of an app after its installation takes several seconds.
const ANDROID_FOCUS_GRACE: Duration = Duration::from_secs(15);

/// How long to keep waiting after the focus line updates. On an API 35
/// emulator the activity is named as the focused window a few hundred
/// milliseconds before it accepts a tap, so the first gesture is dropped.
const ANDROID_FOCUS_SETTLE: Duration = Duration::from_millis(500);

/// Polls until `serial` is online, or the emulator process exits.
fn wait_for_emulator(serial: &str, child: &mut Child, timeout: Duration) -> Result<(), Error> {
	let deadline = Instant::now() + timeout;

	loop {
		match child.try_wait() {
			Ok(Some(status)) => {
				return Err(Error::Tool {
					name: "emulator".to_owned(),
					detail: format!("exited ({status}) before {serial} was ready"),
				});
			}
			Ok(None) => {}
			Err(error) => {
				return Err(Error::Tool {
					name: "emulator".to_owned(),
					detail: error.to_string(),
				});
			}
		}

		if emulator_ready(None, serial) {
			return Ok(());
		}

		if Instant::now() >= deadline {
			return Err(Error::Tool {
				name: "emulator".to_owned(),
				detail: format!(
					"{serial} was not ready within {} seconds",
					timeout.as_secs()
				),
			});
		}

		thread::sleep(Duration::from_millis(200));
	}
}

fn wait_for_remote_emulator(remote: &Remote, serial: &str, timeout: Duration) -> Result<(), Error> {
	let deadline = Instant::now() + timeout;

	loop {
		if emulator_ready(Some(remote), serial) {
			return Ok(());
		}

		if Instant::now() >= deadline {
			return Err(Error::Tool {
				name: format!("emulator on remote {:?}", remote.name),
				detail: format!(
					"{serial} was not ready within {} seconds",
					timeout.as_secs()
				),
			});
		}

		thread::sleep(Duration::from_millis(500));
	}
}

fn emulator_ready(remote: Option<&Remote>, serial: &str) -> bool {
	let Ok(mut command) = tools::adb_command(remote, serial, &["get-state"]) else {
		return false;
	};

	match tools::run(&mut command, Duration::from_secs(3)) {
		Ok(output) => output.success() && output.stdout.trim() == "device",
		Err(_) => false,
	}
}

/// The name `adb emu avd name` prints, before its trailing `OK`.
pub(super) fn parse_emulator_avd_name(stdout: &str) -> Option<&str> {
	stdout
		.lines()
		.map(str::trim)
		.find(|line| !line.is_empty() && *line != "OK")
}

fn emulator_avd_name(remote: Option<&Remote>, serial: &str) -> Option<String> {
	let mut command = tools::adb_command(remote, serial, &["emu", "avd", "name"]).ok()?;
	let output = tools::run(&mut command, Duration::from_secs(3)).ok()?;
	parse_emulator_avd_name(&output.stdout).map(str::to_owned)
}

/// Waits until `package` is the focused window.
///
/// Returning when the grace merely expires used to report the launch as a
/// success while the launcher was still in front, and the gestures that
/// followed never reached the app.
fn wait_until_focused(
	remote: Option<&Remote>,
	serial: &str,
	package: &str,
	grace: Duration,
) -> Result<(), Error> {
	let deadline = Instant::now() + grace;

	loop {
		let focused = android_focus(remote, serial);

		if focused.as_deref().is_some_and(|focused| {
			// An app may start by asking for a permission, in a window of the
			// system's.
			is_of_package(focused, package) || focused.contains("permissioncontroller/")
		}) {
			thread::sleep(ANDROID_FOCUS_SETTLE);

			return Ok(());
		}

		if Instant::now() >= deadline {
			let front = focused.unwrap_or_else(|| "nothing".to_owned());
			return Err(Error::Tool {
				name: "adb".to_owned(),
				detail: format!(
					"{package} never became the focused window; in front is {front}, which is what \
					 a gesture would hit"
				),
			});
		}

		thread::sleep(Duration::from_millis(50));
	}
}

/// The window that has the focus, as `package/activity` or its title.
fn android_focus(remote: Option<&Remote>, serial: &str) -> Option<String> {
	let mut command = tools::adb_shell_command(remote, serial, &["dumpsys", "window"]).ok()?;
	let output = tools::run(&mut command, Duration::from_secs(3)).ok()?;
	focused_window(&output.stdout).map(str::to_owned)
}

fn package_of(identifier: &str) -> &str {
	identifier
		.split('/')
		.next()
		.filter(|name| !name.is_empty())
		.unwrap_or(identifier)
}

/// The focused window in a dump of `dumpsys window`: the last word in
/// `mCurrentFocus=Window{44bded6 u0 com.android.chrome/.Main}`.
fn focused_window(dump: &str) -> Option<&str> {
	dump.lines()
		.filter_map(|line| line.trim().strip_prefix("mCurrentFocus=Window{"))
		.find_map(|window| window.trim_end_matches('}').splitn(3, ' ').nth(2))
}

fn is_of_package(window: &str, package: &str) -> bool {
	window
		.strip_prefix(package)
		.is_some_and(|rest| rest.starts_with('/'))
}

/// Launches an installed app and returns the tool's output, which carries
/// the process id on simulators.
pub(super) fn start_app_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	identifier: &str,
	arguments: &[String],
	environment: &BTreeMap<String, String>,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<String, Error> {
	let id = device_id(target)?;

	match target.kind {
		TargetKind::IosSimulator => {
			let mut args = vec!["launch", id, identifier];
			args.extend(arguments.iter().map(String::as_str));
			// simctl passes child environment through prefixed variables.
			let env: Vec<(String, String)> = environment
				.iter()
				.map(|(name, value)| (format!("SIMCTL_CHILD_{name}"), value.clone()))
				.collect();
			let mut command = tools::simctl_command(remote, &args, &env)?;
			Ok(tools::run_checked(remote, "simctl", &mut command, timeout)?.stdout)
		}
		TargetKind::IosDevice => {
			if !arguments.is_empty() || !environment.is_empty() {
				return Err(Error::Configuration(
					"devicectl launches take no arguments or environment".to_owned(),
				));
			}

			let mut command = tools::devicectl_command(
				remote,
				&["device", "process", "launch", "--device", id, identifier],
			)?;
			Ok(tools::run_checked(remote, "devicectl", &mut command, timeout)?.stdout)
		}
		TargetKind::Android => {
			if !environment.is_empty() {
				return Err(Error::Configuration(
					"Android launches take no environment through am".to_owned(),
				));
			}

			if let Some(instance) = cache.instance(remote, id, timeout)? {
				return start_apksim_app(id, &instance, identifier, arguments, timeout);
			}

			let component = launcher_activity(remote, id, identifier, timeout)?;
			let mut command = start_app_android_command(remote, id, &component, arguments)?;
			let launched = tools::run_checked(remote, "adb", &mut command, timeout)?.stdout;

			// `am start -W` can return while the launcher is still focused.
			// A gesture injected in that gap never reaches the app.
			wait_until_focused(
				remote,
				id,
				package_of(identifier),
				timeout.min(ANDROID_FOCUS_GRACE),
			)?;
			Ok(launched)
		}
		kind => Err(Error::Configuration(format!(
			"start_app needs a mobile target, not {kind:?}"
		))),
	}
}

// The local apksim adb transport always reports an idle window. Ask the instance for focus.
fn start_apksim_app(
	serial: &str,
	instance: &str,
	identifier: &str,
	arguments: &[String],
	timeout: Duration,
) -> Result<String, Error> {
	let component = apksim::activity(instance, identifier, timeout)?;
	let mut command = start_app_android_command(None, serial, &component, arguments)?;
	let package = package_of(identifier);

	let restart = arguments.iter().any(|arg| arg == "-S");
	apksim::stop_running(instance, (!restart).then_some(package), timeout)?;
	let launched = tools::run_checked(None, "adb", &mut command, timeout)?.stdout;
	let name = if instance == "default" {
		package
	} else {
		instance
	};

	apksim::wait_for_focus(name, package, timeout)?;
	Ok(launched)
}

/// Builds the Android `adb shell am start -n <component> <arguments...>`
/// command with every word quoted for the Android device shell.
pub(crate) fn start_app_android_command(
	remote: Option<&Remote>,
	serial: &str,
	component: &str,
	arguments: &[String],
) -> Result<Command, Error> {
	let mut words = vec!["am", "start", "-n", component];
	words.extend(arguments.iter().map(String::as_str));
	tools::adb_shell_command(remote, serial, &words)
}

/// Builds the Android `adb shell cmd package resolve-activity --brief <package>`
/// command with device-shell quoting.
pub(crate) fn launcher_activity_command(
	remote: Option<&Remote>,
	serial: &str,
	package: &str,
) -> Result<Command, Error> {
	tools::adb_shell_command(
		remote,
		serial,
		&["cmd", "package", "resolve-activity", "--brief", package],
	)
}

/// Resolves a package's launcher activity, like `dev.app/.MainActivity`.
fn launcher_activity(
	remote: Option<&Remote>,
	serial: &str,
	package: &str,
	timeout: Duration,
) -> Result<String, Error> {
	let mut command = launcher_activity_command(remote, serial, package)?;
	let output = tools::run_checked(remote, "adb", &mut command, timeout)?;
	let component = output
		.stdout
		.lines()
		.rev()
		.find_map(|line| line.split_whitespace().next())
		.filter(|line| line.contains('/'))
		.ok_or_else(|| {
			Error::Configuration(format!(
				"no launcher activity found for {package}; is it installed?"
			))
		})?;
	Ok(component.to_owned())
}

/// Builds the Android `adb shell am force-stop <identifier>` command with
/// device-shell quoting.
pub(crate) fn stop_app_android_command(
	remote: Option<&Remote>,
	serial: &str,
	identifier: &str,
) -> Result<Command, Error> {
	tools::adb_shell_command(remote, serial, &["am", "force-stop", identifier])
}

/// Terminates an installed app.
pub(super) fn stop_app_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	identifier: &str,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	let id = device_id(target)?;

	match target.kind {
		TargetKind::IosSimulator => {
			let mut command = tools::simctl_command(remote, &["terminate", id, identifier], &[])?;
			tools::run_checked(remote, "simctl", &mut command, timeout)?;
			Ok(())
		}
		TargetKind::IosDevice => {
			let mut command = tools::devicectl_command(
				remote,
				&["device", "process", "terminate", "--device", id, identifier],
			)?;
			tools::run_checked(remote, "devicectl", &mut command, timeout)?;
			Ok(())
		}
		TargetKind::Android => {
			if let Some(instance) = cache.instance(remote, id, timeout)? {
				return apksim::stop(&instance, package_of(identifier), timeout);
			}

			let mut command = stop_app_android_command(remote, id, identifier)?;
			tools::run_checked(remote, "adb", &mut command, timeout)?;
			Ok(())
		}
		kind => Err(Error::Configuration(format!(
			"stop_app needs a mobile target, not {kind:?}"
		))),
	}
}

/// Captures the device's whole screen as PNG bytes.
pub(super) fn screenshot_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<Vec<u8>, Error> {
	let id = device_id(target)?;

	match target.kind {
		TargetKind::IosSimulator => simctl_screenshot(remote, id, timeout),
		TargetKind::Android => {
			if let Some(instance) = cache.instance(remote, id, timeout)? {
				return apksim::screenshot(&instance, timeout);
			}

			let mut command = tools::adb_command(remote, id, &["exec-out", "screencap", "-p"])?;
			Ok(tools::run_checked(remote, "adb", &mut command, timeout)?.raw)
		}
		kind => Err(Error::Configuration(format!(
			"device screenshots need an ios_simulator or android target, not {kind:?}; the \
				 screenshot step works everywhere a session does"
		))),
	}
}

/// Builds the remote POSIX script for capturing an iOS simulator screenshot to
/// a temporary file, streaming it back on stdout, and deleting it on exit or
/// hang-up.
fn simctl_screenshot_script(
	extra_paths: &[String],
	udid: &str,
	display: Option<&str>,
) -> Result<String, Error> {
	remote::validate_no_nul(udid, "simulator UDID")?;
	let quoted_udid = remote::posix_quote(udid);
	let display = display.map_or_else(String::new, |display| {
		format!(" {}", remote::posix_quote(&format!("--display={display}")))
	});
	Ok(format!(
		"{}\
		tmpbase=\"${{TMPDIR:-/tmp}}\"\n\
		case \"$tmpbase\" in -*) tmpbase=\"./$tmpbase\" ;; esac\n\
		tmp=$(mktemp -- \"$tmpbase/leptoskit-shot.XXXXXX\") || exit 1\n\
		trap 'rm -f -- \"$tmp\"' EXIT HUP INT TERM\n\
		xcrun simctl io {quoted_udid} screenshot --type=png{display} \"$tmp\" >/dev/null && cat -- \"$tmp\"\n",
		remote::path_preamble(extra_paths)
	))
}

/// The two displays of an iPhone that folds, by the names `simctl` has for
/// them: the outer one, and the one inside.
const FOLDING_DISPLAYS: [&str; 2] = ["primary", "primary-1"];

fn simctl_screenshot(
	remote: Option<&Remote>,
	udid: &str,
	timeout: Duration,
) -> Result<Vec<u8>, Error> {
	match simctl_picture(remote, udid, None, timeout) {
		Err(Error::Tool { detail, .. }) if detail.contains("--display") => {}
		picture => return picture,
	}

	// `simctl` doesn't tell which of them is on, and takes a picture of
	// either.
	let pictures = FOLDING_DISPLAYS
		.map(|display| simctl_picture(remote, udid, Some(display), timeout))
		.into_iter()
		.collect::<Result<Vec<_>, _>>()?;

	Ok(lit(pictures))
}

/// The first picture that shows something, else the first. A display that is
/// off is one colour from edge to edge.
fn lit(mut pictures: Vec<Vec<u8>>) -> Vec<u8> {
	let shows_something = |picture: &Vec<u8>| {
		Screenshot::from_png(picture.clone())
			.and_then(|picture| picture.distinct_colors(1))
			.is_ok_and(|colors| colors > 1)
	};
	let index = pictures.iter().position(shows_something).unwrap_or(0);

	pictures.swap_remove(index)
}

/// A picture of one display of a simulator, or of its only one.
fn simctl_picture(
	remote: Option<&Remote>,
	udid: &str,
	display: Option<&str>,
	timeout: Duration,
) -> Result<Vec<u8>, Error> {
	let Some(remote) = remote else {
		let path = std::env::temp_dir().join(format!(
			"leptoskit-screenshot-{}-{}.png",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.expect("clock moved backwards")
				.as_nanos()
		));
		let mut command = tools::simctl();
		command.args(["io", udid, "screenshot"]);

		if let Some(display) = display {
			command.arg(format!("--display={display}"));
		}

		command.arg(&path);

		let bytes = match super::tool(&mut command, timeout) {
			Ok(_) => std::fs::read(&path),
			Err(error) => {
				let _ = std::fs::remove_file(&path);
				return Err(error);
			}
		};

		let _ = std::fs::remove_file(&path);

		return Ok(bytes?);
	};

	if !remote.is_ssh() {
		return Err(Error::Configuration(format!(
			"simctl screenshots are not available on adb:// remote {:?}",
			remote.name
		)));
	}

	let script = simctl_screenshot_script(&remote.path, udid, display)?;
	let mut command = remote::ssh_command(remote, &script)?;
	Ok(tools::run_checked(Some(remote), "simctl", &mut command, timeout)?.raw)
}

/// Taps absolute screen pixels with Android's input tool.
pub(super) fn tap_point_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	x: i64,
	y: i64,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	only(target, TargetKind::Android, "coordinate taps")?;
	let serial = device_id(target)?;
	require_on_display_with_cache(remote, serial, &[(x, y)], timeout, cache)?;
	let xs = x.to_string();
	let ys = y.to_string();

	if let Some(instance) = cache.instance(remote, serial, timeout)? {
		return apksim::input(&instance, &["tap", &xs, &ys], timeout);
	}

	let mut command = tools::adb_shell_command(remote, serial, &["input", "tap", &xs, &ys])?;
	tools::run_checked(remote, "adb", &mut command, timeout)?;
	Ok(())
}

/// Taps absolute screen pixels twice in a row with Android's input tool.
pub(super) fn double_tap_point_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	at: Point,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	only(target, TargetKind::Android, "coordinate taps")?;
	let serial = device_id(target)?;
	require_on_display_with_cache(remote, serial, &[(at.x, at.y)], timeout, cache)?;

	if cache.instance(remote, serial, timeout)?.is_some() {
		return Err(apksim::unsupported(
			"separate CLI taps cannot guarantee double-tap timing",
		));
	}

	let plan = super::gestures::android_double_tap(serial, at)?;
	run_plan(remote, &plan, timeout).map(|_| ())
}

/// Drags between absolute screen pixels with Android's input tool.
pub(super) fn swipe_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	start: Point,
	end: Point,
	duration_ms: Option<u64>,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	only(target, TargetKind::Android, "coordinate swipes")?;
	let serial = device_id(target)?;
	require_on_display_with_cache(
		remote,
		serial,
		&[(start.x, start.y), (end.x, end.y)],
		timeout,
		cache,
	)?;
	let duration = duration_ms.unwrap_or(300).to_string();
	let sx = start.x.to_string();
	let sy = start.y.to_string();
	let ex = end.x.to_string();
	let ey = end.y.to_string();

	if let Some(instance) = cache.instance(remote, serial, timeout)? {
		return apksim::input(
			&instance,
			&["swipe", &sx, &sy, &ex, &ey, &duration],
			timeout,
		);
	}

	let mut command = tools::adb_shell_command(
		remote,
		serial,
		&["input", "swipe", &sx, &sy, &ex, &ey, &duration],
	)?;
	tools::run_checked(remote, "adb", &mut command, timeout)?;
	Ok(())
}

/// Builds the Android `adb shell input keyevent <key>` command with
/// device-shell quoting.
pub(crate) fn key_command(
	remote: Option<&Remote>,
	serial: &str,
	key: &str,
) -> Result<Command, Error> {
	remote::validate_no_nul(key, "keyevent code")?;

	if key.is_empty() || key.contains(char::is_whitespace) {
		return Err(Error::Configuration(
			"key must be one keyevent code".to_owned(),
		));
	}

	tools::adb_shell_command(remote, serial, &["input", "keyevent", key])
}

/// Presses one Android key event code.
pub(super) fn key_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	key: &str,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	only(target, TargetKind::Android, "key events")?;
	let serial = device_id(target)?;

	if let Some(instance) = cache.instance(remote, serial, timeout)? {
		return apksim::input(
			&instance,
			&["key", key.trim_start_matches("KEYCODE_")],
			timeout,
		);
	}

	let mut command = key_command(remote, serial, key)?;
	tools::run_checked(remote, "adb", &mut command, timeout)?;
	Ok(())
}

/// Runs the `input` words of one key press on an Android device.
pub(super) fn press_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	words: &[String],
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	only(target, TargetKind::Android, "key presses")?;
	let serial = device_id(target)?;
	let words: Vec<&str> = words.iter().map(String::as_str).collect();

	if let Some(instance) = cache.instance(remote, serial, timeout)? {
		if let ["input", "text", text] = words.as_slice() {
			return apksim::input_text(&instance, text, timeout);
		}

		let spec = words[2..]
			.iter()
			.map(|word| {
				word.strip_suffix("_LEFT")
					.filter(|name| matches!(*name, "CTRL" | "ALT" | "SHIFT" | "META"))
					.unwrap_or(word)
			})
			.collect::<Vec<_>>()
			.join("+");

		return apksim::input(&instance, &["key", &spec], timeout);
	}

	let mut command = tools::adb_shell_command(remote, serial, &words)?;
	tools::run_checked(remote, "adb", &mut command, timeout)?;
	Ok(())
}

/// Turns an Android device, and keeps it from turning back by itself.
pub(super) fn rotate_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	orientation: Orientation,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	only(target, TargetKind::Android, "rotation")?;
	let serial = device_id(target)?;
	cache.clear_display();

	if let Some(instance) = cache.instance(remote, serial, timeout)? {
		return apksim::rotate(&instance, orientation, timeout);
	}

	let turn = match orientation {
		Orientation::Portrait => "0",
		Orientation::Landscape => "1",
	};

	for (setting, value) in [("accelerometer_rotation", "0"), ("user_rotation", turn)] {
		let mut command = tools::adb_shell_command(
			remote,
			serial,
			&["settings", "put", "system", setting, value],
		)?;
		tools::run_checked(remote, "adb", &mut command, timeout)?;
	}

	Ok(())
}

/// Empties the focused Android input: selects all of it, then deletes.
pub(super) fn clear_text_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	only(target, TargetKind::Android, "clearing text")?;
	let serial = device_id(target)?;

	if let Some(instance) = cache.instance(remote, serial, timeout)? {
		return apksim::clear_text(&instance, timeout);
	}

	let words = |words: &[&str]| {
		words
			.iter()
			.map(|word| (*word).to_owned())
			.collect::<Vec<_>>()
	};
	press_with_cache(
		target,
		remote,
		&words(&["input", "keycombination", "CTRL_LEFT", "A"]),
		timeout,
		cache,
	)?;
	press_with_cache(
		target,
		remote,
		&words(&["input", "keyevent", "DEL"]),
		timeout,
		cache,
	)
}

/// Builds the `adb exec-out uiautomator dump /dev/tty` command for Android
/// screen snapshots.
pub(crate) fn snapshot_dump_command(
	remote: Option<&Remote>,
	serial: &str,
) -> Result<Command, Error> {
	tools::adb_command(
		remote,
		serial,
		&["exec-out", "uiautomator", "dump", "/dev/tty"],
	)
}

/// Reads the Android accessibility tree as XML, with Android's own
/// `uiautomator` where the helper doesn't start. That one gives up on a screen
/// that never stands still.
pub(super) fn android_screen_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<String, Error> {
	only(target, TargetKind::Android, "the Android screen reader")?;
	let serial = device_id(target)?;

	if let Some(instance) = cache.instance(remote, serial, timeout)? {
		return apksim::screen(&instance, timeout);
	}

	match android::tree(remote, serial, timeout) {
		Ok(tree) => Ok(tree),
		Err(error @ Error::Timeout(_)) => Err(error),
		Err(_) => uiautomator_screen(remote, serial, timeout),
	}
}

/// Retry once because a busy screen can interrupt a uiautomator dump.
fn uiautomator_screen(
	remote: Option<&Remote>,
	serial: &str,
	timeout: Duration,
) -> Result<String, Error> {
	for attempt in 0..2 {
		let mut command = snapshot_dump_command(remote, serial)?;
		let output = tools::run(&mut command, timeout)?;

		if !output.success() {
			// Do not retry missing-tool or SSH connection failures.
			if remote.is_some_and(Remote::is_ssh) && matches!(output.code, Some(127 | 255)) {
				return Err(remote::classify_tool_failure(remote, "adb", &output));
			}

			if attempt == 0 {
				thread::sleep(Duration::from_millis(500));
				continue;
			}

			return Err(remote::classify_tool_failure(remote, "adb", &output));
		}

		let cleaned = snapshot::clean_xml(&output.stdout);

		if !cleaned.is_empty() && roxmltree::Document::parse(cleaned).is_ok() {
			return Ok(output.stdout);
		}

		if attempt == 0 {
			thread::sleep(Duration::from_millis(500));
			continue;
		}

		let detail = if !output.stderr.trim().is_empty() {
			output.stderr.trim().to_owned()
		} else if !output.stdout.trim().is_empty() {
			output.stdout.trim().chars().take(400).collect()
		} else {
			"uiautomator dump returned empty output".to_owned()
		};
		return Err(Error::Tool {
			name: "adb".to_owned(),
			detail: format!("uiautomator dump failed: {detail}"),
		});
	}

	unreachable!("retry loop always returns on attempt 1")
}

/// Splits one line of text into chunks so a literal `%` never directly precedes
/// an `s` within a single `adb shell input text` call (which Android decodes as
/// a space character).
fn split_adb_input_line(line: &str) -> Vec<&str> {
	let mut chunks = Vec::new();
	let mut start = 0usize;
	let bytes = line.as_bytes();
	let mut idx = 0usize;

	while idx + 1 < bytes.len() {
		if bytes[idx] == b'%' && bytes[idx + 1] == b's' {
			chunks.push(&line[start..=idx]);
			start = idx + 1;
		}

		idx += 1;
	}

	if start < line.len() {
		chunks.push(&line[start..]);
	}

	chunks
}

/// Builds the `adb shell input text <quoted>` command for one already-split
/// single-line chunk. Spaces become `%s` (which Android's `input text` decodes
/// as space), and the shared device-shell quoter quotes any shell
/// metacharacters (including `%`).
pub(crate) fn input_text_command(
	remote: Option<&Remote>,
	serial: &str,
	text: &str,
) -> Result<Command, Error> {
	remote::validate_no_nul(text, "device text input")?;

	if text.contains('\r') || text.contains('\n') {
		return Err(Error::Configuration(
			"single-line device text input must not contain CR or LF".to_owned(),
		));
	}

	let escaped = text.replace(' ', "%s");
	tools::adb_shell_command(remote, serial, &["input", "text", &escaped])
}

/// Builds the full sequence of `adb shell input text` and `input keyevent 66`
/// commands needed to type `text` literally on Android, splitting literal `%s`
/// across separate `input text` calls so Android does not turn them into
/// spaces, and turning each `\n` into Enter (`keyevent 66`).
pub(crate) fn input_text_commands(
	remote: Option<&Remote>,
	serial: &str,
	text: &str,
) -> Result<Vec<Command>, Error> {
	remote::validate_no_nul(text, "device text input")?;

	if text.contains('\r') {
		return Err(Error::Configuration(
			"device text input cannot contain carriage return characters".to_owned(),
		));
	}

	if text.is_empty() {
		return Ok(Vec::new());
	}

	let mut commands = Vec::new();
	let lines: Vec<&str> = text.split('\n').collect();

	for (idx, line) in lines.iter().enumerate() {
		for chunk in split_adb_input_line(line) {
			commands.push(input_text_command(remote, serial, chunk)?);
		}

		if idx + 1 < lines.len() {
			commands.push(tools::adb_shell_command(
				remote,
				serial,
				&["input", "keyevent", "66"],
			)?);
		}
	}

	Ok(commands)
}

/// Types text into the focused Android input, after what it holds. The keys of
/// a US keyboard are pressed one by one, newlines as Enter (`keyevent 66`);
/// other characters are put in at once.
pub(super) fn input_text_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	text: &str,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	only(target, TargetKind::Android, "device text input")?;
	let serial = device_id(target)?;

	if let Some(instance) = cache.instance(remote, serial, timeout)? {
		return apksim::input_text(&instance, text, timeout);
	}

	if !text.is_ascii() {
		return android::enter(remote, serial, text, false, timeout);
	}

	for mut command in input_text_commands(remote, serial, text)? {
		tools::run_checked(remote, "adb", &mut command, timeout)?;
	}

	Ok(())
}

/// Types text into the focused Android input in place of what it holds.
pub(super) fn replace_text_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	text: &str,
	already_empty: bool,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	only(target, TargetKind::Android, "device text input")?;
	let serial = device_id(target)?;

	if !text.is_ascii() && cache.instance(remote, serial, timeout)?.is_none() {
		return android::enter(remote, serial, text, true, timeout);
	}

	if !already_empty {
		clear_text_with_cache(target, remote, timeout, cache)?;
	}

	if !text.is_empty() {
		input_text_with_cache(target, remote, text, timeout, cache)?;
	}

	Ok(())
}

/// Builds the platform command for [`open_url`].
pub(crate) fn open_url_command(
	target: &Target,
	remote: Option<&Remote>,
	url: &str,
) -> Result<(&'static str, Command), Error> {
	remote::validate_no_nul(url, "open_url url")?;

	if url.trim().is_empty() {
		return Err(Error::Configuration("open_url requires a url".to_owned()));
	}

	if url.contains('\n') || url.contains('\r') {
		return Err(Error::Configuration(
			"open_url url must not contain control characters".to_owned(),
		));
	}

	match target.kind {
		TargetKind::Android => {
			let id = device_id(target)?;
			let command = tools::adb_shell_command(
				remote,
				id,
				&["am", "start", "-a", "android.intent.action.VIEW", "-d", url],
			)?;
			Ok(("adb", command))
		}
		TargetKind::IosSimulator => {
			let id = device_id(target)?;
			let command = tools::simctl_command(remote, &["openurl", id, url], &[])?;
			Ok(("simctl", command))
		}
		TargetKind::Macos => Ok(("open", mac_open_url(target, remote, url)?)),
		kind => Err(Error::Configuration(format!(
			"open_url is not supported on {} (supported on android, ios_simulator, and macos)",
			kind.as_str()
		))),
	}
}

/// `open <url>` on a Mac, in the target's app when it has one.
fn mac_open_url(target: &Target, remote: Option<&Remote>, url: &str) -> Result<Command, Error> {
	if url.starts_with('-') {
		return Err(Error::Configuration(format!("{url:?} is not a url")));
	}

	let mut arguments = Vec::new();

	if let Some(Application::Identifier(app)) = &target.application {
		arguments.extend(["-b".to_owned(), app.clone()]);
	}

	arguments.push(url.to_owned());

	match remote {
		None => {
			let mut command = Command::new("open");
			command.args(arguments);
			Ok(command)
		}
		Some(remote) if remote.is_ssh() => {
			remote::ssh_exec_command(remote, &[], "open", &arguments)
		}
		Some(remote) => Err(Error::Configuration(format!(
			"a Mac isn't reached through adb:// remote {:?}",
			remote.name
		))),
	}
}

/// Opens a URL or deep link on an Android device, an iOS simulator, or a Mac:
/// there in the target's app, or else in the default browser.
pub fn open_url(
	target: &Target,
	remote: Option<&Remote>,
	url: &str,
	timeout: Duration,
) -> Result<String, Error> {
	let (tool_name, mut command) = open_url_command(target, remote, url)?;
	Ok(tools::run_checked(remote, tool_name, &mut command, timeout)?.stdout)
}

/// Builds the platform command for [`set_appearance`].
pub(crate) fn set_appearance_command(
	target: &Target,
	remote: Option<&Remote>,
	mode: Appearance,
) -> Result<(&'static str, Command), Error> {
	match target.kind {
		TargetKind::Android => {
			let id = device_id(target)?;
			let night = match mode {
				Appearance::Dark => "yes",
				Appearance::Light => "no",
			};

			let command = tools::adb_shell_command(remote, id, &["cmd", "uimode", "night", night])?;
			Ok(("adb", command))
		}
		TargetKind::IosSimulator => {
			let id = device_id(target)?;
			let appearance = match mode {
				Appearance::Dark => "dark",
				Appearance::Light => "light",
			};

			let command =
				tools::simctl_command(remote, &["ui", id, "appearance", appearance], &[])?;
			Ok(("simctl", command))
		}
		kind => Err(Error::Configuration(format!(
			"set_appearance is not supported on {} (supported on android and ios_simulator)",
			kind.as_str()
		))),
	}
}

/// Sets light or dark mode on an Android device or iOS simulator.
pub(super) fn set_appearance_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	mode: Appearance,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	if target.kind == TargetKind::Android
		&& let Some(instance) = cache.instance(remote, device_id(target)?, timeout)?
	{
		return apksim::appearance(&instance, mode, timeout);
	}

	let (tool_name, mut command) = set_appearance_command(target, remote, mode)?;
	tools::run_checked(remote, tool_name, &mut command, timeout)?;
	Ok(())
}

/// Builds the platform command for [`clear_app_data`].
pub(crate) fn clear_app_data_command(
	target: &Target,
	remote: Option<&Remote>,
	identifier: &str,
) -> Result<(&'static str, Command), Error> {
	remote::validate_no_nul(identifier, "clear_app_data identifier")?;

	if identifier.trim().is_empty() || identifier.chars().any(char::is_whitespace) {
		return Err(Error::Configuration(
			"clear_app_data requires a valid package identifier".to_owned(),
		));
	}

	match target.kind {
		TargetKind::Android => {
			let id = device_id(target)?;
			let command = tools::adb_shell_command(remote, id, &["pm", "clear", identifier])?;
			Ok(("adb", command))
		}
		kind => Err(Error::Configuration(format!(
			"clear_app_data is not supported on {} (Android only)",
			kind.as_str()
		))),
	}
}

/// Clears an installed Android package's stored data (`pm clear`).
pub(super) fn clear_app_data_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	identifier: &str,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<String, Error> {
	let (tool_name, mut command) = clear_app_data_command(target, remote, identifier)?;

	if let Some(instance) = cache.instance(remote, device_id(target)?, timeout)? {
		apksim::stop(&instance, identifier, timeout)?;
	}

	Ok(tools::run_checked(remote, tool_name, &mut command, timeout)?.stdout)
}

/// Reads recent system logs.
pub fn logs(
	target: &Target,
	remote: Option<&Remote>,
	tail: Option<u64>,
	minutes: Option<u64>,
	timeout: Duration,
) -> Result<String, Error> {
	let id = device_id(target)?;

	let text = match target.kind {
		TargetKind::Android => {
			let lines = tail.unwrap_or(500).to_string();
			let mut command = tools::adb_shell_command(
				remote,
				id,
				&["logcat", "-d", "-v", "time", "-t", &lines],
			)?;
			tools::run_checked(remote, "adb", &mut command, timeout)?.stdout
		}
		TargetKind::IosSimulator => {
			let window = format!("--last={}m", minutes.unwrap_or(5));
			let mut command = tools::simctl_command(
				remote,
				&["spawn", id, "log", "show", &window, "--style", "compact"],
				&[],
			)?;
			let full = tools::run_checked(remote, "simctl", &mut command, timeout)?.stdout;
			let keep = tail.unwrap_or(500) as usize;
			if full.lines().count() > keep {
				let skipped = full.lines().count() - keep;
				let kept: Vec<&str> = full.lines().skip(skipped).collect();
				format!("… {} earlier lines …\n{}", skipped, kept.join("\n"))
			} else {
				full
			}
		}
		kind => {
			return Err(Error::Configuration(format!(
				"logs need an android or ios_simulator target, not {kind:?}"
			)));
		}
	};

	Ok(text)
}

/// Installs a mobile package, or checks that a desktop path exists.
///
/// # Errors
///
/// The path is empty, a desktop path is missing, the web has nothing to
/// install, or the platform tool fails.
pub(super) fn install_app_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	path: &str,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<String, Error> {
	if path.trim().is_empty() {
		return Err(Error::Configuration(
			"install needs a package path".to_owned(),
		));
	}

	match target.kind {
		TargetKind::Macos | TargetKind::Linux | TargetKind::Windows => {
			install_desktop_check(target.kind, remote, path, timeout)
		}
		TargetKind::Web => Err(Error::Configuration(
			"web targets have nothing to install".to_owned(),
		)),
		kind => {
			let device = device_id(target)?;

			if let Some(remote) = remote {
				if remote.is_ssh() {
					return install_package_over_ssh(remote, kind, device, path, timeout);
				}

				if kind != TargetKind::Android {
					return Err(Error::Configuration(format!(
						"installing a {kind:?} package requires an ssh:// remote; adb:// remote \
						 {:?} only supports Android",
						remote.name
					)));
				}
			}

			let plan = super::gestures::install_plan(kind, device, path)?;

			if kind == TargetKind::Android
				&& let Some(instance) = cache.instance(remote, device, timeout)?
			{
				apksim::stop_running(&instance, None, timeout)?;
			}

			run_plan(remote, &plan, timeout)
		}
	}
}

fn install_desktop_check(
	kind: TargetKind,
	remote: Option<&Remote>,
	path: &str,
	timeout: Duration,
) -> Result<String, Error> {
	let Some(remote) = remote else {
		return if Path::new(path).exists() {
			Ok(format!("desktop app at {path}"))
		} else {
			Err(Error::Configuration(format!(
				"nothing to install at {path}"
			)))
		};
	};

	if kind == TargetKind::Windows {
		return Err(Error::Configuration(format!(
			"remote Windows machines are not supported (remote {:?})",
			remote.name
		)));
	}

	if !remote.is_ssh() {
		return Err(Error::Configuration(format!(
			"desktop install checks require an ssh:// remote, not adb:// remote {:?}",
			remote.name
		)));
	}

	let mut command =
		remote::ssh_exec_command(remote, &[], "test", &["-e".to_owned(), path.to_owned()])?;
	let output = tools::run(&mut command, timeout)?;

	if output.success() {
		Ok(format!("desktop app at {path} on remote {:?}", remote.name))
	} else if output.code == Some(255) || output.code == Some(127) {
		Err(remote::classify_ssh_failure(&remote.name, "test", &output))
	} else {
		Err(Error::Configuration(format!(
			"nothing to install at {path} on remote {:?}",
			remote.name
		)))
	}
}

/// Minimum timeout for uploading and installing a mobile package over SSH.
const UPLOAD_MIN_TIMEOUT: Duration = Duration::from_mins(2);

/// Maximum automatic timeout for package upload and install (30 minutes).
const UPLOAD_MAX_TIMEOUT: Duration = Duration::from_mins(30);

/// Conservative throughput floor used to scale upload deadlines (256 KiB/s,
/// adding 4 seconds per MiB on top of [`UPLOAD_MIN_TIMEOUT`]).
const UPLOAD_BYTES_PER_SECOND: u64 = 256 * 1024;

/// Computes a deadline suited to uploading `payload_bytes` over SSH and
/// installing the staged package, without shrinking an explicit larger
/// `base_timeout`.
pub(crate) fn upload_timeout(base_timeout: Duration, payload_bytes: usize) -> Duration {
	let transfer_secs = (payload_bytes as u64).div_ceil(UPLOAD_BYTES_PER_SECOND);
	let computed = UPLOAD_MIN_TIMEOUT.saturating_add(Duration::from_secs(transfer_secs));
	computed.min(UPLOAD_MAX_TIMEOUT).max(base_timeout)
}

/// Archives `file_name` under `parent` into tar bytes using `--` and a `./`
/// prefix so names starting with `-` (such as `--version`) are never read as
/// `tar` options.
fn pack_directory_for_upload(
	parent: &Path,
	file_name: &str,
	timeout: Duration,
) -> Result<Vec<u8>, Error> {
	let mut tar = Command::new("tar");
	tar.args(["-cf", "-", "-C"])
		.arg(parent)
		.arg("--")
		.arg(format!("./{file_name}"));
	let packed = tools::run(&mut tar, timeout)?;

	if !packed.success() {
		return Err(Error::Tool {
			name: "tar".to_owned(),
			detail: packed.failure(),
		});
	}

	Ok(packed.raw)
}

/// Builds the remote POSIX script that stages an uploaded package into a
/// temporary directory, installs it, and removes the staging directory on exit
/// or hang-up.
fn install_package_script(
	extra_paths: &[String],
	kind: TargetKind,
	device: &str,
	file_name: &str,
	unpack_cmd: &str,
) -> Result<(&'static str, String), Error> {
	remote::validate_no_nul(device, "device id")?;
	remote::validate_no_nul(file_name, "package name")?;
	let quoted_device = remote::posix_quote(device);
	let quoted_name = remote::posix_quote(file_name);

	let (tool_name, install_cmd) = match kind {
		TargetKind::Android => ("adb", format!("adb -s {quoted_device} install -r \"$pkg\"")),
		TargetKind::IosSimulator => (
			"simctl",
			format!("xcrun simctl install {quoted_device} \"$pkg\""),
		),
		TargetKind::IosDevice => (
			"devicectl",
			format!("xcrun devicectl device install app --device {quoted_device} \"$pkg\""),
		),
		_ => {
			return Err(Error::Configuration(format!(
				"cannot upload package for {kind:?}"
			)));
		}
	};

	let script = format!(
		"{}\
		tmpbase=\"${{TMPDIR:-/tmp}}\"\n\
		case \"$tmpbase\" in -*) tmpbase=\"./$tmpbase\" ;; esac\n\
		dir=$(mktemp -d -- \"$tmpbase/leptoskit-pkg.XXXXXX\") || exit 1\n\
		trap 'rm -rf -- \"$dir\"' EXIT HUP INT TERM\n\
		pkg=\"$dir/\"{quoted_name}\n\
		{unpack_cmd} || exit 1\n\
		{install_cmd} </dev/null\n",
		remote::path_preamble(extra_paths)
	);
	Ok((tool_name, script))
}

fn install_package_over_ssh(
	remote: &Remote,
	kind: TargetKind,
	device: &str,
	local_path: &str,
	timeout: Duration,
) -> Result<String, Error> {
	let path = Path::new(local_path);
	let metadata = std::fs::metadata(path).map_err(|error| {
		Error::Configuration(format!("reading local package {local_path:?}: {error}"))
	})?;
	let file_name = path
		.file_name()
		.and_then(|name| name.to_str())
		.filter(|name| !name.is_empty() && !name.contains('/') && *name != "." && *name != "..")
		.ok_or_else(|| Error::Configuration(format!("invalid package path {local_path:?}")))?;

	let (payload, unpack_cmd) = if metadata.is_dir() {
		let parent = path
			.parent()
			.filter(|dir| !dir.as_os_str().is_empty())
			.unwrap_or_else(|| Path::new("."));
		let raw = pack_directory_for_upload(parent, file_name, timeout)?;
		(raw, "tar -xf - -C \"$dir\"")
	} else {
		let bytes = std::fs::read(path)?;
		(bytes, "cat > \"$pkg\"")
	};

	let (tool_name, script) =
		install_package_script(&remote.path, kind, device, file_name, unpack_cmd)?;
	let mut command = remote::ssh_command(remote, &script)?;
	let effective_timeout = upload_timeout(timeout, payload.len());
	let output = tools::run_feeding(&mut command, effective_timeout, Some(&payload))?;

	if !output.success() {
		return Err(remote::classify_ssh_failure(
			&remote.name,
			tool_name,
			&output,
		));
	}

	Ok(output.stdout)
}

/// Launches an app. Mobile targets use the platform launch tool. Desktop
/// targets launch the path or, on macOS, a bundle id.
///
/// # Errors
///
/// The identifier is empty, the target cannot launch it, or the tool fails.
pub(super) fn open_app_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	identifier: &str,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<String, Error> {
	if identifier.trim().is_empty() {
		return Err(Error::Configuration(
			"open needs an identifier or path".to_owned(),
		));
	}

	match target.kind {
		TargetKind::IosSimulator | TargetKind::IosDevice | TargetKind::Android => {
			start_app_with_cache(
				target,
				remote,
				identifier,
				&[],
				&BTreeMap::new(),
				timeout,
				cache,
			)
		}
		TargetKind::Linux => {
			if let Some(remote) = remote {
				return Err(Error::Configuration(format!(
					"open_app cannot launch a Linux desktop binary on remote {:?} without a \
					 display session; use a driver session instead",
					remote.name
				)));
			}

			open_linux(identifier, timeout)
		}
		TargetKind::Windows => {
			if let Some(remote) = remote {
				return Err(Error::Configuration(format!(
					"remote Windows machines are not supported (remote {:?})",
					remote.name
				)));
			}

			run_plan(
				None,
				&super::gestures::open_plan(target.kind, identifier)?,
				timeout,
			)
		}
		TargetKind::Macos => run_plan(
			remote,
			&super::gestures::open_plan(target.kind, identifier)?,
			timeout,
		),
		TargetKind::Web => Err(Error::Configuration(
			"web targets open with a url".to_owned(),
		)),
	}
}

/// How long a Linux open waits for a visible window before gestures run.
const LINUX_WINDOW_GRACE: Duration = Duration::from_secs(2);

/// Launches a Linux binary and waits until one of its windows is visible.
///
/// A process that exits has nothing to show. A process that stays up without
/// a window for [`LINUX_WINDOW_GRACE`] is an error: a gesture sent then hits
/// the desktop.
fn open_linux(identifier: &str, timeout: Duration) -> Result<String, Error> {
	open_linux_waiting(identifier, timeout, LINUX_WINDOW_GRACE)
}

/// Launches a Linux binary. `grace` is how long to wait for a visible window
/// when the process stays up. A process that exits has no window to wait for.
/// A process that is still up with no window when `grace` ends is an error.
fn open_linux_waiting(
	identifier: &str,
	timeout: Duration,
	grace: Duration,
) -> Result<String, Error> {
	let plan = super::gestures::open_plan(TargetKind::Linux, identifier)?;
	let super::gestures::ToolPlan::Command {
		program,
		args,
		detach: true,
	} = plan
	else {
		return Err(Error::Configuration(
			"linux apps open as a detached path".to_owned(),
		));
	};
	let mut command = Command::new(program);
	command.args(args);
	let mut child = tools::spawn_detached_child(&mut command)?;
	let pid = child.id();
	let deadline = Instant::now() + grace.min(timeout);

	loop {
		if linux_window_visible(pid) {
			break;
		}

		match child.try_wait() {
			Ok(Some(_)) => break,

			Ok(None) if Instant::now() >= deadline => {
				let _ = child.kill();
				let _ = child.wait();
				return Err(Error::Tool {
					name: identifier.to_owned(),
					detail: format!("pid {pid} never showed a window"),
				});
			}

			Ok(None) => thread::sleep(Duration::from_millis(20)),
			Err(error) => {
				return Err(Error::Tool {
					name: identifier.to_owned(),
					detail: error.to_string(),
				});
			}
		}
	}

	Ok(format!("pid {pid}"))
}

/// Whether `pid` has a visible window. Activates the first one so a following
/// pointer gesture hits that app.
fn linux_window_visible(pid: u32) -> bool {
	let Ok(output) = Command::new("xdotool")
		.args(["search", "--pid", &pid.to_string(), "--onlyvisible"])
		.output()
	else {
		return false;
	};
	let text = String::from_utf8_lossy(&output.stdout);
	let Some(id) = text.split_whitespace().next() else {
		return false;
	};

	if id.is_empty() {
		return false;
	}

	let _ = Command::new("xdotool")
		.args(["windowactivate", id])
		.status();
	true
}

/// Taps with `adb` or `xdotool`.
///
/// # Errors
///
/// The target is not Android or Linux, or the tool fails.
pub(super) fn inject_tap_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	x: i64,
	y: i64,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	let plan = match target.kind {
		TargetKind::Android => {
			let serial = device_id(target)?;

			if cache.instance(remote, serial, timeout)?.is_some() {
				return tap_point_with_cache(target, remote, x, y, timeout, cache);
			}

			require_on_display_with_cache(remote, serial, &[(x, y)], timeout, cache)?;
			super::gestures::android_tap(serial, x, y)?
		}
		TargetKind::Linux => {
			reject_remote_xdotool(remote, "inject_tap")?;
			super::gestures::xdotool_tap(x, y)?
		}
		kind => {
			return Err(Error::Configuration(format!(
				"inject_tap drives android and linux, not {kind:?}"
			)));
		}
	};

	run_plan(remote, &plan, timeout).map(|_| ())
}

/// Long-presses with `adb` or `xdotool`.
///
/// # Errors
///
/// The target is not Android or Linux, or the tool fails.
pub(super) fn inject_long_press_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	x: i64,
	y: i64,
	duration_ms: u64,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	let plan = match target.kind {
		TargetKind::Android => {
			let serial = device_id(target)?;
			require_on_display_with_cache(remote, serial, &[(x, y)], timeout, cache)?;

			if let Some(instance) = cache.instance(remote, serial, timeout)? {
				return apksim::input(
					&instance,
					&[
						"swipe",
						&x.to_string(),
						&y.to_string(),
						&x.to_string(),
						&y.to_string(),
						&duration_ms.to_string(),
					],
					timeout,
				);
			}

			super::gestures::android_long_press(serial, x, y, duration_ms)?
		}
		TargetKind::Linux => {
			reject_remote_xdotool(remote, "inject_long_press")?;
			super::gestures::xdotool_long_press(x, y, duration_ms)?
		}
		kind => {
			return Err(Error::Configuration(format!(
				"inject_long_press drives android and linux, not {kind:?}"
			)));
		}
	};

	run_plan(remote, &plan, timeout).map(|_| ())
}

/// Pans with `adb` or `xdotool`.
///
/// # Errors
///
/// The target is not Android or Linux, or the tool fails.
pub(super) fn inject_pan_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	start: Point,
	end: Point,
	duration_ms: u64,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	let plan = match target.kind {
		TargetKind::Android => {
			let serial = device_id(target)?;
			let plan = super::gestures::android_pan(serial, start, end, duration_ms)?;

			if cache.instance(remote, serial, timeout)?.is_some() {
				return swipe_with_cache(
					target,
					remote,
					start,
					end,
					Some(duration_ms),
					timeout,
					cache,
				);
			}

			require_on_display_with_cache(
				remote,
				serial,
				&[(start.x, start.y), (end.x, end.y)],
				timeout,
				cache,
			)?;
			plan
		}
		TargetKind::Linux => {
			reject_remote_xdotool(remote, "inject_pan")?;
			super::gestures::xdotool_pan(start, end, duration_ms)?
		}
		kind => {
			return Err(Error::Configuration(format!(
				"inject_pan drives android and linux, not {kind:?}"
			)));
		}
	};

	run_plan(remote, &plan, timeout).map(|_| ())
}

/// Picks up what is at `start` on an Android device and puts it down at `end`.
#[allow(clippy::too_many_arguments)]
pub(super) fn drag_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	start: Point,
	end: Point,
	hold_ms: u64,
	duration_ms: u64,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	only(target, TargetKind::Android, "a drag without a driver")?;
	let serial = device_id(target)?;
	require_on_display_with_cache(
		remote,
		serial,
		&[(start.x, start.y), (end.x, end.y)],
		timeout,
		cache,
	)?;

	if cache.instance(remote, serial, timeout)?.is_some() {
		return Err(apksim::unsupported(
			"a timed hold followed by a drag needs continuous touch input",
		));
	}

	let plan = super::gestures::android_drag(serial, start, end, hold_ms, duration_ms)?;

	run_plan(remote, &plan, timeout).map(|_| ())
}

fn reject_remote_xdotool(remote: Option<&Remote>, action: &str) -> Result<(), Error> {
	if let Some(remote) = remote {
		return Err(Error::Configuration(format!(
			"{action} uses xdotool and cannot drive a remote Linux desktop without a display \
			 (remote {:?}); use a driver session instead",
			remote.name
		)));
	}

	Ok(())
}

/// Reads `wm size`. An override replaces the physical size, which is what
/// the display is actually showing.
pub(super) fn parse_display_size(text: &str) -> Option<(i64, i64)> {
	let mut physical = None;
	let mut override_size = None;

	for line in text.lines() {
		let line = line.trim();

		if let Some(rest) = line.strip_prefix("Override size:") {
			override_size = parse_size_pair(rest);
		} else if let Some(rest) = line.strip_prefix("Physical size:") {
			physical = parse_size_pair(rest);
		}
	}

	override_size.or(physical)
}

/// Whether `(x, y)` is a pixel of a display `width` by `height`.
///
/// `input tap` exits 0 for a point past the panel and delivers nothing, so a
/// gesture off the screen used to report success. Pixels run from 0 through
/// one less than the size `wm size` prints.
pub(super) fn point_on_display(x: i64, y: i64, width: i64, height: i64) -> Result<(), Error> {
	if x < 0 || y < 0 || x >= width || y >= height {
		Err(Error::Configuration(format!(
			"point ({x}, {y}) is outside the {width}x{height} display"
		)))
	} else {
		Ok(())
	}
}

/// Reads the display once (or from cache) and rejects every point outside it.
fn require_on_display_with_cache(
	remote: Option<&Remote>,
	serial: &str,
	points: &[(i64, i64)],
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	let (width, height) = cache.display_size(remote, serial, timeout)?;

	for (x, y) in points {
		point_on_display(*x, *y, width, height)?;
	}

	Ok(())
}

fn parse_size_pair(text: &str) -> Option<(i64, i64)> {
	let (width, height) = text.trim().split_once('x')?;
	let width = width.trim().parse::<i64>().ok()?;
	let height = height.trim().parse::<i64>().ok()?;

	if width < 2 || height < 2 {
		None
	} else {
		Some((width, height))
	}
}

/// apksim takes radii, so check both contact points at the widest span.
fn apksim_pinch(
	instance: &str,
	(width, height): (i64, i64),
	Point { x, y }: Point,
	start_span: i64,
	end_span: i64,
	duration_ms: u64,
	timeout: Duration,
) -> Result<(), Error> {
	if start_span < 2 || end_span < 2 || duration_ms == 0 {
		return Err(Error::Configuration(
			"a pinch needs positive duration and spans of at least 2".into(),
		));
	}

	let radius = start_span.max(end_span) / 2;
	point_on_display(x.saturating_sub(radius), y, width, height)?;
	point_on_display(x.saturating_add(radius), y, width, height)?;

	apksim::input(
		instance,
		&[
			"pinch",
			&x.to_string(),
			&y.to_string(),
			&(start_span / 2).to_string(),
			&(end_span / 2).to_string(),
			&duration_ms.to_string(),
		],
		timeout,
	)
}

/// Pinches with `uinput` on Android. Linux's pointer tool has one pointer.
///
/// # Errors
///
/// The target is not Android, the display size cannot be read, or the tool
/// fails.
#[allow(clippy::too_many_arguments)]
pub(super) fn inject_pinch_with_cache(
	target: &Target,
	remote: Option<&Remote>,
	x: i64,
	y: i64,
	start_span: i64,
	end_span: i64,
	duration_ms: u64,
	timeout: Duration,
	cache: &mut AndroidCache,
) -> Result<(), Error> {
	let plan = match target.kind {
		TargetKind::Android => {
			let serial = device_id(target)?;
			let (width, height) = cache.display_size(remote, serial, timeout)?;

			if let Some(instance) = cache.instance(remote, serial, timeout)? {
				return apksim_pinch(
					&instance,
					(width, height),
					Point { x, y },
					start_span,
					end_span,
					duration_ms,
					timeout,
				);
			}

			super::gestures::android_pinch(
				serial,
				(width, height),
				x,
				y,
				start_span,
				end_span,
				duration_ms,
			)?
		}
		TargetKind::Linux => {
			return Err(Error::Configuration(
				"xdotool has one pointer, so it cannot pinch".to_owned(),
			));
		}
		kind => {
			return Err(Error::Configuration(format!(
				"inject_pinch drives android, not {kind:?}"
			)));
		}
	};

	run_plan(remote, &plan, timeout).map(|_| ())
}

/// Runs one planned tool.
pub(super) fn run_plan(
	remote: Option<&Remote>,
	plan: &super::gestures::ToolPlan,
	timeout: Duration,
) -> Result<String, Error> {
	match plan {
		super::gestures::ToolPlan::Adb {
			device,
			args,
			stdin,
			stdin_then,
		} => {
			let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
			let mut command = tools::adb_command(remote, device, &arg_refs)?;
			let output = match (stdin, stdin_then) {
				(Some(first), Some((pause_ms, second))) => tools::run_feeding_then(
					&mut command,
					timeout,
					first.as_bytes(),
					*pause_ms,
					second.as_bytes(),
				)?,
				(Some(body), None) => {
					tools::run_feeding(&mut command, timeout, Some(body.as_bytes()))?
				}
				(None, None) => tools::run(&mut command, timeout)?,
				(None, Some(_)) => {
					return Err(Error::Configuration(
						"a paced device command needs its first write".to_owned(),
					));
				}
			};
			if !output.success() {
				return Err(remote::classify_tool_failure(remote, "adb", &output));
			}

			Ok(output.stdout)
		}
		super::gestures::ToolPlan::Command {
			program,
			args,
			detach: true,
		} => {
			if let Some(remote) = remote {
				if !remote.is_ssh() {
					return Err(Error::Configuration(format!(
						"cannot run {program:?} on adb:// remote {:?}",
						remote.name
					)));
				}

				let script = remote::posix_detached_script(&remote.path, program, args)?;
				let mut command = remote::ssh_command(remote, &script)?;
				tools::run_checked(Some(remote), program, &mut command, timeout)?;
				return Ok(String::new());
			}

			let mut command = Command::new(program);
			command.args(args);
			tools::spawn_detached(&mut command)?;
			Ok(String::new())
		}
		super::gestures::ToolPlan::Command {
			program,
			args,
			detach: false,
		} => {
			if let Some(remote) = remote {
				if !remote.is_ssh() {
					return Err(Error::Configuration(format!(
						"cannot run {program:?} on adb:// remote {:?}",
						remote.name
					)));
				}

				let mut command = remote::ssh_exec_command(remote, &[], program, args)?;
				return Ok(
					tools::run_checked(Some(remote), program, &mut command, timeout)?.stdout,
				);
			}

			let mut command = Command::new(program);
			command.args(args);
			Ok(super::tool(&mut command, timeout)?.stdout)
		}
	}
}

#[cfg(test)]
mod plan_tests {
	use std::time::Duration;

	use super::super::Error;
	use super::super::Point;
	use super::super::Target;
	use super::super::TargetKind;
	use super::super::gestures::ToolPlan;
	use super::AndroidCache;
	use super::run_plan;

	fn install_app(
		target: &Target,
		remote: Option<&super::Remote>,
		path: &str,
		timeout: Duration,
	) -> Result<String, Error> {
		super::install_app_with_cache(target, remote, path, timeout, &mut AndroidCache::default())
	}

	fn open_app(
		target: &Target,
		remote: Option<&super::Remote>,
		identifier: &str,
		timeout: Duration,
	) -> Result<String, Error> {
		super::open_app_with_cache(
			target,
			remote,
			identifier,
			timeout,
			&mut AndroidCache::default(),
		)
	}

	fn inject_tap(
		target: &Target,
		remote: Option<&super::Remote>,
		x: i64,
		y: i64,
		timeout: Duration,
	) -> Result<(), Error> {
		super::inject_tap_with_cache(target, remote, x, y, timeout, &mut AndroidCache::default())
	}

	fn inject_long_press(
		target: &Target,
		remote: Option<&super::Remote>,
		x: i64,
		y: i64,
		duration_ms: u64,
		timeout: Duration,
	) -> Result<(), Error> {
		super::inject_long_press_with_cache(
			target,
			remote,
			x,
			y,
			duration_ms,
			timeout,
			&mut AndroidCache::default(),
		)
	}

	fn inject_pan(
		target: &Target,
		remote: Option<&super::Remote>,
		start: Point,
		end: Point,
		duration_ms: u64,
		timeout: Duration,
	) -> Result<(), Error> {
		super::inject_pan_with_cache(
			target,
			remote,
			start,
			end,
			duration_ms,
			timeout,
			&mut AndroidCache::default(),
		)
	}

	#[allow(clippy::too_many_arguments)]
	fn inject_pinch(
		target: &Target,
		remote: Option<&super::Remote>,
		x: i64,
		y: i64,
		start_span: i64,
		end_span: i64,
		duration_ms: u64,
		timeout: Duration,
	) -> Result<(), Error> {
		super::inject_pinch_with_cache(
			target,
			remote,
			x,
			y,
			start_span,
			end_span,
			duration_ms,
			timeout,
			&mut AndroidCache::default(),
		)
	}

	#[test]
	fn android_cache_stores_and_invalidates_display_dimensions() {
		let mut cache = AndroidCache::default();
		assert!(!cache.is_apksim("emulator-5554"));

		cache.set_display_size("emulator-5554", (1080, 2400));
		assert_eq!(
			cache
				.display_size(None, "emulator-5554", Duration::from_secs(1))
				.unwrap(),
			(1080, 2400)
		);

		// Invalid small sizes are ignored so a broken root cannot poison the cache.
		cache.set_display_size("emulator-5554", (0, 0));
		assert_eq!(
			cache
				.display_size(None, "emulator-5554", Duration::from_secs(1))
				.unwrap(),
			(1080, 2400)
		);

		cache.clear_display();
		assert!(cache.display_size.is_none());
		cache.clear();
		assert!(cache.apksim_instance.is_none());
	}

	#[test]
	fn device_hub_treats_the_entire_identifier_as_one_parameter() {
		assert_eq!(
			super::device_hub_url("TEST&id=other#fragment"),
			"devices://device/open?id=TEST%26id%3Dother%23fragment"
		);
	}

	fn target(kind: TargetKind, device: Option<&str>) -> Target {
		Target {
			kind,
			device: device.map(str::to_owned),
			remote: None,
			application: None,
			url: None,
			browser: None,
			endpoint: None,
			capabilities: std::collections::BTreeMap::new(),
			headless: true,
			startup_seconds: 5,
			command_seconds: 5,
			wait_seconds: 5,
			artifacts: std::path::PathBuf::from("target/leptoskit-control"),
		}
	}

	#[test]
	fn a_plan_can_echo_spawn_and_fail_to_start() {
		let (program, args) = echo_command();
		let echoed = run_plan(
			None,
			&ToolPlan::Command {
				program,
				args,
				detach: false,
			},
			Duration::from_secs(5),
		)
		.unwrap();
		assert!(echoed.contains("installed"));
		let (program, args) = true_command();
		run_plan(
			None,
			&ToolPlan::Command {
				program,
				args,
				detach: true,
			},
			Duration::from_secs(5),
		)
		.unwrap();
		let missing = run_plan(
			None,
			&ToolPlan::Command {
				program: "leptoskit-no-such-tool".to_owned(),
				args: Vec::new(),
				detach: false,
			},
			Duration::from_secs(5),
		);
		assert!(matches!(missing, Err(Error::Tool { .. })));
		let adb = run_plan(
			None,
			&ToolPlan::Adb {
				device: "no-such-serial".to_owned(),
				args: vec!["get-state".to_owned()],
				stdin: None,
				stdin_then: None,
			},
			Duration::from_secs(5),
		);

		assert!(adb.is_err());
	}

	#[test]
	fn desktop_install_checks_the_path_and_mobile_install_calls_the_tool() {
		let directory =
			std::env::temp_dir().join(format!("leptoskit-install-{}", std::process::id()));
		std::fs::create_dir_all(&directory).unwrap();
		let path = directory.to_string_lossy().into_owned();

		for kind in [TargetKind::Macos, TargetKind::Linux, TargetKind::Windows] {
			let installed =
				install_app(&target(kind, None), None, &path, Duration::from_secs(5)).unwrap();
			assert!(installed.contains(&path));
		}

		let missing = install_app(
			&target(TargetKind::Linux, None),
			None,
			"/leptoskit/no/such/app",
			Duration::from_secs(5),
		);
		assert!(missing.is_err());
		assert!(
			install_app(
				&target(TargetKind::Android, Some("s")),
				None,
				" ",
				Duration::from_secs(5)
			)
			.is_err()
		);
		assert!(
			install_app(
				&target(TargetKind::Web, None),
				None,
				&path,
				Duration::from_secs(5)
			)
			.is_err()
		);
		assert!(
			install_app(
				&target(TargetKind::Android, Some("no-such-serial")),
				None,
				"app.apk",
				Duration::from_secs(5)
			)
			.is_err()
		);
		assert!(
			install_app(
				&target(TargetKind::IosSimulator, Some("UDID")),
				None,
				"App.app",
				Duration::from_secs(5)
			)
			.is_err()
		);
		assert!(
			install_app(
				&target(TargetKind::IosDevice, Some("UDID")),
				None,
				"App.ipa",
				Duration::from_secs(5)
			)
			.is_err()
		);
		let _ = std::fs::remove_dir_all(&directory);
	}

	#[test]
	fn opening_branches_on_the_target() {
		assert!(
			open_app(
				&target(TargetKind::Android, Some("no-such")),
				None,
				"dev.app",
				Duration::from_secs(5)
			)
			.is_err()
		);
		assert!(
			open_app(
				&target(TargetKind::IosSimulator, Some("UDID")),
				None,
				"dev.app",
				Duration::from_secs(5)
			)
			.is_err()
		);
		assert!(
			open_app(
				&target(TargetKind::IosDevice, Some("UDID")),
				None,
				"dev.app",
				Duration::from_secs(5)
			)
			.is_err()
		);
		assert!(
			open_app(
				&target(TargetKind::Linux, None),
				None,
				" ",
				Duration::from_secs(5)
			)
			.is_err()
		);
		assert!(
			open_app(
				&target(TargetKind::Web, None),
				None,
				"app",
				Duration::from_secs(5)
			)
			.is_err()
		);
		assert!(
			open_app(
				&target(TargetKind::Linux, None),
				None,
				"app",
				Duration::from_secs(5)
			)
			.is_err()
		);
		assert!(
			open_app(
				&target(TargetKind::Macos, None),
				None,
				"desktop",
				Duration::from_secs(5)
			)
			.is_err()
		);
		assert!(
			open_app(
				&target(TargetKind::Windows, None),
				None,
				"App.exe",
				Duration::from_secs(5)
			)
			.is_err()
		);

		// A program that stays up without a window must not return before the
		// grace: gestures injected the moment `open` returns land on the
		// desktop, because the window is not mapped yet.
		#[cfg(unix)]
		{
			let directory =
				std::env::temp_dir().join(format!("leptoskit-open-{}", std::process::id()));
			std::fs::create_dir_all(&directory).unwrap();
			let path = directory.join("stay");
			std::fs::write(&path, "#!/bin/sh\nsleep 30\n").unwrap();
			#[cfg(unix)]
			{
				use std::os::unix::fs::PermissionsExt;
				std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
			}
			let started = std::time::Instant::now();
			let launched = super::open_linux_waiting(
				&path.to_string_lossy(),
				Duration::from_secs(5),
				Duration::from_millis(200),
			);
			let elapsed = started.elapsed();
			assert!(
				elapsed >= Duration::from_millis(150),
				"open returned in {elapsed:?}, before a window could map"
			);
			assert!(elapsed < Duration::from_secs(1), "open waited {elapsed:?}");
			// The process is still up and has no window. Returning ok here is
			// how a following gesture lands on the desktop and the step still
			// passes.
			if let Ok(text) = &launched
				&& let Some(pid) = text.strip_prefix("pid ")
			{
				let _ = std::process::Command::new("kill").arg(pid).status();
			}
			assert!(
				launched.is_err(),
				"a window that never maps is not an open: {launched:?}"
			);
			let _ = std::fs::remove_dir_all(&directory);
		}

		// A program that exits immediately: spawning it is the launch itself.
		let launched = open_app(
			&target(TargetKind::Linux, None),
			None,
			true_program(),
			Duration::from_secs(5),
		);
		assert!(launched.is_ok() || cfg!(windows));
		assert!(
			open_app(
				&target(TargetKind::Macos, None),
				None,
				"/Applications/Missing.app",
				Duration::from_secs(5)
			)
			.is_err()
		);
		// `start` can report success for a missing path; either result ran the
		// plan.
		let _ = open_app(
			&target(TargetKind::Windows, None),
			None,
			r"C:\Missing\App.exe",
			Duration::from_secs(5),
		);
	}

	fn echo_command() -> (String, Vec<String>) {
		if cfg!(windows) {
			(
				"cmd".to_owned(),
				vec!["/C".to_owned(), "echo".to_owned(), "installed".to_owned()],
			)
		} else {
			("echo".to_owned(), vec!["installed".to_owned()])
		}
	}

	fn true_command() -> (String, Vec<String>) {
		if cfg!(windows) {
			(
				"cmd".to_owned(),
				vec!["/C".to_owned(), "exit".to_owned(), "0".to_owned()],
			)
		} else {
			("true".to_owned(), Vec::new())
		}
	}

	fn true_program() -> &'static str {
		if cfg!(windows) {
			"C:\\Windows\\System32\\cmd.exe"
		} else {
			"/usr/bin/true"
		}
	}

	#[test]
	fn injection_rejects_the_wrong_target_and_a_missing_tool() {
		let timeout = Duration::from_secs(5);
		let mac = target(TargetKind::Macos, None);
		assert!(inject_tap(&mac, None, 1, 1, timeout).is_err());
		assert!(inject_long_press(&mac, None, 1, 1, 600, timeout).is_err());
		assert!(
			inject_pan(
				&mac,
				None,
				Point { x: 1, y: 1 },
				Point { x: 20, y: 1 },
				300,
				timeout
			)
			.is_err()
		);
		assert!(inject_pinch(&mac, None, 40, 40, 20, 40, 300, timeout).is_err());
		let linux = target(TargetKind::Linux, None);
		assert!(inject_pinch(&linux, None, 40, 40, 20, 40, 300, timeout).is_err());

		// `xdotool` may be installed. Either result ran the Linux plan.
		let _ = inject_tap(&linux, None, 1, 1, timeout);
		let _ = inject_long_press(&linux, None, 1, 1, 600, timeout);
		let _ = inject_pan(
			&linux,
			None,
			Point { x: 1, y: 1 },
			Point { x: 20, y: 1 },
			300,
			timeout,
		);
		let android = target(TargetKind::Android, Some("no-such-serial"));
		assert!(inject_tap(&android, None, 1, 1, timeout).is_err());
		assert!(inject_long_press(&android, None, 1, 1, 600, timeout).is_err());
		assert!(
			inject_pan(
				&android,
				None,
				Point { x: 1, y: 1 },
				Point { x: 20, y: 1 },
				300,
				timeout
			)
			.is_err()
		);
		assert!(inject_pinch(&android, None, 40, 40, 20, 40, 300, timeout).is_err());

		assert!(inject_tap(&target(TargetKind::Android, None), None, 1, 1, timeout).is_err());
		assert!(inject_tap(&linux, None, -1, 1, timeout).is_err());

		// Remote Linux desktop never falls back to local xdotool.
		let ssh_remote =
			super::super::remote::Remote::new("box", "ssh://linuxbox", None, vec![]).unwrap();
		let err = inject_tap(&linux, Some(&ssh_remote), 10, 10, timeout)
			.unwrap_err()
			.to_string();
		assert!(err.contains("remote Linux desktop"), "{err}");
		let err = open_app(&linux, Some(&ssh_remote), "/usr/bin/app", timeout)
			.unwrap_err()
			.to_string();
		assert!(err.contains("without a display"), "{err}");
	}

	#[test]
	fn window_focus_matches_the_package_component() {
		let focused =
			"mCurrentFocus=Window{abc u0 dev.leptoskit.sanity/dev.leptoskit.sanity.MainActivity}\n";
		let window = super::focused_window(focused).unwrap();
		assert!(super::is_of_package(window, "dev.leptoskit.sanity"));
		assert!(!super::is_of_package(window, "dev.leptoskit"));
		assert_eq!(super::focused_window("mCurrentFocus=null\n"), None);
		assert_eq!(
			super::focused_window("  mCurrentFocus=Window{1f u0 NotificationShade}\n"),
			Some("NotificationShade")
		);
		assert_eq!(super::parse_emulator_avd_name("api35\nOK\n"), Some("api35"));
		assert_eq!(
			super::parse_emulator_avd_name("api35\r\nOK\r\n"),
			Some("api35")
		);
		assert_eq!(super::parse_emulator_avd_name("OK\n"), None);
		assert_eq!(super::parse_emulator_avd_name(""), None);

		assert_eq!(super::package_of("dev.app/.Main"), "dev.app");
	}

	#[cfg(unix)]
	#[test]
	fn an_emulator_process_that_exits_is_not_waited_out() {
		let mut child = std::process::Command::new("true").spawn().unwrap();
		let give_up = std::time::Instant::now() + Duration::from_secs(2);

		while child.try_wait().unwrap().is_none() && std::time::Instant::now() < give_up {
			std::thread::sleep(Duration::from_millis(10));
		}

		let started = std::time::Instant::now();
		let error = super::wait_for_emulator("emulator-5554", &mut child, Duration::from_secs(30));
		assert!(error.is_err(), "{error:?}");
		assert!(
			started.elapsed() < Duration::from_secs(2),
			"waited {:?}",
			started.elapsed()
		);
	}

	#[test]
	fn a_window_that_never_focuses_is_an_error() {
		let started = std::time::Instant::now();
		let message = super::wait_until_focused(
			None,
			"no-such-serial",
			"dev.leptoskit.sanity",
			Duration::from_millis(200),
		)
		.expect_err("a missed window is not an open")
		.to_string();
		assert!(
			message.contains("never became the focused window"),
			"{message}"
		);
		assert!(
			started.elapsed() < Duration::from_secs(2),
			"waited {:?}",
			started.elapsed()
		);
	}

	#[test]
	fn a_point_past_the_display_is_rejected() {
		assert!(super::point_on_display(200, 400, 1080, 2400).is_ok());
		assert!(super::point_on_display(1079, 2399, 1080, 2400).is_ok());
		assert!(super::point_on_display(0, 0, 320, 320).is_ok());
		let off = super::point_on_display(200, 400, 320, 320).unwrap_err();
		assert!(
			off.to_string().contains("outside the 320x320 display"),
			"{off}"
		);
		assert!(super::point_on_display(1080, 10, 1080, 2400).is_err());
		assert!(super::point_on_display(10, 2400, 1080, 2400).is_err());
	}

	#[test]
	fn display_size_prefers_the_override() {
		assert_eq!(
			super::parse_display_size("Physical size: 320x640\n"),
			Some((320, 640))
		);
		assert_eq!(
			super::parse_display_size("Physical size: 1080x2400\nOverride size: 720x1280\n"),
			Some((720, 1280))
		);
		assert_eq!(super::parse_display_size("Physical size: 1x640\n"), None);
		assert_eq!(super::parse_display_size("no size here"), None);
	}

	#[cfg(unix)]
	#[test]
	fn pack_directory_handles_leading_dash_bundle_names() {
		let root = std::env::temp_dir().join(format!(
			"leptoskit-tar-opt-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		let src = root.join("src");
		let bundle = src.join("--version");
		let dst = root.join("dst");
		std::fs::create_dir_all(&bundle).unwrap();
		std::fs::create_dir_all(&dst).unwrap();
		std::fs::write(bundle.join("Info.plist"), b"plist-body").unwrap();

		let archive =
			super::pack_directory_for_upload(&src, "--version", Duration::from_secs(5)).unwrap();
		// Unpack with the exact command the remote script uses.
		let mut unpack = std::process::Command::new("tar");
		unpack.args(["-xf", "-", "-C"]).arg(&dst);
		let out =
			super::tools::run_feeding(&mut unpack, Duration::from_secs(5), Some(&archive)).unwrap();
		assert!(out.success(), "{out:?}");
		assert_eq!(
			std::fs::read(dst.join("--version").join("Info.plist")).unwrap(),
			b"plist-body"
		);

		let _ = std::fs::remove_dir_all(&root);
	}

	#[test]
	fn shutdown_refuses_adb_server_remotes_to_avoid_killing_local_emulators() {
		let remote =
			super::Remote::new("farm", "adb://192.168.1.5:5037", None, Vec::new()).unwrap();
		let target = Target {
			kind: TargetKind::Android,
			device: Some("emulator-5554".to_owned()),
			remote: Some("farm".to_owned()),
			application: None,
			url: None,
			browser: None,
			endpoint: None,
			capabilities: super::BTreeMap::new(),
			headless: true,
			startup_seconds: 30,
			command_seconds: 30,
			wait_seconds: 15,
			artifacts: std::path::PathBuf::from("target/leptoskit-control"),
		};
		let err = super::shutdown_with_cache(
			&target,
			Some(&remote),
			Duration::from_secs(5),
			&mut AndroidCache::default(),
		)
		.unwrap_err();
		let msg = err.to_string();
		assert!(msg.contains("ssh://"), "{msg}");
		assert!(msg.contains("farm"), "{msg}");
	}

	#[test]
	fn upload_timeout_scales_with_payload_size_and_respects_bounds() {
		let base = Duration::from_mins(1);
		assert_eq!(super::upload_timeout(base, 0), Duration::from_mins(2));
		// 50 MiB at 256 KiB/s floor -> 120 + 200 = 320s.
		assert_eq!(
			super::upload_timeout(base, 50 * 1024 * 1024),
			Duration::from_secs(320)
		);
		// Huge payload is capped at 30 minutes unless caller requested more.
		assert_eq!(
			super::upload_timeout(base, 2 * 1024 * 1024 * 1024),
			Duration::from_mins(30)
		);
		assert_eq!(
			super::upload_timeout(Duration::from_mins(40), 1024),
			Duration::from_mins(40)
		);
	}

	#[test]
	fn an_iphone_that_folds_gives_the_picture_of_the_display_that_is_on() {
		let picture = |colors: [u8; 2]| {
			let mut bytes = Vec::new();
			let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
			encoder.set_color(png::ColorType::Grayscale);
			let mut writer = encoder.write_header().unwrap();
			writer.write_image_data(&colors).unwrap();
			writer.finish().unwrap();
			bytes
		};
		let (off, app) = (picture([0, 0]), picture([0, 255]));

		assert_eq!(super::lit(vec![app.clone(), off.clone()]), app);
		assert_eq!(super::lit(vec![off.clone(), app.clone()]), app);
		// An app that fills the screen with black looks the same.
		assert_eq!(super::lit(vec![off.clone(), off.clone()]), off);

		let script = |display| super::simctl_screenshot_script(&[], "UDID-1", display).unwrap();
		assert!(script(None).contains("screenshot --type=png \"$tmp\""));
		assert!(
			script(Some("primary-1"))
				.contains("screenshot --type=png '--display=primary-1' \"$tmp\""),
			"{}",
			script(Some("primary-1"))
		);
	}

	#[cfg(unix)]
	#[test]
	fn remote_temp_scripts_trap_hup_and_clean_up_on_sighup() {
		let shot = super::simctl_screenshot_script(&[], "UDID-1", None).unwrap();
		assert!(
			shot.contains("trap 'rm -f -- \"$tmp\"' EXIT HUP INT TERM"),
			"{shot}"
		);
		assert!(shot.contains("mktemp -- "), "{shot}");
		assert!(shot.contains("cat -- \"$tmp\""), "{shot}");

		let (_, pkg) = super::install_package_script(
			&[],
			TargetKind::Android,
			"SERIAL-1",
			"app.apk",
			"cat > \"$pkg\"",
		)
		.unwrap();
		assert!(
			pkg.contains("trap 'rm -rf -- \"$dir\"' EXIT HUP INT TERM"),
			"{pkg}"
		);
		assert!(pkg.contains("mktemp -d -- "), "{pkg}");

		// Verify a POSIX `sh` subshell with the same trap cleans up on SIGHUP.
		let marker = std::env::temp_dir().join(format!(
			"leptoskit-hup-marker-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		let mut cmd = std::process::Command::new("sh");
		cmd.args([
			"-c",
			"tmp=$(mktemp -- \"${TMPDIR:-/tmp}/leptoskit-hup.XXXXXX\") || exit 1\n\
			 trap 'rm -f -- \"$tmp\"' EXIT HUP INT TERM\n\
			 printf '%s' \"$tmp\" > \"$1\"\n\
			 kill -HUP $$\n",
			"_",
		])
		.arg(&marker);
		let _ = super::tools::run(&mut cmd, Duration::from_secs(5)).unwrap();
		let staged = std::fs::read_to_string(&marker).unwrap();
		let _ = std::fs::remove_file(&marker);
		assert!(!staged.is_empty());
		assert!(
			!std::path::Path::new(&staged).exists(),
			"staged temp file {staged:?} survived SIGHUP"
		);
	}

	fn command_args(command: &std::process::Command) -> Vec<String> {
		command
			.get_args()
			.map(|arg| arg.to_string_lossy().into_owned())
			.collect()
	}

	fn decode_ssh_script(command: &std::process::Command) -> String {
		use base64::Engine as _;
		let args = command_args(command);
		let remote_cmd = args.last().expect("ssh remote command");
		let encoded = remote_cmd
			.rsplit_once(' ')
			.expect("base64 payload after bootstrap")
			.1;
		let bytes = base64::engine::general_purpose::STANDARD
			.decode(encoded)
			.expect("valid base64");
		String::from_utf8(bytes).expect("utf-8 script")
	}

	#[test]
	fn only_local_apple_silicon_overrides_the_headless_renderer_and_refresh_rate() {
		let ssh = super::remote::Remote::new("lab", "ssh://host", None, vec![]).unwrap();
		let stock = ["-no-window", "-no-audio", "-no-boot-anim"];
		assert_eq!(super::headless_flags(false, None, None), stock);
		assert_eq!(super::headless_flags(true, Some(&ssh), None), stock);
		assert_eq!(super::headless_flags(true, None, Some("full")), stock);
		assert_eq!(
			super::headless_flags(true, None, None),
			[
				"-no-window",
				"-no-audio",
				"-no-boot-anim",
				"-gpu",
				"host",
				"-vsync-rate",
				"30"
			]
		);
	}

	#[test]
	fn local_and_ssh_emulators_share_launch_flags_and_snapshot_policy() {
		const PORT: u16 = 5560;
		let ssh = super::remote::Remote::new("lab", "ssh://host", None, vec![]).unwrap();
		let expected = |flags: Vec<&'static str>| {
			let mut args = vec!["-avd", "Pixel XL", "-port", "5560"];
			args.extend(flags);
			args.push("-no-snapshot-save");
			args
		};

		for (headless, local_flags, remote_flags) in [
			(
				true,
				super::headless_emulator_args(None),
				vec!["-no-window", "-no-audio", "-no-boot-anim"],
			),
			(false, vec!["-no-audio"], vec!["-no-audio"]),
		] {
			let local = super::emulator_command(None, "Pixel XL", PORT, headless).unwrap();
			assert_eq!(command_args(&local), expected(local_flags));

			let remote = super::emulator_command(Some(&ssh), "Pixel XL", PORT, headless).unwrap();
			assert!(decode_ssh_script(&remote).ends_with(&format!(
				"nohup 'emulator' '{}' </dev/null >/dev/null 2>&1 &\n",
				expected(remote_flags).join("' '")
			)));
		}
	}

	#[test]
	fn new_tool_commands_build_exact_local_and_ssh_argv_with_metacharacter_quoting() {
		let ssh =
			super::super::remote::Remote::new("studio", "ssh://macbookpro", None, vec![]).unwrap();
		let android = target(TargetKind::Android, Some("SM02E4060324957"));
		let sim = target(TargetKind::IosSimulator, Some("SIM-UDID-1"));
		let tricky_url = "https://example.com/?a=1&b=two words;x='y'";
		let tricky_text = "a & b ? c; 'd'";

		// 1. snapshot dump
		let local_dump = super::snapshot_dump_command(None, "SM02E4060324957").unwrap();
		assert_eq!(
			command_args(&local_dump),
			[
				"-s",
				"SM02E4060324957",
				"exec-out",
				"uiautomator",
				"dump",
				"/dev/tty"
			]
		);
		let remote_dump = super::snapshot_dump_command(Some(&ssh), "SM02E4060324957").unwrap();
		let dump_script = decode_ssh_script(&remote_dump);
		assert!(
			dump_script.ends_with(
				"exec 'adb' '-s' 'SM02E4060324957' 'exec-out' 'uiautomator' 'dump' '/dev/tty'"
			),
			"{dump_script}"
		);

		// 2. open_url on Android (local + SSH)
		let (tool, local_url) = super::open_url_command(&android, None, tricky_url).unwrap();
		assert_eq!(tool, "adb");
		let expected_quoted_url = "'https://example.com/?a=1&b=two words;x='\\''y'\\'''";
		assert_eq!(
			command_args(&local_url),
			[
				"-s",
				"SM02E4060324957",
				"shell",
				"am",
				"start",
				"-a",
				"android.intent.action.VIEW",
				"-d",
				expected_quoted_url
			]
		);
		let (_, remote_url) = super::open_url_command(&android, Some(&ssh), tricky_url).unwrap();
		let url_script = decode_ssh_script(&remote_url);
		let double_quoted = super::super::remote::posix_quote(expected_quoted_url);
		assert!(
			url_script.ends_with(&format!(
				"exec 'adb' '-s' 'SM02E4060324957' 'shell' 'am' 'start' '-a' \
				 'android.intent.action.VIEW' '-d' {double_quoted}"
			)),
			"{url_script}"
		);

		// 3. open_url on iOS simulator (local + SSH; no extra device-shell quoting)
		let (tool, local_sim_url) = super::open_url_command(&sim, None, tricky_url).unwrap();
		assert_eq!(tool, "simctl");
		assert_eq!(
			command_args(&local_sim_url),
			["simctl", "openurl", "SIM-UDID-1", tricky_url]
		);
		let (_, remote_sim_url) = super::open_url_command(&sim, Some(&ssh), tricky_url).unwrap();
		let sim_url_script = decode_ssh_script(&remote_sim_url);
		assert!(
			sim_url_script.ends_with(&format!(
				"exec 'xcrun' 'simctl' 'openurl' 'SIM-UDID-1' {}",
				super::super::remote::posix_quote(tricky_url)
			)),
			"{sim_url_script}"
		);

		// 4. set_appearance on Android and iOS simulator (local + SSH)
		let (_, local_dark) =
			super::set_appearance_command(&android, None, super::Appearance::Dark).unwrap();
		assert_eq!(
			command_args(&local_dark),
			[
				"-s",
				"SM02E4060324957",
				"shell",
				"cmd",
				"uimode",
				"night",
				"yes"
			]
		);
		let (_, remote_light) =
			super::set_appearance_command(&android, Some(&ssh), super::Appearance::Light).unwrap();
		assert!(
			decode_ssh_script(&remote_light)
				.ends_with("exec 'adb' '-s' 'SM02E4060324957' 'shell' 'cmd' 'uimode' 'night' 'no'")
		);
		let (_, local_sim_dark) =
			super::set_appearance_command(&sim, None, super::Appearance::Dark).unwrap();

		assert_eq!(
			command_args(&local_sim_dark),
			["simctl", "ui", "SIM-UDID-1", "appearance", "dark"]
		);
		let (_, remote_sim_light) =
			super::set_appearance_command(&sim, Some(&ssh), super::Appearance::Light).unwrap();
		assert!(
			decode_ssh_script(&remote_sim_light)
				.ends_with("exec 'xcrun' 'simctl' 'ui' 'SIM-UDID-1' 'appearance' 'light'")
		);

		// 5. clear_app_data on Android (local + SSH; safe package stays bare, metacharacters get quoted)
		let (_, local_clear) =
			super::clear_app_data_command(&android, None, "dev.example.app").unwrap();
		assert_eq!(
			command_args(&local_clear),
			[
				"-s",
				"SM02E4060324957",
				"shell",
				"pm",
				"clear",
				"dev.example.app"
			]
		);
		let (_, remote_clear) =
			super::clear_app_data_command(&android, Some(&ssh), "dev.example.app").unwrap();
		assert!(
			decode_ssh_script(&remote_clear).ends_with(
				"exec 'adb' '-s' 'SM02E4060324957' 'shell' 'pm' 'clear' 'dev.example.app'"
			)
		);

		// 6. input_text on Android (local + SSH)
		let local_text = super::input_text_command(None, "SM02E4060324957", tricky_text).unwrap();
		let expected_quoted_text = "'a%s&%sb%s?%sc;%s'\\''d'\\'''";
		assert_eq!(
			command_args(&local_text),
			[
				"-s",
				"SM02E4060324957",
				"shell",
				"input",
				"text",
				expected_quoted_text
			]
		);
		let remote_text =
			super::input_text_command(Some(&ssh), "SM02E4060324957", tricky_text).unwrap();
		let text_script = decode_ssh_script(&remote_text);
		let double_quoted_text = super::super::remote::posix_quote(expected_quoted_text);
		assert!(
			text_script.ends_with(&format!(
				"exec 'adb' '-s' 'SM02E4060324957' 'shell' 'input' 'text' {double_quoted_text}"
			)),
			"{text_script}"
		);
	}

	#[test]
	fn a_mac_opens_a_url_in_the_app_that_is_controlled() {
		let words = |target: &Target, url: &str| {
			let (_, command) = super::open_url_command(target, None, url)?;
			Ok::<_, Error>(format!("{command:?}"))
		};
		let mut mac = target(TargetKind::Macos, None);
		assert_eq!(
			words(&mac, "https://example.com/?a=1&b=2").unwrap(),
			r#""open" "https://example.com/?a=1&b=2""#
		);
		mac.application = Some(crate::native::Application::Identifier(
			"com.apple.Safari".to_owned(),
		));
		assert_eq!(
			words(&mac, "https://example.com").unwrap(),
			r#""open" "-b" "com.apple.Safari" "https://example.com""#
		);
		assert!(words(&mac, "-a Terminal").is_err());
	}

	#[test]
	fn new_tool_commands_reject_unsupported_targets_and_preserve_shell_quoting() {
		// Unsupported targets fail with a clear "not supported on <kind>" message.
		for unsupported in [
			TargetKind::IosDevice,
			TargetKind::Macos,
			TargetKind::Windows,
			TargetKind::Linux,
			TargetKind::Web,
		] {
			let t = target(unsupported, Some("id"));

			if unsupported != TargetKind::Macos {
				let err = super::open_url_command(&t, None, "https://example.com")
					.unwrap_err()
					.to_string();
				assert!(err.contains("not supported on"), "{unsupported:?}: {err}");
			}

			let err = super::set_appearance_command(&t, None, super::Appearance::Dark)
				.unwrap_err()
				.to_string();
			assert!(err.contains("not supported on"), "{unsupported:?}: {err}");
		}
		for unsupported in [
			TargetKind::IosSimulator,
			TargetKind::IosDevice,
			TargetKind::Macos,
			TargetKind::Windows,
			TargetKind::Linux,
			TargetKind::Web,
		] {
			let t = target(unsupported, Some("id"));
			let err = super::clear_app_data_command(&t, None, "dev.example.app")
				.unwrap_err()
				.to_string();
			assert!(err.contains("not supported on"), "{unsupported:?}: {err}");
		}

		// Verify with real POSIX sh that Android device-shell quoting delivers
		// the exact literal URL and input text without interpreting &, ?, ;, or '.
		#[cfg(unix)]
		{
			let tricky_url = "https://example.com/?a=1&b=two words;x='y'";
			let tricky_text = "a & b ? c; 'd'";
			let expected_quoted_url = "'https://example.com/?a=1&b=two words;x='\\''y'\\'''";
			let expected_quoted_text = "'a%s&%sb%s?%sc;%s'\\''d'\\'''";

			let out = std::process::Command::new("/bin/sh")
				.args(["-c", &format!("printf '%s' {expected_quoted_url}")])
				.output()
				.unwrap();
			assert_eq!(String::from_utf8(out.stdout).unwrap(), tricky_url);

			let out = std::process::Command::new("/bin/sh")
				.args(["-c", &format!("printf '%s' {expected_quoted_text}")])
				.output()
				.unwrap();
			let delivered = String::from_utf8(out.stdout).unwrap();
			assert_eq!(delivered.replace("%s", " "), tricky_text);
		}
	}

	#[test]
	fn existing_adb_shell_commands_quote_caller_values() {
		let ssh =
			super::super::remote::Remote::new("studio", "ssh://macbookpro", None, vec![]).unwrap();
		let android = target(TargetKind::Android, Some("SM02E4060324957"));

		// start_app string extra with space and `; id` stays one quoted word locally and over SSH.
		let extras = vec![
			"--es".to_owned(),
			"greeting".to_owned(),
			"hello world; id".to_owned(),
			"--es".to_owned(),
			"empty".to_owned(),
			String::new(),
		];
		let local_start = super::start_app_android_command(
			None,
			"SM02E4060324957",
			"dev.app/.MainActivity",
			&extras,
		)
		.unwrap();
		assert_eq!(
			command_args(&local_start),
			[
				"-s",
				"SM02E4060324957",
				"shell",
				"am",
				"start",
				"-n",
				"dev.app/.MainActivity",
				"--es",
				"greeting",
				"'hello world; id'",
				"--es",
				"empty",
				"''"
			]
		);
		let remote_start = super::start_app_android_command(
			Some(&ssh),
			"SM02E4060324957",
			"dev.app/.MainActivity",
			&extras,
		)
		.unwrap();
		let start_script = decode_ssh_script(&remote_start);
		assert!(
			start_script.contains("exec 'adb' '-s' 'SM02E4060324957' 'shell' 'am' 'start' '-n' 'dev.app/.MainActivity' '--es' 'greeting' ''\\''hello world; id'\\''' '--es' 'empty' ''\\'''\\'''"),
			"{start_script}"
		);

		// Confirm with real POSIX sh that `hello world; id` arrives as exactly one argument.
		#[cfg(unix)]
		{
			let joined = command_args(&local_start)[3..].join(" ");
			let check = std::process::Command::new("/bin/sh")
				.args([
					"-c",
					&format!("set -- {joined}; printf '%d\\n%s\\n%s\\n' \"$#\" \"$7\" \"${{10}}\""),
				])
				.output()
				.unwrap();
			assert!(check.status.success());
			assert_eq!(
				String::from_utf8(check.stdout).unwrap(),
				"10\nhello world; id\n\n"
			);
		}

		// launcher_activity, stop_app, and key quote metacharacters instead of letting sh run them.
		let resolve =
			super::launcher_activity_command(None, "SM02E4060324957", "dev.app;id").unwrap();
		assert_eq!(
			command_args(&resolve),
			[
				"-s",
				"SM02E4060324957",
				"shell",
				"cmd",
				"package",
				"resolve-activity",
				"--brief",
				"'dev.app;id'"
			]
		);
		let stop =
			super::stop_app_android_command(None, "SM02E4060324957", "dev.app$(id)").unwrap();
		assert_eq!(
			command_args(&stop),
			[
				"-s",
				"SM02E4060324957",
				"shell",
				"am",
				"force-stop",
				"'dev.app$(id)'"
			]
		);
		let key = super::key_command(None, "SM02E4060324957", "BACK;id").unwrap();
		assert_eq!(
			command_args(&key),
			[
				"-s",
				"SM02E4060324957",
				"shell",
				"input",
				"keyevent",
				"'BACK;id'"
			]
		);

		let (_, quoted_clear) =
			super::clear_app_data_command(&android, None, "dev.app;id").unwrap();
		assert_eq!(
			command_args(&quoted_clear),
			[
				"-s",
				"SM02E4060324957",
				"shell",
				"pm",
				"clear",
				"'dev.app;id'"
			]
		);
	}

	#[test]
	fn new_commands_work_over_adb_server_remote_and_reject_nul() {
		let ssh =
			super::super::remote::Remote::new("studio", "ssh://macbookpro", None, vec![]).unwrap();
		let adb_remote =
			super::super::remote::Remote::new("farm", "adb://192.168.1.5:5037", None, vec![])
				.unwrap();
		let android = target(TargetKind::Android, Some("SM02E4060324957"));
		let sim = target(TargetKind::IosSimulator, Some("SIM-UDID-1"));

		// All new adb subcommands are server-routed and succeed over adb:// remotes (-H/-P).
		assert!(super::snapshot_dump_command(Some(&adb_remote), "SM02E4060324957").is_ok());
		assert!(
			super::open_url_command(&android, Some(&adb_remote), "https://example.com/?a=1&b=2")
				.is_ok()
		);
		assert!(
			super::set_appearance_command(&android, Some(&adb_remote), super::Appearance::Dark)
				.is_ok()
		);
		assert!(
			super::clear_app_data_command(&android, Some(&adb_remote), "dev.example.app").is_ok()
		);
		assert!(
			super::input_text_command(Some(&adb_remote), "SM02E4060324957", "hi there").is_ok()
		);

		// NUL bytes are rejected cleanly locally and remotely across every new step.
		for remote_opt in [None, Some(&ssh)] {
			let err = super::open_url_command(&android, remote_opt, "https://example.com/\0x")
				.unwrap_err()
				.to_string();
			assert!(err.contains("NUL"), "{err}");
			let err = super::open_url_command(&sim, remote_opt, "https://example.com/\0x")
				.unwrap_err()
				.to_string();
			assert!(err.contains("NUL"), "{err}");
			let err = super::input_text_command(remote_opt, "SM02E4060324957", "hi\0there")
				.unwrap_err()
				.to_string();
			assert!(err.contains("NUL"), "{err}");
			let err = super::clear_app_data_command(&android, remote_opt, "dev.app\0x")
				.unwrap_err()
				.to_string();

			assert!(err.contains("NUL"), "{err}");
		}

		let ref_err = super::super::snapshot::normalize_ref("e1\0x")
			.unwrap_err()
			.to_string();
		assert!(ref_err.contains("NUL"), "{ref_err}");
	}

	#[test]
	fn input_text_splits_literal_percent_s_across_commands() {
		let serial = "SM02E4060324957";
		let argvs = |text: &str| -> Vec<Vec<String>> {
			super::input_text_commands(None, serial, text)
				.unwrap()
				.iter()
				.map(command_args)
				.collect()
		};

		// A%s B -> "A%" then "s%sB" so literal `%s` is never turned into a space.
		assert_eq!(
			argvs("A%s B"),
			vec![
				vec!["-s", serial, "shell", "input", "text", "'A%'"],
				vec!["-s", serial, "shell", "input", "text", "'s%sB'"],
			]
		);

		// 100% -> single command, no trailing `s`.
		assert_eq!(
			argvs("100%"),
			vec![vec!["-s", serial, "shell", "input", "text", "'100%'"]]
		);

		// %%s -> "%%" then "s".
		assert_eq!(
			argvs("%%s"),
			vec![
				vec!["-s", serial, "shell", "input", "text", "'%%'"],
				vec!["-s", serial, "shell", "input", "text", "s"],
			]
		);

		// 50%sure -> "50%" then "sure".
		assert_eq!(
			argvs("50%sure"),
			vec![
				vec!["-s", serial, "shell", "input", "text", "'50%'"],
				vec!["-s", serial, "shell", "input", "text", "sure"],
			]
		);

		// Newline still sends Enter (keyevent 66) between lines.
		assert_eq!(
			argvs("A%s\nB"),
			vec![
				vec!["-s", serial, "shell", "input", "text", "'A%'"],
				vec!["-s", serial, "shell", "input", "text", "s"],
				vec!["-s", serial, "shell", "input", "keyevent", "66"],
				vec!["-s", serial, "shell", "input", "text", "B"],
			]
		);
	}
}
