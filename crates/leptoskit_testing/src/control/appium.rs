//! Says what to do when the server that drives native apps isn't there, or
//! can't drive this kind of device yet.

use std::process::Command;
use std::time::Duration;

use super::APPIUM_ENDPOINT_VARIABLE;
use super::Error;
use super::Target;
use super::TargetKind;
use super::remote::Remote;
use crate::webdriver::Error as DriverError;

/// How long a server that was started a moment ago may take to listen. After
/// that nobody started one, and waiting longer only hides the reason.
pub(super) const STARTING: Duration = Duration::from_secs(10);

/// How long a session on a locked Mac may take to start. macOS refuses it, but
/// the driver keeps trying for a minute.
pub(super) const LOCKED_STARTUP_SECONDS: u64 = 10;

/// Replaces a session's start failure with the way out, where the failure
/// says nothing useful itself. `forwarded` is the machine `endpoint` leads to
/// through an SSH port forward.
pub(super) fn explain(
	error: DriverError,
	endpoint: &str,
	target: &Target,
	forwarded: Option<&Remote>,
	is_locked: bool,
) -> Error {
	if nobody_listens(&error, forwarded.is_some()) {
		return Error::Configuration(missing_server(
			endpoint,
			target.kind,
			forwarded.map(|remote| remote.name.as_str()),
		));
	}

	if is_locked {
		return Error::Configuration(
			"this Mac's screen is locked, and macOS lets nothing control its apps until someone \
			 unlocks it"
				.to_owned(),
		);
	}

	let error = Error::from(error);
	let message = error.to_string();

	match advice(&message, target, mac_asks_for_password) {
		Some(advice) => Error::Configuration(format!("{advice}. Appium said: {message}")),
		None => error,
	}
}

/// SSH accepts the connection itself and hangs up when nothing listens at the
/// other end, so a forward fails later than a local address does.
fn nobody_listens(error: &DriverError, forwarded: bool) -> bool {
	matches!(
		error,
		DriverError::Transport(error)
			if error.is_connect() || (forwarded && !error.is_timeout())
	)
}

/// The command that gives Appium its driver for one kind of target. KDE's
/// AT-SPI server drives Linux apps without Appium.
fn install_command(kind: TargetKind) -> Option<&'static str> {
	match kind {
		TargetKind::IosSimulator | TargetKind::IosDevice => Some("appium driver install xcuitest"),
		TargetKind::Android => Some("appium driver install uiautomator2"),
		TargetKind::Macos => Some("appium driver install mac2"),
		TargetKind::Windows => Some("appium driver install --source=npm appium-novawindows-driver"),
		TargetKind::Linux | TargetKind::Web => None,
	}
}

fn missing_server(endpoint: &str, kind: TargetKind, machine: Option<&str>) -> String {
	let place = machine.map_or_else(String::new, |name| format!(" on {name}"));

	let start = match install_command(kind) {
		Some(install) => format!(
			"no Appium server answers at {endpoint}, and this needs one. Start `appium`{place} in \
			 the background and run this again. If it isn't installed: `npm install --global \
			 appium && {install}`"
		),
		None => format!(
			"no accessibility driver answers at {endpoint}, and this needs one. Start \
			 `selenium-webdriver-at-spi-run`{place} and run this again"
		),
	};
	let elsewhere = match machine {
		Some(name) => {
			format!(
				"If the server has another address there, set `appium` for {name} in devices.toml"
			)
		}
		None => format!("If the server has another address, set {APPIUM_ENDPOINT_VARIABLE}"),
	};

	format!("{start}. {elsewhere}")
}

