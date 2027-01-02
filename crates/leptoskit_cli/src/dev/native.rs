//! The native half of `leptoskit dev`: choosing the platforms to run,
//! finding or starting a device for each, building and launching its app, and
//! sending every rebuilt guest to the apps running it.

use std::collections::BTreeMap;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::net::Ipv4Addr;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

use anyhow::Context;
use anyhow::Result;
use leptoskit_codepush::dev::GUEST_ENV;
use leptoskit_codepush::dev::GUEST_EXTRA;
use leptoskit_codepush::dev::fresh_token;
use leptoskit_codepush::dev::guest_path;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::Platform;
use leptoskit_devtools_protocol::APP_ENV;
use leptoskit_devtools_protocol::APP_EXTRA;
use leptoskit_devtools_protocol::HUB_ENV;
use leptoskit_devtools_protocol::HUB_EXTRA;
use leptoskit_testing::control::apksim;
use serde::Deserialize;

use super::guests::Guests;
use crate::native::NativeCommand;
use crate::native::Target;
use crate::native::run_tool;
use crate::testing::android_tool;
use crate::testing::shell_quote;
use crate::ui;

/// How long a started Android emulator may take to finish booting.
const EMULATOR_BOOT: Duration = Duration::from_mins(4);
/// How long one adb command may take before its device counts as stuck.
const ADB_TIMEOUT: Duration = Duration::from_mins(1);
/// Installing copies the whole APK to the device.
const ADB_INSTALL_TIMEOUT: Duration = Duration::from_mins(5);
/// How long a boot check waits on a device that may still be starting.
const BOOT_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// The platforms one `leptoskit dev` runs.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Selection {
	/// Whether the web app, or the app's server, runs.
	pub web: bool,
	/// Whether the browser extension runs, in Chrome for Testing.
	pub extension: bool,
	/// The native platforms to launch, in the order they were named.
	pub native: Vec<Platform>,
	/// Enabled platforms this machine cannot run, each with the reason.
	pub skipped: Vec<(Platform, String)>,
}

/// Chooses the platforms to run: the `requested` ones, or by default every
/// platform `app.platforms` enables, skipping those `tools` say this machine
/// cannot run. A requested platform that cannot run is an error instead of a
/// skip.
pub fn select(
	config: &LeptoskitConfig,
	requested: &[Platform],
	tools: &Tools,
) -> Result<Selection> {
	if requested
		.iter()
		.any(|p| matches!(p, Platform::Quest | Platform::Wearos))
		&& apksim::preference(tools.android_runtime)? == Some(apksim::Runtime::Apksim)
	{
		apksim::select(
			tools.android_runtime,
			Some(apksim::Requirement::Specialized),
		)?;
	}

	select_with(config, requested, |platform| tools.support(platform))
}

fn select_with(
	config: &LeptoskitConfig,
	requested: &[Platform],
	support: impl Fn(Platform) -> Result<(), String>,
) -> Result<Selection> {
	let explicit = !requested.is_empty();
	let has_web = matches!(
		config.app.default_platform,
		Platform::Web | Platform::Server
	);
	let candidates = if explicit {
		requested.to_vec()
	} else if config.app.default_platform == Platform::Server {
		// A server-only app runs its server whatever `app.platforms` lists.
		std::iter::once(Platform::Server)
			.chain(config.app.platforms.iter().copied())
			.collect()
	} else {
		config.app.platforms.clone()
	};

	let mut selection = Selection::default();

	for platform in candidates {
		match platform {
			Platform::Web | Platform::Server => {
				anyhow::ensure!(
					has_web || !explicit,
					"this project has no web app: app.default_platform is {}",
					config.app.default_platform
				);
				selection.web |= has_web;
			}
			Platform::Native => {
				anyhow::bail!(
					"`native` names no platform; pass ios, android, macos, windows, or linux"
				)
			}
			// `dev::run` runs a terminal app named alone before selecting.
			Platform::Tui => {
				anyhow::ensure!(
					!explicit,
					"the terminal app needs this terminal to itself; run it alone with `leptoskit \
					 dev --platform tui`"
				);
				selection.skipped.push((
					platform,
					"it needs this terminal to itself; run it alone with `leptoskit dev \
					 --platform tui`"
						.to_owned(),
				));
			}

			Platform::Extension => match support(platform) {
				Ok(()) => selection.extension = true,

				Err(reason) if explicit => {
					anyhow::bail!("cannot run {platform} here: {reason}")
				}

				Err(reason) => selection.skipped.push((platform, reason)),
			},

			platform if selection.native.contains(&platform) => {}
			platform => {
				if explicit {
					config.ensure_platform_enabled(platform)?;
				}

				match support(platform) {
					Ok(()) => selection.native.push(platform),

					Err(reason) if explicit => {
						anyhow::bail!("cannot run {platform} here: {reason}")
					}

					Err(reason) => selection.skipped.push((platform, reason)),
				}
			}
		}
	}

	Ok(selection)
}

fn succeeds(command: &mut Command) -> bool {
	command
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.status()
		.is_ok_and(|status| status.success())
}

/// Whether `maker`, a device's `ro.product.manufacturer`, makes Quest
/// headsets: Oculus on Quest 2 and Pro, Meta on later ones.
fn is_headset_maker(maker: &str) -> bool {
	matches!(maker.trim(), "Oculus" | "Meta")
}

/// Where one platform's app runs.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Device {
	/// This machine, for a desktop platform.
	Local(Target),
	/// A booted iOS Simulator.
	Simulator { udid: String, name: String },
	/// An Android emulator or device, by its adb serial.
	Android { serial: String, target: Target },
}

impl Device {
	fn target(&self) -> Target {
		match self {
			Self::Local(target) | Self::Android { target, .. } => *target,
			Self::Simulator { .. } => Target::IosSimulator,
		}
	}

	fn label(&self) -> String {
		match self {
			Self::Local(_) => "this machine".to_owned(),
			Self::Simulator { name, udid } => format!("{name} ({udid})"),
			Self::Android { serial, .. } => serial.clone(),
		}
	}
}

fn report_boot(platform: &str, id: &str) {
	let cli = crate::cli::invoked_name();
	ui::tagged(
		platform,
		format_args!(
			"{id} stays running after dev exits. Stop it with `{cli} device shutdown {id} --local`"
		),
	);
}

#[derive(Debug, Deserialize)]
struct SimulatorList {
	devices: BTreeMap<String, Vec<Simulator>>,
}

#[derive(Debug, Deserialize)]
struct Simulator {
	udid: String,
	name: String,
	state: String,
	#[serde(rename = "isAvailable", default)]
	available: bool,
}

impl Simulator {
	fn booted(&self) -> bool {
		self.state == "Booted"
	}
}

/// The `iOS-26-5` in `com.apple.CoreSimulator.SimRuntime.iOS-26-5`, as a
/// comparable version, or `None` for a watchOS, tvOS, or visionOS runtime.
fn ios_runtime_version(runtime: &str) -> Option<Vec<u32>> {
	let version = runtime.rsplit('.').next()?.strip_prefix("iOS-")?;
	version.split('-').map(|part| part.parse().ok()).collect()
}

/// Every available iPhone and iPad simulator with its runtime's version.
fn ios_simulators(list: &SimulatorList) -> impl Iterator<Item = (Vec<u32>, &Simulator)> {
	list.devices
		.iter()
		.filter_map(|(runtime, simulators)| Some((ios_runtime_version(runtime)?, simulators)))
		.flat_map(|(version, simulators)| {
			simulators
				.iter()
				.filter(|simulator| simulator.available)
				.map(move |simulator| (version.clone(), simulator))
		})
}

/// The simulators to run on: those named in `wanted`, preferring a booted
/// one and then the newest runtime for each name; or every booted one; or
/// the first iPhone on the newest runtime when none is booted.
fn choose_simulators<'a>(list: &'a SimulatorList, wanted: &[String]) -> Vec<&'a Simulator> {
	let newest_first = |left: &(Vec<u32>, &Simulator), right: &(Vec<u32>, &Simulator)| {
		right
			.1
			.booted()
			.cmp(&left.1.booted())
			.then(right.0.cmp(&left.0))
	};

	if !wanted.is_empty() {
		let mut chosen: Vec<&Simulator> = Vec::new();

		for want in wanted {
			let mut matches: Vec<_> = ios_simulators(list)
				.filter(|(_, simulator)| simulator.udid == *want || simulator.name == *want)
				.collect();
			matches.sort_by(newest_first);

			if let Some((_, simulator)) = matches.first()
				&& !chosen.iter().any(|chosen| chosen.udid == simulator.udid)
			{
				chosen.push(simulator);
			}
		}

		return chosen;
	}

	let booted: Vec<&Simulator> = ios_simulators(list)
		.map(|(_, simulator)| simulator)
		.filter(|simulator| simulator.booted())
		.collect();

	if !booted.is_empty() {
		return booted;
	}

	let mut iphones: Vec<_> = ios_simulators(list)
		.filter(|(_, simulator)| simulator.name.starts_with("iPhone"))
		.collect();
	iphones.sort_by(newest_first);
	iphones
		.first()
		.map(|(_, simulator)| *simulator)
		.into_iter()
		.collect()
}

/// The serials of attached devices ready for commands, from `adb devices`.
/// Unauthorized and offline devices, and adb's own messages, are skipped.
fn parse_adb_devices(output: &str) -> Vec<String> {
	output
		.lines()
		.filter_map(|line| {
			let mut fields = line.split_whitespace();
			let serial = fields.next()?;
			(fields.next()? == "device").then(|| serial.to_owned())
		})
		.collect()
}

/// The programs `leptoskit dev` drives to run the native platforms: Xcode's
/// simulator tools, the Android SDK's, and the native builds. They are found
/// once, so every device and rebuild uses the same ones.
#[derive(Debug, Clone)]
pub struct Tools {
	pub(crate) extension_browser: crate::extension::browser::ExtensionBrowser,
	pub(crate) headful: bool,
	pub(crate) android_runtime: Option<apksim::Runtime>,
	pub(crate) play_services: bool,
	xcrun: PathBuf,
	adb: PathBuf,
	emulator: PathBuf,
	/// Opens the Simulator app, to show the window of a simulator `dev`
	/// booted.
	open: PathBuf,
	/// Builds a platform's debug app, as `leptoskit native build` does, and
	/// returns the guest it embeds.
	build_app: fn(&Path, Target) -> Result<Vec<u8>>,
	/// Rebuilds only the guest a platform's debug app embeds.
	rebuild_guest: fn(&Path, &LeptoskitConfig, Target) -> Result<Vec<u8>>,
	/// The `DevTools` hub the launched apps report to, when `dev` runs one.
	devtools: Option<DevtoolsLaunch>,
}

