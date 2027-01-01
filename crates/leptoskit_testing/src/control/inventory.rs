//! What is attached right now: simulators, phones, emulators, AVDs, the
//! desktop, and the browsers whose drivers are installed.

use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;
use std::time::Instant;

use serde::Deserialize;
use serde::Serialize;

use super::TargetKind;
use super::remote;
use super::remote::Remote;
use super::remote::RemoteProbe;
use super::remote::Transport;
use super::tools;

/// The inventory schema's major version.
pub const SCHEMA_VERSION: u8 = 1;

/// How long each listing tool may take.
pub const LIST_TIMEOUT: Duration = Duration::from_secs(60);

/// How long [`find`] waits for `adb` before it asks the other tools too.
const ADB_ALONE: Duration = Duration::from_secs(5);

/// What a computer is called in its own list.
pub(super) const THIS_COMPUTER: &str = "host";

/// One attachable target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
	/// The stable id a document's `target.device` uses: UDID, adb serial, AVD
	/// name, browser name, or `host`.
	pub id: String,
	/// The human name, from the platform.
	pub name: String,
	/// What kind of thing this is.
	pub kind: DeviceKind,
	/// The platform's own state word: `Booted`, `Shutdown`, `device`,
	/// `available`, …
	pub state: String,
	/// Configured remote machine name; absent for local devices.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub remote: Option<String>,
}

/// The kinds of attachable targets. Every kind but AVDs and browsers maps
/// straight onto a document [`TargetKind`]; AVDs must be booted first and
/// browsers become web targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
	/// An Apple simulator.
	IosSimulator,
	/// A physically connected iPhone or iPad.
	IosDevice,
	/// An Android phone or tablet.
	AndroidDevice,
	/// A running Android emulator.
	AndroidEmulator,
	/// A running Android CLI apksim endpoint.
	AndroidApksim,
	/// An installed, not-running Android virtual device.
	AndroidAvd,
	/// This desktop.
	Host,
	/// A browser whose driver is installed.
	WebBrowser,
}

impl std::fmt::Display for DeviceKind {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let name = match self {
			Self::IosSimulator => "ios_simulator",
			Self::IosDevice => "ios_device",
			Self::AndroidDevice => "android_device",
			Self::AndroidEmulator => "android_emulator",
			Self::AndroidApksim => "android_apksim",
			Self::AndroidAvd => "android_avd",
			Self::Host => "host",
			Self::WebBrowser => "web_browser",
		};

		formatter.pad(name)
	}
}

impl DeviceKind {
	/// The target kind a document can point at this device with.
	pub fn target(self) -> Option<TargetKind> {
		match self {
			Self::IosSimulator => Some(TargetKind::IosSimulator),
			Self::IosDevice => Some(TargetKind::IosDevice),
			Self::AndroidDevice | Self::AndroidEmulator | Self::AndroidApksim => {
				Some(TargetKind::Android)
			}
			// Boot the AVD first; then target its emulator-PORT serial.
			Self::AndroidAvd => None,
			Self::Host => Some(match std::env::consts::OS {
				"macos" => TargetKind::Macos,
				"windows" => TargetKind::Windows,
				_ => TargetKind::Linux,
			}),

			Self::WebBrowser => Some(TargetKind::Web),
		}
	}
}

/// Reachability report for one remote queried during device discovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteStatus {
	/// Configured remote name.
	pub name: String,
	/// Configured remote URL (`ssh://...` or `adb://...`).
	pub url: String,
	/// Whether the remote answered discovery.
	pub reachable: bool,
	/// Operating system reported by the remote (`macos`, `linux`, ...), when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub os: Option<String>,
	/// Why discovery failed when `reachable` is false.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
	/// Listing tools that failed or timed out on a reachable remote. Empty when
	/// every installed listing tool answered cleanly.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub incomplete: Vec<String>,
}

impl RemoteStatus {
	/// Whether this remote answered cleanly enough to prove a bare `--device`
	/// id is unique: reachable with no failed or timed-out listing tools.
	#[must_use]
	pub fn is_complete(&self) -> bool {
		self.reachable && self.incomplete.is_empty()
	}
}

/// A device listing.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
	/// The inventory schema's major version.
	pub schema_version: u8,
	/// Every attachable target, ordered: local (Apple, Android, the desktop,
	/// then browsers), followed by each configured remote's targets.
	pub devices: Vec<Device>,
	/// Reachability of every remote queried for this listing.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub remotes: Vec<RemoteStatus>,
}

impl Inventory {
	/// An inventory with no devices, for callers whose target names its kind
	/// and so never needs to look one up.
	#[must_use]
	pub fn empty() -> Self {
		Self {
			schema_version: SCHEMA_VERSION,
			devices: Vec::new(),
			remotes: Vec::new(),
		}
	}

	/// The [`TargetKind`] for one listed device, respecting the remote's OS
	/// for remote [`DeviceKind::Host`] entries.
	#[must_use]
	pub fn target_kind(&self, device: &Device) -> Option<TargetKind> {
		if device.kind == DeviceKind::Host
			&& let Some(remote_name) = device.remote.as_deref()
		{
			let os = self
				.remotes
				.iter()
				.find(|status| status.name == remote_name)
				.and_then(|status| status.os.as_deref());

			return match os {
				Some("macos") => Some(TargetKind::Macos),
				Some("linux") => Some(TargetKind::Linux),
				Some("windows") => Some(TargetKind::Windows),
				_ => None,
			};
		}
		device.kind.target()
	}
}

/// Lists everything attached locally right now. Missing tooling contributes
/// nothing rather than failing; the run that needs it reports the gap.
///
/// The four listings run at once, so a tool that stalls until
/// [`LIST_TIMEOUT`] costs that long once rather than once per tool.
pub fn list() -> Inventory {
	list_local()
}