fn advice(message: &str, target: &Target, asks_for_password: impl Fn() -> bool) -> Option<String> {
	if message.contains("Could not find a driver") {
		return install_command(target.kind).map(|install| {
			format!(
				"Appium runs, but can't drive this kind of device yet: run `{install}` and restart \
				 Appium"
			)
		});
	}

	if target.kind == TargetKind::Macos && target.remote.is_none() && asks_for_password() {
		return Some(
			"this Mac asks for a password before anything may control its apps, and nobody typed \
			 it. Someone who administers this Mac can allow it for good with `automationmodetool \
			 enable-automationmode-without-authentication`"
				.to_owned(),
		);
	}

	None
}

/// Whether the target is an app of this very Mac while its screen is locked.
pub(super) fn is_on_locked_mac(target: &Target, endpoint: &str) -> bool {
	let is_here = target.remote.is_none()
		&& ["//127.0.0.1", "//localhost", "//[::1]"]
			.iter()
			.any(|host| endpoint.contains(host));

	target.kind == TargetKind::Macos && is_here && is_mac_locked()
}

/// Whether the person at this Mac has locked it, as the system's registry says.
fn is_mac_locked() -> bool {
	Command::new("/usr/sbin/ioreg")
		.args(["-n", "Root", "-d1", "-a"])
		.output()
		.is_ok_and(|output| says_locked(&String::from_utf8_lossy(&output.stdout)))
}

fn says_locked(registry: &str) -> bool {
	registry
		.split_once("<key>CGSSessionScreenIsLocked</key>")
		.is_some_and(|(_, value)| value.trim_start().starts_with("<true/>"))
}

/// Whether this Mac wants a password each time automation starts. Without
/// arguments `automationmodetool` only reports the setting.
fn mac_asks_for_password() -> bool {
	Command::new("automationmodetool")
		.output()
		.is_ok_and(|output| {
			[output.stdout, output.stderr]
				.iter()
				.any(|text| String::from_utf8_lossy(text).contains("requires user authentication"))
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn target(kind: &str) -> Target {
		super::super::target_from_json(serde_json::json!({"kind": kind, "device": "one"})).unwrap()
	}

	#[test]
	fn a_missing_server_is_named_with_the_commands_that_start_one() {
		let error = missing_server("http://127.0.0.1:4723", TargetKind::IosSimulator, None);
		assert!(error.contains("http://127.0.0.1:4723"), "{error}");
		assert!(error.contains("appium driver install xcuitest"), "{error}");
		assert!(error.contains(APPIUM_ENDPOINT_VARIABLE), "{error}");
	}

	#[test]
	fn a_remote_machine_is_named_as_the_place_to_start_it() {
		let error = missing_server("http://127.0.0.1:50000", TargetKind::Macos, Some("studio"));
		assert!(error.contains("Start `appium` on studio"), "{error}");
		assert!(error.contains("appium driver install mac2"), "{error}");
		assert!(error.contains("set `appium` for studio"), "{error}");
	}

	#[test]
	fn a_missing_driver_is_named_with_its_install_command() {
		let refused = "driver session not created: Could not find a driver for automationName \
		               'XCUITest' and platformName 'iOS'";
		let advice = advice(refused, &target("ios_simulator"), || false).unwrap();
		assert!(
			advice.contains("appium driver install xcuitest"),
			"{advice}"
		);
	}

	#[test]
	fn a_locked_mac_is_told_from_an_open_one() {
		let locked = "<dict>\n\t<key>CGSSessionScreenIsLocked</key>\n\t<true/>\n</dict>";
		assert!(says_locked(locked));
		assert!(!says_locked(&locked.replace("true", "false")));
		assert!(!says_locked("<dict></dict>"));
	}

	#[test]
	fn a_mac_that_wants_a_password_is_only_blamed_for_mac_apps() {
		let refused = "driver unknown error: Could not proxy command to the remote server";
		let on_mac = advice(refused, &target("macos"), || true).unwrap();
		assert!(on_mac.contains("automationmodetool"), "{on_mac}");

		assert_eq!(advice(refused, &target("macos"), || false), None);
		assert_eq!(advice(refused, &target("ios_simulator"), || true), None);
	}
}