/// What a launched app needs to report to `leptoskit dev`'s `DevTools` hub.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DevtoolsLaunch {
	/// The hub's loopback URL.
	hub: String,
	/// The hub's port, which an Android device reaches through `adb reverse`.
	port: u16,
	/// The name the app's native sessions report: its client crate's, which
	/// its web session reports too.
	app: String,
}

impl DevtoolsLaunch {
	fn new(hub: &str, config: &LeptoskitConfig) -> Option<Self> {
		let port = hub.rsplit_once(':')?.1.parse().ok()?;
		Some(Self {
			hub: hub.to_owned(),
			port,
			app: config
				.build
				.client_package
				.clone()
				.unwrap_or_else(|| config.app.name.clone()),
		})
	}
}

impl Tools {
	/// Xcode's tools from `PATH`, the Android SDK's from `ANDROID_HOME`, and
	/// the builds `leptoskit native build` runs.
	pub fn from_environment() -> Self {
		Self {
			extension_browser: crate::extension::browser::ExtensionBrowser::default(),
			headful: false,
			android_runtime: None,
			play_services: false,
			xcrun: PathBuf::from("xcrun"),
			adb: android_tool("adb"),
			emulator: android_tool("emulator"),
			open: PathBuf::from("open"),
			build_app: build_debug_app,
			rebuild_guest: crate::native::rebuild_guest,
			devtools: None,
		}
	}

	/// Points an app at the `DevTools` hub through its environment, each
	/// name after `prefix`: `SIMCTL_CHILD_` passes it into the iOS Simulator.
	fn devtools_environment(&self, command: &mut Command, prefix: &str) {
		if let Some(devtools) = &self.devtools {
			command
				.env(format!("{prefix}{HUB_ENV}"), &devtools.hub)
				.env(format!("{prefix}{APP_ENV}"), &devtools.app);
		}
	}

	fn xcrun(&self) -> Command {
		Command::new(&self.xcrun)
	}

	/// adb, addressed to the device `serial`.
	fn adb(&self, serial: &str) -> Command {
		let mut command = Command::new(&self.adb);
		command.args(["-s", serial]);
		command
	}

	/// Whether this machine has what `platform` needs, and if not, why.
	fn support(&self, platform: Platform) -> Result<(), String> {
		match platform {
			Platform::Macos | Platform::Ios if !cfg!(target_os = "macos") => {
				Err(format!("{platform} apps build on a Mac"))
			}

			Platform::Ios if !succeeds(self.xcrun().args(["--find", "simctl"])) => {
				Err("the iOS Simulator needs Xcode's command-line tools".to_owned())
			}

			Platform::Android | Platform::Quest
				if !succeeds(Command::new(&self.adb).arg("version")) =>
			{
				Err("set ANDROID_HOME to an Android SDK with platform-tools installed".to_owned())
			}

			Platform::Windows if !cfg!(windows) => Err("Windows apps build on Windows".to_owned()),

			Platform::Linux if !cfg!(target_os = "linux") => {
				Err("Linux apps build on Linux".to_owned())
			}

			Platform::Harmonyos => Err(
				"`leptoskit dev` does not run HarmonyOS apps yet; use `leptoskit native build \
					 harmonyos`"
					.to_owned(),
			),
			Platform::Wearos => Err(
				"`leptoskit dev` does not run Wear OS apps yet; Wear OS support is \
					 experimental — see the Wear OS platform page"
					.to_owned(),
			),
			Platform::Watchos => Err(
				"`leptoskit dev` does not run watchOS apps yet; watchOS support is \
					 experimental — see the watchOS platform page"
					.to_owned(),
			),
			Platform::Extension => self.extension_browser.support(),
			_ => Ok(()),
		}
	}

	/// The devices `platform` runs on: this machine for a desktop, every
	/// booted iOS simulator or attached Android device, or one started for
	/// the purpose when none is. Naming devices in `wanted`, by simulator
	/// name or UDID or by adb serial, narrows a mobile platform to those; a
	/// platform none of them belongs to gets no devices.
	fn devices(&self, platform: Platform, wanted: &[String]) -> Result<Vec<Device>> {
		match platform {
			Platform::Macos => Ok(vec![Device::Local(Target::Macos)]),
			Platform::Windows => Ok(vec![Device::Local(Target::Windows)]),
			Platform::Linux => Ok(vec![Device::Local(Target::Linux)]),
			Platform::Ios => self.simulators(wanted),
			Platform::Android => self.android_devices(wanted),
			Platform::Quest => self.headsets(wanted),
			other => anyhow::bail!("`leptoskit dev` has no devices for {other}"),
		}
	}

	fn simulators(&self, wanted: &[String]) -> Result<Vec<Device>> {
		let output = self
			.xcrun()
			.args(["simctl", "list", "devices", "--json"])
			.output()
			.context("could not list the iOS Simulators")?;
		anyhow::ensure!(output.status.success(), "xcrun simctl list failed");
		let list: SimulatorList = serde_json::from_slice(&output.stdout)
			.context("could not read the iOS Simulator list")?;
		let chosen = choose_simulators(&list, wanted);
		anyhow::ensure!(
			!chosen.is_empty() || !wanted.is_empty(),
			"no iPhone simulator is installed; add one in Xcode's Devices and Simulators window"
		);
		let mut booting = false;

		for simulator in chosen.iter().filter(|simulator| !simulator.booted()) {
			ui::tagged("ios", format_args!("booting {}", simulator.name));
			run_tool(
				self.xcrun()
					.args(["simctl", "bootstatus", &simulator.udid, "-b"]),
			)?;
			report_boot("ios", &simulator.udid);
			booting = true;
		}

		if booting
			&& self.headful
			&& !Command::new(&self.open)
				.args(["-a", "Simulator"])
				.output()
				.context("could not open Simulator")?
				.status
				.success()
		{
			// Device Hub takes a separate link for each newly booted simulator.
			for simulator in chosen.iter().filter(|simulator| !simulator.booted()) {
				let url = leptoskit_testing::control::device_hub_url(&simulator.udid);
				run_tool(Command::new(&self.open).arg(url))?;
			}
		}

		Ok(chosen
			.into_iter()
			.map(|simulator| Device::Simulator {
				udid: simulator.udid.clone(),
				name: simulator.name.clone(),
			})
			.collect())
	}

	fn adb_serials(&self) -> Result<Vec<String>> {
		let output = Command::new(&self.adb)
			.arg("devices")
			.output()
			.context("could not run adb")?;
		anyhow::ensure!(output.status.success(), "adb devices failed");
		Ok(parse_adb_devices(&String::from_utf8_lossy(&output.stdout)))
	}

	/// Runs adb against one device and returns its trimmed output, failing
	/// when the device does not answer within `timeout`: adb waits forever on
	/// a device that is still booting.
	fn adb_run(&self, serial: &str, arguments: &[&str], timeout: Duration) -> Result<String> {
		let command = arguments.join(" ");
		let mut child = self
			.adb(serial)
			.args(arguments)
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.spawn()
			.with_context(|| format!("could not run `adb {command}` on {serial}"))?;
		let deadline = Instant::now() + timeout;

		while child.try_wait()?.is_none() {
			if Instant::now() >= deadline {
				let _ = child.kill();
				let _ = child.wait();
				anyhow::bail!(
					"`adb {command}` got no answer from {serial} within {} seconds",
					timeout.as_secs_f32()
				);
			}

			std::thread::sleep(Duration::from_millis(100));
		}

		let output = child.wait_with_output()?;
		anyhow::ensure!(
			output.status.success(),
			"`adb {command}` failed on {serial}: {}",
			String::from_utf8_lossy(&output.stderr).trim()
		);
		Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
	}

	fn adb_shell(&self, serial: &str, command: &str) -> Result<String> {
		self.adb_run(serial, &["shell", command], ADB_TIMEOUT)
	}

	/// Whether Android on `serial` has finished starting, asked briefly so a
	/// device that is still booting cannot stall the caller.
	fn booted(&self, serial: &str) -> bool {
		self.adb_run(
			serial,
			&["shell", "getprop sys.boot_completed"],
			BOOT_PROBE_TIMEOUT,
		)
		.is_ok_and(|value| value == "1")
	}

	/// Every attached device that is ready, or a booted emulator when none is
	/// attached, or only the serials in `wanted` when any are named. A device
	/// that cannot be used is skipped with the reason.
	fn android_devices(&self, wanted: &[String]) -> Result<Vec<Device>> {
		let attached = self.adb_serials()?;
		let preference = apksim::preference(self.android_runtime)?;
		let need = self
			.play_services
			.then_some(apksim::Requirement::PlayServices);

		if preference == Some(apksim::Runtime::Apksim) {
			apksim::select(preference, need)?;
		}

		let mut serials = self.matching_android_devices(attached, wanted, preference)?;

		if serials.is_empty() && !wanted.is_empty() {
			return Ok(Vec::new());
		}

		if serials.is_empty() {
			let runtime = match preference {
				Some(runtime) => runtime,
				None => apksim::select(None, need)?,
			};
			serials.push(match runtime {
				apksim::Runtime::Apksim => self.start_apksim_or_emulator(preference)?,
				apksim::Runtime::Emulator => self.start_emulator()?,
			});
		}

		let devices: Vec<Device> = serials
			.into_iter()
			.filter_map(|serial| {
				self.android_device(&serial)
					.inspect_err(|error| {
						ui::tagged_error("android", format_args!("skipping {serial}: {error:#}"));
					})
					.ok()
			})
			.collect();
		anyhow::ensure!(!devices.is_empty(), "no attached Android device is ready");
		Ok(devices)
	}

	/// Only probe devices we might launch on. A named device that conflicts with
	/// an explicit runtime must fail instead of triggering a new boot.
	fn matching_android_devices(
		&self,
		mut serials: Vec<String>,
		wanted: &[String],
		preference: Option<apksim::Runtime>,
	) -> Result<Vec<String>> {
		if !wanted.is_empty() {
			serials.retain(|serial| wanted.contains(serial));
		}

		if preference.is_none() && !self.play_services {
			return Ok(serials);
		}

		let want_apksim = preference == Some(apksim::Runtime::Apksim);
		let mut matching = Vec::new();

		for serial in serials {
			let simulated = apksim::instance(None, &serial, ADB_TIMEOUT)?.is_some();

			if simulated == want_apksim {
				matching.push(serial);
				continue;
			}

			if !wanted.is_empty() {
				anyhow::bail!("{serial} cannot satisfy the selected Android runtime");
			}
		}

		Ok(matching)
	}