/// Lists enough of this computer's devices to tell what `id` is.
///
/// `simctl` and `devicectl` can take 20 seconds each, so they are asked only
/// for an id that neither `adb` nor this computer knows.
pub fn find(id: &str) -> Inventory {
	let mut known = this_computer();

	if !is_apple_id(id) && !lists(&known, id) {
		let android = tools::android_list(ADB_ALONE);
		known.extend(android.iter().flat_map(|output| parse_android(output)));
	}

	if lists(&known, id) {
		Inventory {
			devices: known,
			..Inventory::empty()
		}
	} else {
		list_local()
	}
}

fn lists(devices: &[Device], id: &str) -> bool {
	devices.iter().any(|device| device.id == id)
}

/// Whether `id` looks like a simulator's or an iPhone's: groups of hexadecimal
/// digits, 25 characters or more. An Android serial is shorter.
fn is_apple_id(id: &str) -> bool {
	id.len() >= 25
		&& id
			.chars()
			.all(|character| character == '-' || character.is_ascii_hexdigit())
}

/// Lists local devices (when `include_local` is true) and every remote in
/// `remotes` concurrently. Unreachable remotes are recorded in
/// [`Inventory::remotes`] and never fail the listing.
pub fn list_with_remotes(include_local: bool, remotes: &[Remote]) -> Inventory {
	list_with_remotes_timeout(include_local, remotes, remote::REMOTE_DISCOVERY_TIMEOUT)
}

/// [`list_with_remotes`] with an explicit per-remote discovery deadline.
pub fn list_with_remotes_timeout(
	include_local: bool,
	remotes: &[Remote],
	remote_timeout: Duration,
) -> Inventory {
	if remotes.is_empty() {
		return if include_local {
			list_local()
		} else {
			Inventory::empty()
		};
	}

	let (local, remote_results) = std::thread::scope(|scope| {
		let local_handle = include_local.then(|| scope.spawn(list_local));
		let remote_handles: Vec<_> = remotes
			.iter()
			.map(|remote| scope.spawn(move || discover_remote(remote, remote_timeout)))
			.collect();

		let local = local_handle.and_then(|handle| handle.join().ok());
		let results: Vec<_> = remote_handles
			.into_iter()
			.zip(remotes)
			.map(|(handle, remote)| {
				handle.join().unwrap_or_else(|_| {
					(
						Vec::new(),
						RemoteStatus {
							name: remote.name.clone(),
							url: remote.url(),
							reachable: false,
							os: None,
							error: Some("remote discovery panicked".to_owned()),
							incomplete: Vec::new(),
						},
					)
				})
			})
			.collect();
		(local, results)
	});

	merge_inventories(local, remote_results)
}

/// Combines an optional local inventory with per-remote discovery results in a
/// deterministic order.
pub fn merge_inventories(
	local: Option<Inventory>,
	remote_results: Vec<(Vec<Device>, RemoteStatus)>,
) -> Inventory {
	let mut devices = local.map_or_else(Vec::new, |inv| inv.devices);
	let mut remotes = Vec::with_capacity(remote_results.len());

	for (remote_devices, status) in remote_results {
		devices.extend(remote_devices);
		remotes.push(status);
	}

	Inventory {
		schema_version: SCHEMA_VERSION,
		devices,
		remotes,
	}
}

fn discover_remote(remote: &Remote, timeout: Duration) -> (Vec<Device>, RemoteStatus) {
	match &remote.transport {
		Transport::Ssh { .. } => discover_ssh_remote(remote, timeout),
		Transport::AdbServer { .. } => discover_adb_remote(remote, timeout),
	}
}

fn discover_ssh_remote(remote: &Remote, timeout: Duration) -> (Vec<Device>, RemoteStatus) {
	let control = remote::ssh_control_path();
	discover_ssh_remote_with(&remote::ssh_program(), remote, timeout, control.as_deref())
}

/// [`discover_ssh_remote`] with explicit `ssh` executable and control path
/// (for tests).
pub(crate) fn discover_ssh_remote_with(
	ssh_bin: &OsStr,
	remote: &Remote,
	timeout: Duration,
	control_path: Option<&Path>,
) -> (Vec<Device>, RemoteStatus) {
	let started = Instant::now();
	let connect_timeout = remote::DEFAULT_SSH_CONNECT_TIMEOUT_SECS.min(timeout.as_secs().max(1));

	match remote::probe_ssh_with(ssh_bin, remote, connect_timeout, timeout, control_path) {
		Ok(probe) => {
			let remaining = timeout.saturating_sub(started.elapsed());
			let (devices, incomplete) = list_ssh_devices_with(
				ssh_bin,
				remote,
				&probe,
				connect_timeout,
				remaining,
				control_path,
			);
			let status = RemoteStatus {
				name: remote.name.clone(),
				url: remote.url(),
				reachable: true,
				os: probe.os,
				error: None,
				incomplete,
			};
			(devices, status)
		}
		Err(error) => (
			Vec::new(),
			RemoteStatus {
				name: remote.name.clone(),
				url: remote.url(),
				reachable: false,
				os: None,
				error: Some(error.to_string()),
				incomplete: Vec::new(),
			},
		),
	}
}

/// Lists simulators, iPhones, Android devices, AVDs, and the desktop host on
/// an already-probed SSH remote within `timeout`, returning the discovered
/// devices together with any listing tools that failed or timed out.
pub(super) fn list_ssh_devices(
	remote: &Remote,
	probe: &RemoteProbe,
	timeout: Duration,
) -> (Vec<Device>, Vec<String>) {
	let control = remote::ssh_control_path();
	let connect_timeout = remote::DEFAULT_SSH_CONNECT_TIMEOUT_SECS.min(timeout.as_secs().max(1));
	list_ssh_devices_with(
		&remote::ssh_program(),
		remote,
		probe,
		connect_timeout,
		timeout,
		control.as_deref(),
	)
}

fn list_ssh_devices_with(
	ssh_bin: &OsStr,
	remote: &Remote,
	probe: &RemoteProbe,
	connect_timeout_secs: u64,
	timeout: Duration,
	control_path: Option<&Path>,
) -> (Vec<Device>, Vec<String>) {
	let started = Instant::now();
	let has_xcrun = probe.os.as_deref() == Some("macos") && probe_has_tool(probe, "xcrun");
	let has_adb = probe_has_tool(probe, "adb");
	let has_emulator = probe_has_tool(probe, "emulator");
	let (mut devices, incomplete) = collect_ssh_tool_devices_with(
		ssh_bin,
		remote,
		has_xcrun,
		has_adb,
		has_emulator,
		connect_timeout_secs,
		timeout,
		control_path,
	);

	// Remote Windows machines are out of scope; contribute `host` for macOS
	// and Linux remotes only.
	if matches!(probe.os.as_deref(), Some("macos" | "linux")) {
		devices.push(Device {
			id: THIS_COMPUTER.to_owned(),
			name: probe
				.hostname
				.clone()
				.unwrap_or_else(|| remote.name.clone()),
			kind: DeviceKind::Host,
			state: "available".to_owned(),
			remote: Some(remote.name.clone()),
		});
	}

	if has_adb && !timeout.saturating_sub(started.elapsed()).is_zero() {
		note_running_avds(&mut devices, |serial| {
			let budget = timeout.saturating_sub(started.elapsed());
			if budget.is_zero() {
				return None;
			}

			running_avd_name_ssh_with(
				ssh_bin,
				remote,
				serial,
				connect_timeout_secs,
				control_path,
				budget.min(Duration::from_secs(3)),
			)
		});
	}

	for device in &mut devices {
		device.remote = Some(remote.name.clone());
	}

	(devices, incomplete)
}

fn probe_has_tool(probe: &RemoteProbe, name: &str) -> bool {
	probe.tools.get(name).is_some_and(Option::is_some)
}

#[allow(clippy::too_many_arguments)]
fn collect_ssh_tool_devices_with(
	ssh_bin: &OsStr,
	remote: &Remote,
	has_xcrun: bool,
	has_adb: bool,
	has_emulator: bool,
	connect_timeout_secs: u64,
	timeout: Duration,
	control_path: Option<&Path>,
) -> (Vec<Device>, Vec<String>) {
	let (simulators, iphones, android, avds) = std::thread::scope(|scope| {
		let simulators = scope.spawn(|| {
			if !has_xcrun {
				return Ok(Vec::new());
			}

			tools::list_remote_simulators_with(
				ssh_bin,
				remote,
				connect_timeout_secs,
				control_path,
				timeout,
			)
			.map(|maybe| maybe.map_or_else(Vec::new, |output| parse_simulators(&output)))
		});
		let iphones = scope.spawn(|| {
			if !has_xcrun {
				return Ok(Vec::new());
			}

			tools::list_remote_iphones_with(
				ssh_bin,
				remote,
				connect_timeout_secs,
				control_path,
				timeout,
			)
			.map(|maybe| maybe.map_or_else(Vec::new, |output| parse_iphones(&output)))
		});
		let android = scope.spawn(|| {
			if !has_adb {
				return Ok(Vec::new());
			}

			tools::list_remote_android_with(
				ssh_bin,
				remote,
				connect_timeout_secs,
				control_path,
				timeout,
			)
			.map(|maybe| maybe.map_or_else(Vec::new, |output| parse_android(&output)))
		});
		let avds = scope.spawn(|| {
			if !has_emulator {
				return Ok(Vec::new());
			}

			tools::list_remote_avds_with(
				ssh_bin,
				remote,
				connect_timeout_secs,
				control_path,
				timeout,
			)
			.map(|maybe| maybe.map_or_else(Vec::new, |output| parse_avds(&output)))
		});
		(
			simulators
				.join()
				.unwrap_or_else(|_| Err("xcrun simctl: listing panicked".to_owned())),
			iphones
				.join()
				.unwrap_or_else(|_| Err("xcrun devicectl: listing panicked".to_owned())),
			android
				.join()
				.unwrap_or_else(|_| Err("adb devices: listing panicked".to_owned())),
			avds.join()
				.unwrap_or_else(|_| Err("emulator -list-avds: listing panicked".to_owned())),
		)
	});

	let mut devices = Vec::new();
	let mut incomplete = Vec::new();

	for outcome in [simulators, iphones, android, avds] {
		match outcome {
			Ok(found) => devices.extend(found),
			Err(reason) => incomplete.push(reason),
		}
	}

	(devices, incomplete)
}

fn discover_adb_remote(remote: &Remote, timeout: Duration) -> (Vec<Device>, RemoteStatus) {
	let mut command = match tools::adb_server_command(remote) {
		Ok(command) => command,
		Err(error) => {
			return (
				Vec::new(),
				RemoteStatus {
					name: remote.name.clone(),
					url: remote.url(),
					reachable: false,
					os: None,
					error: Some(error.to_string()),
					incomplete: Vec::new(),
				},
			);
		}
	};

	command.args(["devices", "-l"]);

	match tools::run(&mut command, timeout) {
		Ok(output) if output.success() => {
			let mut devices = parse_android(&output.stdout);
			for device in &mut devices {
				device.remote = Some(remote.name.clone());
			}

			(
				devices,
				RemoteStatus {
					name: remote.name.clone(),
					url: remote.url(),
					reachable: true,
					os: None,
					error: None,
					incomplete: Vec::new(),
				},
			)
		}

		Ok(output) => (
			Vec::new(),
			RemoteStatus {
				name: remote.name.clone(),
				url: remote.url(),
				reachable: false,
				os: None,
				error: Some(format!("adb server failed: {}", output.failure())),
				incomplete: Vec::new(),
			},
		),
		Err(error) => (
			Vec::new(),
			RemoteStatus {
				name: remote.name.clone(),
				url: remote.url(),
				reachable: false,
				os: None,
				error: Some(error.to_string()),
				incomplete: Vec::new(),
			},
		),
	}
}