	fn start_apksim_or_emulator(&self, preference: Option<apksim::Runtime>) -> Result<String> {
		ui::tagged("android", format_args!("starting apksim"));

		match apksim::boot(None, !self.headful, EMULATOR_BOOT) {
			Ok(serial) => {
				report_boot("android", &serial);
				Ok(serial)
			}
			Err(error) if preference.is_some() => Err(error.into()),
			Err(error) => {
				ui::tagged(
					"android",
					format_args!(
						"apksim failed to start ({error}); falling back to the Android Emulator"
					),
				);
				self.start_emulator().with_context(|| {
					format!("apksim failed to start ({error}) and emulator fallback failed")
				})
			}
		}
	}

	/// The attached Meta Quest headsets, by adb serial. There is no headset
	/// emulator to start, so none attached is an error.
	fn headsets(&self, wanted: &[String]) -> Result<Vec<Device>> {
		let mut serials = self.adb_serials()?;

		if !wanted.is_empty() {
			serials.retain(|serial| wanted.contains(serial));
		}

		let headsets: Vec<Device> = serials
			.into_iter()
			.filter(|serial| {
				self.adb_shell(serial, "getprop ro.product.manufacturer")
					.is_ok_and(|maker| is_headset_maker(&maker))
			})
			.filter_map(|serial| match self.android_device(&serial) {
				Ok(Device::Android {
					serial,
					target: Target::Android,
				}) => Some(Device::Android {
					serial,
					target: Target::Quest,
				}),
				_ => None,
			})
			.collect();
		anyhow::ensure!(
			!headsets.is_empty() || !wanted.is_empty(),
			"no Meta Quest is attached; connect one with USB debugging on (Developer Mode in the 			 Meta Horizon app)"
		);
		Ok(headsets)
	}

	/// Waits for `serial` to finish booting, then reads which build it runs.
	fn android_device(&self, serial: &str) -> Result<Device> {
		if !self.booted(serial) {
			ui::tagged(
				"android",
				format_args!("waiting for {serial} to finish booting"),
			);
			let deadline = Instant::now() + EMULATOR_BOOT;

			while !self.booted(serial) {
				anyhow::ensure!(
					Instant::now() < deadline,
					"it did not finish booting within {} seconds",
					EMULATOR_BOOT.as_secs()
				);
				std::thread::sleep(Duration::from_secs(1));
			}
		}

		let target = match self
			.adb_shell(serial, "getprop ro.product.cpu.abi")?
			.as_str()
		{
			"arm64-v8a" => Target::Android,
			"x86_64" => Target::AndroidX86_64,
			abi => anyhow::bail!("it runs {abi}; leptoskit builds arm64-v8a and x86_64"),
		};
		Ok(Device::Android {
			serial: serial.to_owned(),
			target,
		})
	}

	/// Boots the first installed emulator and returns its serial once Android
	/// has started. It runs in its own process group, so it outlives this
	/// `leptoskit dev` and the next one finds it already attached.
	fn start_emulator(&self) -> Result<String> {
		let output = Command::new(&self.emulator)
			.arg("-list-avds")
			.output()
			.context("could not run the Android emulator")?;
		let avds = String::from_utf8_lossy(&output.stdout);
		let avd = avds
			.lines()
			.map(str::trim)
			.find(|line| !line.is_empty() && !line.starts_with("INFO"))
			.context(
				"no Android device is attached and no emulator is installed; create one in \
				 Android Studio's Device Manager",
			)?;
		ui::tagged("android", format_args!("starting the {avd} emulator"));
		let mut command = Command::new(&self.emulator);
		command.args(["-avd", avd]);

		if !self.headful {
			command.args(leptoskit_testing::control::headless_emulator_args(None));
		}

		command
			.stdin(Stdio::null())
			.stdout(Stdio::null())
			.stderr(Stdio::null());
		crate::testing::isolate(&mut command);
		command.spawn().context("could not start the emulator")?;

		let deadline = Instant::now() + EMULATOR_BOOT;

		loop {
			let ready = self.adb_serials()?.into_iter().find(|serial| {
				serial.starts_with("emulator-")
					&& self.booted(serial)
					&& self
						.adb_shell(serial, "getprop ro.droidsim")
						.is_ok_and(|value| value != "1")
			});

			if let Some(serial) = ready {
				report_boot("android", &serial);

				return Ok(serial);
			}

			anyhow::ensure!(
				Instant::now() < deadline,
				"the {avd} emulator did not finish booting within {} seconds",
				EMULATOR_BOOT.as_secs()
			);
			std::thread::sleep(Duration::from_secs(1));
		}
	}

	/// Installs and opens the app on `device`, pointed at its platform's
	/// guest under the session `token`. Returns the processes whose output
	/// carries the app's logs.
	fn launch(
		&self,
		root: &Path,
		config: &LeptoskitConfig,
		device: &Device,
		platform: Platform,
		port: u16,
		token: &str,
	) -> Result<Vec<Child>> {
		let url = format!(
			"http://127.0.0.1:{port}{}",
			guest_path(token, &platform.to_string())
		);

		match device {
			Device::Local(Target::Macos) => {
				let mut command =
					Command::new(root.join(".leptoskit/macos/App.app/Contents/MacOS/App"));
				command.env(GUEST_ENV, &url);
				self.devtools_environment(&mut command, "");
				Ok(vec![spawn_logged(command, platform)?])
			}
			Device::Local(target) => {
				let executable = if *target == Target::Windows {
					format!("{}.exe", config.app.name)
				} else {
					config.app.name.clone()
				};

				let mut command = Command::new(
					crate::native::generated_dir(root, *target)
						.join("app")
						.join(executable),
				);
				command.env(GUEST_ENV, &url);
				Ok(vec![spawn_logged(command, platform)?])
			}
			Device::Simulator { udid, .. } => {
				let app =
					root.join(".leptoskit/ios/build/Build/Products/Debug-iphonesimulator/App.app");
				run_tool(self.xcrun().args(["simctl", "install", udid]).arg(&app))?;
				let mut command = self.xcrun();
				command
					.args([
						"simctl",
						"launch",
						"--console-pty",
						"--terminate-running-process",
						udid,
						&config.native.package_id,
					])
					.env(format!("SIMCTL_CHILD_{GUEST_ENV}"), &url);
				self.devtools_environment(&mut command, "SIMCTL_CHILD_");
				Ok(vec![spawn_logged(command, platform)?])
			}
			Device::Android { serial, target } => {
				let directory =
					crate::native::host_dir(root, *target).join("app/build/outputs/apk/debug");
				let package = &config.native.package_id;
				let logcat = match apksim::instance(None, serial, ADB_TIMEOUT)? {
					Some(instance) => {
						self.launch_apksim(serial, &instance, package, &directory, &url)?
					}
					None => self.launch_adb(serial, package, &directory, port, &url)?,
				};

				Ok(vec![spawn_logged(logcat, platform)?])
			}
		}
	}

	/// The simulator shares host loopback. Its adb endpoint has no activity
	/// resolver or pidof, and stopping through adb can block for 30 seconds.
	fn launch_apksim(
		&self,
		serial: &str,
		instance: &str,
		package: &str,
		directory: &Path,
		url: &str,
	) -> Result<Command> {
		let apk = newest_apk(directory)?;
		let apk = apk.to_str().context("the APK path is not UTF-8")?;

		apksim::stop_running(instance, None, ADB_TIMEOUT)?;
		self.adb_run(serial, &["install", "-r", apk], ADB_INSTALL_TIMEOUT)?;
		self.start_activity(serial, package, &format!("{package}/.MainActivity"), url)?;

		let name = if instance == "default" {
			package
		} else {
			instance
		};

		apksim::wait_for_focus(name, package, ADB_TIMEOUT)?;
		let mut logcat = self.adb(serial);
		logcat.args(["logcat", "-v", "tag", "-T", "1"]);
		Ok(logcat)
	}

	/// Phones and AVDs reach the guest server and `DevTools` hub through `adb reverse`.
	fn launch_adb(
		&self,
		serial: &str,
		package: &str,
		directory: &Path,
		port: u16,
		url: &str,
	) -> Result<Command> {
		for forward in
			std::iter::once(port).chain(self.devtools.as_ref().map(|devtools| devtools.port))
		{
			let forward = format!("tcp:{forward}");
			self.adb_run(serial, &["reverse", &forward, &forward], ADB_TIMEOUT)?;
		}

		let apk = newest_apk(directory)?;
		let apk = apk.to_str().context("the APK path is not UTF-8")?;
		self.adb_run(serial, &["install", "-r", apk], ADB_INSTALL_TIMEOUT)?;

		let resolved = self.adb_shell(
			serial,
			&format!(
				"cmd package resolve-activity --brief {}",
				shell_quote(package)
			),
		)?;
		self.start_activity(serial, package, &resolved, url)?;

		let pid = self.adb_shell(serial, &format!("pidof {}", shell_quote(package)))?;
		let mut logcat = self.adb(serial);
		logcat.args(["logcat", "-v", "tag", "-T", "1", &format!("--pid={pid}")]);
		Ok(logcat)
	}

	fn start_activity(&self, serial: &str, package: &str, resolved: &str, url: &str) -> Result<()> {
		let activity = resolved
			.lines()
			.rev()
			.find(|line| line.contains('/'))
			.with_context(|| format!("{package} has no launcher activity"))?;
		let extras = self.devtools.as_ref().map_or_else(String::new, |devtools| {
			format!(
				" --es {HUB_EXTRA} {} --es {APP_EXTRA} {}",
				shell_quote(&devtools.hub),
				shell_quote(&devtools.app)
			)
		});

		self.adb_shell(
			serial,
			&format!(
				"am start -W -S -n {} --es {GUEST_EXTRA} {}{extras}",
				shell_quote(activity),
				shell_quote(url)
			),
		)?;
		Ok(())
	}
}

/// Builds `target`'s debug app with `leptoskit native build` and returns the
/// guest it embeds.
fn build_debug_app(root: &Path, target: Target) -> Result<Vec<u8>> {
	crate::native::run(NativeCommand::Build {
		target,
		release: false,
		options: crate::native::signing::ReleaseOptions::default(),
	})?;
	crate::native::built_guest(root, target)
}

/// The native platforms `leptoskit dev` runs: the apps it launched, and the
/// server their guests come from. Dropping it stops the apps it started on
/// this machine.
pub struct NativeDev {
	root: PathBuf,
	tools: Tools,
	/// One target per running platform, whose guest build serves all of the
	/// platform's devices.
	builds: Vec<(Platform, Target)>,
	guests: Guests,
	apps: Vec<Child>,
	/// The port the development guest server bound; loopback unless the
	/// guests were exposed to the network.
	port: u16,
	/// The session token the guest server requires of every request.
	token: String,
}

impl NativeDev {
	/// Serves guests on a loopback port — on every interface instead, so a
	/// phone on the same network can fetch them, when `expose_guests_on_lan`
	/// is set — then builds and launches every platform's app, on the
	/// `wanted` devices only when any are named. A platform that fails to
	/// start is reported and skipped, so one missing toolchain does not stop
	/// the others. Every guest request must carry this run's token, which
	/// [`Self::token`] hands to the session link and to every launched app.
	pub fn start(
		root: &Path,
		config: &LeptoskitConfig,
		platforms: &[Platform],
		wanted: &[String],
		mut tools: Tools,
		runtime: &tokio::runtime::Runtime,
		expose_guests_on_lan: bool,
	) -> Result<Self> {
		tools.devtools =
			crate::build::devtools::hub().and_then(|hub| DevtoolsLaunch::new(hub, config));
		// The capability every guest request presents. The session link and
		// each launched app carry it; the server refuses the rest before it
		// serves or waits for anything.
		let token = fresh_token().context("could not generate the development session token")?;
		let guests = Guests::new(
			platforms.iter().map(ToString::to_string).chain(
				[Platform::Android, Platform::Ios]
					.into_iter()
					.filter(|platform| config.app.platforms.contains(platform))
					.map(|platform| platform.to_string()),
			),
		);
		// Loopback serves the launched apps, the simulator, and adb reverse.
		// Every interface is the explicit opt-in for a phone on the same
		// network, which the token then gates.
		let bind = if expose_guests_on_lan {
			Ipv4Addr::UNSPECIFIED
		} else {
			Ipv4Addr::LOCALHOST
		};

		let listener = std::net::TcpListener::bind((bind, 0))
			.or_else(|_| std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
			.context("could not bind the development guest server")?;
		listener
			.set_nonblocking(true)
			.context("could not configure the development guest server")?;
		let port = listener.local_addr()?.port();
		let listener = {
			let _guard = runtime.enter();
			tokio::net::TcpListener::from_std(listener)
				.context("could not adopt the development guest listener")?
		};
		let router = guests.router(&token);
		runtime.spawn(async move {
			if let Err(error) = axum::serve(listener, router).await {
				ui::warning(format_args!(
					"the development guest server stopped: {error}"
				));
			}
		});

		let mut native = Self {
			root: root.to_path_buf(),
			tools,
			builds: Vec::new(),
			guests,
			apps: Vec::new(),
			port,
			token,
		};

		for &platform in platforms {
			let Err(error) = native.launch_platform(config, platform, wanted, port) else {
				continue;
			};

			if platform == Platform::Android
				&& apksim::preference(native.tools.android_runtime)?.is_some()
			{
				return Err(error);
			}

			ui::tagged_error(platform, format_args!("could not start: {error:#}"));
		}

		Ok(native)
	}

	/// Whether no native platform started.
	pub fn is_empty(&self) -> bool {
		self.builds.is_empty()
	}

	/// The port the development guest server is bound to.
	pub fn port(&self) -> u16 {
		self.port
	}

	/// The session token the development guest server requires, which the
	/// session link and every launched app's guest URL carry.
	pub fn token(&self) -> &str {
		&self.token
	}

	/// Whether `platform`'s guest is already being rebuilt for a launched app.
	pub fn serves(&self, platform: Platform) -> bool {
		self.builds.iter().any(|(running, _)| *running == platform)
	}

	/// Builds the phone's Wasm guest and offers it to a companion on the
	/// network. A later reload rebuilds it with the launched apps.
	///
	/// # Errors
	///
	/// Returns an error when `platform` is not Android or iOS, or the guest
	/// does not compile.
	pub fn publish_phone_guest(
		&mut self,
		config: &LeptoskitConfig,
		platform: Platform,
	) -> Result<()> {
		let target = match platform {
			Platform::Android => Target::Android,
			Platform::Ios => Target::Ios,
			other => anyhow::bail!("{other} is not a phone guest"),
		};

		let wasm = (self.tools.rebuild_guest)(&self.root, config, target)?;
		self.guests.publish(&platform.to_string(), wasm);

		if !self.serves(platform) {
			self.builds.push((platform, target));
		}

		Ok(())
	}

	/// Builds the app once per target its devices need, then launches it on
	/// each device. A device that fails is reported and skipped.
	fn launch_platform(
		&mut self,
		config: &LeptoskitConfig,
		platform: Platform,
		wanted: &[String],
		port: u16,
	) -> Result<()> {
		let devices = self.tools.devices(platform, wanted)?;

		if devices.is_empty() {
			ui::tagged(
				platform,
				format_args!("skipping: no {platform} device matches --device"),
			);

			return Ok(());
		}

		let mut built = Vec::new();

		for device in &devices {
			let target = device.target();

			if built.contains(&target) {
				continue;
			}

			ui::tagged(
				platform,
				format_args!("building the app for {}", device.label()),
			);
			let guest = (self.tools.build_app)(&self.root, target)?;
			self.guests.publish(&platform.to_string(), guest);
			built.push(target);
		}

		for device in &devices {
			let error =
				match self
					.tools
					.launch(&self.root, config, device, platform, port, &self.token)
				{
					Ok(apps) => {
						self.apps.extend(apps);
						ui::tagged(platform, format_args!("running on {}", device.label()));
						continue;
					}
					Err(error) => error,
				};

			if platform == Platform::Android
				&& apksim::preference(self.tools.android_runtime)? == Some(apksim::Runtime::Apksim)
			{
				return Err(error);
			}

			ui::tagged_error(
				platform,
				format_args!("could not start on {}: {error:#}", device.label()),
			);
		}

		if let Some(&target) = built.first() {
			self.builds.push((platform, target));
		}

		Ok(())
	}

	/// Rebuilds each platform's guest and offers it to the apps running it.
	pub fn reload(&self, config: &LeptoskitConfig) {
		for &(platform, target) in &self.builds {
			let started = Instant::now();

			match (self.tools.rebuild_guest)(&self.root, config, target) {
				Ok(wasm) => {
					self.guests.publish(&platform.to_string(), wasm);
					ui::tagged(
						platform,
						format_args!("guest rebuilt in {}", ui::seconds(started.elapsed())),
					);
				}
				Err(error) => {
					ui::tagged_error(platform, format_args!("guest build failed: {error:#}"));
				}
			}
		}
	}
}

impl Drop for NativeDev {
	fn drop(&mut self) {
		for app in &mut self.apps {
			let _ = app.kill();
			let _ = app.wait();
		}
	}
}

/// The most recently built APK in `directory`.
fn newest_apk(directory: &Path) -> Result<PathBuf> {
	let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;

	for entry in std::fs::read_dir(directory)
		.with_context(|| format!("could not read {}", directory.display()))?
	{
		let path = entry?.path();

		if path.extension().is_none_or(|extension| extension != "apk") {
			continue;
		}

		let modified = path.metadata()?.modified()?;

		if newest.as_ref().is_none_or(|(time, _)| modified > *time) {
			newest = Some((modified, path));
		}
	}

	newest
		.map(|(_, path)| path)
		.with_context(|| format!("Gradle built no APK in {}", directory.display()))
}

/// Starts `command` with each line of its output prefixed by the platform.
fn spawn_logged(mut command: Command, platform: Platform) -> Result<Child> {
	command
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped());
	let mut child = command
		.spawn()
		.with_context(|| format!("could not start {}", command.get_program().display()))?;
	let streams: [Option<Box<dyn Read + Send>>; 2] = [
		child
			.stdout
			.take()
			.map(|stream| Box::new(stream) as Box<dyn Read + Send>),
		child
			.stderr
			.take()
			.map(|stream| Box::new(stream) as Box<dyn Read + Send>),
	];

	for stream in streams.into_iter().flatten() {
		std::thread::spawn(move || {
			for line in BufReader::new(stream).lines().map_while(Result::ok) {
				ui::tagged(platform, line.trim_end_matches('\r'));
			}
		});
	}

	Ok(child)
}

#[cfg(test)]
mod tests {
	use super::*;
	#[cfg(target_os = "linux")]
	use std::net::SocketAddr;

	fn enabled(platforms: &[Platform]) -> LeptoskitConfig {
		let mut config = LeptoskitConfig::default();
		config.app.platforms = platforms.to_vec();
		config
	}