fn list_local() -> Inventory {
	let macos = cfg!(target_os = "macos");
	let (simulators, iphones, android, avds) = std::thread::scope(|scope| {
		let simulators = scope.spawn(|| {
			macos
				.then(|| tools::simulator_list(LIST_TIMEOUT))
				.flatten()
				.map(|output| parse_simulators(&output))
		});
		let iphones = scope.spawn(|| {
			macos
				.then(|| tools::iphone_list(LIST_TIMEOUT))
				.flatten()
				.map(|output| parse_iphones(&output))
		});
		let android =
			scope.spawn(|| tools::android_list(LIST_TIMEOUT).map(|output| parse_android(&output)));
		let avds = scope.spawn(|| tools::avd_list(LIST_TIMEOUT).map(|output| parse_avds(&output)));
		(
			simulators.join().ok().flatten(),
			iphones.join().ok().flatten(),
			android.join().ok().flatten(),
			avds.join().ok().flatten(),
		)
	});
	// Keep the documented order: Apple, Android, the desktop, then browsers.
	let mut devices: Vec<Device> = [simulators, iphones, android, avds]
		.into_iter()
		.flatten()
		.flatten()
		.collect();
	devices.extend(this_computer());

	// `emulator -list-avds` has no state. Every AVD is recorded as shutdown,
	// including the one whose emulator is already on this machine. Boot then
	// looks like it has something to start.
	note_running_avds(&mut devices, running_avd_name);

	Inventory {
		schema_version: SCHEMA_VERSION,
		devices,
		remotes: Vec::new(),
	}
}

/// The desktop, then the browsers whose drivers are installed.
fn this_computer() -> Vec<Device> {
	let mut devices = Vec::new();

	if DeviceKind::Host.target().is_some() {
		devices.push(Device {
			id: THIS_COMPUTER.to_owned(),
			name: host_name(),
			kind: DeviceKind::Host,
			state: "available".to_owned(),
			remote: None,
		});
	}

	for (browser, driver) in [("chrome", "chromedriver"), ("firefox", "geckodriver")] {
		if tools::find_in_path(driver).is_some() {
			devices.push(Device {
				id: browser.to_owned(),
				name: driver.to_owned(),
				kind: DeviceKind::WebBrowser,
				state: "available".to_owned(),
				remote: None,
			});
		}
	}

	if cfg!(target_os = "macos") {
		devices.push(Device {
			id: "safari".to_owned(),
			name: "safaridriver".to_owned(),
			kind: DeviceKind::WebBrowser,
			state: "available".to_owned(),
			remote: None,
		});
	}

	devices
}

fn host_name() -> String {
	std::env::var("COMPUTERNAME")
		.or_else(|_| std::env::var("HOSTNAME"))
		.unwrap_or_else(|_| "desktop".to_owned())
}

/// Parses `xcrun simctl list devices --json`.
pub fn parse_simulators(output: &str) -> Vec<Device> {
	#[derive(Deserialize)]
	struct Simulator {
		udid: String,
		name: String,
		state: String,
		#[serde(rename = "isAvailable")]
		available: bool,
	}
	#[derive(Deserialize)]
	struct Listing {
		devices: std::collections::BTreeMap<String, Vec<Simulator>>,
	}
	let Ok(listing) = serde_json::from_str::<Listing>(output) else {
		return Vec::new();
	};
	listing
		.devices
		.into_iter()
		.filter(|(runtime, _)| runtime.starts_with("com.apple.CoreSimulator.SimRuntime.iOS-"))
		.flat_map(|(runtime, devices)| {
			let version = runtime
				.strip_prefix("com.apple.CoreSimulator.SimRuntime.iOS-")
				.unwrap_or_default()
				.replace('-', ".");
			devices
				.into_iter()
				.filter(|device| device.available)
				.map(move |device| Device {
					id: device.udid,
					name: format!("{} (iOS {version})", device.name),
					kind: DeviceKind::IosSimulator,
					state: device.state,
					remote: None,
				})
		})
		.collect()
}

/// Parses `xcrun devicectl list devices --json-output`.
///
/// Devices sit under `result.devices`. The id is the hardware UDID when
/// devicectl has one, because `devicectl --device` and `appium:udid` both
/// take that, and the Core Device `identifier` only when a UDID is absent.
/// A watch, a television, a Mac, or a simulator in the same file is not an
/// iPhone. The newer `properties` dictionary is read when the older property
/// dictionaries are absent.
pub fn parse_iphones(output: &str) -> Vec<Device> {
	let Ok(document) = serde_json::from_str::<serde_json::Value>(output) else {
		return Vec::new();
	};
	let Some(devices) = listed_devices(&document) else {
		return Vec::new();
	};

	devices.iter().filter_map(iphone_from_devicectl).collect()
}

/// `result.devices` from devicectl, or a top-level `devices` array.
fn listed_devices(document: &serde_json::Value) -> Option<&Vec<serde_json::Value>> {
	document
		.pointer("/result/devices")
		.and_then(serde_json::Value::as_array)
		.or_else(|| {
			document
				.get("devices")
				.and_then(serde_json::Value::as_array)
		})
}