	#[expect(
		clippy::unnecessary_wraps,
		reason = "it stands in for the support check, which can fail"
	)]
	fn anywhere(_: Platform) -> Result<(), String> {
		Ok(())
	}

	fn only_apple(platform: Platform) -> Result<(), String> {
		match platform {
			Platform::Windows | Platform::Linux => Err("not here".to_owned()),
			_ => Ok(()),
		}
	}

	#[test]
	fn by_default_every_enabled_platform_runs_and_the_rest_are_skipped() {
		let config = enabled(&Platform::APPLICATION);
		let selection = select_with(&config, &[], only_apple).unwrap();
		assert!(selection.web);
		assert_eq!(
			selection.native,
			[Platform::Ios, Platform::Android, Platform::Macos]
		);
		assert_eq!(
			selection.skipped,
			[
				(Platform::Windows, "not here".to_owned()),
				(Platform::Linux, "not here".to_owned())
			]
		);
	}

	#[test]
	fn named_platforms_run_alone_and_must_be_able_to() {
		let config = enabled(&Platform::APPLICATION);
		let selection =
			select_with(&config, &[Platform::Android, Platform::Android], anywhere).unwrap();
		assert_eq!(
			selection,
			Selection {
				web: false,
				extension: false,
				native: vec![Platform::Android],
				skipped: Vec::new(),
			}
		);

		// The extension runs beside the other platforms, or is skipped where
		// Chrome for Testing is missing.
		let mut with_extension = enabled(&[Platform::Web, Platform::Extension]);
		with_extension.extension = Some(leptoskit_config::ExtensionConfig::default());
		let selection = select_with(&with_extension, &[], anywhere).unwrap();
		assert!(selection.web && selection.extension);
		let selection = select_with(&with_extension, &[], |_| Err("no chrome".into())).unwrap();
		assert!(!selection.extension);
		assert_eq!(
			selection.skipped,
			[(Platform::Extension, "no chrome".to_owned())]
		);

		let error = select_with(&config, &[Platform::Linux], only_apple).unwrap_err();
		assert_eq!(error.to_string(), "cannot run linux here: not here");
		let error = select_with(&config, &[Platform::Native], anywhere).unwrap_err();
		assert!(error.to_string().contains("names no platform"), "{error}");

		let web_only = enabled(&[Platform::Web]);
		assert!(select_with(&web_only, &[Platform::Ios], anywhere).is_err());
	}

	#[test]
	fn the_terminal_app_is_skipped_by_default_and_never_shares_the_terminal() {
		let config = enabled(&[Platform::Web, Platform::Macos, Platform::Tui]);
		let selection = select_with(&config, &[], anywhere).unwrap();
		assert!(selection.web);
		assert_eq!(selection.native, [Platform::Macos]);
		assert_eq!(selection.skipped.len(), 1);
		assert_eq!(selection.skipped[0].0, Platform::Tui);
		assert!(
			selection.skipped[0].1.contains("--platform tui"),
			"{:?}",
			selection.skipped
		);

		let error = select_with(&config, &[Platform::Macos, Platform::Tui], anywhere).unwrap_err();
		assert!(error.to_string().contains("run it alone"), "{error}");
	}

	#[test]
	fn a_server_app_runs_its_server_and_a_native_app_has_no_web() {
		let mut config = enabled(&[Platform::Macos]);
		config.app.default_platform = Platform::Server;
		let selection = select_with(&config, &[], anywhere).unwrap();
		assert!(selection.web);
		assert_eq!(selection.native, [Platform::Macos]);

		config.app.default_platform = Platform::Native;
		assert!(!select_with(&config, &[], anywhere).unwrap().web);
		let error = select_with(&config, &[Platform::Web], anywhere).unwrap_err();
		assert!(error.to_string().contains("no web app"), "{error}");
	}

	fn udids(chosen: &[&Simulator]) -> Vec<String> {
		chosen
			.iter()
			.map(|simulator| simulator.udid.clone())
			.collect()
	}

	#[test]
	fn simulators_prefer_booted_devices_then_the_newest_iphone() {
		let list: SimulatorList = serde_json::from_str(
			r#"{"devices": {
				"com.apple.CoreSimulator.SimRuntime.iOS-18-5": [
					{"udid": "OLD", "name": "iPhone 17 Pro", "state": "Shutdown", "isAvailable": true}
				],
				"com.apple.CoreSimulator.SimRuntime.iOS-26-5": [
					{"udid": "IPAD", "name": "iPad Pro", "state": "Shutdown", "isAvailable": true},
					{"udid": "GONE", "name": "iPhone 17e", "state": "Shutdown", "isAvailable": false},
					{"udid": "NEW", "name": "iPhone 17 Pro", "state": "Shutdown", "isAvailable": true}
				],
				"com.apple.CoreSimulator.SimRuntime.watchOS-26-0": [
					{"udid": "WATCH", "name": "Apple Watch", "state": "Booted", "isAvailable": true}
				]
			}}"#,
		)
		.unwrap();
		assert_eq!(
			udids(&choose_simulators(&list, &[])),
			["NEW"],
			"a booted watch is no iOS device, so the newest iPhone boots"
		);
		assert_eq!(
			udids(&choose_simulators(
				&list,
				&["iPhone 17 Pro".into(), "IPAD".into()]
			)),
			["NEW", "IPAD"],
			"named devices run, the newest runtime first, by name or UDID"
		);
		assert!(choose_simulators(&list, &["iPhone 17e".into()]).is_empty());

		let booted: SimulatorList = serde_json::from_str(
			r#"{"devices": {
				"com.apple.CoreSimulator.SimRuntime.iOS-18-5": [
					{"udid": "ON", "name": "iPhone 17 Pro", "state": "Booted", "isAvailable": true}
				],
				"com.apple.CoreSimulator.SimRuntime.iOS-26-5": [
					{"udid": "OFF", "name": "iPhone 17 Pro", "state": "Shutdown", "isAvailable": true}
				]
			}}"#,
		)
		.unwrap();
		assert_eq!(udids(&choose_simulators(&booted, &[])), ["ON"]);
		assert_eq!(
			udids(&choose_simulators(&booted, &["iPhone 17 Pro".into()])),
			["ON"],
			"a booted simulator wins over a newer one with the same name"
		);
	}

	#[test]
	fn adb_devices_lists_only_ready_serials() {
		let output = "* daemon not running; starting now at tcp:5037\n* daemon started \
		              successfully\nList of devices \
		              attached\nemulator-5554\tdevice\nR58M\tunauthorized\n0A1B\toffline\n";
		assert_eq!(parse_adb_devices(output), ["emulator-5554"]);
	}

	#[expect(
		clippy::unnecessary_wraps,
		reason = "it stands in for a build, which can fail"
	)]
	fn built(_: &Path, _: Target) -> Result<Vec<u8>> {
		Ok(b"first guest".to_vec())
	}

	#[expect(
		clippy::unnecessary_wraps,
		reason = "it stands in for a build, which can fail"
	)]
	fn rebuilt(_: &Path, _: &LeptoskitConfig, _: Target) -> Result<Vec<u8>> {
		Ok(b"second guest".to_vec())
	}

	fn unbuildable(_: &Path, _: Target) -> Result<Vec<u8>> {
		anyhow::bail!("the toolchain is missing")
	}

	fn unrebuildable(_: &Path, _: &LeptoskitConfig, _: Target) -> Result<Vec<u8>> {
		anyhow::bail!("the guest does not compile")
	}

	/// Tools that find no device tool, with builds that succeed.
	fn tools(dir: &Path) -> Tools {
		let missing = dir.join("missing");
		Tools {
			extension_browser: crate::extension::browser::ExtensionBrowser::default(),
			headful: false,
			android_runtime: None,
			play_services: false,
			xcrun: missing.clone(),
			adb: missing.clone(),
			emulator: missing.clone(),
			open: missing,
			build_app: built,
			rebuild_guest: rebuilt,
			devtools: None,
		}
	}

	fn app_config() -> LeptoskitConfig {
		let mut config = enabled(&Platform::APPLICATION);
		config.app.name = "counter".to_owned();
		config.native.package_id = "com.example.counter".to_owned();
		config
	}

	/// The immutable program every fake links to, which runs the script beside
	/// the link.
	#[cfg(unix)]
	const LAUNCHER: &str = concat!(
		env!("CARGO_MANIFEST_DIR"),
		"/tests/fixtures/fake_launcher.sh"
	);

	/// A program standing in for adb, xcrun, `open`, the emulator, or a built
	/// app: a symlink to [`LAUNCHER`] that runs the `<name>.sh` script beside
	/// it, which appends each call's arguments to `<name>.log`, then runs
	/// `body`.
	///
	/// The executable a test starts is never written: a test thread that forks
	/// while the file is open for writing can leave a child holding that write
	/// fd, and exec'ing the file then fails with `ETXTBSY`. Replacing `name`
	/// only rewrites the script, which is never executed directly.
	#[cfg(unix)]
	fn fake(dir: &Path, name: &str, body: &str) -> PathBuf {
		use std::io::Write as _;

		std::fs::create_dir_all(dir).unwrap();
		let script = dir.join(format!("{name}.sh"));
		let log = dir.join(format!("{name}.log"));
		let mut staged = tempfile::NamedTempFile::new_in(dir).unwrap();
		write!(
			staged,
			"printf '%s\\n' \"$*\" >> '{}'\n{body}\n",
			log.display()
		)
		.unwrap();
		staged.persist(&script).unwrap();

		let path = dir.join(name);

		if std::fs::read_link(&path).is_ok_and(|target| target.as_path() == Path::new(LAUNCHER)) {
			return path;
		}

		let _ = std::fs::remove_file(&path);
		std::os::unix::fs::symlink(LAUNCHER, &path).unwrap();
		path
	}

	/// The arguments of every call to the fake `name` in `dir`, in order.
	#[cfg(unix)]
	fn calls(dir: &Path, name: &str) -> Vec<String> {
		std::fs::read_to_string(dir.join(format!("{name}.log")))
			.unwrap_or_default()
			.lines()
			.map(str::to_owned)
			.collect()
	}

	/// What a fake app wrote to `path`, once it has.
	#[cfg(unix)]
	fn written(path: &Path) -> String {
		let deadline = Instant::now() + Duration::from_secs(10);

		loop {
			if let Ok(text) = std::fs::read_to_string(path)
				&& !text.is_empty()
			{
				return text;
			}

			assert!(
				Instant::now() < deadline,
				"{} was never written",
				path.display()
			);
			std::thread::sleep(Duration::from_millis(20));
		}
	}

	#[cfg(unix)]
	fn finish(apps: Vec<Child>) {
		for mut app in apps {
			assert!(app.wait().unwrap().success());
		}
	}

	#[test]
	fn the_environment_names_the_device_tools() {
		let tools = Tools::from_environment();
		assert_eq!(tools.xcrun, Path::new("xcrun"));
		assert_eq!(tools.adb.file_stem().unwrap(), "adb");
		assert_eq!(tools.emulator.file_stem().unwrap(), "emulator");
		assert_eq!(tools.open, Path::new("open"));
	}

	#[test]
	fn support_names_what_this_machine_lacks() {
		let dir = tempfile::tempdir().unwrap();
		let tools = tools(dir.path());
		let reason = |platform| tools.support(platform).unwrap_err();
		assert!(reason(Platform::Android).contains("ANDROID_HOME"));
		assert!(reason(Platform::Harmonyos).contains("HarmonyOS"));
		assert!(reason(Platform::Wearos).contains("Wear OS"));
		assert!(reason(Platform::Watchos).contains("watchOS"));

		if cfg!(target_os = "macos") {
			assert!(reason(Platform::Ios).contains("Xcode"));
			assert_eq!(tools.support(Platform::Macos), Ok(()));
		} else {
			assert!(reason(Platform::Ios).contains("on a Mac"));
			assert!(reason(Platform::Macos).contains("on a Mac"));
		}

		assert_eq!(
			tools.support(Platform::Linux).is_ok(),
			cfg!(target_os = "linux")
		);
		assert_eq!(tools.support(Platform::Windows).is_ok(), cfg!(windows));
		assert_eq!(tools.support(Platform::Web), Ok(()));

		let selection = select(&enabled(&[Platform::Web, Platform::Android]), &[], &tools).unwrap();
		assert!(selection.web);
		assert_eq!(selection.skipped[0].0, Platform::Android);
	}

	#[test]
	fn desktops_run_on_this_machine_and_only_native_platforms_have_devices() {
		let dir = tempfile::tempdir().unwrap();
		let tools = tools(dir.path());

		for (platform, target) in [
			(Platform::Macos, Target::Macos),
			(Platform::Windows, Target::Windows),
			(Platform::Linux, Target::Linux),
		] {
			let devices = tools.devices(platform, &[]).unwrap();
			assert_eq!(devices, [Device::Local(target)]);
			assert_eq!(devices[0].label(), "this machine");
		}

		assert!(tools.devices(Platform::Web, &[]).is_err());
		let error = tools.devices(Platform::Ios, &[]).unwrap_err();
		assert!(
			error
				.to_string()
				.contains("could not list the iOS Simulators"),
			"{error}"
		);
		let error = tools.devices(Platform::Android, &[]).unwrap_err();
		assert_eq!(error.to_string(), "could not run adb");
	}

	#[test]
	fn a_platform_that_cannot_start_is_reported_and_skipped() {
		let dir = tempfile::tempdir().unwrap();
		let mut tools = tools(dir.path());
		tools.build_app = unbuildable;
		let runtime = tokio::runtime::Runtime::new().unwrap();
		let native = NativeDev::start(
			dir.path(),
			&app_config(),
			&[Platform::Linux, Platform::Android],
			&[],
			tools,
			&runtime,
			false,
		)
		.unwrap();
		assert!(native.is_empty());
	}

	#[test]
	fn a_device_that_fails_to_launch_leaves_its_guest_rebuilding() {
		let dir = tempfile::tempdir().unwrap();
		let mut tools = tools(dir.path());
		tools.rebuild_guest = unrebuildable;
		let runtime = tokio::runtime::Runtime::new().unwrap();
		// No app was built at the path a Linux build writes, so it cannot open.
		let native = NativeDev::start(
			dir.path(),
			&app_config(),
			&[Platform::Linux],
			&[],
			tools,
			&runtime,
			false,
		)
		.unwrap();
		assert!(!native.is_empty());
		native.reload(&app_config());
	}

	#[cfg(unix)]
	#[test]
	fn android_runs_wherever_adb_does() {
		let dir = tempfile::tempdir().unwrap();
		let mut tools = tools(dir.path());
		tools.adb = fake(dir.path(), "adb", "exit 0");
		assert_eq!(tools.support(Platform::Android), Ok(()));
	}

	#[cfg(unix)]
	#[test]
	fn android_runs_on_every_ready_device_and_skips_the_rest() {
		let dir = tempfile::tempdir().unwrap();
		let mut tools = tools(dir.path());
		tools.emulator = fake(dir.path(), "emulator", "exit 1");
		tools.adb = fake(
			dir.path(),
			"adb",
			r#"case "$*" in
  devices) printf 'List of devices attached\nemulator-5554\tdevice\nR58M\tdevice\n0A1B\toffline\n' ;;
  *"getprop sys.boot_completed") echo 1 ;;
  "-s emulator-5554 shell getprop ro.product.cpu.abi") echo x86_64 ;;
  "-s R58M shell getprop ro.product.cpu.abi") echo armeabi-v7a ;;
  *) exit 1 ;;
esac"#,
		);
		assert_eq!(
			tools.devices(Platform::Android, &[]).unwrap(),
			[Device::Android {
				serial: "emulator-5554".to_owned(),
				target: Target::AndroidX86_64,
			}],
			"the 32-bit device is skipped"
		);
		assert!(calls(dir.path(), "emulator").is_empty());

		let error = tools
			.devices(Platform::Android, &["R58M".to_owned()])
			.unwrap_err();
		assert_eq!(error.to_string(), "no attached Android device is ready");
		assert_eq!(
			tools
				.devices(Platform::Android, &["elsewhere".to_owned()])
				.unwrap(),
			[] as [Device; 0]
		);

		let runtime = tokio::runtime::Runtime::new().unwrap();
		let native = NativeDev::start(
			dir.path(),
			&app_config(),
			&[Platform::Android],
			&["elsewhere".to_owned()],
			tools,
			&runtime,
			false,
		)
		.unwrap();
		assert!(native.is_empty(), "no attached device matches --device");
	}

	#[test]
	fn quest_headsets_are_told_by_their_maker() {
		assert!(is_headset_maker("Oculus\n"));
		assert!(is_headset_maker("Meta"));
		assert!(!is_headset_maker("samsung"));
	}

	#[cfg(unix)]
	#[test]
	fn devices_that_run_the_same_build_share_it() {
		static BUILDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

		#[expect(
			clippy::unnecessary_wraps,
			reason = "it stands in for a build, which can fail"
		)]
		fn counted(_: &Path, _: Target) -> Result<Vec<u8>> {
			BUILDS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
			Ok(b"shared guest".to_vec())
		}

		let dir = tempfile::tempdir().unwrap();
		let mut tools = tools(dir.path());
		tools.build_app = counted;
		tools.adb = fake(
			dir.path(),
			"adb",
			r#"case "$*" in
  devices) printf 'List of devices attached\nR58M\tdevice\n0A1B\tdevice\n' ;;
  *"getprop sys.boot_completed") echo 1 ;;
  *"getprop ro.product.cpu.abi") echo arm64-v8a ;;
  *) exit 1 ;;
esac"#,
		);
		let runtime = tokio::runtime::Runtime::new().unwrap();
		// Neither device answers `adb reverse`, so neither app opens.
		let native = NativeDev::start(
			dir.path(),
			&app_config(),
			&[Platform::Android],
			&[],
			tools,
			&runtime,
			false,
		)
		.unwrap();
		assert!(!native.is_empty());
		assert_eq!(BUILDS.load(std::sync::atomic::Ordering::SeqCst), 1);
	}

	#[cfg(unix)]
	#[test]
	fn a_device_that_is_still_booting_is_waited_for() {
		let dir = tempfile::tempdir().unwrap();
		let booted = dir.path().join("booted");
		let mut tools = tools(dir.path());
		tools.adb = fake(
			dir.path(),
			"adb",
			&format!(
				r#"case "$*" in
  *"getprop sys.boot_completed") if [ -f '{0}' ]; then echo 1; else touch '{0}'; fi ;;
  *"getprop ro.product.cpu.abi") echo arm64-v8a ;;
esac"#,
				booted.display()
			),
		);
		assert_eq!(
			tools.android_device("R58M").unwrap(),
			Device::Android {
				serial: "R58M".to_owned(),
				target: Target::Android,
			}
		);
		let probes = calls(dir.path(), "adb")
			.iter()
			.filter(|call| call.ends_with("sys.boot_completed"))
			.count();
		assert_eq!(probes, 2);
	}

	#[cfg(unix)]
	#[test]
	fn with_nothing_attached_the_first_emulator_boots() {
		let flags = leptoskit_testing::control::headless_emulator_args(None);
		boot_first_emulator(false, &format!("-avd Pixel_9 {}", flags.join(" ")));
		boot_first_emulator(true, "-avd Pixel_9");
	}

	#[cfg(unix)]
	fn boot_first_emulator(headful: bool, expected: &str) {
		let dir = tempfile::tempdir().unwrap();
		let running = dir.path().join("running");
		let mut tools = tools(dir.path());
		tools.headful = headful;
		tools.android_runtime = Some(apksim::Runtime::Emulator);

		tools.emulator = fake(
			dir.path(),
			"emulator",
			&format!(
				r#"case "$1" in
  -list-avds) printf 'INFO    | Storing crashdata\nPixel_9\nPixel_Tablet\n' ;;
  -avd) touch '{}' ;;
esac"#,
				running.display()
			),
		);
		tools.adb = fake(
			dir.path(),
			"adb",
			&format!(
				r#"case "$*" in
  devices) printf 'List of devices attached\n'; if [ -f '{0}' ]; then printf 'emulator-5554\tdevice\n'; fi ;;
  *"getprop sys.boot_completed") if [ -f '{1}' ]; then echo 1; else touch '{1}'; fi ;;
  *"getprop ro.product.cpu.abi") echo arm64-v8a ;;
esac"#,
				running.display(),
				dir.path().join("probed").display()
			),
		);
		assert_eq!(
			tools.devices(Platform::Android, &[]).unwrap(),
			[Device::Android {
				serial: "emulator-5554".to_owned(),
				target: Target::Android,
			}]
		);
		assert_eq!(calls(dir.path(), "emulator"), ["-list-avds", expected]);

		tools.emulator = fake(dir.path(), "bare-emulator", "echo 'INFO    | no AVDs'");
		let error = tools.start_emulator().unwrap_err();
		assert!(
			error.to_string().contains("no emulator is installed"),
			"{error}"
		);
	}

	#[cfg(unix)]
	#[test]
	fn adb_commands_that_fail_or_hang_are_reported() {
		let dir = tempfile::tempdir().unwrap();
		let mut tools = tools(dir.path());
		tools.adb = fake(
			dir.path(),
			"adb",
			r#"case "$*" in
  "-s R58M shell hang") exec sleep 5 ;;
  *) echo 'device unauthorized' >&2; exit 1 ;;
esac"#,
		);
		let error = tools
			.adb_run("R58M", &["shell", "hang"], Duration::from_millis(200))
			.unwrap_err();
		assert_eq!(
			error.to_string(),
			"`adb shell hang` got no answer from R58M within 0.2 seconds"
		);
		let error = tools.adb_shell("R58M", "getprop").unwrap_err();
		assert_eq!(
			error.to_string(),
			"`adb shell getprop` failed on R58M: device unauthorized"
		);
		assert!(!tools.booted("R58M"));

		assert_eq!(
			tools.adb_serials().unwrap_err().to_string(),
			"adb devices failed"
		);

		tools.adb = dir.path().join("missing");
		let error = tools.adb_shell("R58M", "getprop").unwrap_err();
		assert_eq!(
			error.to_string(),
			"could not run `adb shell getprop` on R58M"
		);
	}

	#[cfg(unix)]
	#[test]
	fn only_a_new_simulator_booted_headful_opens_a_window() {
		let dir = tempfile::tempdir().unwrap();
		let list = dir.path().join("simulators.json");
		std::fs::write(
			&list,
			r#"{"devices": {"com.apple.CoreSimulator.SimRuntime.iOS-26-5": [
				{"udid": "NEW", "name": "iPhone 17 Pro", "state": "Shutdown", "isAvailable": true},
				{"udid": "ON", "name": "iPad Pro", "state": "Booted", "isAvailable": true}
			]}}"#,
		)
		.unwrap();
		let mut tools = tools(dir.path());
		tools.xcrun = fake(
			dir.path(),
			"xcrun",
			&format!(
				r#"case "$*" in
  "simctl list devices --json") cat '{}' ;;
  "simctl bootstatus "*) ;;
  *) exit 1 ;;