/// One physical iPhone or iPad, or nothing when this entry is another device.
fn iphone_from_devicectl(device: &serde_json::Value) -> Option<Device> {
	if !is_physical_ios(device) {
		return None;
	}

	let id = first_text(
		device,
		&[
			"/hardwareProperties/udid",
			"/properties/hardware/udid",
			"/udid",
			"/identifier",
		],
	)?;
	let name = first_text(
		device,
		&[
			"/deviceProperties/name",
			"/name",
			"/hardwareProperties/name",
			"/hardwareProperties/marketingName",
			"/properties/hardware/marketingName",
		],
	)
	.unwrap_or_else(|| "iPhone".to_owned());
	let state = first_text(
		device,
		&[
			"/state",
			"/connectionProperties/tunnelState",
			"/properties/connection/tunnelState",
			"/connectionProperties/pairingState",
			"/properties/connection/pairingState",
		],
	)
	.unwrap_or_else(|| "available".to_owned());

	Some(Device {
		id,
		name,
		kind: DeviceKind::IosDevice,
		state,
		remote: None,
	})
}

/// Whether this entry is a physical iOS device.
///
/// A missing platform or reality stays included: older listings, and the
/// short fixtures, name an iPhone without those fields. A present platform
/// other than iOS, or a present reality other than physical, is something else.
fn is_physical_ios(device: &serde_json::Value) -> bool {
	let platform = first_text(
		device,
		&[
			"/hardwareProperties/platform",
			"/properties/hardware/platform",
		],
	);

	if platform.is_some_and(|platform| !platform.eq_ignore_ascii_case("ios")) {
		return false;
	}

	let reality = first_text(
		device,
		&[
			"/hardwareProperties/reality",
			"/properties/hardware/reality",
		],
	);
	reality.is_none_or(|reality| reality.eq_ignore_ascii_case("physical"))
}

/// The first non-empty string at any of `pointers`.
fn first_text(device: &serde_json::Value, pointers: &[&str]) -> Option<String> {
	pointers.iter().find_map(|pointer| {
		device
			.pointer(pointer)
			.and_then(serde_json::Value::as_str)
			.and_then(|text| {
				let text = text.trim();
				(!text.is_empty()).then(|| text.to_owned())
			})
	})
}

/// Parses `adb devices -l`.
pub fn parse_android(output: &str) -> Vec<Device> {
	output
		.lines()
		.filter(|line| !line.starts_with("List of devices") && !line.trim().is_empty())
		.filter_map(|line| {
			let mut fields = line.split_whitespace();
			let serial = fields.next()?;
			if serial == "*"
				|| serial.starts_with("adb")
				|| !serial.chars().all(|character| character.is_ascii_graphic())
			{
				return None;
			}
			let state = fields.next()?.to_owned();
			let model = fields
				.find_map(|field| field.strip_prefix("model:"))
				.map(str::to_owned);
			let emulator = serial.starts_with("emulator-");
			Some(Device {
				id: serial.to_owned(),
				name: model.unwrap_or_else(|| serial.to_owned()),
				kind: if line
					.split_whitespace()
					.any(|field| field == "device:droidsim")
				{
					DeviceKind::AndroidApksim
				} else if emulator {
					DeviceKind::AndroidEmulator
				} else {
					DeviceKind::AndroidDevice
				},

				state,
				remote: None,
			})
		})
		.collect()
}

/// Marks an AVD `running` when some emulator serial is that AVD.
///
/// `avd_of` is `adb emu avd name` for one serial, or nothing when the
/// emulator is not answering. An AVD with no matching serial stays shutdown.
pub fn note_running_avds(devices: &mut [Device], avd_of: impl Fn(&str) -> Option<String>) {
	let running: Vec<String> = devices
		.iter()
		.filter(|device| device.kind == DeviceKind::AndroidEmulator)
		.filter_map(|device| avd_of(&device.id))
		.collect();

	for device in devices.iter_mut() {
		if device.kind == DeviceKind::AndroidAvd && running.iter().any(|name| name == &device.id) {
			"running".clone_into(&mut device.state);
		}
	}
}

/// The AVD name behind a running emulator, when the console answers.
fn running_avd_name(serial: &str) -> Option<String> {
	running_avd_name_on(None, serial, Duration::from_secs(3))
}

fn running_avd_name_on(remote: Option<&Remote>, serial: &str, timeout: Duration) -> Option<String> {
	let mut command = tools::adb_command(remote, serial, &["emu", "avd", "name"]).ok()?;
	let output = tools::run(&mut command, timeout).ok()?;

	if !output.success() {
		return None;
	}

	super::device::parse_emulator_avd_name(&output.stdout).map(str::to_owned)
}

fn running_avd_name_ssh_with(
	ssh_bin: &OsStr,
	remote: &Remote,
	serial: &str,
	connect_timeout_secs: u64,
	control_path: Option<&Path>,
	timeout: Duration,
) -> Option<String> {
	let mut command = remote::ssh_exec_command_with(
		ssh_bin,
		remote,
		&[],
		"adb",
		&[
			"-s".to_owned(),
			serial.to_owned(),
			"emu".to_owned(),
			"avd".to_owned(),
			"name".to_owned(),
		],
		connect_timeout_secs,
		control_path,
	)
	.ok()?;
	let output = tools::run(&mut command, timeout).ok()?;

	if !output.success() {
		return None;
	}

	super::device::parse_emulator_avd_name(&output.stdout).map(str::to_owned)
}