esac"#,
				list.display()
			),
		);
		tools.open = fake(dir.path(), "open", "");
		assert_eq!(
			tools.devices(Platform::Ios, &[]).unwrap(),
			[Device::Simulator {
				udid: "ON".to_owned(),
				name: "iPad Pro".to_owned(),
			}],
			"the booted simulator runs and nothing boots"
		);
		assert_eq!(calls(dir.path(), "open"), [] as [String; 0]);

		let devices = tools
			.devices(Platform::Ios, &["iPhone 17 Pro".to_owned()])
			.unwrap();
		assert_eq!(
			devices,
			[Device::Simulator {
				udid: "NEW".to_owned(),
				name: "iPhone 17 Pro".to_owned(),
			}]
		);
		assert_eq!(devices[0].label(), "iPhone 17 Pro (NEW)");
		assert_eq!(devices[0].target(), Target::IosSimulator);
		assert_eq!(
			calls(dir.path(), "xcrun").last().unwrap(),
			"simctl bootstatus NEW -b"
		);
		assert!(calls(dir.path(), "open").is_empty());

		tools.headful = true;
		tools.devices(Platform::Ios, &[]).unwrap();
		assert!(calls(dir.path(), "open").is_empty());
		tools.devices(Platform::Ios, &["NEW".to_owned()]).unwrap();
		assert_eq!(calls(dir.path(), "open"), ["-a Simulator"]);
		tools.open = fake(
			dir.path(),
			"open",
			r#"[ "$1" = "devices://device/open?id=NEW" ]"#,
		);
		tools.devices(Platform::Ios, &["NEW".to_owned()]).unwrap();
		assert_eq!(
			calls(dir.path(), "open"),
			[
				"-a Simulator",
				"-a Simulator",
				"devices://device/open?id=NEW"
			]
		);
		tools.open = fake(dir.path(), "open", "exit 1");
		assert!(tools.devices(Platform::Ios, &["NEW".to_owned()]).is_err());
		assert_eq!(
			tools
				.devices(Platform::Ios, &["iPhone 99".to_owned()])
				.unwrap(),
			[] as [Device; 0]
		);
	}

	#[cfg(unix)]
	#[test]
	fn a_machine_without_simulators_says_how_to_add_one() {
		let dir = tempfile::tempdir().unwrap();
		let mut tools = tools(dir.path());
		let error = |tools: &Tools| tools.devices(Platform::Ios, &[]).unwrap_err().to_string();

		tools.xcrun = fake(dir.path(), "empty", r#"echo '{"devices": {}}'"#);
		assert!(error(&tools).contains("no iPhone simulator is installed"));
		tools.xcrun = fake(dir.path(), "garbled", "echo 'not json'");
		assert_eq!(error(&tools), "could not read the iOS Simulator list");
		tools.xcrun = fake(dir.path(), "failing", "exit 1");
		assert_eq!(error(&tools), "xcrun simctl list failed");

		let device = Device::Simulator {
			udid: "NEW".to_owned(),
			name: "iPhone 17 Pro".to_owned(),
		};
		assert!(
			tools
				.launch(
					dir.path(),
					&app_config(),
					&device,
					Platform::Ios,
					4321,
					"token"
				)
				.is_err(),
			"an app that does not install is not launched"
		);
		tools.xcrun = fake(
			dir.path(),
			"unbootable",
			r#"case "$*" in
  "simctl list devices --json") echo '{"devices": {"com.apple.CoreSimulator.SimRuntime.iOS-26-5": [{"udid": "NEW", "name": "iPhone 17 Pro", "state": "Shutdown", "isAvailable": true}]}}' ;;
  *) exit 1 ;;
esac"#,
		);
		assert!(tools.devices(Platform::Ios, &[]).is_err());
	}

	#[cfg(unix)]
	#[test]
	fn desktop_apps_open_from_their_build_with_the_guest_url() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		let tools = tools(root);
		let generated = crate::native::generated_dir(root, Target::Linux).join("app");

		for (platform, target, executable) in [
			(
				Platform::Macos,
				Target::Macos,
				root.join(".leptoskit/macos/App.app/Contents/MacOS/App"),
			),
			(Platform::Linux, Target::Linux, generated.join("counter")),
			(
				Platform::Windows,
				Target::Windows,
				generated.join("counter.exe"),
			),
		] {
			let url = root.join(format!("{platform}.url"));
			fake(
				executable.parent().unwrap(),
				executable.file_name().unwrap().to_str().unwrap(),
				&format!(
					"printf '%s' \"${GUEST_ENV}\" > '{}'\necho started\necho warning >&2",
					url.display()
				),
			);
			let apps = tools
				.launch(
					root,
					&app_config(),
					&Device::Local(target),
					platform,
					4321,
					"token",
				)
				.unwrap();
			finish(apps);
			assert_eq!(
				std::fs::read_to_string(&url).unwrap(),
				format!("http://127.0.0.1:4321/_leptoskit/dev/token/{platform}/guest")
			);
		}
	}

	#[cfg(unix)]
	#[test]
	fn a_simulator_installs_the_app_and_opens_it_with_the_guest_url() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		let url = root.join("ios.url");
		let mut tools = tools(root);
		tools.xcrun = fake(
			root,
			"xcrun",
			&format!(
				r#"case "$1 $2" in
  "simctl launch") printf '%s' "$SIMCTL_CHILD_{GUEST_ENV}" > '{}' ;;
esac"#,
				url.display()
			),
		);
		let device = Device::Simulator {
			udid: "NEW".to_owned(),
			name: "iPhone 17 Pro".to_owned(),
		};
		finish(
			tools
				.launch(root, &app_config(), &device, Platform::Ios, 4321, "token")
				.unwrap(),
		);
		let app = root.join(".leptoskit/ios/build/Build/Products/Debug-iphonesimulator/App.app");

		assert_eq!(
			calls(root, "xcrun"),
			[
				format!("simctl install NEW {}", app.display()),
				"simctl launch --console-pty --terminate-running-process NEW com.example.counter"
					.to_owned(),
			]
		);
		assert_eq!(
			std::fs::read_to_string(&url).unwrap(),
			"http://127.0.0.1:4321/_leptoskit/dev/token/ios/guest"
		);
	}

	#[cfg(unix)]
	#[test]
	fn an_android_device_installs_the_newest_apk_and_opens_its_launcher_activity() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		let apks =
			crate::native::host_dir(root, Target::Android).join("app/build/outputs/apk/debug");
		std::fs::create_dir_all(&apks).unwrap();
		std::fs::write(apks.join("output-metadata.json"), "{}").unwrap();
		std::fs::write(apks.join("app-debug.apk"), "new").unwrap();
		std::fs::write(apks.join("stale.apk"), "old").unwrap();

		std::fs::File::options()
			.write(true)
			.open(apks.join("stale.apk"))
			.unwrap()
			.set_modified(std::time::UNIX_EPOCH)
			.unwrap();
		let mut tools = tools(root);
		tools.adb = fake(
			root,
			"adb",
			r#"case "$*" in
  *"resolve-activity --brief 'com.example.counter'") printf 'priority=0 preferredOrder=0\ncom.example.counter/.MainActivity\n' ;;
  *"pidof 'com.example.counter'") echo 4242 ;;
  *" logcat "*) echo 'I/LeptosKit: running' ;;
esac"#,
		);
		let device = Device::Android {
			serial: "R58M".to_owned(),
			target: Target::Android,
		};
		assert_eq!(device.label(), "R58M");
		finish(
			tools
				.launch(
					root,
					&app_config(),
					&device,
					Platform::Android,
					4321,
					"token",
				)
				.unwrap(),
		);
		assert_eq!(
			calls(root, "adb"),
			[
				"-s R58M reverse tcp:4321 tcp:4321".to_owned(),
				format!(
					"-s R58M install -r {}",
					apks.join("app-debug.apk").display()
				),
				"-s R58M shell cmd package resolve-activity --brief 'com.example.counter'"
					.to_owned(),
				"-s R58M shell am start -W -S -n 'com.example.counter/.MainActivity' --es \
				 leptoskit.dev_guest 'http://127.0.0.1:4321/_leptoskit/dev/token/android/guest'"
					.to_owned(),
				"-s R58M shell pidof 'com.example.counter'".to_owned(),
				"-s R58M logcat -v tag -T 1 --pid=4242".to_owned(),
			]
		);
	}

	#[cfg(unix)]
	#[test]
	fn apksim_launch_uses_host_loopback_and_instance_focus() {
		// Isolate PATH and SDK changes from other unit tests.
		const GUEST_PORT: u16 = 4321;
		let root = std::env::var_os("LK_APKSIM_LAUNCH_FIXTURE");

		let Some(root) = root else {
			let temp = tempfile::tempdir().unwrap();
			let path = std::env::join_paths(
				std::iter::once(temp.path().to_owned())
					.chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
			)
			.unwrap();
			let output = Command::new(std::env::current_exe().unwrap())
				.env("PATH", path)
				.env("LK_APKSIM_LAUNCH_FIXTURE", temp.path())
				.env_remove("ANDROID_HOME")
				.env_remove("ANDROID_SDK_ROOT")
				.args([
					"--exact",
					"dev::native::tests::apksim_launch_uses_host_loopback_and_instance_focus",
					"--nocapture",
				])
				.output()
				.unwrap();
			assert!(output.status.success(), "{output:?}");

			let adb = calls(temp.path(), "adb").join("\n");
			assert!(
				adb.contains("install -r") && adb.contains("logcat -v tag -T 1"),
				"{adb}"
			);
			assert!(
				adb.contains("am start -W -S -n 'com.example.counter/.MainActivity'")
					&& adb.contains(&format!("http://127.0.0.1:{GUEST_PORT}/"))
					&& adb.contains("http://127.0.0.1:7340"),
				"{adb}"
			);

			for forbidden in ["reverse", "pidof", "resolve-activity", "--pid"] {
				assert!(!adb.contains(forbidden), "{adb}");
			}

			assert_eq!(
				calls(temp.path(), "android"),
				[
					"--no-metrics apksim -- dumpsys --instance lk-test activity",
					"--no-metrics apksim -- am --instance lk-test force-stop com.example.previous",
					"--no-metrics apksim -- dumpsys --instance lk-test window"
				]
			);
			assert_eq!(calls(temp.path(), "order"), ["stop", "install", "start"]);

			return;
		};

		let root = Path::new(&root);
		let mut tools = tools(root);
		let config = app_config();
		tools.devtools = DevtoolsLaunch::new("http://127.0.0.1:7340", &config);
		tools.adb = fake(
			root,
			"adb",
			r#"case "$*" in
    'devices -l') echo 'emulator-5554 device device:droidsim transport_id:1' ;;
    *'getprop ro.droidsim.instance') echo lk-test ;;
    *'getprop ro.product.cpu.abi') echo x86_64 ;;
    *'getprop sys.boot_completed') echo 1 ;;
    *'install -r '*) echo install >> "$LK_APKSIM_LAUNCH_FIXTURE/order.log" ;;
    *'am start '*) echo start >> "$LK_APKSIM_LAUNCH_FIXTURE/order.log" ;;
    *'logcat '*) exit 0 ;;
    *) exit 1 ;;
esac"#,
		);
		fake(
			root,
			"android",
			r#"[ "$ANDROID_CLI_APKSIM" = 1 ] || exit 1
case "$*" in
    *'dumpsys --instance lk-test activity') echo 'realActivity=com.example.previous/.MainActivity'; exit 0 ;;
    *'force-stop '*) echo stop >> "$LK_APKSIM_LAUNCH_FIXTURE/order.log"; exit 3 ;;
esac
echo 'mCurrentFocus=Window{1 com.example.counter/com.example.counter.MainActivity}'"#,
		);

		let device = tools.android_device("emulator-5554").unwrap();
		assert_eq!(device.target(), Target::AndroidX86_64);
		let apks =
			crate::native::host_dir(root, device.target()).join("app/build/outputs/apk/debug");
		std::fs::create_dir_all(&apks).unwrap();
		std::fs::write(apks.join("app-debug.apk"), "test").unwrap();

		finish(
			tools
				.launch(
					root,
					&config,
					&device,
					Platform::Android,
					GUEST_PORT,
					"token",
				)
				.unwrap(),
		);
	}

	#[cfg(unix)]
	#[test]
	fn an_android_launch_names_what_is_missing() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		let mut tools = tools(root);
		tools.adb = fake(root, "adb", "echo 'No activity found'");
		let device = Device::Android {
			serial: "R58M".to_owned(),
			target: Target::Android,
		};
		let error = |tools: &Tools| {
			tools
				.launch(
					root,
					&app_config(),
					&device,
					Platform::Android,
					4321,
					"token",
				)
				.unwrap_err()
				.to_string()
		};
		assert!(error(&tools).starts_with("could not read"));

		let apks =
			crate::native::host_dir(root, Target::Android).join("app/build/outputs/apk/debug");
		std::fs::create_dir_all(&apks).unwrap();
		assert!(error(&tools).starts_with("Gradle built no APK"));

		std::fs::write(apks.join("app-debug.apk"), "apk").unwrap();
		assert_eq!(
			error(&tools),
			"com.example.counter has no launcher activity"
		);
	}

	#[cfg(unix)]
	#[test]
	fn apps_launched_with_a_hub_are_told_where_it_is() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		let mut config = app_config();
		config.build.client_package = Some("counter_app".to_owned());
		let mut tools = tools(root);
		tools.devtools = DevtoolsLaunch::new("http://127.0.0.1:7340", &config);
		assert_eq!(
			tools.devtools.as_ref().map(|devtools| devtools.port),
			Some(7340)
		);

		// macOS reads the hub from its environment.
		let macos = root.join("macos.devtools");
		let executable = root.join(".leptoskit/macos/App.app/Contents/MacOS/App");
		fake(
			executable.parent().unwrap(),
			"App",
			&format!(
				"printf '%s %s' \"${HUB_ENV}\" \"${APP_ENV}\" > '{}'",
				macos.display()
			),
		);
		finish(
			tools
				.launch(
					root,
					&config,
					&Device::Local(Target::Macos),
					Platform::Macos,
					4321,
					"token",
				)
				.unwrap(),
		);
		assert_eq!(
			std::fs::read_to_string(&macos).unwrap(),
			"http://127.0.0.1:7340 counter_app"
		);

		// The iOS Simulator passes on what `SIMCTL_CHILD_` names.
		let ios = root.join("ios.devtools");
		tools.xcrun = fake(
			root,
			"xcrun",
			&format!(
				r#"case "$1 $2" in
  "simctl launch") printf '%s %s' "$SIMCTL_CHILD_{HUB_ENV}" "$SIMCTL_CHILD_{APP_ENV}" > '{}' ;;
esac"#,
				ios.display()
			),
		);
		let simulator = Device::Simulator {
			udid: "NEW".to_owned(),
			name: "iPhone 17 Pro".to_owned(),
		};
		finish(
			tools
				.launch(root, &config, &simulator, Platform::Ios, 4321, "token")
				.unwrap(),
		);
		assert_eq!(
			std::fs::read_to_string(&ios).unwrap(),
			"http://127.0.0.1:7340 counter_app"
		);

		// Android reaches the hub through `adb reverse` and reads intent
		// extras.
		let apks =
			crate::native::host_dir(root, Target::Android).join("app/build/outputs/apk/debug");
		std::fs::create_dir_all(&apks).unwrap();
		std::fs::write(apks.join("app-debug.apk"), "new").unwrap();
		tools.adb = fake(
			root,
			"adb",
			r#"case "$*" in
  *"resolve-activity --brief 'com.example.counter'") printf 'com.example.counter/.MainActivity\n' ;;
  *"pidof 'com.example.counter'") echo 4242 ;;
esac"#,
		);
		let android = Device::Android {
			serial: "R58M".to_owned(),
			target: Target::Android,
		};
		finish(
			tools
				.launch(root, &config, &android, Platform::Android, 4321, "token")
				.unwrap(),
		);
		let adb = calls(root, "adb");

		assert_eq!(
			adb[..2],
			[
				"-s R58M reverse tcp:4321 tcp:4321".to_owned(),
				"-s R58M reverse tcp:7340 tcp:7340".to_owned(),
			]
		);
		assert!(
			adb.contains(
				&"-s R58M shell am start -W -S -n 'com.example.counter/.MainActivity' --es \
				  leptoskit.dev_guest 'http://127.0.0.1:4321/_leptoskit/dev/token/android/guest' --es \
				  leptoskit.devtools 'http://127.0.0.1:7340' --es leptoskit.devtools_app \
				  'counter_app'"
					.to_owned()
			),
			"{adb:?}"
		);
	}

	#[cfg(unix)]
	#[test]
	fn native_dev_launches_each_platform_and_serves_its_rebuilt_guest_until_dropped() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		let url = root.join("linux.url");
		let pid = root.join("linux.pid");
		fake(
			&crate::native::generated_dir(root, Target::Linux).join("app"),
			"counter",
			&format!(
				"echo $$ > '{}'\nprintf '%s' \"${GUEST_ENV}\" > '{}'\nexec sleep 30",
				pid.display(),
				url.display()
			),
		);
		let runtime = tokio::runtime::Runtime::new().unwrap();
		let native = NativeDev::start(
			root,
			&app_config(),
			&[Platform::Linux],
			&[],
			tools(root),
			&runtime,
			false,
		)
		.unwrap();
		assert!(!native.is_empty());

		let mut guests = leptoskit_codepush::dev::DevGuests::new(&written(&url), b"").unwrap();
		assert_eq!(guests.next_guest().unwrap(), Some(b"first guest".to_vec()));
		native.reload(&app_config());
		assert_eq!(guests.next_guest().unwrap(), Some(b"second guest".to_vec()));

		let pid = written(&pid);
		drop(native);
		let alive = Command::new("kill")
			.args(["-0", pid.trim()])
			.stderr(Stdio::null())
			.status()
			.unwrap()
			.success();
		assert!(!alive, "dropping the dev session stops the apps it started");
	}

	#[test]
	fn a_phone_can_fetch_a_guest_that_was_not_launched_here() {
		let dir = tempfile::tempdir().unwrap();
		let runtime = tokio::runtime::Runtime::new().unwrap();
		let mut native = NativeDev::start(
			dir.path(),
			&app_config(),
			&[],
			&[],
			tools(dir.path()),
			&runtime,
			false,
		)
		.unwrap();
		assert!(native.is_empty());
		native
			.publish_phone_guest(&app_config(), Platform::Android)
			.unwrap();
		assert!(native.serves(Platform::Android));
		let token = native.token();
		assert_eq!(token.len(), 32, "128 bits as lowercase hex: {token}");

		let url = format!(
			"http://127.0.0.1:{}{}",
			native.port(),
			guest_path(token, "android")
		);
		let mut client = leptoskit_codepush::dev::DevGuests::new(&url, b"").unwrap();
		assert_eq!(
			client.next_guest().unwrap().as_deref(),
			Some(&b"second guest"[..])
		);
		assert!(
			native
				.publish_phone_guest(&app_config(), Platform::Linux)
				.is_err()
		);
	}

	/// Loopback is the default: the server answers 127.0.0.1 and refuses a
	/// second loopback address, which only a wildcard bind serves. Opting in
	/// exposes it, and the token then gates every request.
	///
	/// Linux only: Linux routes all of 127.0.0.0/8 to loopback, but macOS
	/// configures only 127.0.0.1, so there no bind answers 127.0.0.2.
	#[cfg(target_os = "linux")]
	#[test]
	fn guests_bind_loopback_until_exposed() {
		let dir = tempfile::tempdir().unwrap();
		let runtime = tokio::runtime::Runtime::new().unwrap();
		let native = NativeDev::start(
			dir.path(),
			&app_config(),
			&[],
			&[],
			tools(dir.path()),
			&runtime,
			false,
		)
		.unwrap();
		assert!(
			!reachable(SocketAddr::from((
				Ipv4Addr::new(127, 0, 0, 2),
				native.port()
			))),
			"a loopback-only bind refuses the second loopback address"
		);
		assert!(reachable(SocketAddr::from((
			Ipv4Addr::LOCALHOST,
			native.port()
		))));

		let exposed = NativeDev::start(
			dir.path(),
			&app_config(),
			&[],
			&[],
			tools(dir.path()),
			&runtime,
			true,
		)
		.unwrap();
		assert!(reachable(SocketAddr::from((
			Ipv4Addr::new(127, 0, 0, 2),
			exposed.port()
		))));
	}

	/// Whether a TCP connection to `address` is accepted.
	#[cfg(target_os = "linux")]
	fn reachable(address: SocketAddr) -> bool {
		std::net::TcpStream::connect_timeout(&address, Duration::from_secs(2)).is_ok()
	}
}