/// Parses `emulator -list-avds`.
pub fn parse_avds(output: &str) -> Vec<Device> {
	output
		.lines()
		.map(str::trim)
		.filter(|name| !name.is_empty())
		.map(|name| Device {
			id: name.to_owned(),
			name: name.to_owned(),
			kind: DeviceKind::AndroidAvd,
			state: "shutdown".to_owned(),
			remote: None,
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn an_apple_id_is_told_from_an_android_serial() {
		for apple in [
			"5F0C1A7E-93B2-4D5C-8E61-2A7B90C4D3F1",
			"00008110-001A2B3C4D5E6F70",
			"00008110001a2b3c4d5e6f7000008110001a2b3c",
		] {
			assert!(is_apple_id(apple), "{apple}");
		}
		for other in ["emulator-5554", "R5CT10ABCDE", "192.168.1.20:5555", "host"] {
			assert!(!is_apple_id(other), "{other}");
		}
	}

	#[test]
	fn simulators_parse_with_versions_and_skip_unavailable() {
		let devices = parse_simulators(
			r#"{"devices": {
				"com.apple.CoreSimulator.SimRuntime.iOS-18-2": [
					{"udid": "111", "name": "iPhone 16", "state": "Shutdown", "isAvailable": true},
					{"udid": "222", "name": "iPhone 16", "state": "Shutdown", "isAvailable": false}
				],
				"com.apple.CoreSimulator.SimRuntime.watchOS-11-1": [
					{"udid": "333", "name": "Watch", "state": "Booted", "isAvailable": true}
				]
			}}"#,
		);
		assert_eq!(devices.len(), 1);
		assert_eq!(devices[0].id, "111");
		assert_eq!(devices[0].name, "iPhone 16 (iOS 18.2)");
		assert_eq!(devices[0].kind, DeviceKind::IosSimulator);
		assert_eq!(devices[0].state, "Shutdown");
	}

	#[test]
	fn iphones_parse_either_identity_field() {
		let devices = parse_iphones(
			r#"{"devices": [
				{"name": "Ifiok's iPhone", "identifier": "aaa", "state": "connected"},
				{"udid": "bbb", "hardwareProperties": {"name": "iPad"}, "connectionProperties": {"tunnelState": "connected"}}
			]}"#,
		);
		assert_eq!(devices.len(), 2);
		assert_eq!(devices[0].id, "aaa");
		assert_eq!(devices[1].id, "bbb");
		assert_eq!(devices[1].name, "iPad");
		assert_eq!(devices[1].state, "connected");
		assert_eq!(devices[1].kind, DeviceKind::IosDevice);
	}

	#[test]
	fn devicectl_json_lists_physical_iphones_by_hardware_udid() {
		// Captured shape of `xcrun devicectl list devices --json-output`:
		// devices live under `result`, the hardware UDID is not the CoreDevice
		// identifier, and a watch or a simulator is not an iPhone target.
		let devices = parse_iphones(
			r#"{"info":{"commandType":"devicectl.list.devices","jsonVersion":2,"outcome":"success"},
			"result":{"devices":[
				{"identifier":"0097E500-40E1-4842-93ED-89C7D7E25655",
				 "deviceProperties":{"name":"xx's iPhone "},
				 "connectionProperties":{"pairingState":"paired","tunnelState":"unavailable"},
				 "hardwareProperties":{"deviceType":"iPhone","platform":"iOS","reality":"physical",
				  "marketingName":"iPhone 13 Pro Max","udid":"00008110-001C108C0132401E"}},
				{"identifier":"35C5DE54-1D3E-4144-8E9A-FA6C38B0B2F1",
				 "connectionProperties":{"pairingState":"paired","tunnelState":"unavailable"},
				 "hardwareProperties":{"deviceType":"appleWatch","platform":"watchOS","reality":"physical",
				  "marketingName":"Apple Watch Series 7","udid":"00008301-F0918DA12298C02E"}},
				{"identifier":"SIM-CORE","deviceProperties":{"name":"iPhone 16"},
				 "hardwareProperties":{"platform":"iOS","reality":"simulated","udid":"SIMULATOR-UDID"}},
				{"identifier":"6986451F-A2FF-48DE-A70E-45E06E1F1446",
				 "deviceProperties":{"name":"iPhone"},
				 "connectionProperties":{"pairingState":"paired","tunnelState":"connected"},
				 "hardwareProperties":{"platform":"iOS","reality":"physical","udid":"00008120-0014485601E3C01E"}}
			]}}"#,
		);
		assert_eq!(devices.len(), 2, "{devices:?}");
		assert_eq!(devices[0].id, "00008110-001C108C0132401E");
		assert_eq!(devices[0].name, "xx's iPhone");
		assert_eq!(devices[0].state, "unavailable");
		assert_eq!(devices[0].kind, DeviceKind::IosDevice);
		assert_eq!(devices[1].id, "00008120-0014485601E3C01E");
		assert_eq!(devices[1].name, "iPhone");

		assert_eq!(devices[1].state, "connected");
	}

	#[test]
	fn devicectl_properties_dictionary_lists_a_physical_iphone() {
		let devices = parse_iphones(
			r#"{"result":{"devices":[{
				"identifier":"CORE",
				"properties":{
					"hardware":{"platform":"iOS","reality":"physical","udid":"00008110-AAA","marketingName":"iPhone 16"},
					"connection":{"pairingState":"paired","tunnelState":"connected"},
					"state":{"bootState":"booted"}
				}
			}]}}"#,
		);
		assert_eq!(devices.len(), 1, "{devices:?}");
		assert_eq!(devices[0].id, "00008110-AAA");
		assert_eq!(devices[0].name, "iPhone 16");
		assert_eq!(devices[0].state, "connected");
		assert_eq!(devices[0].kind, DeviceKind::IosDevice);

		let named_by_model = parse_iphones(
			r#"{"result":{"devices":[
				{"hardwareProperties":{"platform":"iOS","marketingName":"iPhone 15","udid":"UDID-15"},
				 "connectionProperties":{"pairingState":"paired"}},
				{"identifier":"   "},
				{"identifier":"bare"}
			]}}"#,
		);
		assert_eq!(named_by_model.len(), 2, "{named_by_model:?}");
		assert_eq!(named_by_model[0].id, "UDID-15");
		assert_eq!(named_by_model[0].name, "iPhone 15");
		assert_eq!(named_by_model[0].state, "paired");
		assert_eq!(named_by_model[1].id, "bare");
		assert_eq!(named_by_model[1].name, "iPhone");
		assert_eq!(named_by_model[1].state, "available");
	}

	#[test]
	fn android_listing_separates_emulators_and_keeps_models() {
		let devices = parse_android(
			"List of devices attached\nFA826 device usb:1 product:r model:SM_A536B\nemulator-5554 \
			 device product:sdk device:emu\n\noffline-thing offline\n",
		);
		assert_eq!(devices.len(), 3);
		assert_eq!(devices[0].name, "SM_A536B");
		assert_eq!(devices[0].kind, DeviceKind::AndroidDevice);
		assert_eq!(devices[1].kind, DeviceKind::AndroidEmulator);
		assert_eq!(devices[1].name, "emulator-5554");
		assert_eq!(devices[2].state, "offline");
	}

	#[test]
	fn avds_parse_one_per_line() {
		let devices = parse_avds("Pixel_7_API_34\n Pixel_8\n\n");
		assert_eq!(devices.len(), 2);
		assert_eq!(devices[0].id, "Pixel_7_API_34");
		assert_eq!(devices[0].kind, DeviceKind::AndroidAvd);
	}

	#[test]
	fn every_kind_prints_its_json_name() {
		assert_eq!(DeviceKind::IosDevice.to_string(), "ios_device");
		assert_eq!(DeviceKind::AndroidDevice.to_string(), "android_device");
		assert_eq!(DeviceKind::AndroidEmulator.to_string(), "android_emulator");
		assert_eq!(DeviceKind::AndroidAvd.to_string(), "android_avd");
		assert_eq!(DeviceKind::Host.to_string(), "host");
		assert_eq!(DeviceKind::WebBrowser.to_string(), "web_browser");
	}

	#[test]
	fn garbage_listings_parse_to_nothing() {
		assert_eq!(parse_simulators("not json"), [] as [Device; 0]);
		assert_eq!(parse_iphones("nope"), [] as [Device; 0]);
		assert_eq!(parse_android("List of devices attached"), [] as [Device; 0]);
		assert_eq!(parse_avds("nonsense-not-a-real-avd").len(), 1);
	}

	#[test]
	fn a_running_emulator_is_not_a_shutdown_avd() {
		let mut devices = vec![
			Device {
				id: "emulator-5554".to_owned(),
				name: "sdk".to_owned(),
				kind: DeviceKind::AndroidEmulator,
				state: "device".to_owned(),
				remote: None,
			},
			Device {
				id: "api35".to_owned(),
				name: "api35".to_owned(),
				kind: DeviceKind::AndroidAvd,
				state: "shutdown".to_owned(),
				remote: None,
			},
			Device {
				id: "other".to_owned(),
				name: "other".to_owned(),
				kind: DeviceKind::AndroidAvd,
				state: "shutdown".to_owned(),
				remote: None,
			},
		];
		// The console is not answering, which is how an emulator looks while
		// it is still coming up. The AVD must stay listed as shutdown then:
		// there is no name to match. Once the console names it, the same AVD
		// is running.
		note_running_avds(&mut devices, |_| None);
		assert_eq!(devices[1].state, "shutdown");
		note_running_avds(&mut devices, |serial| {
			(serial == "emulator-5554").then(|| "api35".to_owned())
		});
		assert_eq!(devices[1].state, "running");
		assert_eq!(devices[2].state, "shutdown");
		assert_eq!(devices[0].state, "device");
	}

	#[test]
	fn kinds_map_to_target_kinds() {
		assert_eq!(DeviceKind::AndroidAvd.target(), None);
		assert_eq!(
			DeviceKind::AndroidEmulator.target(),
			Some(TargetKind::Android)
		);
		assert_eq!(DeviceKind::WebBrowser.target(), Some(TargetKind::Web));
	}

	#[test]
	fn merged_inventory_reports_reachable_and_unreachable_remotes_and_remote_host_os() {
		let local = Inventory {
			schema_version: SCHEMA_VERSION,
			devices: vec![Device {
				id: "host".to_owned(),
				name: "workstation".to_owned(),
				kind: DeviceKind::Host,
				state: "available".to_owned(),
				remote: None,
			}],
			remotes: Vec::new(),
		};
		let studio_devices = vec![
			Device {
				id: "SM02E4060324957".to_owned(),
				name: "Seeker".to_owned(),
				kind: DeviceKind::AndroidDevice,
				state: "device".to_owned(),
				remote: Some("studio".to_owned()),
			},
			Device {
				id: "host".to_owned(),
				name: "macbookpro".to_owned(),
				kind: DeviceKind::Host,
				state: "available".to_owned(),
				remote: Some("studio".to_owned()),
			},
		];
		let merged = merge_inventories(
			Some(local),
			vec![
				(
					studio_devices,
					RemoteStatus {
						name: "studio".to_owned(),
						url: "ssh://macbookpro".to_owned(),
						reachable: true,
						os: Some("macos".to_owned()),
						error: None,
						incomplete: Vec::new(),
					},
				),
				(
					Vec::new(),
					RemoteStatus {
						name: "offline-mini".to_owned(),
						url: "ssh://mini01".to_owned(),
						reachable: false,
						os: None,
						error: Some("authentication failed".to_owned()),
						incomplete: Vec::new(),
					},
				),
			],
		);

		assert_eq!(merged.devices.len(), 3);
		assert_eq!(merged.devices[0].remote, None);
		assert_eq!(merged.devices[1].remote.as_deref(), Some("studio"));
		assert_eq!(
			merged.target_kind(&merged.devices[2]),
			Some(TargetKind::Macos)
		);
		assert_eq!(merged.remotes.len(), 2);
		assert!(merged.remotes[0].reachable);
		assert!(!merged.remotes[1].reachable);
		assert_eq!(
			merged.remotes[1].error.as_deref(),
			Some("authentication failed")
		);

		let json = serde_json::to_value(&merged).unwrap();
		assert!(json["devices"][0].get("remote").is_none());
		assert_eq!(json["devices"][1]["remote"], "studio");
		assert_eq!(json["remotes"][1]["reachable"], false);
		assert!(json["remotes"][0].get("incomplete").is_none());
	}

	#[cfg(unix)]
	fn make_stub_ssh_and_adb(
		tag: &str,
		adb_script: &str,
	) -> (std::path::PathBuf, std::path::PathBuf, Remote) {
		use std::os::unix::fs::PermissionsExt as _;

		let dir = std::env::temp_dir().join(format!(
			"leptoskit-inv-{tag}-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		let fake_bin = dir.join("bin");
		std::fs::create_dir_all(&fake_bin).unwrap();

		let fake_adb = fake_bin.join("adb");
		std::fs::write(&fake_adb, adb_script).unwrap();
		std::fs::set_permissions(&fake_adb, std::fs::Permissions::from_mode(0o755)).unwrap();

		// Shadow `uname` (so macOS runners do not invoke host `xcrun`) and
		// `emulator` (exit 127 = not installed) ahead of host PATH entries.
		let fake_uname = fake_bin.join("uname");
		std::fs::write(&fake_uname, "#!/bin/sh\nprintf 'Linux\\n'\n").unwrap();
		std::fs::set_permissions(&fake_uname, std::fs::Permissions::from_mode(0o755)).unwrap();

		let fake_emulator = fake_bin.join("emulator");
		std::fs::write(&fake_emulator, "#!/bin/sh\nexit 127\n").unwrap();
		std::fs::set_permissions(&fake_emulator, std::fs::Permissions::from_mode(0o755)).unwrap();

		// Stub ssh runs the shell-agnostic bootstrap script without inheriting
		// Android SDK env vars; `remote.path` prepends `fake_bin` to PATH.
		let stub_ssh = dir.join("stub-ssh");
		std::fs::write(
			&stub_ssh,
			"#!/bin/sh\n\
			 unset HOME ANDROID_HOME ANDROID_SDK_ROOT\n\
			 shift $(($# - 1))\n\
			 exec sh -c \"$1\"\n",
		)
		.unwrap();
		std::fs::set_permissions(&stub_ssh, std::fs::Permissions::from_mode(0o755)).unwrap();

		let remote = Remote::new(
			"lab",
			"ssh://lab-host",
			None,
			vec![fake_bin.display().to_string()],
		)
		.unwrap();
		(dir, stub_ssh, remote)
	}

	#[cfg(unix)]
	#[test]
	fn ssh_remote_adb_nonzero_exit_marks_status_incomplete() {
		let (dir, stub_ssh, remote) = make_stub_ssh_and_adb(
			"adb-fail",
			"#!/bin/sh\nprintf 'adb server failed to start\\n' >&2\nexit 1\n",
		);
		let (_devices, status) =
			discover_ssh_remote_with(stub_ssh.as_os_str(), &remote, Duration::from_secs(5), None);
		let _ = std::fs::remove_dir_all(&dir);

		assert!(status.reachable, "{status:?}");
		assert!(!status.is_complete(), "{status:?}");
		assert!(
			status
				.incomplete
				.iter()
				.any(|entry| entry.contains("adb devices") && entry.contains("adb server failed")),
			"expected adb devices failure in incomplete, got: {status:?}"
		);
		let json = serde_json::to_value(&status).unwrap();
		assert!(json.get("incomplete").is_some(), "{json}");
	}

	#[cfg(unix)]
	#[test]
	fn ssh_remote_adb_exit_127_is_not_incomplete() {
		let (dir, stub_ssh, remote) = make_stub_ssh_and_adb("adb-127", "#!/bin/sh\nexit 127\n");
		let (_devices, status) =
			discover_ssh_remote_with(stub_ssh.as_os_str(), &remote, Duration::from_secs(5), None);
		let _ = std::fs::remove_dir_all(&dir);

		assert!(status.reachable, "{status:?}");
		assert!(status.is_complete(), "{status:?}");
		assert!(status.incomplete.is_empty(), "{status:?}");
		let json = serde_json::to_value(&status).unwrap();
		assert!(json.get("incomplete").is_none(), "{json}");
	}

	#[cfg(unix)]
	#[test]
	fn ssh_remote_adb_timeout_marks_status_incomplete() {
		let (dir, stub_ssh, remote) =
			make_stub_ssh_and_adb("adb-timeout", "#!/bin/sh\nexec sleep 30\n");
		let started = Instant::now();
		let (_devices, status) = discover_ssh_remote_with(
			stub_ssh.as_os_str(),
			&remote,
			Duration::from_millis(600),
			None,
		);
		let _ = std::fs::remove_dir_all(&dir);

		assert!(status.reachable, "{status:?}");
		assert!(!status.is_complete(), "{status:?}");
		assert!(
			status
				.incomplete
				.iter()
				.any(|entry| entry.contains("adb devices") && entry.contains("exceeded")),
			"expected adb devices timeout in incomplete, got: {status:?}"
		);
		assert!(
			started.elapsed() < Duration::from_secs(4),
			"discovery timeout took {:?}",
			started.elapsed()
		);
	}
}
